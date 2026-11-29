//! Receiver-side rate limiting per sender and the sender-side ~30 Hz gate — a port of desktop
//! `utils/annotationRate.ts` with the clock passed in.

/// Receiver budget per sender: 400/s sustained, burst 600 (a 240 Hz pen plus control messages).
/// Over budget is DROPPED, never queued.
pub const DEFAULT_PER_SECOND: f64 = 400.0;
pub const DEFAULT_BURST: f64 = 600.0;
/// Sender side: stroke packets go at most this often (a trailing flush carries the rest).
pub const OUTBOUND_MIN_INTERVAL_MS: i64 = 33;

#[derive(Debug, Clone)]
pub struct PerSenderRateLimiter {
    per_second: f64,
    burst: f64,
    buckets: Vec<(String, f64, i64)>,
}

impl Default for PerSenderRateLimiter {
    fn default() -> Self {
        Self::new(DEFAULT_PER_SECOND, DEFAULT_BURST)
    }
}

impl PerSenderRateLimiter {
    pub fn new(per_second: f64, burst: f64) -> Self {
        Self { per_second, burst, buckets: Vec::new() }
    }

    /// True if the packet may be processed; false to drop it.
    pub fn allow(&mut self, sender: &str, now: i64) -> bool {
        let i = match self.buckets.iter().position(|b| b.0 == sender) {
            Some(i) => i,
            None => {
                self.buckets.push((sender.to_owned(), self.burst, now));
                self.buckets.len() - 1
            }
        };
        let b = &mut self.buckets[i];
        let elapsed = (now - b.2).max(0) as f64 / 1000.0;
        b.1 = (b.1 + elapsed * self.per_second).min(self.burst);
        b.2 = now;
        if b.1 < 1.0 {
            return false;
        }
        b.1 -= 1.0;
        true
    }

    /// Forget a sender (they left) so the table cannot grow without bound.
    pub fn forget(&mut self, sender: &str) {
        self.buckets.retain(|b| b.0 != sender);
    }
}

/// Leading + trailing throttle, clock-free: the platform owns the timer.
#[derive(Debug, Clone)]
pub struct LeadingTrailingGate {
    min_interval_ms: i64,
    last: Option<i64>,
    due: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateAction {
    /// Run now.
    Fire,
    /// A trailing run is booked for this time (ms); nothing to do yet.
    Scheduled(i64),
}

impl LeadingTrailingGate {
    pub fn new(min_interval_ms: i64) -> Self {
        Self { min_interval_ms, last: None, due: None }
    }
    pub fn request(&mut self, now: i64) -> GateAction {
        if let Some(d) = self.due {
            return GateAction::Scheduled(d);
        }
        let wait = self.last.map(|l| l + self.min_interval_ms - now).unwrap_or(0);
        if wait <= 0 {
            self.last = Some(now);
            return GateAction::Fire;
        }
        self.due = Some(now + wait);
        GateAction::Scheduled(now + wait)
    }
    /// The booked trailing run, if any.
    pub fn due(&self) -> Option<i64> {
        self.due
    }
    /// The platform timer fired: true when the trailing run should happen now.
    pub fn poll(&mut self, now: i64) -> bool {
        match self.due {
            Some(d) if now >= d => {
                self.due = None;
                self.last = Some(now);
                true
            }
            _ => false,
        }
    }
    /// Run a pending trailing run now (teardown); true if there was one.
    pub fn flush(&mut self, now: i64) -> bool {
        if self.due.take().is_some() {
            self.last = Some(now);
            return true;
        }
        false
    }
    pub fn cancel(&mut self) {
        self.due = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_a_burst_then_drops_until_tokens_refill() {
        let mut l = PerSenderRateLimiter::new(10.0, 5.0);
        for _ in 0..5 {
            assert!(l.allow("a", 0));
        }
        assert!(!l.allow("a", 0));
        assert!(l.allow("a", 100));
        assert!(!l.allow("a", 100));
    }

    #[test]
    fn refill_never_exceeds_burst_senders_independent_forget_resets() {
        let mut l = PerSenderRateLimiter::new(10.0, 3.0);
        let n = (0..10).filter(|_| l.allow("a", 1_000_000)).count();
        assert_eq!(n, 3);
        assert!(l.allow("b", 1_000_000));
        l.forget("a");
        assert!(l.allow("a", 1_000_000));
    }

    #[test]
    fn a_clock_that_goes_backwards_does_not_mint_tokens() {
        let mut l = PerSenderRateLimiter::new(10.0, 1.0);
        assert!(l.allow("a", 1000));
        assert!(!l.allow("a", 500));
    }

    #[test]
    fn defaults_pass_a_240hz_stroke_and_cap_a_flood() {
        let mut l = PerSenderRateLimiter::default();
        let ok = (0..240).filter(|i| l.allow("a", (*i as f64 * 1000.0 / 240.0) as i64)).count();
        assert_eq!(ok, 240);
        let mut f = PerSenderRateLimiter::default();
        let admitted = (0..100_000).filter(|i| f.allow("x", (*i as f64 / 100.0) as i64)).count();
        assert!(admitted as f64 <= DEFAULT_BURST + DEFAULT_PER_SECOND + 1.0, "{admitted}");
    }

    #[test]
    fn gate_leading_then_one_trailing_run_per_interval() {
        let mut g = LeadingTrailingGate::new(33);
        assert_eq!(g.request(0), GateAction::Fire);
        assert_eq!(g.request(4), GateAction::Scheduled(33));
        assert_eq!(g.request(10), GateAction::Scheduled(33));
        assert!(!g.poll(32));
        assert!(g.poll(33));
        assert_eq!(g.request(40), GateAction::Scheduled(66));
    }

    #[test]
    fn gate_240hz_for_one_second_is_about_30_runs() {
        let mut g = LeadingTrailingGate::new(33);
        let mut runs = 0;
        for i in 0..240 {
            let t = (i as f64 * 1000.0 / 240.0) as i64;
            if g.poll(t) {
                runs += 1;
            }
            if g.request(t) == GateAction::Fire {
                runs += 1;
            }
        }
        assert!((28..=32).contains(&runs), "{runs}");
    }

    #[test]
    fn gate_flush_runs_pending_cancel_drops_it() {
        let mut g = LeadingTrailingGate::new(33);
        g.request(0);
        g.request(1);
        assert!(g.flush(2));
        assert!(!g.flush(3));
        g.request(100);
        g.request(101);
        g.cancel();
        assert_eq!(g.due(), None);
    }
}
