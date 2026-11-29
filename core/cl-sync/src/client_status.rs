//! The version gate, the kill switch and the admin announcement banners (desktop
//! `utils/clientControl.ts`, `utils/announcements.ts`, `ClientControlGate.tsx`).
//!
//! The server is the gate (426 / 4426 below the floor, 503 `APP_SUSPENDED` / 4503 when the
//! environment is shut down); nothing here is load-bearing. The core only turns those signals into
//! plain data the apps draw as blocking screens, and finds out when they lift.
//! Everything is pure JSON-in / JSON-out so both apps share it through one FFI surface.
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::Result;

pub const DEFAULT_UPDATE_URL: &str = "https://cipherline.chat/download";
const FALLBACK_TITLE: &str = "Cipherline is temporarily unavailable";
const FALLBACK_MESSAGE: &str = "We’ve paused the app for a moment. This screen will clear by itself as soon as we’re back.";
const MAX_TITLE: usize = 80;
const MAX_MESSAGE: usize = 600;

/// The download page the blocking screen may open. Server-supplied, so it is pinned to our own site.
pub fn pin_update_url(raw: Option<&str>) -> String {
    let Some(raw) = raw else { return DEFAULT_UPDATE_URL.into() };
    if raw.len() > 2048 || !raw.starts_with("https://cipherline.chat") { return DEFAULT_UPDATE_URL.into(); }
    let rest = &raw["https://cipherline.chat".len()..];
    // host must END there: next char is `/`, `?`, `#` or nothing (not `.evil`, `:443`, `@evil`).
    match rest.chars().next() {
        None | Some('/') | Some('?') | Some('#') => raw.into(),
        _ => DEFAULT_UPDATE_URL.into(),
    }
}

// ── versions ────────────────────────────────────────────────────────────────────────────────

struct Semver { core: [u64; 3], pre: Option<String> }

