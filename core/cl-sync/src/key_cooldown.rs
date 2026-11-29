//! One shared cool-down for the background passes that ask the server for key material and counts (phone-battery-keys).
//!
//! The owner's delivery log showed the same few requests repeated every 0.5-1.2 s for seconds (`[E2EE:UNANSWERED] viewers`),
//! 24 servers' unread counts failing inside 20 ms, and key-request failures in same-millisecond bursts. Each PASS (a key pull, a
//! serve pass, a delivery reconcile, a queued key request) already knew how to stop itself when the server said "not now", but
//! none of them knew what the OTHERS had just been told: pass N+1 asked the same route again, got the same answer, and logged it
//! again. Every such answer now goes through here:
//!
//!  * a 429 / 5xx (the server is limiting or sick) holds ALL of these passes off for `max(Retry-After, 11 s for a 429, an
//!    exponential 2 s .. 30 s)` plus up to 50 % jitter (the `/viewers` window is 10 s; waiting less just hits it again);
//!  * a transport failure ("no answer": no link, DNS, a socket the OS cut) holds them off 2 s, 4 s .. 30 s, and is lifted the
//!    moment the link is proven again (the socket opens / the app returns), so a network that comes back is never waited out;
//!  * a success resets the exponential step. It never shortens a block that is still running.
//!
//! The push WAKE pass is deliberately NOT gated (a notification must not wait on a back-off earned by a screen-only pass), and
//! neither is anything a person pressed (Ask again, sending). A held-off pass does NOT drop its work: the envelopes stay on the
//! server, the requests stay open, and each pass schedules ONE follow-up for when the block ends.
use cl_net::NetError;

use crate::engine::Engine;

/// A 429 without a `Retry-After`: past the longest window of the key routes (`/viewers`: 20 per 10 s).
pub const THROTTLE_DEFAULT_MS: i64 = 11_000;
const EXP_BASE_MS: i64 = 2_000;
const EXP_MAX_MS: i64 = 30_000;
const RETRY_AFTER_MAX_MS: i64 = 60_000;
/// Passes allowed to make their first request at the same time (a reconnect used to start one per server, 24 at once).
pub const PASSES_IN_FLIGHT: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Server, Transport }

/// What a failed request says about the server: `None` = not a reason to hold anything off (a real refusal, a decode error).
pub fn kind_of(e: &NetError) -> Option<Kind> {
    match e {
        NetError::Api { status, .. } if *status == 429 || *status >= 500 || *status == 408 => Some(Kind::Server),
        NetError::Offline(_) | NetError::Timeout => Some(Kind::Transport),
        _ => None,
    }
}

#[derive(Default)]
pub struct Cooldown { server_until: i64, server_fails: u32, transport_until: i64, transport_fails: u32 }

/// The wait after the `fails`-th failure in a row. `floor_ms`: what the server asked for (or the 429 default); `jitter`: 0..1.
/// `scale` divides the DERIVED parts only (tests compress them; a Retry-After the server really sent is honoured as sent).
pub fn wait_ms(fails: u32, retry_after_ms: Option<i64>, default_floor_ms: i64, jitter: f64, scale: i64) -> i64 {
    let exp = (EXP_BASE_MS << (fails.max(1) - 1).min(4)).min(EXP_MAX_MS) / scale;
    let header = retry_after_ms.map(|r| r.clamp(0, RETRY_AFTER_MAX_MS));
    let floor = header.unwrap_or(default_floor_ms / scale).max(exp);
    let cap = header.unwrap_or(0).max(EXP_MAX_MS / scale);
    cap.min(floor + (jitter.clamp(0.0, 1.0) * floor as f64 * 0.5) as i64)
}

impl Cooldown {
    pub fn remaining_ms(&self, now: i64) -> i64 { (self.server_until.max(self.transport_until) - now).max(0) }

