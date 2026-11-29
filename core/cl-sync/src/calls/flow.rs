//! The I/O half of call-key sharing — desktop `hooks/useCallKeySharing.ts`:
//! REQUEST (while keyless), RESPOND (to a joiner), MINT (alone and keyless), ROTATE (every 10 min).
//! Timers and network around the pure decisions in `share.rs`. Never logs user ids, device ids or
//! who asked whom — reasons and counts only.
use std::time::Duration;

use cl_crypto::envelope::{self, RecipientDevice, SenderIdentity};
use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use serde_json::{json, Value};

use super::key_store::{next_rotation_epoch, CallKeyDecision, CALL_KEY_ROTATION_MS};
use super::share::*;
use crate::engine::{Engine, EngineEvent};
use crate::send::ENVELOPE_TYPE_CHAT;
use crate::{Result, SyncError};

const MINT_RECHECK_MS: u64 = 10_000;
const ROTATION_TICK_MS: i64 = 5_000;
const ROTATION_RETRY_BACKOFF_MS: i64 = 30_000;
const TICK_MS: u64 = 500;

/// What a control send was addressed to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ControlSent {
    /// Devices the envelope was wrapped for (and posted to).
    pub devices: usize,
    /// Of those, devices of OTHER accounts (not this account's own other devices).
    pub other_user_devices: usize,
    /// Devices of the addressed users that were deliberately LEFT OUT because the person never verified them (a verified contact's
    /// new device, `call_key_trust`). They get the key when they ask for it. A start whose key reached nobody ELSE only because of
    /// this is not a failed start.
    pub held_out: usize,
}

fn new_id() -> String {
    cl_crypto::channel::random_uuid()
}

fn new_key_b64() -> String {
    cl_crypto::encoding::b64(cl_crypto::blob::generate_file_key().as_ref())
}

impl Engine {
    /// Encrypt `content` for the conversation's devices — all of them, or only these users' — and
    /// post it, straight away (not through the outbox: call keys are only useful NOW, and
    /// desktop sends them the same way). The server leaves out only THIS device, so the sender's
    /// own other devices are included when `only_users` is `None` (self fan-out). Returns how many
    /// devices it was addressed to.
    pub(crate) async fn send_control_to(&self, conversation_id: &str, content: &Value, only_users: Option<&[String]>) -> Result<usize> {
        self.send_control_counted(conversation_id, content, only_users).await.map(|s| s.devices)
    }

    /// [`Self::send_control_to`], also saying how many of the addressed devices belong to SOMEONE ELSE (not this
    /// account's own other devices). A call start whose key reached none of them would ring people who can never
    /// get the key (`start_call`).
    pub(crate) async fn send_control_counted(&self, conversation_id: &str, content: &Value, only_users: Option<&[String]>) -> Result<ControlSent> {
        self.send_control_inner(conversation_id, content, only_users, None).await
    }

    /// The ANSWER to a `call_key_request`: like [`Self::send_control_to`] for the requesting user, but the one device that asked
    /// (`answering`) is addressed even if the person never verified it (see `call_key_trust`).
    pub(crate) async fn send_control_answering(&self, conversation_id: &str, content: &Value, user: &str, answering: &str) -> Result<usize> {
        self.send_control_inner(conversation_id, content, Some(&[user.to_owned()]), Some(answering)).await.map(|s| s.devices)
    }

