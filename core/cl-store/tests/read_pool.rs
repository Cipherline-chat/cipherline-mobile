//! The read-only connection pool: WAL concurrency, read-your-own-writes, lifecycle, wipe.
use cl_store::{repo, Store};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const KEY: [u8; 32] = [7; 32];

fn db() -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("c.db");
    (d, p)
}

fn wal_len(p: &std::path::Path) -> u64 {
    std::fs::metadata(format!("{}-wal", p.display())).map(|m| m.len()).unwrap_or(0)
}

#[test]
fn a_file_database_has_a_pool_and_memory_does_not() {
    let (_d, p) = db();
    assert!(Store::open(&p, &KEY).unwrap().read_pool().is_some());
    assert!(Store::open_in_memory(&KEY).unwrap().read_pool().is_none());
}

#[test]
fn a_write_is_visible_to_the_very_next_read() {
    // Read-your-own-writes: every shape of "write, then reload" the UI does.
    let (_d, p) = db();
    let s = Store::open(&p, &KEY).unwrap();
    let pool = s.read_pool().unwrap();
    for i in 0..200 {
        repo::meta_set(s.conn(), "k", &i.to_string()).unwrap();
        let seen = pool.with(|c| repo::meta_get(c, "k").unwrap()).unwrap();
        assert_eq!(seen.as_deref(), Some(i.to_string().as_str()), "read after write #{i}");
    }
    // And after a transaction commits (the sync engine's shape).
    let mut s = s;
    s.tx(|c| {
        repo::meta_set(c, "a", "1")?;
        repo::meta_set(c, "b", "2")
    })
    .unwrap();
    assert_eq!(pool.with(|c| (repo::meta_get(c, "a").unwrap(), repo::meta_get(c, "b").unwrap())).unwrap(), (Some("1".into()), Some("2".into())));
}

#[test]
fn a_reader_never_waits_for_an_open_write_transaction_and_sees_only_committed_data() {
    let (_d, p) = db();
    let mut s = Store::open(&p, &KEY).unwrap();
    repo::meta_set(s.conn(), "k", "old").unwrap();
    let pool = s.read_pool().unwrap();
    let (in_tx, rx_in) = mpsc::channel();
    let (go, rx_go) = mpsc::channel::<()>();
    std::thread::scope(|sc| {
        let s = &mut s;
        let writer = sc.spawn(move || {
            s.tx(|c| {
                repo::meta_set(c, "k", "new")?;
                in_tx.send(()).unwrap();
                // Hold the write transaction open (and the writer busy) for a while.
                rx_go.recv_timeout(Duration::from_secs(10)).unwrap();
                Ok(())
            })
            .unwrap();
        });
        rx_in.recv().unwrap();
        let t = Instant::now();
        let seen = pool.with(|c| repo::meta_get(c, "k").unwrap()).unwrap();
        assert!(t.elapsed() < Duration::from_millis(500), "reader waited {:?} for the writer", t.elapsed());
        assert_eq!(seen.as_deref(), Some("old"), "uncommitted data must not leak");
        go.send(()).unwrap();
        writer.join().unwrap();
    });
    assert_eq!(pool.with(|c| repo::meta_get(c, "k").unwrap()).unwrap().as_deref(), Some("new"));
}

#[test]
fn a_reader_cannot_write() {
    let (_d, p) = db();
    let s = Store::open(&p, &KEY).unwrap();
    let pool = s.read_pool().unwrap();
    let r = pool.with(|c| repo::meta_set(c, "x", "y"));
    assert!(matches!(r, Some(Err(_))), "query_only must reject writes: {r:?}");
    assert_eq!(repo::meta_get(s.conn(), "x").unwrap(), None);
}

#[test]
fn a_wrong_key_gives_no_reader() {
    let (_d, p) = db();
    let s = Store::open(&p, &KEY).unwrap();
    drop(s);
    let pool = cl_store::read::ReadPool::for_tests(&p, &[9; 32]);
    assert!(pool.with(|_| ()).is_none());
}

#[test]
fn a_closed_pool_hands_out_nothing_until_reopened() {
    let (_d, p) = db();
    let s = Store::open(&p, &KEY).unwrap();
    let pool = s.read_pool().unwrap();
    assert!(pool.with(|_| ()).is_some());
    assert!(pool.close());
    assert!(pool.with(|_| ()).is_none());
    pool.reopen();
    assert!(pool.with(|_| ()).is_some());
}

#[test]
fn close_waits_for_a_read_in_flight() {
    let (_d, p) = db();
    let s = Store::open(&p, &KEY).unwrap();
    let pool = s.read_pool().unwrap();
    let (inside, rx) = mpsc::channel();
    std::thread::scope(|sc| {
        let r = sc.spawn(|| {
            pool.with(|_| {
                inside.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(300));
            })
        });
        rx.recv().unwrap();
        let t = Instant::now();
        assert!(pool.close());
        assert!(t.elapsed() >= Duration::from_millis(150), "close returned while a reader was still running");
        assert!(r.join().unwrap().is_some());
    });
}

