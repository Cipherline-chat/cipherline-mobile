//! Sending: outbox first, network second.
//!
//! A message is written as a `pending` row AND an outbox item in one transaction before any
//! network call, so a kill, a crash or a dead network never loses it. The flush wraps it to
//! every device on the conversation's roster (including this account's other devices — the
//! server leaves out only THIS device) and posts one envelope. Transient failures retry with
//! backoff (2 s → 5 min); a definite refusal marks the message failed.
use std::sync::atomic::Ordering;

use cl_crypto::envelope::{self, RecipientDevice, SenderIdentity};
use cl_crypto::time::{parse_iso_ms, to_iso};
use cl_net::api::now_ms;
use cl_net::dto::SendMessageRequest;
use cl_store::repo::{self, Message, OutboxItem};
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

/// `meta` key prefix holding why a message ended up failed (shown under the red "!").
pub(crate) const SEND_ERR_PREFIX: &str = "send_err:";
/// Desktop's `sendFailureReason` fallback for an encrypt-side failure.
pub(crate) const NOT_DELIVERED: &str = "Not delivered";

pub const ENVELOPE_TYPE_CHAT: &str = "signal_chat";

pub(crate) enum Outcome {
    /// `server_id`: a server channel's row id for the message (edits may target it).
    Sent { order_at: String, server_id: Option<String> },
    Retry(String),
    Failed(String),
}

/// The plain-language reason shown under a message the server definitely refused (the red "!" row).
/// A phone keeps retrying anything transient (offline, 5xx, 429) and never gets here for those.
/// A 401 is normally an expired session (the client refreshes and retries), EXCEPT the server's
/// "not an active member of this conversation": that is a definite refusal, retrying never helps.
pub(crate) fn is_session_expiry(e: &cl_net::NetError) -> bool {
    matches!(e, cl_net::NetError::Api { status: 401, message, .. } if !message.to_lowercase().contains("not an active member"))
}

pub(crate) fn refusal_text(e: &cl_net::NetError, channel: bool) -> String {
    let server_msg = |m: &str| { let m = m.trim(); (!m.is_empty() && m.len() < 160).then(|| m.to_owned()) };
    match e {
        cl_net::NetError::Api { status: 401, .. } => "You\u{2019}re no longer a member of this conversation.".into(),
        // The rolling upload limit (413 `upload_quota_exceeded`): the server's own plain-words
        // message already carries usage, what is left, when room frees up and the Pro upsell
        // (desktop `uploadQuotaRefusal`); fall back to desktop's generic wording if it is absent.
        cl_net::NetError::Api { status: 413, code: Some(c), message, .. } if c == "upload_quota_exceeded" => {
            let m = message.trim();
            if m.is_empty() { "You\u{2019}ve reached your upload limit for the last 14 days. Messages and smaller files still send.".into() } else { m.to_owned() }
        }
        cl_net::NetError::Api { status: 413, .. } => "That file is too large to send.".into(),
        cl_net::NetError::Api { status: 403, message, .. } if channel => server_msg(message).filter(|m| !m.to_lowercase().contains("forbidden")).unwrap_or_else(|| "You don't have permission to do that in this channel.".into()),
        cl_net::NetError::Api { status: 403, message, .. } => server_msg(message).filter(|m| !m.to_lowercase().contains("forbidden")).unwrap_or_else(|| "You can't send to this conversation any more.".into()),
        cl_net::NetError::Api { status: 404 | 410, .. } => "This conversation no longer exists, or you were removed from it.".into(),
        cl_net::NetError::Api { status: 400..=499, message, .. } => server_msg(message).unwrap_or_else(|| "The server refused this message.".into()),
        other => other.to_string(),
    }
}

/// The invite code when the WHOLE message (trimmed) is one Cipherline invite URL.
pub fn bare_invite_code(text: &str) -> Option<String> {
    let t = text.trim();
    if t.chars().any(char::is_whitespace) { return None; }
    crate::embeds::invite_code(t)
}

