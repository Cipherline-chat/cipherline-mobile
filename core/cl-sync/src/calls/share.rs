//! Call-key sharing decisions — a port of desktop `utils/callKeyShare.ts`.
//!
//! Protocol: a device that joins a DM / group call WITHOUT the call's media key sends a
//! `call_key_request`; any participant that is connected to the call and holds an accepted key
//! answers with an ordinary `call_key` (same key, current epoch, `key_id: "share"`) addressed
//! only to the requester's own devices. Everything here is pure; the I/O half is `flow.rs`.

use serde_json::{json, Value};

use super::key_store::CALL_KEY_ROTATION_MS;

pub const CALL_KEY_REQUEST_FIRST_DELAY_MS: i64 = 1_000;
pub const CALL_KEY_REQUEST_RETRY_MS: i64 = 4_000;
pub const CALL_KEY_REQUEST_MAX_SENDS: u32 = 5;
/// A "my room cannot decrypt a remote participant" re-request is sent at most this often.
pub const CALL_KEY_DECRYPT_REQUEST_MIN_GAP_MS: i64 = 10_000;
/// A holder answers the same requester device at most once per window.
pub const CALL_KEY_RESPONSE_WINDOW_MS: i64 = 10_000;
pub const CALL_KEY_RESPONSE_JITTER_MAX_MS: i64 = 1_500;
/// A joiner is considered "alone and keyless" only after the whole request schedule has run out.
pub const CALL_KEY_SOLO_MINT_AFTER_MS: i64 =
    CALL_KEY_REQUEST_FIRST_DELAY_MS + (CALL_KEY_REQUEST_MAX_SENDS as i64 - 1) * CALL_KEY_REQUEST_RETRY_MS + CALL_KEY_REQUEST_RETRY_MS;
/// A non-initiator rotator waits this long past `rotates_at`, giving the initiator first go.
pub const CALL_KEY_ROTATION_GRACE_MS: i64 = 15_000;
pub const CALL_KEY_ID_SHARE: &str = "share";
pub const CALL_KEY_ID_MINT: &str = "mint";

/// Delay before request number `sent_so_far + 1`, or None when the schedule is spent.
pub fn next_request_delay_ms(sent_so_far: u32) -> Option<i64> {
    if sent_so_far >= CALL_KEY_REQUEST_MAX_SENDS {
        return None;
    }
    Some(if sent_so_far == 0 { CALL_KEY_REQUEST_FIRST_DELAY_MS } else { CALL_KEY_REQUEST_RETRY_MS })
}

/// Lets an action through at most once per `gap_ms`.
pub struct MinGapGate {
    last: Option<i64>,
    gap_ms: i64,
}

impl MinGapGate {
    pub fn new(gap_ms: i64) -> Self {
        Self { last: None, gap_ms }
    }
    pub fn try_pass(&mut self, now_ms: i64) -> bool {
        if self.last.is_some_and(|l| now_ms - l < self.gap_ms) {
            return false;
        }
        self.last = Some(now_ms);
        true
    }
    pub fn reset(&mut self) {
        self.last = None;
    }
}

pub fn build_key_request(call_id: &str, client_msg_id: &str) -> Value {
    json!({ "client_msg_id": client_msg_id, "type": "call_key_request", "call_id": call_id })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RespondRefusal {
    NotConnected,
    NoAcceptedKey,
    Untrusted,
    NotMember,
    SelfDevice,
    RateLimited,
}

impl RespondRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotConnected => "not_connected",
            Self::NoAcceptedKey => "no_accepted_key",
            Self::Untrusted => "untrusted",
            Self::NotMember => "not_member",
            Self::SelfDevice => "self_device",
            Self::RateLimited => "rate_limited",
        }
    }
}

/// At most one answer per (call, requester device) per window; bounded in memory.
pub struct KeyResponseLimiter {
    last: Vec<((String, String), i64)>,
    window_ms: i64,
    max_entries: usize,
}

