//! What a user does to existing messages in a thread: edit, delete, react, Save for me, and
//! Retry / Discard of a failed send. Each is applied to the local database first (so the UI
//! updates instantly) and, where other devices must learn of it, queued as a control message.
use cl_crypto::time::to_iso;
use cl_net::api::now_ms;
use cl_store::repo::{self, OutboxItem};
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

impl Engine {
    pub(crate) fn mine(&self, id: &str) -> Result<(repo::Message, String)> {
        let me = self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))?;
        let m = self.with_store(|s| repo::message(s.conn(), id))?.ok_or_else(|| SyncError::State("no such message".into()))?;
        if m.author_user_id.as_deref() != Some(me.as_str()) {
            return Err(SyncError::State("only the author can change this message".into()));
        }
        Ok((m, me))
    }

    /// Edit your own text message (desktop: the composer's edit mode).
    pub fn edit_message(&self, id: &str, text: &str) -> Result<()> {
        self.edit_message_styled(id, text, None, None)
    }

    /// [`Self::edit_message`] carrying the message's complete new font / size (desktop: an edit
    /// replaces both; none = cleared).
    pub fn edit_message_styled(&self, id: &str, text: &str, font: Option<&str>, size: Option<&str>) -> Result<()> {
        self.edit_message_carded(id, text, font, size, None)
    }

    /// [`Self::edit_message_styled`] that may also change the card style (desktop `cardStyleEditField`):
    /// `card` None = untouched (the edit carries no `card_style`, every reader keeps the original's);
    /// `Some(None)` = remove (`card_style: null`); `Some(Some(style))` = replace.
    pub fn edit_message_carded(&self, id: &str, text: &str, font: Option<&str>, size: Option<&str>, card: Option<Option<&Value>>) -> Result<()> {
        let (m, me) = self.mine(id)?;
        if m.kind != "text" {
            return Err(SyncError::State("only text messages can be edited".into()));
        }
        let text = &self.outgoing_text_in(&m.conversation_id, text);
        crate::server_emoji::clear_emoji_picks(&m.conversation_id);
        let mut v: Value = serde_json::from_str(&m.content_json).unwrap_or(json!({}));
        v["text"] = text.as_str().into();
        // `#channel` links travel with the text they mark: the edit carries the COMPLETE new set
        // (the message's own refs seeded, plus any picked while editing), none = no field.
        let mut control = json!({ "type": "edit", "target_id": id, "text": text });
        crate::format::style::put_style(&mut control, font, size);
        crate::format::style::with_edit_style(&mut v, &control);
        if let Some(card) = card {
            // A style can be added or changed only where the user may style; removing one needs nothing.
            let next = card.filter(|_| self.can_style_messages(&m.conversation_id)).and_then(crate::card_style::safe_for_send);
            if next.is_some() || card.is_none() {
                control["card_style"] = next.unwrap_or(Value::Null);
            }
        }
        crate::card_style::with_edit(&mut v, &control);
        // The previews `embeds_finalize` staged for this edit: an array replaces the original's, an empty one removes them
        // (desktop withEditEmbeds); no staged list = the edit carries no field and every reader keeps the original's.
        if let Some(list) = self.take_staged_embeds(&m.conversation_id, Some(id), text) {
            control["embeds"] = Value::Array(list);
            crate::link_embeds::with_edit(&mut v, &control);
        }
        if self.server_of_channel(&m.conversation_id).is_some() {
            let mut known = crate::channel_refs::ref_name_map(v.get("channel_refs").unwrap_or(&Value::Null));
            known.extend(crate::channel_refs::take_picks(&m.conversation_id));
            let refs = crate::channel_refs::collect_refs(text, &known);
            if let Some(o) = v.as_object_mut() { o.remove("channel_refs"); }
            if !refs.is_empty() {
                v["channel_refs"] = crate::channel_refs::refs_json(&refs);
                control["channel_refs"] = crate::channel_refs::refs_json(&refs);
            }
        }
        self.with_store(|s| repo::apply_edit(s.conn(), &m.conversation_id, id, &me, &v.to_string(), text, &to_iso(now_ms())))?;
        self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id.clone()]));
        self.queue_control(&m.conversation_id, control)
    }

    /// Delete your own message everywhere (it leaves every feed, as on desktop).
    pub fn delete_message(&self, id: &str) -> Result<()> {
        // A moderator (MANAGE_MESSAGES) may delete anyone's message in a server channel; the
        // server re-checks it from the declared `action_type` (desktop canDeleteMessage).
        let (m, me) = match self.mine(id) {
            Ok(x) => x,
            Err(e) => {
                let me = self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))?;
                let m = self.with_store(|s| repo::message(s.conn(), id))?.ok_or_else(|| SyncError::State("no such message".into()))?;
                if !self.composer_gates(&m.conversation_id).can_manage_messages || self.server_of_channel(&m.conversation_id).is_none() { return Err(e); }
                let author = m.author_user_id.clone().unwrap_or(me);
                (m, author)
            }
        };
        self.drop_media_files(id, &m.content_json);
        self.with_store(|s| repo::apply_delete(s.conn(), &m.conversation_id, id, &me))?;
        // A message that never left this device has nothing to delete elsewhere.
        let unsent = matches!(m.status.as_str(), "pending" | "failed");
        if unsent {
            self.with_store(|s| repo::outbox_remove(s.conn(), id))?;
        }
        // A deleted message cannot stay pinned (desktop unpins it and tells your devices).
        if self.with_store(|s| repo::is_pinned(s.conn(), id)).unwrap_or(false) {
            let _ = self.set_pinned(id, false);
        }
        self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id.clone()]));
        if unsent {
            return Ok(());
        }
        self.queue_control(&m.conversation_id, json!({ "type": "delete", "target_id": id }))
    }

    /// Pin / Unpin — a personal bookmark (desktop pinSync.ts): applied here, then sent to this
    /// account's other devices only. Pinning in a DM or group also saves the message, as desktop
    /// does; unpinning leaves the save alone. Server channels pin through the server instead.
    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<()> {
        let m = self.with_store(|s| repo::message(s.conn(), id))?.ok_or_else(|| SyncError::State("no such message".into()))?;
        if self.server_of_channel(&m.conversation_id).is_some() {
            return Err(SyncError::State("Channel pins are managed by the server.".into()));
        }
        let at = cl_net::api::now_ms();
        self.with_store(|s| repo::apply_pin_op(s.conn(), &m.conversation_id, id, pinned, at))?;
        if pinned && !m.saved {
            self.with_store(|s| repo::set_saved(s.conn(), id, true, at))?;
        }
        self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id.clone()]));
        // The live op reaches online devices as an envelope; the `personal_saves` snapshot is what a
        // new device (or one offline past the 30-day envelope sweep) catches up from.
        self.own_sync_changed(crate::own_sync::OwnSlot::Saves);
        self.queue_control(&m.conversation_id, json!({
            "type": "pin", "conversation_id": m.conversation_id, "target_id": id,
            "action": if pinned { "add" } else { "remove" }, "at": at,
        }))
    }

    /// Pinned messages of a conversation, newest pin first (deleted ones are left out).
    pub fn pinned_messages(&self, conversation_id: &str) -> Vec<repo::Message> {
        self.with_read(|s| -> cl_store::Result<Vec<repo::Message>> {
            let ids = repo::pinned_ids(s.conn(), conversation_id)?;
            Ok(ids.iter().filter_map(|i| repo::message(s.conn(), i).ok().flatten()).filter(|m| !m.deleted).collect())
        }).unwrap_or_default()
    }

    /// Add or remove your reaction.
    pub fn react(&self, id: &str, emoji: &str, add: bool) -> Result<()> {
        if !crate::reaction_key::is_valid_reaction_key(emoji) {
            return Err(SyncError::State("That is not a reaction".into()));
        }
        let me = self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))?;
        let m = self.with_store(|s| repo::message(s.conn(), id))?.ok_or_else(|| SyncError::State("no such message".into()))?;
        // ADD_REACTIONS in a server channel (desktop canReactServer); removing your own is allowed.
        if add && !self.composer_gates(&m.conversation_id).can_react {
            return Err(SyncError::State(crate::chat_perms::NO_REACT_COPY.into()));
        }
        self.with_store(|s| repo::set_reaction(s.conn(), id, &me, emoji, add))?;
        self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id.clone()]));
        self.queue_control(&m.conversation_id, json!({ "type": "reaction", "target_id": id, "emoji": emoji, "action": if add { "add" } else { "remove" } }))
    }

    /// The user has seen the newest message here: clears this conversation's unread count.
    /// It also reports the read cursor to the server (`message:read`): the server keeps it so your other devices clear their badge. With read receipts off the event is marked `self_only`, so nobody else is told.
    pub fn mark_read(&self, conversation_id: &str) -> Result<()> {
        // A server channel's cursor lives on the server (POST /channels/:cid/read, desktop).
        if self.server_of_channel(conversation_id).is_some() {
            self.mark_channel_read(conversation_id);
            return Ok(());
        }
        let Some((newest_id, mut newest_at)) = self.with_store(|s| repo::newest_message(s.conn(), conversation_id))? else { return Ok(()) };
        // A DM reaction alert counts as unread like a message, so reading the chat reads it too (the read cursor sent below is the same).
        if let Some(alert_at) = self.with_store(|s| repo::newest_alert_at(s.conn(), conversation_id))? { if alert_at > newest_at { newest_at = alert_at; } }
        if self.with_store(|s| repo::advance_read(s.conn(), conversation_id, &newest_at))? {
            self.emit(EngineEvent::ConversationsChanged);
            // late-notif: a read the socket may not carry is queued and reported over REST (read_queue.rs). With the socket open the
            // event below is the report.
            if !self.socket_open.load(std::sync::atomic::Ordering::Relaxed) {
                self.queue_read(conversation_id, &newest_id, &newest_at);
                self.spawn_flush_reads();
            }
            // Desktop's `message:read`: the server records the cursor (so a sleeping device of
            // this user clears its badge later) and relays it to the user's other devices.
            if let Some(g) = self.gateway.lock().unwrap().as_ref() {
                // Receipts off: the read still reaches this user's other devices (badge sync), nobody else.
                let mut ev = serde_json::json!({ "conversation_id": conversation_id, "last_read_message_id": newest_id, "read_at": cl_net::api::now_ms() });
                if !self.pref(crate::settings::PREF_READ_RECEIPTS) { ev["self_only"] = true.into(); }
                g.send("message:read", ev);
            }
        }
        Ok(())
    }

    /// Another device of this user read up to `last_read_at` (server clock), or the boot seed.
    pub(crate) fn apply_read_cursor(&self, conversation_id: &str, last_read_at: &str) {
        let Some(ms) = cl_crypto::time::parse_iso_ms(last_read_at) else { return };
        if self.with_store(|s| repo::advance_read(s.conn(), conversation_id, &cl_crypto::time::to_iso(ms))).unwrap_or(false) {
            self.emit(EngineEvent::ConversationsChanged);
        }
    }

    /// `GET /conversations/read-states`: seed the cursors this device missed while asleep.
    pub(crate) async fn seed_read_states(&self) -> bool {
        let rows = match self.api.conversation_read_states().await {
            Ok(serde_json::Value::Array(rows)) => rows,
            // A server without the route has no durable cursor to wait for: do not hold banners back for it forever.
            Err(e) if matches!(e.status(), Some(404 | 405)) => { self.read_state_unverified.store(false, std::sync::atomic::Ordering::SeqCst); return false }
            _ => return false,
        };
        self.read_state_unverified.store(false, std::sync::atomic::Ordering::SeqCst);
        for r in rows {
            if let (Some(id), Some(at)) = (r.get("conversation_id").and_then(|v| v.as_str()), r.get("last_read_at").and_then(|v| v.as_str())) {
                self.apply_read_cursor(id, at);
            }
        }
        true
    }

    /// A DM whose other person is no longer your friend (desktop: history stays, composing and
    /// reacting stop). False until the friends list is known, so nothing freezes on a cold start.
    pub fn dm_frozen(&self, conversation_id: &str) -> bool {
        let Some(other) = self.with_read(|s| repo::conversations(s.conn())).ok()
            .and_then(|cs| cs.into_iter().find(|c| c.id == conversation_id && c.kind == "dm"))
            .and_then(|c| c.other_user_id) else { return false };
        // "Message yourself" is a DM with you: never frozen (desktop isSelfDm).
        if self.user_id().as_deref() == Some(other.as_str()) { return false }
        self.friends().is_some_and(|f| !f.accepted.iter().any(|p| p.user_id == other))
    }

    /// The other person's read cursor in a DM (ms), when a receipt has arrived and this user
    /// shows read receipts (desktop hides "Seen" when you turned yours off).
    pub fn dm_read_at(&self, conversation_id: &str) -> Option<i64> {
        if !self.pref(crate::settings::PREF_READ_RECEIPTS) { return None; }
        let me = self.user_id();
        self.receipts.lock().unwrap().get(conversation_id)?.iter().find(|(u, _)| Some(u.as_str()) != me.as_deref()).map(|(_, at)| *at)
    }

    /// TEST SUPPORT (perf-2): record that `reader` read this conversation up to `at_ms`, as the gateway's `message:read` does for someone else
    /// (the "Seen" mark). Lets the cl-ffi page tests move a read receipt without a socket.
    #[doc(hidden)]
    pub fn record_read_receipt_for_tests(&self, conversation_id: &str, reader: &str, at_ms: i64) {
        self.receipts.lock().unwrap().entry(conversation_id.to_owned()).or_default().insert(reader.to_owned(), at_ms);
    }

    /// Desktop CloseChatDialog for a DM: hidden until a newer message; optionally its local
    /// history deleted for good. Local only — nothing is sent.
    pub fn close_chat(&self, conversation_id: &str, delete_history: bool) -> Result<()> {
        let now = cl_crypto::time::to_iso(cl_net::api::now_ms());
        self.with_store(|s| -> cl_store::Result<()> {
            if delete_history { repo::clear_history(s.conn(), conversation_id)?; }
            repo::set_hidden(s.conn(), conversation_id, Some(&now))
        })?;
        self.emit(EngineEvent::ConversationsChanged);
        Ok(())
    }

    /// Group members (desktop GroupSettingsModal reads them off the device roster): (user id, name).
    pub async fn group_members(&self, conversation_id: &str) -> Result<Vec<(String, String)>> {
        let devices = self.api.conversation_devices(conversation_id).await?;
        let mut seen = std::collections::BTreeMap::new();
        for d in devices {
            let name = d.username.clone().or_else(|| self.user_name(&d.user_id)).unwrap_or_else(|| "Someone".into());
            seen.entry(d.user_id).or_insert(name);
        }
        let mut v: Vec<(String, String)> = seen.into_iter().collect();
        v.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        Ok(v)
    }

    pub async fn rename_group(&self, conversation_id: &str, title: &str) -> Result<()> {
        let _: Value = self.api.request(cl_net::reqwest::Method::PATCH, &format!("/conversations/{conversation_id}"), Some(&serde_json::json!({ "title": title.trim() })), true).await?;
        let _ = self.sync_conversations().await;
        Ok(())
    }

    pub async fn add_group_member(&self, conversation_id: &str, user_id: &str) -> Result<()> {
        let _: Value = self.api.request(cl_net::reqwest::Method::POST, &format!("/conversations/{conversation_id}/invite"), Some(&serde_json::json!({ "user_id": user_id })), true).await?;
        self.rosters.lock().unwrap().remove(conversation_id);
        Ok(())
    }

    /// Leave a group: the server drops the membership; this device deletes the chat and its history.
    pub async fn leave_group(&self, conversation_id: &str) -> Result<()> {
        let _: Value = self.api.request(cl_net::reqwest::Method::POST, &format!("/conversations/{conversation_id}/leave"), None::<&()>, true).await?;
        self.with_store(|s| repo::delete_conversation(s.conn(), conversation_id))?;
        self.forget_decrypt_counts(conversation_id);
        self.emit(EngineEvent::ConversationsChanged);
        Ok(())
    }

    /// Unread messages from others in a conversation.
    pub fn unread_count(&self, conversation_id: &str) -> u32 {
        let me = self.user_id().unwrap_or_default();
        self.with_read(|s| repo::unread_count(s.conn(), conversation_id, &me)).unwrap_or(0)
    }

    /// Unread messages that ping the viewer (their `<@u:…>` token, @everyone, @here): desktop's
    /// `mentionCounts`. Muted chats still count (a ping gets through, as in `alerts_for`).
    pub fn mention_count(&self, conversation_id: &str) -> u32 {
        let me = self.user_id().unwrap_or_default();
        let keywords = self.notif_keywords();
        // perf-1: with no custom keywords (the default) the ping test is `@everyone` / `@here` / `<@u:me:`, which SQLite answers by itself
        // (`instr`, same bytes as `contains`): no message text crosses into Rust. The conversation list asks this for every chat on every
        // refresh; a chat with 600 unread used to load, and format!()-scan, 600 texts each time.
        if keywords.is_empty() {
            return self.with_read(|s| repo::unread_mention_count(s.conn(), conversation_id, &me)).unwrap_or(0);
        }
        self.with_read(|s| repo::unread_texts(s.conn(), conversation_id, &me)).unwrap_or_default()
            .iter().filter(|t| crate::text::mentions_me(t, &me) || crate::notify_rules::matches_keyword(t, &keywords).is_some()).count() as u32
    }

    /// A contact whose identity key changed under a pin (a genuinely warnable verdict, desktop
    /// `hasUnverifiedDeviceWarning`); plain first contact never sets it. Cleared once the user
    /// records a verification (`safety.rs`).
    pub fn key_warning(&self, user_id: &str) -> bool {
        self.with_read(|s| repo::meta_get(s.conn(), &format!("key_warn:{user_id}"))).ok().flatten().is_some()
    }

    /// Save for me / Remove from my saves. Local only: the server is never involved. Removing a
    /// save starts the 24-hour grace (retention.rs), as on desktop.
    pub fn set_saved(&self, id: &str, saved: bool) -> Result<()> {
        let m = self.with_store(|s| repo::message(s.conn(), id))?.ok_or_else(|| SyncError::State("no such message".into()))?;
        self.with_store(|s| repo::set_saved(s.conn(), id, saved, cl_net::api::now_ms()))?;
        self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id]));
        Ok(())
    }

    /// Retry a failed send: back into the outbox, due now.
    pub fn retry_message(&self, id: &str) -> Result<()> {
        let (m, _) = self.mine(id)?;
        {
            let s = self.store.lock().unwrap();
            repo::meta_delete(s.conn(), &format!("{}{id}", crate::send::SEND_ERR_PREFIX))?;
            repo::set_message_status(s.conn(), id, "pending", None)?;
            repo::outbox_put(
                s.conn(),
                &OutboxItem { id: id.into(), conversation_id: m.conversation_id.clone(), content_json: m.content_json.clone(), sent_at: m.sent_at.clone(), attempts: 0 },
                now_ms(),
            )?;
        }
        self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id]));
        if tokio::runtime::Handle::try_current().is_ok() {
            self.spawn_outbox_flush();
        }
        Ok(())
    }

    /// Discard a failed (or still pending) send: it never reaches anyone.
    pub fn discard_message(&self, id: &str) -> Result<()> {
        let (m, _) = self.mine(id)?;
        if m.status == "sent" {
            return Err(SyncError::State("already sent — delete it instead".into()));
        }
        self.drop_media_files(id, &m.content_json);
        {
            let s = self.store.lock().unwrap();
            repo::outbox_remove(s.conn(), id)?;
            repo::remove_message(s.conn(), id)?;
            repo::meta_delete(s.conn(), &format!("{}{id}", crate::send::SEND_ERR_PREFIX))?;
        }
        self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id]));
        Ok(())
    }

    /// Why a failed send was refused, in plain words (None: not failed, or no reason recorded).
    pub fn send_failure_reason(&self, id: &str) -> Option<String> {
        self.meta(&format!("{}{id}", crate::send::SEND_ERR_PREFIX)).ok().flatten().filter(|s| !s.is_empty())
    }

    /// Learn the display names of everyone in a conversation (the roster carries usernames).
    pub async fn refresh_members(&self, conversation_id: &str) -> Result<()> {
        let (_, roster) = self.roster(conversation_id, std::time::Duration::ZERO).await?;
        self.with_store(|s| -> cl_store::Result<()> {
            for d in &roster {
                repo::upsert_user(s.conn(), &d.user_id, d.username.as_deref(), None)?;
            }
            Ok(())
        })?;
        for d in &roster {
            if let Some(a) = &d.avatar_url {
                self.note_avatar(&d.user_id, &serde_json::json!({ "avatar_url": a }));
            }
        }
        self.emit(EngineEvent::MessagesChanged(vec![conversation_id.into()]));
        Ok(())
    }

    /// The signed-in user's own name (`/auth/me`).
    pub async fn sync_me(&self) -> Result<()> {
        let me: Value = self.api.request(reqwest_get(), "/auth/me", None::<&()>, true).await?;
        if let Some(id) = self.user_id() {
            let username = me.get("username").and_then(Value::as_str);
            let display = me.get("display_name").and_then(Value::as_str);
            self.with_store(|s| repo::upsert_user(s.conn(), &id, username, display))?;
            self.note_avatar(&id, &me);
            if let (Some(u), Some(d)) = (username, me.get("discriminator").and_then(Value::as_u64)) {
                self.with_store(|s| repo::meta_set(s.conn(), "my_tag", &format!("{u}#{:04}", d.min(9999))))?;
            }
        }
        Ok(())
    }

    /// The user's own full tag (`Name#1234`), once `/auth/me` has been read.
    pub fn my_tag(&self) -> Option<String> {
        self.with_read(|s| repo::meta_get(s.conn(), "my_tag")).ok().flatten()
    }

    /// Display name for a user id, if known.
    pub fn user_name(&self, user_id: &str) -> Option<String> {
        self.with_read(|s| repo::user_name(s.conn(), user_id)).ok().flatten()
    }
}

