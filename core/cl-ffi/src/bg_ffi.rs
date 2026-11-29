//! battery-3: the background-activity counters for Settings > Advanced (cl_sync `bg_activity` / `bg_socket`). Plain numbers; nothing in
//! them names a chat, a person or a message.
use super::ClEngine;

/// What the app did in the background over the last 24 hours.
#[derive(uniffi::Record, Clone, Default)]
pub struct BgActivityFfi {
    /// Push wakes handled (each one pulls, decrypts and notifies, then the process goes quiet again).
    pub wakes: u32,
    /// Seconds a socket was open while the app was in the background.
    pub connected_secs: u64,
    /// Times the socket (re)opened while backgrounded.
    pub reconnects: u32,
    /// Dial attempts made while backgrounded.
    pub dials: u32,
    /// Times the background grace closed the socket.
    pub grace_closes: u32,
    /// The grace itself, in seconds.
    pub grace_secs: u32,
    /// API requests made while the app was not on screen.
    pub requests: u32,
    /// The busiest request shapes ("GET /servers/:id/unread x 37"): no id, no query, no body, most first.
    pub top_requests: Vec<String>,
}

#[uniffi::export]
impl ClEngine {
    pub fn bg_activity(&self) -> BgActivityFfi {
        let s = self.engine.bg_activity_summary();
        BgActivityFfi { wakes: s.wakes, connected_secs: s.connected_secs, reconnects: s.reconnects, dials: s.dials, grace_closes: s.grace_closes, grace_secs: (cl_sync::bg_socket::BG_GRACE_MS / 1000) as u32,
            requests: s.requests, top_requests: s.top.into_iter().map(|(k, n)| format!("{k}  \u{d7} {n}")).collect() }
    }
}