#[test]
fn a_database_in_the_old_journal_mode_is_converted_and_keeps_its_data() {
    let (_d, p) = db();
    {
        // What an install from before WAL looked like: rollback journal.
        let c = rusqlite::Connection::open(&p).unwrap();
        let hex: String = KEY.iter().map(|b| format!("{b:02x}")).collect();
        c.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";")).unwrap();
        let mode: String = c.query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "delete");
        c.execute_batch("CREATE TABLE t(a)").unwrap();
    }
    let s = Store::open(&p, &KEY).unwrap();
    let mode: String = s.conn().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, "wal");
    assert_eq!(s.conn().query_row("SELECT count(*) FROM sqlite_master WHERE name='t'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    let pool = s.read_pool().unwrap();
    assert_eq!(pool.with(|c| c.query_row("SELECT count(*) FROM sqlite_master WHERE name='t'", [], |r| r.get::<_, i64>(0)).unwrap()), Some(1));
}

#[test]
fn the_wal_does_not_grow_without_bound_with_readers_around() {
    let (_d, p) = db();
    let mut s = Store::open(&p, &KEY).unwrap();
    let pool = s.read_pool().unwrap();
    let blob = "x".repeat(2000);
    let mut peak = 0u64;
    for round in 0..40 {
        s.tx(|c| {
            for i in 0..100 {
                repo::meta_set(c, &format!("k{round}:{i}"), &blob)?;
            }
            Ok(())
        })
        .unwrap();
        pool.with(|c| repo::meta_get(c, "k0:0").unwrap());
        peak = peak.max(wal_len(&p));
    }
    // 8 MB written; autocheckpoint (1000 pages) + journal_size_limit (4 MiB) keep the log bounded.
    assert!(peak < 12 * 1024 * 1024, "wal peaked at {peak} bytes");
    s.checkpoint().unwrap();
    assert!(wal_len(&p) <= 4 * 1024 * 1024, "wal still {} bytes after a checkpoint", wal_len(&p));
}

#[test]
fn a_held_reader_blocks_truncate_but_a_closed_pool_does_not() {
    let (_d, p) = db();
    let mut s = Store::open(&p, &KEY).unwrap();
    s.tx(|c| repo::meta_set(c, "k", "v")).unwrap();
    let pool = s.read_pool().unwrap();
    let (inside, rx) = mpsc::channel();
    std::thread::scope(|sc| {
        let h = sc.spawn(|| {
            pool.with(|c| {
                // A statement mid-flight pins its snapshot.
                let mut st = c.prepare("SELECT key FROM meta").unwrap();
                let mut rows = st.query([]).unwrap();
                let _ = rows.next().unwrap();
                inside.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(400));
            })
        });
        rx.recv().unwrap();
        s.tx(|c| repo::meta_set(c, "k2", "v")).unwrap();
        s.conn().busy_timeout(Duration::ZERO).unwrap();
        assert!(!s.checkpoint_truncate().unwrap(), "a live snapshot should block the truncate");
        s.conn().busy_timeout(Duration::from_secs(5)).unwrap();
        h.join().unwrap();
    });
    assert!(pool.close());
    assert!(s.checkpoint_truncate().unwrap());
    assert_eq!(wal_len(&p), 0);
}

#[test]
fn the_wipe_leaves_nothing_in_the_wal_or_the_free_pages() {
    let (_d, p) = db();
    let mut s = Store::open(&p, &KEY).unwrap();
    let pool = s.read_pool().unwrap();
    let secret = "SECRET-PLAINTEXT-MARKER-".repeat(40);
    s.tx(|c| {
        for i in 0..300 {
            repo::meta_set(c, &format!("m{i}"), &secret)?;
        }
        Ok(())
    })
    .unwrap();
    assert!(pool.with(|c| repo::meta_get(c, "m5").unwrap()).unwrap().is_some());
    assert!(wal_len(&p) > 0 || std::fs::metadata(&p).unwrap().len() > 0);

    assert!(pool.close(), "readers must be quiet before a wipe");
    s.wipe_all(&[]).unwrap();
    pool.reopen();

    assert_eq!(wal_len(&p), 0, "the -wal file must be empty after the wipe");
    let shm = format!("{}-shm", p.display());
    if let Ok(b) = std::fs::read(&shm) {
        // The shared-memory index holds frame numbers, never content, but prove it holds none.
        assert!(!String::from_utf8_lossy(&b).contains("SECRET"));
    }
    // No freed page keeps the old rows: everything was vacuumed away.
    assert_eq!(s.conn().query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert_eq!(pool.with(|c| repo::meta_get(c, "m5").unwrap()).unwrap(), None);
    // Every file on disk is ciphertext: the marker appears in none of them.
    for f in [p.display().to_string(), format!("{}-wal", p.display()), shm] {
        if let Ok(b) = std::fs::read(&f) {
            assert!(!b.windows(6).any(|w| w == b"SECRET"), "{f} still holds the marker");
        }
    }
}
