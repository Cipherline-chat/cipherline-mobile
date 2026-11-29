//! The pieces every own-device slot shares — desktop `utils/ownSlotSync.ts`, byte for byte.
//!
//! An own-device slot is one opaque blob per (user, slot) in the `/v1/history` store that only
//! the user's OWN devices can read. Container (identical for every slot, only the magic differs):
//!
//! ```text
//! magic   6 ASCII bytes            "CLSAV1" | "CLGIF1" | "CLEMJ1" | "CLNOT1" (| "CLACH1")
//! u32be   headerLen
//! header  utf8 JSON                {"v":1,"key_envelope_b64":"…"}
//! body    iv(12) ‖ AES-256-GCM(contentKey, payload JSON) ‖ tag(16)
//! ```
//!
//! `key_envelope_b64` is a v3 E2EE envelope carrying `{"k": contentKeyB64}`, wrapped to the
//! user's other devices. Everything here is pure (no I/O), so the framing, the id rule, the
//! sender check and the anti-entropy decision are unit-tested against desktop's own cases.
use cl_crypto::encoding::{b64, from_b64};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const CONTAINER_VERSION: u64 = 1;
/// iv(12) + the 16-byte GCM tag: the least a body can be.
const MIN_BODY: usize = 12 + 16;
/// Anti-entropy republishes are rate-limited per slot (desktop `ANTI_ENTROPY_MIN_GAP_MS`).
pub const ANTI_ENTROPY_MIN_GAP_MS: i64 = 10 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("not a {0} snapshot")]
    WrongMagic(String),
    #[error("snapshot truncated: {0}")]
    Truncated(&'static str),
    #[error("snapshot header is not valid JSON")]
    HeaderNotJson,
    #[error("snapshot header is missing its key envelope")]
    NoKeyEnvelope,
    #[error("unsupported snapshot version")]
    Version,
}

pub fn has_magic(magic: &str, bytes: &[u8]) -> bool {
    bytes.len() >= magic.len() && &bytes[..magic.len()] == magic.as_bytes()
}

/// `magic ‖ u32be headerLen ‖ header ‖ body`. The header is `JSON.stringify({v, key_envelope_b64})`.
pub fn frame(magic: &str, key_envelope_b64: &str, body: &[u8]) -> Vec<u8> {
    let header = json!({ "v": CONTAINER_VERSION, "key_envelope_b64": key_envelope_b64 }).to_string();
    let mut out = Vec::with_capacity(magic.len() + 4 + header.len() + body.len());
    out.extend_from_slice(magic.as_bytes());
    out.extend_from_slice(&(header.len() as u32).to_be_bytes());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(body);
    out
}

/// Split a container into its key envelope and encrypted body. Every length is checked against
/// the real buffer first: these bytes come back from the server, and a truncated or hostile blob
/// must fail cleanly here, not somewhere further in.
pub fn parse_frame<'a>(magic: &str, bytes: &'a [u8]) -> Result<(String, &'a [u8]), FrameError> {
    if !has_magic(magic, bytes) {
        return Err(FrameError::WrongMagic(magic.to_owned()));
    }
    let off = magic.len();
    let len_end = off.checked_add(4).filter(|e| *e <= bytes.len()).ok_or(FrameError::Truncated("no header length"))?;
    let header_len = u32::from_be_bytes(bytes[off..len_end].try_into().expect("4 bytes")) as usize;
    let header_end = len_end.checked_add(header_len).filter(|e| *e <= bytes.len());
    let header_end = match (header_len, header_end) {
        (0, _) | (_, None) => return Err(FrameError::Truncated("bad header length")),
        (_, Some(e)) => e,
    };
    let header: Value = serde_json::from_slice(&bytes[len_end..header_end]).map_err(|_| FrameError::HeaderNotJson)?;
    let envelope = header.get("key_envelope_b64").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or(FrameError::NoKeyEnvelope)?;
    if header.get("v").and_then(Value::as_f64) != Some(CONTAINER_VERSION as f64) {
        return Err(FrameError::Version);
    }
    let body = &bytes[header_end..];
    if body.len() < MIN_BODY {
        return Err(FrameError::Truncated("body too short"));
    }
    Ok((envelope.to_owned(), body))
}

/// Device ids a v3 key envelope is addressed to — the keys of its `recipients` map, which travel
/// in the clear. `None` when it is not a parseable v3 envelope: callers treat that as "unknown",
/// never as "addressed to nobody".
pub fn envelope_recipient_ids(envelope_b64: &str) -> Option<Vec<String>> {
    let raw = from_b64(envelope_b64).ok()?;
    let env: Value = serde_json::from_slice(&raw).ok()?;
    let mut ids: Vec<String> = env.get("recipients")?.as_object()?.keys().cloned().collect();
    ids.sort();
    Some(ids)
}