    async fn send_control_inner(&self, conversation_id: &str, content: &Value, only_users: Option<&[String]>, answering: Option<&str>) -> Result<ControlSent> {
        let (Some(me), Some(my_device)) = (self.user_id(), self.device_id()) else { return Err(SyncError::State("not signed in".into())) };
        let identity = self.identity().map_err(|e| SyncError::Crypto(e.to_string()))?;
        let identity_pub = cl_crypto::encoding::b64(identity.verifying_key().as_bytes());
        // A FRESH device list with a freshly claimed one-time prekey per device (desktop `claim_otp=1` for call keys too).
        let roster = self.roster_for_send(conversation_id).await?;
        // The call key is the secret every frame of the call rests on: a server that swaps the key of a pinned device of a VERIFIED
        // contact must not be handed the call (security-1 F-02), so that case still aborts. A verified contact's NEW or unvouched
        // device does not abort the call (a contact whose machines were re-registered since they were verified has NO vouched
        // device, and a call that never got a key was the symptom): it is left out of a proactive send, and answered when it asks.
        let left_out = match self.call_key_trust(conversation_id, &roster, answering) {
            Ok(h) => h,
            Err(why) => {
                self.emit(crate::engine::EngineEvent::ConversationsChanged);
                return Err(SyncError::State(why));
            }
        };
        let devices: Vec<RecipientDevice> = roster
            .iter()
            .filter(|d| only_users.is_none_or(|u| u.iter().any(|x| *x == d.user_id)))
            .filter(|d| !left_out.contains(&d.device_id))
            .filter_map(|d| {
                Some(RecipientDevice {
                    device_id: d.device_id.clone(),
                    identity_pub_b64: d.identity_pub_b64.clone()?,
                    spk_pub_b64: d.spk_pub_b64.clone()?,
                    spk_sig_b64: d.sig_b64.clone()?,
                    otp: d.otp_id.zip(d.otp_pub_b64.clone()),
                })
            })
            .collect();
        let held_out = roster.iter().filter(|d| only_users.is_none_or(|u| u.iter().any(|x| *x == d.user_id)) && left_out.contains(&d.device_id)).count();
        if devices.is_empty() {
            return Ok(ControlSent { held_out, ..ControlSent::default() });
        }
        let sender = SenderIdentity { signing_key: &identity, identity_pub_b64: &identity_pub, user_id: &me, device_id: Some(&my_device) };
        let enc = envelope::encrypt_for_devices_in(&content.to_string(), &sender, &devices, None, Some(conversation_id)).map_err(|e| {
            self.invalidate_roster(conversation_id);
            SyncError::Crypto(e.to_string())
        })?;
        if enc.wrapped_device_ids.is_empty() {
            return Ok(ControlSent { held_out, ..ControlSent::default() });
        }
        let n = enc.wrapped_device_ids.len();
        let others = enc.wrapped_device_ids.iter().filter(|id| roster.iter().any(|d| d.device_id == **id && d.user_id != me)).count();
        let req = cl_net::dto::SendMessageRequest {
            conversation_id: conversation_id.into(),
            recipient_device_ids: enc.wrapped_device_ids,
            envelope_type: ENVELOPE_TYPE_CHAT.into(),
            ciphertext_b64: enc.envelope_b64,
            sent_at_client: cl_crypto::time::to_iso(now_ms()),
        };
        let r = self.api.send_message(&req).await?;
        if r.dropped > 0 {
            self.invalidate_roster(conversation_id);
        }
        Ok(ControlSent { devices: n, other_user_devices: others, held_out })
    }

    /// Ask only the people connected to the call for its key.
    pub(crate) async fn send_key_request(&self, conversation_id: &str, call_id: &str) -> Result<usize> {
        let status: Value = self.api.request(Method::GET, &format!("/calls/{call_id}/status"), None::<&()>, true).await?;
        let recipients = key_request_recipient_user_ids(&status);
        if recipients.is_empty() {
            return Ok(0);
        }
        self.send_control_to(conversation_id, &build_key_request(call_id, &new_id()), Some(&recipients)).await
    }

