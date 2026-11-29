//! Full-screen easter-egg "moments", the seen-ledger and the small egg trackers — a port of desktop
//! `utils/moments.ts`, `utils/easterEggs.ts`, `utils/milestones.ts`, `utils/eggPools.ts` (the lines the phone
//! shows), `utils/statusFlap.ts`, `utils/versionTaps.ts`, `utils/aloneEcho.ts`.
//!
//! The DECISIONS live here (what a moment says, how long each phase lasts, how rare it is, when the clock
//! offers it) so Android and iOS play the same thing; the platforms only draw the scenes. Nothing here reads
//! message content: triggers are UI actions, counts and the clock.
//!
//! The ledger (`{ id: { count, last } }`, desktop `cipherline_egg_seen`) is device-local bookkeeping in `meta`
//! (`ach:ledger`) and, like desktop's, is NOT part of a backup.
use serde_json::{json, Value};

use super::state::{civil_from_days, days_from_civil};

pub const DAY_MS: i64 = 86_400_000;
const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;

// ── registry ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Stage,
    Passive,
}

#[derive(Clone, Copy, Default)]
pub struct Policy {
    pub max_times: Option<u64>,
    pub cooldown_ms: Option<i64>,
    pub once_per_day: bool,
    /// Probability (0, 1] that a due trigger plays; `None` = always.
    pub chance: Option<f64>,
    pub first_always: bool,
}

