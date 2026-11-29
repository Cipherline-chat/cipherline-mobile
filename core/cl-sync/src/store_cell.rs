//! The writer connection behind one lock, with the suspension gate (iOS 0xdead10cc).
//!
//! iOS kills a SUSPENDED process that holds a file lock on a file in a shared (App Group) container. The database lives in one, and in
//! WAL mode SQLite keeps a lock on the file (and the `-shm` index) for as long as ANY connection is open, idle or not; a connection
//! opened in the instant before suspension is held just the same. Holding the Rust mutex drops none of those locks; only a closed
//! connection does. So the rule is GRDB's suspension, adapted to connections that are cheap to reopen:
//!
//! * While the gate is RAISED ([`StoreCell::refuse`], from `Engine::suspend_db`) nothing may open the file: [`StoreCell::lock`] hands
//!   out a guard on the CLOSED store, whose `conn()` is an empty stand-in on which every query fails (`Store::ensure_open` answers
//!   `StoreError::Suspended` and counts the refusal). No lazy reopen, whoever asks and whatever for.
//! * A guard dropped while the gate is raised and the file still open (a transaction that was running when the gate went up) CLOSES it
//!   before the lock is released, so nothing is left open once the last in-flight user is done and no timer is needed.
//! * Only [`StoreCell::refuse`]`(false)` (`Engine::resume_db`) lifts it; the next `lock()` then reopens the file (key + pragmas, no
//!   migration, ~1 ms).
//! * [`StoreCell::close_now`] is the explicit "release before suspension": wait (bounded) for the writer, checkpoint, close.
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LockResult, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cl_store::{DbGate, Store};

struct Inner {
    store: Mutex<Store>,
    gate: Arc<DbGate>,
    /// Whether the file connection is open, kept in step under the store lock (so a diagnostic never has to guess from a busy lock).
    file_open: AtomicBool,
    /// Times the file was reopened after a close (tests / diagnostics).
    reopens: AtomicU64,
}

pub(crate) struct StoreCell(Arc<Inner>);

pub(crate) struct StoreGuard<'a> {
    // `Option` only so `Drop` can run its bookkeeping BEFORE the lock is released.
    g: Option<MutexGuard<'a, Store>>,
    cell: &'a Arc<Inner>,
}

impl Deref for StoreGuard<'_> {
    type Target = Store;
    fn deref(&self) -> &Store { self.g.as_ref().expect("guard is live") }
}
impl DerefMut for StoreGuard<'_> {
    fn deref_mut(&mut self) -> &mut Store { self.g.as_mut().expect("guard is live") }
}
impl Drop for StoreGuard<'_> {
    fn drop(&mut self) {
        // The gate went up while this guard was in use: nobody may keep (or reopen) the file now. Closed under the lock, so no other
        // user can observe the half-way state.
        if self.cell.gate.is_refused() {
            if let Some(g) = self.g.as_mut() {
                if g.is_open() && g.is_file() { g.close(); }
                self.cell.file_open.store(g.is_open(), Ordering::SeqCst);
            }
        }
        self.g.take();
    }
}

impl StoreCell {
    pub(crate) fn new(store: Store) -> Self {
        let gate = store.gate();
        let open = store.is_open();
        Self(Arc::new(Inner { store: Mutex::new(store), gate, file_open: AtomicBool::new(open), reopens: AtomicU64::new(0) }))
    }

    fn wrap<'a>(&'a self, mut g: MutexGuard<'a, Store>) -> StoreGuard<'a> {
        if !g.is_open() {
            // Refused (suspended) or a reopen that fails (file unavailable) leaves the store closed: reads then fail with an SQL error
            // rather than crash, and the next lock tries again.
            if g.ensure_open().is_ok() && g.is_open() && g.is_file() {
                self.0.reopens.fetch_add(1, Ordering::SeqCst);
            }
            self.0.file_open.store(g.is_open(), Ordering::SeqCst);
        }
        StoreGuard { g: Some(g), cell: &self.0 }
    }

    /// `Mutex::lock`, reopening the file first if it was closed AND the gate is down.
    pub(crate) fn lock(&self) -> LockResult<StoreGuard<'_>> {
        match self.0.store.lock() {
            Ok(g) => Ok(self.wrap(g)),
            Err(p) => Err(PoisonError::new(self.wrap(p.into_inner()))),
        }
    }

    /// [`StoreCell::lock`] that opens the file even while the gate is up. ONLY for a write that cannot be skipped (a rotated refresh
    /// token). The guard closes the file again as it is dropped (gate up), so the file is held for a few milliseconds at most.
    pub(crate) fn lock_critical(&self) -> LockResult<StoreGuard<'_>> {
        fn open<'a>(cell: &Inner, mut g: MutexGuard<'a, Store>) -> MutexGuard<'a, Store> {
            if !g.is_open() && g.ensure_open_critical().is_ok() { cell.reopens.fetch_add(1, Ordering::SeqCst); }
            cell.file_open.store(g.is_open(), Ordering::SeqCst);
            g
        }
        match self.0.store.lock() {
            Ok(g) => Ok(StoreGuard { g: Some(open(&self.0, g)), cell: &self.0 }),
            Err(p) => Err(PoisonError::new(StoreGuard { g: Some(open(&self.0, p.into_inner())), cell: &self.0 })),
        }
    }

    /// `Mutex::try_lock` that does not reopen: `None` when the writer is busy (or poisoned).
    pub(crate) fn try_lock_open(&self) -> Option<StoreGuard<'_>> {
        let g = self.0.store.try_lock().ok()?;
        Some(StoreGuard { g: Some(g), cell: &self.0 })
    }

    /// The gate itself (shared with the read pool).
    pub(crate) fn gate(&self) -> Arc<DbGate> { self.0.gate.clone() }

    /// Whether the gate is up (new connections refused).
    pub(crate) fn is_suspended(&self) -> bool { self.0.gate.is_refused() }

    /// Raise (`true`) or lower (`false`) the gate. No I/O, never blocks.
    pub(crate) fn refuse(&self, on: bool) { self.0.gate.refuse(on); }

    /// Whether the writer connection is currently open (exact: updated under the store lock, never inferred from a busy lock).
    pub(crate) fn is_open(&self) -> bool { self.0.file_open.load(Ordering::SeqCst) }

    pub(crate) fn reopen_count(&self) -> u64 { self.0.reopens.load(Ordering::SeqCst) }

    /// Wait up to `wait` for the writer (a running transaction finishes first: the lock is the transaction), checkpoint and close it.
    /// True = the file is closed on return (also when it already was). False = the writer stayed busy for the whole wait, or the file
    /// is an in-memory database; with the gate up the busy guard closes it as it is dropped.
    pub(crate) fn close_now(&self, wait: Duration) -> bool {
        let until = Instant::now() + wait;
        loop {
            match self.0.store.try_lock() {
                Ok(mut g) => { let r = g.close(); self.0.file_open.store(g.is_open(), Ordering::SeqCst); return r }
                Err(std::sync::TryLockError::Poisoned(p)) => { let mut g = p.into_inner(); let r = g.close(); self.0.file_open.store(g.is_open(), Ordering::SeqCst); return r }
                Err(std::sync::TryLockError::WouldBlock) => {
                    if Instant::now() >= until {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }
}
