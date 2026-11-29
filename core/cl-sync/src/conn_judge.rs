//! When the app may SAY it is offline (lane conn-stability).
//!
//! The owner's phone loses its socket every one to five minutes (resets, aborts, lookups that fail for a few seconds: a phone
//! changes network and its radio naps) and the app used to announce every one of them ("You're offline", "Reconnecting…" in
//! the headers, a "Queued" composer) for the second the redial took. This is the one place that decides what the UI is told.
//!
//! The rule, in one paragraph. The UI is told `Reconnecting` only when the connection has been down CONTINUOUSLY for
//! [`GRACE_MS`] AND (the OS reports no validated network, or at least [`FAILS_TO_SHOW`] redials in a row have failed, or the
//! outage has lasted [`HARD_MS`] whatever the OS says). A reconnect that wins inside the grace period is completely silent.
//! Once shown it stays at least [`MIN_SHOW_MS`] (no flicker); a new outage has to earn its own grace again. A cold start that is
//! still connecting after the grace says `Connecting` (it is not an outage). `Paused` / `Stopped` are policy, not weather: they
//! pass straight through.
//!
//! Pure: no clock, no timer. The engine feeds it inputs with `now` and asks [`ConnJudge::next_wake`] when to look again.
use cl_net::gateway::ConnState;

/// How long the connection must be down, without a break, before anything is shown. 4.5 s: a redial (immediate, then 0.5-1 s
/// after a lookup failure, then 2 s) plus a TLS + upgrade handshake on a weak link is normally done inside 3 s, while a person
/// who looks at the screen waits ~5 s before they believe something is wrong.
pub const GRACE_MS: i64 = 4_500;
/// Once the notice is up it stays this long, so a link that returns a moment later does not make it flash.
pub const MIN_SHOW_MS: i64 = 3_000;
/// Down this long with the OS claiming a validated network (a captive portal, our server down): say so anyway.
pub const HARD_MS: i64 = 15_000;
/// Consecutive failed dials that count as "reconnects are failing".
pub const FAILS_TO_SHOW: u32 = 2;
/// An HTTP reply from our own server proves Cipherline is reachable for this long (the foreground poll runs every 30 s, so a phone whose
/// socket cannot connect — a proxy / VPN / carrier that blocks WebSocket upgrades — but whose REST calls work keeps renewing it).
pub const HTTP_FRESH_MS: i64 = 120_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    /// Nothing to announce (connected, or down for less than the grace period).
    Quiet,
    Connecting,
    Reconnecting,
    Paused,
    Stopped,
}

/// What a finished outage looked like, for the troubleshooting log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropRecord {
    pub cause: String,
    pub gap_ms: i64,
    pub shown_ms: Option<i64>,
    pub failed_dials: u32,
    pub os_validated: Option<bool>,
    pub dial_causes: Vec<String>,
}

impl DropRecord {
    /// One scrubbed-safe line (no ids, no addresses): `conn: drop …`.
    pub fn line(&self) -> String {
        let ui = match self.shown_ms {
            None => "silent".to_owned(),
            Some(ms) => format!("offline notice shown {:.1}s", ms as f64 / 1000.0),
        };
        let os = match self.os_validated { Some(true) => "validated", Some(false) => "not validated", None => "unknown" };
        let dials = if self.dial_causes.is_empty() { String::new() } else { format!(" dials=[{}]", self.dial_causes.join("; ")) };
        format!("conn: drop cause={} gap={:.1}s ui={ui} failed_dials={} os={os}{dials}", self.cause, self.gap_ms as f64 / 1000.0, self.failed_dials)
    }
}

pub struct ConnJudge {
    started: bool,
    ever_open: bool,
    raw: ConnState,
    /// When the current continuous outage began (`None` = connected, paused, stopped).
    down_since: Option<i64>,
    fails: u32,
    os_validated: Option<bool>,
    /// When the OS began saying the default network is not validated (cleared by a validated verdict or by a socket round trip, which proves the link).
    os_down_since: Option<i64>,
    /// When the notice went up (`None` = not up).
    shown_since: Option<i64>,
    /// How long the notice has already been up during the outage in progress (spans that ended before the outage did).
    shown_span_ms: i64,
    /// The instant from which the notice that is up still counts toward the outage in progress. A notice outlives the outage that raised it
    /// (it is held for [`MIN_SHOW_MS`]) and can even carry into the next one; time already booked into a [`DropRecord`] must never be
    /// counted again (calls-4: the owner's reports read `gap=422.7s ... notice shown 1132.1s` — 713.9 s of it was the PREVIOUS outage's).
    shown_from: i64,
    /// `shown_from` was moved to "now" by a [`DropRecord`] while the notice stayed up: the next outage to begin rebases it (once).
    shown_booked: bool,
    last: Shown,
    cause: Option<String>,
    dial_causes: Vec<String>,
    /// The last time an HTTP request got a real reply from the server / failed to reach it. A reply since the outage began means the
    /// server is reachable whatever the socket or the OS says (REST works, only the socket does not): no notice.
    http_ok: Option<i64>,
    http_fail: Option<i64>,
}