impl Engine {
    /// Queue a text message, optionally replying to another; returns its id (`client_msg_id`).
    pub fn send_text(&self, conversation_id: &str, text: &str) -> Result<String> {
        self.send_reply(conversation_id, text, None)
    }

    pub fn send_reply(&self, conversation_id: &str, text: &str, reply_to_id: Option<&str>) -> Result<String> {
        self.send_reply_styled(conversation_id, text, reply_to_id, None, None)
    }

    /// [`Self::send_reply`] with the composer's whole-message font and size (desktop `fontField` /
    /// `sizeField`: no field at all for Default / Normal).
    pub fn send_reply_styled(&self, conversation_id: &str, text: &str, reply_to_id: Option<&str>, font: Option<&str>, size: Option<&str>) -> Result<String> {
        self.send_reply_carded(conversation_id, text, reply_to_id, font, size, None)
    }

    /// [`Self::send_reply_styled`] with a card style for THIS message (desktop `cardStyleSendField`): only a
    /// normalised style under the byte cap is sent, only where the user may style, and never on a bare invite.
    pub fn send_reply_carded(&self, conversation_id: &str, text: &str, reply_to_id: Option<&str>, font: Option<&str>, size: Option<&str>, card_style: Option<&Value>) -> Result<String> {
        let text = self.outgoing_text_in(conversation_id, text);
        // A message that is just a Cipherline invite URL goes as a typed `server_invite`, so the
        // recipient's embed is immediate (desktop `extractInviteCode(wireText.trim())`).
        let mut content = match bare_invite_code(&text) {
            Some(code) => json!({ "type": "server_invite", "code": code }),
            None => json!({ "type": "text", "text": text }),
        };
        let is_invite = content["type"] == "server_invite";
        if !is_invite { crate::format::style::put_style(&mut content, font, size); }
        if let Some(cs) = card_style.filter(|_| !is_invite && self.can_style_messages(conversation_id)).and_then(crate::card_style::safe_for_send) {
            content["card_style"] = cs;
        }
        if let Some(r) = reply_to_id {
            content["reply_to_id"] = r.into();
        }
        // Every chat carries the `mentions` array (desktop extractMentionsFromText). In a server
        // channel the composer's gates apply first (desktop refuses before sending; the server
        // enforces each of them too): SEND_MESSAGES, @everyone / @here (MENTION_EVERYONE) and
        // links (EMBED_LINKS).
        // A bare invite carries no mentions (desktop).
        let mentions = if is_invite { Default::default() } else { crate::server_ext::extract_mentions(&text) };
        // Link previews the composer built for this message (`embeds_finalize`), re-checked against the final text. Never on a bare invite.
        if !is_invite {
            if let Some(list) = self.take_staged_embeds(conversation_id, None, &text).filter(|l| !l.is_empty()) { content["embeds"] = list.into(); }
        }
        if let Some(server_id) = self.server_of_channel(conversation_id) {
            let g = crate::chat_perms::gates(self.channel_perms(&server_id, conversation_id));
            if let Some(why) = crate::chat_perms::text_refusal(&g, true, &text, crate::server_ext::mentions_everyone(&mentions)) {
                return Err(crate::SyncError::State(why.into()));
            }
            // `#channel` links (desktop collectChannelRefs): the picks still present in the text.
            let refs = crate::channel_refs::collect_refs(&text, &crate::channel_refs::take_picks(conversation_id));
            if !refs.is_empty() && !is_invite { content["channel_refs"] = crate::channel_refs::refs_json(&refs); }
        }
        if let Some(e) = self.rate_limit_refusal() { return Err(e); }
        crate::server_emoji::clear_emoji_picks(conversation_id);
        if !mentions.is_empty() { content["mentions"] = mentions.into(); }
        let id = self.send_content(conversation_id, content)?;
        self.note_sent_for_rate_limit();
        Ok(id)
    }

    /// Queue a CONTROL message (edit, delete, reaction): it goes through the outbox like any
    /// send, but never becomes a row of its own. The caller has already applied it locally.
    pub(crate) fn queue_control(&self, conversation_id: &str, content: Value) -> Result<()> {
        self.queue_control_id(conversation_id, content).map(|_| ())
    }