/// An id from another device that is safe to use as a map key or file name: `^[A-Za-z0-9_-]{1,128}$`.
/// Rejects separators, dots and anything long, so a crafted snapshot can never name a file outside
/// the library directory. Every id the clients mint (UUIDs, `local-…`/`gif-…` fallbacks) passes.
pub fn is_safe_sync_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Who an envelope says sent it (sealed inside the ciphertext, so the server cannot claim it).
#[derive(Debug, Default, Clone)]
pub struct SenderClaim {
    pub user_id: Option<String>,
    pub device_id: Option<String>,
    pub identity_pub_b64: Option<String>,
}

/// One of this account's devices and its identity key (`GET /keys/identity_keys`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnIdentity {
    pub device_id: String,
    pub identity_key_pub_b64: String,
}

/// Did one of MY devices write this? Decrypting proves only that the bytes were wrapped to this
/// device's PUBLIC signed prekey — anyone who can write the slot (the server, in the threat model)
/// can do that. So the inner sender must be this account, and its identity key must be one of this
/// account's current devices' keys. A sender that predates `senderDeviceId` is accepted when its
/// key matches ANY of this account's devices.
pub fn is_own_sender(sender: &SenderClaim, user_id: &str, identities: &[OwnIdentity]) -> bool {
    if sender.user_id.as_deref() != Some(user_id) {
        return false;
    }
    let Some(pubkey) = sender.identity_pub_b64.as_deref().filter(|p| !p.is_empty()) else { return false };
    match sender.device_id.as_deref().filter(|d| !d.is_empty()) {
        Some(dev) => identities.iter().any(|d| d.device_id == dev && d.identity_key_pub_b64 == pubkey),
        None => identities.iter().any(|d| d.identity_key_pub_b64 == pubkey),
    }
}

// ── anti-entropy ───────────────────────────────────────────────────────────────────────────

/// What this device last knew about a slot, persisted so the checks below need no download while
/// the slot is unchanged. `state` is the slot's content as published (None = unreadable here).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotView<S> {
    pub updated_at: String,
    pub recipients: Option<Vec<String>>,
    pub publisher: Option<String>,
    pub state: Option<S>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepublishReason {
    None,
    /// Nothing published yet and we hold something.
    SlotEmpty,
    /// Merging our state INTO the slot would change it — our knowledge is missing from it. One
    /// directional on purpose: the slot holding something WE lack is not a reason, or two devices
    /// with different gaps would republish at each other forever.
    SlotBehind,
    /// A current device of ours is neither addressed nor the publisher, so it cannot read the slot.
    DeviceMissing,
}

/// Should this device republish the slot although nothing changed locally? A slot this device
/// cannot read is never republished over on these grounds: we would replace state we never saw.
pub fn republish_reason<S>(
    view: Option<&SlotView<S>>,
    local: &S,
    is_empty: impl Fn(&S) -> bool,
    merge: impl Fn(&S, &S) -> S,
    same: impl Fn(&S, &S) -> bool,
    own_device_ids: Option<&[String]>,
    my_device_id: &str,
) -> RepublishReason {
    let Some(view) = view else {
        return if is_empty(local) { RepublishReason::None } else { RepublishReason::SlotEmpty };
    };
    let Some(state) = &view.state else { return RepublishReason::None };
    if !same(&merge(state, local), state) {
        return RepublishReason::SlotBehind;
    }
    if let (Some(own), Some(recipients)) = (own_device_ids, &view.recipients) {
        let mut covered: std::collections::HashSet<&str> = recipients.iter().map(String::as_str).collect();
        covered.insert(my_device_id);
        if let Some(p) = &view.publisher {
            covered.insert(p);
        }
        if own.iter().any(|id| !covered.contains(id.as_str())) {
            return RepublishReason::DeviceMissing;
        }
    }
    RepublishReason::None
}

