//! Transfer between two already-signed-in devices (contract section 7): "Transfer from another device" in Settings.
//!
//! No scan and no server relay. The requesting device sends a hidden control message to its OWN other device through the
//! normal E2EE self-fan-out (it never becomes a timeline row on a build that knows the types):
//!
//! * `near_offer  { v: 1, e_pub, nonce, ts, to }`  requester -> holder of the history
//! * `near_answer { v: 1, nonce, e_pub | declined, to }`  holder -> requester
//! * `near_msg    { v: 1, nonce, from, seq, body_b64, to }`  both ways: the sealed relay messages of the contract (`caps`,
//!   `lan_offer`, `abort`), AES-256-GCM under `K_relay` with `aad = "near-relay:v1:" || "own:" + requesterDeviceId || from || seq`.
//!
//! `K = HKDF(X25519(eN, eA), salt = nonce, info = "cipherline-near:v1:own:<requesterDeviceId>")` (section 2 with `salt = nonce`).
//! Device identity is authenticated by the E2EE envelope (the pipeline verified author and device), so there is no
//! `hello`. The LAN leg and the transfer then run exactly as for a sign-in; a Bluetooth proof is not used here.
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use cl_near::keys::SessionKeys;
use cl_near::relay::{open_body, relay_aad, seal_with_nonce, Message, Side};
use cl_near::NearError;
use cl_net::api::now_ms;
use rand_core_shim::fill_random;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::engine::Engine;

use super::NResult;

/// The three control types. A build that does not know them stores an "unsupported message" row; see the hand-off.
pub const NEAR_TYPES: [&str; 3] = ["near_offer", "near_answer", "near_msg"];
pub fn is_near_type(t: &str) -> bool { NEAR_TYPES.contains(&t) }

/// An offer older than this is ignored.
pub const OFFER_MAX_AGE_MS: i64 = 120_000;

/// The answer revision this build speaks (`rev` in every `near_answer`; absent = 1). Revision 2 (2026-11-25, "the PC said no" fix, the
/// same rules as the desktop's `near-engine/src/own.rs`): a re-ask from the device whose sheet is still undecided REPLACES that sheet, the
/// same offer delivered twice is ignored, and a decline sent only because this device is busy says so (`busy: true`). Older builds read
/// neither field (`declined` / `e_pub` only).
pub const ANSWER_REV: u64 = 2;

/// How long a holder's sheet can stay up waiting for its person: the desktop helper's `own_answer` (310 s) plus a margin. While an
/// unanswered offer of ours is younger than this, an older holder (no `rev`) answers any new offer from us with a plain decline.
pub const HOLDER_SHEET_MS: i64 = 320_000;

/// Remember at most this many recent offer nonces for de-duplication.
pub const SEEN_OFFERS: usize = 32;

mod rand_core_shim {
    pub fn fill_random(buf: &mut [u8]) { rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, buf); }
}

fn b64url(b: &[u8]) -> String { cl_crypto::encoding::b64_nopad(b).replace('+', "-").replace('/', "_") }

fn dec32(s: &str) -> Option<[u8; 32]> { <[u8; 32]>::try_from(cl_crypto::encoding::from_b64_node(s).as_slice()).ok().filter(|_| s.len() == 43) }
fn dec16(s: &str) -> Option<[u8; 16]> { <[u8; 16]>::try_from(cl_crypto::encoding::from_b64_node(s).as_slice()).ok().filter(|_| s.len() == 22) }

/// How an own-device message leaves this device.
pub trait OwnSend: Send + Sync {
    fn send(&self, to_device: &str, content: Value);
}

/// The production transport: the hidden control message goes through the outbox into the "message yourself" conversation,
/// addressed (by `to`) to exactly one of this account's other devices.
pub(crate) struct EngineOwnSend { pub engine: Arc<Engine>, pub conversation_id: String }

impl OwnSend for EngineOwnSend {
    fn send(&self, to_device: &str, mut content: Value) {
        content["to"] = to_device.into();
        let _ = self.engine.queue_control(&self.conversation_id, content);
    }
}

