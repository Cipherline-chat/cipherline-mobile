//! The on-device database: SQLCipher (AES-256, page-level), opened with a RAW 32-byte key.
//!
//! The key never comes from a passphrase. The platform generates it once, wraps it with the
//! Android Keystore / iOS Keychain, and hands the unwrapped bytes to [`Store::open`] for the
//! life of the open database. A raw key skips SQLCipher's 256 000-round PBKDF2, which is what
//! took the React Native app's open from ~239 ms down to ~1 ms.
//!
//! Every repository function takes `&Connection`, so the same code runs inside a transaction
//! (`rusqlite::Transaction` derefs to `Connection`): a pulled page is persisted in ONE
//! transaction and acknowledged to the server only after it commits.
pub mod drafts;
pub mod gate;
pub mod migrations;
pub mod own;
pub mod read;
pub mod repo;

use rusqlite::Connection;
use zeroize::Zeroizing;

pub use rusqlite;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Wrong key, or the file is not a database we wrote. Never "corrupt" — a wrong key and a
    /// damaged file are indistinguishable to SQLCipher, and only the caller can tell which.
    #[error("the database could not be opened with this key")]
    BadKey,
    #[error("database newer than this app (schema {found}, this build knows {known})")]
    TooNew { found: i64, known: i64 },
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error("{0}")]
    Invalid(String),
    /// The process is suspending or suspended (iOS 0xdead10cc): no database connection is opened until `resume`.
    #[error("the database is suspended (the app is in the background)")]
    Suspended,
}

pub type Result<T> = std::result::Result<T, StoreError>;

pub use gate::DbGate;
pub use read::{ReadPool, Reader};

pub struct Store {
    /// `None` only after [`Store::close`] (file databases): no file descriptor, so no SQLite file lock, is held by this handle.
    conn: Option<Connection>,
    /// What [`Store::conn`] hands out while the file is closed (an empty in-memory database: every query on it FAILS, nothing is read
    /// or written, and no file is touched). The owner reopens before use ([`Store::reopen`]); this only keeps a missed reopen from
    /// being a crash.
    dead: Option<Connection>,
    /// File databases only: where to open read-only siblings, and with which key.
    file: Option<(std::path::PathBuf, Zeroizing<[u8; 32]>)>,
    /// The file really is in WAL mode (concurrent readers are possible).
    wal: bool,
    /// "No new connections now" (see [`gate`]): shared with the engine's read pool and its suspension switch.
    gate: std::sync::Arc<DbGate>,
}

/// WAL is auto-checkpointed every this many pages (~4 MiB at 4 KiB pages)…
const WAL_AUTOCHECKPOINT_PAGES: i64 = 1000;
/// …and after a checkpoint resets the log the file is truncated to at most this size, so the -wal
/// file does not stay as large as the biggest burst it ever held.
const WAL_SIZE_LIMIT_BYTES: i64 = 4 * 1024 * 1024;

/// Run the `PRAGMA key` statement under a process-wide lock (see `Store::setup`): every connection, writer or reader.
pub(crate) fn key_connection(conn: &Connection, pragma: &str) -> Result<()> {
    static KEYING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = KEYING.lock().unwrap_or_else(|e| e.into_inner());
    conn.execute_batch(pragma)?;
    Ok(())
}

impl Store {
    /// Open (creating if absent) the database at `path` with a raw 32-byte key, then migrate.
    pub fn open(path: &std::path::Path, key: &[u8; 32]) -> Result<Self> {
        let mut s = Self::setup(Connection::open(path)?, key)?;
        s.file = Some((path.to_path_buf(), Zeroizing::new(*key)));
        Ok(s)
    }

    /// Open ANOTHER app's SQLCipher 4 database READ-ONLY with a text passphrase (the React
    /// Native import). Never creates, migrates or writes the file. `passphrase` is used
    /// exactly as `sqlite3_key` takes it (SQLCipher runs its own PBKDF2).
    pub fn open_foreign_readonly(path: &std::path::Path, passphrase: &str) -> Result<Connection> {
        use rusqlite::OpenFlags;
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        if passphrase.contains('\'') {
            return Err(StoreError::Invalid("passphrase".into()));
        }
        let pragma = Zeroizing::new(format!("PRAGMA cipher_compatibility = 4; PRAGMA key = '{passphrase}';"));
        conn.execute_batch(&pragma)?;
        if conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_err() {
            return Err(StoreError::BadKey);
        }
        Ok(conn)
    }

    /// An encrypted in-memory database, for tests and the headless tools.
    pub fn open_in_memory(key: &[u8; 32]) -> Result<Self> {
        Self::setup(Connection::open_in_memory()?, key)
    }