    /// A `call_key_request` that passed the content boundary and the authorship check. Returns
    /// the reason it was ignored, or `"scheduled"`.
    pub(crate) fn handle_key_request(&self, conversation_id: &str, call_id: &str, sender_user_id: &str, sender_device_id: &str, sender_trusted: bool) -> &'static str {
        let my_device = self.device_id();
        let decision = {
            let mut st = self.calls.lock().unwrap();
            let connected_here = st.active.as_ref().filter(|a| a.conversation_id == conversation_id && a.room_connected).map(|a| a.call_id.clone());
            let holds = st.keys.accepted(conversation_id, call_id).is_some();
            let st = &mut *st;
            decide_key_request_response(
                RespondInput {
                    connected_call_id: connected_here.as_deref(),
                    requested_call_id: call_id,
                    holds_accepted_key: holds,
                    sender_trusted,
                    requester_is_member: Some(true),
                    requester_device_id: Some(sender_device_id),
                    my_device_id: my_device.as_deref(),
                    now_ms: now_ms(),
                },
                &mut st.limiter,
            )
        };
        if let Err(why) = decision {
            return why.as_str();
        }
        let e = self.arc();
        let (conv, call, user, device) = (conversation_id.to_owned(), call_id.to_owned(), sender_user_id.to_owned(), sender_device_id.to_owned());
        tokio::spawn(async move {
            let jitter = response_jitter_ms(rand_unit());
            tokio::time::sleep(Duration::from_millis(jitter as u64)).await;
            let held = {
                let st = e.calls.lock().unwrap();
                let still_here = st.active.as_ref().is_some_and(|a| a.call_id == call && a.conversation_id == conv && a.room_connected);
                if !still_here { return; }
                st.keys.accepted(&conv, &call)
            };
            let Some(held) = held else { return };
            let content = build_share_content(&call, &held.key_b64, held.epoch, held.rotates_at_ms, now_ms(), &new_id());
            match e.send_control_answering(&conv, &content, &user, &device).await {
                Ok(n) => e.emit(EngineEvent::Diagnostic(format!("answered a call key request ({n} device(s))"))),
                Err(_) => e.emit(EngineEvent::Diagnostic("could not answer a call key request".into())),
            }
        });
        "scheduled"
    }

    /// REQUEST / MINT / ROTATE for the active call, until it ends (the active call's generation
    /// changes) — one loop, ticking twice a second.
    pub(crate) fn spawn_call_key_tasks(&self, conversation_id: String, call_id: String, generation: u64) {
        let e = self.arc();
        tokio::spawn(async move {
            let started = now_ms();
            let mut sent: u32 = 0;
            let mut next_request_at: Option<i64> = next_request_delay_ms(0).map(|d| started + d);
            let mut next_mint_check = started + CALL_KEY_SOLO_MINT_AFTER_MS + 250;
            let mut next_rotation_tick = started + ROTATION_TICK_MS;
            let mut rotate_backoff_until = 0i64;
            loop {
                tokio::time::sleep(Duration::from_millis(TICK_MS)).await;
                let (alive, connected, self_initiator, participants) = {
                    let st = e.calls.lock().unwrap();
                    match st.active.as_ref().filter(|a| a.generation == generation) {
                        Some(a) => (true, a.room_connected, a.is_initiator, a.participants.clone()),
                        None => (false, false, false, vec![]),
                    }
                };
                if !alive {
                    return;
                }
                let now = now_ms();
                let (accepted, any) = {
                    let st = e.calls.lock().unwrap();
                    (st.keys.accepted(&conversation_id, &call_id), st.keys.get(Some(&conversation_id), &call_id).is_some())
                };

                // REQUEST: while there is no accepted key.
                if accepted.is_none() {
                    if let Some(at) = next_request_at.filter(|&at| now >= at) {
                        let _ = at;
                        let _ = e.send_key_request(&conversation_id, &call_id).await;
                        sent += 1;
                        next_request_at = next_request_delay_ms(sent).map(|d| now_ms() + d);
                    }
                }

                // MINT: alone in the call with no key at all, after the whole schedule ran out.
                if !any && now >= next_mint_check {
                    next_mint_check = now + MINT_RECHECK_MS as i64;
                    if e.try_mint_solo_key(&conversation_id, &call_id, started, generation).await {
                        continue;
                    }
                }

                // ROTATE: the initiator (else the lowest connected user id) when the epoch is due.
                if connected && now >= next_rotation_tick && now >= rotate_backoff_until {
                    next_rotation_tick = now + ROTATION_TICK_MS;
                    if let Some(held) = accepted {
                        let me = e.user_id().unwrap_or_default();
                        let initiator = e.calls.lock().unwrap().keys.initiator_of(&conversation_id, &call_id).map(str::to_owned);
                        let choice = choose_rotator(&me, self_initiator || initiator.as_deref() == Some(me.as_str()), initiator.as_deref(), &participants);
                        if is_rotation_due(&me, &choice, held.rotates_at_ms, now) {
                            match next_rotation_epoch(held.epoch) {
                                None => rotate_backoff_until = now + CALL_KEY_ROTATION_MS,
                                Some(next) => {
                                    let key = new_key_b64();
                                    // Another rotation may have landed while we generated.
                                    let still = e.calls.lock().unwrap().keys.accepted(&conversation_id, &call_id).is_some_and(|c| c.epoch == held.epoch);
                                    if still {
                                        let content = json!({
                                            "client_msg_id": new_id(), "type": "call_key", "call_id": call_id, "epoch": next,
                                            "e2ee_key_b64": key, "key_id": format!("rotate-{next}"),
                                            "rotates_at": cl_crypto::time::to_iso(now_ms() + CALL_KEY_ROTATION_MS),
                                        });
                                        match e.send_control_to(&conversation_id, &content, None).await {
                                            Ok(_) => {
                                                let d = e.calls.lock().unwrap().keys.record_local(&conversation_id, &call_id, &key, &me, true, Some(next), now_ms());
                                                if d == CallKeyDecision::Stored {
                                                    e.call_key_notify.notify_waiters();
                                                    e.emit(EngineEvent::CallKeyChanged { conversation_id: conversation_id.clone(), call_id: call_id.clone(), epoch: next });
                                                } else {
                                                    rotate_backoff_until = now + CALL_KEY_ROTATION_MS;
                                                }
                                            }
                                            Err(_) => rotate_backoff_until = now + ROTATION_RETRY_BACKOFF_MS,
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
    }

    /// Alone in an active call with no key after the request schedule: mint a fresh one so the
    /// call is not stuck keyless forever. Returns true when a key was minted.
    async fn try_mint_solo_key(&self, conversation_id: &str, call_id: &str, started_ms: i64, generation: u64) -> bool {
        let keyless = || self.calls.lock().unwrap().keys.get(Some(conversation_id), call_id).is_none();
        let status = |e: &Engine| {
            let (e, call) = (e.arc(), call_id.to_owned());
            async move { e.api.request::<Value>(Method::GET, &format!("/calls/{call}/status"), None::<&()>, true).await.ok() }
        };
        let live = || self.calls.lock().unwrap().active.as_ref().is_some_and(|a| a.generation == generation);
        let first = status(self).await;
        if !live() || !should_mint_solo_key(keyless(), now_ms() - started_ms, first.as_ref()) {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(response_jitter_ms(rand_unit()) as u64)).await;
        if !live() || !keyless() {
            return false;
        }
        let again = status(self).await;
        if !live() || !should_mint_solo_key(keyless(), now_ms() - started_ms, again.as_ref()) {
            return false;
        }
        let me = self.user_id().unwrap_or_default();
        let epoch = {
            let st = self.calls.lock().unwrap();
            mint_epoch(st.keys.highest_epoch(conversation_id, call_id))
        };
        let key = new_key_b64();
        let decision = {
            let mut st = self.calls.lock().unwrap();
            if st.keys.get(Some(conversation_id), call_id).is_some() {
                return false;
            }
            st.keys.record_local(conversation_id, call_id, &key, &me, true, Some(epoch), now_ms())
        };
        if decision != CallKeyDecision::Stored {
            return false;
        }
        self.call_key_notify.notify_waiters();
        self.emit(EngineEvent::CallKeyChanged { conversation_id: conversation_id.into(), call_id: call_id.into(), epoch });
        let content = json!({
            "client_msg_id": new_id(), "type": "call_key", "call_id": call_id, "epoch": epoch, "e2ee_key_b64": key,
            "key_id": CALL_KEY_ID_MINT, "rotates_at": cl_crypto::time::to_iso(now_ms() + CALL_KEY_ROTATION_MS),
        });
        if self.send_control_to(conversation_id, &content, None).await.is_err() {
            self.emit(EngineEvent::Diagnostic("minted call key broadcast failed; holders will still be asked for it on request".into()));
        }
        true
    }
}

fn rand_unit() -> f64 {
    let mut b = [0u8; 8];
    rand_core_fill(&mut b);
    (u64::from_le_bytes(b) >> 11) as f64 / (1u64 << 53) as f64
}

fn rand_core_fill(b: &mut [u8]) {
    // 32 random bytes from the same OS source as every other key; only the head is used.
    let k = cl_crypto::blob::generate_file_key();
    b.copy_from_slice(&k[..b.len()]);
}