/// A device name from the server's directory is untrusted display text (it names who is asking on the holder sheet, the biometric prompt
/// and the picker): control characters, every bidi override / isolate / mark and the zero-width characters are removed, the result is
/// trimmed and capped at 64 characters. The same rule as the desktop's `safeLabel` and `near-engine`'s `clean_label` (L8).
pub fn clean_label(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
        .collect::<String>()
        .trim()
        .chars()
        .take(64)
        .collect()
}

/// L3: after [`COOLDOWN_DECLINES`] declines of one device's offers inside [`COOLDOWN_WINDOW_MS`], that device's offers are ignored (no sheet,
/// no answer) for [`COOLDOWN_MUTE_MS`]. In memory; the clock is passed in. Identical to the desktop engine's `OfferCooldown`.
pub const COOLDOWN_DECLINES: usize = 3;
pub const COOLDOWN_WINDOW_MS: i64 = 10 * 60_000;
pub const COOLDOWN_MUTE_MS: i64 = 10 * 60_000;

#[derive(Default)]
pub(crate) struct OfferCooldown {
    declines: HashMap<String, Vec<i64>>,
    muted_until: HashMap<String, i64>,
}

impl OfferCooldown {
    pub fn muted(&mut self, device: &str, now_ms: i64) -> bool {
        match self.muted_until.get(device) {
            Some(until) if now_ms < *until => true,
            Some(_) => { self.muted_until.remove(device); false }
            None => false,
        }
    }
    pub fn record_decline(&mut self, device: &str, now_ms: i64) {
        let v = self.declines.entry(device.to_owned()).or_default();
        v.retain(|t| now_ms - *t < COOLDOWN_WINDOW_MS);
        v.push(now_ms);
        if v.len() >= COOLDOWN_DECLINES {
            self.declines.remove(device);
            self.muted_until.insert(device.to_owned(), now_ms + COOLDOWN_MUTE_MS);
        }
        if self.declines.len() > 64 { self.declines.clear(); }
        if self.muted_until.len() > 64 { self.muted_until.retain(|_, u| *u > now_ms); }
    }
}

pub(crate) struct Answer { pub e_pub: Option<[u8; 32]>, pub declined: bool, pub busy: bool, pub rev: u64 }

/// Where inbound control messages for the running own-device session go.
pub(crate) struct OwnRoute {
    pub nonce: [u8; 16],
    pub peer_device: String,
    pub answer: mpsc::UnboundedSender<Answer>,
    pub msgs: mpsc::UnboundedSender<(u64, Vec<u8>)>,
}

#[derive(Clone, Debug)]
pub struct PendingOffer {
    pub from_device: String,
    pub e_pub: [u8; 32],
    pub nonce: [u8; 16],
    pub ts: i64,
}

pub(crate) fn offer_content(e_pub: &[u8; 32], nonce: &[u8; 16]) -> Value {
    json!({ "type": "near_offer", "v": 1, "e_pub": b64url(e_pub), "nonce": b64url(nonce), "ts": now_ms() })
}

pub(crate) fn answer_content(nonce: &[u8; 16], e_pub: Option<&[u8; 32]>) -> Value {
    match e_pub {
        Some(e) => json!({ "type": "near_answer", "v": 1, "nonce": b64url(nonce), "e_pub": b64url(e), "rev": ANSWER_REV }),
        None => json!({ "type": "near_answer", "v": 1, "nonce": b64url(nonce), "declined": true, "rev": ANSWER_REV }),
    }
}

/// "Not now" sent by this core, not the person: another session is running. Still `declined: true` for every older asker.
pub(crate) fn answer_busy(nonce: &[u8; 16]) -> Value {
    json!({ "type": "near_answer", "v": 1, "nonce": b64url(nonce), "declined": true, "busy": true, "rev": ANSWER_REV })
}

/// What an asker makes of a decline (revision 2): the holder's engine was busy, an OLDER holder is still showing our earlier request,
/// or its person said not now. `earlier_pending` = this device sent that holder an offer within [`HOLDER_SHEET_MS`] that never got an
/// answer. Pure; the one place this rule lives.
pub(crate) fn decline_reason(busy: bool, rev: u64, earlier_pending: bool) -> super::Refusal {
    if busy { super::Refusal::Busy } else if rev < 2 && earlier_pending { super::Refusal::EarlierRequest } else { super::Refusal::Denied }
}