fn parse_semver(s: &str) -> Option<Semver> {
    let s = s.trim();
    let s = s.split('+').next()?;
    let (core, pre) = match s.split_once('-') { Some((c, p)) => (c, Some(p.to_string())), None => (s, None) };
    let mut it = core.split('.');
    let mut out = [0u64; 3];
    for o in out.iter_mut() { *o = it.next()?.parse().ok()?; }
    if it.next().is_some() { return None; }
    if let Some(p) = &pre { if p.is_empty() || !p.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') { return None; } }
    Some(Semver { core: out, pre })
}

/// Semver precedence (-1 / 0 / 1), or `None` when either side is not semver.
pub fn compare_versions(a: &str, b: &str) -> Option<i32> {
    let (x, y) = (parse_semver(a)?, parse_semver(b)?);
    for i in 0..3 { if x.core[i] != y.core[i] { return Some(if x.core[i] < y.core[i] { -1 } else { 1 }); } }
    match (&x.pre, &y.pre) {
        (None, None) => return Some(0),
        (None, Some(_)) => return Some(1),
        (Some(_), None) => return Some(-1),
        _ => {}
    }
    let (ia, ib): (Vec<&str>, Vec<&str>) = (x.pre.as_deref().unwrap().split('.').collect(), y.pre.as_deref().unwrap().split('.').collect());
    for i in 0..ia.len().max(ib.len()) {
        if i >= ia.len() { return Some(-1); }
        if i >= ib.len() { return Some(1); }
        let (p, q) = (ia[i], ib[i]);
        let (np, nq) = (p.chars().all(|c| c.is_ascii_digit()), q.chars().all(|c| c.is_ascii_digit()));
        if np && nq {
            let (p, q): (u64, u64) = (p.parse().unwrap_or(0), q.parse().unwrap_or(0));
            if p != q { return Some(if p < q { -1 } else { 1 }); }
        } else if np != nq { return Some(if np { -1 } else { 1 }); }
        else if p != q { return Some(if p < q { -1 } else { 1 }); }
    }
    Some(0)
}

/// Mirrors the server's isBelowFloor: floor `0.0.0` is off; an unparseable OWN version is below any real floor.
pub fn is_below_floor(version: &str, floor: &str) -> bool {
    if floor.is_empty() || floor == "0.0.0" { return false; }
    match compare_versions(version, floor) {
        Some(c) => c < 0,
        None => parse_semver(floor).is_some(),
    }
}

// ── polling cadence while shut down ────────────────────────────────────────────────────────────

/// 30 s → 45 s → 68 s → … capped at 2 min, ±10 % jitter (`rand01` in 0..1) so a fleet doesn't poll in lockstep.
pub fn next_poll_delay_ms(attempt: u32, rand01: f64) -> u64 {
    let raw = (30_000f64 * 1.5f64.powi(attempt.min(30) as i32)).min(120_000.0);
    let jitter = 1.0 + (rand01.clamp(0.0, 1.0) * 0.2 - 0.1);
    (raw * jitter).min(120_000.0).round() as u64
}

fn clean_str(v: Option<&Value>, max: usize) -> Option<String> {
    let s = v?.as_str()?.trim();
    if s.is_empty() { return None; }
    Some(s.chars().take(max).collect())
}

fn clean_iso(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    // Cheap shape check: informational only (the app parses it for display).
    (s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' && s.len() <= 40).then(|| s.to_string())
}

/// Normalise a server notice; never fails, always readable copy.
pub fn to_notice(raw: &Value) -> Value {
    json!({
        "title": clean_str(raw.get("title"), MAX_TITLE).unwrap_or_else(|| FALLBACK_TITLE.into()),
        "message": clean_str(raw.get("message"), MAX_MESSAGE).unwrap_or_else(|| FALLBACK_MESSAGE.into()),
        "until": clean_iso(raw.get("until")),
        "since": clean_iso(raw.get("since")),
    })
}

/// Is this HTTP error the kill switch (as opposed to any other 503 — a proxy, a deploy)?
pub fn is_suspended_error(status: u16, code: Option<&str>) -> bool { status == 503 && code == Some("APP_SUSPENDED") }

/// Evaluate a raw `GET /v1/client-status` body for THIS build.
/// `{ shutdown: {title,message,until,since}|null, below_floor, required_version, update_url, retry_after_s }`
/// or `None` when the body is not that shape.
pub fn evaluate_status(raw: &Value, app_version: &str, platform: &str) -> Option<Value> {
    let o = raw.as_object()?;
    if !o.contains_key("shutdown") { return None; }
    let key = if platform.eq_ignore_ascii_case("ios") || platform.eq_ignore_ascii_case("android") { "min_version_mobile" } else { "min_version_desktop" };
    let floor = o.get(key).and_then(|v| v.as_str()).or_else(|| o.get("min_version_desktop").and_then(|v| v.as_str()))?;
    let retry = o.get("retry_after_s").and_then(|v| v.as_f64()).filter(|v| v.is_finite()).unwrap_or(30.0).clamp(10.0, 300.0);
    let shutdown = match o.get("shutdown") { Some(v) if v.is_object() => to_notice(v), _ => Value::Null };
    Some(json!({
        "shutdown": shutdown,
        "below_floor": is_below_floor(app_version, floor),
        "required_version": if floor == "0.0.0" { Value::Null } else { Value::String(floor.into()) },
        "update_url": pin_update_url(o.get("update_url").and_then(|v| v.as_str())),
        "retry_after_s": retry,
        // Closed-beta diagnostics switched on server-side (desktop clientControl `betaDiagnostics`): only a literal `true`.
        "beta_diagnostics": o.get("beta_diagnostics").and_then(|v| v.as_bool()) == Some(true),
    }))
}

/// "in 2 h 5 min" / "in 4 min" / "any moment now" for an expected-back time (ms between now and then).
pub fn format_eta(ms_until: i64) -> String {
    if ms_until <= 60_000 { return "any moment now".into(); }
    let mins = (ms_until as f64 / 60_000.0).round() as i64;
    if mins < 60 { return format!("in {mins} min"); }
    let (h, m) = (mins / 60, mins % 60);
    if h >= 48 { return format!("in {} days", (h as f64 / 24.0).round() as i64); }
    if m > 0 { format!("in {h} h {m} min") } else { format!("in {h} h") }
}

impl Engine {
    /// `GET /v1/client-status` (no auth: a logged-out or below-floor client may read it) evaluated for this build.
    pub async fn check_client_status(&self, app_version: &str, platform: &str) -> Result<Value> {
        let raw: Value = self.api.request(cl_net::reqwest::Method::GET, "/client-status", None::<&Value>, false).await?;
        evaluate_status(&raw, app_version, platform).ok_or_else(|| crate::SyncError::State("unexpected /client-status shape".into()))
    }
}

// ── announcement banners ──────────────────────────────────────────────────────────────────────

/// Server allowlist (admin/src/announcements.validate.js): anything else → no icon.
pub const ANNOUNCEMENT_ICONS: &[&str] = &[
    "megaphone", "info", "alert-triangle", "alert-octagon", "calendar-clock", "shield", "alert-circle", "sparkles", "rocket",
    "party-popper", "gift", "wrench", "star", "bell", "calendar", "zap", "shield-alert", "clock", "heart", "tag", "coffee",
    "check-circle-2", "flag",
];
pub const MAX_VISIBLE_ANNOUNCEMENTS: usize = 2;
pub const MAX_REMEMBERED_DISMISSALS: usize = 200;

/// Colour preset name → tone (`neutral | info | warning | danger`); off-list → neutral.
pub fn announcement_tone(color: Option<&str>) -> &'static str {
    match color { Some("info") => "info", Some("warn") => "warning", Some("danger") => "danger", _ => "neutral" }
}

/// "ends in 5m / 3h / 2d", or `None` (display-only — never used to hide a banner).
pub fn format_ends_in(ends_at_ms: Option<i64>, now_ms: i64) -> Option<String> {
    let ms = ends_at_ms? - now_ms;
    if ms <= 0 { return None; }
    let mins = (ms as f64 / 60_000.0).round() as i64;
    if mins < 1 { return Some("ends in <1m".into()); }
    if mins < 60 { return Some(format!("ends in {mins}m")); }
    let hours = (mins as f64 / 60.0).round() as i64;
    if hours < 24 { return Some(format!("ends in {hours}h")); }
    Some(format!("ends in {}d", (hours as f64 / 24.0).round() as i64))
}

pub fn parse_dismissed(raw: Option<&str>) -> Vec<String> {
    raw.and_then(|r| serde_json::from_str::<Value>(r).ok())
        .and_then(|v| v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()))
        .unwrap_or_default()
}