pub struct Moment {
    pub id: &'static str,
    pub mode: Mode,
    /// notice, main, read, hold, exit (ms).
    pub tl: [i64; 5],
    pub shown: &'static str,
    pub headline: &'static str,
    pub line: &'static str,
    pub wait_for_idle: bool,
    /// (label, stays) — the one real button (stage moments only).
    pub action: Option<(&'static str, bool)>,
    pub policy: Policy,
}

const fn pol(max_times: Option<u64>, cooldown_ms: Option<i64>, once_per_day: bool, chance: Option<f64>, first_always: bool) -> Policy {
    Policy { max_times, cooldown_ms, once_per_day, chance, first_always }
}

pub static MOMENTS: &[Moment] = &[
    Moment { id: "self-friend", mode: Mode::Stage, tl: [500, 4400, 2500, 1000, 600], shown: "You played yourself.", headline: "Friend request from: you. To: you.", line: "You played yourself.", wait_for_idle: false, action: None, policy: pol(None, Some(7 * DAY), false, Some(0.25), true) },
    Moment { id: "note-to-self", mode: Mode::Stage, tl: [500, 4300, 2600, 1000, 600], shown: "Read receipt: also you.", headline: "Note to self: delivered.", line: "Read receipt: also you.", wait_for_idle: false, action: None, policy: pol(Some(1), None, false, None, false) },
    Moment { id: "echo-everyone", mode: Mode::Stage, tl: [500, 3700, 2600, 1000, 600], shown: "It\u{2019}s just you in here.", headline: "@everyone\u{2026} everyone\u{2026} one\u{2026}", line: "It\u{2019}s just you in here.", wait_for_idle: false, action: Some(("Invite friends", true)), policy: pol(None, Some(30 * DAY), false, None, false) },
    Moment { id: "self-ping", mode: Mode::Passive, tl: [500, 2900, 2500, 1000, 600], shown: "Ping! \u{2026}it was you.", headline: "You pinged yourself.", line: "Notification delivered. To you.", wait_for_idle: false, action: None, policy: pol(None, Some(7 * DAY), false, Some(1.0 / 3.0), false) },
    Moment { id: "wish", mode: Mode::Passive, tl: [500, 2100, 2500, 1000, 600], shown: "11:11 \u{2014} make a wish.", headline: "11:11.", line: "Make a wish.", wait_for_idle: false, action: None, policy: pol(None, Some(7 * DAY), false, None, false) },
    Moment { id: "volume-ceiling", mode: Mode::Passive, tl: [500, 1300, 2500, 1000, 600], shown: "200% is the ceiling.", headline: "200% is the ceiling.", line: "Keys would like his ears back.", wait_for_idle: false, action: None, policy: pol(None, Some(30 * DAY), false, None, false) },
    Moment { id: "friends-100", mode: Mode::Passive, tl: [500, 2700, 3600, 1000, 700], shown: "100 friends. That\u{2019}s officially a school.", headline: "100 friends.", line: "That\u{2019}s officially a school.", wait_for_idle: true, action: None, policy: pol(Some(1), None, false, None, false) },
    Moment { id: "servers-10", mode: Mode::Passive, tl: [500, 2600, 3200, 1000, 700], shown: "Ten servers. You\u{2019}ve built a reef.", headline: "Ten servers.", line: "You\u{2019}ve built a reef.", wait_for_idle: true, action: None, policy: pol(Some(1), None, false, None, false) },
    Moment { id: "coffee", mode: Mode::Passive, tl: [500, 2200, 3600, 1000, 700], shown: "Twelve hours straight. Coffee\u{2019}s on Keys.", headline: "Twelve hours straight.", line: "Coffee\u{2019}s on Keys.", wait_for_idle: true, action: None, policy: pol(None, Some(30 * DAY), false, None, false) },
    Moment { id: "new-year", mode: Mode::Passive, tl: [500, 2500, 3800, 1000, 700], shown: "Happy New Year! Fireworks, but underwater.", headline: "Happy New Year!", line: "Fireworks, but underwater.", wait_for_idle: true, action: None, policy: pol(None, None, true, None, false) },
    Moment { id: "anniversary", mode: Mode::Passive, tl: [500, 2200, 4100, 1000, 700], shown: "Happy Cipherversary. Thanks for sticking around.", headline: "Happy Cipherversary.", line: "Thanks for sticking around.", wait_for_idle: true, action: None, policy: pol(None, None, true, None, false) },
    Moment { id: "self-fan", mode: Mode::Passive, tl: [500, 2000, 3000, 1000, 600], shown: "Your biggest fan. (It\u{2019}s you.)", headline: "Ten reactions. All yours.", line: "Your biggest fan, as always.", wait_for_idle: false, action: None, policy: pol(None, Some(30 * DAY), false, None, false) },
    Moment { id: "double-general", mode: Mode::Passive, tl: [500, 2100, 2700, 1000, 600], shown: "#general, meet #general.", headline: "#general, meet #general.", line: "They\u{2019}ll never tell each other apart.", wait_for_idle: false, action: None, policy: pol(None, Some(30 * DAY), false, None, false) },
    Moment { id: "revolving-door", mode: Mode::Passive, tl: [500, 3100, 3000, 1000, 600], shown: "Welcome back. That was quick.", headline: "Back already?", line: "The door spins both ways.", wait_for_idle: false, action: None, policy: pol(None, Some(30 * DAY), false, None, false) },
    Moment { id: "first-ban", mode: Mode::Passive, tl: [500, 2600, 2700, 1000, 600], shown: "Justice has been served.", headline: "Your first ban.", line: "Justice has been served.", wait_for_idle: false, action: None, policy: pol(Some(1), None, false, None, false) },
    Moment { id: "first-server", mode: Mode::Passive, tl: [500, 3000, 2500, 1000, 600], shown: "Population: 1.", headline: "Your first server.", line: "Population: 1.", wait_for_idle: false, action: None, policy: pol(Some(1), None, false, None, false) },
    Moment { id: "call-100", mode: Mode::Passive, tl: [500, 2900, 3200, 1000, 600], shown: "100 calls. Somebody was on mute.", headline: "Your 100th call.", line: "Somebody was on mute.", wait_for_idle: false, action: None, policy: pol(Some(1), None, false, None, false) },
    Moment { id: "pi-day", mode: Mode::Passive, tl: [500, 2800, 3100, 1000, 700], shown: "Happy Pi Day. Keys brought pie.", headline: "3/14, 1:59.", line: "Keys brought pie.", wait_for_idle: true, action: None, policy: pol(None, None, true, None, false) },
    Moment { id: "leap-day", mode: Mode::Passive, tl: [500, 3000, 3100, 1000, 700], shown: "Bonus day. Try not to waste it.", headline: "February 29.", line: "Bonus day. Try not to waste it.", wait_for_idle: true, action: None, policy: pol(None, None, true, None, false) },
    // Not a `MOMENTS` entry on desktop (its own FirstFriendCelebration, 3.8 s, once per account); here it rides the same stage.
    Moment { id: "first-friend", mode: Mode::Passive, tl: [300, 800, 1500, 600, 600], shown: "You made a friend.", headline: "You made a friend.", line: "Say hi. Only they can read it.", wait_for_idle: false, action: None, policy: pol(Some(1), None, false, None, false) },
    Moment { id: "nye-call", mode: Mode::Passive, tl: [500, 3000, 3300, 1000, 700], shown: "Midnight, mid-call. Happy New Year!", headline: "Midnight, mid-call.", line: "Happy New Year!", wait_for_idle: false, action: None, policy: pol(None, None, true, None, false) },
];

pub fn moment(id: &str) -> Option<&'static Moment> {
    MOMENTS.iter().find(|m| m.id == id)
}