    /// [`Self::queue_control`], returning the outbox id (the `client_msg_id`) for callers that settle on confirmation.
    pub(crate) fn queue_control_id(&self, conversation_id: &str, mut content: Value) -> Result<String> {
        let id = cl_crypto::channel::random_uuid();
        content["client_msg_id"] = id.clone().into();
        let now = to_iso(now_ms());
        repo::outbox_put(
            self.store.lock().unwrap().conn(),
            &OutboxItem { id: id.clone(), conversation_id: conversation_id.into(), content_json: content.to_string(), sent_at: now, attempts: 0 },
            now_ms(),
        )?;
        if tokio::runtime::Handle::try_current().is_ok() {
            self.spawn_outbox_flush();
        }
        Ok(id)
    }

    /// Queue any timeline content. `client_msg_id` is added when absent.
    pub fn send_content(&self, conversation_id: &str, mut content: Value) -> Result<String> {
        let me = self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))?;
        let id = match content.get("client_msg_id").and_then(Value::as_str) {
            Some(id) => id.to_owned(),
            None => {
                let id = cl_crypto::channel::random_uuid();
                content["client_msg_id"] = id.clone().into();
                id
            }
        };
        let kind = content.get("type").and_then(Value::as_str).unwrap_or("text").to_owned();
        let body = content.get("text").and_then(Value::as_str).map(str::to_owned);
        let now = to_iso(now_ms());
        let json_text = content.to_string();
        let my_device = self.device_id(); // read BEFORE taking the store lock below
        let is_channel = self.server_of_channel(conversation_id).is_some();
        let hold_until = self.share_hold_until();
        // Slowmode (channel_moderation.rs): inside the window a NEW message is held back (the server would refuse it with
        // 429 SLOWMODE_ACTIVE); otherwise it opens the window the server will enforce. Edits / deletes / reactions go through
        // `queue_control`, never here (desktop: an edit is not a new message).
        if is_channel {
            if let Some(e) = self.slowmode_refusal(conversation_id) { return Err(e); }
            self.note_slowmode_send(conversation_id);
        }
        {
            let mut s = self.store.lock().unwrap();
            s.tx(|c| {
                if !is_channel { repo::ensure_conversation(c, conversation_id, &now)?; }
                repo::insert_message(c, &Message {
                    id: id.clone(),
                    conversation_id: conversation_id.into(),
                    author_user_id: Some(me.clone()),
                    author_device_id: my_device.clone(),
                    kind,
                    content_json: json_text.clone(),
                    body_text: body,
                    sent_at: now.clone(),
                    order_at: now.clone(),
                    status: "pending".into(),
                    edited_at: None,
                    deleted: false,
                    placeholder: false,
                    saved: false,
                    reply_to_id: content.get("reply_to_id").and_then(Value::as_str).map(str::to_owned),
                })?;
                repo::outbox_put(c, &OutboxItem { id: id.clone(), conversation_id: conversation_id.into(), content_json: json_text.clone(), sent_at: now.clone(), attempts: 0 }, now_ms())?;
                // share-into: the iOS Share Extension holds what it queues for its own process, in the SAME transaction (share_into.rs).
                if let Some(until) = hold_until { repo::meta_set(c, &format!("{}{id}", crate::share_into::HOLD_PREFIX), &until.to_string())?; }
                Ok(())
            })?;
        }
        self.review_note_message(); // review_prompt.rs: the "20th message" counter (local only)
        self.emit(EngineEvent::MessagesChanged(vec![conversation_id.into()]));
        if tokio::runtime::Handle::try_current().is_ok() {
            self.spawn_outbox_flush();
        }
        Ok(id)
    }

    /// Send everything that is due. Concurrent calls coalesce. Schedules the next attempt.
    pub async fn flush_outbox(&self) {
        // ios-nse: the lean process (Notification Service Extension) never sends: the app's outbox flush owns every queued item, so no
        // item can go out twice from two processes.
        if self.is_lean() { return; }
        // 0xdead10cc: no sends from a suspended process (the queue lives in the database; `resume_db` flushes once).
        if self.db_refused() { return; }
        let Ok(_gate) = self.outbox_gate.try_lock() else {
            self.outbox_again.store(true, Ordering::Release);
            return;
        };
        loop {
            self.outbox_again.store(false, Ordering::Release);
            let due = self.with_store(|s| repo::outbox_due(s.conn(), now_ms())).unwrap_or_default();
            // share-into: items the iOS Share Extension is sending from its own process right now (live holds) are its to send.
            let xheld = if due.is_empty() { Default::default() } else { self.live_holds() };
            // Conversations whose earlier message just backed off: later messages wait (no overtaking).
            let mut held: std::collections::HashSet<String> = Default::default();
            for item in due {
                let is_control = matches!(serde_json::from_str::<Value>(&item.content_json).ok().and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_owned)).as_deref(), Some("reaction" | "edit" | "delete"));
                if xheld.contains_key(&item.id) { if !is_control { held.insert(item.conversation_id.clone()); } continue; }
                if !is_control && held.contains(&item.conversation_id) { continue; }
                let outcome = self.transmit(&item).await;
                if !is_control && matches!(outcome, Outcome::Retry(_)) { held.insert(item.conversation_id.clone()); }
                self.settle_outbox_item(&item, &outcome, is_control);
            }
            if !self.outbox_again.load(Ordering::Acquire) {
                break;
            }
        }
        // The gate went up during the pass (a send in flight when the app was put away): the pass is unfinished; `resume_db` runs it again.
        if self.db_refused() { return; }
        // Wake up again when the next retry is due.
        if let Ok(Some(next)) = self.next_flush_due() {
            let wait = (next - now_ms()).max(250) as u64;
            let e = self.arc();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                e.spawn_outbox_flush();
            });
        }
    }

    /// Own `pending` messages with no outbox row go back into the outbox (see `repo::outbox_requeue_orphans`). Idempotent.
    pub(crate) fn requeue_orphan_sends(&self) {
        let Some(me) = self.user_id() else { return };
        if self.db_refused() { return; }
        if let Ok(n) = self.with_store(|s| repo::outbox_requeue_orphans(s.conn(), &me, now_ms())) {
            if n > 0 { self.emit(EngineEvent::Diagnostic(format!("outbox: {n} unsent message(s) with no queue entry were queued again"))); }
        }
    }

    /// When the next flush is due: the earliest item that is not held by the Share Extension, or the end of a hold (a held item is due
    /// but not ours: look again when its hold ends, never in a 250 ms loop). None = the outbox is empty.
    fn next_flush_due(&self) -> cl_store::Result<Option<i64>> {
        let next = self.with_store(|s| repo::outbox_next_due(s.conn()))?;
        if next.is_none() { return Ok(None); }
        let holds = self.live_holds();
        if holds.is_empty() { return Ok(next); }
        let rows: Vec<(String, i64)> = self.with_read(|s| -> cl_store::Result<Vec<(String, i64)>> {
            let mut st = s.conn().prepare("SELECT id, next_attempt_ms FROM outbox")?;
            let v = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.flatten().collect();
            Ok(v)
        })?;
        Ok(rows.into_iter().map(|(id, at)| holds.get(&id).map_or(at, |&until| until.max(at))).min())
    }

    /// Record one transmit's outcome (shared by the app's flush and the Share Extension's `share_transmit`).
    pub(crate) fn settle_outbox_item(&self, item: &OutboxItem, outcome: &Outcome, is_control: bool) {
        let now = now_ms();
        // 0xdead10cc: the gate went up while this send was on the wire. Nothing can be written now; the item stays queued (a re-send is
        // idempotent: the recipient dedupes on `client_msg_id`) and `db_refused` remembers to flush again once the process runs.
        if self.db_refused() { return; }
        // Settle (share ledger, achievements) BEFORE the item leaves the outbox: whoever sees the outbox empty then
        // also sees the effects of the send. (A failed commit below leaves the item queued; a re-send is idempotent.)
        match outcome {
            Outcome::Failed(_) => self.status_emoji_settle(&item.id, false),
            Outcome::Sent { .. } => {
                self.status_emoji_settle(&item.id, true);
                // Achievements: the server accepted a message of yours (controls and self-notes don't count).
                if !is_control { self.ach_on_sent(item); }
            }
            Outcome::Retry(_) => {}
        }
        let res = {
            let mut s = self.store.lock().unwrap();
            s.tx(|c| {
                match outcome {
                    Outcome::Sent { order_at, server_id } => {
                        repo::set_message_status(c, &item.id, "sent", Some(order_at))?;
                        if let Some(sid) = server_id { repo::set_server_id(c, &item.id, sid)?; }
                        repo::outbox_remove(c, &item.id)?;
                    }
                    Outcome::Retry(_) => repo::outbox_failed(c, &item.id, now)?,
                    Outcome::Failed(why) => {
                        repo::set_message_status(c, &item.id, "failed", None)?;
                        repo::outbox_remove(c, &item.id)?;
                        repo::meta_set(c, &format!("{SEND_ERR_PREFIX}{}", item.id), why)?;
                    }
                }
                Ok(())
            })
        };
        if let Err(e) = res {
            self.emit(EngineEvent::Diagnostic(format!("outbox update failed: {e}")));
        }
        match outcome {
            Outcome::Retry(why) => self.emit(EngineEvent::Diagnostic(format!("send will retry: {why}"))),
            Outcome::Failed(why) => { self.emit(EngineEvent::Diagnostic(format!("send failed: {why}"))); self.on_control_failed(item, why); }
            Outcome::Sent { .. } => {}
        }
        self.emit(EngineEvent::MessagesChanged(vec![item.conversation_id.clone()]));
    }

    pub(crate) async fn transmit(&self, item: &OutboxItem) -> Outcome {
        // A server channel goes out under the channel key, not per-device envelopes.
        if let Some(server_id) = self.server_of_channel(&item.conversation_id) {
            return self.transmit_channel(&server_id, item).await;
        }
        let (Some(me), Some(my_device)) = (self.user_id(), self.device_id()) else { return Outcome::Retry("not signed in".into()) };
        let identity = match self.identity() {
            Ok(i) => i,
            Err(e) => return Outcome::Failed(e.to_string()),
        };
        let identity_pub = cl_crypto::encoding::b64(identity.verifying_key().as_bytes());
        // Everything that can fail or take time (an attachment upload) happens BEFORE the recipient list is read:
        // that read CLAIMS one single-use one-time prekey per device (desktop `claim_otp=1`), and a claim spent by
        // an attempt that then retried for an unrelated reason would be a wasted prekey.
        let content_json = match self.prepare_outgoing(&item.id, &item.conversation_id, &item.content_json).await {
            // Personal emoji images ride along here, after the outbox, right before encryption.
            Ok(c) => self.attach_stickers(&self.attach_personal_emojis(&c)),
            Err((true, why)) => return Outcome::Retry(why),
            Err((false, why)) => return Outcome::Failed(why),
        };
        // Message franking: seal the commitment key inside the E2EE payload, send the commitment
        // outside it as a header. Fails soft (an unreportable / unfranked message goes as before).
        let franked = cl_crypto::franking::frank_for_send(&content_json, cl_crypto::franking::Context::Dm, &item.conversation_id, &me, &my_device, now_ms() as u64);
        let content_json = franked.content_json;
        // A contact the person VERIFIED: look at the directory WITHOUT claiming first, so a held message does not burn the
        // peer's one-time prekeys on every retry.
        if self.dm_peer(&item.conversation_id).is_some_and(|p| !self.verified_set(&p).is_empty()) {
            if let Ok((_, pre)) = self.roster(&item.conversation_id, std::time::Duration::from_secs(5)).await {
                if let Some(why) = self.send_trust_hold(&item.conversation_id, &pre) { return Outcome::Retry(why); }
            }
        }
        // A FRESH list with a freshly claimed one-time prekey per device, for exactly this one message.
        let roster = match self.roster_for_send(&item.conversation_id).await {
            Ok(r) => r,
            Err(e) if e.is_transient() || is_session_expiry(&e) => { self.note_rate_limited(&e); return Outcome::Retry(e.to_string()) }
            Err(e) => { self.reconcile_after_refusal(&e); return Outcome::Failed(refusal_text(&e, false)) }
        };
        // Compare the list with what this device has pinned BEFORE anything is encrypted to it (the server authored it).
        if let Some(why) = self.send_trust_hold(&item.conversation_id, &roster) {
            self.emit(EngineEvent::ConversationsChanged);
            return Outcome::Retry(why);
        }
        // A personal pin goes to this account's OWN devices only: the other members never get
        // an envelope, so they cannot learn that a message was pinned (desktop `pin` content).
        // Proximity-transfer control messages (near/own.rs) are own-devices-only too, and addressed to ONE device (`to`).
        let parsed_content = serde_json::from_str::<Value>(&item.content_json).ok();
        let content_type = parsed_content.as_ref().and_then(|v| v.get("type").and_then(Value::as_str)).unwrap_or("");
        let near_ctl = crate::near::own::is_near_type(content_type);
        let near_to: Option<String> = near_ctl.then(|| parsed_content.as_ref().and_then(|v| v.get("to").and_then(Value::as_str).map(str::to_owned))).flatten();
        let own_only = content_type == "pin" || near_ctl;
        // A status-emoji share goes to the friend's devices only, like desktop's `sendFriendControl`.
        let friend_only = Self::is_status_emoji_share(&item.content_json).then(|| self.dm_peer(&item.conversation_id)).flatten();
        let devices: Vec<RecipientDevice> = roster
            .iter()
            .filter(|d| !own_only || d.user_id == me)
            .filter(|d| !near_ctl || (d.device_id != my_device && near_to.as_deref() == Some(d.device_id.as_str())))
            .filter(|d| friend_only.as_deref().is_none_or(|p| d.user_id == p))
            .filter_map(|d| {
                let otp = d.otp_id.zip(d.otp_pub_b64.clone());
                Some(RecipientDevice {
                    device_id: d.device_id.clone(),
                    identity_pub_b64: d.identity_pub_b64.clone()?,
                    spk_pub_b64: d.spk_pub_b64.clone()?,
                    spk_sig_b64: d.sig_b64.clone()?,
                    otp,
                })
            })
            .collect();
        // Content that goes to a subset on purpose is silently done when that subset is empty (desktop: `broadcastPinOp`
        // returns, `sendFriendControl` answers 'skipped'). Anything else with nobody to wrap for is a FAILURE (desktop
        // throws `NO_ELIGIBLE_DEVICES` / `WRAP_NONE`; the delivery queue shows "Not delivered" with Retry). The API answers an
        // empty list both for a peer with no device and for a sender the peer has blocked, so this state is the same for both.
        let quiet_subset = own_only || friend_only.is_some();
        if devices.is_empty() {
            if friend_only.is_some() { self.status_emoji_skipped(&item.id); }
            if quiet_subset { return Outcome::Sent { order_at: to_iso(now_ms()), server_id: None }; }
            self.emit(EngineEvent::Diagnostic("send failed: no eligible recipient device".into()));
            return Outcome::Failed(NOT_DELIVERED.into());
        }
        let sender = SenderIdentity { signing_key: &identity, identity_pub_b64: &identity_pub, user_id: &me, device_id: Some(&my_device) };
        let enc = match envelope::encrypt_for_devices_in(&content_json, &sender, &devices, None, Some(&item.conversation_id)) {
            Ok(e) => e,
            // Nobody could be wrapped for (every bundle failed its signature check or was degenerate): desktop's WRAP_NONE.
            Err(cl_crypto::envelope::EnvelopeError::WrapNone) => {
                if friend_only.is_some() { self.status_emoji_skipped(&item.id); }
                if quiet_subset { return Outcome::Sent { order_at: to_iso(now_ms()), server_id: None }; }
                self.emit(EngineEvent::Diagnostic("send failed: could not wrap the message key for any recipient device".into()));
                return Outcome::Failed(NOT_DELIVERED.into());
            }
            Err(e) => {
                self.invalidate_roster(&item.conversation_id);
                return Outcome::Retry(e.to_string());
            }
        };
        self.note_forward_secrecy(&devices, &enc);
        self.note_conversation_downgrade_for(&item.conversation_id, &devices, &enc);
        let req = SendMessageRequest {
            conversation_id: item.conversation_id.clone(),
            recipient_device_ids: enc.wrapped_device_ids,
            envelope_type: ENVELOPE_TYPE_CHAT.into(),
            ciphertext_b64: enc.envelope_b64,
            sent_at_client: item.sent_at.clone(),
        };
        match self.api.send_message_with(&req, franked.commitment_b64.as_deref()).await {
            Ok(r) => {
                if r.dropped > 0 {
                    self.invalidate_roster(&item.conversation_id);
                }
                if friend_only.is_some() && r.queued == 0 { self.status_emoji_skipped(&item.id); }
                let order_at = r.received_at_server.as_deref().and_then(parse_iso_ms).map(to_iso).unwrap_or_else(|| to_iso(now_ms()));
                Outcome::Sent { order_at, server_id: None }
            }
            Err(e) if e.is_transient() || is_session_expiry(&e) => { self.note_rate_limited(&e); Outcome::Retry(e.to_string()) }
            Err(e) => {
                self.invalidate_roster(&item.conversation_id);
                self.reconcile_after_refusal(&e);
                Outcome::Failed(refusal_text(&e, false))
            }
        }
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::refusal_text;
    use cl_net::NetError;

    fn api(status: u16, message: &str) -> NetError { NetError::Api { status, message: message.into(), code: None, retry_after: None } }

    #[test]
    fn each_refusal_class_gets_plain_words() {
        assert_eq!(refusal_text(&api(413, "x"), false), "That file is too large to send.");
        let quota = |m: &str| cl_net::NetError::Api { status: 413, message: m.into(), code: Some("upload_quota_exceeded".into()), retry_after: None };
        let long = "You've reached your upload limit: 10 GB of 10 GB used over the last 14 days. This file is 5 MB and you have 0 MB left. Cipherline Pro raises the limit to 100 GB. Your messages and smaller files still send normally.";
        assert_eq!(refusal_text(&quota(long), false), long, "the server's own quota wording is shown in full");
        assert!(refusal_text(&quota(""), true).starts_with("You\u{2019}ve reached your upload limit"));
        assert_eq!(refusal_text(&api(403, "Forbidden"), false), "You can't send to this conversation any more.");
        assert_eq!(refusal_text(&api(403, "Forbidden"), true), "You don't have permission to do that in this channel.");
        assert_eq!(refusal_text(&api(404, "Not found"), false), "This conversation no longer exists, or you were removed from it.");
        assert_eq!(refusal_text(&api(400, "File exceeds the 25 MiB limit for your plan."), false), "File exceeds the 25 MiB limit for your plan.");
        assert_eq!(refusal_text(&api(401, "User is not an active member of this conversation"), false), "You\u{2019}re no longer a member of this conversation.");
        assert!(super::is_session_expiry(&api(401, "Unauthorized")) && !super::is_session_expiry(&api(401, "User is not an active member of this conversation")));
        assert_eq!(refusal_text(&api(400, ""), false), "The server refused this message.");
    }
}

