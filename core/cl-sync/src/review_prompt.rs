//! "Rate the app": WHEN to ask, for both phone apps (one rule, tested once).
//!
//! The ask itself is platform UI: iOS uses Apple's system review request only (App Store guideline 5.6.1 forbids a custom prompt; Apple
//! rate-limits what it shows), Android shows a small native dialog that opens the Play listing. This file only decides whether now is a
//! good time, and keeps the few local counters the rule needs.
//!
//! The rule: ask only right after a "good moment" (a call that ended normally after at least [`MIN_CALL_SECS`], or a send that brings the
//! user's total to [`MIN_MESSAGES`] or more) AND the account has been on this phone at least [`MIN_ACCOUNT_AGE_DAYS`] days AND the app has
//! been opened on at least [`MIN_OPEN_DAYS`] distinct days. Never during onboarding, while the app is locked, during a call, or in a session
//! that already showed a crash-recovery / error dialog ([`Gates`], supplied by the app). At most once per [`COOLDOWN_DAYS`]. Stop for good
//! after Android's "Rate it" was tapped, or after [`IOS_MAX_REQUESTS`] iOS requests. There is no "are you enjoying it?" screening step and
//! no incentive: everyone who reaches a good moment is asked, whatever they think.
//!
//! Privacy: a handful of numbers in the encrypted store (`meta` key [`META_KEY`]), never sent anywhere. No network call, no telemetry. The
//! account age is measured from the first time this phone saw the signed-in account (the server's creation date is not fetched for this).

use cl_net::api::now_ms;
use cl_store::repo;
use serde::{Deserialize, Serialize};

use crate::engine::Engine;

pub const META_KEY: &str = "review_prompt.v1";
pub const MIN_ACCOUNT_AGE_DAYS: i64 = 3;
pub const MIN_OPEN_DAYS: usize = 5;
pub const MIN_MESSAGES: u32 = 20;
pub const MIN_CALL_SECS: u32 = 120;
pub const COOLDOWN_DAYS: i64 = 120;
pub const IOS_MAX_REQUESTS: u32 = 3;
const DAY_MS: i64 = 86_400_000;
/// Distinct open-days kept (the rule needs 5; the rest only keeps the list bounded).
const KEEP_DAYS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform { Ios, Android }

/// What just happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// A call ended. `normal`: hung up / the other side left, not a failure, a drop or a rejection.
    CallEnded { secs: u32, normal: bool },
    /// A message was sent (the counter already includes it).
    MessageSent,
}

/// Where the app is right now, as the app sees it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Gates {
    pub onboarding: bool,
    pub locked: bool,
    pub in_call: bool,
    /// A crash-recovery or error dialog was shown in this session.
    pub error_this_session: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// When this phone first saw the signed-in account (ms).
    #[serde(default)]
    pub first_seen_ms: Option<i64>,
    /// Distinct local days (days since the epoch, in the phone's time zone) the app was opened, ascending, last [`KEEP_DAYS`].
    #[serde(default)]
    pub open_days: Vec<i64>,
    /// Messages sent overall.
    #[serde(default)]
    pub messages: u32,
    #[serde(default)]
    pub last_asked_ms: Option<i64>,
    /// Times we asked (iOS requests, Android dialogs).
    #[serde(default)]
    pub asks: u32,
    /// Android: "Rate it" was tapped.
    #[serde(default)]
    pub rated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    Gated, Stopped, NoGoodMoment, AccountTooNew, TooFewOpenDays, Cooldown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision { Ask, Skip(Skip) }

/// The whole rule. Pure: the caller supplies the clock.
pub fn decide(st: &State, platform: Platform, trigger: Trigger, gates: &Gates, now_ms: i64) -> Decision {
    if gates.onboarding || gates.locked || gates.in_call || gates.error_this_session { return Decision::Skip(Skip::Gated); }
    let stopped = match platform { Platform::Android => st.rated, Platform::Ios => st.asks >= IOS_MAX_REQUESTS };
    if stopped { return Decision::Skip(Skip::Stopped); }
    let good = match trigger {
        Trigger::CallEnded { secs, normal } => normal && secs >= MIN_CALL_SECS,
        Trigger::MessageSent => st.messages >= MIN_MESSAGES,
    };
    if !good { return Decision::Skip(Skip::NoGoodMoment); }
    // No first-seen record (or a clock that went backwards) = not old enough.
    match st.first_seen_ms { Some(t) if now_ms - t >= MIN_ACCOUNT_AGE_DAYS * DAY_MS => {} _ => return Decision::Skip(Skip::AccountTooNew) }
    if st.open_days.len() < MIN_OPEN_DAYS { return Decision::Skip(Skip::TooFewOpenDays); }
    if let Some(t) = st.last_asked_ms { if now_ms - t < COOLDOWN_DAYS * DAY_MS { return Decision::Skip(Skip::Cooldown); } }
    Decision::Ask
}

/// The local day number for `now_ms` in a time zone `tz_offset_secs` east of UTC.
pub fn day_of(now_ms: i64, tz_offset_secs: i32) -> i64 { (now_ms.div_euclid(1000) + tz_offset_secs as i64).div_euclid(86_400) }