/// Append (moving an existing id to the end) and keep only the newest `MAX_REMEMBERED_DISMISSALS`.
pub fn record_dismissal(ids: &[String], id: &str) -> Vec<String> {
    let mut next: Vec<String> = ids.iter().filter(|x| x.as_str() != id).cloned().collect();
    next.push(id.to_string());
    if next.len() > MAX_REMEMBERED_DISMISSALS { next.drain(0..next.len() - MAX_REMEMBERED_DISMISSALS); }
    next
}

/// The banners to draw: the server's `{banners:[...]}` body, dismissed ones removed (server order kept),
/// text/colour/icon normalised, the first `MAX_VISIBLE_ANNOUNCEMENTS` visible and the rest as `overflow`.
/// `ends_at_ms` is parsed by the caller's clock helper; here we take the ISO string's epoch from `ends_at_epoch_ms`
/// when the app passes it pre-parsed per banner id (`ends` map), else no countdown.
pub fn visible_announcements(response: &Value, dismissed: &[String], now_ms: i64, ends_ms: &dyn Fn(&str) -> Option<i64>) -> Value {
    let mut live: Vec<Value> = Vec::new();
    for b in response.get("banners").and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
        let Some(id) = b.get("id").and_then(|v| v.as_str()) else { continue };
        if dismissed.iter().any(|d| d == id) { continue; }
        let Some(body) = b.get("body").and_then(|v| v.as_str()) else { continue };
        let icon = b.get("icon").and_then(|v| v.as_str()).filter(|i| ANNOUNCEMENT_ICONS.contains(i));
        let ends = b.get("ends_at").and_then(|v| v.as_str()).and_then(ends_ms);
        live.push(json!({
            "id": id,
            "title": b.get("title").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty()),
            "body": body,
            "icon": icon,
            "tone": announcement_tone(b.get("color").and_then(|v| v.as_str())),
            "dismissible": b.get("dismissible").and_then(|v| v.as_bool()).unwrap_or(false),
            "ends_in": format_ends_in(ends, now_ms),
        }));
    }
    let overflow = if live.len() > MAX_VISIBLE_ANNOUNCEMENTS { live.split_off(MAX_VISIBLE_ANNOUNCEMENTS) } else { vec![] };
    json!({ "visible": live, "overflow": overflow })
}

