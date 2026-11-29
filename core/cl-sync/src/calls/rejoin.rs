//! Crash-recovery "Rejoin call?" — the persisted descriptor and its pure policy, ported from
//! desktop `utils/callRejoinPolicy.ts` + `callRejoinStore.ts`.
//!
//! What is remembered, and why it is safe: the call's identity (session id, kind, where it
//! lives) and, for DM / group calls ONLY, the call's E2EE key — a DM call key arrives once
//! inside a `call_key` message the server then deletes, and the starting device never receives
//! its own key back, so after a process kill there is no other way back in (the key gate refuses
//! to connect keyless on purpose). Calls-channel calls derive their key from the channel's
//! Sender Key and NEVER persist one. NEVER a LiveKit token: rejoining mints a fresh one.
//!
//! Lifetime: rewritten every [`HEARTBEAT_MS`] while a call is live, deleted the moment the call
//! ends by any path, ignored (and deleted) once older than [`MAX_DESCRIPTOR_AGE_MS`]. It lives in
//! the SQLCipher database (`meta`), i.e. encrypted at rest like every other persisted secret.
use serde::{Deserialize, Serialize};

use cl_store::repo;

use crate::engine::Engine;

pub const DESCRIPTOR_VERSION: u32 = 1;
pub const HEARTBEAT_MS: i64 = 30_000;
pub const MAX_DESCRIPTOR_AGE_MS: i64 = 150_000;
pub const MAX_CLOCK_SKEW_MS: i64 = 60_000;
pub const STATUS_GRACE_MS: i64 = 30_000;
pub const STATUS_RETRY_MS: i64 = 3_000;
const MAX_ID_LEN: usize = 128;
const MAX_TITLE_LEN: usize = 120;
const MAX_KEY_LEN: usize = 256;
const META_KEY: &str = "call_rejoin";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejoinDescriptor {
    pub v: u32,
    /// `dm` | `voice` | `huddle`
    pub kind: String,
    /// `call_sessions.id` — the same id for all three kinds.
    pub session_id: String,
    pub conversation_id: Option<String>,
    /// voice: the voice channel id. huddle: the huddle channel id.
    pub channel_id: Option<String>,
    pub title: String,
    /// DM / group only.
    pub call_key_b64: Option<String>,
    pub started_at_ms: i64,
    pub last_seen_ms: i64,
}

fn bounded(s: &Option<String>, max: usize) -> bool {
    s.as_deref().is_some_and(|s| !s.is_empty() && s.chars().count() <= max)
}

/// Strictly parse a stored descriptor: anything that is not exactly a well-formed, current-version
/// record degrades to "no offer", never to a half-valid call being joined.
pub fn parse_descriptor(raw: Option<&str>) -> Option<RejoinDescriptor> {
    let mut d: RejoinDescriptor = serde_json::from_str(raw?).ok()?;
    if d.v != DESCRIPTOR_VERSION || d.session_id.is_empty() || d.session_id.chars().count() > MAX_ID_LEN {
        return None;
    }
    d.title = d.title.chars().take(MAX_TITLE_LEN).collect();
    match d.kind.as_str() {
        "dm" => (bounded(&d.conversation_id, MAX_ID_LEN) && bounded(&d.call_key_b64, MAX_KEY_LEN)).then_some(d),
        "voice" | "huddle" => (d.call_key_b64.is_none() && bounded(&d.channel_id, MAX_ID_LEN)).then_some(d),
        _ => None,
    }
}

