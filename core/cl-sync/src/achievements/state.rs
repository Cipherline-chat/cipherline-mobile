//! Achievement progress state — a port of desktop `utils/achievements/state.ts`.
//!
//! The state is a small CRDT that follows one ACCOUNT between its own devices through the E2EE
//! `achievements` own-device slot (`CLACH1`, a whole snapshot — see `own_sync/achievements.rs`):
//!
//! * `devices[device_id]` — the counters THAT device accumulated. A device only ever writes its own
//!   entry and its counters only grow.
//! * `days` / `servers` / `verified` — grow-only sets (union).
//! * `best_streak` — grow-only max.
//! * `unlocked` — id -> `YYYY-MM`, grow-only (the earliest month wins).
//! * `prefs.most_played` — last-writer-wins by `at`; a tie resolves to OFF.
//!
//! MERGE: per-device entries merge counter-by-counter with MAX and the account TOTAL is the SUM
//! over devices, so the merge is commutative, associative and idempotent: any order of pulls
//! converges, two devices never double count each other, and a reinstall (new device id) adds one
//! more entry instead of overwriting history. Single-valued records (longest / biggest call) are
//! MAX across devices.
//!
//! Pure: no storage, no clock, no network.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

pub const STATE_VERSION: i64 = 1;
pub const DAY_MS: i64 = 86_400_000;
/// Day-set horizon: enough for the 365-day streak with slack.
pub const MAX_DAYS_KEPT: usize = 400;
const MAX_SET: usize = 500;
const MAX_GAMES_PER_DEVICE: usize = 100;
const MAX_DEVICES: usize = 32;
const MAX_MS: u64 = 1_000_000_000_000;
const MAX_COUNT: u64 = 1_000_000_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCounters {
    pub voice_ms: u64,
    pub alone_ms: u64,
    pub late_night_ms: u64,
    pub messages: u64,
    pub longest_call_ms: u64,
    pub peak_call_people: u64,
    pub hosted_peak: u64,
    pub game_ms: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prefs {
    #[serde(rename = "mostPlayed")]
    pub most_played: bool,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AchievementsState {
    pub v: i64,
    pub devices: BTreeMap<String, DeviceCounters>,
    pub days: Vec<String>,
    pub best_streak: u64,
    pub servers: Vec<String>,
    pub verified: Vec<String>,
    pub unlocked: BTreeMap<String, String>,
    pub prefs: Prefs,
}

impl Default for AchievementsState {
    fn default() -> Self {
        Self { v: STATE_VERSION, devices: BTreeMap::new(), days: vec![], best_streak: 0, servers: vec![], verified: vec![], unlocked: BTreeMap::new(), prefs: Prefs { most_played: false, at: 0 } }
    }
}

// ── keys & dates ─────────────────────────────────────────────────────────────────────────────

fn is_day(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}
fn is_month(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7 && b[4] == b'-' && b[..4].iter().all(u8::is_ascii_digit) && matches!(&s[5..], "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08" | "09" | "10" | "11" | "12")
}
fn is_safe_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
fn is_achievement_id(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=40).contains(&b.len()) && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit()) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Whole days since the epoch for a `YYYY-MM-DD` key (timezone-free), as desktop `dayNumber`.
pub fn day_number(key: &str) -> i64 {
    let mut it = key.split('-').map(|p| p.parse::<i64>().unwrap_or(0));
    let (y, m, d) = (it.next().unwrap_or(1970), it.next().unwrap_or(1), it.next().unwrap_or(1));
    days_from_civil(y, m, d)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `YYYY-MM-DD` of days since the epoch.
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Local calendar day key from epoch ms and the local UTC offset in minutes (east positive).
pub fn day_key(now_ms: i64, tz_offset_min: i64) -> String {
    let local = now_ms + tz_offset_min * 60_000;
    let (y, m, d) = civil_from_days(local.div_euclid(DAY_MS));
    format!("{y:04}-{m:02}-{d:02}")
}

/// `YYYY-MM` (UTC) — the unlock month granularity.
pub fn month_key(now_ms: i64) -> String {
    let (y, m, _) = civil_from_days(now_ms.div_euclid(DAY_MS));
    format!("{y:04}-{m:02}")
}

/// Longest run of consecutive days in a set of day keys.
pub fn longest_streak(days: &[String]) -> u64 {
    let nums: BTreeSet<i64> = days.iter().filter(|d| is_day(d)).map(|d| day_number(d)).collect();
    let (mut best, mut run, mut prev) = (0u64, 0u64, i64::MIN);
    for n in nums {
        run = if prev != i64::MIN && n == prev + 1 { run + 1 } else { 1 };
        prev = n;
        best = best.max(run);
    }
    best
}

// ── sanitising (anything read from storage or from another device) ───────────────────────────

/// JS `num(v, max)`: a finite number > 0, floored and capped; anything else is 0.
fn num(v: Option<&Value>, max: u64) -> u64 {
    match v.and_then(Value::as_f64) {
        Some(f) if f.is_finite() && f > 0.0 => (f.floor().min(max as f64)) as u64,
        _ => 0,
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn clean_counters(v: &Value) -> DeviceCounters {
    let empty = Map::new();
    let o = v.as_object().unwrap_or(&empty);
    let mut game_ms = BTreeMap::new();
    if let Some(gm) = o.get("gameMs").and_then(Value::as_object) {
        let mut entries: Vec<(String, u64)> = gm
            .iter()
            .filter(|(k, _)| !k.is_empty() && utf16_len(k) <= 64)
            .map(|(k, x)| (k.clone(), num(Some(x), MAX_MS)))
            .filter(|(_, x)| *x > 0)
            .collect();
        entries.sort_by(|a, b| b.1.cmp(&a.1)); // stable, like JS sort
        entries.truncate(MAX_GAMES_PER_DEVICE);
        game_ms = entries.into_iter().collect();
    }
    DeviceCounters {
        voice_ms: num(o.get("voiceMs"), MAX_MS),
        alone_ms: num(o.get("aloneMs"), MAX_MS),
        late_night_ms: num(o.get("lateNightMs"), MAX_MS),
        messages: num(o.get("messages"), MAX_COUNT),
        longest_call_ms: num(o.get("longestCallMs"), MAX_MS),
        peak_call_people: num(o.get("peakCallPeople"), 100_000),
        hosted_peak: num(o.get("hostedPeak"), 100_000),
        game_ms,
    }
}

fn clean_set(v: Option<&Value>, ok: fn(&str) -> bool, cap: usize) -> Vec<String> {
    let Some(a) = v.and_then(Value::as_array) else { return vec![] };
    let set: BTreeSet<String> = a.iter().filter_map(Value::as_str).filter(|s| ok(s)).map(str::to_owned).collect();
    set.into_iter().take(cap).collect()
}

/// Defensive: junk becomes "nothing yet", never an error. `known` (when given) drops unknown ids.
pub fn sanitize_state(raw: &Value, known: Option<&dyn Fn(&str) -> bool>) -> AchievementsState {
    let empty = Map::new();
    let o = raw.as_object().unwrap_or(&empty);
    let mut devices = BTreeMap::new();
    if let Some(d) = o.get("devices").and_then(Value::as_object) {
        for (id, c) in d.iter().take(MAX_DEVICES) {
            if is_safe_id(id) {
                devices.insert(id.clone(), clean_counters(c));
            }
        }
    }
    let mut unlocked = BTreeMap::new();
    if let Some(u) = o.get("unlocked").and_then(Value::as_object) {
        for (id, m) in u {
            if let Some(m) = m.as_str() {
                if is_achievement_id(id) && is_month(m) && known.map_or(true, |k| k(id)) {
                    unlocked.insert(id.clone(), m.to_owned());
                }
            }
        }
    }
    let p = o.get("prefs").and_then(Value::as_object).unwrap_or(&empty);
    let mut days = clean_set(o.get("days"), is_day, MAX_DAYS_KEPT * 2);
    if days.len() > MAX_DAYS_KEPT {
        days.drain(..days.len() - MAX_DAYS_KEPT);
    }
    AchievementsState {
        v: STATE_VERSION,
        devices,
        days,
        best_streak: num(o.get("bestStreak"), 100_000),
        servers: clean_set(o.get("servers"), is_safe_id, MAX_SET),
        verified: clean_set(o.get("verified"), is_safe_id, MAX_SET),
        unlocked,
        prefs: Prefs { most_played: p.get("mostPlayed") == Some(&Value::Bool(true)), at: num(p.get("at"), 1_000_000_000_000_000) },
    }
}

pub fn parse_state(raw: Option<&str>) -> AchievementsState {
    raw.and_then(|r| serde_json::from_str::<Value>(r).ok()).map(|v| sanitize_state(&v, None)).unwrap_or_default()
}

// ── merge ────────────────────────────────────────────────────────────────────────────────────

fn merge_counters(a: &DeviceCounters, b: &DeviceCounters) -> DeviceCounters {
    let mut game_ms = a.game_ms.clone();
    for (k, v) in &b.game_ms {
        let e = game_ms.entry(k.clone()).or_insert(0);
        *e = (*e).max(*v);
    }
    DeviceCounters {
        voice_ms: a.voice_ms.max(b.voice_ms),
        alone_ms: a.alone_ms.max(b.alone_ms),
        late_night_ms: a.late_night_ms.max(b.late_night_ms),
        messages: a.messages.max(b.messages),
        longest_call_ms: a.longest_call_ms.max(b.longest_call_ms),
        peak_call_people: a.peak_call_people.max(b.peak_call_people),
        hosted_peak: a.hosted_peak.max(b.hosted_peak),
        game_ms,
    }
}

fn union_sorted(a: &[String], b: &[String]) -> Vec<String> {
    a.iter().chain(b).cloned().collect::<BTreeSet<_>>().into_iter().collect()
}

/// Commutative, associative, idempotent. See the module header for why.
pub fn merge_state(a: &AchievementsState, b: &AchievementsState) -> AchievementsState {
    let mut devices = BTreeMap::new();
    for id in a.devices.keys().chain(b.devices.keys()) {
        let empty = DeviceCounters::default();
        devices.insert(id.clone(), merge_counters(a.devices.get(id).unwrap_or(&empty), b.devices.get(id).unwrap_or(&empty)));
    }
    let mut unlocked = a.unlocked.clone();
    for (id, m) in &b.unlocked {
        match unlocked.get(id) {
            Some(cur) if cur <= m => {}
            _ => {
                unlocked.insert(id.clone(), m.clone());
            }
        }
    }
    // LWW by time; a tie keeps OFF.
    let prefs = if a.prefs.at > b.prefs.at { a.prefs.clone() }
        else if b.prefs.at > a.prefs.at { b.prefs.clone() }
        else { Prefs { most_played: a.prefs.most_played && b.prefs.most_played, at: a.prefs.at } };
    let mut days = union_sorted(&a.days, &b.days);
    if days.len() > MAX_DAYS_KEPT {
        days.drain(..days.len() - MAX_DAYS_KEPT);
    }
    let mut servers = union_sorted(&a.servers, &b.servers);
    servers.truncate(MAX_SET);
    let mut verified = union_sorted(&a.verified, &b.verified);
    verified.truncate(MAX_SET);
    AchievementsState { v: STATE_VERSION, devices, days, best_streak: a.best_streak.max(b.best_streak), servers, verified, unlocked, prefs }
}

pub fn is_empty_state(s: &AchievementsState) -> bool {
    s.devices.is_empty() && s.days.is_empty() && s.servers.is_empty() && s.verified.is_empty() && s.unlocked.is_empty() && s.prefs.at == 0
}

// ── totals (what the rules read) ─────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Totals {
    pub voice_hours: f64,
    pub voice_minutes: f64,
    pub alone_hours: f64,
    pub late_night_hours: f64,
    pub longest_call_hours: f64,
    pub peak_call_people: f64,
    pub hosted_peak: f64,
    pub messages: f64,
    pub best_streak: f64,
    pub verified: f64,
    pub servers: f64,
    pub eggs: f64,
    pub account_age_days: f64,
    pub best_game_hours: f64,
    pub games_played: f64,
    pub active_devices: f64,
    pub profile_custom: f64,
}

pub struct TotalsContext {
    /// Distinct easter eggs found.
    pub egg_count: u64,
    /// Account creation, epoch ms; `None` when unknown.
    pub account_created_ms: Option<i64>,
    /// The account's profile is customized (banner / theme / decoration / effect).
    pub profile_custom: bool,
    pub now: i64,
}

const H: f64 = 3_600_000.0;

pub fn compute_totals(s: &AchievementsState, ctx: &TotalsContext) -> Totals {
    let (mut voice, mut alone, mut late, mut msgs) = (0u64, 0u64, 0u64, 0u64);
    let (mut longest, mut peak, mut hosted, mut active) = (0u64, 0u64, 0u64, 0u32);
    let mut games: BTreeMap<&str, u64> = BTreeMap::new();
    for c in s.devices.values() {
        voice += c.voice_ms;
        alone += c.alone_ms;
        late += c.late_night_ms;
        msgs += c.messages;
        longest = longest.max(c.longest_call_ms);
        peak = peak.max(c.peak_call_people);
        hosted = hosted.max(c.hosted_peak);
        for (g, ms) in &c.game_ms {
            *games.entry(g.as_str()).or_insert(0) += ms;
        }
        if c.voice_ms > 0 || c.messages > 0 || !c.game_ms.is_empty() {
            active += 1;
        }
    }
    let best_game = games.values().copied().max().unwrap_or(0);
    Totals {
        voice_hours: voice as f64 / H,
        voice_minutes: voice as f64 / 60_000.0,
        alone_hours: alone as f64 / H,
        late_night_hours: late as f64 / H,
        longest_call_hours: longest as f64 / H,
        peak_call_people: peak as f64,
        hosted_peak: hosted as f64,
        messages: msgs as f64,
        best_streak: s.best_streak.max(longest_streak(&s.days)) as f64,
        verified: s.verified.len() as f64,
        servers: s.servers.len() as f64,
        eggs: ctx.egg_count as f64,
        account_age_days: ctx.account_created_ms.map_or(0.0, |c| ((ctx.now - c) as f64 / DAY_MS as f64).max(0.0)),
        best_game_hours: best_game as f64 / H,
        games_played: games.values().filter(|ms| **ms as f64 >= H).count() as f64,
        active_devices: active as f64,
        profile_custom: if ctx.profile_custom { 1.0 } else { 0.0 },
    }
}

// ── mutations (pure; return a new state touching only `device_id`'s entry) ───────────────────

fn with_device(mut s: AchievementsState, id: &str, f: impl FnOnce(&mut DeviceCounters)) -> AchievementsState {
    f(s.devices.entry(id.to_owned()).or_default());
    s
}

/// Mark a local calendar day active, then trim and fold the streak into `best_streak`.
pub fn mark_day(mut s: AchievementsState, day: &str) -> AchievementsState {
    if !is_day(day) {
        return s;
    }
    if !s.days.iter().any(|d| d == day) {
        s.days.push(day.to_owned());
        s.days.sort();
        if s.days.len() > MAX_DAYS_KEPT {
            s.days.drain(..s.days.len() - MAX_DAYS_KEPT);
        }
    }
    s.best_streak = s.best_streak.max(longest_streak(&s.days));
    s
}

pub fn add_message(s: AchievementsState, device_id: &str, server_id: Option<&str>, day: &str) -> AchievementsState {
    let mut next = with_device(s, device_id, |c| c.messages = (c.messages + 1).min(MAX_COUNT));
    if let Some(sid) = server_id {
        if is_safe_id(sid) && !next.servers.iter().any(|x| x == sid) && next.servers.len() < MAX_SET {
            next.servers.push(sid.to_owned());
            next.servers.sort();
        }
    }
    mark_day(next, day)
}

pub struct CallTick<'a> {
    pub dt_ms: i64,
    /// People in the call, including you.
    pub people: u64,
    pub is_host: bool,
    /// Milliseconds this call has lasted so far (including `dt_ms`).
    pub session_ms: u64,
    /// Local hour 0-23.
    pub hour: u32,
    pub day: &'a str,
}

pub fn add_call_time(s: AchievementsState, device_id: &str, t: &CallTick) -> AchievementsState {
    let dt = t.dt_ms.max(0) as u64;
    let next = with_device(s, device_id, |c| {
        c.voice_ms = (c.voice_ms + dt).min(MAX_MS);
        if t.people <= 1 {
            c.alone_ms = (c.alone_ms + dt).min(MAX_MS);
        }
        if (2..5).contains(&t.hour) {
            c.late_night_ms = (c.late_night_ms + dt).min(MAX_MS);
        }
        c.longest_call_ms = c.longest_call_ms.max(t.session_ms.min(MAX_MS));
        c.peak_call_people = c.peak_call_people.max(t.people);
        if t.is_host {
            c.hosted_peak = c.hosted_peak.max(t.people);
        }
    });
    mark_day(next, t.day)
}

/// A call-size observation outside a time tick (someone joined between ticks).
pub fn note_people(s: AchievementsState, device_id: &str, people: u64, is_host: bool) -> AchievementsState {
    with_device(s, device_id, |c| {
        c.peak_call_people = c.peak_call_people.max(people);
        if is_host {
            c.hosted_peak = c.hosted_peak.max(people);
        }
    })
}

pub fn add_game_time(s: AchievementsState, device_id: &str, game: &str, dt_ms: i64) -> AchievementsState {
    if game.is_empty() || utf16_len(game) > 64 || dt_ms <= 0 {
        return s;
    }
    with_device(s, device_id, |c| {
        let e = c.game_ms.entry(game.to_owned()).or_insert(0);
        *e = (*e + dt_ms as u64).min(MAX_MS);
        if c.game_ms.len() > MAX_GAMES_PER_DEVICE {
            if let Some(smallest) = c.game_ms.iter().min_by_key(|(_, v)| **v).map(|(k, _)| k.clone()) {
                c.game_ms.remove(&smallest);
            }
        }
    })
}

pub fn add_verified(mut s: AchievementsState, peer_id: &str) -> AchievementsState {
    if !is_safe_id(peer_id) || s.verified.iter().any(|x| x == peer_id) || s.verified.len() >= MAX_SET {
        return s;
    }
    s.verified.push(peer_id.to_owned());
    s.verified.sort();
    s
}

pub fn set_most_played_pref(mut s: AchievementsState, on: bool, now: u64) -> AchievementsState {
    s.prefs = Prefs { most_played: on, at: now.max(s.prefs.at + 1) };
    s
}

/// Record newly satisfied ids (never removes, never rewrites an existing month).
pub fn unlock_ids(mut s: AchievementsState, ids: &[String], month: &str) -> AchievementsState {
    for id in ids {
        s.unlocked.entry(id.clone()).or_insert_with(|| month.to_owned());
    }
    s
}

/// The wire payload of the slot: `{"v":1,"writtenAt":ms,"state":{…}}`.
pub fn build_payload(state: &AchievementsState, now: i64) -> String {
    json!({ "v": 1, "writtenAt": now, "state": state }).to_string()
}

/// Decode a decrypted payload (desktop `parseAchievementsPayload`: reads `state`, sanitizes it).
pub fn parse_payload(json: &str) -> Result<AchievementsState, ()> {
    let v: Value = serde_json::from_str(json).map_err(|_| ())?;
    Ok(sanitize_state(v.get("state").unwrap_or(&Value::Null), None))
}