pub fn duration_ms(m: &Moment) -> i64 {
    m.tl.iter().sum()
}

/// The catalog the UI draws from: `[{id, mode, timeline:[notice,main,read,hold,exit], duration_ms, shown, headline,
/// line, wait_for_idle, action_label, action_stays}]`.
pub fn catalog_json() -> Value {
    Value::Array(
        MOMENTS
            .iter()
            .map(|m| {
                json!({
                    "id": m.id,
                    "mode": if m.mode == Mode::Stage { "stage" } else { "passive" },
                    "timeline": m.tl,
                    "duration_ms": duration_ms(m),
                    "shown": m.shown,
                    "headline": m.headline,
                    "line": m.line,
                    "wait_for_idle": m.wait_for_idle,
                    "action_label": m.action.map(|a| a.0),
                    "action_stays": m.action.map(|a| a.1).unwrap_or(false),
                })
            })
            .collect(),
    )
}

// ── the ledger ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub count: u64,
    pub last: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ledger(pub Vec<(String, Entry)>);

impl Ledger {
    /// Defensive parse: a corrupt blob is an empty ledger.
    pub fn parse(raw: Option<&str>) -> Ledger {
        let Some(Value::Object(o)) = raw.and_then(|s| serde_json::from_str::<Value>(s).ok()) else { return Ledger::default() };
        let mut out = vec![];
        for (id, e) in o {
            let c = e.get("count").and_then(Value::as_f64).filter(|f| f.is_finite() && *f >= 0.0);
            let l = e.get("last").and_then(Value::as_f64).filter(|f| f.is_finite());
            if let (Some(c), Some(l)) = (c, l) {
                out.push((id, Entry { count: c as u64, last: l as i64 }));
            }
        }
        Ledger(out)
    }
    pub fn to_json(&self) -> String {
        let mut o = serde_json::Map::new();
        for (id, e) in &self.0 {
            o.insert(id.clone(), json!({ "count": e.count, "last": e.last }));
        }
        Value::Object(o).to_string()
    }
    pub fn get(&self, id: &str) -> Option<Entry> {
        self.0.iter().find(|(k, _)| k == id).map(|(_, e)| *e)
    }
    fn set(&mut self, id: &str, e: Entry) {
        match self.0.iter_mut().find(|(k, _)| k == id) {
            Some(slot) => slot.1 = e,
            None => self.0.push((id.to_owned(), e)),
        }
    }
    pub fn record(&mut self, id: &str, now: i64) {
        let count = self.get(id).map_or(0, |e| e.count) + 1;
        self.set(id, Entry { count, last: now });
    }
}

/// Desktop `eggDue`: may this ledger entry fire now under `max_times` / `cooldown_ms`?
pub fn egg_due(l: &Ledger, id: &str, now: i64, max_times: Option<u64>, cooldown_ms: Option<i64>) -> bool {
    let Some(e) = l.get(id) else { return true };
    if max_times.is_some_and(|m| e.count >= m) {
        return false;
    }
    // `last` in the future (clock moved back) counts as "just now" — fail quiet.
    if cooldown_ms.is_some_and(|c| now - e.last < c) {
        return false;
    }
    true
}

pub fn ledger_id(id: &str) -> String {
    format!("moment:{id}")
}

fn day_number(ms: i64, tz_min: i64) -> i64 {
    (ms + tz_min * MIN).div_euclid(DAY_MS)
}

/// May this moment play right now? Pure.
pub fn moment_due(l: &Ledger, m: &Moment, now: i64, tz_min: i64) -> bool {
    let key = ledger_id(m.id);
    if !egg_due(l, &key, now, m.policy.max_times, m.policy.cooldown_ms) {
        return false;
    }
    if m.policy.once_per_day {
        if let Some(e) = l.get(&key) {
            if day_number(e.last, tz_min) == day_number(now, tz_min) {
                return false;
            }
        }
    }
    true
}

/// The rarity die: rolled once per trigger BEFORE anything is claimed. `roll` is in [0, 1).
pub fn moment_roll(l: &Ledger, m: &Moment, roll: f64) -> bool {
    let Some(c) = m.policy.chance else { return true };
    if c >= 1.0 {
        return true;
    }
    if m.policy.first_always && l.get(&ledger_id(m.id)).map_or(0, |e| e.count) == 0 {
        return true;
    }
    roll < c
}

/// Two moments that would celebrate the same thing: the first spends the second for the day without showing it.
pub fn yields(id: &str) -> &'static [&'static str] {
    if id == "nye-call" { &["new-year"] } else { &[] }
}