    /// Record a failed request; returns the wait it added (0 when the failure is not a reason to hold off).
    pub fn on_error(&mut self, now: i64, e: &NetError, jitter: f64, scale: i64) -> i64 {
        let Some(kind) = kind_of(e) else { return 0 };
        let ra = if let NetError::Api { retry_after: Some(s), .. } = e { Some(*s as i64 * 1000) } else { None };
        match kind {
            Kind::Server => {
                // Failures that arrive while a block is already running (requests that were in flight together) are ONE episode: they
                // extend the block if they ask for longer, but do not climb the exponential steps three at a time.
                if self.server_until <= now { self.server_fails += 1; }
                let default = if matches!(e, NetError::Api { status: 429, .. }) { THROTTLE_DEFAULT_MS } else { 0 };
                let w = wait_ms(self.server_fails.max(1), ra, default, jitter, scale);
                self.server_until = self.server_until.max(now + w);
                w
            }
            Kind::Transport => {
                if self.transport_until <= now { self.transport_fails += 1; }
                let w = wait_ms(self.transport_fails.max(1), None, 0, jitter, scale);
                self.transport_until = self.transport_until.max(now + w);
                w
            }
        }
    }

    /// A key route answered: the exponential steps start over (a block still running is left to run out).
    pub fn on_ok(&mut self) { self.server_fails = 0; self.transport_fails = 0; }

    /// The link is proven again (a socket opened, the app came back): a transport block is stale.
    pub fn clear_transport(&mut self) { self.transport_until = 0; self.transport_fails = 0; }

    pub fn clear_all(&mut self) { *self = Self::default(); }
}

fn jitter() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d.subsec_nanos() % 1000) as f64 / 1000.0).unwrap_or(0.5)
}
fn scale() -> i64 { if cfg!(test) { 100 } else { 1 } }

/// Test builds only: `CL_COOLDOWN_OFF=1` turns the shared cool-down, the pass slots and the backgrounded serve gate off, which is exactly
/// `agent/channel-blank` as far as these passes go. The negative control of `phone_battery_tests` (they must FAIL with it set).
#[cfg(test)]
pub(crate) fn disabled_for_tests() -> bool { std::env::var_os("CL_COOLDOWN_OFF").is_some() }
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn disabled_for_tests() -> bool { false }

impl Engine {
    /// Milliseconds the key / reconcile passes must still stay quiet (0 = go).
    pub(crate) fn cooldown_remaining_ms(&self) -> i64 {
        if disabled_for_tests() { return 0; }
        self.pacing().lock().unwrap_or_else(|e| e.into_inner()).cooldown.remaining_ms(cl_net::api::now_ms())
    }

    /// A key / count request failed: hold the passes off if the failure says the server (or the link) is not answering.
    pub(crate) fn cooldown_note_error(&self, e: &NetError) {
        self.pacing().lock().unwrap_or_else(|x| x.into_inner()).cooldown.on_error(cl_net::api::now_ms(), e, jitter(), scale());
    }

    pub(crate) fn cooldown_note_ok(&self) { self.pacing().lock().unwrap_or_else(|x| x.into_inner()).cooldown.on_ok(); }

    /// The link is proven again: forget a transport block (a 429 / 5xx block is the server's word and stays).
    pub(crate) fn cooldown_link_proven(&self) { self.pacing().lock().unwrap_or_else(|x| x.into_inner()).cooldown.clear_transport(); }

    /// Start of a pass: wait for one of `PASSES_IN_FLIGHT` slots (a reconnect used to start every server's pass at once, so the
    /// failure that would have stopped the rest arrived after they were all on the wire), then look at the cool-down. `None` =
    /// held off: make no request and write no log line, the caller schedules its one follow-up. The permit is for the pass's FIRST
    /// request only; later requests of a pass are sequential and a long serve pass must not starve the others.
    pub(crate) async fn key_pass_enter(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        let sem = if disabled_for_tests() { std::sync::Arc::new(tokio::sync::Semaphore::new(1 << 20)) } else { self.pacing().lock().unwrap_or_else(|e| e.into_inner()).pass_sem.clone() };
        let permit = sem.acquire_owned().await.ok()?;
        if self.cooldown_remaining_ms() > 0 { return None; }
        Some(permit)
    }