    /// Key a fresh connection and apply the per-connection pragmas. Returns the journal mode the file answered with.
    fn configure(conn: &Connection, key: &[u8; 32]) -> Result<String> {
        // `x'…'` = raw key, no KDF. The hex string is zeroized after use.
        let mut hex = Zeroizing::new(String::with_capacity(64));
        for b in key {
            hex.push_str(&format!("{b:02x}"));
        }
        let pragma = Zeroizing::new(format!("PRAGMA key = \"x'{}'\";", hex.as_str()));
        // SQLCipher's one-time provider setup is not safe to race: two threads keying a fresh connection at once
        // (several engines opening together, e.g. parallel tests) intermittently fail with "PRAGMA key requires a key".
        // Keying is quick, so it is serialised process-wide.
        key_connection(conn, &pragma)?;
        // The hot reads run through the prepared-statement cache (repo::QueryRowCached, prepare_cached); the default 16 slots thrash.
        conn.set_prepared_statement_cache_capacity(64);
        // The first real read is where a wrong key shows up.
        if conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_err() {
            return Err(StoreError::BadKey);
        }
        // A database created in another journal mode is converted here (the file header keeps the
        // mode, and nothing else has it open yet). In-memory databases answer "memory".
        let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.execute_batch(&format!(
            "PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA secure_delete = ON;
             PRAGMA wal_autocheckpoint = {WAL_AUTOCHECKPOINT_PAGES};
             PRAGMA journal_size_limit = {WAL_SIZE_LIMIT_BYTES};"
        ))?;
        Ok(mode)
    }

    fn setup(conn: Connection, key: &[u8; 32]) -> Result<Self> {
        let mode = Self::configure(&conn, key)?;
        let mut conn = conn;
        migrations::migrate(&mut conn)?;
        Ok(Self { conn: Some(conn), dead: None, file: None, wal: mode.eq_ignore_ascii_case("wal"), gate: std::sync::Arc::new(DbGate::new()) })
    }

    /// The open connection. While the file is closed ([`Store::close`]) this is an empty in-memory database on which every query fails
    /// (see `dead`): callers that can be reached while the file may be closed go through [`Store::ensure_open`] first.
    pub fn conn(&self) -> &Connection {
        match (&self.conn, &self.dead) {
            (Some(c), _) => c,
            (None, Some(d)) => d,
            (None, None) => unreachable!("a closed store always carries its stand-in"),
        }
    }

    fn conn_mut(&mut self) -> &mut Connection {
        if self.conn.is_none() {
            let _ = self.ensure_open();
        }
        match (self.conn.as_mut(), self.dead.as_mut()) {
            (Some(c), _) => c,
            (None, Some(d)) => d,
            (None, None) => unreachable!("a closed store always carries its stand-in"),
        }
    }

    /// The suspension gate shared with this store's read pool (see [`gate`]).
    pub fn gate(&self) -> std::sync::Arc<DbGate> {
        self.gate.clone()
    }

    /// The file is open (always true for an in-memory database).
    pub fn is_open(&self) -> bool {
        self.conn.is_some()
    }

    /// Whether [`Store::close`] can ever apply (a file database).
    pub fn is_file(&self) -> bool {
        self.file.is_some()
    }

    /// Release every file descriptor, and with them every SQLite file lock, this handle holds (iOS kills a SUSPENDED process that holds
    /// a lock on a file in a shared container: 0xdead10cc). Checkpoints and truncates the log first (best effort: another process or a
    /// reader may hold it back), then closes. Idempotent. In-memory databases are never closed (they ARE their data, and hold no file):
    /// true. Returns whether no file is held open afterwards.
    pub fn close(&mut self) -> bool {
        if self.file.is_none() {
            return true;
        }
        if self.conn.is_none() {
            return true;
        }
        if self.dead.is_none() {
            self.dead = Connection::open_in_memory().ok();
            if self.dead.is_none() {
                return false;
            }
        }
        let c = self.conn.take().expect("checked above");
        if self.wal {
            let _ = c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        }
        match c.close() {
            Ok(()) => true,
            // A statement was still live (cannot be, the handle is exclusively ours): keep the connection, report not closed.
            Err((c, _)) => {
                self.conn = Some(c);
                false
            }
        }
    }

    /// Open the file again after [`Store::close`] (a no-op while open). The schema is NOT migrated again: this process migrated it when
    /// it first opened, and another process cannot have moved it past what this build knows (`TooNew` is checked at the first open).
    pub fn ensure_open(&mut self) -> Result<()> {
        if self.conn.is_some() {
            return Ok(());
        }
        let Some((path, key)) = &self.file else { return Ok(()) };
        // 0xdead10cc: while suspending / suspended nothing may open the file, whoever asks (see `gate`).
        if self.gate.is_refused() {
            self.gate.note_refusal();
            return Err(StoreError::Suspended);
        }
        let conn = Connection::open(path)?;
        Self::configure(&conn, key)?;
        self.conn = Some(conn);
        Ok(())
    }

    /// [`Store::ensure_open`] that ignores the suspension gate, for the one write that must not be lost: a rotated refresh token (the
    /// server has already invalidated the old one; a lost new one revokes every session of the user at the next refresh). The caller
    /// writes and drops its guard, which closes the file again while the gate is up (`StoreGuard`).
    pub fn ensure_open_critical(&mut self) -> Result<()> {
        if self.conn.is_some() {
            return Ok(());
        }
        let Some((path, key)) = &self.file else { return Ok(()) };
        let conn = Connection::open(path)?;
        Self::configure(&conn, key)?;
        self.conn = Some(conn);
        Ok(())
    }

