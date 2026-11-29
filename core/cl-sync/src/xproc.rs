//! ios-nse: one database, two processes.
//!
//! The iPhone app and its Notification Service Extension (NSE) open the SAME SQLCipher file in the App Group container. The NSE is
//! a short-lived process: it opens the core in LEAN mode (no gateway socket, no call stack, no outbox), runs the push-wake pass,
//! takes what to announce and closes again. Everything that was "one process" before needs a cross-process answer:
//!
//! * **Exactly-once banners.** `take_notifications` claims a chat by compare-and-setting its notified cursor (`repo::meta_cas`), so
//!   the app and the NSE never both announce a message (push.rs / server_ext.rs).
//! * **The refresh token.** It is single-use; the server answers a reused one by revoking EVERY session of the user. A refresh takes a
//!   lease row first and both processes adopt a pair the other one stored (cl-net `TokenSink::stored`, lease below).
//! * **Call keys.** A call's media key lives only in memory (`CallKeyStore`). A `call_key` / `call_key_request` the NSE pulls (and the
//!   server then deletes) would be lost to the app, and with it the ring. The lean engine does NOT act on call content: it hands the
//!   decrypted content over in a short-lived row, and the app replays it through the normal handler at its next pull / key wait.
//! * **Stale screens.** The app learns nothing from a pull the NSE made. The lean engine records which chats it changed; the app
//!   re-reads them (`adopt_external_changes`) on foreground and when the NSE pings it.
//! * **0xdead10cc.** iOS kills a SUSPENDED process that holds a file lock in a shared container, and in WAL mode every OPEN connection
//!   (idle or not) keeps a lock on the file and its `-shm`, and so does one opened just before suspension. `suspend_db` therefore raises
//!   the gate (`cl_store::DbGate`: nothing opens a connection, whoever asks) and CLOSES the writer and every reader. Later access
//!   FAILS FAST; only `resume_db` lifts the gate (see `store_cell`).
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};

use cl_store::repo;

use crate::engine::{Engine, EngineEvent};

/// Handed-over call content older than this is dropped unreplayed (a rotation is due every 10 minutes; a ring lives 15 s).
pub(crate) const CALL_HANDOFF_TTL_MS: i64 = 15 * 60_000;
/// A refresh lease left behind by a process that died mid-refresh is free again after this.
pub(crate) const REFRESH_LEASE_TTL_MS: i64 = 30_000;
const CALL_HANDOFF_PREFIX: &str = "xproc_call:";
const DIRTY_KEY: &str = "xproc_dirty";
const LEASE_KEY: &str = "token_refresh_lease";
/// At most this many chat ids are remembered as changed (beyond it the app re-reads everything anyway).
const DIRTY_CAP: usize = 200;

#[derive(Default)]
pub struct XprocState {
    pub(crate) lean: AtomicBool,
    lease_id: OnceLock<String>,
    /// Lean mode: chats whose rows changed in this process (flushed to the database by `finish_lean_pass`).
    dirty: Mutex<BTreeSet<String>>,
    dirty_lists: AtomicBool,
    /// share-into: while the iOS Share Extension queues its share, every item `send_content` writes carries a hold until this time
    /// (share_into.rs), so the app's flush never transmits it too.
    pub(crate) share_hold: Mutex<Option<i64>>,
}

fn wall_ms() -> i64 { cl_net::api::now_ms() }

impl Engine {
    /// ios-nse: lean mode (the Notification Service Extension). No gateway is ever started by the caller; here it means: call content is
    /// handed over instead of acted on, the outbox is not flushed, and what changed is recorded for the app.
    pub fn set_lean(&self, on: bool) { self.xproc.lean.store(on, Ordering::SeqCst); }
    pub fn is_lean(&self) -> bool { self.xproc.lean.load(Ordering::SeqCst) }

    fn lease_id(&self) -> &str { self.xproc.lease_id.get_or_init(cl_crypto::channel::random_uuid) }

