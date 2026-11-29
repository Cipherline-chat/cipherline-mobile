//! Poll-then-ACK. `message:new` is only a trigger; this pulls pages, opens each envelope,
//! checks its author, persists the whole page in ONE transaction, and ACKs only after the
//! commit. The server deletes what is ACKed, so every path either stores the message (or an
//! honest placeholder for it) before acknowledging, or leaves it on the server.
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use cl_crypto::envelope::{self, Decrypted, EnvelopeError};
use cl_crypto::time::{parse_iso_ms, to_iso};
use cl_net::api::now_ms;
use cl_net::dto::PulledEnvelope;
use cl_store::repo::{self, Message};
use serde_json::{json, Value};

use crate::authorship::{Claim, Verdict};
use crate::content::{classify, Effect};
use crate::engine::{Engine, EngineEvent};
use crate::Result;

pub const PULL_LIMIT: u32 = 100;
const MAX_PAGES: usize = 50;
const ACK_CHUNK: usize = 100;

#[derive(Debug, Default, Clone)]
pub struct DrainOutcome {
    pub fetched: usize,
    pub applied: usize,
    /// Stored as a placeholder (undecryptable, unverified sender, invalid content).
    pub placeholders: usize,
    /// Left on the server for a later attempt.
    pub deferred: usize,
    pub acked: usize,
}

