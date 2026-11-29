//! Push: the API sends DATA-ONLY wake-ups (`{t: wake|call|call_end|approval}`) through FCM / APNs
//! — never content. The app wakes, pulls and decrypts like it does in the foreground, then shows
//! its own notification built from the decrypted messages (desktop: one per conversation, titled
//! with the conversation, the newest text as the body).
use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::Result;

#[derive(Clone, Debug)]
pub struct PendingNotification {
    pub conversation_id: String,
    pub title: String,
    pub body: String,
    /// New messages in this conversation since the last notification.
    pub count: u32,
    pub is_group: bool,
    /// The newest message's sender (its picture is the notification's icon).
    pub sender_user_id: Option<String>,
    /// The newest unread messages, oldest first (at most `NOTIFY_LINES`), for a conversation-
    /// style notification.
    pub lines: Vec<NotificationLine>,
    /// At least one alerting message pings the viewer (an @ping, @everyone / a held role, or a
    /// keyword): it may pierce Do Not Disturb when "Let @mentions through" is on, and it is the
    /// "Mentions" Android channel.
    pub is_mention: bool,
    /// Number for the notification (desktop badge rules: loud unread, mentions-only mentions...).
    pub badge: u32,
    /// A server channel's banner: which server, and its name / the channel's name, so the phone
    /// can lead with the sender and badge the picture with the server's icon. `None` for DMs
    /// and group chats.
    pub server: Option<ServerPlace>,
    /// Everything NEW in this banner is a DM reaction (no new message): a hidden-preview banner says "Reacted to a message"
    /// instead of "New message".
    pub reaction_only: bool,
}

/// Where a server-channel notification comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerPlace {
    pub server_id: String,
    pub server_name: String,
    pub channel_name: String,
}

#[derive(Clone, Debug)]
pub struct NotificationLine {
    pub author_user_id: Option<String>,
    pub author_name: String,
    pub text: String,
    pub at_ms: i64,
    /// The stored message (to fetch its picture for an image attachment).
    pub message_id: String,
    /// `image` | `gif` | `video` | `audio` | `file` for an attachment line, else `None`.
    pub media: Option<String>,
}

const NOTIFY_LINES: usize = 6;
/// ios-nse: the APNs mode the last token registration got.
const APNS_MODE_KEY: &str = "push_apns_mode";

/// A DM / group message that pings the viewer: their `<@u:id:…>` token, or @everyone / @here
/// (desktop `messageTextMentionsUser`). Non-text rows never ping.
pub fn pings_viewer(kind: &str, raw_text: Option<&str>, me: &str) -> bool {
    kind == "text" && raw_text.is_some_and(|t| crate::text::mentions_me(t, me))
}

/// Per-chat notification mode (desktop `notifPref`, DMs and groups): `all` alerts for every
/// message, `mentions` only for pings, `none` for none at all — except that a ping still gets
/// through a muted chat (the point of muting to @mentions rather than silence).
pub fn alerts_for(mode: crate::server_ext::NotifMode, is_ping: bool) -> bool {
    mode == crate::server_ext::NotifMode::All || is_ping
}

/// A DM / group message that pings the viewer OR hits one of their keywords (desktop
/// `resolveNotification`: `directMention || matchesKeyword`). Whole-word, case-insensitive.
pub fn is_mention_text(kind: &str, raw_text: Option<&str>, me: &str, keywords: &[String]) -> bool {
    pings_viewer(kind, raw_text, me)
        || (kind == "text" && raw_text.is_some_and(|t| crate::notify_rules::matches_keyword(t, keywords).is_some()))
}

/// late-notif: with the other devices' read cursors unverified, a message older than this is not announced (10 min).
pub(crate) const STALE_UNVERIFIED_MS: i64 = 10 * 60 * 1000;

fn notified_key(conversation_id: &str) -> String {
    format!("notified_at:{conversation_id}")
}

