//! First-run setup, signup attribution and first-week nudges — desktop
//! `utils/onboardingProgress.ts`, `utils/signupAttribution.ts`, `components/onboarding/*`
//! (`endingTrial.ts`, `inviteText.ts`, `storageModel.ts`), `OnboardingChecklist.tsx` and
//! `utils/firstWeekNudges.ts`.
//!
//! Everything here is device-local (the encrypted settings table): nothing is synced or backed
//! up, and nothing is sent to the server except a code the person already holds.
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::Result;

pub const DAY_MS: i64 = 86_400_000;
/// A carried referral / invite code older than this is ignored and dropped (desktop PENDING_TTL_MS).
pub const PENDING_TTL_MS: i64 = 14 * DAY_MS;
/// Referral rewards stop after this many sign-ups (API `MAX_REFERRAL_REWARDS`).
pub const MAX_REFERRAL_REWARDS: u32 = 5;
/// The base trial finalize() grants (API `TRIAL_DAYS`).
pub const BASE_TRIAL_DAYS: u32 = 7;
/// The official Cipherline server's public invite (packages/shared `OFFICIAL_SERVER_INVITE_CODE`).
pub const OFFICIAL_SERVER_INVITE_CODE: &str = "zKKaUldlWXo";
pub const WEB_ORIGIN: &str = "https://cipherline.chat";
/// The four steps before the ending, in order.
pub const ONBOARDING_STEPS: [&str; 4] = ["storage", "privacy", "profile", "invite"];

// ── codes and links ─────────────────────────────────────────────────────────────────────────

/// Canonical (upper-case) referral code — 8 hex characters (`REFERRAL_CODE_RE`) — or None.
pub fn normalize_referral_code(raw: &str) -> Option<String> {
    let up = raw.trim().to_ascii_uppercase();
    (up.len() == 8 && up.bytes().all(|b| b.is_ascii_hexdigit())).then_some(up)
}

/// Invite codes are case-sensitive: `^[A-Za-z0-9_-]{4,64}$` (`INVITE_CODE_RE`).
pub fn normalize_invite_code(raw: &str) -> Option<String> {
    let t = raw.trim();
    ((4..=64).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')).then(|| t.to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributionKind {
    Ref,
    Invite,
}

impl AttributionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AttributionKind::Ref => "ref",
            AttributionKind::Invite => "invite",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ref" => Some(AttributionKind::Ref),
            "invite" => Some(AttributionKind::Invite),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribution {
    pub kind: AttributionKind,
    pub code: String,
}

/// Desktop `parseAttributionInput`: a bare referral code, `cipherline://ref|invite/<code>`, or
/// `https://(www.)cipherline.chat/ref|invite/<code>` (optional trailing slash, query or hash).
/// A bare invite code is never guessed at.
pub fn parse_attribution(text: &str) -> Option<Attribution> {
    let t = text.trim();
    if t.is_empty() || t.len() > 300 {
        return None;
    }
    if let Some(code) = normalize_referral_code(t) {
        return Some(Attribution { kind: AttributionKind::Ref, code });
    }
    let lower = t.to_ascii_lowercase();
    let rest_at = if lower.starts_with("cipherline://") {
        "cipherline://".len()
    } else {
        let after_scheme = if lower.starts_with("https://") { 8 } else if lower.starts_with("http://") { 7 } else { return None };
        let host_rest = &lower[after_scheme..];
        let host_len = if host_rest.starts_with("www.cipherline.chat/") {
            "www.cipherline.chat/".len()
        } else if host_rest.starts_with("cipherline.chat/") {
            "cipherline.chat/".len()
        } else {
            return None;
        };
        after_scheme + host_len
    };
    let rest = &t[rest_at..];
    let (kind_raw, after) = rest.split_once('/')?;
    let kind = AttributionKind::parse(&kind_raw.to_ascii_lowercase())?;
    let code_len = after.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-').count();
    if code_len == 0 {
        return None;
    }
    let (raw_code, tail) = after.split_at(code_len);
    let tail = tail.strip_prefix('/').unwrap_or(tail);
    if !(tail.is_empty() || tail.starts_with('?') || tail.starts_with('#')) {
        return None;
    }
    let code = match kind {
        AttributionKind::Ref => normalize_referral_code(raw_code)?,
        AttributionKind::Invite => normalize_invite_code(raw_code)?,
    };
    Some(Attribution { kind, code })
}

/// `https://cipherline.chat/ref/<code>`.
pub fn referral_link_for(code: &str) -> String {
    format!("{WEB_ORIGIN}/ref/{code}")
}

/// `https://cipherline.chat/ref/7C41E9A2` → (`cipherline.chat/ref/`, `7C41E9A2`).
pub fn split_referral_link(url: &str) -> (String, String) {
    let lower = url.to_ascii_lowercase();
    let start = if lower.starts_with("https://") { 8 } else if lower.starts_with("http://") { 7 } else { 0 };
    let shown = url[start..].trim_end_matches('/');
    let cut = shown.rfind('/').map(|i| i + 1).unwrap_or(0);
    (shown[..cut].to_owned(), shown[cut..].to_owned())
}

const WORDS: [&str; 6] = ["Zero", "One", "Two", "Three", "Four", "Five"];

/// " One down, four to go." for 1..4 sign-ups; nothing at or past the cap or when unknown.
pub fn join_tally(n: Option<u32>) -> String {
    match n {
        Some(n) if n >= 1 && n < MAX_REFERRAL_REWARDS => format!(" {} down, {} to go.", WORDS[n as usize], WORDS[(MAX_REFERRAL_REWARDS - n) as usize].to_lowercase()),
        _ => String::new(),
    }
}

/// Did the sign-up that brought the count to `n` still earn the +7 days?
pub fn join_earned_bonus(n: Option<u32>) -> bool {
    matches!(n, Some(n) if n >= 1 && n <= MAX_REFERRAL_REWARDS)
}

// ── the trial beat (endingTrial.ts) ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct TrialFacts {
    /// From /auth/finalize; None = unknown. Only an explicit `false` means withheld.
    pub trial_granted: Option<bool>,
    pub referral_applied: Option<bool>,
    pub bonus_days: Option<u32>,
    pub referrer_name: Option<String>,
    /// The live subscription status (`trial`, `active`, …) and trial end (ms).
    pub subscription_status: Option<String>,
    pub trial_ends_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialBeat {
    /// `started` or `withheld`.
    pub kind: String,
    pub days: Option<u32>,
    pub title: String,
    pub sub: String,
    pub voucher: bool,
    pub bonus: bool,
}

const FREE_STAYS: &str = "When it ends, everything free stays free.";

pub fn link_owner(name: Option<&str>) -> String {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("{n}\u{2019}s link"),
        None => "your friend\u{2019}s link".into(),
    }
}