/// What one envelope turned into, before anything is written.
enum Planned {
    Apply { env: PulledEnvelope, dec: Decrypted, content: Value, effect: Effect, franking: Option<String> },
    Placeholder { env: PulledEnvelope, reason: &'static str, dec: Option<Decrypted> },
    /// Already settled (replay ledger) — ACK only.
    AckOnly(PulledEnvelope),
    Defer,
}

/// What the envelopes planned so far in ONE page have already used (their keys are only deleted when the page settles).
#[derive(Default)]
struct PageSeen {
    otps: std::collections::HashSet<u32>,
    ephs: std::collections::HashSet<String>,
    /// envelope id -> why it could not be opened (written to the placeholder row as `detail`).
    details: std::collections::HashMap<String, &'static str>,
}

fn order_at(env: &PulledEnvelope) -> String {
    env.received_at_server.as_deref().and_then(parse_iso_ms).map(to_iso).unwrap_or_else(|| to_iso(now_ms()))
}

impl Engine {
    /// Open a per-device v3 envelope with this device's prekeys (newest SPK first; an envelope
    /// wrapped to a rotated-out SPK still opens). Shared by DMs and channel-key envelopes.
    pub(crate) fn open_envelope(&self, ciphertext_b64: &str, my_device: &str) -> std::result::Result<Decrypted, EnvelopeError> {
        // The store lock is held only for each lookup, never across the key agreement: a drain of
        // hundreds of envelopes used to hold it for seconds, and every UI read (the list, a thread)
        // that needs the same lock stalled behind it (daily-fixes: ~90 % CPU, frozen list).
        let spks = self.with_store(|s| repo::signed_prekeys(s.conn())).map_err(|e| EnvelopeError::Malformed(e.to_string()))?;
        let mut last = EnvelopeError::NoRecipientEntry;
        for spk in &spks {
            match envelope::decrypt_v3(ciphertext_b64, my_device, spk.private.as_ref(), |id| {
                self.with_store(|s| repo::prekey(s.conn(), "otp", id).ok().flatten().map(|p| p.private))
            }) {
                Ok(d) => return Ok(d),
                Err(e @ (EnvelopeError::WrapAuthFailed | EnvelopeError::LowOrderPoint)) => last = e,
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    /// Pull until the server has nothing more for this device. Concurrent calls coalesce:
    /// a call while a drain runs makes that drain loop once more.
    pub async fn drain(&self) -> Result<DrainOutcome> {
        // 0xdead10cc: never pull while the database gate is up (what lands could not be stored, and what a refused read makes look
        // unknown must not be acknowledged). `resume_db` pulls once for what was skipped.
        if self.db_refused() { return Ok(DrainOutcome::default()); }
        let Ok(_gate) = self.drain_gate.try_lock() else {
            self.drain_again.store(true, Ordering::Release);
            return Ok(DrainOutcome::default());
        };
        // ios-nse: call content the Notification Service Extension pulled first (its ring, its key) is replayed here, before this pull.
        self.import_handoff_calls();
        let mut total = DrainOutcome::default();
        let mut changed = BTreeSet::new();
        loop {
            self.drain_again.store(false, Ordering::Release);
            for _ in 0..MAX_PAGES {
                let page = self.api.pull(PULL_LIMIT).await?;
                if page.is_empty() {
                    break;
                }
                let n = page.len();
                total.fetched += n;
                let before = changed.len();
                let acks = self.process_page(page, &mut total, &mut changed).await?;
                // Catch-up shows up as it lands: each page tells the UI which chats moved, instead of one
                // event after the whole backlog (a long first sync used to leave the list frozen for a minute).
                if changed.len() > before || !acks.is_empty() {
                    let convs: Vec<String> = changed.iter().cloned().collect();
                    self.emit(EngineEvent::MessagesChanged(convs));
                }
                if acks.is_empty() {
                    break; // nothing settled: the next pull would return the same page
                }
                for chunk in acks.chunks(ACK_CHUNK) {
                    self.api.ack(chunk).await?;
                    total.acked += chunk.len();
                }
                if n < PULL_LIMIT as usize {
                    break;
                }
            }
            if !self.drain_requested() {
                break;
            }
        }
        if !changed.is_empty() {
            // A backlog just landed: give the log back so it does not linger at its peak size.
            let e = self.arc();
            tokio::task::spawn_blocking(move || e.checkpoint_wal());
            let convs: Vec<String> = changed.into_iter().collect();
            // Whoever just sent the newest message has stopped typing it.
            for c in &convs {
                if let Some(author) = self.with_store(|s| repo::messages_before(s.conn(), c, None, 1)).ok()
                    .and_then(|m| m.into_iter().next()).and_then(|m| m.author_user_id) {
                    self.clear_typing(c, &author);
                }
            }
            // A chat we first heard of through its message is a bare 'unknown' row (no kind, title or
            // peer): fetch the list so it shows up as the DM / group it is, not "Direct message".
            let bare = self.with_store(|s| repo::conversations(s.conn())).unwrap_or_default().iter().any(|c| c.kind == "unknown" && convs.contains(&c.id));
            if bare {
                let _ = self.sync_conversations().await;
            }
            self.emit(EngineEvent::MessagesChanged(convs));
        }
        Ok(total)
    }

    async fn plan(&self, env: PulledEnvelope, my_device: &str, seen: &mut PageSeen) -> Planned {
        let eph = match envelope::peek_eph_key(&env.ciphertext_b64) {
            Ok(e) => e,
            Err(_) => {
                self.note_decrypt_failure(&env.conversation_id, "malformed");
                seen.details.insert(env.envelope_id.clone(), "malformed");
                return Planned::Placeholder { env, reason: "malformed", dec: None };
            }
        };
        if self.with_store(|s| repo::eph_seen(s.conn(), &eph)).unwrap_or(false) || !seen.ephs.insert(eph.clone()) {
            return Planned::AckOnly(env);
        }
        let opened = self.open_envelope(&env.ciphertext_b64, my_device);
        let dec = match opened {
            Ok(d) => d,
            Err(e) => {
                let code = self.decrypt_failure_code(&env.ciphertext_b64, my_device, &e);
                self.note_decrypt_failure(&env.conversation_id, code);
                seen.details.insert(env.envelope_id.clone(), code);
                return Planned::Placeholder { env, reason: "undecryptable", dec: None };
            }
        };
        // Single use is per ENVELOPE, not per page: the private key is only deleted when the page is settled, so a second
        // envelope of this page naming the same one-time prekey would still open. Desktop deletes it synchronously, so the
        // second one fails there; fail it the same way (an undecryptable placeholder).
        if let Some(id) = dec.otp_consumed {
            if !seen.otps.insert(id) {
                self.note_decrypt_failure(&env.conversation_id, "otp_reused_in_page");
                seen.details.insert(env.envelope_id.clone(), "otp_reused_in_page");
                return Planned::Placeholder { env, reason: "undecryptable", dec: None };
            }
        }
        // sec-crypto C-06: a sender that bound the envelope to a conversation (`cv`, inside the signed ciphertext) is not accepted under
        // another one the server chose. Unbound envelopes (desktop, older phones) pass exactly as before.
        if crate::conv_binding::mismatch(dec.conversation_id.as_deref(), &env.conversation_id) {
            self.note_decrypt_failure(&env.conversation_id, "conversation_mismatch");
            seen.details.insert(env.envelope_id.clone(), "conversation_mismatch");
            return Planned::Placeholder { env, reason: "unverified", dec: Some(dec) };
        }
        let (Some(su), Some(sd)) = (dec.sender_user_id.clone(), dec.sender_device_id.clone()) else {
            return Planned::Placeholder { env, reason: "unverified", dec: Some(dec) };
        };
        match self.judge(&env.conversation_id, &Claim { user_id: &su, device_id: &sd, identity_b64: &dec.sender_identity_pub_b64 }).await {
            Verdict::Unavailable => return Planned::Defer,
            Verdict::Rejected(_) => return Planned::Placeholder { env, reason: "unverified", dec: Some(dec) },
            Verdict::Verified => {}
        }
        let mut content: Value = serde_json::from_str(&dec.content_json).unwrap_or(Value::Null);
        // Personal emoji images: verified, filed, and stripped before the row is stored.
        let mut dec = dec;
        if self.take_personal_emojis(&mut content) { dec.content_json = content.to_string(); }
        // A sticker's bytes: verified, filed and stripped the same way (stickers.rs).
        if self.take_sticker(&mut content) { dec.content_json = content.to_string(); }
        // Call keys: record the key / answer the request / ring the phone. The key itself never
        // reaches the thread row (it lives in the call key store).
        let is_call_content = matches!(content.get("type").and_then(Value::as_str), Some("call_key" | "call_key_request"));
        if is_call_content {
            // ios-nse: the lean process (Notification Service Extension) hands call content to the app instead of acting on it: the key
            // store and the ring live in the app's memory, and the server deletes the envelope once this page is acknowledged.
            if self.is_lean() { self.handoff_call_content(&env.conversation_id, &su, &sd, &content); }
            else { self.on_call_key_content(&env.conversation_id, &su, &sd, &content); }
        }
        // A friend's / group's new picture or a group's new title (applied, never a row).
        match content.get("type").and_then(Value::as_str) {
            Some("profile_update") => { self.apply_profile_update(&su, &content); }
            Some("group_update") => { self.apply_group_update(&env.conversation_id, &content); }
            _ => {}
        }
        // Franking: lift the sender's sealed `_fk` OUT of the content (always, so the key never
        // reaches a stored row) and join it with the relay's tag for this envelope.
        let sealed = cl_crypto::franking::take_sealed(&mut content);
        if dec.content_json.contains("\"_fk\"") { dec.content_json = content.to_string(); }
        // Local-only (`_`-prefixed) fields are this device's own bookkeeping, never a sender's: a peer-chosen `_local_path` would
        // otherwise name a file this device later deletes (security-1 F-01).
        if crate::media::strip_private_keys(&mut content) { dec.content_json = content.to_string(); }
        let franking = cl_crypto::franking::build_stored(sealed.as_ref(), env.franking.as_ref(), cl_crypto::franking::Context::Dm, &env.conversation_id, &su, &sd, None).map(|v| v.to_string());
        let effect = classify(&content);
        if is_call_content && content.get("type").and_then(Value::as_str) == Some("call_key") {
            if let Some(o) = content.as_object_mut() {
                o.remove("e2ee_key_b64");
            }
            dec.content_json = content.to_string();
        }
        if let Effect::Invalid(_) = effect {
            return Planned::Placeholder { env, reason: "invalid", dec: Some(dec) };
        }
        Planned::Apply { env, dec, content, effect, franking }
    }

    pub(crate) async fn process_page(&self, page: Vec<PulledEnvelope>, total: &mut DrainOutcome, changed: &mut BTreeSet<String>) -> Result<Vec<String>> {
        let me = self.user_id().unwrap_or_default();
        let my_device = self.device_id().unwrap_or_default();
        let mut plans = Vec::with_capacity(page.len());
        let mut seen = PageSeen::default();
        for env in page {
            plans.push(self.plan(env, &my_device, &mut seen).await);
        }
        let now = now_ms();
        let mut acks = Vec::new();
        // Proximity-transfer control messages seen on this page (verified sender): handed to `near_on_control` after the commit.
        let mut near_ctl: Vec<(String, Option<String>, Value)> = Vec::new();
        // Committed in slices, the store lock released (and a millisecond given away) between them: a 100-envelope page used to
        // hold it for one long transaction and every UI read (settings, lists, a thread) queued behind it. Each slice is still
        // atomic and nothing is acknowledged before its own commit.
        const SLICE: usize = 16;
        for slice in plans.chunks(SLICE) {
        {
        let mut store = self.store.lock().unwrap();
        store.tx(|c| {
            for p in slice {
                match p {
                    Planned::Defer => total.deferred += 1,
                    Planned::AckOnly(env) => acks.push(env.envelope_id.clone()),
                    Planned::Placeholder { env, reason, dec } => {
                        crate::diagnostics::record_delivery("message_decrypt", &format!("stored a placeholder: {reason}"));
                        repo::ensure_conversation(c, &env.conversation_id, &order_at(env))?;
                        repo::insert_message(c, &Message {
                            id: format!("ph:{}", env.envelope_id),
                            conversation_id: env.conversation_id.clone(),
                            author_user_id: None,
                            author_device_id: None,
                            kind: "placeholder".into(),
                            content_json: match seen.details.get(&env.envelope_id) {
                                Some(d) => json!({ "type": "placeholder", "reason": reason, "detail": d }),
                                None => json!({ "type": "placeholder", "reason": reason }),
                            }.to_string(),
                            body_text: None,
                            sent_at: env.sent_at_client.clone().unwrap_or_else(|| order_at(env)),
                            order_at: order_at(env),
                            status: "received".into(),
                            edited_at: None,
                            deleted: false,
                            placeholder: true,
                            saved: false,
                            reply_to_id: None,
                        })?;
                        if let Some(d) = dec {
                            settle(c, d, now)?;
                        }
                        acks.push(env.envelope_id.clone());
                        total.placeholders += 1;
                        changed.insert(env.conversation_id.clone());
                    }
                    Planned::Apply { env, dec, content, effect, franking } => {
                        let author = dec.sender_user_id.clone().unwrap_or_default();
                        let conv = &env.conversation_id;
                        repo::ensure_conversation(c, conv, &order_at(env))?;
                        match effect {
                            Effect::Row { kind, client_msg_id, body_text } => {
                                let row_id = client_msg_id.clone().unwrap_or_else(|| env.envelope_id.clone());
                                // A sender-chosen id that already names a row (here or in ANOTHER conversation) must not reach the
                                // existing row's media, franking evidence or anything else (L2): side effects only follow a real insert.
                                let inserted = repo::insert_message(c, &Message {
                                    id: client_msg_id.clone().unwrap_or_else(|| env.envelope_id.clone()),
                                    conversation_id: conv.clone(),
                                    author_user_id: Some(author.clone()),
                                    author_device_id: dec.sender_device_id.clone(),
                                    kind: kind.clone(),
                                    content_json: dec.content_json.clone(),
                                    body_text: body_text.clone(),
                                    sent_at: env.sent_at_client.clone().unwrap_or_else(|| order_at(env)),
                                    order_at: order_at(env),
                                    status: if author == me { "sent".into() } else { "received".into() },
                                    edited_at: None,
                                    deleted: false,
                                    placeholder: false,
                                    saved: false,
                                    reply_to_id: content.get("reply_to_id").and_then(Value::as_str).map(str::to_owned),
                                })?;
                                if inserted {
                                    if kind == "attachment" {
                                        Engine::note_received_attachment(c, &row_id, conv, content)?;
                                    }
                                    if let Some(f) = franking {
                                        repo::set_franking(c, &row_id, Some(f.as_str()))?;
                                    }
                                }
                            }
                            Effect::Edit { target_id, text } => {
                                // Rebuild the target's content with the new text, keeping its other fields.
                                if let Some(target) = repo::message(c, target_id)? {
                                    let mut v: Value = serde_json::from_str(&target.content_json).unwrap_or(json!({}));
                                    v["text"] = text.clone().into();
                                    // The edit's font / size replace the original's (desktop withEditFont).
                                    crate::format::style::with_edit_style(&mut v, content);
                                    // Its card style: absent = keep, null = remove, valid = replace (desktop withEditCardStyle).
                                    crate::card_style::with_edit(&mut v, content);
                                    // Its link previews: an array replaces, null / [] removes, absent keeps (desktop withEditEmbeds).
                                    crate::link_embeds::with_edit(&mut v, content);
                                    // An edit replaces what vouches for the message: the edit's own
                                    // franking (or none), never the original's.
                                    // A late link preview (embeds-only edit) is not marked "(edited)"; every other edit is.
                                    if crate::link_embeds::store_edit(c, conv, target_id, &author, &target.content_json, &v, text, content, &order_at(env))? {
                                        repo::set_franking(c, target_id, franking.as_deref())?;
                                    }
                                }
                            }
                            Effect::Delete { target_id } => {
                                // A deleted message cannot stay pinned (desktop unpins it too).
                                if repo::apply_delete(c, conv, target_id, &author)? {
                                    repo::apply_pin_op(c, conv, target_id, false, cl_net::api::now_ms())?;
                                }
                            }
                            Effect::Reaction { target_id, emoji, add } => {
                                // Only on a message of THIS conversation.
                                crate::dm_reaction::apply(c, &me, conv, &author, target_id, emoji, *add, &order_at(env), now)?;
                            }
                            Effect::Pin { conversation_id, target_id, add, at } => {
                                // A personal pin only ever comes from this account's own devices,
                                // about this conversation; anything else is ignored.
                                if author == me && conversation_id == conv {
                                    // The id another device holds for the message (its client_msg_id, a server row id) may not
                                    // be this device's row id: pin the row it resolves to; keep the raw id when the message
                                    // has not arrived yet (it then matches when a row of that id lands).
                                    let local = repo::resolve_target(c, conv, target_id)?.unwrap_or_else(|| target_id.clone());
                                    repo::apply_pin_op(c, conv, &local, *add, *at)?;
                                }
                            }
                            Effect::Unhandled { kind } => {
                                if crate::near::own::is_near_type(kind) { near_ctl.push((author.clone(), dec.sender_device_id.clone(), content.clone())); }
                            }
                            Effect::Invalid(_) => {}
                        }
                        settle(c, dec, now)?;
                        acks.push(env.envelope_id.clone());
                        total.applied += 1;
                        changed.insert(conv.clone());
                    }
                }
            }
            Ok(())
        })?;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        // Prekey health (desktop `notePrekeyUsage`): did each opened envelope use a one-time prekey of ours?
        for p in &plans {
            match p {
                Planned::Apply { dec, .. } | Planned::Placeholder { dec: Some(dec), .. } => self.note_prekey_usage(dec.otp_consumed.is_some()),
                _ => {}
            }
        }
        for (author, device, content) in &near_ctl { self.near_on_control(author, device.as_deref(), content); }
        Ok(acks)
    }
}

/// After a message is stored: record its ephemeral key (replay ledger) and burn its one-time
/// prekey — in the same transaction as the message itself.
pub(crate) fn settle(c: &cl_store::rusqlite::Connection, d: &Decrypted, now: i64) -> cl_store::Result<()> {
    repo::eph_mark(c, &d.eph_key_b64, now)?;
    if let Some(id) = d.otp_consumed {
        repo::delete_prekey(c, "otp", id)?;
    }
    Ok(())
}