impl Engine {
    /// `GET /v1/announcements`: what applies to this caller right now (all targeting is server-side).
    pub async fn fetch_announcements(&self) -> Result<Value> {
        Ok(self.api.request(cl_net::reqwest::Method::GET, "/announcements", None::<&Value>, true).await?)
    }
}

// ── "Back online" (desktop utils/backOnline.ts) ─────────────────────────────────────────────

/// Offline at least this long before the return is worth a note.
pub const BACK_ONLINE_MIN_OFFLINE_MS: i64 = 2 * 60 * 1000;
/// Never two notes closer together than this.
pub const BACK_ONLINE_MIN_GAP_MS: i64 = 10 * 60 * 1000;

/// The two timestamps the tracker keeps (in memory only; nothing about the connection is stored).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackOnlineState { pub offline_since_ms: Option<i64>, pub last_shown_ms: Option<i64> }

/// Report the connection at `now` (ms). Returns the new state and, when the "Back online" note is
/// due, how long the connection was gone. Repeats of the same state are harmless; a short drop
/// says nothing (the app recovers silently) and the note is rate-limited so a flaky link cannot
/// turn it into a ticker.
pub fn back_online_step(s: BackOnlineState, online: bool, now: i64) -> (BackOnlineState, Option<i64>) {
    if !online {
        return (BackOnlineState { offline_since_ms: s.offline_since_ms.or(Some(now)), ..s }, None);
    }
    let Some(since) = s.offline_since_ms else { return (s, None) }; // was never offline
    let ms = (now - since).max(0);
    let cleared = BackOnlineState { offline_since_ms: None, ..s };
    if ms < BACK_ONLINE_MIN_OFFLINE_MS { return (cleared, None); }
    if s.last_shown_ms.is_some_and(|t| now - t < BACK_ONLINE_MIN_GAP_MS) { return (cleared, None); }
    (BackOnlineState { offline_since_ms: None, last_shown_ms: Some(now) }, Some(ms))
}

