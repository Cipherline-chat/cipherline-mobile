//! scroll-fix-2: the policy for attachment downloads, so a fast fling through history full of never-downloaded pictures does not trip the
//! server's per-user rate limit (HTTP 429) and turn rows into red failure cards.
//!
//! * [`DownloadGate`] bounds how many downloads run at once and serves the MOST RECENTLY requested waiter first (a fling asks for rows in
//!   the order they scroll by, so the newest request is the row nearest where the user stopped); a waiter whose caller went away (the row
//!   left the screen, the platform cancelled the call) leaves the queue and costs nothing.
//! * [`retry_wait`] decides whether a failed attempt is worth another try and how long to wait: a 429 honours `Retry-After`, everything
//!   else backs off exponentially, always with jitter that only ever lengthens the wait (never earlier than the server asked).
//!
//! Pure logic + a tiny queue, no I/O: unit tested below. The engine wires it into `media.rs::download_ciphertext`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cl_net::NetError;
use tokio::sync::oneshot;

/// Downloads running at once. Each is a signed-URL request (the rate-limited call) plus a blob GET.
pub const MAX_CONCURRENT_DOWNLOADS: usize = 4;
/// Attempts (after the first) for a throttle or a server hiccup.
pub const MAX_THROTTLE_RETRIES: u32 = 8;
/// Attempts (after the first) for a dropped / timed-out connection: a phone that is really offline should say so soon.
pub const MAX_NETWORK_RETRIES: u32 = 3;
/// `Retry-After` above this is capped (a hostile or buggy header must not park a row for minutes).
const MAX_RETRY_AFTER_S: u64 = 30;
const BASE_BACKOFF_MS: u64 = 1_000;
const MAX_BACKOFF_MS: u64 = 15_000;

/// How long to wait before retrying after `err` (the `attempt`-th failure, counting from 0), or `None` = give up now and show the failure.
/// `jitter` is in `0.0..=1.0` and only ever LENGTHENS the wait (up to +50 %), so a `Retry-After` is never undercut.
pub fn retry_wait(err: &NetError, attempt: u32, jitter: f64) -> Option<Duration> {
    let (limit, retry_after) = match err {
        NetError::Api { status: 429, retry_after, .. } => (MAX_THROTTLE_RETRIES, *retry_after),
        NetError::Api { status: 502 | 503 | 504, retry_after, .. } => (MAX_THROTTLE_RETRIES, *retry_after),
        NetError::Offline(_) | NetError::Timeout => (MAX_NETWORK_RETRIES, None),
        _ => return None,
    };
    if attempt >= limit {
        return None;
    }
    let exp = BASE_BACKOFF_MS.saturating_mul(1u64 << attempt.min(10)).min(MAX_BACKOFF_MS);
    let base_ms = match retry_after {
        // The server said when; never earlier than that, and the exponential floor still applies to a "0" / tiny value.
        Some(s) => (s.min(MAX_RETRY_AFTER_S) * 1_000).max(BASE_BACKOFF_MS),
        None => exp,
    };
    let j = if jitter.is_finite() { jitter.clamp(0.0, 1.0) } else { 0.0 };
    Some(Duration::from_millis((base_ms as f64 * (1.0 + 0.5 * j)) as u64))
}

/// A jitter value in `0.0..1.0` without a random-number dependency (the clock's sub-second part mixed with a counter: it only has to
/// spread concurrent retries apart).
pub fn jitter_unit() -> f64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    let n = N.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
    let mut x = n ^ t.rotate_left(17);
    x ^= x >> 33; x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD); x ^= x >> 33;
    (x % 10_000) as f64 / 10_000.0
}

struct GateState {
    /// No download STARTS before this instant (set by a 429: every row waits out the same throttle together instead of each hammering the server).
    cooldown_until: Option<tokio::time::Instant>,
    active: usize,
    next_id: u64,
    /// Waiters in request order; the LAST one is served first.
    waiters: Vec<(u64, oneshot::Sender<()>)>,
}