    /// Read-only sibling connections for UI queries. `None` for in-memory databases and for a
    /// file that could not enter WAL mode — callers then read through the writer.
    pub fn read_pool(&self) -> Option<ReadPool> {
        match (&self.file, self.wal) {
            (Some((path, key)), true) => Some(ReadPool::new(path, key, self.gate.clone())),
            _ => None,
        }
    }

    /// Move the log into the main file without blocking readers or the writer
    /// (`PASSIVE`: copies what no reader still needs). Cheap; call after bursts of writes.
    pub fn checkpoint(&self) -> Result<()> {
        if self.wal {
            self.conn().query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))?;
        }
        Ok(())
    }

    /// Checkpoint everything and truncate the -wal file to zero bytes. Needs no reader to hold a
    /// snapshot (close the [`ReadPool`] first). Returns `false` when a reader still blocked it.
    pub fn checkpoint_truncate(&self) -> Result<bool> {
        if !self.wal {
            return Ok(true);
        }
        let busy: i64 = self.conn().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        Ok(busy == 0)
    }

    /// Erase every row of every table (the schema stays), keeping only the `meta` rows named in
    /// `keep_meta`. Used when another account takes over this phone: nothing of the previous
    /// account may stay readable. `secure_delete` is ON, and the WAL is checkpointed and the file
    /// vacuumed afterwards so freed pages do not keep the old plaintext rows (they are encrypted
    /// at rest, but the key is the same one the next account will use).
    pub fn wipe_all(&mut self, keep_meta: &[&str]) -> Result<()> {
        self.wipe_all_keeping(keep_meta, &[])
    }

    /// [`wipe_all`] that also leaves the named tables untouched (a QR sign-in keeps the install's
    /// prekeys together with its identity).
    pub fn wipe_all_keeping(&mut self, keep_meta: &[&str], keep_tables: &[&str]) -> Result<()> {
        let kept = {
            let mut out = Vec::new();
            for k in keep_meta {
                if let Some(v) = repo::meta_get(self.conn(), k)? {
                    out.push((k.to_string(), v));
                }
            }
            out
        };
        self.tx(|c| {
            c.execute_batch("PRAGMA defer_foreign_keys = ON")?;
            let tables: Vec<String> = {
                let mut st = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?;
                let rows = st.query_map([], |r| r.get::<_, String>(0))?;
                rows.collect::<std::result::Result<_, _>>()?
            };
            for t in tables.iter().filter(|t| !keep_tables.contains(&t.as_str())) {
                c.execute(&format!("DELETE FROM \"{}\"", t.replace('"', "\"\"")), [])?;
            }
            for (k, v) in &kept {
                repo::meta_set(c, k, v)?;
            }
            Ok(())
        })?;
        // Order matters: empty the log first (the DELETEs above live there until now), vacuum,
        // then empty it again — VACUUM rewrites the whole file through the log.
        self.checkpoint_truncate_settled()?;
        self.conn().execute_batch("VACUUM;")?;
        self.checkpoint_truncate_settled()?;
        Ok(())
    }

    /// Give a purge's freed space back, like the account-switch wipe does (without erasing anything else):
    /// `secure_delete` already zeroed the freed pages; the log is emptied, the file VACUUMed (it shrinks)
    /// and the log emptied again so no purged row survives in `-wal` or a free page. Best effort: a
    /// reader that holds a snapshot only delays the truncation, never fails the purge.
    pub fn reclaim_space(&self) {
        let _ = self.checkpoint_truncate_settled();
        let _ = self.conn().execute_batch("VACUUM;");
        let _ = self.checkpoint_truncate_settled();
    }

    /// [`checkpoint_truncate`] that does not take "a reader still holds a snapshot" for success. A
    /// wipe that left the old account's rows in the log (or in freed pages) would look finished, so a
    /// busy checkpoint is retried for about half a second (a starved reader is milliseconds from
    /// done) and then reported as an error the caller can surface, never swallowed.
    fn checkpoint_truncate_settled(&self) -> Result<()> {
        for attempt in 0..6 {
            if self.checkpoint_truncate()? {
                return Ok(());
            }
            if attempt < 5 {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        Err(StoreError::Invalid("a reader still holds the old data; the wipe is not complete".into()))
    }

    /// Run `f` in one IMMEDIATE transaction; committed only if `f` returns `Ok`.
    ///
    /// A closed file store (suspended, or a failed reopen) answers [`StoreError::Suspended`] WITHOUT running `f`: on the empty stand-in a
    /// closure that happens to touch no table would "commit", and its caller (a pull acknowledging envelopes) would act on a write that
    /// never reached the database.
    pub fn tx<T>(&mut self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let _ = self.conn_mut();
        if self.conn.is_none() && self.file.is_some() {
            return Err(StoreError::Suspended);
        }
        let tx = self.conn_mut().transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }
}