/// Claim a play: policy satisfied -> record it (and spend the moments it yields to) and return true.
pub fn claim_moment(l: &mut Ledger, m: &Moment, now: i64, tz_min: i64) -> bool {
    if !moment_due(l, m, now, tz_min) {
        return false;
    }
    l.record(&ledger_id(m.id), now);
    for y in yields(m.id) {
        let count = l.get(&ledger_id(y)).map_or(0, |e| e.count);
        l.set(&ledger_id(y), Entry { count, last: now });
    }
    true
}

// ── the clock ────────────────────────────────────────────────────────────────

/// Local civil date + minute-of-day for an epoch-ms and a UTC offset.
pub fn local_parts(ms: i64, tz_min: i64) -> (i64, i64, i64, i64, i64) {
    let t = ms + tz_min * MIN;
    let days = t.div_euclid(DAY_MS);
    let (y, m, d) = civil_from_days(days);
    let in_day = t.rem_euclid(DAY_MS);
    (y, m, d, in_day / HOUR, (in_day % HOUR) / MIN)
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// 11:11 or 23:11 local.
pub fn is_wish_time(ms: i64, tz_min: i64) -> bool {
    let (_, _, _, h, m) = local_parts(ms, tz_min);
    h % 12 == 11 && m == 11
}

/// Is `now` (local) the anniversary of an account created at `created_ms`? A Feb 29 sign-up celebrates Feb 28 in common years.
pub fn is_account_anniversary(now: i64, created_ms: Option<i64>, tz_min: i64) -> bool {
    let Some(c) = created_ms else { return false };
    let (y, m, d, _, _) = local_parts(now, tz_min);
    let (cy, cm, cd, _, _) = local_parts(c, tz_min);
    if y <= cy {
        return false;
    }
    let day = if cm == 2 && cd == 29 && !is_leap(y) { 28 } else { cd };
    m == cm && d == day
}

/// Pi Day: 14 March, 13:54-14:04 local (the minute tick may miss 13:59 exactly).
pub fn is_pi_day(now: i64, tz_min: i64) -> bool {
    let (_, m, d, h, mi) = local_parts(now, tz_min);
    if m != 3 || d != 14 {
        return false;
    }
    let t = h * 60 + mi;
    (13 * 60 + 54..=14 * 60 + 4).contains(&t)
}

pub const COFFEE_AFTER_MS: i64 = 12 * HOUR;

/// The clock-driven moments due right now (the host offers each; the ledger keeps them rare).
pub fn clock_moments(now: i64, open_since: i64, created_ms: Option<i64>, tz_min: i64) -> Vec<&'static str> {
    let (_, m, d, _, _) = local_parts(now, tz_min);
    let mut out = vec![];
    if m == 1 && d == 1 {
        out.push("new-year");
    }
    if is_account_anniversary(now, created_ms, tz_min) {
        out.push("anniversary");
    }
    if m == 2 && d == 29 {
        out.push("leap-day");
    }
    if is_pi_day(now, tz_min) {
        out.push("pi-day");
    }
    if now - open_since >= COFFEE_AFTER_MS {
        out.push("coffee");
    }
    out
}

/// New Year's midnight, in a call: the first minute of 1 January (local) while `in_call`.
pub fn nye_call_due(now: i64, in_call: bool, tz_min: i64) -> bool {
    let (_, m, d, h, mi) = local_parts(now, tz_min);
    in_call && m == 1 && d == 1 && h == 0 && mi == 0
}

/// Milliseconds until the next local 1 January 00:00:00.
pub fn ms_until_new_year(now: i64, tz_min: i64) -> i64 {
    let (y, ..) = local_parts(now, tz_min);
    (days_from_civil(y + 1, 1, 1) * DAY_MS) - (now + tz_min * MIN)
}

// ── milestones ───────────────────────────────────────────────────────────────

/// Did a count just cross `n` — SEEN happening? A first observation or a jump > 2 is a load, never a crossing.
pub fn crossed_milestone(prev: Option<i64>, cur: Option<i64>, n: i64) -> bool {
    match (prev, cur) {
        (Some(p), Some(c)) => p < n && c >= n && c - p <= 2,
        _ => false,
    }
}

pub const CALL_MILESTONE: u64 = 100;

/// The 100th connected call earns `call-100` (`before` = connected calls so far, `found` = already found eggs).
pub fn call_connected_moment(before: u64, found: &[String]) -> Option<&'static str> {
    (before + 1 == CALL_MILESTONE && !found.iter().any(|f| f == "call-100")).then_some("call-100")
}