impl Default for KeyResponseLimiter {
    fn default() -> Self {
        Self { last: Vec::new(), window_ms: CALL_KEY_RESPONSE_WINDOW_MS, max_entries: 256 }
    }
}

impl KeyResponseLimiter {
    pub fn try_acquire(&mut self, call_id: &str, requester_device_id: &str, now_ms: i64) -> bool {
        let k = (call_id.to_owned(), requester_device_id.to_owned());
        if self.last.iter().any(|(kk, t)| *kk == k && now_ms - *t < self.window_ms) {
            return false;
        }
        if self.last.len() >= self.max_entries {
            let w = self.window_ms;
            self.last.retain(|(_, t)| now_ms - *t < w);
            while self.last.len() >= self.max_entries {
                self.last.remove(0);
            }
        }
        self.last.retain(|(kk, _)| *kk != k);
        self.last.push((k, now_ms));
        true
    }
}

pub struct RespondInput<'a> {
    /// The call this device's room is connected to right now.
    pub connected_call_id: Option<&'a str>,
    pub requested_call_id: &'a str,
    pub holds_accepted_key: bool,
    pub sender_trusted: bool,
    /// `Some(false)` = known non-member.
    pub requester_is_member: Option<bool>,
    pub requester_device_id: Option<&'a str>,
    pub my_device_id: Option<&'a str>,
    pub now_ms: i64,
}

/// Should this device answer a key request? Order matters (the cheapest, least revealing refusal first).
pub fn decide_key_request_response(i: RespondInput<'_>, limiter: &mut KeyResponseLimiter) -> Result<(), RespondRefusal> {
    if i.requester_device_id.is_some_and(|d| !d.is_empty() && Some(d) == i.my_device_id) {
        return Err(RespondRefusal::SelfDevice);
    }
    if i.connected_call_id != Some(i.requested_call_id) {
        return Err(RespondRefusal::NotConnected);
    }
    if !i.holds_accepted_key {
        return Err(RespondRefusal::NoAcceptedKey);
    }
    if !i.sender_trusted {
        return Err(RespondRefusal::Untrusted);
    }
    if i.requester_is_member == Some(false) {
        return Err(RespondRefusal::NotMember);
    }
    if !limiter.try_acquire(i.requested_call_id, i.requester_device_id.unwrap_or(""), i.now_ms) {
        return Err(RespondRefusal::RateLimited);
    }
    Ok(())
}

/// A small random delay so several holders do not all answer at once. `random` in `[0, 1)`.
pub fn response_jitter_ms(random: f64) -> i64 {
    let r = if random.is_finite() { random.clamp(0.0, 0.999_999) } else { 0.0 };
    (r * CALL_KEY_RESPONSE_JITTER_MAX_MS as f64).floor() as i64
}

/// The users a key request should be addressed to: only people connected to the call right now
/// (`status.participant_ids`), never the whole conversation.
pub fn key_request_recipient_user_ids(status: &Value) -> Vec<String> {
    if status.get("active").and_then(Value::as_bool) != Some(true) {
        return vec![];
    }
    let Some(ids) = status.get("participant_ids").and_then(Value::as_array) else { return vec![] };
    let mut out: Vec<String> = Vec::new();
    for id in ids.iter().filter_map(Value::as_str) {
        if !id.is_empty() && id.len() <= 256 && !out.iter().any(|o| o == id) {
            out.push(id.to_owned());
        }
    }
    out
}

