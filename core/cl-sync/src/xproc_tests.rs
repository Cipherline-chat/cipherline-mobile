//! ios-nse: the app and its Notification Service Extension are two processes on ONE database file. Two `Engine`s opened on the same
//! path stand in for them here: separate connections, separate in-process gates (`take_gate`), separate memory.
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use cl_store::repo;
use serde_json::json;

use crate::engine::{keys as k, Engine, EngineConfig};
use crate::servers::{Channel, Server, ServerLayout};

const SID: &str = "11111111-1111-4111-8111-111111111111";
const CID: &str = "22222222-2222-4222-8222-222222222222";

fn open(path: &Path, lean: bool) -> Arc<Engine> {
    let e = Engine::open(EngineConfig {
        db_path: Some(path.to_path_buf()),
        db_key: [9; 32],
        api: cl_net::ApiConfig {
            base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(),
            platform: "ios".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![],
        },
        device_name: "test".into(),
        media_dir: None,
    }).unwrap();
    e.set_lean(lean);
    e
}

/// The app's engine and the extension's (lean) engine on one file, signed in, with a DM and a server channel.
fn pair() -> (tempfile::TempDir, Arc<Engine>, Arc<Engine>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.db");
    let app = open(&path, false);
    app.with_store(|s| {
        repo::meta_set(s.conn(), k::USER_ID, "me").unwrap();
        repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap();
        repo::meta_set(s.conn(), k::ACCESS, "A1").unwrap();
        repo::meta_set(s.conn(), k::REFRESH, "R1").unwrap();
    });
    let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 60_000);
    app.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Sage".into()), other_user_id: Some("u2".into()), created_at: at, last_order_at: None, hidden_at: None })).unwrap();
    app.cache_put_pub("servers_cache_v1", &vec![Server { server_id: SID.into(), name: "Srv".into(), ..Default::default() }]).unwrap();
    let ch = Channel { channel_id: CID.into(), server_id: SID.into(), kind: "text".into(), name: "general".into(), unread: 1, mentions: 0, ..Default::default() };
    app.cache_put_pub(&format!("server_layout_v1:{SID}"), &ServerLayout { categories: vec![], channels: vec![ch], ..Default::default() }).unwrap();
    let nse = open(&path, true);
    (dir, app, nse)
}

fn put_msg(e: &Engine, conv: &str, id: &str, author: &str, text: &str, ago: i64) {
    let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - ago);
    e.with_store(|s| repo::insert_message(s.conn(), &repo::Message {
        id: id.into(), conversation_id: conv.into(), author_user_id: Some(author.into()), author_device_id: Some("d".into()),
        kind: "text".into(), content_json: "{}".into(), body_text: Some(text.into()), sent_at: at.clone(), order_at: at,
        status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
    }).unwrap());
}

fn ids(n: &[crate::push::PendingNotification], conv: &str) -> Vec<String> {
    n.iter().filter(|x| x.conversation_id == conv).flat_map(|x| x.lines.iter().map(|l| l.message_id.clone())).collect()
}

/// The race the brief names: the extension's pass and the app's own (background wake / socket) pass both look at the same new
/// message at the same moment. Exactly one of them announces it, every time.
#[test]
fn app_and_extension_racing_announce_each_message_exactly_once() {
    for round in 0..25 {
        let (_d, app, nse) = pair();
        put_msg(&app, "dm1", "d1", "u2", "hello", 2_000);
        put_msg(&app, CID, "c1", "u2", "hello channel", 2_000);
        let gate = Arc::new(std::sync::Barrier::new(4));
        let hs: Vec<_> = [app.clone(), nse.clone(), app.clone(), nse.clone()].into_iter().map(|e| {
            let g = gate.clone();
            std::thread::spawn(move || { g.wait(); e.take_notifications() })
        }).collect();
        let all: Vec<_> = hs.into_iter().flat_map(|h| h.join().unwrap()).collect();
        assert_eq!(all.iter().filter(|x| x.conversation_id == "dm1").count(), 1, "round {round}: one DM banner across both processes");
        assert_eq!(all.iter().filter(|x| x.conversation_id == CID).count(), 1, "round {round}: one channel banner across both processes");
    }
}