/// A server was created: the FIRST only when the loaded list held none you own (`owned_before` None = not loaded).
pub fn server_created_moment(owned_before: Option<u32>, found: &[String]) -> Option<&'static str> {
    (owned_before == Some(0) && !found.iter().any(|f| f == "first-server")).then_some("first-server")
}

/// Push `now` into a trailing window; true when the window now holds `need` entries (then it starts over for
/// `reset_on_fire` windows). Desktop `pushWithin` + the per-egg `fire` rule.
pub fn push_within(times: &[i64], now: i64, window_ms: i64) -> Vec<i64> {
    let mut v: Vec<i64> = times.iter().copied().filter(|t| now - t < window_ms && now >= *t).collect();
    v.push(now);
    v
}

pub const SELF_REACTS: usize = 10;
pub const SELF_REACT_WINDOW_MS: i64 = 2 * MIN;
/// 10 reactions to your own messages inside two minutes.
pub fn self_react(times: &[i64], now: i64) -> (Vec<i64>, bool) {
    let next = push_within(times, now, SELF_REACT_WINDOW_MS);
    if next.len() >= SELF_REACTS { (vec![], true) } else { (next, false) }
}

/// Six status CHANGES inside a minute (fires on exactly the 6th).
pub const STATUS_FLAP_COUNT: usize = 6;
pub const STATUS_FLAP_WINDOW_MS: i64 = 60_000;
pub const STATUS_FLAP_COOLDOWN_MS: i64 = 5 * MIN;
pub fn flap_step(times: &[i64], now: i64) -> (Vec<i64>, bool) {
    let next = push_within(times, now, STATUS_FLAP_WINDOW_MS);
    let fire = next.len() == STATUS_FLAP_COUNT;
    (next, fire)
}

/// Mic toggled 5 times inside 2.5 s.
pub const MIC_DIZZY_AT: usize = 5;
pub const MIC_DIZZY_WINDOW_MS: i64 = 2500;

/// Version-row taps: (count after this tap, note, activate). Desktop `versionTap`.
pub fn version_tap(prev_count: u32, prev_at: i64, now: i64, dev_on: bool) -> (u32, Option<String>, bool) {
    let alive = prev_count > 0 && now - prev_at < 2000;
    let count = if alive { prev_count + 1 } else { 1 };
    if dev_on {
        let note = (count >= 3).then(|| pick_rotating(KEYS_DEV_POOL, (count - 3) as i64).to_owned());
        return (count, note, false);
    }
    if count >= 7 {
        return (0, Some("Developer mode on. It does absolutely nothing.".to_owned()), true);
    }
    if count >= 3 {
        let left = 7 - count;
        return (count, Some(format!("{left} more tap{} to go\u{2026}", if left == 1 { "" } else { "s" })), false);
    }
    (count, None, false)
}

// ── lines ────────────────────────────────────────────────────────────────────

