//! Calls — the engine half of DM / group calls and server voice channels (docs/handoff/calls-core.md).
//!
//! The UI owns the media (LiveKit native SDK). This module owns everything around it, ported
//! from the desktop client:
//!
//! - **REST** (`/calls/*`, desktop `Dashboard.startGlobalCall` / `acceptGlobalCall`, `ChatPane.startCall`);
//! - **the call key**: generated on start, broadcast as an E2EE `call_key` message, stored in
//!   [`key_store::CallKeyStore`], handed to joiners who ask (`call_key_request`), rotated every
//!   10 minutes ([`share`]); and the **fail-closed key gate** ([`gate`]) — a room is never
//!   connected without its key;
//! - **ringing**: there is no WS ring event. A `call_key` message from someone else for a live
//!   call IS the invitation ([`Engine::on_call_key_content`]); the API's data push (`{t:call}`)
//!   only wakes the app so it can pull that message;
//! - **WS events** `call:ended`, `call:answered_elsewhere`, `call:solo_kick`, `call:media_state`,
//!   `channel:voice_state` and the push `call_end`;
//! - **call history rows** (`call_key` rows rendered as "X started a call · 01:23" / "Call ended").
pub mod gate;
pub mod key_store;
pub mod share;

pub mod missed;
pub mod presence;
pub mod rejoin;

mod flow;
mod guest;
mod huddle;
pub mod takeover;
mod voice;
#[cfg(test)]
mod huddle_tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use cl_store::repo::{self, Message};
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

pub use gate::{CallKeyGate, CALL_KEY_DEGRADED_GRACE_MS, CALL_KEY_STALL_MS};
pub use key_store::{CallKeyDecision, CallKeyStore, CALL_KEY_ROTATION_MS};
pub use huddle::{ForceMove, HuddleCall, HuddleSession, VoiceModeration, PRESENCE_RECONCILE_MS};
pub use voice::{VoiceChannelPresence, VoiceMember, VoiceSession};

/// Desktop's incoming-call ring lasts 15 s (`Dashboard`'s `globalIncomingCall` timeout).
pub const CALL_RING_TIMEOUT_MS: u64 = 15_000;

const MAX_DEAD: usize = 200;

/// A call that is ringing on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingCall {
    pub conversation_id: String,
    pub call_id: String,
    pub caller_user_id: String,
    /// The caller's name (DM) or the group's title (group), when known.
    pub caller_name: Option<String>,
    pub is_group: bool,
}

/// Why a ring stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingStop {
    Timeout,
    Ended,
    AnsweredElsewhere,
    Dismissed,
    Answered,
    /// `call:declined_elsewhere`: the same account declined on another device (iOS VoIP contract).
    DeclinedElsewhere,
}

impl RingStop {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Ended => "ended",
            Self::AnsweredElsewhere => "answered_elsewhere",
            Self::Dismissed => "dismissed",
            Self::Answered => "answered",
            Self::DeclinedElsewhere => "declined_elsewhere",
        }
    }
}

/// A media key the UI hands to the LiveKit key provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallKeyInfo {
    /// Standard base64 of the 32 raw key bytes.
    pub key_b64: String,
    pub epoch: i64,
    /// LiveKit key-ring slot for this epoch (1..=15); also install at index 0. See [`gate::ring_index_for_epoch`].
    pub ring_index: u32,
    pub rotates_at_ms: Option<i64>,
}

fn key_info(e: &key_store::CallKeyEntry) -> CallKeyInfo {
    CallKeyInfo { key_b64: e.key_b64.clone(), epoch: e.epoch, ring_index: gate::ring_index_for_epoch(e.epoch), rotates_at_ms: e.rotates_at_ms }
}

/// What `start_call` / `join_call` give the UI to build the room.
#[derive(Debug, Clone)]
pub struct CallSession {
    pub call_id: String,
    pub conversation_id: String,
    pub livekit_url: String,
    pub livekit_token: String,
    /// The start merged into a session that already existed (nobody is rung again).
    pub joined: bool,
    /// This device started the call (a hang-up with nobody else present cancels the ring).
    pub is_initiator: bool,
    /// The key if this device already holds it (it started the call, or the `call_key` arrived
    /// first). `None` = the UI must wait on [`Engine::call_key_gate`] / [`Engine::wait_for_call_key`].
    pub key: Option<CallKeyInfo>,
}

/// `GET /calls/:id/status`, `GET /calls/conversation/:id/active`, `POST /calls/bulk_status` rows.
#[derive(Debug, Clone, Default)]
pub struct CallStatus {
    pub call_id: String,
    pub active: bool,
    pub created_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
    pub participants: u32,
    pub participant_ids: Vec<String>,
    pub conversation_id: Option<String>,
    /// The status check itself failed (LiveKit unreachable): inconclusive, never "ended".
    pub error: bool,
    /// The server refused to say (`not_found` / `not_member`).
    pub withheld: bool,
}