/// The extension announced; a later pass in the app (the socket's `MessagesChanged`, a foreground return) finds nothing to repeat,
/// and a message that arrives afterwards is announced by whichever process looks next.
#[test]
fn what_the_extension_announced_is_not_repeated_by_the_app() {
    let (_d, app, nse) = pair();
    put_msg(&app, "dm1", "d1", "u2", "first", 5_000);
    assert_eq!(ids(&nse.take_notifications(), "dm1"), vec!["d1"]);
    assert!(app.take_notifications().iter().all(|x| x.conversation_id != "dm1"), "the app must not post d1 again");
    put_msg(&app, "dm1", "d2", "u2", "second", 1_000);
    let n = app.take_notifications();
    assert_eq!(n.iter().filter(|x| x.conversation_id == "dm1").map(|x| x.count).sum::<u32>(), 1, "only the new message counts");
    assert!(nse.take_notifications().iter().all(|x| x.conversation_id != "dm1"));
}

/// A pass that loses the race for a chat looks again (bounded) instead of dropping what arrived after the winner's cursor.
#[test]
fn the_losing_pass_still_announces_what_arrived_after_the_winners_cursor() {
    let (_d, app, nse) = pair();
    put_msg(&app, "dm1", "d1", "u2", "first", 5_000);
    // The extension read the cursor (none) and announced d1 ...
    let first = nse.take_notifications();
    assert_eq!(ids(&first, "dm1"), vec!["d1"]);
    // ... then d2 lands and the app runs: its round sees d2 past the moved cursor, claims it, announces it once.
    put_msg(&app, "dm1", "d2", "u2", "second", 1_000);
    let n = app.take_notifications();
    let dm: Vec<_> = n.iter().filter(|x| x.conversation_id == "dm1").collect();
    assert_eq!(dm.len(), 1);
    assert_eq!(dm[0].count, 1);
    assert_eq!(dm[0].lines.last().map(|l| l.message_id.as_str()), Some("d2"));
}

// ── call content hand-over ─────────────────────────────────────────────────────────────

fn key_b64() -> String { cl_crypto::encoding::b64(&[7u8; 32]) }

#[test]
fn a_call_key_the_extension_pulled_reaches_the_apps_key_store() {
    let (_d, app, nse) = pair();
    let rotates = cl_crypto::time::to_iso(cl_net::api::now_ms() + 9 * 60_000);
    let content = json!({ "type": "call_key", "call_id": "call-1", "epoch": 1, "e2ee_key_b64": key_b64(), "key_id": "initial", "rotates_at": rotates });
    // The lean engine (extension) hands it over instead of acting on it: its own key store stays empty.
    nse.handoff_call_content("dm1", "u2", "dev-u2", &content);
    assert!(nse.call_key("dm1", "call-1").is_none());
    assert!(app.call_key("dm1", "call-1").is_none(), "not replayed yet");
    // The replay rings (it spawns the ring's staleness check), so it runs inside a runtime, as it does in the app.
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let _g = rt.enter();
    assert_eq!(app.import_handoff_calls(), 1);
    let k = app.call_key("dm1", "call-1").expect("the app now holds the key");
    assert_eq!(k.epoch, 1);
    // Replayed exactly once (the row is gone).
    assert_eq!(app.import_handoff_calls(), 0);
}

#[test]
fn an_expired_hand_over_is_dropped_and_the_extension_never_replays() {
    let (_d, app, nse) = pair();
    let content = json!({ "type": "call_key", "call_id": "call-2", "epoch": 1, "e2ee_key_b64": key_b64() });
    let old = cl_net::api::now_ms() - crate::xproc::CALL_HANDOFF_TTL_MS - 1_000;
    let v = json!({ "c": "dm1", "u": "u2", "d": "dev-u2", "content": content, "at": old });
    app.with_store(|s| repo::meta_set(s.conn(), &format!("xproc_call:{old:013}:x"), &v.to_string())).unwrap();
    assert_eq!(nse.import_handoff_calls(), 0, "a lean engine never replays");
    assert_eq!(app.import_handoff_calls(), 0, "too old: dropped");
    assert!(app.call_key("dm1", "call-2").is_none());
    assert!(app.with_read(|s| repo::meta_with_prefix(s.conn(), "xproc_call:")).unwrap().is_empty());
}

// ── what changed ─────────────────────────────────────────────────────────────────────────