/// "2 minutes", "47 minutes", "3 hours": rounded, never in seconds (desktop `formatOutage`).
pub fn format_outage(ms: i64) -> String {
    let minutes = ((ms as f64) / 60_000.0).round().max(1.0) as i64;
    let plural = |n: i64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    if minutes < 90 { return plural(minutes, "minute"); }
    let hours = ((minutes as f64) / 60.0).round() as i64;
    if hours < 48 { return plural(hours, "hour"); }
    format!("{} days", ((hours as f64) / 24.0).round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_precedence() {
        assert_eq!(compare_versions("0.2.0", "0.10.0"), Some(-1));
        assert_eq!(compare_versions("1.0.0-staging.3", "1.0.0"), Some(-1));
        assert_eq!(compare_versions("1.0.0-staging.10", "1.0.0-staging.9"), Some(1));
        assert_eq!(compare_versions("1.0.0+build", "1.0.0"), Some(0));
        assert_eq!(compare_versions("junk", "1.0.0"), None);
    }

    #[test]
    fn floor_rules() {
        assert!(!is_below_floor("0.0.1", "0.0.0"));
        assert!(is_below_floor("0.2.0", "0.3.0"));
        assert!(!is_below_floor("0.3.0", "0.3.0"));
        assert!(is_below_floor("junk", "0.3.0"));
        assert!(!is_below_floor("0.3.0", "junk"));
    }

    #[test]
    fn update_url_is_pinned() {
        assert_eq!(pin_update_url(Some("https://cipherline.chat/download/android")), "https://cipherline.chat/download/android");
        for bad in ["https://cipherline.chat.evil.com/x", "https://cipherline.chat@evil.com", "http://cipherline.chat/x", "https://cipherline.chat:8443/x", "https://evil.com"] {
            assert_eq!(pin_update_url(Some(bad)), DEFAULT_UPDATE_URL, "{bad}");
        }
        assert_eq!(pin_update_url(None), DEFAULT_UPDATE_URL);
    }

    #[test]
    fn poll_backoff_caps_with_jitter() {
        assert_eq!(next_poll_delay_ms(0, 0.5), 30_000);
        assert_eq!(next_poll_delay_ms(1, 0.5), 45_000);
        assert!(next_poll_delay_ms(20, 1.0) <= 120_000);
        assert!(next_poll_delay_ms(0, 0.0) >= 27_000 && next_poll_delay_ms(0, 1.0) <= 33_000);
    }

    #[test]
    fn status_evaluation() {
        let raw = json!({ "shutdown": null, "min_version_desktop": "0.0.0", "min_version_mobile": "0.3.0", "update_url": "https://evil.com", "retry_after_s": 1 });
        let v = evaluate_status(&raw, "0.2.0", "android").unwrap();
        assert_eq!(v["below_floor"], true);
        assert_eq!(v["required_version"], "0.3.0");
        assert_eq!(v["update_url"], DEFAULT_UPDATE_URL);
        assert_eq!(v["retry_after_s"], 10.0);
        let d = evaluate_status(&raw, "0.2.0", "windows").unwrap();
        assert_eq!(d["below_floor"], false);
        let down = json!({ "shutdown": { "title": "  ", "message": "Back soon", "until": "2026-11-15T10:00:00Z" }, "min_version_desktop": "0.0.0" });
        let v = evaluate_status(&down, "0.2.0", "ios").unwrap();
        assert_eq!(v["shutdown"]["title"], FALLBACK_TITLE);
        assert_eq!(v["shutdown"]["message"], "Back soon");
        assert!(evaluate_status(&json!({ "min_version_desktop": "1.0.0" }), "1.0.0", "ios").is_none());
        assert!(is_suspended_error(503, Some("APP_SUSPENDED")) && !is_suspended_error(503, None));
    }

    #[test]
    fn eta_copy() {
        assert_eq!(format_eta(30_000), "any moment now");
        assert_eq!(format_eta(4 * 60_000), "in 4 min");
        assert_eq!(format_eta(125 * 60_000), "in 2 h 5 min");
        assert_eq!(format_eta(60 * 3_600_000), "in 3 days");
    }

    #[test]
    fn dismissals_are_bounded_and_filtered() {
        let mut ids = vec![];
        for i in 0..250 { ids = record_dismissal(&ids, &format!("b{i}")); }
        assert_eq!(ids.len(), MAX_REMEMBERED_DISMISSALS);
        assert_eq!(ids.last().unwrap(), "b249");
        assert_eq!(record_dismissal(&["a".into(), "b".into()], "a"), vec!["b".to_string(), "a".to_string()]);
        assert!(parse_dismissed(Some("not json")).is_empty());
        let resp = json!({ "banners": [
            { "id": "1", "title": "T", "body": "one", "icon": "wrench", "color": "warn", "dismissible": true, "ends_at": null },
            { "id": "2", "title": null, "body": "two", "icon": "<script>", "color": "teal", "dismissible": false },
            { "id": "3", "body": "three", "color": "danger", "dismissible": true },
            { "id": "4", "body": "four" },
        ]});
        let out = visible_announcements(&resp, &["4".into()], 0, &|_| None);
        assert_eq!(out["visible"].as_array().unwrap().len(), 2);
        assert_eq!(out["visible"][0]["tone"], "warning");
        assert_eq!(out["visible"][1]["tone"], "neutral");
        assert!(out["visible"][1]["icon"].is_null());
        assert_eq!(out["overflow"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn back_online_notes_only_long_outages_and_not_in_a_ticker() {
        let t0 = 1_000_000;
        let mut st = BackOnlineState::default();
        // never offline: nothing
        assert_eq!(back_online_step(st, true, t0).1, None);
        // a 30 s drop: silent
        st = back_online_step(st, false, t0).0;
        st = back_online_step(st, false, t0 + 10_000).0; // repeats keep the first timestamp
        let (s2, show) = back_online_step(st, true, t0 + 30_000);
        assert_eq!(show, None);
        assert_eq!(s2.offline_since_ms, None);
        // a 5 minute outage: noted, with its length
        st = back_online_step(s2, false, t0 + 60_000).0;
        let (s3, show) = back_online_step(st, true, t0 + 60_000 + 5 * 60_000);
        assert_eq!(show, Some(5 * 60_000));
        // another long outage inside 10 minutes of the note: rate-limited
        st = back_online_step(s3, false, t0 + 7 * 60_000).0;
        assert_eq!(back_online_step(st, true, t0 + 7 * 60_000 + 3 * 60_000).1, None);
        // ...but after the gap it is noted again
        st = back_online_step(st, false, t0 + 20 * 60_000).0;
        assert!(back_online_step(st, true, t0 + 30 * 60_000).1.is_some());
    }

    /// A link that flaps every few seconds (the owner's phone: DNS failures and socket aborts) must never turn
    /// into a stream of notes: each short outage is silent, and one long outage is noted exactly once.
    #[test]
    fn a_flapping_link_never_shows_a_note_but_one_long_outage_shows_exactly_one() {
        let mut st = BackOnlineState::default();
        let mut now = 5_000_000i64;
        let mut shown = 0;
        for _ in 0..200 {
            st = back_online_step(st, false, now).0;
            now += 7_000; // down 7 s
            let (s, show) = back_online_step(st, true, now);
            st = s;
            if show.is_some() { shown += 1; }
            now += 3_000; // up 3 s
        }
        assert_eq!(shown, 0, "200 short flaps say nothing");
        assert_eq!(st.offline_since_ms, None, "and nothing is left armed");
        // Repeated `down` reports during one long outage keep the FIRST timestamp; the return is noted once.
        st = back_online_step(st, false, now).0;
        for k in 1..40 { st = back_online_step(st, false, now + k * 10_000).0; }
        let (st2, show) = back_online_step(st, true, now + 400_000);
        assert_eq!(show, Some(400_000));
        // A repeated `up` right after (a duplicate event) adds nothing.
        assert_eq!(back_online_step(st2, true, now + 401_000).1, None);
        // A flap right after the note is inside the 10-minute gap: silent.
        let st3 = back_online_step(st2, false, now + 402_000).0;
        assert_eq!(back_online_step(st3, true, now + 402_000 + 3 * 60_000).1, None);
    }

    #[test]
    fn outage_copy_is_rounded_and_never_in_seconds() {
        assert_eq!(format_outage(10_000), "1 minute");
        assert_eq!(format_outage(2 * 60_000), "2 minutes");
        assert_eq!(format_outage(89 * 60_000), "89 minutes");
        assert_eq!(format_outage(90 * 60_000), "2 hours");
        assert_eq!(format_outage(47 * 3_600_000), "47 hours");
        assert_eq!(format_outage(72 * 3_600_000), "3 days");
    }

    #[test]
    fn beta_diagnostics_flag_is_on_only_for_a_literal_true() {
        let mk = |v: serde_json::Value| { let mut o = json!({ "shutdown": null, "min_version_mobile": "0.0.0", "min_version_desktop": "0.0.0" }); if !v.is_null() { o["beta_diagnostics"] = v; } evaluate_status(&o, "0.2.0", "android").unwrap()["beta_diagnostics"].clone() };
        assert_eq!(mk(json!(true)), json!(true));
        for off in [json!(null), json!(false), json!("true"), json!(1), json!("yes")] { assert_eq!(mk(off), json!(false)); }
    }
}