/// A bounded download queue: at most `limit` [`Permit`]s out at once, newest request first.
pub struct DownloadGate {
    limit: usize,
    state: Mutex<GateState>,
}

/// A running download's slot; dropping it hands the slot to the newest waiter.
pub struct Permit {
    gate: Arc<DownloadGate>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.gate.release();
    }
}

/// Removes a cancelled waiter (or returns the slot it was granted but never used).
struct WaitGuard {
    gate: Arc<DownloadGate>,
    id: u64,
    granted: bool,
}

impl Drop for WaitGuard {
    fn drop(&mut self) {
        if self.granted {
            return;
        }
        let was_waiting = {
            let mut st = self.gate.state.lock().unwrap();
            let before = st.waiters.len();
            st.waiters.retain(|(id, _)| *id != self.id);
            st.waiters.len() != before
        };
        // Not in the queue any more = a releaser already handed us the slot but we were cancelled before taking it: pass it on.
        if !was_waiting {
            self.gate.release();
        }
    }
}

impl DownloadGate {
    pub fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self { limit: limit.max(1), state: Mutex::new(GateState { cooldown_until: None, active: 0, next_id: 0, waiters: Vec::new() }) })
    }

    /// Wait for a slot. Cancel-safe: dropping the future leaves the queue (or returns a slot it was just given).
    pub async fn acquire(self: &Arc<Self>) -> Permit {
        let (id, rx) = {
            let mut st = self.state.lock().unwrap();
            if st.active < self.limit {
                st.active += 1;
                return Permit { gate: self.clone() };
            }
            let id = st.next_id;
            st.next_id += 1;
            let (tx, rx) = oneshot::channel();
            st.waiters.push((id, tx));
            (id, rx)
        };
        let mut guard = WaitGuard { gate: self.clone(), id, granted: false };
        // The sender is only dropped by `release` after a successful send, or never: an Err cannot happen, but if it ever does the slot is still ours to use.
        let _ = rx.await;
        guard.granted = true;
        Permit { gate: self.clone() }
    }

    fn release(&self) {
        let mut st = self.state.lock().unwrap();
        while let Some((_, tx)) = st.waiters.pop() {
            if tx.send(()).is_ok() {
                return; // the slot moves to that waiter: `active` is unchanged
            }
        }
        st.active -= 1;
    }

    /// The server throttled us: hold EVERY download back for `wait` (a longer cooldown already in force is kept). Without this each of the rows
    /// queued behind the throttle would retry on its own clock and the retries would themselves be 429s.
    pub fn note_throttle(&self, wait: Duration) {
        let until = tokio::time::Instant::now() + wait;
        let mut st = self.state.lock().unwrap();
        if st.cooldown_until.map_or(true, |c| c < until) {
            st.cooldown_until = Some(until);
        }
    }

    /// Returns once no cooldown is in force (cancel-safe; re-checks after each sleep because a later throttle can extend it).
    pub async fn cooled_down(&self) {
        loop {
            let until = {
                let mut st = self.state.lock().unwrap();
                match st.cooldown_until {
                    Some(c) if c > tokio::time::Instant::now() => c,
                    Some(_) => { st.cooldown_until = None; return; }
                    None => return,
                }
            };
            tokio::time::sleep_until(until).await;
        }
    }

    /// Wait out any cooldown, then take a slot; if a throttle landed while queued for the slot, give it back and wait again.
    pub async fn start(self: &Arc<Self>) -> Permit {
        loop {
            self.cooled_down().await;
            let permit = self.acquire().await;
            if self.state.lock().unwrap().cooldown_until.map_or(true, |c| c <= tokio::time::Instant::now()) {
                return permit;
            }
            drop(permit);
        }
    }

    /// For tests / diagnostics: (running, waiting).
    pub fn load(&self) -> (usize, usize) {
        let st = self.state.lock().unwrap();
        (st.active, st.waiters.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(status: u16, retry_after: Option<u64>) -> NetError {
        NetError::Api { status, message: "m".into(), code: None, retry_after }
    }

    #[test]
    fn throttle_without_header_backs_off_exponentially_and_caps() {
        let w = |a| retry_wait(&api(429, None), a, 0.0).unwrap().as_millis();
        assert_eq!([w(0), w(1), w(2), w(3), w(4), w(5)], [1_000, 2_000, 4_000, 8_000, 15_000, 15_000]);
    }

    #[test]
    fn retry_after_is_honoured_never_undercut_and_capped() {
        // exactly what the server said (jitter 0), at least that with jitter, never beyond the cap + 50 %
        assert_eq!(retry_wait(&api(429, Some(7)), 0, 0.0).unwrap(), Duration::from_secs(7));
        assert_eq!(retry_wait(&api(429, Some(7)), 5, 0.0).unwrap(), Duration::from_secs(7), "later attempts do not stretch a stated Retry-After");
        for j in [0.0, 0.3, 1.0] {
            let d = retry_wait(&api(429, Some(7)), 0, j).unwrap();
            assert!(d >= Duration::from_secs(7) && d <= Duration::from_millis(10_500), "{d:?}");
        }
        assert_eq!(retry_wait(&api(429, Some(3_600)), 0, 0.0).unwrap(), Duration::from_secs(30), "a huge Retry-After is capped");
        assert_eq!(retry_wait(&api(429, Some(0)), 0, 0.0).unwrap(), Duration::from_secs(1), "Retry-After: 0 still waits the floor");
    }

    #[test]
    fn jitter_only_lengthens_and_is_clamped() {
        let none = retry_wait(&api(429, None), 2, 0.0).unwrap();
        let full = retry_wait(&api(429, None), 2, 1.0).unwrap();
        assert_eq!(full, none.mul_f64(1.5));
        assert_eq!(retry_wait(&api(429, None), 2, 9.0).unwrap(), full, "out-of-range jitter is clamped");
        assert_eq!(retry_wait(&api(429, None), 2, f64::NAN).unwrap(), none);
        assert_eq!(retry_wait(&api(429, None), 2, -3.0).unwrap(), none);
        let j = jitter_unit();
        assert!((0.0..1.0).contains(&j));
    }

    #[test]
    fn attempts_are_bounded_per_class() {
        assert!(retry_wait(&api(429, None), MAX_THROTTLE_RETRIES - 1, 0.0).is_some());
        assert!(retry_wait(&api(429, None), MAX_THROTTLE_RETRIES, 0.0).is_none());
        assert!(retry_wait(&api(503, None), 0, 0.0).is_some());
        assert!(retry_wait(&NetError::Offline("x".into()), MAX_NETWORK_RETRIES - 1, 0.0).is_some());
        assert!(retry_wait(&NetError::Offline("x".into()), MAX_NETWORK_RETRIES, 0.0).is_none());
        assert!(retry_wait(&NetError::Timeout, 0, 0.0).is_some());
    }

    #[test]
    fn real_failures_are_not_retried() {
        for st in [400u16, 401, 403, 404, 410, 413, 500] {
            assert!(retry_wait(&api(st, None), 0, 0.0).is_none(), "{st}");
        }
        assert!(retry_wait(&NetError::Decode("x".into()), 0, 0.0).is_none());
        assert!(retry_wait(&NetError::NotSignedIn, 0, 0.0).is_none());
        assert!(retry_wait(&NetError::Decode(cl_net::api::TOO_LARGE_MSG.into()), 0, 0.0).is_none());
    }

    #[tokio::test]
    async fn gate_bounds_concurrency_and_serves_newest_first() {
        let gate = DownloadGate::new(2);
        let a = gate.acquire().await;
        let b = gate.acquire().await;
        assert_eq!(gate.load(), (2, 0));
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut tasks = Vec::new();
        for i in 0..4u32 {
            let (g, o) = (gate.clone(), order.clone());
            tasks.push(tokio::spawn(async move { let _p = g.acquire().await; o.lock().unwrap().push(i); tokio::task::yield_now().await; }));
            while gate.load().1 < (i + 1) as usize { tokio::task::yield_now().await; } // queued in request order
        }
        assert_eq!(gate.load(), (2, 4));
        drop(a);
        drop(b);
        for t in tasks { t.await.unwrap(); }
        let got = order.lock().unwrap().clone();
        assert_eq!(&got[..2], &[3, 2], "the two newest requests go first: {got:?}");
        assert_eq!(gate.load(), (0, 0));
    }

    #[tokio::test]
    async fn a_cancelled_waiter_leaves_the_queue_and_never_holds_a_slot() {
        let gate = DownloadGate::new(1);
        let held = gate.acquire().await;
        let g2 = gate.clone();
        let waiting = tokio::spawn(async move { let _p = g2.acquire().await; });
        while gate.load().1 < 1 { tokio::task::yield_now().await; }
        waiting.abort();
        let _ = waiting.await;
        assert_eq!(gate.load(), (1, 0), "the aborted waiter is gone");
        drop(held);
        assert_eq!(gate.load(), (0, 0));
        let _again = gate.acquire().await; // not wedged
    }

    #[tokio::test]
    async fn a_slot_handed_to_a_waiter_that_is_cancelled_is_passed_on() {
        // current-thread runtime: after `drop(held)` the waiter has been GRANTED the slot but has not run yet; aborting it now is the race.
        let gate = DownloadGate::new(1);
        let held = gate.acquire().await;
        let g1 = gate.clone();
        let w1 = tokio::spawn(async move { let _p = g1.acquire().await; });
        while gate.load().1 < 1 { tokio::task::yield_now().await; }
        drop(held);
        assert_eq!(gate.load(), (1, 0), "granted to w1");
        w1.abort();
        let _ = w1.await;
        assert_eq!(gate.load(), (0, 0), "the granted-but-cancelled slot came back");
        let _again = gate.acquire().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_burst_of_requests_never_runs_more_than_the_limit() {
        let gate = DownloadGate::new(MAX_CONCURRENT_DOWNLOADS);
        let peak = Arc::new(Mutex::new((0usize, 0usize)));
        let mut tasks = Vec::new();
        for _ in 0..40 {
            let (g, p) = (gate.clone(), peak.clone());
            tasks.push(tokio::spawn(async move {
                let _permit = g.acquire().await;
                { let mut p = p.lock().unwrap(); p.0 += 1; p.1 = p.1.max(p.0); }
                tokio::time::sleep(Duration::from_millis(50)).await;
                p.lock().unwrap().0 -= 1;
            }));
        }
        for t in tasks { t.await.unwrap(); }
        assert_eq!(peak.lock().unwrap().1, MAX_CONCURRENT_DOWNLOADS);
        assert_eq!(gate.load(), (0, 0));
    }
    #[tokio::test(start_paused = true)]
    async fn a_throttle_holds_every_download_back_together() {
        let gate = DownloadGate::new(4);
        let t0 = tokio::time::Instant::now();
        gate.note_throttle(Duration::from_secs(20));
        gate.note_throttle(Duration::from_secs(5)); // a shorter one never shortens the cooldown
        let mut tasks = Vec::new();
        for _ in 0..10 {
            let g = gate.clone();
            tasks.push(tokio::spawn(async move { let _p = g.start().await; tokio::time::Instant::now() }));
        }
        for t in tasks { assert!(t.await.unwrap() - t0 >= Duration::from_secs(20), "nobody starts inside the cooldown"); }
        assert_eq!(gate.load(), (0, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn a_later_throttle_extends_the_wait_and_no_cooldown_costs_nothing() {
        let gate = DownloadGate::new(2);
        let t0 = tokio::time::Instant::now();
        let _free = gate.start().await; // no cooldown: immediate
        assert_eq!(tokio::time::Instant::now(), t0);
        gate.note_throttle(Duration::from_secs(10));
        let g = gate.clone();
        let waiter = tokio::spawn(async move { g.cooled_down().await; tokio::time::Instant::now() });
        tokio::time::sleep(Duration::from_secs(5)).await;
        gate.note_throttle(Duration::from_secs(30)); // extends to t0 + 35
        assert!(waiter.await.unwrap() - t0 >= Duration::from_secs(35));
    }
}