#[test]
fn the_app_rereads_the_chats_the_extension_changed() {
    let (_d, app, nse) = pair();
    let mut rx = app.subscribe();
    nse.emit(crate::engine::EngineEvent::MessagesChanged(vec!["dm1".into()]));
    nse.emit(crate::engine::EngineEvent::ConversationsChanged);
    nse.finish_lean_pass();
    assert!(app.adopt_external_changes());
    let mut got = Vec::new();
    while let Ok(e) = rx.try_recv() { got.push(format!("{e:?}")); }
    assert!(got.iter().any(|e| e.contains("MessagesChanged") && e.contains("dm1")), "{got:?}");
    assert!(got.iter().any(|e| e.contains("ConversationsChanged")));
    assert!(!app.adopt_external_changes(), "consumed once");
}

// ── refresh token ────────────────────────────────────────────────────────────────────────

#[test]
fn the_refresh_lease_is_exclusive_and_expires() {
    let (_d, app, nse) = pair();
    assert!(nse.try_refresh_lease());
    assert!(!app.try_refresh_lease(), "held by the extension");
    assert!(nse.try_refresh_lease(), "re-entrant for its holder");
    nse.release_refresh_lease();
    assert!(app.try_refresh_lease());
    app.release_refresh_lease();
    // A holder that died: its lease runs out.
    let dead = format!("ghost:{}", cl_net::api::now_ms() - 1);
    app.with_store(|s| repo::meta_set(s.conn(), "token_refresh_lease", &dead)).unwrap();
    assert!(nse.try_refresh_lease());
}

#[test]
fn both_processes_see_the_pair_either_one_stored() {
    let (_d, app, nse) = pair();
    assert_eq!(nse.stored_tokens().flatten().map(|p| p.refresh), Some("R1".into()));
    app.with_store(|s| { repo::meta_set(s.conn(), k::ACCESS, "A2").unwrap(); repo::meta_set(s.conn(), k::REFRESH, "R2").unwrap(); });
    assert_eq!(nse.stored_tokens().flatten().map(|p| p.refresh), Some("R2".into()));
    // Signed out in the app: the extension must not refresh at all; the app itself just "cannot say".
    app.with_store(|s| { repo::meta_delete(s.conn(), k::ACCESS).unwrap(); repo::meta_delete(s.conn(), k::REFRESH).unwrap(); });
    assert_eq!(nse.stored_tokens(), Some(None));
    assert_eq!(app.stored_tokens(), None);
}

// ── suspension ───────────────────────────────────────────────────────────────────────────

/// Linux: the database files this process has open right now (fd -> path under /proc/self/fd), so "closed" is proven against the
/// kernel's table, not the Rust bookkeeping. Another form of "no lock": a closed fd drops every POSIX lock taken through it.
#[cfg(target_os = "linux")]
fn open_db_fds(dir: &Path) -> Vec<String> {
    let mut v = Vec::new();
    for e in std::fs::read_dir("/proc/self/fd").unwrap().flatten() {
        if let Ok(t) = std::fs::read_link(e.path()) {
            if t.starts_with(dir) && t.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("core.db")) {
                v.push(t.display().to_string());
            }
        }
    }
    v
}

/// One signed-in app engine alone on its file (the fd probe must not see the other process's connections).
fn solo() -> (tempfile::TempDir, Arc<Engine>) {
    let (d, app, nse) = pair();
    drop(nse);
    (d, app)
}

fn dir_of(app: &Engine) -> std::path::PathBuf { app.cfg.db_path.as_ref().unwrap().parent().unwrap().to_path_buf() }

#[test]
fn suspend_closes_the_writer_and_every_reader() {
    let (_d, app) = solo();
    // Warm the pool: the app is running normally, so readers and the writer are open.
    for _ in 0..4 { assert!(app.with_read(|s| repo::meta_get(s.conn(), k::USER_ID)).unwrap().is_some()); }
    assert!(app.db_connections_open());
    #[cfg(target_os = "linux")]
    assert!(!open_db_fds(&dir_of(&app)).is_empty(), "positive control: the fd probe sees an open database");

    assert!(app.suspend_db(2_000), "everything closed");
    assert!(app.db_suspended());
    assert!(!app.db_connections_open(), "no writer, no reader");
    #[cfg(target_os = "linux")]
    assert_eq!(open_db_fds(&dir_of(&app)), Vec::<String>::new(), "no fd on core.db / -wal / -shm: no file lock can remain");
}