impl Default for ConnJudge {
    fn default() -> Self { Self::new() }
}

impl ConnJudge {
    pub fn new() -> Self {
        Self { started: false, ever_open: false, raw: ConnState::Stopped, down_since: None, fails: 0, os_validated: None, os_down_since: None, shown_since: None, shown_span_ms: 0, shown_from: 0, shown_booked: false, last: Shown::Stopped, cause: None, dial_causes: Vec::new(), http_ok: None, http_fail: None }
    }

    pub fn raw(&self) -> &ConnState { &self.raw }
    pub fn shown(&self) -> &Shown { &self.last }
    pub fn os_validated(&self) -> Option<bool> { self.os_validated }

    /// The gateway's state changed. Returns the record of an outage that just ended.
    pub fn on_state(&mut self, now: i64, s: &ConnState) -> Option<DropRecord> {
        let mut done = None;
        match s {
            ConnState::Open => {
                if let Some(since) = self.down_since.take() {
                    if self.ever_open || self.cause.is_some() {
                        done = Some(DropRecord {
                            cause: self.cause.take().unwrap_or_else(|| "unknown".into()),
                            gap_ms: (now - since).max(0),
                            shown_ms: self.take_shown(now),
                            failed_dials: self.fails,
                            os_validated: self.os_validated,
                            dial_causes: std::mem::take(&mut self.dial_causes),
                        });
                    }
                }
                self.cause = None;
                self.dial_causes.clear();
                self.fails = 0;
                self.ever_open = true;
                // a round trip proves the link: an older "not validated" verdict is stale
                self.os_down_since = None;
            }
            ConnState::Connecting | ConnState::Reconnecting { .. } => {
                if self.down_since.is_none() { self.down_since = Some(now); }
                if let ConnState::Reconnecting { attempt, .. } = s { self.fails = *attempt; }
            }
            ConnState::Paused | ConnState::Stopped => {
                self.down_since = None;
                self.fails = 0;
            }
        }
        self.started = true;
        self.raw = s.clone();
        done
    }

    /// An open socket ended (the first cause of an outage is the one kept: later ones are consequences).
    pub fn on_lost(&mut self, now: i64, cause: &str) {
        if self.down_since.is_none() { self.down_since = Some(now); }
        if self.cause.is_none() { self.cause = Some(cause.to_owned()); }
    }

    pub fn on_dial_failed(&mut self, cause: &str) {
        if self.dial_causes.len() < 4 { self.dial_causes.push(cause.to_owned()); }
        self.fails = self.fails.max(self.dial_causes.len() as u32);
    }

    /// The OS's verdict on the default network. A network the OS calls unusable counts as an outage even while the socket still looks open
    /// (a dead link is only noticed by the 35 s ack timeout): returns the record of such an outage when the verdict turns good again.
    pub fn on_os_network(&mut self, now: i64, validated: bool) -> Option<DropRecord> {
        self.os_validated = Some(validated);
        if !validated {
            if self.os_down_since.is_none() { self.os_down_since = Some(now); }
            return None;
        }
        let since = self.os_down_since.take()?;
        if self.down_since.is_some() { return None; } // the socket's own outage ends (and is recorded) when it opens again
        Some(DropRecord {
            cause: "the OS lost the network (socket never reported an error)".into(),
            gap_ms: (now - since).max(0),
            shown_ms: self.take_shown(now),
            failed_dials: 0,
            os_validated: Some(true),
            dial_causes: Vec::new(),
        })
    }

    /// An HTTP request got a real reply from the server (any status below 500: it reached us).
    pub fn on_http_ok(&mut self, now: i64) { self.http_ok = Some(now); }

    /// An HTTP request could not reach the server (no connection, timeout).
    pub fn on_http_fail(&mut self, now: i64) { self.http_fail = Some(now); }