impl Engine {
    /// This chat's EFFECTIVE notification level (DM or group): a live mute (the shared record, docs/specs/mute-sync.md) reads as
    /// `None`; otherwise its saved level, else All. Everything that decides (alerts, badges, wake banners, reactions) reads this.
    pub fn chat_notif_mode(&self, conversation_id: &str) -> crate::server_ext::NotifMode {
        if self.mute_state(conversation_id).is_some() { return crate::server_ext::NotifMode::None; }
        self.chat_saved_notif_mode(conversation_id)
    }

    /// The same, for a loop over many chats that already holds the live mute map (one read, not one per chat).
    pub(crate) fn chat_notif_mode_in(&self, mutes: &crate::timed_mute::MuteMap, conversation_id: &str) -> crate::server_ext::NotifMode {
        if mutes.contains_key(conversation_id) { return crate::server_ext::NotifMode::None; }
        self.chat_saved_notif_mode(conversation_id)
    }

    /// [`Engine::chat_notif_mode`] for every chat in one pass (the Messages list): ONE read of the live mute map and ONE range read of
    /// the saved `notif.chat.*` levels, instead of a mute-map read and a settings read per chat. Same rule, chat by chat: a live mute
    /// reads as `None`; else the saved level (never `None`), else All. A chat not in the result is `All`.
    pub fn chat_notif_modes_all(&self) -> std::collections::HashMap<String, crate::server_ext::NotifMode> {
        use crate::server_ext::NotifMode;
        const PREFIX: &str = "setting:notif.chat.";
        let mutes = self.mutes();
        let saved = self.with_read(|s| repo::meta_map_with_prefix(s.conn(), PREFIX)).unwrap_or_default();
        let mut out: std::collections::HashMap<String, NotifMode> = saved.into_iter()
            .filter_map(|(k, v)| NotifMode::parse(&v).filter(|m| *m != NotifMode::None).map(|m| (k[PREFIX.len()..].to_owned(), m)))
            .collect();
        for id in mutes.keys() { out.insert(id.clone(), NotifMode::None); }
        out
    }

    /// The saved level underneath a mute (All / @Mentions only).
    pub fn chat_saved_notif_mode(&self, conversation_id: &str) -> crate::server_ext::NotifMode {
        self.setting(&format!("notif.chat.{conversation_id}")).and_then(|v| crate::server_ext::NotifMode::parse(&v))
            .filter(|m| *m != crate::server_ext::NotifMode::None)
            .unwrap_or(crate::server_ext::NotifMode::All)
    }

    /// Pick a level. `None` is the old permanent "Mute": now the shared mute record, "until I turn it back on". All / Mentions also
    /// end a live mute (the newest intent wins; the saved level was kept underneath it).
    pub fn set_chat_notif_mode(&self, conversation_id: &str, mode: crate::server_ext::NotifMode) -> Result<()> {
        self.migrate_permanent_mutes();
        if mode == crate::server_ext::NotifMode::None {
            self.set_setting(&format!("notif.chat.{conversation_id}"), None)?;
            self.mute_set(conversation_id, crate::timed_mute::MuteDuration::Forever)?;
            return Ok(());
        }
        self.unmute(conversation_id)?;
        self.set_setting(&format!("notif.chat.{conversation_id}"), (mode != crate::server_ext::NotifMode::All).then(|| mode.as_str()))?;
        Ok(())
    }

    /// Does the core still count something unread behind this banner (a chat's unread, or a channel's
    /// unread / mentions)? When it does not — read here, or on another device — the banner goes.
    pub fn still_unread(&self, id: &str) -> bool {
        if let Some(sid) = self.server_of_channel(id) {
            return self.server_layout(&sid).is_some_and(|l| l.channels.iter().any(|c| c.channel_id == id && (c.unread > 0 || c.mentions > 0)));
        }
        self.unread_count(id) > 0
    }