    /// The persisted pair (see cl-net `TokenSink::stored`). A lean engine reads "nothing stored" as signed out elsewhere (never refresh);
    /// the app reads it as "cannot say" (its own sign-in flows hold a pair in memory before they store it).
    pub(crate) fn stored_tokens(&self) -> Option<Option<cl_net::TokenPair>> {
        let (a, r) = self.with_store(|s| (repo::meta_get(s.conn(), crate::engine::keys::ACCESS).ok().flatten(), repo::meta_get(s.conn(), crate::engine::keys::REFRESH).ok().flatten()));
        match (a, r) {
            (Some(access), Some(refresh)) => Some(Some(cl_net::TokenPair { access, refresh })),
            _ if self.is_lean() => Some(None),
            _ => None,
        }
    }

    /// Take the cross-process refresh lease: free, expired, or already ours. A compare-and-set on one row (never a file lock).
    pub(crate) fn try_refresh_lease(&self) -> bool {
        let now = wall_ms();
        let mine = format!("{}:{}", self.lease_id(), now + REFRESH_LEASE_TTL_MS);
        self.with_store(|s| {
            let cur = repo::meta_get(s.conn(), LEASE_KEY).ok().flatten();
            let free = match cur.as_deref() {
                None => true,
                Some(v) => {
                    let (holder, until) = v.rsplit_once(':').unwrap_or((v, "0"));
                    holder == self.lease_id() || until.parse::<i64>().map_or(true, |t| t <= now)
                }
            };
            free && repo::meta_cas(s.conn(), LEASE_KEY, cur.as_deref(), &mine).unwrap_or(false)
        })
    }

    pub(crate) fn release_refresh_lease(&self) {
        let prefix = format!("{}:", self.lease_id());
        let _ = self.with_store(|s| s.conn().execute("DELETE FROM meta WHERE key = ?1 AND substr(value, 1, length(?2)) = ?2", [LEASE_KEY, prefix.as_str()]));
    }

    // ── call content hand-over ───────────────────────────────────────────────────────────