pub fn pick_rotating(pool: &[&'static str], seq: i64) -> &'static str {
    pool[seq.rem_euclid(pool.len() as i64) as usize]
}

pub static GROUP_OF_TWO_TITLES: &[&str] = &["That\u{2019}s\u{2026} a DM with extra steps.", "A group of two. Bold.", "Two people. In a group. Hm."];
pub static GROUP_OF_TWO_BODIES: &[&str] = &[
    "A group of two is a DM in a trench coat. You and {name} already have a perfectly good one.",
    "Just you and {name}. A DM does that without anyone having to come up with a group name.",
    "Same two people, same encryption, one extra name to invent. Your call, though.",
];
pub static ALONE_ECHO_POOL: &[&str] = &["\u{2026}echo\u{2026} echo\u{2026}", "hello? \u{2026} hello?", "it\u{2019}s very quiet in here.", "I\u{2019}ll stay as long as you do."];
pub static STATUS_FLAP_POOL: &[&str] = &["Still deciding?", "Pick one. Any one.", "The dot is getting dizzy", "Decisions, decisions"];
pub static KEYS_DEV_POOL: &[&str] = &["You\u{2019}re already a developer. It does nothing.", "Developer mode is still purely cosmetic.", "Keys is proud of you. Mildly."];
pub static MISNAMED_KEYS_POOL: &[&str] = &["He\u{2019}s a cuttlefish. We\u{2019}ve been over this.", "Wrong cephalopod. Cuttlefish carry a cuttlebone; octopuses don\u{2019}t.", "Close. Eight arms plus two feeding tentacles is a cuttlefish."];
pub static ABYSS_SEARCH_POOL: &[&str] = &["The last stop in the gauge: Advanced and the Danger Zone.", "All the way down: Advanced settings.", "It\u{2019}s the section with the red button. Tread lightly."];
pub static DRAFT_ERASED_POOL: &[&str] = &["nobody saw that.", "gone. it never left this machine.", "unsent, unsendable, unrecoverable.", "the draft folder here is imaginary."];
pub static EMPTY_SEND_POOL: &[&str] = &["the void can\u{2019}t receive messages", "there\u{2019}s nothing here to send", "words first, then send", "try saying something first"];
pub static ON_THE_HOUR_LINES: &[&str] = &["Right on the hour.", "Sent at exactly :00.", "Top of the hour. Nice timing."];
pub static SELF_FRIEND_ERRORS: &[&str] = &["That\u{2019}s your own tag. Request not sent.", "That\u{2019}s you. We didn\u{2019}t send it.", "You\u{2019}re already stuck with yourself \u{2014} no request sent."];
pub static ANCIENT_CHATS_POOL: &[&str] = &["Over a year ago", "Way back when", "Long, long ago", "Ancient history"];
static SEARCH_PASSWORD: &[&str] = &["Your password never leaves this device unhashed.", "Passwords are hashed with Argon2id. We couldn\u{2019}t read yours if we wanted to.", "We store a verifier, not a password."];
static SEARCH_KEYS: &[&str] = &["Private keys are generated here and stay here.", "Your keys live in this device\u{2019}s keystore. Not our servers.", "Lose this device\u{2019}s keys and we can\u{2019}t recover them. That\u{2019}s the point."];
static SEARCH_SECRETS: &[&str] = &["Everything here is encrypted before it travels.", "Secrets are the whole product.", "The server stores ciphertext and routing. That\u{2019}s the whole list."];

/// Desktop `settingsSearchPool`: a settings-search query's note and the egg it earns (factual notes earn none).
/// Returns `(pool, egg)`.
pub fn settings_search_pool(query: &str) -> Option<(&'static [&'static str], Option<&'static str>)> {
    match query.trim().to_lowercase().as_str() {
        "password" => Some((SEARCH_PASSWORD, None)),
        "keys" => Some((SEARCH_KEYS, None)),
        "secrets" => Some((SEARCH_SECRETS, None)),
        "octopus" | "squid" | "kraken" => Some((MISNAMED_KEYS_POOL, Some("misnamed-keys"))),
        "abyss" => Some((ABYSS_SEARCH_POOL, Some("abyss-search"))),
        _ => None,
    }
}

/// Named pools for the clients (`egg_pool`).
pub fn pool(name: &str) -> &'static [&'static str] {
    match name {
        "group_of_two_titles" => GROUP_OF_TWO_TITLES,
        "group_of_two_bodies" => GROUP_OF_TWO_BODIES,
        "alone_echo" => ALONE_ECHO_POOL,
        "status_flap" => STATUS_FLAP_POOL,
        "dev_mode" => KEYS_DEV_POOL,
        "draft_erased" => DRAFT_ERASED_POOL,
        "empty_send" => EMPTY_SEND_POOL,
        "on_the_hour" => ON_THE_HOUR_LINES,
        "ancient_chats" => ANCIENT_CHATS_POOL,
        "self_friend" => SELF_FRIEND_ERRORS,
        _ => &[],
    }
}

// ── engine glue (the ledger lives in `meta`) ─────────────────────────────────

use crate::engine::Engine;
use cl_store::repo;

const K_LEDGER: &str = "ach:ledger";
const K_CALLS: &str = "ach:calls_connected";

impl Engine {
    fn egg_ledger(&self) -> Ledger {
        Ledger::parse(self.meta(K_LEDGER).ok().flatten().as_deref())
    }
    fn egg_ledger_save(&self, l: &Ledger) {
        let _ = self.with_store(|s| repo::meta_set(s.conn(), K_LEDGER, &l.to_json()));
    }

    /// May this moment play now (policy + the rarity die with `roll` in [0,1))? Records nothing.
    pub fn moment_due_now(&self, id: &str, now: i64, tz_min: i64, roll: f64) -> bool {
        let Some(m) = moment(id) else { return false };
        let l = self.egg_ledger();
        moment_due(&l, m, now, tz_min) && moment_roll(&l, m, roll)
    }

    /// The host is about to play it: claim the ledger entry (and spend what it yields to) and credit the egg.
    pub fn moment_claim(&self, id: &str, now: i64, tz_min: i64) -> bool {
        let Some(m) = moment(id) else { return false };
        let mut l = self.egg_ledger();
        if !claim_moment(&mut l, m, now, tz_min) {
            return false;
        }
        self.egg_ledger_save(&l);
        self.ach_record_egg(id);
        true
    }