#[cfg(test)]
mod invite_tests {
    use super::bare_invite_code;

    #[test]
    fn only_a_bare_invite_url_is_typed() {
        assert_eq!(bare_invite_code("  https://cipherline.chat/invite/AbC-1_x \n").as_deref(), Some("AbC-1_x"));
        assert_eq!(bare_invite_code("join https://cipherline.chat/invite/AbC"), None);
        assert_eq!(bare_invite_code("https://example.com/invite/AbC"), None);
        assert_eq!(bare_invite_code("https://cipherline.chat/invite/"), None);
        assert_eq!(bare_invite_code("hello"), None);
    }
}

impl Engine {
    /// Count one delivered message for the achievements tracker (desktop `noteAchievementMessage`:
    /// only real messages, never a chat with yourself; a server message also marks that server).
    fn ach_on_sent(&self, item: &OutboxItem) {
        let kind = serde_json::from_str::<Value>(&item.content_json).ok().and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_owned)).unwrap_or_default();
        if matches!(kind.as_str(), "pin" | "unpin" | "call_key" | "call_key_request" | "near_offer" | "near_answer" | "near_msg" | "") { return; }
        let me = self.user_id();
        if me.is_some() && self.dm_peer(&item.conversation_id) == me { return; }
        let server = self.server_of_channel(&item.conversation_id);
        self.ach_note_message(server.as_deref());
    }
}