    /// Lean engine: keep a verified `call_key` / `call_key_request` for the app instead of acting on it (the key never reaches a
    /// thread row either way). The row lives in the encrypted database until the app replays it or it expires.
    pub(crate) fn handoff_call_content(&self, conversation_id: &str, sender_user_id: &str, sender_device_id: &str, content: &Value) {
        let now = wall_ms();
        let key = format!("{CALL_HANDOFF_PREFIX}{now:013}:{}", cl_crypto::channel::random_uuid());
        let v = json!({ "c": conversation_id, "u": sender_user_id, "d": sender_device_id, "content": content, "at": now });
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &key, &v.to_string()));
    }

    /// App: replay call content a lean process handed over, oldest first, each exactly once (the row is claimed by deleting it).
    /// Returns how many were replayed. Never called with the store or calls lock held.
    pub fn import_handoff_calls(&self) -> usize {
        if self.is_lean() { return 0; }
        let rows = self.with_read(|s| repo::meta_with_prefix(s.conn(), CALL_HANDOFF_PREFIX)).unwrap_or_default();
        let now = wall_ms();
        let mut n = 0;
        for (k, v) in rows {
            let won = self.with_store(|s| s.conn().execute("DELETE FROM meta WHERE key = ?1", [k.as_str()]).unwrap_or(0)) == 1;
            if !won { continue; }
            let Ok(v) = serde_json::from_str::<Value>(&v) else { continue };
            if now - v.get("at").and_then(Value::as_i64).unwrap_or(0) > CALL_HANDOFF_TTL_MS { continue; }
            let (Some(c), Some(u), Some(d)) = (v["c"].as_str(), v["u"].as_str(), v["d"].as_str()) else { continue };
            self.on_call_key_content(c, u, d, &v["content"]);
            n += 1;
        }
        n
    }

    // ── what changed, for the app ────────────────────────────────────────────────────────

    pub(crate) fn note_dirty(&self, e: &EngineEvent) {
        match e {
            EngineEvent::MessagesChanged(ids) => { let mut d = self.xproc.dirty.lock().unwrap_or_else(|p| p.into_inner()); d.extend(ids.iter().cloned()); }
            EngineEvent::ConversationsChanged | EngineEvent::ServersChanged | EngineEvent::FriendsChanged => self.xproc.dirty_lists.store(true, Ordering::SeqCst),
            _ => {}
        }
    }

    /// Lean engine, at the end of its pass: tell the app which chats it changed (merged with what an earlier pass left).
    pub fn finish_lean_pass(&self) {
        let ids: Vec<String> = std::mem::take(&mut *self.xproc.dirty.lock().unwrap_or_else(|p| p.into_inner())).into_iter().collect();
        let lists = self.xproc.dirty_lists.swap(false, Ordering::SeqCst);
        if ids.is_empty() && !lists { return; }
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let prev: Vec<String> = repo::meta_get(s.conn(), DIRTY_KEY)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
            let mut all: BTreeSet<String> = prev.into_iter().collect();
            all.extend(ids);
            let mut list: Vec<String> = all.into_iter().collect();
            list.truncate(DIRTY_CAP);
            repo::meta_set(s.conn(), DIRTY_KEY, &serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()))
        });
    }

    /// App: re-read what another process (the NSE) changed. Emits the same events a pull of its own would have, replays handed-over call
    /// content. True when there was anything.
    pub fn adopt_external_changes(&self) -> bool {
        if self.is_lean() { return false; }
        // share-into: the Share Extension may have released items it could not finish (share_into.rs): send them now.
        if tokio::runtime::Handle::try_current().is_ok() { self.spawn_outbox_flush(); }
        let raw = self.with_read(|s| repo::meta_get(s.conn(), DIRTY_KEY)).ok().flatten();
        let calls = self.import_handoff_calls();
        let Some(raw) = raw else { return calls > 0 };
        // Claimed by a compare-and-delete: an NSE pass that adds to the list meanwhile keeps its own (it is read next time).
        let won = self.with_store(|s| s.conn().execute("DELETE FROM meta WHERE key = ?1 AND value = ?2", [DIRTY_KEY, raw.as_str()]).unwrap_or(0)) == 1;
        if !won { return calls > 0; }
        let ids: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
        if !ids.is_empty() { self.emit(EngineEvent::MessagesChanged(ids)); }
        self.emit(EngineEvent::ConversationsChanged);
        self.emit(EngineEvent::ServersChanged);
        self.emit(EngineEvent::FriendsChanged);
        true
    }

    // ── the lean pass ────────────────────────────────────────────────────────────────────

    /// The NSE's pass: the push-wake pass cut off at `budget` (a dropped pass releases everything; a token refresh in flight finishes in
    /// its own task), then one more read-cursor refresh if the pass could not (bounded by what is left). True when the pass completed.
    pub async fn lean_wake(&self, budget: Duration) -> bool {
        let start = std::time::Instant::now();
        let done = tokio::time::timeout(budget, self.on_wake()).await.is_ok();
        if !self.read_state_fresh() {
            let left = budget.saturating_sub(start.elapsed()).min(Duration::from_secs(3));
            if !left.is_zero() { let _ = tokio::time::timeout(left, self.refresh_read_state()).await; }
        }
        done
    }

    /// Wait (bounded) until no token refresh is in flight in this process, so a rotated pair is persisted before the process closes.
    pub async fn settle_refresh(&self, max: Duration) {
        let until = std::time::Instant::now() + max;
        while self.api.refresh_in_flight() && std::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // ── suspension (0xdead10cc) ──────────────────────────────────────────────────────────

    /// Raise (`true`) or lower (`false`) the database gate WITHOUT any I/O or waiting: one atomic store, safe from any thread (the
    /// platform flips it synchronously the instant it decides the process is leaving the foreground, then closes in the background with
    /// [`Engine::suspend_db`]). While raised NOTHING opens a database connection and the engine starts no database-backed background
    /// work (see [`Engine::db_refused`]). Lowering it replays what was skipped (see [`Engine::resume_db`]).
    pub fn db_refuse(&self, on: bool) {
        if on {
            self.store.refuse(true);
        } else {
            self.resume_db();
        }
    }

    /// The process is about to be suspended (the app went to the background, a background wake is done, a background task is expiring):
    /// SUSPEND the database. Raises the gate first (from then on no connection is opened by anyone: a lazy reopen is exactly how a
    /// process ended up holding a lock at the moment iOS suspended it), then waits up to `wait_ms` in total for the in-flight readers
    /// and for the writer's running transaction, checkpoints the log and closes the writer. True = nothing of the database is open any
    /// more. False = something was still busy for the whole wait (the busy guard closes the writer as it is dropped, a late reader
    /// closes its own connection) or the database is in memory (no file, nothing to release).
    ///
    /// While suspended every database access FAILS FAST (the closed store's stand-in; `StoreError::Suspended` where an error can be
    /// returned) and is counted ([`Engine::db_refusals`]); nothing ever reopens it except an explicit [`Engine::resume_db`].
    /// Idempotent; a second call while closed returns true at once. Blocks for up to `wait_ms`: call it OFF the main thread, except in
    /// an expiration handler with a small wait.
    pub fn suspend_db(&self, wait_ms: u64) -> bool {
        self.store.refuse(true);
        self.close_db(wait_ms)
    }

    /// The closing half of [`Engine::suspend_db`], WITHOUT raising the gate: wait up to `wait_ms` in total for the in-flight readers and
    /// the writer's running transaction, checkpoint, close. For a platform that raised the gate itself ([`Engine::db_refuse`]) and
    /// closes in a loop that must never re-raise it behind a resume that happened meanwhile (closing a connection of a running process
    /// is harmless; it just reopens on use). Same return value as `suspend_db`.
    pub fn close_db(&self, wait_ms: u64) -> bool {
        let wait = Duration::from_millis(wait_ms);
        let t0 = std::time::Instant::now();
        let readers_quiet = match &self.readers {
            Some(p) => p.drain(wait),
            None => true,
        };
        let writer_closed = self.store.close_now(wait.saturating_sub(t0.elapsed()));
        readers_quiet && writer_closed
    }

    /// The process runs again (foreground, a background wake window, a call): lower the gate. Connections reopen on use and stay open.
    /// Whatever the engine had to skip while it was up (a socket event, a pull, a sweep) is made up now, once.
    pub fn resume_db(&self) {
        let was = self.store.is_suspended();
        self.store.refuse(false);
        if was { self.catch_up_after_suspension(); }
    }

    /// Whether the database gate is up (tests / diagnostics).
    pub fn db_suspended(&self) -> bool { self.store.is_suspended() }

    /// The gate is up: database-backed background work must not start (it would only be refused, and a refused read must never be read
    /// as "nothing there"). Remembers that something was skipped, for [`Engine::resume_db`] to make up.
    pub(crate) fn db_refused(&self) -> bool {
        if !self.store.is_suspended() { return false; }
        self.db_missed.store(true, Ordering::SeqCst);
        self.bg_sweeps_skipped.store(true, Ordering::Relaxed);
        true
    }

    /// `resume_db`: pull and flush once if anything was skipped while the gate was up (a `message:new` trigger, an open socket's catch-up).
    fn catch_up_after_suspension(&self) {
        if !self.db_missed.swap(false, Ordering::SeqCst) { return; }
        // ios-stability: what backed off while the process was frozen (a request cut by the suspension) is due now, not up to 5 minutes
        // later, and an unsent message with no queue entry is queued again. Plain writes: no runtime needed.
        let _ = self.with_store(|s| repo::outbox_retry_now(s.conn(), cl_net::api::now_ms()));
        self.requeue_orphan_sends();
        if !self.is_signed_in() { return; }
        // Called from whatever thread the platform uses, not necessarily inside the runtime.
        let Some(handle) = self.own_rt() else { self.db_missed.store(true, Ordering::SeqCst); return };
        let _in_runtime = handle.enter();
        self.spawn_drain();
        self.spawn_outbox_flush();
    }

    /// How many database accesses were refused while the gate was up (tests / diagnostics: "what tried to touch the database in the
    /// background").
    pub fn db_refusals(&self) -> u64 { self.store.gate().refusals() }

    /// Whether any database connection of this engine is open: the writer, or a reader (tests / diagnostics). False = this process holds
    /// no lock on the file.
    pub fn db_connections_open(&self) -> bool {
        self.store.is_open() && self.store_is_file() || self.readers.as_ref().is_some_and(|p| p.open_connections() > 0)
    }

    fn store_is_file(&self) -> bool { self.cfg.db_path.is_some() }

    /// How many times the writer was reopened after a close (tests / diagnostics).
    pub fn db_reopens(&self) -> u64 { self.store.reopen_count() }
}