#[test]
fn suspend_twice_is_harmless_and_access_while_suspended_is_refused_not_reopened() {
    let (_d, app) = solo();
    assert!(app.suspend_db(1_000));
    assert!(app.suspend_db(1_000), "idempotent: already closed");
    let (before, refused_before) = (app.db_reopens(), app.db_refusals());
    // A write while suspended FAILS FAST and opens nothing.
    assert!(app.with_store(|s| repo::meta_set(s.conn(), "q", "1")).is_err(), "no write while suspended");
    // A read fails too (it is NOT served by a lazily reopened connection, and not by an empty "nothing there").
    assert!(app.with_read(|s| repo::meta_get(s.conn(), k::USER_ID)).is_err(), "no read while suspended");
    assert_eq!(app.db_reopens(), before, "nothing reopened the writer");
    assert_eq!(app.readers.as_ref().unwrap().open_connections(), 0, "nothing opened a reader");
    assert!(app.db_refusals() > refused_before, "the attempts were counted");
    assert!(!app.db_connections_open());
    #[cfg(target_os = "linux")]
    assert_eq!(open_db_fds(&dir_of(&app)), Vec::<String>::new(), "not one descriptor, not even transiently left");
}

#[test]
fn every_kind_of_access_is_refused_while_suspended() {
    // The shapes the crash logs showed: a badge count, a settings read behind a server channel tree, the key waits, a periodic setting.
    let (_d, app) = solo();
    assert!(app.suspend_db(1_000));
    let _ = app.app_badge_count();
    let _ = app.setting("anything");
    let _ = app.servers();
    let _ = app.user_id();
    assert!(!app.db_connections_open(), "none of them opened the database");
    #[cfg(target_os = "linux")]
    assert_eq!(open_db_fds(&dir_of(&app)), Vec::<String>::new());
    assert!(app.db_refusals() >= 4, "each one was refused ({})", app.db_refusals());
}

#[test]
fn only_an_explicit_resume_reenables_access() {
    let (_d, app, nse) = pair();
    assert!(app.suspend_db(1_000));
    // Time passing, other work, another process writing: nothing lifts the gate by itself.
    nse.with_store(|s| repo::meta_set(s.conn(), "from_nse", "1")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(app.with_read(|s| repo::meta_get(s.conn(), "from_nse")).is_err());
    assert!(app.db_suspended());
    let reopens = app.db_reopens();
    app.resume_db();
    assert!(!app.db_suspended());
    // Back to normal: writes, reads, warm connections kept, and the other process's write is visible.
    app.with_store(|s| repo::meta_set(s.conn(), "r", "1")).unwrap();
    assert_eq!(app.db_reopens(), reopens + 1, "reopened once, on use");
    assert_eq!(app.with_read(|s| repo::meta_get(s.conn(), "r")).unwrap().as_deref(), Some("1"));
    assert_eq!(app.with_read(|s| repo::meta_get(s.conn(), "from_nse")).unwrap().as_deref(), Some("1"));
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(app.db_connections_open(), "not suspended: warm connections are kept");
    assert_eq!(nse.with_store(|s| repo::meta_get(s.conn(), "r")).unwrap().as_deref(), Some("1"));
}

#[test]
fn db_refuse_is_the_instant_form_without_io() {
    let (_d, app) = solo();
    assert!(app.db_connections_open());
    app.db_refuse(true);
    assert!(app.db_suspended());
    // Nothing was closed by the flip itself (that is `suspend_db`'s job)...
    assert!(app.db_connections_open());
    // ...but nothing new can open, and what finishes now closes itself.
    assert!(app.suspend_db(1_000));
    assert!(!app.db_connections_open());
    app.db_refuse(false);
    assert_eq!(app.with_read(|s| repo::meta_get(s.conn(), k::USER_ID)).unwrap().as_deref(), Some("me"));
}

#[test]
fn suspend_waits_for_a_running_transaction_and_loses_nothing() {
    let (_d, app, _nse) = pair();
    let a2 = app.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let w = std::thread::spawn(move || {
        a2.with_store(|s| {
            started_tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300)); // a slow write holding the writer
            repo::meta_set(s.conn(), "slow", "done")
        }).unwrap();
    });
    started_rx.recv().unwrap();
    let t0 = std::time::Instant::now();
    assert!(app.suspend_db(3_000), "closed once the writer was free");
    assert!(t0.elapsed() >= std::time::Duration::from_millis(150), "it waited for the transaction ({:?})", t0.elapsed());
    w.join().unwrap();
    app.resume_db();
    assert_eq!(app.with_store(|s| repo::meta_get(s.conn(), "slow")).unwrap().as_deref(), Some("done"), "the write that was running committed");
}

