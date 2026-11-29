//! The database gate: "no new file locks while the process is (about to be) suspended" (iOS 0xdead10cc).
//!
//! iOS kills a SUSPENDED process that holds a lock on a file in a shared (App Group) container. In WAL mode every open SQLite
//! connection holds one, and so does every connection OPENED in the instant before suspension. Closing what is open is therefore not
//! enough: nothing may open a NEW connection while the process is suspending or suspended. That is this gate (GRDB's suspension model:
//! interrupt, refuse new locks, only an explicit resume lifts it).
//!
//! * [`DbGate::refuse`] raises / lowers it. While raised, [`crate::Store::ensure_open`] answers [`crate::StoreError::Suspended`] and
//!   [`crate::ReadPool::with`] answers `None`: no connection is ever created, whoever asks, whatever the reason (a timer, a socket
//!   event, a screen redrawing for the app switcher). Callers that go on to read see the closed store's empty stand-in, on which every
//!   query FAILS (never a stale or half-open answer), and nothing touches the file.
//! * Every refusal is counted ([`DbGate::refusals`]) so a debug build can show what tried.
//! * The gate never blocks and never does I/O: raising it is one atomic store, safe from any thread, including an expiration handler.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Default)]
pub struct DbGate {
    refused: AtomicBool,
    refusals: AtomicU64,
}

impl DbGate {
    pub fn new() -> Self { Self::default() }

    /// Raise (`true`) or lower (`false`) the gate. Instant, no I/O.
    pub fn refuse(&self, on: bool) { self.refused.store(on, Ordering::SeqCst); }

    /// Whether new connections are refused right now.
    pub fn is_refused(&self) -> bool { self.refused.load(Ordering::SeqCst) }

    /// Count one refused access (a connection that was needed and was not opened).
    pub fn note_refusal(&self) { self.refusals.fetch_add(1, Ordering::Relaxed); }

    /// How many accesses were refused since the process started.
    pub fn refusals(&self) -> u64 { self.refusals.load(Ordering::Relaxed) }
}