    /// Tests compress waits; a test that needs the block to hold uses a real `Retry-After`.
    pub(crate) fn cooldown_wait_scaled(&self, ms: u64) -> u64 { if cfg!(test) { ms / 100 } else { ms } }

    /// How long a follow-up should sleep: its own base, but never less than the block that is still running.
    pub(crate) fn follow_up_wait_ms(&self, base_ms: u64) -> u64 {
        self.cooldown_wait_scaled(base_ms).max(self.cooldown_remaining_ms().max(0) as u64 + if cfg!(test) { 0 } else { 250 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn api(status: u16, ra: Option<u64>) -> NetError { NetError::Api { status, message: String::new(), code: None, retry_after: ra } }

    #[test]
    fn a_429_without_retry_after_holds_past_the_viewers_window_and_a_header_is_honoured() {
        assert_eq!(wait_ms(1, None, THROTTLE_DEFAULT_MS, 0.0, 1), 11_000, "past the 10 s `/viewers` window");
        assert_eq!(wait_ms(1, Some(20_000), THROTTLE_DEFAULT_MS, 0.0, 1), 20_000, "Retry-After as sent");
        assert_eq!(wait_ms(1, Some(600_000), THROTTLE_DEFAULT_MS, 1.0, 1), 60_000, "capped at a minute");
        assert_eq!(wait_ms(1, None, THROTTLE_DEFAULT_MS, 1.0, 1), 16_500, "+50 % jitter at most");
        assert_eq!(wait_ms(1, None, 0, 0.0, 1), 2_000);
        assert_eq!(wait_ms(3, None, 0, 0.0, 1), 8_000);
        assert_eq!(wait_ms(9, None, 0, 0.0, 1), 30_000, "exponential stops at 30 s");
    }

    #[test]
    fn only_a_server_or_link_failure_holds_things_off_and_success_does_not_lift_a_running_block() {
        let mut c = Cooldown::default();
        let t = 1_000_000;
        assert_eq!(c.on_error(t, &api(403, None), 0.0, 1), 0, "a real refusal is not a back-off");
        assert_eq!(c.on_error(t, &NetError::Decode("x".into()), 0.0, 1), 0);
        assert_eq!(c.remaining_ms(t), 0);
        assert_eq!(c.on_error(t, &api(429, None), 0.0, 1), 11_000);
        assert_eq!(c.remaining_ms(t + 1_000), 10_000);
        c.on_ok();
        assert_eq!(c.remaining_ms(t + 1_000), 10_000, "a success elsewhere does not shorten the server's word");
        assert_eq!(c.on_error(t, &api(503, None), 0.0, 1), 2_000, "the step started over after the success");
    }

    #[test]
    fn a_transport_block_is_lifted_when_the_link_is_proven_but_a_429_is_not() {
        let mut c = Cooldown::default();
        let t = 5_000_000;
        c.on_error(t, &NetError::Offline("dns".into()), 0.0, 1);
        c.on_error(t + 1, &NetError::Offline("dns".into()), 0.0, 1);
        assert_eq!(c.remaining_ms(t), 2_001, "two requests that were in flight together are one episode: 2 s, not 4");
        c.on_error(t + 2_500, &NetError::Offline("dns".into()), 0.0, 1);
        assert_eq!(c.remaining_ms(t + 2_500), 4_000, "the next episode doubles: not a fixed retry");
        c.clear_transport();
        assert_eq!(c.remaining_ms(t), 0);
        c.on_error(t, &api(429, Some(30)), 0.0, 1);
        c.clear_transport();
        assert_eq!(c.remaining_ms(t), 30_000);
    }
}
