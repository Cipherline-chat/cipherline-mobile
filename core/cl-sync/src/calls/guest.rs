//! Moved-in guests of a Calls-channel call — a port of desktop `utils/guestCallKey.ts` (+ the
//! `Dashboard` guest effects and `useGuestCallRoster`).
//!
//! A moderator can MOVE a member into a call whose channel that member cannot see. The call's room
//! key is derived from the channel's Sender Key, which only viewers hold, so the guest cannot derive
//! it. A key HOLDER therefore hands them the call's current ROOM key (never the Sender Key) wrapped
//! end-to-end to the guest's devices; the server only relays it:
//!
//! 1. the moderator's move answers `target_lacks_access` → [`Engine::after_move`] records the move
//!    and [`Engine::deliver_guest_key`] POSTs `/huddles/calls/:cid/guest-key`;
//! 2. no key within 3 / 8 / 20 s → the guest asks (`…/guest-key-request`); a participant of the call
//!    (or the mover, for two minutes) answers;
//! 3. the guest opens the envelope, attributes the distributor like any key material, checks the
//!    content names THIS call and channel, and keeps the key for that call only. It feeds the same
//!    `voice_key_gate` a member's derived key does (`Engine::guest_voice_key`).
//!
//! Known limit (same as desktop): a channel-key rotation during the call moves members to a new
//! epoch the guest does not follow.
use std::collections::HashMap;
use std::time::Duration;

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use serde_json::{json, Value};

use super::CallKeyInfo;
use crate::engine::Engine;

/// The `type` inside the wrapped envelope (never rendered as a message).
pub const GUEST_CALL_KEY_TYPE: &str = "call_guest_key";
/// How long after a move this device still answers that guest's key requests.
pub const GUEST_MOVE_SERVE_WINDOW_MS: i64 = 2 * 60_000;
/// When a guest without a key asks the call's key holders (desktop `GUEST_KEY_REQUEST_DELAYS_MS`).
pub const GUEST_KEY_REQUEST_DELAYS_MS: [u64; 3] = [3_000, 8_000, 20_000];
const MAX_EPOCH: i64 = 1_000_000;

/// A call this device is a guest of, and the room key it was given.
#[derive(Debug, Clone)]
pub(crate) struct GuestCall {
    pub huddle_id: String,
    pub server_id: Option<String>,
    pub key: Option<(String, i64)>,
}

#[derive(Default)]
pub(crate) struct GuestState {
    /// call id → guest call (only while this device is in it).
    calls: HashMap<String, GuestCall>,
    /// `(call id, guest user)` → (huddle, server, at ms): moves this device made into a call the
    /// target could not join.
    moves: HashMap<(String, String), (String, String, i64)>,
}

impl GuestState {
    pub fn is_guest_of(&self, call_id: &str) -> bool {
        self.calls.contains_key(call_id)
    }
    pub fn forget_call(&mut self, call_id: &str) {
        self.calls.remove(call_id);
    }
    fn prune_moves(&mut self, now: i64) {
        self.moves.retain(|_, (_, _, at)| now - *at <= GUEST_MOVE_SERVE_WINDOW_MS);
    }
}

/// A standard-base64 32-byte key (43 chars, optional `=`), desktop `KEY32_B64_RE`.
fn key32_ok(k: &str) -> bool {
    let body = k.strip_suffix('=').unwrap_or(k);
    body.len() == 43 && body.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
}

/// Parse a decrypted envelope: the key only when it is well-formed AND names exactly the call and
/// channel this device is a guest in (a key wrapped for another call is refused).
pub(crate) fn parse_guest_key_content(content_json: &str, call_id: &str, channel_id: &str) -> Option<(String, i64)> {
    let c: Value = serde_json::from_str(content_json).ok()?;
    if c.get("type")?.as_str()? != GUEST_CALL_KEY_TYPE { return None; }
    if c.get("call_id")?.as_str()? != call_id || c.get("channel_id")?.as_str()? != channel_id { return None; }
    let epoch = c.get("epoch")?.as_i64()?;
    if !(1..=MAX_EPOCH).contains(&epoch) { return None; }
    let key = c.get("key_b64")?.as_str()?;
    key32_ok(key).then(|| (key.to_owned(), epoch))
}