    /// Whether the outage in progress is a socket-only problem: the server answered an HTTP request after the outage began, recently,
    /// and nothing has failed to reach it since.
    fn http_proves_reachable(&self, now: i64) -> bool {
        let Some(ok) = self.http_ok else { return false };
        if now - ok >= HTTP_FRESH_MS || self.http_fail.is_some_and(|f| f >= ok) { return false; }
        self.outage_since().map_or(true, |s| ok >= s)
    }

    /// Whether an HTTP verdict can change what is shown (an outage is in progress or a notice is up): the engine skips the feed otherwise.
    pub fn wants_http_verdicts(&self) -> bool {
        self.outage_since().is_some() || matches!(self.last, Shown::Reconnecting | Shown::Connecting)
    }

    /// A heartbeat answer arrived: the link works end to end, so an OS-only "not validated" verdict (no socket error behind it) is stale.
    pub fn on_round_trip(&mut self, _now: i64) {
        if self.down_since.is_none() { self.os_down_since = None; }
    }

    /// How long the notice was up during the outage that is ending (`None` = never), and forget it.
    fn take_shown(&mut self, now: i64) -> Option<i64> {
        let live = self.shown_since.map(|_| (now - self.shown_from).max(0)).unwrap_or(0);
        let total = self.shown_span_ms + live;
        self.shown_span_ms = 0;
        // Booked: a notice that is still up (its minimum display time) counts toward no outage until a new one begins.
        if self.shown_since.is_some() { self.shown_from = now; self.shown_booked = true; }
        if total > 0 || self.shown_since.is_some() { Some(total) } else { None }
    }

    /// When the current outage began: the socket's, or the OS's if that is earlier.
    fn outage_since(&self) -> Option<i64> {
        match (self.down_since, self.os_down_since) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// What the UI should be told right now; `Some` only when it differs from the last answer.
    pub fn evaluate(&mut self, now: i64) -> Option<Shown> {
        let want = self.want(now);
        // A notice still up from an outage that has ended counts toward the NEXT outage only from that outage's start.
        if self.shown_since.is_some() && self.shown_booked {
            if let Some(o) = self.outage_since() { if o > self.shown_from { self.shown_from = o; self.shown_booked = false; } }
        }
        if want == self.last { return None; }
        if want == Shown::Reconnecting {
            if self.shown_since.is_none() { self.shown_since = Some(now); self.shown_from = now; self.shown_booked = false; }
        } else if self.shown_since.take().is_some() {
            // A notice already booked into a record and released after its minimum display time (no new outage since) is a tail that
            // belongs to no outage: it adds nothing.
            if !self.shown_booked { self.shown_span_ms += (now - self.shown_from).max(0); }
            self.shown_booked = false;
        }
        self.last = want.clone();
        Some(want)
    }

    fn want(&self, now: i64) -> Shown {
        if !self.started { return Shown::Stopped; }
        match self.raw {
            ConnState::Paused => return Shown::Paused,
            ConnState::Stopped => return Shown::Stopped,
            _ => {}
        }
        // The notice is up: it stays until the minimum display time is over, then follows the connection.
        if self.last == Shown::Reconnecting {
            if let Some(t) = self.shown_since {
                if now - t < MIN_SHOW_MS { return Shown::Reconnecting; }
            }
        }
        let Some(since) = self.outage_since() else { return Shown::Quiet };
        let down = now - since;
        if down < GRACE_MS { return Shown::Quiet; }
        // Our server answers over HTTP while the socket is down / the OS doubts the network: not offline, whatever else says so.
        if self.http_proves_reachable(now) { return Shown::Quiet; }
        if !self.ever_open && self.cause.is_none() {
            // cold start, still connecting after the grace period: a plain "Connecting…", an outage only once the OS or the redials say so
            return if self.os_validated == Some(false) || self.fails >= FAILS_TO_SHOW || down >= HARD_MS { Shown::Reconnecting } else { Shown::Connecting };
        }
        if self.os_validated == Some(false) || self.fails >= FAILS_TO_SHOW || down >= HARD_MS { Shown::Reconnecting } else { Shown::Quiet }
    }

    /// When `evaluate` should be called again even if nothing else happens (`None` = no timer needed).
    pub fn next_wake(&self, now: i64) -> Option<i64> {
        let mut best: Option<i64> = None;
        let mut add = |t: i64| { if t > now { best = Some(best.map_or(t, |b| b.min(t))); } };
        if let Some(since) = self.outage_since() {
            add(since + GRACE_MS);
            add(since + HARD_MS);
        }
        if let (Shown::Reconnecting, Some(t)) = (&self.last, self.shown_since) { add(t + MIN_SHOW_MS); }
        if let Some(t) = self.http_ok { add(t + HTTP_FRESH_MS); }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(j: &mut ConnJudge, t: i64) -> Option<DropRecord> { let d = j.on_state(t, &ConnState::Open); j.evaluate(t); d }
    fn lose(j: &mut ConnJudge, t: i64, cause: &str) { j.on_lost(t, cause); j.on_state(t, &ConnState::Connecting); j.evaluate(t); }

    fn connected() -> ConnJudge {
        let mut j = ConnJudge::new();
        j.on_state(0, &ConnState::Connecting);
        j.evaluate(0);
        open(&mut j, 800);
        assert_eq!(j.shown(), &Shown::Quiet);
        j
    }

    #[test]
    fn a_reconnect_inside_the_grace_period_is_completely_silent() {
        let mut j = connected();
        lose(&mut j, 10_000, "reset by peer (104)");
        assert_eq!(j.shown(), &Shown::Quiet, "nothing at the moment of the drop");
        assert_eq!(j.evaluate(12_000), None);
        let rec = open(&mut j, 13_000).expect("a record of the drop");
        assert_eq!(j.shown(), &Shown::Quiet);
        assert_eq!(rec.gap_ms, 3_000);
        assert_eq!(rec.shown_ms, None);
        assert!(rec.line().contains("ui=silent") && rec.line().contains("reset by peer (104)"), "{}", rec.line());
    }

    #[test]
    fn a_single_failed_dial_is_not_an_outage_even_after_the_grace_period_when_the_os_says_the_network_is_fine() {
        let mut j = connected();
        j.on_os_network(9_500, true);
        lose(&mut j, 10_000, "aborted (103)");
        j.on_dial_failed("name lookup failed");
        j.on_state(10_700, &ConnState::Reconnecting { in_ms: 700, attempt: 1 });
        assert_eq!(j.evaluate(15_000), None, "one failure, OS validated, 5 s: still quiet");
        j.on_state(15_000, &ConnState::Connecting);
        assert_eq!(j.evaluate(16_000), None);
        assert_eq!(j.shown(), &Shown::Quiet);
    }

    #[test]
    fn a_network_the_os_calls_unvalidated_shows_the_notice_after_the_grace_period_and_not_before() {
        let mut j = connected();
        lose(&mut j, 10_000, "reset by peer (104)");
        j.on_os_network(10_000, false);
        assert_eq!(j.evaluate(14_400), None, "4.4 s: not yet");
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting));
    }

