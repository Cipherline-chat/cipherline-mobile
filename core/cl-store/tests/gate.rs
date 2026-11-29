//! The suspension gate (iOS 0xdead10cc): while raised, nothing opens a database connection.
use cl_store::{repo, Store, StoreError};

const KEY: [u8; 32] = [5; 32];

fn db() -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("g.db");
    (d, p)
}

/// Linux: this process's open descriptors on files named `g.db*` (the kernel's table, not our bookkeeping).
#[cfg(target_os = "linux")]
fn open_db_fds(dir: &std::path::Path) -> usize {
    std::fs::read_dir("/proc/self/fd").unwrap().flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .filter(|t| t.starts_with(dir) && t.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("g.db")))
        .count()
}

#[test]
fn a_raised_gate_refuses_to_reopen_a_closed_store() {
    let (d, p) = db();
    let mut s = Store::open(&p, &KEY).unwrap();
    repo::meta_set(s.conn(), "k", "v").unwrap();
    #[cfg(target_os = "linux")]
    assert!(open_db_fds(d.path()) > 0, "positive control: the probe sees the open file");
    assert!(s.close());
    s.gate().refuse(true);
    assert!(matches!(s.ensure_open(), Err(StoreError::Suspended)), "typed refusal");
    assert!(!s.is_open(), "still closed");
    assert_eq!(s.gate().refusals(), 1);
    // The stand-in answers every query with an error, never with data.
    assert!(repo::meta_get(s.conn(), "k").is_err());
    #[cfg(target_os = "linux")]
    assert_eq!(open_db_fds(d.path()), 0, "no descriptor was opened");
    // Lowering the gate is the only way back.
    s.gate().refuse(false);
    s.ensure_open().unwrap();
    assert_eq!(repo::meta_get(s.conn(), "k").unwrap().as_deref(), Some("v"));
    let _ = d;
}

#[test]
fn a_raised_gate_refuses_every_read_and_parks_nothing() {
    let (d, p) = db();
    let s = Store::open(&p, &KEY).unwrap();
    repo::meta_set(s.conn(), "k", "v").unwrap();
    let pool = s.read_pool().unwrap();
    // Warm: a parked connection exists.
    assert_eq!(pool.with(|c| repo::meta_get(c, "k").unwrap()).unwrap().as_deref(), Some("v"));
    assert_eq!(pool.open_connections(), 1);
    s.gate().refuse(true);
    assert!(pool.with(|c| repo::meta_get(c, "k").unwrap()).is_none(), "a parked connection is not handed out either");
    assert_eq!(pool.open_connections(), 0, "the parked connection was dropped");
    assert!(s.gate().refusals() >= 1);
    s.gate().refuse(false);
    assert_eq!(pool.with(|c| repo::meta_get(c, "k").unwrap()).unwrap().as_deref(), Some("v"), "lowering the gate re-enables reads");
    let _ = d;
}

#[test]
fn a_read_in_flight_when_the_gate_rises_is_not_parked_afterwards() {
    let (d, p) = db();
    let s = Store::open(&p, &KEY).unwrap();
    let pool = s.read_pool().unwrap();
    let gate = s.gate();
    let n = pool.with(|c| { gate.refuse(true); repo::meta_get(c, "k").map(|v| v.is_none()).unwrap() }).unwrap();
    assert!(n);
    assert_eq!(pool.open_connections(), 0, "it closed itself when it finished");
    #[cfg(target_os = "linux")]
    assert_eq!(open_db_fds(d.path()), s_fds(&s, d.path()), "only the writer's descriptors remain");
    let _ = d;
}

#[cfg(target_os = "linux")]
fn s_fds(_s: &Store, dir: &std::path::Path) -> usize { open_db_fds(dir) }

#[test]
fn in_memory_stores_are_never_gated() {
    let mut s = Store::open_in_memory(&KEY).unwrap();
    s.gate().refuse(true);
    s.ensure_open().unwrap();
    repo::meta_set(s.conn(), "k", "v").unwrap();
    assert_eq!(repo::meta_get(s.conn(), "k").unwrap().as_deref(), Some("v"));
}