/// The `call_key` a holder hands a joiner (same key, current epoch, `key_id: "share"`).
pub fn build_share_content(call_id: &str, key_b64: &str, epoch: i64, rotates_at_ms: Option<i64>, now_ms: i64, client_msg_id: &str) -> Value {
    let rotates = match rotates_at_ms {
        Some(r) if r > now_ms => r,
        _ => now_ms + CALL_KEY_ROTATION_MS,
    };
    json!({
        "client_msg_id": client_msg_id,
        "type": "call_key",
        "call_id": call_id,
        "epoch": epoch,
        "e2ee_key_b64": key_b64,
        "key_id": CALL_KEY_ID_SHARE,
        "rotates_at": cl_crypto::time::to_iso(rotates),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RotatorChoice {
    pub user_id: Option<String>,
    /// The initiator is present (as opposed to a fallback pick).
    pub primary: bool,
}

/// Who rotates the key now: the initiator while present, else the connected participant with
/// the lowest user id (deterministic, so everyone agrees without talking).
pub fn choose_rotator(self_user_id: &str, self_is_initiator: bool, known_initiator: Option<&str>, connected_user_ids: &[String]) -> RotatorChoice {
    let mut present: Vec<&str> = connected_user_ids.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if !self_user_id.is_empty() && !present.contains(&self_user_id) {
        present.push(self_user_id);
    }
    let initiator = if self_is_initiator { Some(self_user_id) } else { known_initiator };
    if let Some(i) = initiator.filter(|i| present.contains(i)) {
        return RotatorChoice { user_id: Some(i.to_owned()), primary: true };
    }
    RotatorChoice { user_id: present.iter().min().map(|s| (*s).to_owned()), primary: false }
}

pub fn is_rotation_due(self_user_id: &str, choice: &RotatorChoice, rotates_at_ms: Option<i64>, now_ms: i64) -> bool {
    if choice.user_id.as_deref() != Some(self_user_id) {
        return false;
    }
    let Some(at) = rotates_at_ms else { return false };
    let grace = if choice.primary { 0 } else { CALL_KEY_ROTATION_GRACE_MS };
    now_ms >= at + grace
}

/// A joiner still keyless after the request schedule, alone in the call (the server's call
/// status says the room is empty), mints a fresh key.
pub fn should_mint_solo_key(still_keyless: bool, keyless_for_ms: i64, status: Option<&Value>) -> bool {
    if !still_keyless || keyless_for_ms < CALL_KEY_SOLO_MINT_AFTER_MS {
        return false;
    }
    let Some(s) = status else { return false };
    if s.get("error").and_then(Value::as_bool) == Some(true) || s.get("active").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    if s.get("participants").and_then(Value::as_i64) != Some(0) {
        return false;
    }
    !s.get("participant_ids").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
}

/// A minted key must beat every epoch anyone ever saw, so peers that hold an older one adopt it.
pub fn mint_epoch(highest_seen_epoch: i64) -> i64 {
    highest_seen_epoch.max(1) + 1
}

/// Which recipients (devices) of a roster belong to these users.
pub fn devices_of_users<'a, T>(devices: &'a [T], user_ids: &[String], user_of: impl Fn(&T) -> &str) -> Vec<&'a T> {
    if user_ids.is_empty() {
        return vec![];
    }
    devices.iter().filter(|d| user_ids.iter().any(|u| u == user_of(d))).collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(connected: Option<&'a str>, call: &'a str) -> RespondInput<'a> {
        RespondInput {
            connected_call_id: connected,
            requested_call_id: call,
            holds_accepted_key: true,
            sender_trusted: true,
            requester_is_member: Some(true),
            requester_device_id: Some("dev-b"),
            my_device_id: Some("dev-a"),
            now_ms: 1_000,
        }
    }

    #[test]
    fn request_schedule_is_1s_then_4s_five_times() {
        assert_eq!(next_request_delay_ms(0), Some(1_000));
        for n in 1..5 {
            assert_eq!(next_request_delay_ms(n), Some(4_000));
        }
        assert_eq!(next_request_delay_ms(5), None);
        assert_eq!(CALL_KEY_SOLO_MINT_AFTER_MS, 21_000);
    }

    #[test]
    fn answers_only_while_connected_with_an_accepted_key_to_trusted_members() {
        let mut l = KeyResponseLimiter::default();
        assert_eq!(decide_key_request_response(input(Some("c1"), "c1"), &mut l), Ok(()));
        assert_eq!(decide_key_request_response(input(None, "c1"), &mut KeyResponseLimiter::default()), Err(RespondRefusal::NotConnected));
        assert_eq!(decide_key_request_response(input(Some("other"), "c1"), &mut KeyResponseLimiter::default()), Err(RespondRefusal::NotConnected));
        let mut i = input(Some("c1"), "c1");
        i.holds_accepted_key = false;
        assert_eq!(decide_key_request_response(i, &mut KeyResponseLimiter::default()), Err(RespondRefusal::NoAcceptedKey));
        let mut i = input(Some("c1"), "c1");
        i.sender_trusted = false;
        assert_eq!(decide_key_request_response(i, &mut KeyResponseLimiter::default()), Err(RespondRefusal::Untrusted));
        let mut i = input(Some("c1"), "c1");
        i.requester_is_member = Some(false);
        assert_eq!(decide_key_request_response(i, &mut KeyResponseLimiter::default()), Err(RespondRefusal::NotMember));
        let mut i = input(Some("c1"), "c1");
        i.requester_device_id = Some("dev-a");
        assert_eq!(decide_key_request_response(i, &mut KeyResponseLimiter::default()), Err(RespondRefusal::SelfDevice));
    }

    #[test]
    fn answers_one_device_once_per_window() {
        let mut l = KeyResponseLimiter::default();
        assert_eq!(decide_key_request_response(input(Some("c1"), "c1"), &mut l), Ok(()));
        assert_eq!(decide_key_request_response(input(Some("c1"), "c1"), &mut l), Err(RespondRefusal::RateLimited));
        let mut later = input(Some("c1"), "c1");
        later.now_ms = 1_000 + CALL_KEY_RESPONSE_WINDOW_MS;
        assert_eq!(decide_key_request_response(later, &mut l), Ok(()));
        // Another device is independent.
        let mut other = input(Some("c1"), "c1");
        other.requester_device_id = Some("dev-c");
        assert_eq!(decide_key_request_response(other, &mut l), Ok(()));
    }

    #[test]
    fn limiter_is_bounded() {
        let mut l = KeyResponseLimiter::default();
        for n in 0..1_000 {
            assert!(l.try_acquire("c", &format!("d{n}"), n));
        }
        assert!(l.last.len() <= 256);
    }

    #[test]
    fn min_gap_gate() {
        let mut g = MinGapGate::new(10_000);
        assert!(g.try_pass(0));
        assert!(!g.try_pass(9_999));
        assert!(g.try_pass(10_000));
        g.reset();
        assert!(g.try_pass(10_001));
    }

    #[test]
    fn jitter_is_bounded_and_nan_safe() {
        assert_eq!(response_jitter_ms(0.0), 0);
        assert_eq!(response_jitter_ms(0.999_999_9), 1_499);
        assert_eq!(response_jitter_ms(f64::NAN), 0);
        assert_eq!(response_jitter_ms(7.0), 1_499);
        assert_eq!(response_jitter_ms(-3.0), 0);
    }

    #[test]
    fn request_recipients_are_the_connected_users_only() {
        let st = json!({ "active": true, "participant_ids": ["u1", "u2", "u1", "", 5] });
        assert_eq!(key_request_recipient_user_ids(&st), vec!["u1", "u2"]);
        assert!(key_request_recipient_user_ids(&json!({ "active": false, "participant_ids": ["u1"] })).is_empty());
        assert!(key_request_recipient_user_ids(&json!({ "active": true })).is_empty());
        assert!(key_request_recipient_user_ids(&json!(null)).is_empty());
    }

    #[test]
    fn share_content_has_the_wire_shape() {
        let c = build_share_content("call1", "KEY", 4, Some(2_000_000), 1_000_000, "m1");
        assert_eq!(c["type"], "call_key");
        assert_eq!(c["key_id"], "share");
        assert_eq!(c["epoch"], 4);
        assert_eq!(c["e2ee_key_b64"], "KEY");
        assert_eq!(c["call_id"], "call1");
        assert_eq!(c["rotates_at"], cl_crypto::time::to_iso(2_000_000));
        // A rotation time in the past is replaced by now + 10 min.
        let c = build_share_content("call1", "KEY", 4, Some(5), 1_000_000, "m1");
        assert_eq!(c["rotates_at"], cl_crypto::time::to_iso(1_000_000 + CALL_KEY_ROTATION_MS));
        let r = build_key_request("call1", "m2");
        assert_eq!(r, json!({ "client_msg_id": "m2", "type": "call_key_request", "call_id": "call1" }));
    }

    #[test]
    fn rotator_is_the_initiator_else_lowest_present_user() {
        let ids = vec!["b".to_string(), "c".to_string()];
        let c = choose_rotator("b", false, Some("a"), &ids);
        assert_eq!(c, RotatorChoice { user_id: Some("b".into()), primary: false }, "initiator left → lowest present");
        let c = choose_rotator("b", false, Some("a"), &["a".to_string(), "b".to_string()]);
        assert_eq!(c, RotatorChoice { user_id: Some("a".into()), primary: true });
        let c = choose_rotator("z", true, None, &[]);
        assert_eq!(c, RotatorChoice { user_id: Some("z".into()), primary: true });
        assert!(!is_rotation_due("b", &choose_rotator("b", false, Some("a"), &["a".into(), "b".into()]), Some(0), 99));
    }

    #[test]
    fn rotation_due_waits_a_grace_for_a_fallback_rotator() {
        let primary = RotatorChoice { user_id: Some("me".into()), primary: true };
        let fallback = RotatorChoice { user_id: Some("me".into()), primary: false };
        assert!(!is_rotation_due("me", &primary, Some(1_000), 999));
        assert!(is_rotation_due("me", &primary, Some(1_000), 1_000));
        assert!(!is_rotation_due("me", &fallback, Some(1_000), 1_000 + CALL_KEY_ROTATION_GRACE_MS - 1));
        assert!(is_rotation_due("me", &fallback, Some(1_000), 1_000 + CALL_KEY_ROTATION_GRACE_MS));
        assert!(!is_rotation_due("me", &primary, None, 99_999));
    }

    #[test]
    fn solo_mint_needs_empty_active_room_and_the_whole_schedule_spent() {
        let empty = json!({ "active": true, "participants": 0 });
        assert!(should_mint_solo_key(true, CALL_KEY_SOLO_MINT_AFTER_MS, Some(&empty)));
        assert!(!should_mint_solo_key(true, CALL_KEY_SOLO_MINT_AFTER_MS - 1, Some(&empty)));
        assert!(!should_mint_solo_key(false, CALL_KEY_SOLO_MINT_AFTER_MS, Some(&empty)));
        assert!(!should_mint_solo_key(true, CALL_KEY_SOLO_MINT_AFTER_MS, None));
        assert!(!should_mint_solo_key(true, CALL_KEY_SOLO_MINT_AFTER_MS, Some(&json!({ "active": true, "participants": 2 }))));
        assert!(!should_mint_solo_key(true, CALL_KEY_SOLO_MINT_AFTER_MS, Some(&json!({ "active": true, "participants": 0, "participant_ids": ["x"] }))));
        assert!(!should_mint_solo_key(true, CALL_KEY_SOLO_MINT_AFTER_MS, Some(&json!({ "active": true, "participants": 0, "error": true }))));
        assert!(!should_mint_solo_key(true, CALL_KEY_SOLO_MINT_AFTER_MS, Some(&json!({ "active": false, "participants": 0 }))));
        assert_eq!(mint_epoch(0), 2);
        assert_eq!(mint_epoch(5), 6);
    }
}