/// Should this device answer a `huddle:guest_key_request`? Only when it is IN that call, or it is the
/// moderator who just moved that guest there. Never for itself.
pub(crate) fn should_serve_request(self_user: Option<&str>, guest_user: &str, in_call: bool, moved_recently: bool) -> bool {
    match self_user {
        Some(me) if me != guest_user => in_call || moved_recently,
        _ => false,
    }
}

impl Engine {
    /// This device just entered `call_id` as a guest: remember it (the gate reads its key from here),
    /// read the call's roster (the seed never contains a channel the guest cannot see) and ask the
    /// key holders if the moderator's delivery has not arrived.
    pub(crate) fn begin_guest_call(&self, huddle_id: &str, call_id: &str, server_id: Option<String>) {
        {
            let mut st = self.calls.lock().unwrap();
            st.huddle.guest.calls.clear();
            st.huddle.guest.calls.insert(call_id.to_owned(), GuestCall { huddle_id: huddle_id.to_owned(), server_id, key: None });
        }
        let e = self.arc();
        let (hid, cid) = (huddle_id.to_owned(), call_id.to_owned());
        tokio::spawn(async move {
            let _ = e.refresh_huddle_calls(&hid).await;
            let t0 = tokio::time::Instant::now();
            for ms in GUEST_KEY_REQUEST_DELAYS_MS {
                tokio::time::sleep_until(t0 + Duration::from_millis(ms)).await;
                let (have, still) = {
                    let st = e.calls.lock().unwrap();
                    (st.huddle.guest.calls.get(&cid).is_some_and(|g| g.key.is_some()), st.huddle.guest.calls.contains_key(&cid))
                };
                if have || !still { break; }
                let _ = e.api.request::<Value>(Method::POST, &format!("/huddles/calls/{cid}/guest-key-request"), Some(&json!({})), true).await;
            }
        });
    }

    /// The guest key for the Calls channel `channel_id`, while this device is in a call there as a guest.
    pub(crate) fn guest_voice_key(&self, channel_id: &str) -> Option<CallKeyInfo> {
        let st = self.calls.lock().unwrap();
        let (_, cid) = st.huddle.joined.as_ref()?;
        let g = st.huddle.guest.calls.get(cid)?;
        if g.huddle_id != channel_id { return None; }
        let (key_b64, epoch) = g.key.clone()?;
        Some(CallKeyInfo { key_b64, epoch, ring_index: super::gate::ring_index_for_epoch(epoch), rotates_at_ms: None })
    }

    /// After a move this device made: when the target landed as a guest, hand them the room key.
    pub(crate) fn after_move(&self, resp: &Value, call_id: &str, huddle_id: Option<String>, guest_user: &str) {
        let landed = resp.get("call_id").and_then(Value::as_str).filter(|c| !c.is_empty()).unwrap_or(call_id).to_owned();
        if resp.get("target_lacks_access").and_then(Value::as_bool) != Some(true) || landed.is_empty() { return; }
        let Some(huddle_id) = huddle_id else { return };
        let Some(server_id) = self.server_of_channel(&huddle_id) else { return };
        {
            let mut st = self.calls.lock().unwrap();
            let now = now_ms();
            st.huddle.guest.prune_moves(now);
            st.huddle.guest.moves.insert((landed.clone(), guest_user.to_owned()), (huddle_id.clone(), server_id.clone(), now));
        }
        let e = self.arc();
        let guest = guest_user.to_owned();
        tokio::spawn(async move { let _ = e.deliver_guest_key(&landed, &huddle_id, &server_id, &guest).await; });
    }