pub(crate) fn random16() -> [u8; 16] { let mut n = [0u8; 16]; fill_random(&mut n); n }

pub(crate) fn link_id_for(requester_device: &str) -> String { format!("own:{requester_device}") }

/// One side of the own-device channel: the same sealing as the link relay, carried as `near_msg` control messages.
pub(crate) struct OwnPeer {
    side: Side,
    link_id: String,
    nonce: [u8; 16],
    peer_device: String,
    keys: SessionKeys,
    next_seq: u64,
    peer_last: u64,
    out: Arc<dyn OwnSend>,
    rx: mpsc::UnboundedReceiver<(u64, Vec<u8>)>,
}

impl OwnPeer {
    pub fn new(side: Side, requester_device: &str, nonce: [u8; 16], peer_device: &str, keys: SessionKeys, out: Arc<dyn OwnSend>, rx: mpsc::UnboundedReceiver<(u64, Vec<u8>)>) -> Self {
        Self { side, link_id: link_id_for(requester_device), nonce, peer_device: peer_device.to_owned(), keys, next_seq: 1, peer_last: 0, out, rx }
    }
    pub fn keys(&self) -> &SessionKeys { &self.keys }

    pub async fn send(&mut self, m: &Message) -> NResult<()> {
        m.validate()?;
        let seq = self.next_seq;
        let mut nonce = [0u8; 12];
        fill_random(&mut nonce);
        let pt = serde_json::to_vec(m).map_err(|_| NearError::Malformed("message"))?;
        let body = seal_with_nonce(&self.keys.relay, &relay_aad(&self.link_id, self.side, seq), nonce, &pt)?;
        self.next_seq += 1;
        self.out.send(&self.peer_device, json!({
            "type": "near_msg", "v": 1, "nonce": b64url(&self.nonce), "from": self.side.relay_char().to_string(), "seq": seq, "body_b64": b64url(&body),
        }));
        Ok(())
    }

    pub async fn recv(&mut self, timeout: Duration) -> NResult<Message> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let item = match tokio::time::timeout(left, self.rx.recv()).await {
                Ok(Some(i)) => i,
                // The route is gone (the engine cancelled or replaced this session). The session task is being torn down; its pump must
                // stay alive long enough to post the cancel notice (`prox::CancelNotice`), so this is a quiet timeout, not an error.
                Ok(None) => { tokio::time::sleep(left).await; return Err(NearError::Timeout("relay message")); }
                Err(_) => return Err(NearError::Timeout("relay message")),
            };
            let (seq, body) = item;
            if seq == 0 || seq <= self.peer_last { continue; }
            let aad = relay_aad(&self.link_id, self.side.other(), seq);
            let Ok(pt) = open_body(&self.keys.relay, &aad, &body) else { continue };
            let Ok(msg) = serde_json::from_slice::<Message>(&pt) else { continue };
            if msg.validate().is_err() || matches!(msg, Message::HelloAck { .. }) { continue; }
            self.peer_last = seq;
            return Ok(msg);
        }
    }
}