    /// What a DM reaction reads in a banner: `Reacted 👍 to: “<the message's preview>”` (the same preview words / truncation as a message
    /// banner: "Photo", "GIF", "Video", ...). A custom emoji is named `:name:`; a message that is gone is just "a message".
    pub(crate) fn reaction_banner_text(&self, a: &repo::ReactionAlert) -> String {
        let emoji = crate::reaction_rule::emoji_for_banner(&a.emoji);
        match self.with_read(|s| repo::message(s.conn(), &a.target_id)).ok().flatten().filter(|m| !m.deleted && !m.placeholder) {
            Some(m) => format!("Reacted {emoji} to: \u{201c}{}\u{201d}", crate::notif_preview::notif_preview(&m.kind, m.body_text.as_deref(), &m.content_json).text),
            None => format!("Reacted {emoji} to a message"),
        }
    }

    /// `PUT /devices/:id/push-token {provider: fcm|apns, token}`.
    pub async fn register_push_token(&self, provider: &str, token: &str) -> Result<()> {
        let Some(device) = self.device_id() else { return Ok(()) };
        let _: Value = self.api.request(cl_net::reqwest::Method::PUT, &format!("/devices/{device}/push-token"),
            Some(&json!({ "provider": provider, "token": token })), true).await?;
        Ok(())
    }

    /// ios-nse: register the token with an APNs delivery mode (`apns_mode: "nse"` = this build has a Notification Service Extension, so
    /// the server may send a message wake as a VISIBLE `mutable-content` alert the extension rewrites). A server that does not know the
    /// field refuses the whole body (the API's ValidationPipe forbids unknown properties): then the token is registered WITHOUT it, so
    /// registration never breaks and the phone keeps today's silent wakes. `Ok(true)` = the mode was accepted.
    pub async fn register_push_token_mode(&self, provider: &str, token: &str, apns_mode: Option<&str>) -> Result<bool> {
        let Some(device) = self.device_id() else { return Ok(false) };
        let path = format!("/devices/{device}/push-token");
        if let Some(mode) = apns_mode {
            match self.api.request::<Value>(cl_net::reqwest::Method::PUT, &path, Some(&json!({ "provider": provider, "token": token, "apns_mode": mode })), true).await {
                Ok(_) => { let _ = self.with_store(|s| repo::meta_set(s.conn(), APNS_MODE_KEY, mode)); return Ok(true); }
                Err(e) if matches!(e.status(), Some(400 | 422)) => {}
                Err(e) => return Err(e.into()),
            }
        }
        let _: Value = self.api.request(cl_net::reqwest::Method::PUT, &path, Some(&json!({ "provider": provider, "token": token })), true).await?;
        let _ = self.with_store(|s| repo::meta_set(s.conn(), APNS_MODE_KEY, if apns_mode.is_some() { "refused" } else { "silent" }));
        Ok(false)
    }

    /// What the last registration got (`nse` | `refused` = the server does not know the mode yet | `silent`), for diagnostics.
    pub fn apns_mode_state(&self) -> Option<String> {
        self.with_read(|s| repo::meta_get(s.conn(), APNS_MODE_KEY)).ok().flatten()
    }

    /// Notifications off / signing out: stop background wake-ups for this device.
    pub async fn clear_push_token(&self) -> Result<()> {
        let Some(device) = self.device_id() else { return Ok(()) };
        let _: Value = self.api.request(cl_net::reqwest::Method::DELETE, &format!("/devices/{device}/push-token"), None::<&()>, true).await?;
        Ok(())
    }

    /// A message's delivery state (`pending` | `sent` | `failed` | `received`).
    pub fn message_status(&self, id: &str) -> Option<String> {
        self.with_read(|s| repo::message(s.conn(), id)).ok().flatten().map(|m| m.status)
    }

    /// Hold every banner for `ms` (until `refresh_read_state` lifts it).
    pub fn hold_notifications(&self, ms: i64) {
        self.notify_hold_until.store(cl_net::api::now_ms() + ms, std::sync::atomic::Ordering::SeqCst);
    }

    /// What the account's OTHER devices have read, before any banner is built from this device's counts:
    /// DMs and groups from the server's read cursors (`GET /conversations/read-states`, which `message:read` feeds),
    /// server channels from the server-counted unread (`GET /servers/:id/unread`, which `POST /channels/:id/read` feeds).
    /// Bounded (4 s) so a slow network cannot eat the wake; on failure it returns false and the freshest state we have
    /// is used (the caller re-checks right after). Always lifts the hold.
    pub async fn refresh_read_state(&self) -> bool { self.refresh_read_state_opts(true).await }