    /// Desktop `claimEggNow`: policy satisfied -> record the firing and return true.
    pub fn egg_claim(&self, id: &str, now: i64, max_times: Option<u64>, cooldown_ms: Option<i64>) -> bool {
        let mut l = self.egg_ledger();
        if !egg_due(&l, id, now, max_times, cooldown_ms) {
            return false;
        }
        l.record(id, now);
        self.egg_ledger_save(&l);
        true
    }

    pub fn egg_seen_count(&self, id: &str) -> u64 {
        self.egg_ledger().get(id).map_or(0, |e| e.count)
    }

    /// The clock-driven moments due now (uses the account creation time the achievements context holds).
    pub fn moment_clock_due(&self, now: i64, tz_min: i64, open_since: i64) -> Vec<String> {
        let created = self.ach_ctx().0;
        clock_moments(now, open_since, created, tz_min).into_iter().map(String::from).collect()
    }

    /// A call's media room connected: count it; `Some("call-100")` on the 100th.
    pub fn moment_call_connected(&self) -> Option<String> {
        let before = self.meta(K_CALLS).ok().flatten().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let _ = self.with_store(|s| repo::meta_set(s.conn(), K_CALLS, &(before + 1).to_string()));
        call_connected_moment(before, &self.ach_eggs().found).map(String::from)
    }

    pub fn moment_server_created(&self, owned_before: Option<u32>) -> Option<String> {
        server_created_moment(owned_before, &self.ach_eggs().found).map(String::from)
    }
}

// ── tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::achievements::eggs::is_registry_egg;

    #[test]
    fn every_moment_is_a_registry_egg_and_stays_under_nine_seconds() {
        for m in MOMENTS {
            assert!(is_registry_egg(m.id), "{} is not in EGG_IDS", m.id);
            if m.action.map_or(true, |a| !a.1) {
                assert!(duration_ms(m) <= 9000, "{} runs {} ms", m.id, duration_ms(m));
            }
        }
        // volume-ceiling is the one registry moment without a phone trigger; still catalogued.
        assert_eq!(MOMENTS.len(), 21);
    }

    #[test]
    fn ledger_policy_matches_desktop() {
        let mut l = Ledger::default();
        let once = moment("note-to-self").unwrap();
        assert!(claim_moment(&mut l, once, 1000, 0));
        assert!(!claim_moment(&mut l, once, 2000, 0), "maxTimes 1");
        let monthly = moment("coffee").unwrap();
        assert!(claim_moment(&mut l, monthly, 0, 0));
        assert!(!claim_moment(&mut l, monthly, 29 * DAY, 0));
        assert!(claim_moment(&mut l, monthly, 31 * DAY, 0));
        // oncePerDay: same local day refuses, next local day allows
        let ny = moment("new-year").unwrap();
        let t = days_from_civil(2027, 1, 1) * DAY_MS + 3 * HOUR;
        assert!(claim_moment(&mut l, ny, t, 0));
        assert!(!claim_moment(&mut l, ny, t + HOUR, 0));
        // 23:30 UTC on the 1st is already the 2nd at UTC+1
        assert!(day_number(t, 0) != day_number(days_from_civil(2027, 1, 1) * DAY_MS + 23 * HOUR + 30 * MIN, 60));
    }

    #[test]
    fn dice_first_always_then_chance() {
        let mut l = Ledger::default();
        let sf = moment("self-friend").unwrap();
        assert!(moment_roll(&l, sf, 0.99), "the first play skips the dice");
        l.record(&ledger_id("self-friend"), 0);
        assert!(!moment_roll(&l, sf, 0.5));
        assert!(moment_roll(&l, sf, 0.1));
        assert!(moment_roll(&l, moment("wish").unwrap(), 0.999), "no chance = always");
    }

    #[test]
    fn nye_call_spends_new_year_without_counting_it() {
        let mut l = Ledger::default();
        let t = days_from_civil(2027, 1, 1) * DAY_MS + 30_000;
        assert!(claim_moment(&mut l, moment("nye-call").unwrap(), t, 0));
        assert_eq!(l.get(&ledger_id("new-year")).unwrap().count, 0);
        assert!(!claim_moment(&mut l, moment("new-year").unwrap(), t + 5 * HOUR, 0), "spent for the day");
    }

    #[test]
    fn ledger_roundtrips_and_survives_junk() {
        let mut l = Ledger::default();
        l.record("moment:wish", 5);
        let back = Ledger::parse(Some(&l.to_json()));
        assert_eq!(back, l);
        assert_eq!(Ledger::parse(Some("not json")), Ledger::default());
        assert_eq!(Ledger::parse(Some("[1,2]")), Ledger::default());
    }

    #[test]
    fn clock_triggers() {
        let d = |y, m, dd, h, mi| days_from_civil(y, m, dd) * DAY_MS + h * HOUR + mi * MIN;
        assert!(is_wish_time(d(2026, 11, 15, 11, 11), 0));
        assert!(is_wish_time(d(2026, 11, 15, 23, 11), 0));
        assert!(!is_wish_time(d(2026, 11, 15, 11, 12), 0));
        assert!(is_wish_time(d(2026, 11, 15, 10, 11), 60), "local time, not UTC");
        assert!(is_pi_day(d(2027, 3, 14, 13, 59), 0));
        assert!(!is_pi_day(d(2027, 3, 14, 14, 5), 0));
        let created = d(2025, 11, 15, 8, 0);
        assert!(is_account_anniversary(d(2026, 11, 15, 12, 0), Some(created), 0));
        assert!(!is_account_anniversary(d(2025, 11, 15, 12, 0), Some(created), 0), "not the sign-up day itself");
        let leap = d(2024, 2, 29, 8, 0);
        assert!(is_account_anniversary(d(2026, 2, 28, 12, 0), Some(leap), 0), "Feb 29 sign-ups use Feb 28 in common years");
        let m = clock_moments(d(2028, 2, 29, 9, 0), d(2028, 2, 29, 8, 0), None, 0);
        assert_eq!(m, vec!["leap-day"]);
        let m = clock_moments(d(2027, 1, 1, 9, 0), d(2026, 12, 31, 20, 0), None, 0);
        assert_eq!(m, vec!["new-year", "coffee"]);
        assert!(nye_call_due(d(2027, 1, 1, 0, 0) + 5000, true, 0));
        assert!(!nye_call_due(d(2027, 1, 1, 0, 0), false, 0));
        assert_eq!(ms_until_new_year(d(2026, 12, 31, 23, 59) + 30_000, 0), 30_000);
    }

    #[test]
    fn milestones_need_to_be_seen() {
        assert!(crossed_milestone(Some(99), Some(100), 100));
        assert!(!crossed_milestone(None, Some(100), 100), "a fresh load never counts");
        assert!(!crossed_milestone(Some(90), Some(100), 100), "a jump is a resync");
        assert_eq!(call_connected_moment(99, &[]), Some("call-100"));
        assert_eq!(call_connected_moment(99, &["call-100".into()]), None);
        assert_eq!(server_created_moment(Some(0), &[]), Some("first-server"));
        assert_eq!(server_created_moment(None, &[]), None);
        assert_eq!(server_created_moment(Some(1), &[]), None);
    }

    #[test]
    fn trackers_fire_on_the_right_count() {
        let (mut t, mut fired) = (vec![], 0);
        for i in 0..10 {
            let (n, f) = self_react(&t, i * 1000);
            t = n;
            if f { fired += 1; }
        }
        assert_eq!(fired, 1);
        let mut t = vec![];
        let mut fires = vec![];
        for i in 0..7 {
            let (n, f) = flap_step(&t, i * 5000);
            t = n;
            fires.push(f);
        }
        assert_eq!(fires, vec![false, false, false, false, false, true, false]);
        // outside the window nothing accumulates
        let (t, f) = flap_step(&[0, 1, 2, 3, 4], 120_000);
        assert_eq!((t.len(), f), (1, false));
    }

    #[test]
    fn version_taps_count_down_then_activate() {
        let (mut c, mut at) = (0, 0);
        let mut notes = vec![];
        for i in 0..7 {
            let (n, note, act) = version_tap(c, at, 1000 * (i + 1) / 4, false);
            c = n;
            at = 1000 * (i + 1) / 4;
            notes.push((note, act));
        }
        assert_eq!(notes[2].0.as_deref(), Some("4 more taps to go\u{2026}"));
        assert_eq!(notes[5].0.as_deref(), Some("1 more tap to go\u{2026}"));
        assert!(notes[6].1);
        // a slow tap restarts
        assert_eq!(version_tap(5, 0, 5000, false).0, 1);
        // already on: the keys line rotates from the third tap
        assert_eq!(version_tap(2, 0, 100, true).1.as_deref(), Some(KEYS_DEV_POOL[0]));
    }

    #[test]
    fn settings_search_notes() {
        assert_eq!(settings_search_pool(" Octopus ").unwrap().1, Some("misnamed-keys"));
        assert_eq!(settings_search_pool("abyss").unwrap().1, Some("abyss-search"));
        assert_eq!(settings_search_pool("password").unwrap().1, None);
        assert!(settings_search_pool("cuttlefish").is_none());
    }
}
