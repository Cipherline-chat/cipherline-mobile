//! The account's own `/auth/me`, read PATIENTLY for the Settings → Profile editor (owner bug 2026-11-29: "I couldn't open my profile on a
//! new account. It had a try again button").
//!
//! The editor used to make ONE attempt and show "Couldn't load your profile." + Try again on any failure. A brand-new account is exactly
//! when a single attempt is fragile: its first minutes fire a burst of `GET /auth/me` (onboarding, the post-sign-up open, the rename's
//! `user:username_updated` re-read, level-up checks after the first achievements, the public-avatar backfill, the profile pane itself),
//! and the route has its own 60-per-minute throttle whose `Retry-After` is usually longer than the 10 s the API client waits out once; a
//! network change or a rolling server restart in those first seconds is the other transient cause. None of these mean the profile is
//! missing, so they are retried here (with back-off, bounded) before the editor ever shows an error. What is NOT transient (the session
//! is gone, the server refused the request) gives up at once: retrying cannot help and the user should see it.
//!
//! "No avatar / banner yet" is not a failure anywhere in this path: the fields are simply null on a fresh account and the editor shows
//! the empty pickers.
use std::time::Duration;

use cl_net::NetError;
use serde_json::Value;

use crate::engine::Engine;
use crate::Result;

/// At most this many attempts in total (the first + retries).
pub const MAX_ATTEMPTS: u32 = 6;
/// The total time spent waiting between attempts never goes past this; the screen says "Loading…" meanwhile.
pub const MAX_TOTAL_WAIT: Duration = Duration::from_secs(25);
/// A server `Retry-After` longer than this is not ridden out here (Try again stays available).
pub const MAX_429_WAIT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryStep {
    /// Wait this long, then try again.
    Retry(Duration),
    /// Show the error (with Try again).
    GiveUp,
}

/// What to do after attempt number `failed_attempts` (1-based) failed with `err`, having already waited `waited` in total. Pure.
pub fn retry_step(err: &NetError, failed_attempts: u32, waited: Duration) -> RetryStep {
    if failed_attempts >= MAX_ATTEMPTS { return RetryStep::GiveUp }
    let wait = match err {
        // The account is still being set up on this phone (the session's tokens are not installed yet): ask again shortly.
        NetError::NotSignedIn => Duration::from_millis(500),
        // Rate limited: the server says when. Missing / zero = 2 s; longer than MAX_429_WAIT = not worth the wait here.
        NetError::Api { status: 429, retry_after, .. } => {
            let s = Duration::from_secs(retry_after.unwrap_or(2).max(1));
            if s > MAX_429_WAIT { return RetryStep::GiveUp }
            s
        }
        // Network, timeout, 5xx, 408: exponential back-off 0.5 s, 1 s, 2 s, 4 s, 4 s.
        e if e.is_transient() => Duration::from_millis(500u64 << (failed_attempts - 1).min(3)),
        // 401 after the client's own refresh (the session is gone), any other 4xx, a bad body, a configuration problem: final.
        _ => return RetryStep::GiveUp,
    };
    if waited + wait > MAX_TOTAL_WAIT { RetryStep::GiveUp } else { RetryStep::Retry(wait) }
}