impl State {
    pub fn from_json(s: &str) -> Self { serde_json::from_str(s).unwrap_or_default() }
    pub fn to_json(&self) -> String { serde_json::to_string(self).unwrap_or_else(|_| "{}".into()) }

    pub fn note_open(&mut self, now_ms: i64, tz_offset_secs: i32) {
        self.first_seen_ms.get_or_insert(now_ms);
        let d = day_of(now_ms, tz_offset_secs);
        if let Err(i) = self.open_days.binary_search(&d) {
            self.open_days.insert(i, d);
            if self.open_days.len() > KEEP_DAYS { self.open_days.remove(0); }
        }
    }

    pub fn note_message(&mut self, now_ms: i64) {
        self.first_seen_ms.get_or_insert(now_ms);
        self.messages = self.messages.saturating_add(1);
    }

    /// Record that we asked.
    pub fn mark_asked(&mut self, now_ms: i64) {
        self.last_asked_ms = Some(now_ms);
        self.asks = self.asks.saturating_add(1);
    }
}

impl Engine {
    fn review_update<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        self.with_store(|s| {
            let mut st = repo::meta_get(s.conn(), META_KEY).ok().flatten().map(|j| State::from_json(&j)).unwrap_or_default();
            let before = st.clone();
            let r = f(&mut st);
            if st != before { let _ = repo::meta_set(s.conn(), META_KEY, &st.to_json()); }
            r
        })
    }

    /// The app came to the foreground (counts the open day; the first call also dates the account on this phone).
    pub fn review_note_open(&self, tz_offset_secs: i32) {
        if !self.is_signed_in() { return; }
        self.review_update(|st| st.note_open(now_ms(), tz_offset_secs));
    }

    /// A message was queued for sending (called from the single send path).
    pub(crate) fn review_note_message(&self) {
        self.review_update(|st| st.note_message(now_ms()));
    }

    /// Ask now? When this returns true the ask is recorded (cooldown starts, the count goes up): the caller must then show it.
    pub fn review_check(&self, platform: Platform, trigger: Trigger, gates: Gates) -> bool {
        if !self.is_signed_in() { return false; }
        self.review_update(|st| {
            let now = now_ms();
            let ask = decide(st, platform, trigger, &gates, now) == Decision::Ask;
            if ask { st.mark_asked(now); }
            ask
        })
    }

    /// Android: "Rate it" was tapped. Never ask again.
    pub fn review_mark_rated(&self) {
        self.review_update(|st| st.rated = true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    fn days(n: i64) -> i64 { n * DAY_MS }

    /// A state that passes everything on a message trigger; each test breaks one thing.
    fn ready() -> State {
        State { first_seen_ms: Some(NOW - days(10)), open_days: (0..5).collect(), messages: 20, last_asked_ms: None, asks: 0, rated: false }
    }
    fn msg(st: &State, p: Platform) -> Decision { decide(st, p, Trigger::MessageSent, &Gates::default(), NOW) }
    fn call(st: &State, secs: u32, normal: bool) -> Decision { decide(st, Platform::Android, Trigger::CallEnded { secs, normal }, &Gates::default(), NOW) }

    #[test]
    fn everything_met_asks_on_both_triggers_and_both_platforms() {
        assert_eq!(msg(&ready(), Platform::Android), Decision::Ask);
        assert_eq!(msg(&ready(), Platform::Ios), Decision::Ask);
        let mut st = ready(); st.messages = 0;
        assert_eq!(call(&st, 600, true), Decision::Ask);
    }

    #[test]
    fn account_age_day_2_vs_3() {
        let mut st = ready();
        st.first_seen_ms = Some(NOW - days(3) + 1);
        assert_eq!(msg(&st, Platform::Android), Decision::Skip(Skip::AccountTooNew), "2 days 23:59:59.999");
        st.first_seen_ms = Some(NOW - days(2));
        assert_eq!(msg(&st, Platform::Android), Decision::Skip(Skip::AccountTooNew));
        st.first_seen_ms = Some(NOW - days(3));
        assert_eq!(msg(&st, Platform::Android), Decision::Ask, "exactly 3 days");
        st.first_seen_ms = None;
        assert_eq!(msg(&st, Platform::Android), Decision::Skip(Skip::AccountTooNew), "never seen");
        st.first_seen_ms = Some(NOW + days(5));
        assert_eq!(msg(&st, Platform::Android), Decision::Skip(Skip::AccountTooNew), "clock went backwards");
    }

    #[test]
    fn open_days_4_vs_5() {
        let mut st = ready();
        st.open_days = (0..4).collect();
        assert_eq!(msg(&st, Platform::Ios), Decision::Skip(Skip::TooFewOpenDays));
        st.open_days = (0..5).collect();
        assert_eq!(msg(&st, Platform::Ios), Decision::Ask);
    }

    #[test]
    fn message_19_vs_20() {
        let mut st = ready();
        st.messages = 19;
        assert_eq!(msg(&st, Platform::Ios), Decision::Skip(Skip::NoGoodMoment));
        st.messages = 20;
        assert_eq!(msg(&st, Platform::Ios), Decision::Ask);
        st.messages = 500;
        assert_eq!(msg(&st, Platform::Ios), Decision::Ask, "a later send still qualifies when an earlier one was gated");
    }

    #[test]
    fn call_1_59_vs_2_00_and_only_normal_ends() {
        let mut st = ready(); st.messages = 0;
        assert_eq!(call(&st, 119, true), Decision::Skip(Skip::NoGoodMoment));
        assert_eq!(call(&st, 120, true), Decision::Ask);
        assert_eq!(call(&st, 121, true), Decision::Ask);
        assert_eq!(call(&st, 3600, false), Decision::Skip(Skip::NoGoodMoment), "a dropped / failed call is not a good moment");
        assert_eq!(call(&st, 0, true), Decision::Skip(Skip::NoGoodMoment));
    }

    #[test]
    fn cooldown_120_days() {
        let mut st = ready();
        st.last_asked_ms = Some(NOW - days(120) + 1);
        assert_eq!(msg(&st, Platform::Android), Decision::Skip(Skip::Cooldown), "119 days 23:59:59.999");
        st.last_asked_ms = Some(NOW - days(119));
        assert_eq!(msg(&st, Platform::Android), Decision::Skip(Skip::Cooldown));
        st.last_asked_ms = Some(NOW - days(120));
        assert_eq!(msg(&st, Platform::Android), Decision::Ask, "exactly 120 days");
        st.last_asked_ms = Some(NOW + days(1));
        assert_eq!(msg(&st, Platform::Android), Decision::Skip(Skip::Cooldown), "clock went backwards");
    }

    #[test]
    fn android_stops_forever_after_rate_it_but_not_after_asks() {
        let mut st = ready();
        st.asks = 9; // Android has no ask cap: only the cooldown and "Rate it" matter
        assert_eq!(msg(&st, Platform::Android), Decision::Ask);
        st.rated = true;
        assert_eq!(msg(&st, Platform::Android), Decision::Skip(Skip::Stopped));
        assert_eq!(call(&st, 600, true), Decision::Skip(Skip::Stopped));
    }

    #[test]
    fn ios_stops_after_3_requests_and_ignores_rated() {
        let mut st = ready();
        st.asks = 2;
        assert_eq!(msg(&st, Platform::Ios), Decision::Ask);
        st.asks = 3;
        assert_eq!(msg(&st, Platform::Ios), Decision::Skip(Skip::Stopped));
        st.asks = 0; st.rated = true;
        assert_eq!(msg(&st, Platform::Ios), Decision::Ask);
    }

    #[test]
    fn each_gate_blocks_alone() {
        let st = ready();
        for g in [Gates { onboarding: true, ..Default::default() }, Gates { locked: true, ..Default::default() },
                  Gates { in_call: true, ..Default::default() }, Gates { error_this_session: true, ..Default::default() }] {
            assert_eq!(decide(&st, Platform::Android, Trigger::MessageSent, &g, NOW), Decision::Skip(Skip::Gated), "{g:?}");
            assert_eq!(decide(&st, Platform::Ios, Trigger::CallEnded { secs: 900, normal: true }, &g, NOW), Decision::Skip(Skip::Gated), "{g:?}");
        }
    }

    #[test]
    fn open_days_are_distinct_local_days() {
        let mut st = State::default();
        let t = 1_800_000_000_000i64;
        st.note_open(t, 0);
        st.note_open(t + 1000, 0);
        assert_eq!(st.open_days.len(), 1, "same day twice counts once");
        st.note_open(t + DAY_MS, 0);
        assert_eq!(st.open_days.len(), 2);
        let midnight = (t / DAY_MS) * DAY_MS;
        assert_eq!(day_of(midnight + DAY_MS - 1, 0) + 1, day_of(midnight + DAY_MS, 0));
        assert_eq!(day_of(midnight + DAY_MS - 1, 3600), day_of(midnight + DAY_MS, 3600), "UTC+1 crosses midnight an hour earlier");
        assert_eq!(day_of(0, -3600), -1, "UTC-1 at the epoch is the previous local day");
    }

    #[test]
    fn open_days_stay_bounded_and_sorted() {
        let mut st = State::default();
        for d in (0..100).rev() { st.note_open(d * DAY_MS, 0); }
        assert_eq!(st.open_days.len(), KEEP_DAYS);
        assert!(st.open_days.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn first_seen_is_set_once_and_json_round_trips() {
        let mut st = State::default();
        st.note_open(1000, 0);
        st.note_open(9_999_999, 0);
        st.note_message(5);
        assert_eq!(st.first_seen_ms, Some(1000));
        st.mark_asked(77);
        let back = State::from_json(&st.to_json());
        assert_eq!(back, st);
        assert_eq!(State::from_json("garbage"), State::default(), "a corrupt value reads as a fresh start");
    }

    #[test]
    fn the_counter_saturates() {
        let mut st = State { messages: u32::MAX, asks: u32::MAX, ..Default::default() };
        st.note_message(1); st.mark_asked(1);
        assert_eq!((st.messages, st.asks), (u32::MAX, u32::MAX));
    }
}