    #[test]
    fn two_failed_redials_in_a_row_show_it_even_if_the_os_still_says_validated() {
        let mut j = connected();
        j.on_os_network(9_500, true);
        lose(&mut j, 10_000, "closed by server 1001");
        for (i, t) in [10_500, 11_800].iter().enumerate() {
            j.on_dial_failed("dial timed out after 12 s");
            j.on_state(*t, &ConnState::Reconnecting { in_ms: 1000, attempt: i as u32 + 1 });
        }
        assert_eq!(j.evaluate(11_900), None, "failing, but inside the grace period");
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting));
    }

    #[test]
    fn a_long_outage_is_shown_after_fifteen_seconds_whatever_the_os_says() {
        let mut j = connected();
        j.on_os_network(9_500, true);
        lose(&mut j, 10_000, "no presence:ack");
        assert_eq!(j.evaluate(24_900), None);
        assert_eq!(j.evaluate(25_000), Some(Shown::Reconnecting));
        assert_eq!(j.next_wake(25_000), Some(28_000), "the minimum display time is the next thing to wait for");
    }

    #[test]
    fn once_shown_it_stays_for_the_minimum_time_and_does_not_flicker_on_a_quick_return() {
        let mut j = connected();
        lose(&mut j, 10_000, "reset by peer (104)");
        j.on_os_network(10_000, false);
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting));
        let rec = open(&mut j, 15_000).unwrap();
        assert_eq!(j.shown(), &Shown::Reconnecting, "back after 0.5 s: the notice is held");
        assert_eq!(j.evaluate(17_499), None);
        assert_eq!(j.evaluate(17_500), Some(Shown::Quiet), "released once it has been up 3 s");
        assert_eq!(rec.shown_ms, Some(500));
        assert!(rec.line().contains("offline notice shown"), "{}", rec.line());
    }

    #[test]
    fn a_second_blip_straight_after_does_not_retrigger_the_notice() {
        let mut j = connected();
        lose(&mut j, 10_000, "x");
        j.on_os_network(10_000, false);
        j.evaluate(14_500);
        open(&mut j, 15_000);
        j.evaluate(18_000);
        assert_eq!(j.shown(), &Shown::Quiet);
        j.on_os_network(18_100, true);
        lose(&mut j, 18_200, "reset by peer (104)");
        assert_eq!(j.evaluate(19_000), None, "a new outage has to earn its own grace");
        open(&mut j, 19_300);
        assert_eq!(j.shown(), &Shown::Quiet);
    }

    #[test]
    fn a_cold_start_connecting_for_a_while_says_connecting_not_offline() {
        let mut j = ConnJudge::new();
        j.on_state(0, &ConnState::Connecting);
        assert_eq!(j.evaluate(0), Some(Shown::Quiet), "no flash of Connecting at launch");
        assert_eq!(j.evaluate(4_400), None);
        assert_eq!(j.evaluate(4_500), Some(Shown::Connecting));
        assert_eq!(j.evaluate(10_000), None);
        open(&mut j, 11_000);
        assert_eq!(j.shown(), &Shown::Quiet);
    }

    #[test]
    fn paused_and_stopped_pass_straight_through() {
        let mut j = connected();
        j.on_state(20_000, &ConnState::Paused);
        assert_eq!(j.evaluate(20_000), Some(Shown::Paused));
        j.on_state(21_000, &ConnState::Stopped);
        assert_eq!(j.evaluate(21_000), Some(Shown::Stopped));
    }

    #[test]
    fn the_first_cause_is_kept_and_dial_failures_are_listed() {
        let mut j = connected();
        lose(&mut j, 10_000, "socket error: reset by peer (104)");
        j.on_lost(10_100, "something later");
        j.on_dial_failed("name lookup failed");
        j.on_dial_failed("name lookup failed");
        let rec = open(&mut j, 12_000).unwrap();
        assert_eq!(rec.cause, "socket error: reset by peer (104)");
        assert_eq!(rec.failed_dials, 2);
        assert!(rec.line().contains("dials=[name lookup failed; name lookup failed]"), "{}", rec.line());
    }

    #[test]
    fn a_network_the_os_has_lost_is_an_outage_even_while_the_socket_has_not_noticed_yet() {
        let mut j = connected();
        assert_eq!(j.on_os_network(10_000, false), None);
        assert_eq!(j.evaluate(14_400), None);
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting), "4.5 s after the verdict, with the socket still 'open'");
        let rec = j.on_os_network(20_000, true).expect("the outage is recorded when the verdict turns good");
        assert_eq!(rec.gap_ms, 10_000);
        assert!(rec.line().contains("OS lost the network") && rec.line().contains("offline notice shown"), "{}", rec.line());
        assert_eq!(j.evaluate(20_000), Some(Shown::Quiet), "shown for more than the minimum already");
    }

    #[test]
    fn the_log_still_says_the_notice_was_shown_when_it_was_released_before_the_socket_came_back() {
        let mut j = connected();
        j.on_os_network(10_000, false);
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting));
        // the network is back, the socket (killed by the OS meanwhile) has not reopened yet
        j.on_lost(20_000, "socket error: reset without a close frame");
        j.on_state(20_000, &ConnState::Connecting);
        j.on_os_network(20_100, true);
        assert_eq!(j.evaluate(23_000), Some(Shown::Quiet), "validated again, one failed dial at most: released after the minimum time");
        let rec = open(&mut j, 23_500).expect("record");
        assert!(rec.shown_ms.is_some_and(|m| m >= 8_000), "{rec:?}");
        assert!(rec.line().contains("offline notice shown"), "{}", rec.line());
    }

    #[test]
    fn a_short_os_hiccup_with_a_healthy_socket_is_silent() {
        let mut j = connected();
        j.on_os_network(10_000, false);
        assert_eq!(j.evaluate(12_000), None);
        let rec = j.on_os_network(13_000, true).unwrap();
        assert!(rec.line().contains("ui=silent"), "{}", rec.line());
        assert_eq!(j.evaluate(13_000), None);
        assert_eq!(j.next_wake(13_000), None);
    }

    #[test]
    fn an_ack_on_a_link_the_os_distrusts_clears_the_verdict() {
        let mut j = connected();
        j.on_os_network(10_000, false);
        j.on_round_trip(10_300);
        assert_eq!(j.evaluate(15_000), None, "a network that fails Android's own probe but carries our heartbeat is not offline");
        assert_eq!(j.shown(), &Shown::Quiet);
        // ...while one that never answers is
        let mut j = connected();
        j.on_os_network(10_000, false);
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting));
    }

    #[test]
    fn a_round_trip_clears_a_stale_not_validated_verdict() {
        let mut j = connected();
        lose(&mut j, 10_000, "x");
        j.on_os_network(10_000, false);
        open(&mut j, 11_000);
        assert_eq!(j.evaluate(30_000), None, "the socket opened: the link works, whatever an older verdict said");
        assert_eq!(j.shown(), &Shown::Quiet);
    }

    /// calls-4: the owner's reports said `gap=422.7s ... notice shown 1132.1s` — longer than the outage itself. The previous outage's
    /// shown time (713.9 s) stayed in the judge after its record and was added to the next one (713.9 + 418.2 = 1132.1).
    #[test]
    fn the_notice_time_of_one_outage_is_never_counted_in_the_next_one() {
        let mut j = connected();
        j.on_os_network(9_500, true);
        lose(&mut j, 10_000, "aborted (103)");
        j.on_os_network(10_000, false);
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting));
        let first = open(&mut j, 20_000).expect("first record");
        assert_eq!(first.gap_ms, 10_000);
        assert_eq!(first.shown_ms, Some(5_500));
        assert_eq!(j.shown(), &Shown::Quiet);
        // a second outage, also shown: it reports ITS OWN 5.5 s, not 5.5 + 5.5
        lose(&mut j, 100_000, "aborted (103)");
        j.on_os_network(100_000, false);
        assert_eq!(j.evaluate(104_500), Some(Shown::Reconnecting));
        let second = open(&mut j, 110_000).expect("second record");
        assert_eq!(second.gap_ms, 10_000);
        assert_eq!(second.shown_ms, Some(5_500), "{}", second.line());
        // a third, silent one reports silence (the old code reported the leftover of the second)
        lose(&mut j, 200_000, "reset by peer (104)");
        let third = open(&mut j, 201_000).expect("third record");
        assert_eq!(third.shown_ms, None, "{}", third.line());
    }

    #[test]
    fn the_tail_of_a_held_notice_after_its_record_belongs_to_no_outage() {
        let mut j = connected();
        j.on_os_network(9_500, true);
        lose(&mut j, 10_000, "aborted (103)");
        j.on_os_network(10_000, false);
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting));
        let first = open(&mut j, 15_000).expect("first record");
        assert_eq!(first.shown_ms, Some(500));
        assert_eq!(j.evaluate(17_500), Some(Shown::Quiet), "released after the minimum display time");
        // the next outage, never shown, must not inherit the 2.5 s tail
        lose(&mut j, 50_000, "reset by peer (104)");
        let second = open(&mut j, 51_000).expect("second record");
        assert_eq!(second.shown_ms, None, "{}", second.line());
    }

    #[test]
    fn a_notice_held_past_its_outage_counts_only_the_part_of_the_next_outage_it_overlaps() {
        let mut j = connected();
        j.on_os_network(9_500, true);
        lose(&mut j, 10_000, "aborted (103)");
        j.on_os_network(10_000, false);
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting));
        let first = open(&mut j, 15_000).expect("first record"); // up again after 0.5 s of notice; held until 17.5 s
        assert_eq!(first.shown_ms, Some(500));
        assert_eq!(j.shown(), &Shown::Reconnecting, "held for the minimum display time");
        // a new outage begins while the old notice is still up
        lose(&mut j, 16_000, "aborted (103)");
        assert_eq!(j.evaluate(17_500), Some(Shown::Quiet), "released: the new outage is inside its grace period");
        let second = open(&mut j, 17_800).expect("second record");
        assert_eq!(second.shown_ms, Some(1_500), "only 16.0 s..17.5 s belongs to this outage: {}", second.line());
    }

    #[test]
    fn next_wake_is_the_grace_deadline_while_down_and_nothing_while_up() {
        let mut j = connected();
        assert_eq!(j.next_wake(5_000), None);
        lose(&mut j, 10_000, "x");
        assert_eq!(j.next_wake(10_000), Some(14_500));
        assert_eq!(j.next_wake(14_500), Some(25_000));
    }

    // ── through the engine: what the UI actually receives ──
    use crate::engine::{Engine, EngineConfig, EngineEvent};
    use cl_net::gateway::GatewayEvent;
    use std::sync::Arc;

    fn engine() -> Arc<Engine> {
        Engine::open(EngineConfig {
            db_path: None, db_key: [9; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap()
    }

    fn drain(rx: &mut tokio::sync::broadcast::Receiver<EngineEvent>) -> (Vec<String>, Vec<String>) {
        let (mut conn, mut diag) = (Vec::new(), Vec::new());
        while let Ok(ev) = rx.try_recv() {
            match ev {
                EngineEvent::Connection(c) => conn.push(format!("{c:?}")),
                EngineEvent::Diagnostic(d) if d.starts_with("conn:") => diag.push(d),
                _ => {}
            }
        }
        (conn, diag)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_blip_the_engine_rides_through_tells_the_ui_nothing_but_the_log_everything() {
        let e = engine();
        let mut rx = e.subscribe();
        e.os_network(true);
        e.on_gateway_event(GatewayEvent::State(ConnState::Connecting));
        e.on_gateway_event(GatewayEvent::State(ConnState::Open));
        let _ = drain(&mut rx);
        e.on_gateway_event(GatewayEvent::Lost { cause: "socket error: reset by peer (104)".into() });
        e.on_gateway_event(GatewayEvent::State(ConnState::Connecting));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        e.on_gateway_event(GatewayEvent::State(ConnState::Open));
        let (conn, diag) = drain(&mut rx);
        assert!(conn.iter().all(|c| c == "Open"), "the UI is never told the connection is anything but Open: {conn:?}");
        assert_eq!(diag.len(), 1, "{diag:?}");
        assert!(diag[0].contains("reset by peer (104)") && diag[0].contains("ui=silent") && diag[0].contains("gap=0."), "{}", diag[0]);
        assert_eq!(e.connection_raw(), "Open");
    }

    /// calls-4: "Dial skipped: the OS reports no usable network for this app" is expected behaviour, not an error — it filled the owner's
    /// `recent_errors` (20 of 20 rows). It is counted and summarised once, on the `conn: drop` line of the outage it belongs to.
    #[tokio::test(flavor = "multi_thread")]
    async fn skipped_dials_are_a_note_summarised_on_the_drop_line_and_never_an_error_row() {
        let e = engine();
        let mut rx = e.subscribe();
        e.on_gateway_event(GatewayEvent::State(ConnState::Connecting));
        e.on_gateway_event(GatewayEvent::State(ConnState::Open));
        let _ = drain(&mut rx);
        e.on_gateway_event(GatewayEvent::Lost { cause: "socket error: connection aborted by the OS (103)".into() });
        e.on_gateway_event(GatewayEvent::State(ConnState::Connecting));
        for _ in 0..5 { e.on_gateway_event(GatewayEvent::Diagnostic("Dial skipped: the OS reports no usable network for this app".into())); }
        e.on_gateway_event(GatewayEvent::State(ConnState::Open));
        let (_, diag) = drain(&mut rx);
        assert_eq!(diag.len(), 1, "{diag:?}");
        assert!(diag[0].contains("skipped_dials=5"), "{}", diag[0]);
        assert!(!crate::diagnostics::delivery_entries().iter().any(|x| x.message.contains("Dial skipped")), "a skipped dial must not be an error row");
        assert!(crate::diagnostics::is_note("Dial skipped: the OS reports no usable network for this app"));
        assert!(!crate::diagnostics::is_note("Dial failed: connection refused"), "a real failure stays an error");
        // the next drop starts from zero
        e.on_gateway_event(GatewayEvent::Lost { cause: "reset by peer (104)".into() });
        e.on_gateway_event(GatewayEvent::State(ConnState::Connecting));
        e.on_gateway_event(GatewayEvent::State(ConnState::Open));
        let (_, diag) = drain(&mut rx);
        assert!(!diag[0].contains("skipped_dials"), "{}", diag[0]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_outage_on_an_unvalidated_network_is_announced_once_after_the_grace_period_by_the_timer_alone() {
        let e = engine();
        let mut rx = e.subscribe();
        e.on_gateway_event(GatewayEvent::State(ConnState::Connecting));
        e.on_gateway_event(GatewayEvent::State(ConnState::Open));
        let _ = drain(&mut rx);
        e.os_network(false);
        e.on_gateway_event(GatewayEvent::Lost { cause: "socket error: connection aborted by the OS (103)".into() });
        e.on_gateway_event(GatewayEvent::DialFailed { cause: "name lookup failed".into(), dns: true });
        e.on_gateway_event(GatewayEvent::State(ConnState::Reconnecting { in_ms: 700, attempt: 1 }));
        tokio::time::sleep(std::time::Duration::from_millis(4_000)).await;
        assert!(drain(&mut rx).0.is_empty(), "nothing at 4 s");
        tokio::time::sleep(std::time::Duration::from_millis(1_000)).await;
        let (conn, _) = drain(&mut rx);
        assert_eq!(conn.len(), 1, "{conn:?}");
        assert!(conn[0].starts_with("Reconnecting"), "{conn:?}");
        // back after 0.5 s more: held for the minimum display time, then released once, and the outage is in the log as shown
        e.on_gateway_event(GatewayEvent::State(ConnState::Open));
        let (conn, diag) = drain(&mut rx);
        assert_eq!(conn.len(), 0, "{conn:?}");
        assert!(diag[0].contains("offline notice shown") && diag[0].contains("failed_dials=1"), "{}", diag[0]);
        tokio::time::sleep(std::time::Duration::from_millis(3_200)).await;
        assert_eq!(drain(&mut rx).0, vec!["Open".to_string()], "released by its own timer");
    }

    // ── offline-banner lane: REST works, the socket / the OS verdict says otherwise ──

    #[test]
    fn a_blocked_socket_with_working_rest_is_not_offline() {
        // Stuck path before the fix: every dial fails (a proxy that refuses the WebSocket upgrade), REST is fine. The notice went up after two
        // failed redials and stayed for as long as the socket could not open.
        let mut j = connected();
        lose(&mut j, 10_000, "closed by server 1006");
        j.on_dial_failed("HTTP 400");
        j.on_dial_failed("HTTP 400");
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting), "no HTTP evidence yet: the old rule applies");
        j.on_http_ok(20_000);
        assert_eq!(j.evaluate(23_000), Some(Shown::Quiet), "a reply from the server after the outage began clears it (after the minimum display time)");
        j.on_http_ok(50_000);
        assert_eq!(j.evaluate(60_000), None);
        assert_eq!(j.shown(), &Shown::Quiet);
    }

    #[test]
    fn an_http_reply_during_the_grace_stops_the_notice_ever_appearing() {
        let mut j = connected();
        lose(&mut j, 10_000, "closed by server 1006");
        j.on_dial_failed("HTTP 400");
        j.on_dial_failed("HTTP 400");
        j.on_http_ok(12_000);
        assert_eq!(j.evaluate(14_500), None);
        assert_eq!(j.evaluate(40_000), None);
        assert_eq!(j.shown(), &Shown::Quiet);
    }

    #[test]
    fn the_os_saying_no_network_does_not_beat_a_server_that_answers() {
        // iCloud Private Relay / VPN / requiresConnection: NWPath not satisfied, traffic flows.
        let mut j = connected();
        j.on_os_network(10_000, false);
        j.on_http_ok(11_000);
        assert_eq!(j.evaluate(14_500), None);
        assert_eq!(j.evaluate(30_000), None);
    }

    #[test]
    fn an_http_reply_from_before_the_outage_proves_nothing() {
        let mut j = connected();
        j.on_http_ok(9_000);
        j.on_os_network(10_000, false);
        assert_eq!(j.evaluate(14_500), Some(Shown::Reconnecting), "real offline still shows");
    }

    #[test]
    fn real_offline_still_shows_and_a_failed_request_withdraws_the_proof() {
        let mut j = connected();
        lose(&mut j, 10_000, "socket error");
        j.on_dial_failed("lookup");
        j.on_dial_failed("lookup");
        j.on_http_ok(11_000);
        assert_eq!(j.evaluate(14_500), None);
        j.on_http_fail(20_000);
        assert_eq!(j.evaluate(20_000), Some(Shown::Reconnecting), "the server stopped answering: now it is an outage");
    }

    #[test]
    fn the_http_proof_expires_and_the_judge_asks_to_look_again() {
        let mut j = connected();
        lose(&mut j, 10_000, "closed by server 1006");
        j.on_dial_failed("HTTP 400");
        j.on_dial_failed("HTTP 400");
        j.on_http_ok(12_000);
        assert_eq!(j.evaluate(14_500), None);
        assert!(j.next_wake(14_500).is_some_and(|t| t <= 12_000 + HTTP_FRESH_MS), "a timer is armed no later than the proof's expiry");
        assert_eq!(j.evaluate(12_000 + HTTP_FRESH_MS), Some(Shown::Reconnecting), "nothing has answered for two minutes");
    }

    #[test]
    fn a_cold_start_with_a_blocked_socket_and_working_rest_never_says_connecting() {
        let mut j = ConnJudge::new();
        j.on_state(0, &ConnState::Connecting);
        j.evaluate(0);
        j.on_http_ok(1_000);
        assert_eq!(j.evaluate(10_000), None);
        assert_eq!(j.shown(), &Shown::Quiet);
    }
}