pub(crate) fn parse_status(call_id: &str, v: &Value) -> CallStatus {
    let ms = |k: &str| v.get(k).and_then(Value::as_str).and_then(cl_crypto::time::parse_iso_ms);
    CallStatus {
        call_id: v.get("session_id").and_then(Value::as_str).unwrap_or(call_id).to_owned(),
        active: v.get("active").and_then(Value::as_bool).unwrap_or(false),
        created_at_ms: ms("created_at"),
        ended_at_ms: ms("ended_at"),
        participants: v.get("participants").and_then(Value::as_u64).unwrap_or(0) as u32,
        participant_ids: v.get("participant_ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default(),
        conversation_id: v.get("conversation_id").and_then(Value::as_str).map(str::to_owned),
        error: v.get("error").and_then(Value::as_bool).unwrap_or(false),
        withheld: v.get("_status").is_some(),
    }
}

/// A ring is raised only for the conversation the call really belongs to. `None` = the server did not say (an older API): as before.
pub(crate) fn ring_matches_call_conversation(call_conversation: Option<&str>, key_conversation: &str) -> bool {
    call_conversation.is_none_or(|c| c.is_empty() || c == key_conversation)
}

/// The call this device is in (DM / group).
pub(crate) struct ActiveCall {
    pub conversation_id: String,
    pub call_id: String,
    pub is_initiator: bool,
    /// The LiveKit room is connected (reported by the UI).
    pub room_connected: bool,
    /// Identities of the people in the room (user ids), reported by the UI.
    pub participants: Vec<String>,
    pub generation: u64,
}

/// Call-history cache row (what `bulk_status` said last).
#[derive(Debug, Clone)]
pub(crate) struct RowStatus {
    pub active: bool,
    pub created_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
}

pub(crate) struct CallsState {
    pub keys: CallKeyStore,
    pub limiter: share::KeyResponseLimiter,
    pub decrypt_gate: share::MinGapGate,
    pub incoming: HashMap<String, IncomingCall>,
    /// Calls known to be over (ended / answered elsewhere / dismissed): never ring again.
    pub dead: VecDeque<String>,
    pub active: Option<ActiveCall>,
    pub next_generation: u64,
    pub rows: HashMap<String, RowStatus>,
    pub voice: voice::VoiceState,
    pub huddle: huddle::HuddleState,
}

impl CallsState {
    pub fn new() -> Self {
        Self {
            keys: CallKeyStore::default(),
            limiter: share::KeyResponseLimiter::default(),
            decrypt_gate: share::MinGapGate::new(share::CALL_KEY_DECRYPT_REQUEST_MIN_GAP_MS),
            incoming: HashMap::new(),
            dead: VecDeque::new(),
            active: None,
            next_generation: 1,
            rows: HashMap::new(),
            voice: Default::default(),
            huddle: Default::default(),
        }
    }

    pub fn is_dead(&self, call_id: &str) -> bool {
        self.dead.iter().any(|d| d == call_id)
    }

    pub fn mark_dead(&mut self, call_id: &str) {
        if !self.is_dead(call_id) {
            self.dead.push_back(call_id.to_owned());
            while self.dead.len() > MAX_DEAD {
                self.dead.pop_front();
            }
        }
    }
}

/// Is this `key_id` a mid-call key (handed to a joiner, minted by a lone joiner, or a rotation)
/// rather than the call's start? Desktop `dmInbound.isCallKeyControl`.
pub fn is_call_key_control(content: &Value) -> bool {
    if content.get("type").and_then(Value::as_str) != Some("call_key") {
        return false;
    }
    match content.get("key_id").and_then(Value::as_str) {
        Some(id) => id == share::CALL_KEY_ID_SHARE || id == share::CALL_KEY_ID_MINT || id.starts_with("rotate-"),
        None => false,
    }
}

/// Structural check of a `call_key` payload (desktop `contentValidation.call_key`).
pub fn call_key_problem(c: &Value) -> Option<&'static str> {
    let id_ok = |k: &str| c.get(k).and_then(Value::as_str).is_some_and(|s| !s.is_empty() && s.chars().count() <= 256);
    if !id_ok("call_id") {
        return Some("call_key.call_id must be a string id");
    }
    if !c.get("epoch").is_some_and(|e| e.as_f64().is_some_and(f64::is_finite)) {
        return Some("call_key.epoch must be a number");
    }
    if !c.get("e2ee_key_b64").and_then(Value::as_str).is_some_and(|s| !s.is_empty() && s.len() <= 512) {
        return Some("call_key.e2ee_key_b64 must be a string");
    }
    None
}

pub fn call_key_request_problem(c: &Value) -> Option<&'static str> {
    c.get("call_id").and_then(Value::as_str).is_some_and(|s| !s.is_empty() && s.chars().count() <= 256).then_some(()).map_or(Some("call_key_request.call_id must be a string id"), |_| None)
}