    /// `spawn_reconcile = false` for a wake pass: its own `sync_unread_channels` runs the reconcile inline, once.
    pub(crate) async fn refresh_read_state_opts(&self, spawn_reconcile: bool) -> bool {
        // The servers are read CONCURRENTLY and each read runs to completion in its own task: the 4 s budget below only decides
        // how long the banners wait. Read one after another inside the budget, a phone with several servers on a slow link
        // dropped the later servers' unread counts on the floor every cold start (a cancelled future is not a late one).
        // bg-wake-4: Android runs this after every wake whose pass could not finish (and the lean open used to): from a BACKGROUNDED phone it is the
        // same cheap scan the wake pass does (ONE cross-server counts request, delta pages), not a per-server counts read + a layout read per server.
        if self.backgrounded() {
            let work = async { let (scan, seeded) = tokio::join!(self.wake_scan_servers(), self.seed_read_states()); scan && seeded };
            let ok = tokio::time::timeout(std::time::Duration::from_secs(4), work).await.unwrap_or(false);
            self.read_state_ok.store(ok, std::sync::atomic::Ordering::SeqCst);
            self.notify_hold_until.store(0, std::sync::atomic::Ordering::SeqCst);
            return ok;
        }
        let work = async {
            // The layout reads START FIRST: they used to be spawned after the DM read-state call returned, inside this same budget, so on a
            // slow link right after a reconnect (the call took > 4 s) the budget cancelled the future BEFORE any server was asked and no
            // channel count was refreshed at all (channel-delivery-2).
            let tasks: Vec<_> = self.servers().unwrap_or_default().into_iter().map(|sv| { let e = self.arc(); tokio::spawn(async move { e.refresh_server_counts(&sv.server_id, spawn_reconcile).await.is_ok() }) }).collect();
            let mut ok = self.seed_read_states().await;
            for t in tasks { ok &= t.await.unwrap_or(false); }
            ok
        };
        let ok = tokio::time::timeout(std::time::Duration::from_secs(4), work).await.unwrap_or(false);
        self.read_state_ok.store(ok, std::sync::atomic::Ordering::SeqCst);
        self.notify_hold_until.store(0, std::sync::atomic::Ordering::SeqCst);
        ok
    }

    /// Whether the last `refresh_read_state` completed.
    pub fn read_state_fresh(&self) -> bool { self.read_state_ok.load(std::sync::atomic::Ordering::SeqCst) }

    /// item 7: true while this wake pass was told another device of the user is attentive.
    pub(crate) fn attentive_elsewhere_gate(&self) -> bool {
        let now = cl_net::api::now_ms();
        let last = self.last_wake_ms.load(std::sync::atomic::Ordering::SeqCst);
        // A wake pass, or the app in the BACKGROUND (a background socket that delivers `message:new` to a phone whose user is at the PC).
        let background_context = (last > 0 && now - last < 90_000) || self.in_background.load(std::sync::atomic::Ordering::Relaxed);
        background_context && self.api.attentive_elsewhere_since().is_some_and(|at| now - at < 120_000)
    }

    fn notifications_held(&self) -> bool {
        self.notify_hold_until.load(std::sync::atomic::Ordering::SeqCst) > cl_net::api::now_ms()
    }

    fn conversation_read_at(&self, id: &str) -> String {
        self.with_read(|s| s.conn().query_row("SELECT COALESCE(read_at, '') FROM conversations WHERE id = ?1", [id], |r| r.get::<_, String>(0)).ok())
            .unwrap_or_default()
    }

    // `on_wake` (the push-wake pass) lives in `wake_pass.rs`.