fn started(days: Option<u32>, why: &str, voucher: bool, bonus: bool) -> TrialBeat {
    TrialBeat {
        kind: "started".into(),
        days,
        title: match days {
            Some(d) if d > 0 => format!("Your {d}-day Pro trial has started."),
            _ => "Your Pro trial has started.".into(),
        },
        sub: format!("{why} {FREE_STAYS}"),
        voucher,
        bonus,
    }
}

/// The trial beat, or None when there is nothing honest to say about a trial.
pub fn decide_trial_beat(i: &TrialFacts, now_ms: i64) -> Option<TrialBeat> {
    let bonus_days = if i.referral_applied == Some(true) { i.bonus_days.unwrap_or(7) } else { 0 };
    let ref_bonus = bonus_days > 0;
    let who = link_owner(i.referrer_name.as_deref());
    let live_left = i.trial_ends_at_ms.map(|end| (end - now_ms) as f64 / DAY_MS as f64);
    match i.trial_granted {
        Some(false) => {
            if ref_bonus {
                return Some(started(Some(bonus_days), &format!("Started by {who}."), true, false));
            }
            Some(TrialBeat {
                kind: "withheld".into(),
                days: None,
                title: "Your free trial didn\u{2019}t start this time.".into(),
                sub: "Only a few trials can start from one network each day, and yours hit that limit. Everything free is still yours.".into(),
                voucher: false,
                bonus: false,
            })
        }
        Some(true) => {
            if !ref_bonus {
                return Some(started(Some(BASE_TRIAL_DAYS), "No card needed.", false, false));
            }
            if let Some(left) = live_left {
                if left < bonus_days as f64 + BASE_TRIAL_DAYS as f64 / 2.0 {
                    return Some(started(Some(bonus_days), &format!("Started by {who}."), true, false));
                }
            }
            Some(started(Some(BASE_TRIAL_DAYS + bonus_days), &format!("{BASE_TRIAL_DAYS} days, plus {bonus_days} from {who}."), false, true))
        }
        None => {
            if i.subscription_status.as_deref() == Some("trial") {
                let days = live_left.filter(|l| *l > 0.0).map(|l| (l.round() as u32).max(1));
                return Some(started(days, "No card needed.", false, false));
            }
            None
        }
    }
}

// ── storage presets (storageModel.ts) ───────────────────────────────────────────────────────

/// Per chat type (dm, group, server): (message window, file window).
pub type Retention = [(String, String); 3];
pub const LANES: [&str; 3] = ["dm", "group", "server"];

fn ret(v: [(&str, &str); 3]) -> Retention {
    v.map(|(m, f)| (m.to_owned(), f.to_owned()))
}

/// `rec` (desktop RECOMMENDED_RETENTION), `all`, `less`.
pub fn preset_retention(id: &str) -> Option<Retention> {
    Some(match id {
        "rec" => ret([("1y", "1mo"), ("6mo", "1wk"), ("6mo", "1wk")]),
        "all" => ret([("never", "never"), ("never", "never"), ("never", "never")]),
        "less" => ret([("3mo", "1wk"), ("1mo", "24h"), ("1wk", "24h")]),
        _ => return None,
    })
}

/// The preset a retention equals exactly, else `custom`.
pub fn detect_preset(r: &Retention) -> &'static str {
    for p in ["rec", "all", "less"] {
        if preset_retention(p).as_ref() == Some(r) {
            return p;
        }
    }
    "custom"
}

// ── the resume marker (onboardingProgress.ts) ───────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardingMarker {
    pub step: String,
    pub started_at: i64,
    pub trial_granted: Option<bool>,
    pub referral_applied: Option<bool>,
    pub bonus_days: Option<u32>,
    pub referral_code: Option<String>,
}

fn valid_step(s: &str) -> bool {
    ONBOARDING_STEPS.contains(&s) || s == "ending"
}

fn referral_code_shape(c: &str) -> bool {
    (6..=12).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
}