impl Engine {
    /// Forward-secrecy accounting for one encrypted send (desktop only logs): persistent totals of device wraps that mixed in
    /// a one-time prekey vs signed-prekey-only (`forward_secrecy_counts`, for a future indicator), a diagnostic for a device
    /// that was OFFERED a prekey which turned out unusable (invalid / low-order public key: a possible forced downgrade), and
    /// a rate-limited (10 min) one for plain absence. Never blocks or alters the send.
    pub(crate) fn note_forward_secrecy(&self, devices: &[RecipientDevice], enc: &envelope::Encrypted) {
        let with_otp = enc.otp_device_ids.len() as u64;
        let spk_only = (enc.wrapped_device_ids.len() as u64).saturating_sub(with_otp);
        let unusable = devices.iter().filter(|d| d.otp.is_some() && !enc.otp_device_ids.contains(&d.device_id)).count();
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            let cur = repo::meta_get(c, "fs_counts")?.unwrap_or_default();
            let mut it = cur.split(',').map(|v| v.parse::<u64>().unwrap_or(0));
            let (a, b) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
            repo::meta_set(c, "fs_counts", &format!("{},{}", a + with_otp, b + spk_only))
        });
        if unusable > 0 {
            self.emit(EngineEvent::Diagnostic(format!("{unusable} recipient device(s) offered an unusable one-time prekey (invalid or low-order): signed prekey only")));
        }
        let absent = spk_only as usize - unusable.min(spk_only as usize);
        let now = now_ms();
        if absent > 0 && now - self.spk_only_note_ms.load(Ordering::Relaxed) > 600_000 {
            self.spk_only_note_ms.store(now, Ordering::Relaxed);
            self.emit(EngineEvent::Diagnostic(format!("no one-time prekey for {absent} recipient device(s): signed prekey only")));
        }
    }

    /// C-05: the per-conversation record (see `fs_downgrade.rs`) for the same accounting `note_forward_secrecy` does globally.
    fn note_conversation_downgrade_for(&self, conversation_id: &str, devices: &[RecipientDevice], enc: &envelope::Encrypted) {
        let spk_only = (enc.wrapped_device_ids.len() as u64).saturating_sub(enc.otp_device_ids.len() as u64);
        let forced = devices.iter().filter(|d| d.otp.is_some() && !enc.otp_device_ids.contains(&d.device_id)).count() as u64;
        // Own control traffic aside, this is every wrap that rested on the signed prekey alone.
        self.note_conversation_downgrade(conversation_id, spk_only.saturating_sub(forced), forced);
    }

    /// (messages' device wraps that mixed in a one-time prekey, wraps that rested on the signed prekey alone), since install.
    pub fn forward_secrecy_counts(&self) -> (u64, u64) {
        let cur = self.meta("fs_counts").ok().flatten().unwrap_or_default();
        let mut it = cur.split(',').map(|v| v.parse::<u64>().unwrap_or(0));
        (it.next().unwrap_or(0), it.next().unwrap_or(0))
    }
}