    /// Derive the current ROOM key and wrap it to every device of the guest. `Ok(false)` = nothing to send
    /// (we hold no key / the guest has no devices).
    pub(crate) async fn deliver_guest_key(&self, call_id: &str, huddle_id: &str, server_id: &str, guest_user: &str) -> crate::Result<bool> {
        use cl_crypto::envelope::{encrypt_for_devices, RecipientDevice, SenderIdentity};
        let Some(key) = self.voice_key(huddle_id) else { return Ok(false) };
        let (Some(me), Some(my_device)) = (self.user_id(), self.device_id()) else { return Ok(false) };
        let devices: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/members/{guest_user}/devices"), None::<&()>, true).await?;
        let recipients: Vec<RecipientDevice> = devices.as_array().into_iter().flatten().filter_map(|d| Some(RecipientDevice {
            device_id: d.get("device_id")?.as_str()?.to_owned(),
            identity_pub_b64: d.get("identity_pub_b64").and_then(Value::as_str).unwrap_or_default().to_owned(),
            spk_pub_b64: d.get("spk_pub_b64").and_then(Value::as_str).unwrap_or_default().to_owned(),
            spk_sig_b64: d.get("sig_b64").and_then(Value::as_str).unwrap_or_default().to_owned(),
            otp: None,
        })).collect();
        if recipients.is_empty() { return Ok(false); }
        let identity = self.identity()?;
        let identity_pub = cl_crypto::encoding::b64(identity.verifying_key().as_bytes());
        let sender = SenderIdentity { signing_key: &identity, identity_pub_b64: &identity_pub, user_id: &me, device_id: Some(&my_device) };
        let plain = zeroize::Zeroizing::new(json!({
            "client_msg_id": format!("gk-{call_id}-{}", now_ms()),
            "type": GUEST_CALL_KEY_TYPE, "call_id": call_id, "channel_id": huddle_id, "epoch": key.epoch, "key_b64": key.key_b64,
        }).to_string());
        let Ok(enc) = encrypt_for_devices(&plain, &sender, &recipients, None) else { return Ok(false) };
        if enc.wrapped_device_ids.is_empty() { return Ok(false); }
        let _: Value = self.api.request(Method::POST, &format!("/huddles/calls/{call_id}/guest-key"), Some(&json!({ "user_id": guest_user, "envelope_b64": enc.envelope_b64 })), true).await?;
        Ok(true)
    }

    /// `huddle:guest_key` — a holder's envelope for the call this device is a guest of.
    pub(crate) fn on_guest_key(&self, data: &Value) {
        let (Some(call_id), Some(huddle_id), Some(sender), Some(env)) = (
            data.get("call_id").and_then(Value::as_str), data.get("huddle_id").and_then(Value::as_str),
            data.get("sender_user_id").and_then(Value::as_str), data.get("envelope_b64").and_then(Value::as_str),
        ) else { return };
        let (call_id, huddle_id, sender, env) = (call_id.to_owned(), huddle_id.to_owned(), sender.to_owned(), env.to_owned());
        let e = self.arc();
        tokio::spawn(async move { e.accept_guest_key(&call_id, &huddle_id, &sender, &env).await });
    }