impl Engine {
    /// `GET /auth/me`, retried by [`retry_step`] before an error comes back.
    pub async fn auth_me_patient(&self) -> Result<Value> {
        let mut failed = 0u32;
        let mut waited = Duration::ZERO;
        loop {
            match self.api.request::<Value>(cl_net::reqwest::Method::GET, "/auth/me", None::<&()>, true).await {
                Ok(v) => return Ok(v),
                Err(e) => {
                    failed += 1;
                    match retry_step(&e, failed, waited) {
                        RetryStep::Retry(d) => { tokio::time::sleep(d).await; waited += d; }
                        RetryStep::GiveUp => return Err(e.into()),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(status: u16, retry_after: Option<u64>) -> NetError {
        NetError::Api { status, message: "x".into(), code: None, retry_after }
    }
    fn total_until_give_up(e: &NetError) -> (u32, Duration) {
        let (mut n, mut w) = (0u32, Duration::ZERO);
        loop {
            n += 1;
            match retry_step(e, n, w) { RetryStep::Retry(d) => w += d, RetryStep::GiveUp => return (n, w) }
        }
    }

    #[test]
    fn transient_failures_retry_with_backoff() {
        for e in [NetError::Offline("x".into()), NetError::Timeout, api(500, None), api(502, None), api(503, None), api(408, None)] {
            assert_eq!(retry_step(&e, 1, Duration::ZERO), RetryStep::Retry(Duration::from_millis(500)), "{e:?}");
            assert_eq!(retry_step(&e, 2, Duration::from_millis(500)), RetryStep::Retry(Duration::from_secs(1)), "{e:?}");
            assert_eq!(retry_step(&e, 3, Duration::from_millis(1500)), RetryStep::Retry(Duration::from_secs(2)), "{e:?}");
            assert_eq!(retry_step(&e, 4, Duration::from_millis(3500)), RetryStep::Retry(Duration::from_secs(4)), "{e:?}");
            assert_eq!(retry_step(&e, 5, Duration::from_millis(7500)), RetryStep::Retry(Duration::from_secs(4)), "the back-off is capped at 4 s");
        }
    }

    #[test]
    fn a_session_still_being_set_up_is_waited_for() {
        assert_eq!(retry_step(&NetError::NotSignedIn, 1, Duration::ZERO), RetryStep::Retry(Duration::from_millis(500)));
        assert_eq!(retry_step(&NetError::NotSignedIn, 5, Duration::from_secs(2)), RetryStep::Retry(Duration::from_millis(500)));
    }

    #[test]
    fn rate_limits_follow_retry_after_within_reason() {
        assert_eq!(retry_step(&api(429, Some(3)), 1, Duration::ZERO), RetryStep::Retry(Duration::from_secs(3)));
        assert_eq!(retry_step(&api(429, None), 1, Duration::ZERO), RetryStep::Retry(Duration::from_secs(2)), "no header = 2 s");
        assert_eq!(retry_step(&api(429, Some(0)), 1, Duration::ZERO), RetryStep::Retry(Duration::from_secs(1)), "never a busy loop");
        assert_eq!(retry_step(&api(429, Some(15)), 1, Duration::ZERO), RetryStep::Retry(Duration::from_secs(15)), "boundary: 15 s is waited");
        assert_eq!(retry_step(&api(429, Some(16)), 1, Duration::ZERO), RetryStep::GiveUp, "boundary: 16 s is not");
        assert_eq!(retry_step(&api(429, Some(59)), 1, Duration::ZERO), RetryStep::GiveUp);
    }

    #[test]
    fn final_answers_are_not_retried() {
        for e in [api(401, None), api(403, None), api(404, None), api(400, None), NetError::Decode("x".into()), NetError::Config("x".into())] {
            assert_eq!(retry_step(&e, 1, Duration::ZERO), RetryStep::GiveUp, "{e:?}");
        }
    }

    #[test]
    fn the_retries_are_bounded_in_count_and_time() {
        // Offline the whole time: 6 attempts, 0.5+1+2+4+4 = 11.5 s of waiting, then the error.
        assert_eq!(total_until_give_up(&NetError::Timeout), (MAX_ATTEMPTS, Duration::from_millis(11_500)));
        // Rate limited with 10 s each time: 10 + 10 = 20 s; a third 10 s would pass 25 s.
        assert_eq!(total_until_give_up(&api(429, Some(10))), (3, Duration::from_secs(20)));
        // The attempt cap applies to every retryable kind.
        assert_eq!(total_until_give_up(&NetError::NotSignedIn).0, MAX_ATTEMPTS);
        for n in MAX_ATTEMPTS..MAX_ATTEMPTS + 3 { assert_eq!(retry_step(&NetError::Timeout, n, Duration::ZERO), RetryStep::GiveUp); }
        // Never past the total budget, whatever the kind.
        assert_eq!(retry_step(&NetError::Timeout, 2, Duration::from_millis(24_500)), RetryStep::GiveUp);
        assert_eq!(retry_step(&NetError::Timeout, 2, Duration::from_secs(24)), RetryStep::Retry(Duration::from_secs(1)), "boundary: exactly 25 s total is allowed");
    }
}