    /// Unread messages from others that have not been notified yet, one entry per conversation
    /// (marks them notified). Server channels are not included (their unread is server-counted).
    pub fn take_notifications(&self) -> Vec<PendingNotification> {
        // ios-double-notif: the whole pass (read the notified cursor, build, move the cursor) is ONE critical section. A wake pass and the
        // socket's `MessagesChanged` (or two wakes: message + channel) run it from different threads; unlocked, each read the old cursor and
        // each returned the same banner, so the phone rang twice.
        let _pass = self.take_gate.lock().unwrap_or_else(|p| p.into_inner());
        // ios-nse: `take_gate` only serialises passes inside ONE process. The app and its Notification Service Extension are two processes
        // on the same database, so every notified-cursor move is a compare-and-set (`meta_cas`): the pass that moves a cursor announces
        // what it covers, a pass that loses the race drops that chat and looks again (the winner's cursor now excludes what it announced,
        // so the second look only finds what arrived after). Bounded: three rounds.
        let mut out = Vec::new();
        for _ in 0..3 {
            let mut lost = false;
            out.extend(self.take_notifications_round(&mut lost));
            if !lost { break; }
        }
        out
    }

    fn take_notifications_round(&self, lost: &mut bool) -> Vec<PendingNotification> {
        // Read state of the other devices is not in yet: build nothing (and consume nothing) rather than ring for it.
        if self.notifications_held() { return Vec::new(); }
        // item 7: while another device of this user is attentive (the desktop in use), a WAKE pass announces nothing and consumes nothing: the
        // wake may have been sent earlier and reached this phone late. The server re-arms its release for when the user leaves the PC. Only a
        // wake pass that began recently is gated (the foreground app is not), and only on a positive answer: no answer = notify as before.
        if self.attentive_elsewhere_gate() { crate::diagnostics::record_note("wake", "held back: another of your devices is in use (nothing consumed)"); return Vec::new(); }
        let me = self.user_id().unwrap_or_default();
        let convs = self.with_read(|s| repo::conversations(s.conn())).unwrap_or_default();
        let keywords = self.notif_keywords();
        // Someone the viewer blocked never rings the phone (a group may still carry their messages).
        let blocked: std::collections::HashSet<String> = self.friends().map(|f| f.blocked.into_iter().map(|p| p.user_id).collect()).unwrap_or_default();
        let unverified = self.read_state_unverified.load(std::sync::atomic::Ordering::SeqCst);
        let stale_ms = self.stale_unverified_ms.load(std::sync::atomic::Ordering::Relaxed);
        let mut out = Vec::new();
        // perf-2: this runs after EVERY message the app sees, over every chat. Which chats have anything to announce is ONE statement now (it was
        // `unread_count` + the notified cursor + `newest_message` per chat, ~3 x 41 round trips with 41 unread chats): a chat qualifies when it has
        // an unread message from someone else AND (perf-1) its newest visible message is past its notified cursor, or it has no cursor yet. A chat
        // whose newest message is not past the cursor has nothing new (`fresh` below filters on `order_at > since`, so it would come out empty).
        // Same chats, same order as before: `candidate_equals_the_old_per_chat_checks` in the tests below.
        let candidates: std::collections::HashSet<String> = self.with_read(|s| repo::notify_candidates(s.conn(), &me)).unwrap_or_default().into_iter().collect();
        for c in convs {
            if !candidates.contains(&c.id) {
                continue;
            }
            let since_raw = self.with_read(|s| repo::meta_get(s.conn(), &notified_key(&c.id))).ok().flatten();
            let since = since_raw.clone().unwrap_or_default();
            let recent = self.with_read(|s| repo::messages_before(s.conn(), &c.id, None, 50)).unwrap_or_default();
            // Only what is still unread: past the cursor another device (or this one) moved.
            let read_at = self.conversation_read_at(&c.id);
            // late-notif: a late wake whose read-cursor refresh failed must not announce a message that is old enough for another device to have
            // read it. The conversation is left untouched (cursor not moved), so the next pass that CAN verify decides: still unread -> rings then.
            if unverified && recent.iter().any(|m| m.order_at > read_at && m.order_at > since && m.author_user_id.as_deref() != Some(me.as_str())
                && !m.placeholder && !m.deleted && m.kind != "call_key"
                && cl_crypto::time::parse_iso_ms(&m.sent_at).is_some_and(|t| cl_net::api::now_ms() - t > stale_ms)) {
                crate::diagnostics::record_note("wake", "held back a chat: its message is old and the other devices' read state could not be checked");
                continue;
            }
            let fresh: Vec<_> = recent.iter().cloned()
                .filter(|m| m.order_at > read_at && !m.placeholder && !m.deleted && m.kind != "call_key" && m.author_user_id.as_deref() != Some(me.as_str()) && !m.author_user_id.as_deref().is_some_and(|a| blocked.contains(a)) && m.order_at > since)
                .collect();
            // Per-chat level: a chat set to @mentions only (or Off) alerts only for a ping.
            let mode = self.chat_notif_mode(&c.id);
            let fresh: Vec<_> = if mode == crate::server_ext::NotifMode::All { fresh } else {
                fresh.into_iter().filter(|m| alerts_for(mode, is_mention_text(&m.kind, m.body_text.as_deref(), &me, &keywords))).collect()
            };
            let is_mention = fresh.iter().any(|m| is_mention_text(&m.kind, m.body_text.as_deref(), &me, &keywords));
            // DM reaction alerts (owner 2026-11-21): the other person's new reactions, each its own line. A muted / mentions-only chat
            // never rings for one (they still count unread, like its muted messages). Someone the viewer blocked never rings.
            let rx_all: Vec<repo::ReactionAlert> = if crate::reaction_rule::conv_kind_of(&c.kind) == crate::reaction_rule::ConvKind::Dm && mode == crate::server_ext::NotifMode::All {
                self.with_read(|s| repo::unread_reaction_alerts(s.conn(), &c.id, &me)).unwrap_or_default().into_iter().filter(|a| !blocked.contains(&a.reactor_user_id)).collect()
            } else { Vec::new() };
            let rx_fresh: Vec<&repo::ReactionAlert> = rx_all.iter().filter(|a| a.order_at > since).collect();
            let newest_msg = fresh.last();
            let newest_rx = rx_fresh.last().copied();
            if newest_msg.is_none() && newest_rx.is_none() {
                // Quiet by choice: remember we have seen up to here so it is not reconsidered.
                let last_msg = recent.last().map(|m| m.order_at.clone());
                let last_alert = self.with_read(|s| repo::newest_alert_at(s.conn(), &c.id)).ok().flatten();
                // ios-nse: never move a cursor another process moved meanwhile (a plain write could move it BACK and re-announce).
                if let Some(last) = last_msg.into_iter().chain(last_alert).max() { let _ = self.with_store(|s| repo::meta_cas(s.conn(), &notified_key(&c.id), since_raw.as_deref(), &last)); }
                continue
            }
            let newest_is_rx = match (newest_msg, newest_rx) { (Some(m), Some(a)) => a.order_at > m.order_at, (None, Some(_)) => true, _ => false };
            // A DM from someone whose name this device has not filed under the chat yet: the sender it carries.
            let newest_author: Option<String> = if newest_is_rx { newest_rx.map(|a| a.reactor_user_id.clone()) } else { newest_msg.and_then(|m| m.author_user_id.clone()) };
            let title = c.title.clone()
                .or_else(|| c.other_user_id.as_deref().and_then(|u| self.user_name(u)))
                .or_else(|| if c.kind == "group" { None } else { newest_author.as_deref().and_then(|u| self.user_name(u)) })
                .unwrap_or_else(|| "New message".into());
            let mut body = if newest_is_rx {
                self.reaction_banner_text(newest_rx.expect("newest_is_rx"))
            } else {
                let newest = newest_msg.expect("a message");
                crate::notif_preview::notif_preview(&newest.kind, newest.body_text.as_deref(), &newest.content_json).text
            };
            if c.kind == "group" && !newest_is_rx {
                if let Some(author) = newest_author.as_deref().and_then(|u| self.user_name(u)) {
                    body = format!("{author}: {body}");
                }
            }
            let cursor = [newest_msg.map(|m| m.order_at.clone()), newest_rx.map(|a| a.order_at.clone())].into_iter().flatten().max().unwrap_or_default();
            // ios-nse: the cursor move IS the claim. Another process (the app vs its Notification Service Extension) that moved it first
            // announced these messages; this pass drops the chat and the next round looks again from the new cursor.
            if !self.with_store(|s| repo::meta_cas(s.conn(), &notified_key(&c.id), since_raw.as_deref(), &cursor)).unwrap_or(false) {
                *lost = true;
                continue;
            }
            // Everything unread (not only what is new since the last banner), so the stack
            // still reads as a conversation after each update.
            let unread: Vec<_> = recent.iter()
                .filter(|m| !m.placeholder && !m.deleted && m.kind != "call_key" && m.author_user_id.as_deref() != Some(me.as_str()))
                .rev().take(self.with_read(|s| repo::unread_message_count(s.conn(), &c.id, &me)).unwrap_or(0).min(NOTIFY_LINES as u32) as usize).collect::<Vec<_>>()
                .into_iter().rev().collect();
            // A chat set to @mentions only shows just the messages that ping: the rest were asked not to
            // interrupt, so they must not ride along in the banner.
            let unread: Vec<_> = unread.into_iter().filter(|m| mode == crate::server_ext::NotifMode::All || alerts_for(mode, is_mention_text(&m.kind, m.body_text.as_deref(), &me, &keywords))).collect();
            let mut lines: Vec<NotificationLine> = unread.iter().map(|m| NotificationLine {
                author_user_id: m.author_user_id.clone(),
                author_name: m.author_user_id.as_deref().and_then(|u| self.user_name(u)).unwrap_or_else(|| "Someone".into()),
                text: crate::notif_preview::notif_preview(&m.kind, m.body_text.as_deref(), &m.content_json).text,
                at_ms: cl_crypto::time::parse_iso_ms(&m.sent_at).unwrap_or_else(cl_net::api::now_ms),
                message_id: m.id.clone(),
                media: crate::notif_preview::notif_preview(&m.kind, m.body_text.as_deref(), &m.content_json).media.map(str::to_owned),
            }).collect();
            // Each unread reaction is a line of its own (the reacted-to message's id, so a tap can jump to it; never a media fetch).
            lines.extend(rx_all.iter().map(|a| NotificationLine {
                author_user_id: Some(a.reactor_user_id.clone()),
                author_name: self.user_name(&a.reactor_user_id).unwrap_or_else(|| "Someone".into()),
                text: self.reaction_banner_text(a),
                at_ms: cl_crypto::time::parse_iso_ms(&a.order_at).unwrap_or_else(cl_net::api::now_ms),
                message_id: a.target_id.clone(),
                media: None,
            }));
            lines.sort_by_key(|l| l.at_ms);
            if lines.len() > NOTIFY_LINES { lines.drain(..lines.len() - NOTIFY_LINES); }
            let c_id = c.id.clone();
            out.push(PendingNotification {
                conversation_id: c.id,
                title,
                body,
                count: (fresh.len() + rx_fresh.len()) as u32,
                is_group: c.kind == "group",
                sender_user_id: newest_author,
                lines,
                is_mention,
                badge: self.conversation_badge(&c_id),
                server: None,
                reaction_only: fresh.is_empty(),
            });
        }
        out.extend(self.take_channel_notifications_round(lost));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_ext::NotifMode;

    #[test]
    fn mentions_only_lets_pings_through() {
        assert!(alerts_for(NotifMode::All, false));
        assert!(!alerts_for(NotifMode::Mentions, false));
        assert!(alerts_for(NotifMode::Mentions, true));
        assert!(!alerts_for(NotifMode::None, false));
        assert!(alerts_for(NotifMode::None, true));
    }

    #[test]
    fn pings_need_a_token_or_everyone() {
        assert!(pings_viewer("text", Some("hi <@u:me:Pat>"), "me"));
        assert!(pings_viewer("text", Some("@everyone lunch"), "me"));
        assert!(!pings_viewer("text", Some("hi <@u:other:Sam>"), "me"));
        assert!(!pings_viewer("attachment", Some("<@u:me:Pat>"), "me"));
        assert!(!pings_viewer("text", None, "me"));
    }
}