/// Standard base64, as the wire writes it.
pub fn to_b64(bytes: &[u8]) -> String {
    b64(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: [u8; 40] = [7u8; 40]; // iv(12) + ≥ tag(16)

    #[test]
    fn framing_round_trips_and_has_desktops_byte_layout() {
        let bytes = frame("CLSAV1", "ENV", &BODY);
        let (env, body) = parse_frame("CLSAV1", &bytes).unwrap();
        assert_eq!(env, "ENV");
        assert_eq!(body, &BODY[..]);
        let header = r#"{"v":1,"key_envelope_b64":"ENV"}"#;
        assert_eq!(&bytes[..6], b"CLSAV1");
        assert_eq!(u32::from_be_bytes(bytes[6..10].try_into().unwrap()) as usize, header.len());
        assert_eq!(&bytes[10..10 + header.len()], header.as_bytes());
    }

    #[test]
    fn another_slots_magic_is_never_read() {
        let bytes = frame("CLGIF1", "E", &BODY);
        assert_eq!(parse_frame("CLSAV1", &bytes).unwrap_err(), FrameError::WrongMagic("CLSAV1".into()));
    }

    #[test]
    fn truncation_and_junk_fail_cleanly() {
        let good = frame("CLSAV1", "E", &BODY);
        assert!(matches!(parse_frame("CLSAV1", &good[..8]), Err(FrameError::Truncated(_))));
        assert!(matches!(parse_frame("CLSAV1", &good[..20]), Err(FrameError::Truncated(_))));
        assert!(matches!(parse_frame("CLSAV1", &[]), Err(FrameError::WrongMagic(_))));
        assert!(matches!(parse_frame("CLSAV1", &frame("CLSAV1", "E", &[0u8; 5])), Err(FrameError::Truncated("body too short"))));
        // headerLen 0, and a headerLen far beyond the buffer (4 GiB on a 32-bit usize must not wrap).
        let mut zero = b"CLSAV1".to_vec();
        zero.extend_from_slice(&[0, 0, 0, 0]);
        zero.extend_from_slice(&BODY);
        assert!(matches!(parse_frame("CLSAV1", &zero), Err(FrameError::Truncated("bad header length"))));
        let mut huge = b"CLSAV1".to_vec();
        huge.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
        huge.extend_from_slice(&BODY);
        assert!(matches!(parse_frame("CLSAV1", &huge), Err(FrameError::Truncated("bad header length"))));
        let mut bad = b"CLSAV1".to_vec();
        bad.extend_from_slice(&[0, 0, 0, 2, 0x7b, 0x7b]);
        bad.extend_from_slice(&BODY);
        assert_eq!(parse_frame("CLSAV1", &bad).unwrap_err(), FrameError::HeaderNotJson);
    }

    #[test]
    fn unknown_version_or_missing_envelope_is_refused() {
        let mk = |header: &str| {
            let mut v = b"CLSAV1".to_vec();
            v.extend_from_slice(&(header.len() as u32).to_be_bytes());
            v.extend_from_slice(header.as_bytes());
            v.extend_from_slice(&BODY);
            v
        };
        assert_eq!(parse_frame("CLSAV1", &mk(r#"{"v":2,"key_envelope_b64":"E"}"#)).unwrap_err(), FrameError::Version);
        assert_eq!(parse_frame("CLSAV1", &mk(r#"{"v":1,"key_envelope_b64":""}"#)).unwrap_err(), FrameError::NoKeyEnvelope);
        assert_eq!(parse_frame("CLSAV1", &mk(r#"{"v":1}"#)).unwrap_err(), FrameError::NoKeyEnvelope);
        assert_eq!(parse_frame("CLSAV1", &mk(r#"[1]"#)).unwrap_err(), FrameError::NoKeyEnvelope);
        // `1.0` is the number 1 in JavaScript too.
        assert!(parse_frame("CLSAV1", &mk(r#"{"v":1.0,"key_envelope_b64":"E"}"#)).is_ok());
    }

    #[test]
    fn recipient_ids_are_read_without_decrypting() {
        let env = |v: Value| b64(v.to_string().as_bytes());
        assert_eq!(envelope_recipient_ids(&env(json!({ "v": 3, "recipients": { "b": {}, "a": {} } }))), Some(vec!["a".into(), "b".into()]));
        assert_eq!(envelope_recipient_ids("WRAPPED:{\"k\":\"x\"}"), None);
        assert_eq!(envelope_recipient_ids(&env(json!({ "v": 3 }))), None);
        assert_eq!(envelope_recipient_ids(&env(json!("str"))), None);
        assert_eq!(envelope_recipient_ids(&env(json!({ "recipients": [1] }))), None);
    }

    #[test]
    fn safe_ids_are_the_ones_clients_mint() {
        for id in ["0f8fad5b-d9cb-469f-a165-70867728950e", "gif-lx2k9-ab12cd3", "local-abc_123"] {
            assert!(is_safe_sync_id(id), "{id}");
        }
        let long = "x".repeat(129);
        for id in ["", "../x", "a/b", "a\\b", ".", "a.enc", long.as_str(), "a b", "a\n", "é"] {
            assert!(!is_safe_sync_id(id), "{id:?}");
        }
        assert!(is_safe_sync_id(&"x".repeat(128)));
    }

    #[test]
    fn only_my_own_devices_may_have_written_a_snapshot() {
        let ids = vec![
            OwnIdentity { device_id: "dA".into(), identity_key_pub_b64: "PUB_A".into() },
            OwnIdentity { device_id: "dB".into(), identity_key_pub_b64: "PUB_B".into() },
        ];
        let s = |u: Option<&str>, d: Option<&str>, p: Option<&str>| SenderClaim { user_id: u.map(Into::into), device_id: d.map(Into::into), identity_pub_b64: p.map(Into::into) };
        assert!(is_own_sender(&s(Some("me"), Some("dB"), Some("PUB_B")), "me", &ids));
        assert!(!is_own_sender(&s(Some("them"), Some("dB"), Some("PUB_B")), "me", &ids), "another account, key matches");
        assert!(!is_own_sender(&s(Some("me"), Some("dB"), Some("EVIL")), "me", &ids), "a planted snapshot");
        assert!(!is_own_sender(&s(Some("me"), Some("dA"), Some("PUB_B")), "me", &ids), "real key, wrong device");
        assert!(is_own_sender(&s(Some("me"), None, Some("PUB_A")), "me", &ids), "predates senderDeviceId");
        assert!(!is_own_sender(&s(Some("me"), None, Some("NOPE")), "me", &ids));
        assert!(!is_own_sender(&s(Some("me"), Some("dA"), None), "me", &ids), "no key");
        assert!(!is_own_sender(&s(None, Some("dA"), Some("PUB_A")), "me", &ids), "no user");
    }

    type S = Vec<&'static str>;
    fn merge(a: &S, b: &S) -> S { let mut v: S = a.iter().chain(b.iter()).copied().collect(); v.sort(); v.dedup(); v }
    fn same(a: &S, b: &S) -> bool { let (mut x, mut y) = (a.clone(), b.clone()); x.sort(); y.sort(); x == y }
    fn view(state: Option<S>, rec: Option<Vec<&str>>, publisher: Option<&str>) -> SlotView<S> {
        SlotView { updated_at: "t".into(), recipients: rec.map(|r| r.into_iter().map(String::from).collect()), publisher: publisher.map(Into::into), state }
    }
    fn reason(v: Option<&SlotView<S>>, local: S, own: Option<Vec<&str>>) -> RepublishReason {
        let own: Option<Vec<String>> = own.map(|o| o.into_iter().map(String::from).collect());
        republish_reason(v, &local, |s| s.is_empty(), merge, same, own.as_deref(), "me")
    }

    /// Desktop's decision table for `republishReason`.
    #[test]
    fn republish_decision_table() {
        assert_eq!(reason(None, vec!["x"], None), RepublishReason::SlotEmpty);
        assert_eq!(reason(None, vec![], None), RepublishReason::None);
        let unreadable = view(None, Some(vec!["d2"]), Some("d1"));
        assert_eq!(reason(Some(&unreadable), vec!["x"], Some(vec!["me", "d1", "d9"])), RepublishReason::None, "never over a slot we could not read");
        let v = view(Some(vec!["a"]), Some(vec!["d2"]), Some("d1"));
        assert_eq!(reason(Some(&v), vec!["a", "b"], None), RepublishReason::SlotBehind);
        let more = view(Some(vec!["a", "b"]), Some(vec!["d2"]), Some("d1"));
        assert_eq!(reason(Some(&more), vec!["a"], Some(vec!["me", "d1", "d2"])), RepublishReason::None, "the slot knowing more is no reason");
        assert_eq!(reason(Some(&v), vec!["a"], Some(vec!["me", "d1", "d2", "d3"])), RepublishReason::DeviceMissing);
        assert_eq!(reason(Some(&v), vec!["a"], Some(vec!["me", "d1", "d2"])), RepublishReason::None, "me and the publisher are covered");
        assert_eq!(reason(Some(&v), vec!["a"], None), RepublishReason::None, "unknown device list");
        let unknown_rec = view(Some(vec!["a"]), None, Some("d1"));
        assert_eq!(reason(Some(&unknown_rec), vec!["a"], Some(vec!["me", "zz"])), RepublishReason::None, "unknown recipients");
    }

    #[test]
    fn views_persist_in_desktops_camel_case() {
        let v = view(Some(vec!["a"]), Some(vec!["d2"]), Some("d1"));
        let j = serde_json::to_value(&v).unwrap();
        assert_eq!(j["updatedAt"], "t");
        assert_eq!(serde_json::from_value::<SlotView<Vec<String>>>(j).unwrap().publisher.as_deref(), Some("d1"));
    }
}