impl Engine {
    /// Tell the engine how to reach the platform and (once) which of its own devices are allowed to ask. Called by the
    /// pipeline for a verified control message. Never throws, never stores anything.
    pub(crate) fn near_on_control(&self, author_user: &str, author_device: Option<&str>, content: &Value) {
        // Developer tracing only (DEBUG builds + CL_NEAR_DEBUG): which gate dropped a control message.
        if super::debug_on() {
            let short = |v: Option<&str>| v.map(|x| x.chars().take(8).collect::<String>()).unwrap_or_else(|| "-".into());
            super::trace(&format!("[near] control arrived type={} from={} to={} me={}", content.get("type").and_then(Value::as_str).unwrap_or("?"), short(author_device), short(content.get("to").and_then(Value::as_str)), short(self.device_id().as_deref())));
        }
        let drop = |why: &str| { if super::debug_on() { super::trace(&format!("[near] control dropped: {why}")); } };
        let (Some(me), Some(my_dev)) = (self.user_id(), self.device_id()) else { return drop("no account/device") };
        let Some(from_dev) = author_device else { return drop("unattributed") };
        // Own devices only, never this device, and addressed to this device.
        if author_user != me { return drop("other account"); }
        if from_dev == my_dev { return drop("from this device"); }
        if content.get("to").and_then(Value::as_str) != Some(my_dev.as_str()) { return drop("`to` is not this device"); }
        if content.get("v").and_then(Value::as_u64) != Some(1) { return drop("version"); }
        let s = |k: &str| content.get(k).and_then(Value::as_str);
        let Some(nonce) = s("nonce").and_then(dec16) else { return drop("nonce") };
        match s("type") {
            Some("near_offer") => {
                if super::debug_on() { super::trace(&format!("[near] offer seen from a device of this account, to=me, age {} ms", now_ms() - content.get("ts").and_then(Value::as_i64).unwrap_or(0))); }
                let (Some(e_pub), Some(ts)) = (s("e_pub").and_then(dec32), content.get("ts").and_then(Value::as_i64)) else { return drop("offer fields") };
                if (now_ms() - ts).abs() > OFFER_MAX_AGE_MS { return drop("offer too old / clock skew"); }
                {
                    // the same offer delivered twice opens one sheet and gets one answer (a second, "busy", answer would end the request
                    // the asker is still waiting on)
                    let mut g = self.near.inner.lock().unwrap();
                    if g.seen_offers.contains(&nonce) { return drop("the same offer again"); }
                    g.seen_offers.push_back(nonce);
                    while g.seen_offers.len() > SEEN_OFFERS { g.seen_offers.pop_front(); }
                }
                self.near_own_offer_arrived(PendingOffer { from_device: from_dev.to_owned(), e_pub, nonce, ts });
            }
            Some("near_answer") => {
                let g = self.near.inner.lock().unwrap();
                let Some(r) = g.own.as_ref().filter(|r| r.nonce == nonce && r.peer_device == from_dev) else { return };
                let declined = content.get("declined").and_then(Value::as_bool) == Some(true);
                let e_pub = s("e_pub").and_then(dec32);
                let busy = declined && content.get("busy").and_then(Value::as_bool) == Some(true);
                let rev = content.get("rev").and_then(Value::as_u64).unwrap_or(1);
                if declined || e_pub.is_some() { let _ = r.answer.send(Answer { e_pub, declined, busy, rev }); }
            }
            Some("near_msg") => {
                let g = self.near.inner.lock().unwrap();
                let Some(r) = g.own.as_ref().filter(|r| r.nonce == nonce && r.peer_device == from_dev) else { return };
                let (Some(seq), Some(b)) = (content.get("seq").and_then(Value::as_u64), s("body_b64")) else { return };
                if b.len() > 2048 { return; }
                let _ = r.msgs.send((seq, cl_crypto::encoding::from_b64_node(b)));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod sec_tests {
    use super::*;

    #[test]
    fn clean_label_strips_control_bidi_and_zero_width_and_caps_at_64() {
        assert_eq!(clean_label("Pixel\u{202e} 9\u{0}"), "Pixel 9");
        assert_eq!(clean_label("a\u{200b}b\u{200e}c\u{061c}d\u{feff}e\u{2066}"), "abcde");
        assert_eq!(clean_label("\u{202e} \u{2067}"), "");
        assert_eq!(clean_label(&"x".repeat(200)).chars().count(), 64);
        assert_eq!(clean_label("  Dawson's laptop  "), "Dawson's laptop");
    }

    #[test]
    fn three_declines_in_ten_minutes_mute_a_device_for_ten_minutes_and_old_declines_age_out() {
        let mut c = OfferCooldown::default();
        c.record_decline("d1", 1_000_000);
        c.record_decline("d1", 1_060_000);
        assert!(!c.muted("d1", 1_061_000));
        c.record_decline("d1", 1_120_000);
        assert!(c.muted("d1", 1_121_000));
        assert!(!c.muted("d2", 1_121_000));
        assert!(c.muted("d1", 1_120_000 + COOLDOWN_MUTE_MS - 1));
        assert!(!c.muted("d1", 1_120_000 + COOLDOWN_MUTE_MS));
        let mut c = OfferCooldown::default();
        c.record_decline("d", 0);
        c.record_decline("d", 1);
        c.record_decline("d", COOLDOWN_WINDOW_MS + 5);
        assert!(!c.muted("d", COOLDOWN_WINDOW_MS + 6));
    }
}