pub fn is_fresh(d: &RejoinDescriptor, now_ms: i64) -> bool {
    let age = now_ms - d.last_seen_ms;
    (-MAX_CLOCK_SKEW_MS..=MAX_DESCRIPTOR_AGE_MS).contains(&age)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejoinDecision {
    Offer,
    Discard,
    Retry,
}

/// Only an explicit answer decides; an inconclusive one (`None`) retries until the grace is spent
/// and then discards (an offer we cannot confirm is worse than none).
pub fn decide_offer(active: Option<bool>, elapsed_ms: i64) -> RejoinDecision {
    match active {
        Some(true) => RejoinDecision::Offer,
        Some(false) => RejoinDecision::Discard,
        None if elapsed_ms < STATUS_GRACE_MS => RejoinDecision::Retry,
        None => RejoinDecision::Discard,
    }
}

/// Copy for the prompt (desktop `describeRejoinTarget`).
pub fn describe_target(kind: &str, title: &str) -> String {
    let t = title.trim();
    match (kind, t.is_empty()) {
        ("dm", false) => format!("a call with {t}"),
        ("dm", true) => "a call".into(),
        ("voice", false) => format!("the voice channel {t}"),
        ("voice", true) => "a voice channel".into(),
        ("huddle", false) => format!("the call in {t}"),
        _ => "a call".into(),
    }
}

impl Engine {
    /// Persist the live call (the UI calls this on connect and every [`HEARTBEAT_MS`]). A DM / group
    /// record without its key, or a channel record carrying one, is refused.
    pub fn rejoin_save(&self, mut d: RejoinDescriptor, now_ms: i64) -> bool {
        d.v = DESCRIPTOR_VERSION;
        d.last_seen_ms = now_ms;
        if d.started_at_ms <= 0 {
            d.started_at_ms = now_ms;
        }
        let Ok(raw) = serde_json::to_string(&d) else { return false };
        if parse_descriptor(Some(&raw)).is_none() {
            return false;
        }
        self.with_store(|s| repo::meta_set(s.conn(), META_KEY, &raw)).is_ok()
    }

    /// The stored descriptor if it is still fresh; a stale or corrupt one is deleted.
    pub fn rejoin_load(&self, now_ms: i64) -> Option<RejoinDescriptor> {
        let raw = self.with_read(|s| repo::meta_get(s.conn(), META_KEY)).ok().flatten();
        let d = parse_descriptor(raw.as_deref());
        match d {
            Some(d) if is_fresh(&d, now_ms) => Some(d),
            _ => {
                if raw.is_some() {
                    self.rejoin_clear();
                }
                None
            }
        }
    }

    pub fn rejoin_clear(&self) {
        let _ = self.with_store(|s| repo::meta_delete(s.conn(), META_KEY));
    }

    /// Put the persisted DM call key back in the key store so the key gate lets the rejoin connect.
    /// Adopted (not generated): any key a member shares for the call replaces it.
    pub fn rejoin_adopt_key(&self, conversation_id: &str, call_id: &str, key_b64: &str) -> bool {
        let Some(me) = self.user_id() else { return false };
        let ok = {
            let mut st = self.calls.lock().unwrap();
            let r = st.keys.record_local(conversation_id, call_id, key_b64, &me, false, None, cl_net::api::now_ms());
            matches!(r, super::key_store::CallKeyDecision::Stored | super::key_store::CallKeyDecision::Duplicate | super::key_store::CallKeyDecision::RefusedHeld)
        };
        self.call_key_notify.notify_waiters();
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dm() -> RejoinDescriptor {
        RejoinDescriptor { v: 1, kind: "dm".into(), session_id: "s1".into(), conversation_id: Some("c1".into()), channel_id: None, title: "Alice".into(), call_key_b64: Some("a2V5".into()), started_at_ms: 1, last_seen_ms: 1_000 }
    }
    fn huddle() -> RejoinDescriptor {
        RejoinDescriptor { kind: "huddle".into(), conversation_id: None, channel_id: Some("h1".into()), call_key_b64: None, ..dm() }
    }
    fn json(d: &RejoinDescriptor) -> String { serde_json::to_string(d).unwrap() }

    #[test]
    fn parses_good_records() {
        assert_eq!(parse_descriptor(Some(&json(&dm()))), Some(dm()));
        assert_eq!(parse_descriptor(Some(&json(&huddle()))), Some(huddle()));
    }
    #[test]
    fn rejects_malformed() {
        assert!(parse_descriptor(None).is_none());
        assert!(parse_descriptor(Some("nope")).is_none());
        assert!(parse_descriptor(Some(&json(&RejoinDescriptor { v: 2, ..dm() }))).is_none());
        assert!(parse_descriptor(Some(&json(&RejoinDescriptor { kind: "x".into(), ..dm() }))).is_none());
        // a DM without its key is useless; a channel call must never carry one
        assert!(parse_descriptor(Some(&json(&RejoinDescriptor { call_key_b64: None, ..dm() }))).is_none());
        assert!(parse_descriptor(Some(&json(&RejoinDescriptor { call_key_b64: Some("a2V5".into()), ..huddle() }))).is_none());
        assert!(parse_descriptor(Some(&json(&RejoinDescriptor { session_id: String::new(), ..dm() }))).is_none());
        assert!(parse_descriptor(Some(&json(&RejoinDescriptor { channel_id: None, ..huddle() }))).is_none());
    }
    #[test]
    fn title_is_clamped() {
        let d = RejoinDescriptor { title: "x".repeat(500), ..dm() };
        assert_eq!(parse_descriptor(Some(&json(&d))).unwrap().title.chars().count(), 120);
    }
    #[test]
    fn freshness_window() {
        let d = dm(); // last_seen 1000
        assert!(is_fresh(&d, 1_000 + 150_000));
        assert!(!is_fresh(&d, 1_000 + 150_001));
        assert!(is_fresh(&d, 1_000 - 60_000));
        assert!(!is_fresh(&d, 1_000 - 60_001));
    }
    #[test]
    fn offer_decision() {
        assert_eq!(decide_offer(Some(true), 0), RejoinDecision::Offer);
        assert_eq!(decide_offer(Some(false), 0), RejoinDecision::Discard);
        assert_eq!(decide_offer(None, 29_999), RejoinDecision::Retry);
        assert_eq!(decide_offer(None, 30_000), RejoinDecision::Discard);
    }
    #[test]
    fn copy() {
        assert_eq!(describe_target("dm", " Alice "), "a call with Alice");
        assert_eq!(describe_target("dm", ""), "a call");
        assert_eq!(describe_target("voice", "Lounge"), "the voice channel Lounge");
        assert_eq!(describe_target("voice", ""), "a voice channel");
        assert_eq!(describe_target("huddle", "Standup"), "the call in Standup");
        assert_eq!(describe_target("huddle", ""), "a call");
    }
}