pub fn parse_marker(raw: &str) -> Option<OnboardingMarker> {
    let v: Value = serde_json::from_str(raw).ok()?;
    if v.get("v")?.as_i64()? != 1 {
        return None;
    }
    let step = v.get("step")?.as_str().filter(|s| valid_step(s))?.to_owned();
    Some(OnboardingMarker {
        step,
        started_at: v.get("startedAt").and_then(Value::as_i64).unwrap_or(0),
        trial_granted: v.get("trialGranted").and_then(Value::as_bool),
        referral_applied: v.get("referralApplied").and_then(Value::as_bool),
        bonus_days: v.get("bonusDays").and_then(Value::as_u64).map(|d| d.min(10_000) as u32),
        referral_code: v.get("referralCode").and_then(Value::as_str).filter(|c| referral_code_shape(c)).map(str::to_owned),
    })
}

pub fn marker_json(m: &OnboardingMarker) -> String {
    let mut o = json!({ "v": 1, "step": m.step, "startedAt": m.started_at });
    if let Some(b) = m.trial_granted { o["trialGranted"] = json!(b); }
    if let Some(b) = m.referral_applied { o["referralApplied"] = json!(b); }
    if let Some(d) = m.bonus_days { o["bonusDays"] = json!(d); }
    if let Some(c) = &m.referral_code { o["referralCode"] = json!(c); }
    o.to_string()
}

/// marker present → yes; server says `username_pending` → yes; otherwise no.
pub fn should_show_onboarding(marker: Option<&OnboardingMarker>, username_pending: Option<bool>) -> bool {
    marker.is_some() || username_pending == Some(true)
}

/// A marker wins; a server-only resume starts at storage when this device has not chosen its
/// retention yet, otherwise at profile (the one step that must be finished).
pub fn resume_step(marker: Option<&OnboardingMarker>, storage_done: bool) -> String {
    match marker {
        Some(m) => m.step.clone(),
        None if storage_done => "profile".into(),
        None => "storage".into(),
    }
}