    async fn accept_guest_key(&self, call_id: &str, huddle_id: &str, relay_sender: &str, envelope_b64: &str) {
        let server_id = {
            let st = self.calls.lock().unwrap();
            match st.huddle.guest.calls.get(call_id) {
                Some(g) if g.huddle_id == huddle_id => g.server_id.clone(),
                _ => return, // not the call we are a guest of
            }
        };
        let Some(my_device) = self.device_id() else { return };
        // Replay: an ephemeral key this device already opened is not a new key.
        let eph = cl_crypto::envelope::peek_eph_key(envelope_b64).ok();
        if eph.as_deref().is_some_and(|e| self.with_store(|s| cl_store::repo::eph_seen(s.conn(), e)).unwrap_or(false)) { return; }
        let Ok(dec) = self.open_envelope(envelope_b64, &my_device) else { return };
        // It authenticated: spend its ephemeral key and burn the one-time prekey it used (L1), whatever is decided below.
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            cl_store::repo::eph_mark(c, &dec.eph_key_b64, now_ms())?;
            if let Some(id) = dec.otp_consumed { cl_store::repo::delete_prekey(c, "otp", id)?; }
            Ok(())
        });
        let (Some(su), Some(sd)) = (dec.sender_user_id.clone(), dec.sender_device_id.clone()) else { return };
        if su != relay_sender || Some(&su) == self.user_id().as_ref() && sd == my_device { return; }
        let Some(server_id) = server_id.or_else(|| self.server_of_channel(huddle_id)) else { return };
        if self.attribute_distributor(&server_id, &su, &sd, &dec.sender_identity_pub_b64).await.is_err() { return; }
        let Some((key_b64, epoch)) = parse_guest_key_content(&dec.content_json, call_id, huddle_id) else { return };
        // The server routes a guest's key request only to participants who can SEE the call's channel, and a moderator who
        // moves someone in holds the channel's key: a sender who cannot view it is not one of them.
        if !self.distributor_can_view(&server_id, huddle_id, &su).await { return; }
        // Epochs are small counters: one far beyond the channel's latest known epoch is a pin-the-guest-forever attempt.
        let latest = self.server_layout(&server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == huddle_id)).map(|c| c.latest_epoch);
        if latest.is_some_and(|l| epoch > i64::from(l) + 1) { return; }
        {
            let mut st = self.calls.lock().unwrap();
            let Some(g) = st.huddle.guest.calls.get_mut(call_id) else { return };
            // A newer epoch replaces an older one; the same epoch is a duplicate.
            if g.key.as_ref().is_some_and(|(_, e)| *e >= epoch) { return; }
            g.key = Some((key_b64, epoch));
        }
        self.call_key_notify.notify_waiters();
    }

    /// `huddle:guest_key_request` — a guest of a call we are in (or just moved someone into) asks.
    pub(crate) fn on_guest_key_request(&self, data: &Value) {
        let (Some(call_id), Some(huddle_id), Some(server_id), Some(guest)) = (
            data.get("call_id").and_then(Value::as_str), data.get("huddle_id").and_then(Value::as_str),
            data.get("server_id").and_then(Value::as_str), data.get("guest_user_id").and_then(Value::as_str),
        ) else { return };
        let serve = {
            let mut st = self.calls.lock().unwrap();
            let now = now_ms();
            st.huddle.guest.prune_moves(now);
            let in_call = st.huddle.joined.as_ref().is_some_and(|(_, c)| c == call_id);
            let moved = st.huddle.guest.moves.contains_key(&(call_id.to_owned(), guest.to_owned()));
            should_serve_request(self.user_id().as_deref(), guest, in_call, moved)
        };
        if !serve { return; }
        let (e, call_id, huddle_id, server_id, guest) = (self.arc(), call_id.to_owned(), huddle_id.to_owned(), server_id.to_owned(), guest.to_owned());
        tokio::spawn(async move { let _ = e.deliver_guest_key(&call_id, &huddle_id, &server_id, &guest).await; });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";

    fn content(call: &str, chan: &str, epoch: i64, key: &str) -> String {
        json!({ "type": GUEST_CALL_KEY_TYPE, "call_id": call, "channel_id": chan, "epoch": epoch, "key_b64": key }).to_string()
    }

    #[test]
    fn key_is_accepted_only_for_exactly_this_call_and_channel() {
        assert_eq!(parse_guest_key_content(&content("c1", "h1", 3, K), "c1", "h1"), Some((K.to_owned(), 3)));
        assert_eq!(parse_guest_key_content(&content("c2", "h1", 3, K), "c1", "h1"), None, "another call");
        assert_eq!(parse_guest_key_content(&content("c1", "h2", 3, K), "c1", "h1"), None, "another channel");
    }

    #[test]
    fn malformed_content_is_refused() {
        assert_eq!(parse_guest_key_content(&content("c1", "h1", 0, K), "c1", "h1"), None, "epoch < 1");
        assert_eq!(parse_guest_key_content(&content("c1", "h1", 1_000_001, K), "c1", "h1"), None, "epoch too high");
        assert_eq!(parse_guest_key_content(&content("c1", "h1", 1, "short"), "c1", "h1"), None, "not 32 bytes");
        assert_eq!(parse_guest_key_content(&content("c1", "h1", 1, "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8!"), "c1", "h1"), None, "bad alphabet");
        assert_eq!(parse_guest_key_content("not json", "c1", "h1"), None);
        let wrong_type = json!({ "type": "channel_key", "call_id": "c1", "channel_id": "h1", "epoch": 1, "key_b64": K }).to_string();
        assert_eq!(parse_guest_key_content(&wrong_type, "c1", "h1"), None, "other key material is never a guest key");
        assert!(parse_guest_key_content(&content("c1", "h1", 1, &format!("{K}=")), "c1", "h1").is_some(), "optional padding");
    }

    #[test]
    fn requests_are_served_by_call_participants_and_the_mover_only() {
        assert!(should_serve_request(Some("me"), "guest", true, false));
        assert!(should_serve_request(Some("me"), "guest", false, true));
        assert!(!should_serve_request(Some("me"), "guest", false, false));
        assert!(!should_serve_request(Some("guest"), "guest", true, true), "never for itself");
        assert!(!should_serve_request(None, "guest", true, true));
    }

    #[test]
    fn guest_state_remembers_and_forgets_calls() {
        let mut s = GuestState::default();
        s.calls.insert("c1".into(), GuestCall { huddle_id: "h1".into(), server_id: None, key: None });
        assert!(s.is_guest_of("c1"));
        s.forget_call("c1");
        assert!(!s.is_guest_of("c1"));
        s.moves.insert(("c".into(), "u".into()), ("h".into(), "s".into(), 0));
        s.prune_moves(GUEST_MOVE_SERVE_WINDOW_MS + 1);
        assert!(s.moves.is_empty());
    }

    // ── sec-fix-core M5 / L1: who may hand a guest the room key, and only once ──────────────────────────

    use crate::key_owed::tests::{open_at};
    use cl_crypto::envelope::{self, RecipientDevice, SenderIdentity};
    use std::sync::{Arc, Mutex};

    fn guest_env(e: &Engine, key: &ed25519_dalek::SigningKey, epoch: i64) -> String {
        let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
        let spk = e.with_store(|s| cl_store::repo::signed_prekeys(s.conn()).unwrap().remove(0));
        let me = RecipientDevice { device_id: "dev-1".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: spk.pub_b64, spk_sig_b64: spk.sig_b64.unwrap(), otp: None };
        let sender = SenderIdentity { signing_key: key, identity_pub_b64: &pubk, user_id: "peer", device_id: Some("sd1") };
        envelope::encrypt_for_devices(&content("call1", "h1", epoch, K), &sender, &[me], None).unwrap().envelope_b64
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_guest_key_from_a_sender_who_cannot_view_the_channel_or_one_that_replays_is_refused() {
        let key = cl_crypto::keys::generate_ed25519();
        let sender_pub = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
        let viewers = Arc::new(Mutex::new(r#"{"all":false,"user_ids":["someone-else"]}"#.to_owned()));
        let v2 = viewers.clone();
        let log = Arc::new(Mutex::new(vec![]));
        let port = crate::key_pacing::tests::serve(log, move |m, p, _| match (m, p) {
            ("GET", x) if x.contains("/members/peer/devices") => (200, json!([{ "device_id": "sd1", "identity_pub_b64": sender_pub }]).to_string()),
            ("GET", x) if x.ends_with("/viewers") => (200, v2.lock().unwrap().clone()),
            _ => (200, "{}".into()),
        }).await;
        let dir = tempfile::tempdir().unwrap();
        let e = open_at(port, &dir.path().join("g.db"));
        e.calls.lock().unwrap().huddle.guest.calls.insert("call1".into(), GuestCall { huddle_id: "h1".into(), server_id: Some("s1".into()), key: None });
        let have = |e: &Engine| e.calls.lock().unwrap().huddle.guest.calls.get("call1").and_then(|g| g.key.clone());
        // 1. a member who cannot see the channel (any member can wrap to the guest's public bundle) gets no key in.
        let env1 = guest_env(&e, &key, 3);
        e.accept_guest_key("call1", "h1", "peer", &env1).await;
        assert!(have(&e).is_none(), "not a viewer of the channel");
        // The envelope AUTHENTICATED, so its ephemeral key is spent: replaying it later (when the sender IS a viewer) is refused too.
        *viewers.lock().unwrap() = r#"{"all":false,"user_ids":["peer"]}"#.to_owned();
        e.accept_guest_key("call1", "h1", "peer", &env1).await;
        assert!(have(&e).is_none(), "replay of a spent envelope");
        // 2. a fresh envelope from a viewer installs.
        let env2 = guest_env(&e, &key, 3);
        e.accept_guest_key("call1", "h1", "peer", &env2).await;
        assert_eq!(have(&e), Some((K.to_owned(), 3)));
        // 3. the same envelope again changes nothing; nor does an older epoch.
        e.accept_guest_key("call1", "h1", "peer", &env2).await;
        let env3 = guest_env(&e, &key, 2);
        e.accept_guest_key("call1", "h1", "peer", &env3).await;
        assert_eq!(have(&e), Some((K.to_owned(), 3)));
    }
}
