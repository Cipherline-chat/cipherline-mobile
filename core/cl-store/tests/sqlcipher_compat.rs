//! Databases written by a SHIPPED build (SQLCipher 4.19.0, the 0.2.0 store release) must still open with the bundled
//! SQLCipher this build links. Fixtures: `tests/fixtures/sqlcipher-4.19/` (see its README). Each test copies them into a
//! temp dir first: `Store::open` writes (journal mode, migrations), and the fixtures must stay byte-identical.
use cl_store::repo;
use cl_store::{Store, StoreError};
use std::path::{Path, PathBuf};

/// The raw key the generator used (`gen_fixture.rs.txt`).
const KEY: [u8; 32] = *b"cl-fixture-key-sqlcipher-4.19.0!";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sqlcipher-4.19").join(name)
}

fn copy_into(dir: &Path, names: &[&str]) -> PathBuf {
    for n in names {
        std::fs::copy(fixture(n), dir.join(n)).unwrap();
    }
    dir.join(names[0])
}

fn cipher_version(s: &Store) -> String {
    s.conn().query_row("PRAGMA cipher_version", [], |r| r.get(0)).unwrap()
}

#[test]
fn linked_sqlcipher_is_newer_than_the_fixtures() {
    // Positive control: without this the tests below could pass by opening the fixtures with the very version that wrote them.
    let s = Store::open_in_memory(&[1; 32]).unwrap();
    let v = cipher_version(&s);
    assert!(v.starts_with("4.20."), "linked SQLCipher is {v}");
    let sqlite: String = s.conn().query_row("SELECT sqlite_version()", [], |r| r.get(0)).unwrap();
    assert_eq!(sqlite, "3.54.1");
}

#[test]
fn store_written_by_sqlcipher_4_19_opens_reads_and_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_into(dir.path(), &["store_v419.db"]);
    {
        let s = Store::open(&path, &KEY).unwrap();
        assert_eq!(repo::meta_get(s.conn(), "fixture_cipher_version").unwrap().as_deref(), Some("4.19.0 community"));
        assert_eq!(repo::meta_get(s.conn(), "user_id").unwrap().as_deref(), Some("fixture-user"));
        let user_version: i64 = s.conn().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(user_version, cl_store::migrations::SCHEMA_VERSION, "migrated (or already current) after open");
        let ids: Vec<String> = repo::messages(s.conn(), "c1", 100).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids.len(), 50);
        let m = repo::message(s.conn(), "m07").unwrap().unwrap();
        assert_eq!(m.body_text.as_deref(), Some("hello 7 ünï€ode"));
        let ok: String = s.conn().query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(ok, "ok");
        let mut st = s.conn().prepare("PRAGMA cipher_integrity_check").unwrap();
        let errors: Vec<String> = st.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        assert!(errors.is_empty(), "every page's HMAC verifies: {errors:?}");
        drop(st);
        // Write with the new library, then reopen.
        let mut m2 = m.clone();
        m2.id = "new-after-upgrade".into();
        m2.order_at = "2026-11-02T00:00:00.000Z".into();
        assert!(repo::insert_message(s.conn(), &m2).unwrap());
    }
    let s = Store::open(&path, &KEY).unwrap();
    assert!(repo::message(s.conn(), "new-after-upgrade").unwrap().is_some());
    // Still encrypted on disk, and the key still matters.
    assert!(!std::fs::read(&path).unwrap().starts_with(b"SQLite format 3"));
    drop(s);
    assert!(matches!(Store::open(&path, &[0; 32]), Err(StoreError::BadKey)));
}

#[test]
fn wal_written_by_sqlcipher_4_19_is_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_into(dir.path(), &["store_v419_crash.db", "store_v419_crash.db-wal"]);
    let s = Store::open(&path, &KEY).unwrap();
    assert!(repo::message(s.conn(), "main0").unwrap().is_some());
    assert!(repo::message(s.conn(), "wal1").unwrap().is_some(), "the row that only the 4.19 WAL holds");
    let ok: String = s.conn().query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(ok, "ok");

    // Control: the same main file WITHOUT its WAL lacks that row, so the WAL really was read above.
    let dir2 = tempfile::tempdir().unwrap();
    let bare = copy_into(dir2.path(), &["store_v419_crash.db"]);
    let s2 = Store::open(&bare, &KEY).unwrap();
    assert!(repo::message(s2.conn(), "main0").unwrap().is_some());
    assert!(repo::message(s2.conn(), "wal1").unwrap().is_none());
}

#[test]
fn react_native_sqlcipher_4_passphrase_database_still_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = copy_into(dir.path(), &["rn_compat4.db"]);
    let c = Store::open_foreign_readonly(&path, "rn-fixture-passphrase").unwrap();
    let v: String = c.query_row("SELECT v FROM kv WHERE k = 'identity'", [], |r| r.get(0)).unwrap();
    assert_eq!(v, "rn-identity-marker");
    drop(c);
    assert!(matches!(Store::open_foreign_readonly(&path, "wrong-passphrase"), Err(StoreError::BadKey)));
}
