//! Read-only connections for UI queries.
//!
//! The database is in WAL mode, so a second connection can read while the sync engine's writer
//! holds an open transaction: readers see the last COMMITTED state and never wait for the
//! writer. Before this pool every UI read took the same `Mutex<Store>` as the sync engine, so a
//! big drain (first minute after sign-in, history sync, a server join) stalled whichever screen
//! happened to ask for data.
//!
//! Rules this module keeps:
//! - Same SQLCipher key as the writer (raw key, no KDF), `PRAGMA query_only = ON`: a stray write
//!   through a reader fails loudly instead of racing the writer.
//! - Never creates the file (`SQLITE_OPEN_CREATE` is not set) — if the database is gone the
//!   caller falls back to the writer.
//! - Read-your-own-writes: a reader starts a fresh snapshot per statement (no transaction is ever
//!   held between calls), and WAL makes a commit visible to every statement that STARTS after the
//!   commit returned. So "write, then read" on one logical flow always sees the write.
//!   What a reader does NOT see is a transaction still in flight on the writer — which is the
//!   point: the engine emits its `…Changed` events only after the commit.
//! - Lifecycle: [`ReadPool::close`] drops every idle connection and waits for the checked-out
//!   ones (wipe / re-key / shutdown). While closed, [`ReadPool::with`] returns `None` and the
//!   caller reads through the writer instead, so a reader can never outlive the data it was
//!   allowed to see (a held read snapshot would also stop `wal_checkpoint(TRUNCATE)` from
//!   emptying the WAL).
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use zeroize::Zeroizing;

use crate::{DbGate, Result, StoreError};

/// Idle connections kept warm. Opening one costs ~1 ms (raw key, no KDF), so a small pool is
/// plenty; extra concurrent readers open transient connections that are dropped on return.
const KEEP_IDLE: usize = 3;
/// How long `close` waits for in-flight reads before giving up (a read is milliseconds).
const CLOSE_WAIT: Duration = Duration::from_secs(5);
const READER_BUSY_MS: u64 = 5_000;

struct State {
    idle: Vec<Connection>,
    closed: bool,
    inflight: usize,
}

pub struct ReadPool {
    path: PathBuf,
    key: Zeroizing<[u8; 32]>,
    state: Mutex<State>,
    cv: Condvar,
    /// While raised: no connection is opened and none is parked (0xdead10cc, see `gate`).
    gate: Arc<DbGate>,
}

/// What a UI read closure gets: the connection, however it was obtained (a pooled reader, or the
/// writer when there is no pool). `conn()` mirrors `Store::conn()` so repository functions are
/// called the same way from either.
pub struct Reader<'a> {
    conn: &'a Connection,
}

impl<'a> Reader<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }
    pub fn conn(&self) -> &Connection {
        self.conn
    }
}

impl ReadPool {
    pub(crate) fn new(path: &Path, key: &[u8; 32], gate: Arc<DbGate>) -> Self {
        Self {
            path: path.to_path_buf(),
            key: Zeroizing::new(*key),
            state: Mutex::new(State { idle: Vec::new(), closed: false, inflight: 0 }),
            cv: Condvar::new(),
            gate,
        }
    }

    /// Test hook: a pool for an arbitrary path/key (e.g. a wrong key).
    #[doc(hidden)]
    pub fn for_tests(path: &Path, key: &[u8; 32]) -> Self {
        Self::new(path, key, Arc::new(DbGate::new()))
    }

    fn open_one(&self) -> Result<Connection> {
        if self.gate.is_refused() {
            self.gate.note_refusal();
            return Err(StoreError::Suspended);
        }
        let conn = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        let mut hex = Zeroizing::new(String::with_capacity(64));
        for b in self.key.iter() {
            hex.push_str(&format!("{b:02x}"));
        }
        let pragma = Zeroizing::new(format!("PRAGMA key = \"x'{}'\";", hex.as_str()));
        crate::key_connection(&conn, &pragma)?;
        conn.busy_timeout(Duration::from_millis(READER_BUSY_MS))?;
        conn.set_prepared_statement_cache_capacity(64);   // see Store::setup
        if conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_err() {
            return Err(StoreError::BadKey);
        }
        conn.execute_batch("PRAGMA query_only = ON; PRAGMA temp_store = MEMORY;")?;
        Ok(conn)
    }

    /// Run `f` on a read-only connection. `None` = no reader available (pool closed, or the file
    /// could not be opened): the caller must read through the writer.
    pub fn with<T>(&self, f: impl FnOnce(&Connection) -> T) -> Option<T> {
        let pooled = {
            let mut s = self.state.lock().unwrap();
            if s.closed {
                return None;
            }
            // Suspended: not even a parked connection is handed out (the checked test is under the state lock, the same lock `drain`
            // takes, so a read is either fully before the drain or refused).
            if self.gate.is_refused() {
                s.idle.clear();
                self.gate.note_refusal();
                return None;
            }
            s.inflight += 1;
            s.idle.pop()
        };
        let conn = match pooled {
            Some(c) => Some(c),
            None => self.open_one().ok(),
        };
        let Some(conn) = conn else {
            self.release(None);
            return None;
        };
        let out = f(&conn);
        self.release(Some(conn));
        Some(out)
    }

    fn release(&self, conn: Option<Connection>) {
        let mut s = self.state.lock().unwrap();
        s.inflight -= 1;
        if let Some(c) = conn {
            if !s.closed && !self.gate.is_refused() && s.idle.len() < KEEP_IDLE {
                s.idle.push(c);
            }
        }
        self.cv.notify_all();
    }

    /// Close every connection: idle ones now, in-flight ones as they return. Blocks (bounded)
    /// until none is checked out, so on return no reader holds a snapshot. Returns whether the
    /// pool is fully quiet. Reads made while closed go through the writer.
    pub fn close(&self) -> bool {
        let mut s = self.state.lock().unwrap();
        s.closed = true;
        s.idle.clear();
        let deadline = Instant::now() + CLOSE_WAIT;
        while s.inflight > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            s = self.cv.wait_timeout(s, left).unwrap().0;
        }
        true
    }

    /// Close every idle connection now and wait (bounded by `wait`) for checked-out ones to come back, without refusing new reads.
    /// Returns whether no reader was left checked out.
    pub fn drain(&self, wait: Duration) -> bool {
        let mut s = self.state.lock().unwrap();
        s.idle.clear();
        let deadline = Instant::now() + wait;
        while s.inflight > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            s = self.cv.wait_timeout(s, left).unwrap().0;
        }
        true
    }

    /// Connections this pool currently has open (idle + checked out). Tests / diagnostics.
    pub fn open_connections(&self) -> usize {
        let s = self.state.lock().unwrap();
        s.idle.len() + s.inflight
    }

    /// Allow readers again (connections are opened lazily on the next read).
    pub fn reopen(&self) {
        self.state.lock().unwrap().closed = false;
    }

    pub fn is_closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }
}