#[test]
fn a_zero_wait_suspend_never_blocks_and_the_busy_guard_closes_the_writer_as_it_drops() {
    let (_d, app) = solo();
    let a2 = app.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let w = std::thread::spawn(move || a2.with_store(|s| {
        started_tx.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        repo::meta_set(s.conn(), "x", "1")
    }).unwrap());
    started_rx.recv().unwrap();
    let t0 = std::time::Instant::now();
    assert!(!app.suspend_db(0), "the writer is busy: not closed yet");
    assert!(t0.elapsed() < std::time::Duration::from_millis(100), "the expiry-handler form does not wait ({:?})", t0.elapsed());
    // A NEW access while that transaction runs is refused too (it would only reopen what is about to close).
    assert!(app.with_read(|s| repo::meta_get(s.conn(), k::USER_ID)).is_err());
    w.join().unwrap();
    // No timer: the guard closed the connection in the same breath as it released the lock.
    assert!(!app.db_connections_open(), "closed the moment the transaction finished");
    #[cfg(target_os = "linux")]
    assert_eq!(open_db_fds(&dir_of(&app)), Vec::<String>::new());
    app.resume_db();
    assert_eq!(app.with_store(|s| repo::meta_get(s.conn(), "x")).unwrap().as_deref(), Some("1"), "the interrupted write committed");
}

#[test]
fn concurrent_suspend_and_resume_under_load_is_safe() {
    let (_d, app) = solo();
    let stop = Arc::new(AtomicBool::new(false));
    let mut hs = Vec::new();
    for t in 0..4 {
        let (a, stop) = (app.clone(), stop.clone());
        hs.push(std::thread::spawn(move || {
            let (mut ok, mut refused) = (0u32, 0u32);
            while !stop.load(Ordering::SeqCst) {
                if t % 2 == 0 {
                    match a.with_store(|s| repo::meta_set(s.conn(), &format!("w{t}"), &ok.to_string())) { Ok(()) => ok += 1, Err(_) => refused += 1 }
                } else {
                    match a.with_read(|s| repo::meta_get(s.conn(), k::USER_ID)) {
                        // Either the real answer or a failure: NEVER an empty / half-open "nothing there".
                        Ok(v) => { assert_eq!(v.as_deref(), Some("me"), "never an empty or half-open database"); ok += 1 }
                        Err(_) => refused += 1,
                    }
                }
            }
            (ok, refused)
        }));
    }
    for i in 0..60 {
        if i % 2 == 0 { app.suspend_db(500); } else { app.resume_db(); }
        std::thread::sleep(std::time::Duration::from_millis(7));
    }
    stop.store(true, Ordering::SeqCst);
    let (ok, refused) = hs.into_iter().map(|h| h.join().unwrap()).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    assert!(ok > 50, "the workers made progress while resumed ({ok})");
    assert!(refused > 0, "and were refused while suspended ({refused})");
    assert!(app.suspend_db(2_000));
    assert!(!app.db_connections_open(), "after the last suspension nothing is open, whatever raced it");
    #[cfg(target_os = "linux")]
    assert_eq!(open_db_fds(&dir_of(&app)), Vec::<String>::new());
    app.resume_db();
    assert_eq!(app.with_store(|s| repo::meta_get(s.conn(), k::USER_ID)).unwrap().as_deref(), Some("me"));
}

// ── engine-level work stops while the gate is up ────────────────────────────────────

#[test]
fn background_work_does_not_start_while_suspended_and_is_made_up_on_resume() {
    let (_d, app) = solo();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    app.set_runtime_handle(rt.handle().clone());
    assert!(app.suspend_db(1_000));
    // The shapes the crash logs showed, plus the pull / send / wake entry points.
    rt.block_on(async {
        let out = app.drain().await.unwrap();
        assert_eq!(out.fetched, 0, "no pull from a suspended process");
        app.flush_outbox().await;
        assert!(app.on_wake().await.is_err(), "a wake outside a window is refused");
    });
    assert!(!app.sweep_allowed(), "periodic sweeps wait");
    app.on_gateway_event(cl_net::GatewayEvent::Event { name: "message:new".into(), data: json!({}) });
    assert!(!app.db_connections_open(), "none of that opened the database");
    #[cfg(target_os = "linux")]
    assert_eq!(open_db_fds(&dir_of(&app)), Vec::<String>::new());
    assert!(app.db_missed.load(Ordering::SeqCst), "the skipped work is remembered");
    app.resume_db();
    assert!(!app.db_missed.load(Ordering::SeqCst), "and made up once on resume");
}