fn api_err(e: cl_net::NetError) -> SyncError {
    match e.status() {
        Some(409) => SyncError::State("This call was already answered on your other device.".into()),
        _ => SyncError::Net(e),
    }
}

impl Engine {
    // ── state accessors ────────────────────────────────────────────────────────

    fn calls_lock(&self) -> std::sync::MutexGuard<'_, CallsState> {
        self.calls.lock().unwrap()
    }

    /// The calls ringing on this device right now.
    pub fn incoming_calls(&self) -> Vec<IncomingCall> {
        self.calls_lock().incoming.values().cloned().collect()
    }

    /// The call this device is in, if any: `(conversation_id, call_id, is_initiator)`.
    pub fn active_call(&self) -> Option<(String, String, bool)> {
        self.calls_lock().active.as_ref().map(|a| (a.conversation_id.clone(), a.call_id.clone(), a.is_initiator))
    }

    /// The current media key for a call, if this device holds one.
    pub fn call_key(&self, conversation_id: &str, call_id: &str) -> Option<CallKeyInfo> {
        self.calls_lock().keys.get(Some(conversation_id), call_id).map(key_info)
    }

    /// The fail-closed gate: connect the room ONLY on `Connect`. `waiting_since_ms` = when the
    /// UI started waiting (drives `stalled` only — it never turns into a plaintext connect).
    pub fn call_key_gate(&self, conversation_id: &str, call_id: &str, waiting_since_ms: Option<i64>) -> CallKeyGate {
        let held = self.calls_lock().keys.get(Some(conversation_id), call_id).filter(|e| !e.key_b64.is_empty()).map(|e| (e.key_b64.clone(), e.epoch));
        gate::resolve_dm_gate(held, waiting_since_ms, now_ms())
    }

    /// Wait (up to `timeout_ms`) until a key for the call is held. Fail-closed: `None` on timeout
    /// means "do NOT connect".
    pub async fn wait_for_call_key(&self, conversation_id: &str, call_id: &str, timeout_ms: u64) -> Option<CallKeyInfo> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let notified = self.call_key_notify.notified();
            tokio::pin!(notified);
            // Register for the wake-up BEFORE reading, so a key landing in between is not missed.
            notified.as_mut().enable();
            // ios-nse: a key the Notification Service Extension pulled lands as a hand-over row, not a notify: look every half second.
            self.import_handoff_calls();
            if let Some(k) = self.call_key(conversation_id, call_id) {
                return Some(k);
            }
            let slice = std::cmp::min(deadline, tokio::time::Instant::now() + Duration::from_millis(500));
            if tokio::time::timeout_at(slice, notified).await.is_err() && tokio::time::Instant::now() >= deadline {
                self.import_handoff_calls();
                return self.call_key(conversation_id, call_id);
            }
        }
    }

    // ── REST ───────────────────────────────────────────────────────────────────

    /// Start a call in a DM / group (desktop `ChatPane.startCall` + `Dashboard.startGlobalCall`).
    ///
    /// The key is generated while `POST /calls/start` is in flight. If the server MERGED the
    /// start into a session that already exists (`joined: true`), nothing is broadcast — the
    /// original caller's `call_key` is (or will be) in the store.
    pub async fn start_call(&self, conversation_id: &str) -> Result<CallSession> {
        let me = self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))?;
        let key_b64 = cl_crypto::encoding::b64(cl_crypto::blob::generate_file_key().as_ref());
        let res: Value = self.api.request(Method::POST, "/calls/start", Some(&json!({ "conversation_id": conversation_id })), true).await.map_err(api_err)?;
        let call_id = res.get("session_id").and_then(Value::as_str).ok_or_else(|| SyncError::State("The server did not return a call.".into()))?.to_owned();
        let joined = res.get("joined").and_then(Value::as_bool).unwrap_or(false);
        let livekit_url = res.get("livekit_url").and_then(Value::as_str).unwrap_or("").to_owned();
        let livekit_token = res.get("livekit_token").and_then(Value::as_str).unwrap_or("").to_owned();
        if livekit_url.is_empty() {
            if !joined {
                let _ = self.api.request::<Value>(Method::POST, &format!("/calls/{call_id}/end"), Some(&json!({})), true).await;
            }
            return Err(SyncError::State("The server did not return a LiveKit connection URL.".into()));
        }
        if joined {
            self.begin_active_call(conversation_id, &call_id, false);
            let key = self.call_key(conversation_id, &call_id);
            return Ok(CallSession { call_id, conversation_id: conversation_id.into(), livekit_url, livekit_token, joined: true, is_initiator: false, key });
        }
        // Record OUR OWN key: nothing else can — the device list the key is broadcast to
        // excludes this device, so the store would never learn it.
        {
            let mut st = self.calls_lock();
            st.keys.record_local(conversation_id, &call_id, &key_b64, &me, true, Some(1), now_ms());
        }
        self.call_key_notify.notify_waiters();
        let content = json!({
            "client_msg_id": cl_crypto::channel::random_uuid(),
            "type": "call_key",
            "call_id": call_id,
            "epoch": 1,
            "e2ee_key_b64": key_b64,
            "key_id": key_store::CALL_KEY_ID_INITIAL,
            "rotates_at": cl_crypto::time::to_iso(now_ms() + CALL_KEY_ROTATION_MS),
        });
        let sent = self.send_control_counted(conversation_id, &content, None).await;
        // The key reached nobody else (every other device lacked a usable prekey bundle, or the roster listed none): the
        // server has already rung them (push / VoIP), but no key is coming, so an answer could only sit on "securing"
        // until it gave up. Treat it like a failed send. `Ok` with only this account's own devices counts as nobody.
        let failure = match sent {
            Err(e) => Some(e),
            Ok(s) if s.other_user_devices == 0 && s.held_out == 0 => {
                self.emit(EngineEvent::Diagnostic(format!("call key reached no other device ({} own); call not started", s.devices)));
                Some(SyncError::State("Couldn't send this call's encryption key to anyone in the conversation, so the call wasn't started. Try again in a moment.".into()))
            }
            Ok(_) => None,
        };
        if let Some(e) = failure {
            // A session ringing the other side with no key coming: end it (desktop does too).
            let _ = self.api.request::<Value>(Method::POST, &format!("/calls/{call_id}/end"), Some(&json!({})), true).await;
            self.calls_lock().keys.forget(&call_id);
            return Err(e);
        }
        self.insert_local_call_row(conversation_id, &content);
        self.begin_active_call(conversation_id, &call_id, true);
        let key = self.call_key(conversation_id, &call_id);
        Ok(CallSession { call_id, conversation_id: conversation_id.into(), livekit_url, livekit_token, joined: false, is_initiator: true, key })
    }

    /// Answer a ringing call (or join any live call of a conversation you belong to).
    /// A 409 ("answered on your other device") surfaces as the desktop's wording:
    /// "This call was already answered on your other device."
    pub async fn join_call(&self, conversation_id: &str, call_id: &str) -> Result<CallSession> {
        let res: Value = self.api.request(Method::POST, &format!("/calls/{call_id}/join"), Some(&json!({})), true).await.map_err(|e| {
            // The ring is over whichever way the join failed.
            if matches!(e.status(), Some(409 | 404 | 403)) {
                self.stop_ring(call_id, if e.status() == Some(409) { RingStop::AnsweredElsewhere } else { RingStop::Ended }, true);
            }
            api_err(e)
        })?;
        let livekit_url = res.get("livekit_url").and_then(Value::as_str).unwrap_or("").to_owned();
        let livekit_token = res.get("livekit_token").and_then(Value::as_str).unwrap_or("").to_owned();
        if livekit_url.is_empty() {
            return Err(SyncError::State("The server did not return a LiveKit connection URL.".into()));
        }
        self.stop_ring(call_id, RingStop::Answered, false);
        self.begin_active_call(conversation_id, call_id, false);
        let key = self.call_key(conversation_id, call_id);
        Ok(CallSession { call_id: call_id.into(), conversation_id: conversation_id.into(), livekit_url, livekit_token, joined: true, is_initiator: false, key })
    }

    /// Answer a call that is ringing here (looks up its conversation).
    pub async fn accept_call(&self, call_id: &str) -> Result<CallSession> {
        let conv = self.calls_lock().incoming.get(call_id).map(|i| i.conversation_id.clone());
        let conv = match conv {
            Some(c) => c,
            None => {
                let st = self.call_status(call_id).await?;
                st.conversation_id.ok_or_else(|| SyncError::State("This call has ended.".into()))?
            }
        };
        self.join_call(&conv, call_id).await
    }

    /// Hang up `call_id`. Leaves locally (cancels the key tasks); and, exactly like desktop's
    /// `handleDisconnectCall`, tells the server to END the call only when this device started it
    /// and nobody else is in it (`participant_count` = people in the room including you).
    /// Nothing happens (and nothing is sent) unless `call_id` is the call this device is in NOW.
    pub async fn hang_up(&self, call_id: &str, participant_count: u32) {
        let active = {
            let mut st = self.calls_lock();
            if st.active.as_ref().map(|a| a.call_id.as_str()) != Some(call_id) {
                return;
            }
            st.active.take()
        };
        let Some(a) = active else { return };
        self.calls_lock().keys.forget(&a.call_id);
        if a.is_initiator && participant_count <= 1 {
            let _ = self.end_call(&a.call_id).await;
        }
    }

    /// `POST /calls/:id/end` — ends the call for everyone.
    pub async fn end_call(&self, call_id: &str) -> Result<()> {
        let _: Value = self.api.request(Method::POST, &format!("/calls/{call_id}/end"), Some(&json!({})), true).await?;
        self.mark_call_over(call_id, true);
        Ok(())
    }

    /// Decline / dismiss a ring locally (desktop just clears the card; nothing is sent).
    pub fn dismiss_incoming(&self, call_id: &str) {
        self.stop_ring(call_id, RingStop::Dismissed, true);
    }

    /// `POST /calls/:id/decline` ("not taking this on this device"): the account's OTHER devices stop ringing,
    /// the call goes on for everyone else, the caller is not told. Best effort — the local ring is dismissed
    /// whatever the server says (an older server answers 404).
    pub async fn decline_call(&self, call_id: &str) -> Result<()> {
        let r: std::result::Result<Value, _> = self.api.request(Method::POST, &format!("/calls/{call_id}/decline"), Some(&json!({})), true).await;
        self.dismiss_incoming(call_id);
        r?;
        Ok(())
    }

    /// `POST /devices/voip-token {token, environment}` — the iPhone's PushKit token (idempotent; send on every start).
    pub async fn register_voip_token(&self, token: &str, environment: &str) -> Result<()> {
        let _: Value = self.api.request(Method::POST, "/devices/voip-token", Some(&json!({ "token": token, "environment": environment })), true).await?;
        Ok(())
    }

    /// `DELETE /devices/voip-token` — sign-out / calls off / token invalidated.
    pub async fn clear_voip_token(&self) -> Result<()> {
        let _: Value = self.api.request(Method::DELETE, "/devices/voip-token", None::<&()>, true).await?;
        Ok(())
    }

    pub async fn call_status(&self, call_id: &str) -> Result<CallStatus> {
        let v: Value = self.api.request(Method::GET, &format!("/calls/{call_id}/status"), None::<&()>, true).await?;
        Ok(parse_status(call_id, &v))
    }

    pub async fn active_call_status(&self, conversation_id: &str) -> Result<Option<CallStatus>> {
        let v: Value = self.api.request(Method::GET, &format!("/calls/conversation/{conversation_id}/active"), None::<&()>, true).await?;
        if v.get("active").and_then(Value::as_bool) != Some(true) {
            return Ok(None);
        }
        Ok(Some(parse_status("", &v)))
    }

    /// `POST /calls/bulk_status` (≤ 200 ids per request).
    pub async fn call_bulk_status(&self, call_ids: &[String]) -> Result<HashMap<String, CallStatus>> {
        let mut out = HashMap::new();
        for chunk in call_ids.chunks(200) {
            let v: Value = self.api.request(Method::POST, "/calls/bulk_status", Some(&json!({ "session_ids": chunk })), true).await?;
            if let Some(m) = v.as_object() {
                for (id, s) in m {
                    out.insert(id.clone(), parse_status(id, s));
                }
            }
        }
        Ok(out)
    }

    // ── lifecycle reported by the UI ───────────────────────────────────────────

    pub(crate) fn begin_active_call(&self, conversation_id: &str, call_id: &str, is_initiator: bool) {
        let generation = {
            let mut st = self.calls_lock();
            let generation = st.next_generation;
            st.next_generation += 1;
            st.decrypt_gate.reset();
            st.active = Some(ActiveCall { conversation_id: conversation_id.into(), call_id: call_id.into(), is_initiator, room_connected: false, participants: vec![], generation });
            generation
        };
        self.spawn_call_key_tasks(conversation_id.to_owned(), call_id.to_owned(), generation);
        // battery-3: call events ride the socket; a backgrounded app whose socket the grace closed gets it back for the call.
        self.bg_socket_for_call();
    }

    /// The UI reports the room: `connected` once LiveKit is connected, and the user ids of the
    /// people in it (LiveKit identities ARE user ids). Needed to answer key requests (only while
    /// connected) and to pick the rotator. Call again whenever the roster changes.
    pub fn call_room_state(&self, call_id: &str, connected: bool, participant_user_ids: Vec<String>) {
        let mut st = self.calls_lock();
        if let Some(a) = st.active.as_mut().filter(|a| a.call_id == call_id) {
            a.room_connected = connected;
            a.participants = participant_user_ids;
        }
    }

    /// The room could not decrypt a remote participant's media: ask the holders again (at most
    /// once every 10 s).
    pub fn call_decrypt_failed(&self, call_id: &str) {
        let (conv, pass) = {
            let mut st = self.calls_lock();
            let Some(conv) = st.active.as_ref().filter(|a| a.call_id == call_id && a.room_connected).map(|a| a.conversation_id.clone()) else { return };
            (conv, st.decrypt_gate.try_pass(now_ms()))
        };
        if pass {
            let e = self.arc();
            let call_id = call_id.to_owned();
            tokio::spawn(async move {
                let _ = e.send_key_request(&conv, &call_id).await;
            });
        }
    }

    // ── ringing ────────────────────────────────────────────────────────────────

    pub(crate) fn stop_ring(&self, call_id: &str, why: RingStop, dead: bool) {
        let removed = {
            let mut st = self.calls_lock();
            if dead {
                st.mark_dead(call_id);
            }
            st.incoming.remove(call_id).is_some()
        };
        if removed {
            self.emit(EngineEvent::CallRingStopped { call_id: call_id.to_owned(), reason: why });
        }
    }

    /// A call is over (`call:ended`, the `call_end` push, or we ended it): stop any ring, update
    /// the history row, drop its keys unless we are still in it.
    pub(crate) fn mark_call_over(&self, call_id: &str, emit_ended: bool) {
        let conv = {
            let mut st = self.calls_lock();
            st.mark_dead(call_id);
            let conv = st.incoming.get(call_id).map(|i| i.conversation_id.clone());
            let row = st.rows.entry(call_id.to_owned()).or_insert(RowStatus { active: false, created_at_ms: None, ended_at_ms: None });
            row.active = false;
            row.ended_at_ms.get_or_insert_with(now_ms);
            conv
        };
        self.stop_ring(call_id, RingStop::Ended, true);
        let affected = conv.into_iter().chain(self.conversations_with_call_row(call_id)).collect::<HashSet<_>>();
        if !affected.is_empty() {
            self.emit(EngineEvent::MessagesChanged(affected.into_iter().collect()));
        }
        if emit_ended {
            self.emit(EngineEvent::CallEnded { call_id: call_id.to_owned() });
        }
    }

    /// Conversations holding a `call_key` row for this call.
    fn conversations_with_call_row(&self, call_id: &str) -> Vec<String> {
        let like = format!("%\"call_id\":\"{call_id}\"%");
        self.with_store(|s| {
            let mut stmt = match s.conn().prepare("SELECT DISTINCT conversation_id FROM messages WHERE kind = 'call_key' AND content_json LIKE ?1") {
                Ok(s) => s,
                Err(_) => return vec![],
            };
            stmt.query_map([like], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
        })
    }

    /// A verified `call_key` from someone else for a live call rings the phone.
    pub(crate) fn maybe_ring(&self, conversation_id: &str, call_id: &str, caller_user_id: &str) {
        let (already, dead) = {
            let st = self.calls_lock();
            (st.incoming.contains_key(call_id) || st.active.as_ref().is_some_and(|a| a.call_id == call_id), st.is_dead(call_id))
        };
        if already || dead {
            return;
        }
        let is_group = self.with_store(|s| repo::conversations(s.conn())).unwrap_or_default().iter().find(|c| c.id == conversation_id).is_some_and(|c| c.kind == "group");
        let caller_name = if is_group {
            self.with_store(|s| repo::conversations(s.conn())).unwrap_or_default().into_iter().find(|c| c.id == conversation_id).and_then(|c| c.title)
        } else {
            self.user_name(caller_user_id)
        };
        let ring = IncomingCall { conversation_id: conversation_id.into(), call_id: call_id.into(), caller_user_id: caller_user_id.into(), caller_name, is_group };
        let e = self.arc();
        tokio::spawn(async move {
            // Stale check (desktop `callStalenessPolicy`): a call the server says is over never
            // rings; a failed check is inconclusive and does not suppress the ring.
            if let Ok(st) = e.call_status(&ring.call_id).await {
                if !st.error && !st.active {
                    e.calls_lock().mark_dead(&ring.call_id);
                    return;
                }
                // security-3 L-5: the key arrived in THIS conversation, but a call has exactly one. A member who sends a `call_key` naming
                // a live call of another conversation (one both of us are in) must not make this phone ring as "<them> is calling" and
                // join the other room with the wrong key. The server names the call's conversation; a refusal changes nothing else.
                if !ring_matches_call_conversation(st.conversation_id.as_deref(), &ring.conversation_id) {
                    e.emit(EngineEvent::Diagnostic("call key not rung: the call belongs to another conversation".into()));
                    return;
                }
            }
            {
                let mut s = e.calls_lock();
                if s.is_dead(&ring.call_id) || s.incoming.contains_key(&ring.call_id) || s.active.as_ref().is_some_and(|a| a.call_id == ring.call_id) {
                    return;
                }
                s.incoming.insert(ring.call_id.clone(), ring.clone());
            }
            e.emit(EngineEvent::IncomingCall(ring.clone()));
            let id = ring.call_id.clone();
            let e2 = e.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(CALL_RING_TIMEOUT_MS)).await;
                e2.stop_ring(&id, RingStop::Timeout, false);
            });
        });
    }

    /// Everything the pipeline hands over for a verified `call_key` / `call_key_request`
    /// envelope (`sender_*` come from the decrypted, authorship-checked envelope).
    pub(crate) fn on_call_key_content(&self, conversation_id: &str, sender_user_id: &str, sender_device_id: &str, content: &Value) {
        let me = self.user_id().unwrap_or_default();
        match content.get("type").and_then(Value::as_str) {
            Some("call_key") if call_key_problem(content).is_none() => {
                let call_id = content["call_id"].as_str().unwrap_or_default();
                let epoch = content.get("epoch").and_then(Value::as_f64).map(|f| f as i64);
                let key_id = content.get("key_id").and_then(Value::as_str);
                let decision = {
                    let mut st = self.calls_lock();
                    st.keys.record_remote(key_store::RemoteKey {
                        conversation_id,
                        call_id,
                        key_b64: content["e2ee_key_b64"].as_str().unwrap_or_default(),
                        epoch,
                        sender_user_id,
                        // The pipeline only gets here for a sender the roster vouches for.
                        sender_is_member: Some(true),
                        key_id,
                        rotates_at: content.get("rotates_at").and_then(Value::as_str),
                        now_ms: now_ms(),
                    })
                };
                if decision == CallKeyDecision::Stored {
                    self.call_key_notify.notify_waiters();
                    self.emit(EngineEvent::CallKeyChanged { conversation_id: conversation_id.into(), call_id: call_id.into(), epoch: epoch.unwrap_or(1) });
                }
                // Only the call's START rings: a key handed to a joiner (`share`), a lone joiner's
                // fresh key (`mint`) or a rotation is about a call that is already running.
                let starts_call = key_id != Some(share::CALL_KEY_ID_SHARE) && !is_call_key_control(content) && epoch.is_none_or(|e| e <= 1);
                let live = content.get("rotates_at").and_then(Value::as_str).and_then(cl_crypto::time::parse_iso_ms).is_some_and(|t| t > now_ms());
                if starts_call && live && sender_user_id != me {
                    self.maybe_ring(conversation_id, call_id, sender_user_id);
                }
            }
            Some("call_key_request") if call_key_request_problem(content).is_none() => {
                let call_id = content["call_id"].as_str().unwrap_or_default();
                // The pipeline's authorship check is the sender-trust gate (`key_material`).
                let outcome = self.handle_key_request(conversation_id, call_id, sender_user_id, sender_device_id, true);
                if outcome != "scheduled" {
                    self.emit(EngineEvent::Diagnostic(format!("call key request not answered ({outcome})")));
                }
            }
            _ => {}
        }
    }

    // ── WS events ──────────────────────────────────────────────────────────────

    /// `call:*`, `channel:voice_state`. Returns true when handled.
    pub(crate) fn on_call_event(&self, name: &str, data: &Value) -> bool {
        let sid = data.get("session_id").and_then(Value::as_str).map(str::to_owned);
        match name {
            "call:ended" => {
                if let Some(id) = sid {
                    self.mark_call_over(&id, true);
                }
                true
            }
            "call:solo_kick" => {
                if let Some(id) = sid {
                    self.emit(EngineEvent::CallSoloKick { call_id: id });
                }
                true
            }
            "call:answered_elsewhere" => {
                // Our own join's echo is ignored (desktop `isOwnAnswerEcho`); an event without a
                // device id is still handled.
                let mine = data.get("device_id").and_then(Value::as_str).filter(|d| !d.is_empty());
                if mine.is_some() && mine == self.device_id().as_deref() {
                    return true;
                }
                if let Some(id) = sid {
                    self.stop_ring(&id, RingStop::AnsweredElsewhere, true);
                    self.emit(EngineEvent::CallAnsweredElsewhere { call_id: id });
                }
                true
            }
            "call:declined_elsewhere" => {
                // Same rules as answered-elsewhere: our own decline's echo is ignored.
                let mine = data.get("device_id").and_then(Value::as_str).filter(|d| !d.is_empty());
                if mine.is_some() && mine == self.device_id().as_deref() {
                    return true;
                }
                if let Some(id) = sid {
                    self.stop_ring(&id, RingStop::DeclinedElsewhere, true);
                }
                true
            }
            "call:media_state" => {
                self.on_voice_media_state(data);
                true
            }
            "channel:voice_state" => {
                self.on_voice_state(data);
                true
            }
            n if n.starts_with("huddle:") => self.on_huddle_event(n, data),
            _ => false,
        }
    }

    /// Push `{t: call, call_id}`: the app was woken to ring. Pulls (the `call_key` message that
    /// carries the invitation arrives through the normal pipeline, which rings), then returns the
    /// ring if it is live. `None` = nothing to ring for (stale, already answered, or the key
    /// message has not been delivered yet — then `IncomingCall` still fires if it lands).
    pub async fn on_push_call(&self, call_id: &str) -> Option<IncomingCall> {
        self.bg_note_wake();
        self.bg_socket_for_call();
        let _ = self.drain().await;
        // The ring is registered by a spawned task after its staleness check: give it a moment.
        for _ in 0..20 {
            if let Some(i) = self.calls_lock().incoming.get(call_id).cloned() {
                return Some(i);
            }
            if self.calls_lock().is_dead(call_id) {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.calls_lock().incoming.get(call_id).cloned()
    }

    /// Push `{t: call_end, call_id}`: stop ringing for it.
    pub fn on_push_call_end(&self, call_id: &str) {
        self.mark_call_over(call_id, true);
    }

    // ── call history rows (the "started a call · 01:23" bar) ───────────────────

    /// The call ids of the `call_key` rows in a conversation.
    pub(crate) fn call_ids_in(&self, conversation_id: &str) -> Vec<String> {
        let rows = self.with_store(|s| repo::messages_before(s.conn(), conversation_id, None, 500)).unwrap_or_default();
        let mut out: Vec<String> = Vec::new();
        for m in rows.iter().filter(|m| m.kind == "call_key") {
            if let Some(id) = serde_json::from_str::<Value>(&m.content_json).ok().and_then(|v| v.get("call_id").and_then(Value::as_str).map(str::to_owned)) {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        out
    }

    /// Refresh the call bars of a conversation (desktop's "bulk fetch call durations"): asks the
    /// server for every call in the thread that is not yet known to be over, then emits
    /// `MessagesChanged` if anything changed. Call when a thread opens and while an active call
    /// bar is on screen.
    pub async fn refresh_call_rows(&self, conversation_id: &str) -> Result<()> {
        // Never hold the calls lock while reading the store: the FFI's `messages()` takes them
        // in the other order (store, then calls).
        let in_thread = self.call_ids_in(conversation_id);
        let ids: Vec<String> = {
            let st = self.calls_lock();
            in_thread.into_iter().filter(|id| st.rows.get(id).is_none_or(|r| r.active)).collect()
        };
        if ids.is_empty() {
            return Ok(());
        }
        let fresh = self.call_bulk_status(&ids).await?;
        let mut changed = false;
        {
            let mut st = self.calls_lock();
            for (id, s) in fresh {
                let new = RowStatus { active: s.active, created_at_ms: s.created_at_ms, ended_at_ms: s.ended_at_ms };
                let differs = st.rows.get(&id).is_none_or(|o| o.active != new.active || o.ended_at_ms != new.ended_at_ms || o.created_at_ms != new.created_at_ms);
                if differs {
                    st.rows.insert(id, new);
                    changed = true;
                }
            }
        }
        if changed {
            self.emit(EngineEvent::MessagesChanged(vec![conversation_id.to_owned()]));
        }
        Ok(())
    }

    /// What a call bar shows for this call (desktop `ChatPane` call bar): `None` = not a call
    /// row. `state`: `unknown` (no status yet: "<name> started a call") | `active` | `ended`.
    pub fn call_row(&self, call_id: &str) -> CallRow {
        let st = self.calls_lock();
        match st.rows.get(call_id) {
            None => CallRow { call_id: call_id.to_owned(), state: "unknown", started_at_ms: None, duration_secs: None },
            Some(r) => {
                let started = r.created_at_ms;
                // An ended call with no end time on record has NO duration (not "now - start", which
                // kept counting under a "Call ended" label); only a live call measures against the clock.
                let end = if r.active { Some(now_ms()) } else { r.ended_at_ms };
                let secs = started.zip(end).map(|(s, e)| ((e - s) / 1000).max(0) as u32);
                CallRow { call_id: call_id.to_owned(), state: if r.active { "active" } else { "ended" }, started_at_ms: started, duration_secs: secs }
            }
        }
    }

    fn insert_local_call_row(&self, conversation_id: &str, content: &Value) {
        let Some(me) = self.user_id() else { return };
        let mut stored = content.clone();
        // The key lives in the call key store, never in the thread (desktop keeps it in the row;
        // a thread row has no use for it and retention would have to scrub it).
        if let Some(o) = stored.as_object_mut() {
            o.remove("e2ee_key_b64");
        }
        let now = cl_crypto::time::to_iso(now_ms());
        let id = content.get("client_msg_id").and_then(Value::as_str).map_or_else(cl_crypto::channel::random_uuid, str::to_owned);
        let device = self.device_id();
        let _ = self.with_store(|s| {
            repo::insert_message(s.conn(), &Message {
                id,
                conversation_id: conversation_id.into(),
                author_user_id: Some(me),
                author_device_id: device,
                kind: "call_key".into(),
                content_json: stored.to_string(),
                body_text: None,
                sent_at: now.clone(),
                order_at: now,
                status: "sent".into(),
                edited_at: None,
                deleted: false,
                placeholder: false,
                saved: false,
                reply_to_id: None,
            })
        });
        self.emit(EngineEvent::MessagesChanged(vec![conversation_id.to_owned()]));
    }
}

/// A call bar's data.
#[derive(Debug, Clone)]
pub struct CallRow {
    pub call_id: String,
    pub state: &'static str,
    pub started_at_ms: Option<i64>,
    pub duration_secs: Option<u32>,
}

/// Desktop `fmtSecs`: `mm:ss`, or `h:mm:ss` from an hour.
pub fn format_call_duration(secs: u32) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

#[cfg(test)]
mod tests;