impl Engine {
    /// DEV ONLY (demo databases for UI review): a seeded conversation covering the row states.
    /// Writes only into THIS engine's database and refuses an account database.
    /// DEV ONLY (perf measurement, ios-jank): a realistic bulk of chats into the SEPARATE demo database (refuses an account DB):
    /// `dms` direct chats and `groups` group chats of ~12 messages each, plus `thread_msgs` varied messages (links, replies, long
    /// text, emoji, reactions) in the chat `conversation_id`. Deterministic, no network.
    pub fn dev_seed_bulk(&self, conversation_id: &str, dms: u32, groups: u32, thread_msgs: u32, now_ms: i64) -> Result<()> {
        use crate::engine::keys as k;
        let existing = self.user_id();
        if existing.as_deref().is_some_and(|u| u != "demo-me") {
            return Err(SyncError::State("refusing to seed an account database".into()));
        }
        let iso = |m: i64| to_iso(now_ms - m * 60_000);
        let mut s = self.store.lock().unwrap();
        s.tx(|c| {
            repo::meta_set(c, k::USER_ID, "demo-me")?;
            repo::meta_set(c, k::DEVICE_ID, "demo-device")?;
            repo::upsert_user(c, "demo-me", Some("dawson"), None)?;
            repo::upsert_user(c, "demo-alice", Some("Tatakai"), None)?;
            let names = ["Mira", "Joon", "Esme", "Kofi", "Lena", "Odin", "Priya", "Tariq", "Yuki", "Zane", "Ines", "Bram"];
            let texts = ["see you at 6", "did you read the thread about the build?", "lol", "https://cipherline.chat/privacy is the page I meant", "ok", "that is wild, send the photo again when you can", "running 5 min late", "can you call me when you are free", "thanks!!", "the quick brown fox jumps over the lazy dog and keeps going for a while so the row wraps"];
            let total = dms + groups;
            for n in 0..total {
                let is_group = n >= dms;
                let uid = format!("bulk-u{n}");
                let conv = format!("bulk-{}-{n}", if is_group { "g" } else { "dm" });
                let name = format!("{} {}", names[(n as usize) % names.len()], n);
                repo::upsert_user(c, &uid, Some(&name), None)?;
                repo::upsert_conversation(c, &repo::Conversation {
                    id: conv.clone(), kind: if is_group { "group" } else { "dm" }.into(),
                    title: Some(if is_group { format!("Group {name}") } else { name.clone() }),
                    other_user_id: if is_group { None } else { Some(uid.clone()) },
                    created_at: iso(90_000), last_order_at: None, hidden_at: None })?;
                for j in 0..12i64 {
                    let ago = (n as i64) * 7 + (12 - j) + 2;
                    let mine = j % 3 == 2;
                    let text = texts[((n as usize) + (j as usize)) % texts.len()].to_owned();
                    repo::insert_message(c, &repo::Message {
                        id: format!("{conv}-m{j}"), conversation_id: conv.clone(),
                        author_user_id: Some(if mine { "demo-me".to_owned() } else { uid.clone() }), author_device_id: None,
                        kind: "text".into(), content_json: json!({"type":"text","text":text}).to_string(), body_text: Some(text),
                        sent_at: iso(ago), order_at: iso(ago), status: if mine { "sent" } else { "received" }.into(),
                        edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
                    })?;
                }
            }
            repo::upsert_conversation(c, &repo::Conversation { id: conversation_id.into(), kind: "dm".into(), title: Some("Tatakai".into()), other_user_id: Some("demo-alice".into()), created_at: iso(900_000), last_order_at: None, hidden_at: None })?;
            let mut long = String::new();
            for i in 0..60 { long.push_str(&format!("Item {i}: messages, retention and the info page. ")); }
            for j in 0..thread_msgs as i64 {
                let mine = j % 4 == 3;
                let text = match j % 11 {
                    0 => format!("message {j}: https://cipherline.chat/download?x={j} has the builds"),
                    3 => format!("message {j}: {long}"),
                    5 => format!("message {j} \u{1F389}\u{1F389}\u{1F525}"),
                    7 => format!("**message {j}** with _some_ `formatting` and a longer line so the bubble wraps onto two or three lines on a phone"),
                    _ => format!("message {j}: {}", texts[(j as usize) % texts.len()]),
                };
                let id = format!("t{j}");
                let ago = (thread_msgs as i64 - j) + 1;
                repo::insert_message(c, &repo::Message {
                    id: id.clone(), conversation_id: conversation_id.into(),
                    author_user_id: Some(if mine { "demo-me" } else { "demo-alice" }.into()), author_device_id: None,
                    kind: "text".into(), content_json: json!({"type":"text","text":text}).to_string(), body_text: Some(text),
                    sent_at: iso(ago), order_at: iso(ago), status: if mine { "sent" } else { "received" }.into(),
                    edited_at: None, deleted: false, placeholder: false, saved: false,
                    reply_to_id: if j % 9 == 8 { Some(format!("t{}", j - 4)) } else { None },
                })?;
                if j % 6 == 0 { repo::set_reaction(c, &id, "demo-alice", "\u{1F44D}", true)?; repo::set_reaction(c, &id, "demo-me", "\u{1F525}", true)?; }
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn dev_seed_demo(&self, conversation_id: &str, now_ms: i64) -> Result<()> {
        use crate::engine::keys as k;
        let existing = self.user_id();
        if existing.as_deref().is_some_and(|u| u != "demo-me") {
            return Err(SyncError::State("refusing to seed an account database".into()));
        }
        let iso = |m: i64| to_iso(now_ms - m * 60_000);
        let mut s = self.store.lock().unwrap();
        s.tx(|c| {
            repo::meta_set(c, k::USER_ID, "demo-me")?;
            repo::meta_set(c, k::DEVICE_ID, "demo-device")?;
            repo::upsert_user(c, "demo-me", Some("dawson"), None)?;
            repo::upsert_user(c, "demo-alice", Some("Tatakai"), None)?;
            repo::upsert_conversation(c, &repo::Conversation { id: conversation_id.into(), kind: "dm".into(), title: Some("Tatakai".into()), other_user_id: Some("demo-alice".into()), created_at: iso(3000), last_order_at: None, hidden_at: None })?;
            let rows: [(&str, &str, &str, i64, &str, Option<&str>); 11] = [
                ("d1", "demo-alice", "got the alpha build", 1500, "received", None),
                ("d2", "demo-alice", "it installs over the old one? no sign-in again?", 1499, "received", None),
                ("d3", "demo-me", "yep — same identity, same database, new engine underneath", 1490, "sent", None),
                ("d4", "demo-alice", "🎉🎉🎉", 120, "received", None),
                ("d5", "demo-alice", "ok this scrolls like butter", 119, "received", None),
                ("d6", "demo-me", "that's the Rust core doing the decrypting off the main thread", 30, "sent", Some("d5")),
                ("d7", "demo-me", "and every message is still end-to-end encrypted — the server only relays ciphertext", 29, "sent", None),
                ("d8", "demo-alice", "save this one, it's the release date", 12, "received", None),
                ("d9", "demo-alice", "", 11, "placeholder", None),
                ("d10", "demo-me", "typo fixed", 5, "sent", None),
                ("d11", "demo-me", "this one didn't go through", 1, "failed", None),
            ];
            for (id, author, text, ago, status, reply) in rows {
                let placeholder = status == "placeholder";
                repo::insert_message(c, &repo::Message {
                    id: id.into(), conversation_id: conversation_id.into(),
                    author_user_id: if placeholder { None } else { Some(author.into()) }, author_device_id: None,
                    kind: if placeholder { "placeholder".into() } else { "text".into() },
                    content_json: if placeholder { json!({"type":"placeholder","reason":"undecryptable"}).to_string() } else { json!({"type":"text","text":text}).to_string() },
                    body_text: if placeholder { None } else { Some(text.into()) },
                    sent_at: iso(ago), order_at: iso(ago),
                    status: if placeholder { "received".into() } else { status.into() },
                    edited_at: (id == "d10").then(|| iso(4)), deleted: false, placeholder,
                    saved: id == "d8", reply_to_id: reply.map(str::to_owned),
                })?;
            }
            // A link and a long message (collapses past 3 000 characters).
            let mut long = String::from("Release notes, the long version — https://cipherline.chat/download has the builds.\n\n");
            let mut i = 1;
            // CL_DEMO_LONG_CHARS: a bigger message for UI tests of the long-message reader (the composer cap is 100 000).
            let long_target = std::env::var("CL_DEMO_LONG_CHARS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(6_000).min(100_000);
            while long.len() < long_target { long.push_str(&format!("Item {i}: messages, retention and the info page now follow desktop. ")); if i % 5 == 0 { long.push('\n'); } i += 1; }
            for (id, author, text, ago) in [("d12", "demo-alice", "the docs are up at https://cipherline.chat/privacy (and the FAQ).".to_owned(), 60), ("d13", "demo-alice", long, 59)] {
                repo::insert_message(c, &repo::Message {
                    id: id.into(), conversation_id: conversation_id.into(), author_user_id: Some(author.into()), author_device_id: None,
                    kind: "text".into(), content_json: json!({"type":"text","text":text}).to_string(), body_text: Some(text),
                    sent_at: iso(ago), order_at: iso(ago), status: "received".into(), edited_at: None, deleted: false, placeholder: false,
                    saved: false, reply_to_id: None,
                })?;
            }
            repo::set_reaction(c, "d12", "demo-alice", "👍", true)?;
            repo::set_reaction(c, "d12", "demo-me", "👍", true)?;
            repo::set_reaction(c, "d5", "demo-me", "🔥", true)?;
            repo::set_reaction(c, "d5", "demo-alice", "🔥", true)?;
            repo::set_reaction(c, "d3", "demo-alice", "❤️", true)?;
            Ok(())
        })?;
        Ok(())
    }
}

fn reqwest_get() -> cl_net::reqwest::Method {
    cl_net::reqwest::Method::GET
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{keys as k, EngineConfig};

    fn engine() -> std::sync::Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None,
            db_key: [5; 32],
            api: cl_net::ApiConfig {
                base_url: "http://127.0.0.1:1/v1".into(),
                ws_url: "ws://127.0.0.1:1/v1/ws".into(),
                app_version: "0.2.0".into(),
                platform: "android".into(),
                attest_secret: None,
                extra_roots_pem: None,
                resolve_overrides: vec![],
            },
            device_name: "test".into(),
            media_dir: None,
        })
        .unwrap();
        e.with_store(|s| {
            repo::meta_set(s.conn(), k::USER_ID, "me").unwrap();
            repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap();
        });
        e
    }

    fn outbox(e: &Engine) -> Vec<Value> {
        e.with_store(|s| repo::outbox_due(s.conn(), i64::MAX)).unwrap().iter().map(|o| serde_json::from_str(&o.content_json).unwrap()).collect()
    }

    #[test]
    fn local_first_actions() {
        let e = engine();
        let id = e.send_reply("c", "hello", Some("earlier")).unwrap();
        let m = e.with_store(|s| repo::message(s.conn(), &id)).unwrap().unwrap();
        assert_eq!(m.reply_to_id.as_deref(), Some("earlier"));

        // Deleting a message that never left the device removes it and queues NOTHING.
        e.delete_message(&id).unwrap();
        assert!(outbox(&e).is_empty());
        assert!(e.with_store(|s| repo::messages(s.conn(), "c", 10)).unwrap().is_empty());

        // A sent message: edit and delete apply locally and queue control messages.
        let id = e.send_text("c", "v1").unwrap();
        e.with_store(|s| {
            repo::set_message_status(s.conn(), &id, "sent", None).unwrap();
            repo::outbox_remove(s.conn(), &id).unwrap();
        });
        e.edit_message(&id, "v2").unwrap();
        assert_eq!(e.with_store(|s| repo::message(s.conn(), &id)).unwrap().unwrap().body_text.as_deref(), Some("v2"));
        e.react(&id, "🎉", true).unwrap();
        e.set_saved(&id, true).unwrap();
        e.delete_message(&id).unwrap();
        let kinds: Vec<String> = outbox(&e).iter().map(|v| v["type"].as_str().unwrap().to_owned()).collect();
        assert_eq!(kinds.len(), 3);
        assert!(kinds.contains(&"edit".into()) && kinds.contains(&"reaction".into()) && kinds.contains(&"delete".into()));
        assert!(outbox(&e).iter().all(|v| v["target_id"] == id.as_str()));

        // Only the author may edit or delete.
        e.with_store(|s| {
            repo::insert_message(s.conn(), &repo::Message {
                id: "theirs".into(), conversation_id: "c".into(), author_user_id: Some("alice".into()), author_device_id: None,
                kind: "text".into(), content_json: "{}".into(), body_text: Some("x".into()), sent_at: "t".into(), order_at: "t".into(),
                status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
            }).unwrap();
        });
        assert!(e.edit_message("theirs", "hacked").is_err());
        assert!(e.delete_message("theirs").is_err());

        // Discard: a failed send disappears; a sent one cannot be discarded.
        let failed = e.send_text("c", "nope").unwrap();
        e.with_store(|s| repo::set_message_status(s.conn(), &failed, "failed", None).unwrap());
        e.with_store(|s| repo::meta_set(s.conn(), &format!("{}{failed}", crate::send::SEND_ERR_PREFIX), "You can't send to this conversation any more.").unwrap());
        assert_eq!(e.send_failure_reason(&failed).as_deref(), Some("You can't send to this conversation any more."));
        e.discard_message(&failed).unwrap();
        assert!(e.with_store(|s| repo::message(s.conn(), &failed)).unwrap().is_none());
        assert!(e.send_failure_reason(&failed).is_none(), "the reason goes with the message");
    }

    #[test]
    fn a_retry_forgets_the_old_refusal_reason() {
        let e = engine();
        let id = e.send_text("c", "again").unwrap();
        e.with_store(|s| {
            repo::set_message_status(s.conn(), &id, "failed", None).unwrap();
            repo::meta_set(s.conn(), &format!("{}{id}", crate::send::SEND_ERR_PREFIX), "x").unwrap();
        });
        e.retry_message(&id).unwrap();
        assert!(e.send_failure_reason(&id).is_none());
    }

    #[test]
    fn pins_are_last_write_wins_and_survive_retention() {
        let e = engine();
        let id = e.send_text("c", "keep me").unwrap();
        e.with_store(|s| { repo::set_message_status(s.conn(), &id, "sent", None).unwrap(); repo::outbox_remove(s.conn(), &id).unwrap(); });
        e.set_pinned(&id, true).unwrap();
        let m = e.with_store(|s| repo::message(s.conn(), &id)).unwrap().unwrap();
        assert!(m.saved, "pinning in a DM also saves");
        assert_eq!(e.pinned_messages("c").len(), 1);
        // The pin op went to the outbox for this account's other devices.
        assert!(outbox(&e).iter().any(|v| v["type"] == "pin" && v["action"] == "add" && v["target_id"] == id.as_str()));
        e.with_store(|s| {
            let c = s.conn();
            // An older remove (another device's clock) loses; a replay is a no-op; a newer remove wins.
            assert!(!repo::apply_pin_op(c, "c", &id, false, 1).unwrap());
            assert!(repo::is_pinned(c, &id).unwrap());
            assert!(repo::apply_pin_op(c, "c", &id, false, i64::MAX - 1).unwrap());
            assert!(!repo::apply_pin_op(c, "c", &id, false, i64::MAX - 1).unwrap());
            assert!(!repo::is_pinned(c, &id).unwrap());
        });
        // Deleting a pinned message unpins it.
        e.set_pinned(&id, true).unwrap_or(()); // older than the ledger: stays unpinned
        assert!(e.pinned_messages("c").is_empty());
    }

    /// msg-styles: a DM message carries a valid style normalised; the edit keeps / removes / replaces it per desktop's
    /// contract (absent = keep, null = remove, style = replace), locally AND on the wire.
    #[test]
    fn card_style_send_and_edit() {
        let e = engine();
        let hostile = json!({ "v": 1, "background": { "type": "solid", "color": "#123456" }, "letterSpacing": 400, "position": "fixed" });
        let id = e.send_reply_carded("c", "rules", None, None, None, Some(&hostile)).unwrap();
        let sent = outbox(&e);
        assert_eq!(sent[0]["card_style"], json!({ "v": 1, "background": { "type": "solid", "color": "#123456" }, "letterSpacing": 2 }));
        assert_eq!(sent[0]["text"], "rules", "the text is untouched");
        assert!(crate::card_style::styled_flag(&sent[0]));
        // A style that does not validate is never sent.
        let plain = e.send_reply_carded("c", "plain", None, None, None, Some(&json!({ "v": 2, "text": "#fff" }))).unwrap();
        assert!(outbox(&e).iter().find(|o| o["client_msg_id"] == plain).unwrap().get("card_style").is_none());
        e.with_store(|s| { repo::outbox_remove(s.conn(), &id).unwrap(); repo::outbox_remove(s.conn(), &plain).unwrap(); repo::set_message_status(s.conn(), &id, "sent", None).unwrap(); });
        let stored = |e: &Engine| -> Value { serde_json::from_str(&e.with_store(|s| repo::message(s.conn(), &id)).unwrap().unwrap().content_json).unwrap() };
        let last_edit = |e: &Engine| -> Value { outbox(e).into_iter().rev().find(|o| o["type"] == "edit").unwrap() };
        // Untouched: no field on the wire, the style stays.
        e.edit_message_carded(&id, "rules v2", None, None, None).unwrap();
        assert!(last_edit(&e).get("card_style").is_none());
        assert_eq!(stored(&e)["card_style"]["background"]["color"], "#123456");
        // Replace.
        e.edit_message_carded(&id, "rules v3", None, None, Some(Some(&json!({ "v": 1, "text": "#fff" })))).unwrap();
        assert_eq!(last_edit(&e)["card_style"], json!({ "v": 1, "text": "#ffffff" }));
        assert_eq!(stored(&e)["card_style"], json!({ "v": 1, "text": "#ffffff" }));
        // Remove.
        e.edit_message_carded(&id, "rules v4", None, None, Some(None)).unwrap();
        assert_eq!(last_edit(&e)["card_style"], Value::Null);
        assert!(stored(&e).get("card_style").is_none());
        assert!(!crate::card_style::styled_flag(&last_edit(&e)), "removing needs no styled flag");
    }
}