#[test]
fn the_other_process_keeps_working_while_the_app_is_closed() {
    let (_d, app, nse) = pair();
    assert!(app.suspend_db(1_000));
    nse.with_store(|s| repo::meta_set(s.conn(), "from_nse", "1")).unwrap();
    // The app is suspended: it cannot look (refused, not a lazy reopen) ...
    assert!(app.with_read(|s| repo::meta_get(s.conn(), "from_nse")).is_err());
    // ... and sees what the extension wrote while it held nothing as soon as it resumes.
    app.resume_db();
    assert_eq!(app.with_read(|s| repo::meta_get(s.conn(), "from_nse")).unwrap().as_deref(), Some("1"));
}

#[test]
fn a_lean_engine_never_flushes_the_outbox() {
    let (_d, _app, nse) = pair();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    // Returns at once (no network attempt to the dead 127.0.0.1:1 API, no gate taken).
    rt.block_on(async { tokio::time::timeout(std::time::Duration::from_millis(200), nse.flush_outbox()).await }).expect("lean flush is a no-op");
}

// ── ios-stability: a send interrupted by suspension / a kill is resumed ───────────────────────────────

fn pending_orphan(app: &Engine, id: &str) {
    app.with_store(|s| {
        repo::ensure_conversation(s.conn(), "c1", "2026-11-27T00:00:00.000Z").unwrap();
        repo::insert_message(s.conn(), &repo::Message {
            id: id.into(), conversation_id: "c1".into(), author_user_id: Some("me".into()), author_device_id: Some("d".into()), kind: "text".into(),
            content_json: "{\"type\":\"text\",\"text\":\"hi\"}".into(), body_text: Some("hi".into()), sent_at: "2026-11-27T00:00:00.000Z".into(),
            order_at: "2026-11-27T00:00:00.000Z".into(), status: "pending".into(), edited_at: None, deleted: false, placeholder: false, saved: false,
            reply_to_id: None,
        }).unwrap();
    });
}

#[test]
fn an_unsent_message_with_no_queue_entry_is_queued_again_once() {
    let (_d, app) = solo();
    pending_orphan(&app, "m1");
    assert_eq!(app.with_read(|s| repo::outbox_next_due(s.conn())).unwrap(), None);
    app.requeue_orphan_sends();
    assert!(app.with_read(|s| repo::outbox_item(s.conn(), "m1")).unwrap().is_some(), "queued again");
    app.requeue_orphan_sends();
    let n: i64 = app.with_read(|s| s.conn().query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get(0)).unwrap());
    assert_eq!(n, 1, "never twice");
}

#[test]
fn a_flush_cut_short_by_the_gate_is_made_up_on_resume() {
    let (_d, app) = solo();
    pending_orphan(&app, "m2");
    app.with_store(|s| repo::outbox_put(s.conn(), &repo::OutboxItem { id: "m2".into(), conversation_id: "c1".into(), content_json: "{}".into(), sent_at: "x".into(), attempts: 3 }, 0)).unwrap();
    app.with_store(|s| repo::outbox_failed(s.conn(), "m2", cl_net::api::now_ms())).unwrap();
    assert!(app.with_read(|s| repo::outbox_next_due(s.conn())).unwrap().unwrap() > cl_net::api::now_ms() + 1_000, "backing off");
    assert!(app.suspend_db(1_000));
    // The pass that meets the gate remembers it was unfinished (and sends nothing).
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(app.flush_outbox());
    assert!(app.db_missed.load(std::sync::atomic::Ordering::SeqCst), "flush noted it was cut short");
    app.resume_db();
    let due = app.with_read(|s| repo::outbox_next_due(s.conn())).unwrap().unwrap();
    assert!(due <= cl_net::api::now_ms(), "the back-off was cleared by the resume: due now, not in minutes");
}