/// The account still has signup's temporary `user_<10 hex>` name.
pub fn is_temp_username(name: &str) -> bool {
    name.strip_prefix("user_").is_some_and(|h| h.len() == 10 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

// ── first-week nudges (firstWeekNudges.ts) ──────────────────────────────────────────────────

pub const FIRST_WEEK_DAYS: i64 = 7;
pub const SESSION_GRACE_MS: i64 = 120_000;
pub const NUDGE_AUTO_HIDE_MS: i64 = 20_000;
pub const REPEAT_GAP_MS: i64 = 2 * DAY_MS;
pub const SELF_MESSAGE_AFTER_DAYS: i64 = 2;
pub const ACTIVE_INPUT_WINDOW_MS: i64 = 45_000;
pub const TYPING_QUIET_MS: i64 = 4_000;

/// Priority order. (Desktop also has `friends_in_voice`; not offered on the phone yet.)
pub const NUDGE_PRIORITY: [&str; 4] = ["friend_joined", "no_friends", "no_server", "self_message"];

fn max_shows(kind: &str) -> u32 {
    match kind {
        "friend_joined" => 5,
        _ => 2,
    }
}

fn is_event_kind(kind: &str) -> bool {
    kind == "friend_joined"
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KindRecord {
    pub shown: u32,
    pub last_shown_at: i64,
    pub retired: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NudgeState {
    /// Local calendar day (YYYY-MM-DD) a nudge was last shown.
    pub last_shown_day: Option<String>,
    pub kinds: std::collections::BTreeMap<String, KindRecord>,
    pub sent_message: bool,
}

pub fn parse_nudge_state(raw: Option<&str>) -> NudgeState {
    let mut out = NudgeState::default();
    let Some(v) = raw.and_then(|r| serde_json::from_str::<Value>(r).ok()) else { return out };
    out.sent_message = v.get("sentMessage").and_then(Value::as_bool).unwrap_or(false);
    out.last_shown_day = v.get("lastShownDay").and_then(Value::as_str).filter(|d| d.len() == 10).map(str::to_owned);
    if let Some(k) = v.get("kinds").and_then(Value::as_object) {
        for (name, r) in k {
            if !NUDGE_PRIORITY.contains(&name.as_str()) && name != "friends_in_voice" {
                continue;
            }
            out.kinds.insert(name.clone(), KindRecord {
                shown: r.get("shown").and_then(Value::as_u64).unwrap_or(0) as u32,
                last_shown_at: r.get("lastShownAt").and_then(Value::as_i64).unwrap_or(0),
                retired: r.get("retired").and_then(Value::as_bool).unwrap_or(false),
            });
        }
    }
    out
}

pub fn nudge_state_json(s: &NudgeState) -> String {
    let kinds: serde_json::Map<String, Value> = s.kinds.iter().map(|(k, r)| (k.clone(), json!({ "shown": r.shown, "lastShownAt": r.last_shown_at, "retired": r.retired }))).collect();
    json!({ "v": 1, "lastShownDay": s.last_shown_day, "kinds": kinds, "sentMessage": s.sent_message }).to_string()
}

#[derive(Debug, Clone)]
pub struct NudgeSnapshot {
    pub now: i64,
    /// The person's local calendar day (YYYY-MM-DD) — once-per-day is per their own clock.
    pub today: String,
    pub account_created_at: Option<i64>,
    pub off: bool,
    pub session_started_at: i64,
    pub shown_this_session: bool,
    /// App in the foreground and touched within ACTIVE_INPUT_WINDOW_MS.
    pub active: bool,
    pub typing: bool,
    pub dnd: bool,
    pub in_call: bool,
    /// A sheet / page / the setup is up.
    pub ui_busy: bool,
    pub friends_loaded: bool,
    pub friend_count: u32,
    pub servers_loaded: bool,
    pub server_count: u32,
    /// Oldest first.
    pub pending_friend_joined: Vec<String>,
    pub has_own_message: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nudge {
    pub kind: String,
    /// friend_joined: who.
    pub username: Option<String>,
    pub title: String,
    pub body: String,
    pub action: String,
}

pub fn within_first_week(created_at: Option<i64>, now: i64) -> bool {
    created_at.is_some_and(|c| {
        let age = now - c;
        age >= -5 * 60_000 && age < FIRST_WEEK_DAYS * DAY_MS
    })
}

/// Why nothing may be shown right now (None = free to show).
pub fn nudge_block_reason(s: &NudgeSnapshot, state: &NudgeState) -> Option<&'static str> {
    if s.off { return Some("off"); }
    if !s.active { return Some("not-active"); }
    if s.typing { return Some("typing"); }
    if s.in_call { return Some("in-call"); }
    if s.dnd { return Some("dnd"); }
    if s.ui_busy { return Some("ui-busy"); }
    if !within_first_week(s.account_created_at, s.now) { return Some("outside-first-week"); }
    if s.now - s.session_started_at < SESSION_GRACE_MS { return Some("session-grace"); }
    if s.shown_this_session { return Some("already-this-session"); }
    if state.last_shown_day.as_deref() == Some(s.today.as_str()) { return Some("already-today"); }
    None
}

fn kind_available(s: &NudgeSnapshot, state: &NudgeState, kind: &str) -> bool {
    let Some(r) = state.kinds.get(kind) else { return true };
    if r.retired || r.shown >= max_shows(kind) {
        return false;
    }
    !(!is_event_kind(kind) && r.last_shown_at > 0 && s.now - r.last_shown_at < REPEAT_GAP_MS)
}

/// Desktop copy (nudgeCopy).
pub fn nudge_copy(kind: &str, username: Option<&str>) -> (String, String, String) {
    let (t, b, a) = match kind {
        "friend_joined" => (format!("{} is here", username.unwrap_or("A friend")), "Say hi. It\u{2019}s encrypted from the first message.".to_owned(), "Say hi"),
        "no_friends" => ("Cipherline\u{2019}s better with your people".to_owned(), "Invite a friend. One link is all it takes.".to_owned(), "Copy invite link"),
        "no_server" => ("Peek at the Cipherline server".to_owned(), "Updates, questions and good company. Join if you like, or not.".to_owned(), "Take a look"),
        _ => ("Try it out".to_owned(), "Message yourself to see how it feels. Nobody else needed.".to_owned(), "Message yourself"),
    };
    (t, b, a.to_owned())
}

/// The nudge to show now, if any.
pub fn evaluate_nudge(s: &NudgeSnapshot, state: &NudgeState) -> Option<Nudge> {
    if nudge_block_reason(s, state).is_some() {
        return None;
    }
    let age_days = s.account_created_at.map(|c| ((s.now - c) / DAY_MS).max(0)).unwrap_or(0);
    for kind in NUDGE_PRIORITY {
        if !kind_available(s, state, kind) {
            continue;
        }
        let hit = match kind {
            "friend_joined" => s.pending_friend_joined.first().cloned().map(Some),
            "no_friends" => (s.friends_loaded && s.friend_count == 0).then_some(None),
            "no_server" => (s.servers_loaded && s.server_count == 0).then_some(None),
            _ => (age_days >= SELF_MESSAGE_AFTER_DAYS && !state.sent_message && !s.has_own_message).then_some(None),
        };
        if let Some(username) = hit {
            let (title, body, action) = nudge_copy(kind, username.as_deref());
            return Some(Nudge { kind: kind.into(), username, title, body, action });
        }
    }
    None
}

pub fn record_shown(state: &mut NudgeState, kind: &str, now: i64, today: &str) {
    state.last_shown_day = Some(today.to_owned());
    let r = state.kinds.entry(kind.to_owned()).or_default();
    r.shown += 1;
    r.last_shown_at = now;
}

/// Acted on or dismissed: stop offering it (event kinds may fire again for the next friend).
pub fn record_retired(state: &mut NudgeState, kind: &str) {
    if is_event_kind(kind) {
        return;
    }
    state.kinds.entry(kind.to_owned()).or_default().retired = true;
}

// ── the engine side (device-local settings) ─────────────────────────────────────────────────

fn pending_key(kind: AttributionKind) -> &'static str {
    match kind {
        AttributionKind::Ref => "attr.pending_ref_v1",
        AttributionKind::Invite => "attr.pending_invite_v1",
    }
}

const CLIPBOARD_CHECKED: &str = "attr.clipboard_checked_v1";

/// What `/auth/me` says that the setup needs.
#[derive(Debug, Clone, Default)]
pub struct OnboardingMe {
    pub username: String,
    pub discriminator: Option<u32>,
    pub username_pending: Option<bool>,
    pub created_at_ms: Option<i64>,
    pub avatar_url: Option<String>,
    pub banner_url: Option<String>,
    pub bio: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct MyReferral {
    pub code: String,
    pub url: String,
    pub count: u32,
    pub max_referrals: u32,
    pub days_per_referral: u32,
    /// Latest sign-ups with the link: `Name#1234`.
    pub recent: Vec<String>,
}

fn tag(username: &str, d: Option<u64>) -> String {
    match d {
        Some(d) => format!("{username}#{:04}", d.min(9999)),
        None => username.to_owned(),
    }
}

impl Engine {
    /// A carried code that is still fresh (expired / malformed ones are dropped).
    pub fn pending_attribution(&self, kind: AttributionKind, now: i64) -> Option<String> {
        let key = pending_key(kind);
        let raw = self.setting(key)?;
        let parsed: Option<String> = serde_json::from_str::<Value>(&raw).ok().and_then(|v| {
            let at = v.get("at").and_then(Value::as_i64).unwrap_or(0);
            let code = v.get("code").and_then(Value::as_str)?;
            let code = match kind {
                AttributionKind::Ref => normalize_referral_code(code),
                AttributionKind::Invite => normalize_invite_code(code),
            }?;
            (now - at <= PENDING_TTL_MS && at <= now + 60_000).then_some(code)
        });
        if parsed.is_none() {
            let _ = self.set_setting(key, None);
        }
        parsed
    }

    /// Carry a code until it is used. False (nothing stored) when it is malformed.
    pub fn set_pending_attribution(&self, kind: AttributionKind, code: &str, now: i64) -> bool {
        let c = match kind {
            AttributionKind::Ref => normalize_referral_code(code),
            AttributionKind::Invite => normalize_invite_code(code),
        };
        let Some(c) = c else { return false };
        self.set_setting(pending_key(kind), Some(&json!({ "code": c, "at": now }).to_string())).is_ok()
    }

    pub fn clear_pending_attribution(&self, kind: AttributionKind) {
        let _ = self.set_setting(pending_key(kind), None);
    }

    /// The first-launch clipboard offer may look ONCE per install: true the first time (and
    /// records it), false afterwards.
    pub fn take_clipboard_check(&self) -> bool {
        if self.setting(CLIPBOARD_CHECKED).is_some() {
            return false;
        }
        let _ = self.set_setting(CLIPBOARD_CHECKED, Some("1"));
        true
    }

    // ── marker ──
    fn marker_key(uid: &str) -> String { format!("onboarding.r6.{uid}") }

    pub fn onboarding_marker(&self) -> Option<OnboardingMarker> {
        let uid = self.user_id()?;
        self.setting(&Self::marker_key(&uid)).and_then(|r| parse_marker(&r))
    }

    /// Record the step to resume at (creates the marker for a server-only resume).
    pub fn set_onboarding_step(&self, step: &str, now: i64) {
        let Some(uid) = self.user_id() else { return };
        if !valid_step(step) {
            return;
        }
        let mut m = self.onboarding_marker().unwrap_or(OnboardingMarker { step: step.into(), started_at: now, trial_granted: None, referral_applied: None, bonus_days: None, referral_code: None });
        m.step = step.into();
        let _ = self.set_setting(&Self::marker_key(&uid), Some(&marker_json(&m)));
    }

    /// The setup is over (the ending played or was skipped): forget the marker.
    pub fn finish_onboarding(&self) {
        if let Some(uid) = self.user_id() {
            let _ = self.set_setting(&Self::marker_key(&uid), None);
        }
    }

    /// Has this device chosen its retention (the storage step, or Settings → Storage)?
    pub fn storage_choice_made(&self) -> bool {
        self.setting("onboarding.storage_done").is_some() || self.setting("storage.dm_message_retention").is_some()
    }

    /// The storage step's Continue: write all six per-type windows.
    pub fn apply_storage_choice(&self, r: &Retention) -> Result<()> {
        for (lane, (m, f)) in LANES.iter().zip(r.iter()) {
            self.set_retention_default(lane, false, Some(m))?;
            self.set_retention_default(lane, true, Some(f))?;
        }
        self.set_setting("onboarding.storage_done", Some("1"))
    }

    pub fn current_storage_choice(&self) -> Retention {
        LANES.map(|l| (self.retention_default(l, false), self.retention_default(l, true)))
    }

    /// Signup just created this account (called by `sign_up_finish`).
    pub(crate) fn begin_onboarding(&self, uid: &str, done: &crate::signup::SignUpDone, referral_code: Option<&str>, referrer: Option<(&str, Option<u32>)>, now: i64) {
        let m = OnboardingMarker {
            step: "storage".into(),
            started_at: now,
            trial_granted: Some(done.trial_granted),
            referral_applied: Some(done.referral_applied),
            bonus_days: Some(done.bonus_days),
            referral_code: referral_code.filter(|_| done.referral_applied).map(str::to_owned),
        };
        let _ = self.set_setting(&Self::marker_key(uid), Some(&marker_json(&m)));
        // The "Finish setting up" checklist is for freshly-onboarded accounts.
        let _ = self.set_setting(&format!("onboarding.onboarded.{uid}"), Some("1"));
        // Desktop deviceStorageSetup rule 2: signup's wizard asks the storage question (the first
        // onboarding step), so the device prompt must not ask it again (usertest3: a new account got
        // "Set up storage on this device" and then the onboarding Storage step).
        self.mark_device_setup_done("signup");
        // The referral code has been used — one-shot. A pending SERVER invite stays until answered.
        self.clear_pending_attribution(AttributionKind::Ref);
        if done.referral_applied {
            if let Some((name, d)) = referrer {
                let _ = self.set_setting(&format!("onboarding.referrer.{uid}"), Some(&json!({ "username": name, "discriminator": d }).to_string()));
            }
        }
    }

    // ── referrer (post-signup friend-request offer) ──
    pub fn referrer(&self) -> Option<(String, Option<u32>)> {
        let uid = self.user_id()?;
        let v: Value = serde_json::from_str(&self.setting(&format!("onboarding.referrer.{uid}"))?).ok()?;
        let name = v.get("username").and_then(Value::as_str).filter(|n| !n.is_empty())?.to_owned();
        Some((name, v.get("discriminator").and_then(Value::as_u64).map(|d| d as u32)))
    }

    pub fn clear_referrer(&self) {
        if let Some(uid) = self.user_id() {
            let _ = self.set_setting(&format!("onboarding.referrer.{uid}"), None);
        }
    }

    // ── checklist ──
    pub fn checklist_visible(&self) -> bool {
        let Some(uid) = self.user_id() else { return false };
        self.setting(&format!("onboarding.onboarded.{uid}")).as_deref() == Some("1") && self.setting(&format!("onboarding.checklist_dismissed.{uid}")).is_none()
    }

    pub fn dismiss_checklist(&self) {
        if let Some(uid) = self.user_id() {
            let _ = self.set_setting(&format!("onboarding.checklist_dismissed.{uid}"), Some("1"));
        }
    }

    // ── nudges ──
    fn nudge_key(uid: &str) -> String { format!("nudges.state.{uid}") }

    pub fn nudge_state(&self) -> NudgeState {
        let uid = self.user_id().unwrap_or_default();
        parse_nudge_state(self.setting(&Self::nudge_key(&uid)).as_deref())
    }

    pub fn save_nudge_state(&self, s: &NudgeState) {
        if let Some(uid) = self.user_id() {
            let _ = self.set_setting(&Self::nudge_key(&uid), Some(&nudge_state_json(s)));
        }
    }

    /// "Getting-started tips" (Settings → Notifications) — on unless turned off.
    pub fn nudges_off(&self) -> bool {
        self.setting("notif.tips").as_deref() == Some("false")
    }

    // ── network ──
    /// `/auth/me`, the fields the setup reads.
    pub async fn onboarding_me(&self) -> Result<OnboardingMe> {
        let v: Value = self.api_raw(cl_net::reqwest::Method::GET, "/auth/me", None).await?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned);
        Ok(OnboardingMe {
            username: s("username").unwrap_or_default(),
            discriminator: v.get("discriminator").and_then(Value::as_u64).map(|d| d as u32),
            username_pending: v.get("username_pending").and_then(Value::as_bool),
            created_at_ms: s("created_at").and_then(|c| cl_crypto::time::parse_iso_ms(&c)),
            avatar_url: s("avatar_url"),
            banner_url: s("banner_url"),
            bio: s("bio"),
        })
    }

    /// `GET /billing/referral` — None when the account has no code yet or the call fails.
    pub async fn my_referral(&self) -> Option<MyReferral> {
        let v: Value = self.api_raw(cl_net::reqwest::Method::GET, "/billing/referral", None).await.ok()?;
        let code = normalize_referral_code(v.get("referral_code").and_then(Value::as_str)?)?;
        let recent = v.get("recent_referrals").and_then(Value::as_array).map(|a| {
            a.iter().filter_map(|r| r.get("username").and_then(Value::as_str).map(|u| tag(u, r.get("discriminator").and_then(Value::as_u64)))).collect()
        }).unwrap_or_default();
        let n = |k: &str, d: u32| v.get(k).and_then(Value::as_u64).map(|x| x as u32).unwrap_or(d);
        Some(MyReferral {
            url: referral_link_for(&code),
            code,
            count: n("referrals_count", 0),
            max_referrals: n("max_referrals", MAX_REFERRAL_REWARDS),
            days_per_referral: n("days_per_referral", 7),
            recent,
        })
    }

    /// The official server's invite code: `GET /config`, falling back to the shared constant.
    pub async fn official_server_invite(&self) -> String {
        let v = self.api_raw(cl_net::reqwest::Method::GET, "/config", None).await.ok();
        v.and_then(|v| v.pointer("/official_server/invite_code").and_then(Value::as_str).and_then(normalize_invite_code))
            .unwrap_or_else(|| OFFICIAL_SERVER_INVITE_CODE.to_owned())
    }

    /// `referral:redeemed` — someone finished signup with this account's link.
    pub(crate) fn on_onboarding_event(&self, name: &str, data: &Value) -> bool {
        if name != "referral:redeemed" {
            return false;
        }
        if let Some(u) = data.get("username").and_then(Value::as_str).filter(|u| !u.is_empty()) {
            let d = data.get("discriminator").and_then(Value::as_u64).map(|d| d.min(9999) as u32);
            self.emit(EngineEvent::ReferralRedeemed { username: u.to_owned(), discriminator: d });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn referral_and_invite_codes_normalise() {
        assert_eq!(normalize_referral_code(" 7c41e9a2 ").as_deref(), Some("7C41E9A2"));
        assert_eq!(normalize_referral_code("7C41E9A"), None);
        assert_eq!(normalize_referral_code("7C41E9AZ"), None);
        assert_eq!(normalize_invite_code("Kk3Qm9ZEE_U").as_deref(), Some("Kk3Qm9ZEE_U"));
        assert_eq!(normalize_invite_code("abc"), None);
        assert_eq!(normalize_invite_code("a b c d"), None);
    }

    #[test]
    fn attribution_input_parses_like_desktop() {
        let r = |k, c: &str| Some(Attribution { kind: k, code: c.into() });
        assert_eq!(parse_attribution("7c41e9a2"), r(AttributionKind::Ref, "7C41E9A2"));
        assert_eq!(parse_attribution("cipherline://ref/7c41e9a2"), r(AttributionKind::Ref, "7C41E9A2"));
        assert_eq!(parse_attribution("https://cipherline.chat/ref/7C41E9A2/"), r(AttributionKind::Ref, "7C41E9A2"));
        assert_eq!(parse_attribution("HTTPS://WWW.Cipherline.chat/REF/7C41E9A2?utm=x"), r(AttributionKind::Ref, "7C41E9A2"));
        assert_eq!(parse_attribution("https://cipherline.chat/invite/Kk3Qm9ZEE_U#x"), r(AttributionKind::Invite, "Kk3Qm9ZEE_U"));
        assert_eq!(parse_attribution("cipherline://invite/Kk3Qm9ZEE_U"), r(AttributionKind::Invite, "Kk3Qm9ZEE_U"));
        // A bare invite code is never guessed; foreign hosts and junk are refused.
        assert_eq!(parse_attribution("Kk3Qm9ZEE_U"), None);
        assert_eq!(parse_attribution("https://evil.example/ref/7C41E9A2"), None);
        assert_eq!(parse_attribution("https://cipherline.chat.evil.com/ref/7C41E9A2"), None);
        assert_eq!(parse_attribution("https://cipherline.chat/ref/7C41E9A2/extra"), None);
        assert_eq!(parse_attribution("https://cipherline.chat/ref/nothex12"), None);
        assert_eq!(parse_attribution("https://cipherline.chat/servers/abc"), None);
        assert_eq!(parse_attribution(""), None);
        assert_eq!(parse_attribution(&"x".repeat(301)), None);
    }

    /// Deep-link lane: a link that arrives by intent is untrusted input. Host tricks, odd charsets and
    /// over-long codes must never produce a code (and so never an invite lookup or a stored attribution).
    #[test]
    fn hostile_deep_links_yield_nothing() {
        for bad in [
            "https://cipherline.chat@evil.example/invite/abcd1234",
            "https://cipherline.chat:8443/invite/abcd1234",
            "https://cipherline.chat\\@evil.example/invite/abcd1234",
            "https://cipherline.chat/invite/abc%2Fdef1",
            "https://cipherline.chat/invite/abcd 1234",
            "https://cipherline.chat/invite/abcd\n1234",
            "https://cipherline.chat/invite/../ref/7C41E9A2",
            "https://cipherline.chat//invite/abcd1234",
            "https://cipherline.chat/invite/\u{202e}abcd1234",
            "https://cipherline.chat/invite/abc",
            "javascript:alert(1)//cipherline.chat/invite/abcd1234",
            "file:///sdcard/cipherline.chat/invite/abcd1234",
            "cipherline://evil/invite/abcd1234",
            "cipherline://invite",
            "cipherline://ref/",
        ] {
            assert_eq!(parse_attribution(bad), None, "{bad:?}");
        }
        // 64 is the ceiling for an invite code; 65 is refused. A query string after a good code is ignored, never followed.
        let ok = format!("https://cipherline.chat/invite/{}", "a".repeat(64));
        assert_eq!(parse_attribution(&ok).map(|a| a.code.len()), Some(64));
        assert_eq!(parse_attribution(&format!("https://cipherline.chat/invite/{}", "a".repeat(65))), None);
        assert_eq!(parse_attribution("https://cipherline.chat/invite/abcd1234?next=https://evil.example").map(|a| a.code), Some("abcd1234".into()));
    }

    #[test]
    fn invite_text_helpers() {
        assert_eq!(split_referral_link("https://cipherline.chat/ref/7C41E9A2"), ("cipherline.chat/ref/".into(), "7C41E9A2".into()));
        assert_eq!(join_tally(Some(1)), " One down, four to go.");
        assert_eq!(join_tally(Some(4)), " Four down, one to go.");
        assert_eq!(join_tally(Some(5)), "");
        assert_eq!(join_tally(None), "");
        assert!(join_earned_bonus(Some(5)));
        assert!(!join_earned_bonus(Some(6)));
        assert!(!join_earned_bonus(None));
    }

    #[test]
    fn trial_beat_is_honest() {
        let now = 1_000 * DAY_MS;
        let base = TrialFacts::default();
        // Unknown and no live trial: say nothing.
        assert_eq!(decide_trial_beat(&base, now), None);
        // Granted, no referral.
        let b = decide_trial_beat(&TrialFacts { trial_granted: Some(true), referral_applied: Some(false), bonus_days: Some(0), ..base.clone() }, now).unwrap();
        assert_eq!(b.title, "Your 7-day Pro trial has started.");
        assert!(b.sub.starts_with("No card needed."));
        // Granted + referral, ~14 days left: 14 days, bonus.
        let b = decide_trial_beat(&TrialFacts { trial_granted: Some(true), referral_applied: Some(true), bonus_days: Some(7), referrer_name: Some("sam".into()), trial_ends_at_ms: Some(now + 14 * DAY_MS), ..base.clone() }, now).unwrap();
        assert_eq!(b.days, Some(14));
        assert!(b.bonus && !b.voucher);
        assert_eq!(b.sub, "7 days, plus 7 from sam\u{2019}s link. When it ends, everything free stays free.");
        // Granted (voucher) + referral, ~7 days left: started by the link.
        let b = decide_trial_beat(&TrialFacts { trial_granted: Some(true), referral_applied: Some(true), bonus_days: Some(7), referrer_name: Some("sam".into()), trial_ends_at_ms: Some(now + 7 * DAY_MS), ..base.clone() }, now).unwrap();
        assert!(b.voucher);
        assert_eq!(b.days, Some(7));
        // Withheld, no referral.
        let b = decide_trial_beat(&TrialFacts { trial_granted: Some(false), ..base.clone() }, now).unwrap();
        assert_eq!(b.kind, "withheld");
        // Withheld + referral: the voucher.
        let b = decide_trial_beat(&TrialFacts { trial_granted: Some(false), referral_applied: Some(true), bonus_days: Some(7), ..base.clone() }, now).unwrap();
        assert_eq!(b.sub, "Started by your friend\u{2019}s link. When it ends, everything free stays free.");
        // Unknown but a live trial: its days.
        let b = decide_trial_beat(&TrialFacts { subscription_status: Some("trial".into()), trial_ends_at_ms: Some(now + 3 * DAY_MS + 1000), ..base.clone() }, now).unwrap();
        assert_eq!(b.days, Some(3));
    }

    #[test]
    fn presets_round_trip() {
        for p in ["rec", "all", "less"] {
            assert_eq!(detect_preset(&preset_retention(p).unwrap()), p);
        }
        let mut r = preset_retention("rec").unwrap();
        r[0].1 = "24h".into();
        assert_eq!(detect_preset(&r), "custom");
        // Every preset window is a real choice.
        for p in ["rec", "all", "less"] {
            for (m, f) in preset_retention(p).unwrap() {
                assert!(crate::retention::MESSAGE_CHOICES.contains(&m.as_str()));
                assert!(crate::retention::ATTACHMENT_CHOICES.contains(&f.as_str()));
            }
        }
    }

    #[test]
    fn marker_parses_and_decides() {
        let m = OnboardingMarker { step: "privacy".into(), started_at: 5, trial_granted: Some(true), referral_applied: Some(false), bonus_days: Some(0), referral_code: Some("7C41E9A2".into()) };
        assert_eq!(parse_marker(&marker_json(&m)), Some(m.clone()));
        assert_eq!(parse_marker(r#"{"v":2,"step":"storage"}"#), None);
        assert_eq!(parse_marker(r#"{"v":1,"step":"nope"}"#), None);
        assert_eq!(parse_marker("garbage"), None);
        assert_eq!(parse_marker(r#"{"v":1,"step":"ending","referralCode":"zz"}"#).unwrap().referral_code, None);
        assert!(should_show_onboarding(Some(&m), None));
        assert!(should_show_onboarding(None, Some(true)));
        assert!(!should_show_onboarding(None, None));
        assert!(!should_show_onboarding(None, Some(false)));
        assert_eq!(resume_step(Some(&m), false), "privacy");
        assert_eq!(resume_step(None, true), "profile");
        assert_eq!(resume_step(None, false), "storage");
        assert!(is_temp_username("user_0123456789"));
        assert!(!is_temp_username("user_01234567"));
        assert!(!is_temp_username("samuel"));
    }

    fn snap(now: i64) -> NudgeSnapshot {
        NudgeSnapshot {
            now,
            today: "2026-11-14".into(),
            account_created_at: Some(now - DAY_MS),
            off: false,
            session_started_at: now - 10 * 60_000,
            shown_this_session: false,
            active: true,
            typing: false,
            dnd: false,
            in_call: false,
            ui_busy: false,
            friends_loaded: true,
            friend_count: 0,
            servers_loaded: true,
            server_count: 0,
            pending_friend_joined: vec![],
            has_own_message: false,
        }
    }

    #[test]
    fn nudges_gate_and_prioritise() {
        let now = 10_000 * DAY_MS;
        let mut st = NudgeState::default();
        let s = snap(now);
        assert_eq!(evaluate_nudge(&s, &st).unwrap().kind, "no_friends");
        // A friend who just joined comes first.
        let mut s2 = s.clone();
        s2.pending_friend_joined = vec!["sam".into()];
        let n = evaluate_nudge(&s2, &st).unwrap();
        assert_eq!((n.kind.as_str(), n.title.as_str()), ("friend_joined", "sam is here"));
        // Gates.
        for (f, why) in [
            (Box::new(|s: &mut NudgeSnapshot| s.off = true) as Box<dyn Fn(&mut NudgeSnapshot)>, "off"),
            (Box::new(|s: &mut NudgeSnapshot| s.active = false), "not-active"),
            (Box::new(|s: &mut NudgeSnapshot| s.in_call = true), "in-call"),
            (Box::new(|s: &mut NudgeSnapshot| s.dnd = true), "dnd"),
            (Box::new(|s: &mut NudgeSnapshot| s.account_created_at = Some(now - 8 * DAY_MS)), "outside-first-week"),
            (Box::new(|s: &mut NudgeSnapshot| s.session_started_at = now - 1000), "session-grace"),
            (Box::new(|s: &mut NudgeSnapshot| s.shown_this_session = true), "already-this-session"),
        ] {
            let mut x = s.clone();
            f(&mut x);
            assert_eq!(nudge_block_reason(&x, &st), Some(why));
            assert_eq!(evaluate_nudge(&x, &st), None);
        }
        // Once per day; then the 2-day gap; then retired.
        record_shown(&mut st, "no_friends", now, "2026-11-14");
        assert_eq!(nudge_block_reason(&s, &st), Some("already-today"));
        let mut tomorrow = s.clone();
        tomorrow.today = "2026-11-15".into();
        tomorrow.now = now + DAY_MS;
        assert_eq!(evaluate_nudge(&tomorrow, &st).unwrap().kind, "no_server");
        record_retired(&mut st, "no_server");
        tomorrow.account_created_at = Some(tomorrow.now - DAY_MS);
        assert_eq!(evaluate_nudge(&tomorrow, &st), None, "self_message needs a 2-day-old account");
        tomorrow.account_created_at = Some(tomorrow.now - 3 * DAY_MS);
        assert_eq!(evaluate_nudge(&tomorrow, &st).unwrap().kind, "self_message");
        // Round trip.
        assert_eq!(parse_nudge_state(Some(&nudge_state_json(&st))), st);
        assert_eq!(parse_nudge_state(Some("junk")), NudgeState::default());
    }
}
