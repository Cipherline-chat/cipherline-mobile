//! Channel permissions, composer gating, rate limiting, upload limits, mention ranking and the
//! other "can I / may I" rules of the chat composer. Everything here mirrors the desktop (cited
//! per item) and is only a UX mirror: the server enforces each of these independently.
//!
//! Desktop sources: `ChatPane.tsx` (canSend / canAttach / canReactServer / canEmbed / cooldown),
//! `utils/messageMenuGating.ts`, `utils/messageDeleteConfirm.ts`, `utils/mentionSuggestions.ts`,
//! `utils/composerFun.ts` (big-room confirm), `utils/uploadLimitCopy.ts`.
use std::collections::{HashMap, VecDeque};
use std::sync::OnceLock;

use cl_net::api::now_ms;
use regex::Regex;
use serde_json::Value;

use crate::engine::Engine;
use crate::Result;

/// Permission bits (packages/shared/permissions.ts).
pub mod bits {
    pub const SEND_MESSAGES: u64 = 1 << 17;
    pub const MANAGE_MESSAGES: u64 = 1 << 18;
    pub const EMBED_LINKS: u64 = 1 << 19;
    pub const ATTACH_FILES: u64 = 1 << 20;
    pub const MENTION_EVERYONE: u64 = 1 << 22;
    pub const ADD_REACTIONS: u64 = 1 << 23;
    pub const SAVE_MESSAGES: u64 = 1 << 30;
}

// ── composer gates ───────────────────────────────────────────────────────────────────────

/// What the viewer may do in a conversation (desktop's `canSend` … `canMention` block).
/// `perms == 0` means "not loaded": the basic rights stay permissive (the server still
/// refuses) and the privilege bits stay off, exactly as desktop's `undefined` handling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gates {
    pub can_send: bool,
    pub can_attach: bool,
    pub can_react: bool,
    pub can_embed: bool,
    pub can_mention_everyone: bool,
    pub can_manage_messages: bool,
}

impl Gates {
    /// DMs and groups: no permission bits apply (desktop: `!isServerChannel` → permissive).
    pub const OPEN: Gates = Gates { can_send: true, can_attach: true, can_react: true, can_embed: true, can_mention_everyone: true, can_manage_messages: false };
}

pub fn gates(perms: u64) -> Gates {
    let known = perms != 0;
    let has = |bit: u64| perms & bit != 0;
    Gates {
        can_send: !known || has(bits::SEND_MESSAGES),
        can_attach: !known || has(bits::ATTACH_FILES),
        can_react: !known || has(bits::ADD_REACTIONS),
        can_embed: !known || has(bits::EMBED_LINKS),
        can_mention_everyone: known && has(bits::MENTION_EVERYONE),
        can_manage_messages: known && has(bits::MANAGE_MESSAGES),
    }
}

pub const NO_SEND_PLACEHOLDER: &str = "You don't have permission to send messages in this channel";
pub const NO_REACT_COPY: &str = "You don't have permission to add reactions in this channel.";
pub const NO_EVERYONE_COPY: &str = "You don't have permission to mention @everyone in this channel.";
pub const NO_EMBED_TITLE: &str = "No link permission";
pub const NO_EMBED_STRIP: &str = "You can't send links in this channel. Remove the URL to send your message.";
pub const NO_EMBED_TOAST: &str = "Your message contains a URL but you don't have permission to send links in this channel. Remove the URL to send.";
pub const NO_ATTACH_COPY: &str = "You don't have permission to attach files in this channel.";

/// The composer's placeholder (desktop `ChatPane` textarea): no-permission, staged files,
/// self chat, else `Message…`.
pub fn placeholder(can_send: bool, staged_files: bool, self_chat: bool) -> &'static str {
    if !can_send { NO_SEND_PLACEHOLDER }
    else if staged_files { "Add a caption…" }
    else if self_chat { "Message yourself…" }
    else { "Message…" }
}

/// desktop `/https?:\/\/[^\s<>"{}|\\^`[\]]+/`
fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"https?://[^\s<>"{}|\\^`\[\]]+"#).expect("url regex"))
}

/// Does the text contain a URL (EMBED_LINKS gate + the `contains_url` hint the server enforces)?
pub fn has_url(text: &str) -> bool {
    url_re().is_match(text)
}

/// Why a text may not be sent here, or `None` (core-side mirror of the composer's gates).
pub fn text_refusal(g: &Gates, is_channel: bool, text: &str, mentions_everyone: bool) -> Option<&'static str> {
    if is_channel && !g.can_send { return Some(NO_SEND_PLACEHOLDER); }
    if is_channel && mentions_everyone && !g.can_mention_everyone { return Some(NO_EVERYONE_COPY); }
    if is_channel && !g.can_embed && has_url(text) { return Some(NO_EMBED_TOAST); }
    None
}

// ── message menu rules (messageMenuGating.ts / messageDeleteConfirm.ts) ──────────────────

/// Reply: where you can compose at all AND may post (read-only channels hide it).
pub fn can_reply(can_compose: bool, g: &Gates) -> bool { can_compose && g.can_send }
/// Quick react / More: composable chat and the reaction permission.
pub fn can_react(can_compose: bool, g: &Gates) -> bool { can_compose && g.can_react }
/// Delete: your own message, or any message with MANAGE_MESSAGES.
pub fn can_delete(can_compose: bool, is_own: bool, g: &Gates) -> bool { can_compose && (is_own || g.can_manage_messages) }

/// (title, confirm label) of the delete dialog.
pub fn delete_confirm_copy(is_own: bool) -> (&'static str, &'static str) {
    (if is_own { "Delete this message?" } else { "Delete this message as a moderator?" }, "Delete")
}

// ── rate limit (5 messages per 5 s, plus the server's retry-after) ───────────────────────

pub const RATE_MAX: usize = 5;
pub const RATE_WINDOW_MS: i64 = 5_000;

#[derive(Default)]
pub struct SendLimiter {
    stamps: VecDeque<i64>,
    /// A server 429 asked us to wait until this time (ms).
    blocked_until: i64,
}

impl SendLimiter {
    /// ms to wait before another send is allowed (0 = now). Desktop `getRateLimitDelay`.
    pub fn delay_ms(&mut self, now: i64) -> i64 {
        while self.stamps.front().is_some_and(|t| now - t >= RATE_WINDOW_MS) { self.stamps.pop_front(); }
        let window = if self.stamps.len() < RATE_MAX { 0 } else { RATE_WINDOW_MS - (now - self.stamps[0]) };
        window.max(self.blocked_until - now).max(0)
    }
    pub fn record(&mut self, now: i64) { self.stamps.push_back(now); }
    pub fn block_for(&mut self, now: i64, secs: u64) { self.blocked_until = self.blocked_until.max(now + secs as i64 * 1000); }
}

/// `Slow down — you can send again in Ns` seconds, rounded up.
pub fn cooldown_secs(delay_ms: i64) -> u32 { ((delay_ms.max(0) + 999) / 1000) as u32 }

// ── big-room @everyone confirm (composerFun.ts) ──────────────────────────────────────────

pub const EVERYONE_CONFIRM_THRESHOLD: u32 = 100;

/// `everyone` | `here` | None — which mass mention a mention list carries (everyone wins).
pub fn mass_mention_of(mentions: &[Value]) -> Option<&'static str> {
    let has = |k: &str| mentions.iter().any(|m| m.get("type").and_then(Value::as_str) == Some(k));
    if has("everyone") { Some("everyone") } else if has("here") { Some("here") } else { None }
}

pub fn is_big_room(member_count: Option<u32>) -> bool { member_count.is_some_and(|n| n > EVERYONE_CONFIRM_THRESHOLD) }

pub fn needs_everyone_confirm(mentions: &[Value], member_count: Option<u32>, is_channel: bool, can_mention: bool, is_edit: bool, confirmed: bool) -> Option<&'static str> {
    if confirmed || is_edit || !is_channel || !can_mention || !is_big_room(member_count) { return None; }
    mass_mention_of(mentions)
}

fn group_thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); }
        out.push(c);
    }
    out
}

/// (title, message, confirm label).
pub fn everyone_confirm_copy(kind: &str, member_count: u32) -> (String, String, String) {
    let n = group_thousands(member_count);
    let msg = if kind == "everyone" { format!("This will notify {n} members.") }
        else { format!("@here notifies every member who is online right now — up to {n} people.") };
    ("Mention everyone?".into(), msg, "Send to everyone".into())
}

// ── upload limits (uploadLimitCopy.ts, ChatPane filterUploadableFiles) ───────────────────

pub const FREE_UPLOAD_BYTES: u64 = 100 * 1024 * 1024;
pub const PAID_UPLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// "100 MB" / "2 GB" — whole units, binary.
pub fn format_upload_limit(bytes: u64) -> String {
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * MB;
    if bytes >= GB { format!("{} GB", (bytes as f64 / GB as f64).round() as u64) } else { format!("{} MB", (bytes as f64 / MB as f64).round() as u64) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct UploadVerdict {
    /// Indices (into the input) that may be attached.
    pub ok: Vec<usize>,
    /// The refusal copy, when anything was too big.
    pub message: Option<String>,
    /// Free tier: this is the upgrade prompt rather than a plain toast.
    pub upgrade: bool,
}

pub fn filter_uploads(files: &[(String, u64)], paid: bool) -> UploadVerdict {
    let max = if paid { PAID_UPLOAD_BYTES } else { FREE_UPLOAD_BYTES };
    let ok: Vec<usize> = files.iter().enumerate().filter(|(_, (_, sz))| *sz <= max).map(|(i, _)| i).collect();
    let big: Vec<&str> = files.iter().filter(|(_, sz)| *sz > max).map(|(n, _)| n.as_str()).collect();
    let message = match (big.len(), paid) {
        (0, _) => None,
        (1, false) => Some(format!("\"{}\" exceeds the {} free-tier upload limit.", big[0], format_upload_limit(FREE_UPLOAD_BYTES))),
        (n, false) => Some(format!("{n} files exceed the {} free-tier upload limit.", format_upload_limit(FREE_UPLOAD_BYTES))),
        (1, true) => Some(format!("File too large: \"{}\" exceeds the {} upload limit and won't be attached.", big[0], format_upload_limit(PAID_UPLOAD_BYTES))),
        (n, true) => Some(format!("{n} files too large: these files exceed the {} upload limit and won't be attached:\n{}", format_upload_limit(PAID_UPLOAD_BYTES), big.join("\n"))),
    };
    UploadVerdict { ok, message, upgrade: !paid && !big.is_empty() }
}

// ── mention autocomplete (ChatPane trigger, mentionSuggestions.ts) ───────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct MentionTrigger {
    /// UTF-16 offsets into the text (the unit Kotlin and Swift's NSString both use).
    pub start: usize,
    pub end: usize,
    /// The typed query, lowercased, trailing spaces trimmed.
    pub query: String,
}

fn utf16_len(s: &str) -> usize { s.chars().map(char::len_utf16).sum() }

/// `(?:^|(?<=[\s\n]))@([^@\n>]{0,32})$` on the text before the caret.
pub fn mention_trigger(text: &str, caret_utf16: usize) -> Option<MentionTrigger> {
    // The text before the caret, cut on a char boundary.
    let mut units = 0;
    let mut before = String::new();
    for c in text.chars() {
        if units + c.len_utf16() > caret_utf16 { break; }
        units += c.len_utf16();
        before.push(c);
    }
    let at = before.rfind('@')?;
    let prev = before[..at].chars().next_back();
    if prev.is_some_and(|c| !c.is_whitespace()) { return None; }
    let rest = &before[at + 1..];
    if utf16_len(rest) > 32 || rest.contains(['\n', '>']) { return None; }
    Some(MentionTrigger { start: utf16_len(&before[..at]), end: units, query: fold(rest).trim_end().to_owned() })
}

/// The text with the picked label inserted over the trigger range: `@label` plus one trailing
/// space (none doubled when one already follows). Returns (new text, caret in UTF-16).
pub fn mention_insert(text: &str, start: usize, end: usize, token: &str) -> (String, usize) {
    let (mut head, mut tail) = (String::new(), String::new());
    let mut units = 0;
    for c in text.chars() {
        if units < start { head.push(c) } else if units >= end { tail.push(c) }
        units += c.len_utf16();
    }
    let tail = if tail.starts_with(' ') { tail } else { format!(" {}", tail.trim_start()) };
    let caret = utf16_len(&head) + utf16_len(token) + 1;
    (format!("{head}{token}{tail}"), caret)
}

/// Desktop `foldForMatch` (NFD, strip combining marks, lowercase): one implementation, in `channel_refs`.
pub fn fold(s: &str) -> String { crate::channel_refs::fold_for_match(s) }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MentionCand {
    /// `user` | `role` | `everyone` | `here`
    pub kind: String,
    pub id: String,
    pub label: String,
    pub nickname: Option<String>,
    pub discriminator: Option<u32>,
    pub color: Option<String>,
}

fn clean_nick(n: &Option<String>) -> Option<&str> {
    n.as_deref().map(str::trim).filter(|t| !t.is_empty())
}

fn display_name(c: &MentionCand) -> &str {
    (c.kind == "user").then(|| clean_nick(&c.nickname)).flatten().unwrap_or(&c.label)
}

fn tier(c: &MentionCand, q: &str) -> i8 {
    let mut names = vec![c.label.as_str()];
    if c.kind == "user" { if let Some(n) = clean_nick(&c.nickname) { names.push(n); } }
    let mut best = -1;
    for n in names {
        let f = fold(n);
        if f.starts_with(q) { return 0; }
        if f.contains(q) { best = 1; }
    }
    best
}

/// Filter + rank: empty query keeps the order; else prefix matches before substring matches.
pub fn rank_mentions(cands: &[MentionCand], raw_query: &str, limit: usize) -> Vec<MentionCand> {
    let q = fold(raw_query).trim().to_owned();
    if q.is_empty() { return cands.iter().take(limit).cloned().collect(); }
    let mut prefix = Vec::new();
    let mut contains = Vec::new();
    for c in cands {
        match tier(c, &q) { 0 => prefix.push(c.clone()), 1 => contains.push(c.clone()), _ => {} }
    }
    prefix.extend(contains);
    prefix.truncate(limit);
    prefix
}

/// (primary, secondary) text of a user row given every visible row (desktop
/// `describeMentionUserRow`): nickname + username beside it; look-alikes get `#NNNN`.
pub fn describe_user_row(row: &MentionCand, visible: &[MentionCand]) -> (String, Option<String>) {
    let users: Vec<&MentionCand> = visible.iter().filter(|v| v.kind == "user").collect();
    let primary = display_name(row).to_owned();
    let secondary_name = |r: &MentionCand| -> String {
        match clean_nick(&r.nickname) { Some(n) if fold(n) != fold(&r.label) => r.label.clone(), _ => String::new() }
    };
    let key = |r: &MentionCand| format!("{}|{}", fold(display_name(r)), fold(&secondary_name(r)));
    let username = secondary_name(row);
    let same_key = users.iter().filter(|r| key(r) == key(row)).count();
    let same_display = users.iter().filter(|r| fold(display_name(r)) == fold(&primary)).count();
    let needs_disc = (if username.is_empty() { same_display > 1 } else { same_key > 1 }) && row.discriminator.is_some();
    let mut parts = Vec::new();
    if !username.is_empty() { parts.push(username); }
    if needs_disc { parts.push(format!("#{:04}", row.discriminator.unwrap_or(0).min(9999))); }
    (primary, if parts.is_empty() { None } else { Some(parts.join(" ")) })
}

/// The row hint under the name: `Notify all members` / `Notify online members` / `Role`.
pub fn mention_hint(c: &MentionCand) -> Option<&'static str> {
    match c.kind.as_str() { "everyone" => Some("Notify all members"), "here" => Some("Notify online members"), "role" => Some("Role"), _ => None }
}

// ── Engine glue ──────────────────────────────────────────────────────────────────────────

/// A reaction that the server refused or that could not be delivered (desktop's red chip).
#[derive(Clone, Debug, PartialEq)]
pub struct FailedReaction {
    pub conversation_id: String,
    pub message_id: String,
    pub emoji: String,
    pub add: bool,
    pub reason: String,
}

pub const REACTION_ADD_FAILED: &str = "Reaction failed to send";
pub const REACTION_REMOVE_FAILED: &str = "Couldn't remove reaction";

impl Engine {
    /// Gates for a conversation: a server channel's permission bits, else all open.
    pub fn composer_gates(&self, conversation_id: &str) -> Gates {
        match self.server_of_channel(conversation_id) {
            Some(sid) => gates(self.channel_perms(&sid, conversation_id)),
            None => Gates::OPEN,
        }
    }

    /// The server's "Message styles" setting for a channel (`on` / `no_animation` / `off`); None in a DM or group.
    pub fn channel_message_styles(&self, conversation_id: &str) -> Option<String> {
        let sid = self.server_of_channel(conversation_id)?;
        Some(self.servers().unwrap_or_default().into_iter().find(|s| s.server_id == sid).and_then(|s| s.message_styles).unwrap_or_else(|| "on".into()))
    }

    /// May this user put a card style on a message here (desktop cardStylePostingGate)? DMs and groups:
    /// always. Server channels: STYLE_MESSAGES in this channel and the server's styles not Off; strict while
    /// the permissions are unknown. UX only: the API enforces it and readers enforce it again.
    pub fn can_style_messages(&self, conversation_id: &str) -> bool {
        let Some(sid) = self.server_of_channel(conversation_id) else { return true };
        if self.channel_message_styles(conversation_id).as_deref() == Some("off") { return false; }
        let perms = self.channel_perms(&sid, conversation_id);
        perms != 0 && perms & crate::server_admin::bits::STYLE_MESSAGES != 0
    }

    /// Server nicknames by user id for a channel's server (empty for DMs / groups).
    pub fn channel_nicknames(&self, conversation_id: &str) -> HashMap<String, String> {
        let Some(sid) = self.server_of_channel(conversation_id) else { return HashMap::new() };
        self.roster_cached(&sid).map(|r| r.members.into_iter().filter_map(|m| {
            let n = m.nickname.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty())?;
            Some((m.user_id, n))
        }).collect()).unwrap_or_default()
    }

    /// Top-role colour (`#rrggbb`) by user id (the highest-position role that has a colour).
    pub fn member_role_colors(&self, server_id: &str) -> HashMap<String, String> {
        let Some(r) = self.roster_cached(server_id) else { return HashMap::new() };
        r.members.iter().filter_map(|m| {
            let best = r.roles.iter().filter(|ro| m.role_ids.contains(&ro.role_id) && ro.color.is_some()).max_by_key(|ro| ro.position)?;
            Some((m.user_id.clone(), best.color.clone()?))
        }).collect()
    }

    /// Role colours by role id.
    pub fn role_colors(&self, server_id: &str) -> HashMap<String, String> {
        self.roster_cached(server_id).map(|r| r.roles.into_iter().filter_map(|ro| Some((ro.role_id, ro.color?))).collect()).unwrap_or_default()
    }

    /// Everyone but you in the server (typing room size, big-room confirm uses the total).
    pub fn server_member_count(&self, server_id: &str) -> Option<u32> {
        self.roster_cached(server_id).map(|r| r.members.len() as u32)
    }

    /// Candidates for the composer's @ list with nicknames and discriminators filled in from the
    /// roster (the caller's own list decides WHO is offered: DM, group or channel).
    pub fn mention_candidates(&self, conversation_id: &str, offered: Vec<MentionCand>) -> Vec<MentionCand> {
        if self.server_of_channel(conversation_id).is_none() { return offered; }
        let nicks = self.channel_nicknames(conversation_id);
        let discs: HashMap<String, u32> = self.server_of_channel(conversation_id).and_then(|sid| self.roster_cached(&sid))
            .map(|r| r.members.into_iter().filter_map(|m| Some((m.user_id, m.discriminator?))).collect()).unwrap_or_default();
        offered.into_iter().map(|mut c| {
            if c.kind == "user" { c.nickname = nicks.get(&c.id).cloned(); c.discriminator = discs.get(&c.id).copied(); }
            c
        }).collect()
    }

    // ── send rate limit ──

    /// Seconds until another send is allowed (0 = now).
    pub fn send_cooldown_secs(&self) -> u32 {
        cooldown_secs(self.send_limit.lock().unwrap().delay_ms(now_ms()))
    }

    pub(crate) fn note_sent_for_rate_limit(&self) { self.send_limit.lock().unwrap().record(now_ms()); }

    /// A 429 reached us: honour its `retry-after` as the cooldown (desktop reads the header).
    pub(crate) fn note_rate_limited(&self, e: &cl_net::api::NetError) {
        if e.status() == Some(429) {
            let secs = match e { cl_net::api::NetError::Api { retry_after, .. } => retry_after.unwrap_or(3), _ => 3 };
            self.send_limit.lock().unwrap().block_for(now_ms(), secs);
        }
    }

    /// The error a send must give instead of queueing (the strip text is built by the UI).
    pub(crate) fn rate_limit_refusal(&self) -> Option<crate::SyncError> {
        let s = self.send_cooldown_secs();
        (s > 0).then(|| crate::SyncError::State(format!("Slow down — you can send again in {s}s")))
    }

    // ── entitlements ──

    /// `GET /billing/status`: paid (or trial) = `effective_status == "active"`; cached so the
    /// limit is known offline. Fails closed to free (desktop `isFreeTier`).
    pub async fn refresh_entitlements(&self) -> Result<bool> {
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, "/billing/status", None::<&()>, true).await?;
        let paid = v.get("effective_status").and_then(Value::as_str) == Some("active");
        self.with_store(|s| cl_store::repo::meta_set(s.conn(), "entitlement_paid_v1", if paid { "1" } else { "0" }))?;
        Ok(paid)
    }

    pub fn is_paid(&self) -> bool {
        self.meta("entitlement_paid_v1").ok().flatten().as_deref() == Some("1")
    }

    pub fn max_upload_bytes(&self) -> u64 { if self.is_paid() { PAID_UPLOAD_BYTES } else { FREE_UPLOAD_BYTES } }

    // ── failed reactions ──

    pub fn failed_reactions(&self, conversation_id: &str) -> Vec<FailedReaction> {
        self.failed_reactions.lock().unwrap().iter().filter(|f| f.conversation_id == conversation_id).cloned().collect()
    }

    pub(crate) fn record_failed_reaction(&self, f: FailedReaction) {
        let mut l = self.failed_reactions.lock().unwrap();
        l.retain(|x| !(x.message_id == f.message_id && x.emoji == f.emoji));
        l.push(f);
    }

    /// A queued CONTROL item was refused for good. A reaction is rolled back locally (so the
    /// pill never lies) and remembered for the red "Reaction failed to send" row with Retry.
    pub(crate) fn on_control_failed(&self, item: &cl_store::repo::OutboxItem, why: &str) {
        let Ok(v) = serde_json::from_str::<Value>(&item.content_json) else { return };
        if v.get("type").and_then(Value::as_str) != Some("reaction") { return; }
        let (Some(target), Some(emoji), Some(me)) = (v.get("target_id").and_then(Value::as_str), v.get("emoji").and_then(Value::as_str), self.user_id()) else { return };
        let add = v.get("action").and_then(Value::as_str) != Some("remove");
        let _ = self.with_store(|s| cl_store::repo::set_reaction(s.conn(), target, &me, emoji, !add));
        self.record_failed_reaction(FailedReaction { conversation_id: item.conversation_id.clone(), message_id: target.to_owned(), emoji: emoji.to_owned(), add, reason: why.to_owned() });
    }

    pub fn discard_failed_reaction(&self, message_id: &str, emoji: &str) {
        let mut l = self.failed_reactions.lock().unwrap();
        let conv = l.iter().find(|x| x.message_id == message_id && x.emoji == emoji).map(|x| x.conversation_id.clone());
        l.retain(|x| !(x.message_id == message_id && x.emoji == emoji));
        drop(l);
        if let Some(c) = conv { self.emit(crate::engine::EngineEvent::MessagesChanged(vec![c])); }
    }

    /// Retry a failed reaction: forgets the failure and sends it again.
    pub fn retry_failed_reaction(&self, message_id: &str, emoji: &str) -> Result<()> {
        let add = {
            let l = self.failed_reactions.lock().unwrap();
            l.iter().find(|x| x.message_id == message_id && x.emoji == emoji).map(|x| x.add)
        };
        let Some(add) = add else { return Ok(()) };
        self.discard_failed_reaction(message_id, emoji);
        self.react(message_id, emoji, add)
    }

    /// The text a report of this message carries (desktop `onReport` snippet).
    pub fn report_snippet(kind: &str, text: Option<&str>, filename: Option<&str>, sent_at: &str) -> String {
        match kind {
            "attachment" => format!("[Attachment: {}, sent {}]", filename.unwrap_or("file"), sent_at),
            _ => text.unwrap_or_default().to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cand(kind: &str, label: &str, nick: Option<&str>, disc: Option<u32>) -> MentionCand {
        MentionCand { kind: kind.into(), id: label.into(), label: label.into(), nickname: nick.map(Into::into), discriminator: disc, color: None }
    }

    #[test]
    fn gates_unknown_is_permissive_for_basics_only() {
        let g = gates(0);
        assert!(g.can_send && g.can_attach && g.can_react && g.can_embed);
        assert!(!g.can_mention_everyone && !g.can_manage_messages);
        let g = gates(bits::SEND_MESSAGES | bits::MANAGE_MESSAGES);
        assert!(g.can_send && g.can_manage_messages && !g.can_react && !g.can_embed && !g.can_attach);
    }

    #[test]
    fn menu_rules() {
        let ro = gates(bits::ADD_REACTIONS);
        assert!(!can_reply(true, &ro) && can_react(true, &ro));
        assert!(!can_react(false, &ro));
        let own = gates(bits::SEND_MESSAGES);
        assert!(can_delete(true, true, &own) && !can_delete(true, false, &own));
        assert!(can_delete(true, false, &gates(bits::MANAGE_MESSAGES)));
        assert!(!can_delete(false, true, &own));
        assert_eq!(delete_confirm_copy(true).0, "Delete this message?");
        assert_eq!(delete_confirm_copy(false).0, "Delete this message as a moderator?");
    }

    #[test]
    fn url_detection_matches_desktop_regex() {
        assert!(has_url("see https://example.com/x?y=1 ok"));
        assert!(has_url("http://a"));
        assert!(!has_url("https:// nothing"));
        assert!(!has_url("example.com"));
        assert!(!has_url("ftp://example.com"));
    }

    #[test]
    fn refusals_in_desktop_order() {
        let g = gates(bits::EMBED_LINKS);
        assert_eq!(text_refusal(&g, true, "hi", false), Some(NO_SEND_PLACEHOLDER));
        let g = gates(bits::SEND_MESSAGES);
        assert_eq!(text_refusal(&g, true, "@everyone", true), Some(NO_EVERYONE_COPY));
        assert_eq!(text_refusal(&g, true, "https://x.io", false), Some(NO_EMBED_TOAST));
        assert_eq!(text_refusal(&g, false, "https://x.io @everyone", true), None);
        assert_eq!(text_refusal(&gates(bits::SEND_MESSAGES | bits::EMBED_LINKS), true, "https://x.io", false), None);
    }

    #[test]
    fn placeholders() {
        assert_eq!(placeholder(false, true, true), NO_SEND_PLACEHOLDER);
        assert_eq!(placeholder(true, true, true), "Add a caption…");
        assert_eq!(placeholder(true, false, true), "Message yourself…");
        assert_eq!(placeholder(true, false, false), "Message…");
    }

    #[test]
    fn rate_limiter_is_five_per_five_seconds() {
        let mut l = SendLimiter::default();
        for i in 0..5 { assert_eq!(l.delay_ms(i * 100), 0); l.record(i * 100); }
        assert_eq!(l.delay_ms(500), 4_500); // oldest at 0 frees at 5000
        assert_eq!(cooldown_secs(4_500), 5);
        assert_eq!(l.delay_ms(5_000), 0 + 0); // 0 pruned (>= window); one slot is free
        l.block_for(5_000, 3);
        assert_eq!(l.delay_ms(5_000), 3_000);
        assert_eq!(l.delay_ms(8_000), 0);
        assert_eq!(cooldown_secs(0), 0);
        assert_eq!(cooldown_secs(1), 1);
    }

    #[test]
    fn big_room_confirm() {
        let all = [json!({"type": "everyone"})];
        let here = [json!({"type": "here"}), json!({"type": "user"})];
        assert_eq!(needs_everyone_confirm(&all, Some(101), true, true, false, false), Some("everyone"));
        assert_eq!(needs_everyone_confirm(&here, Some(500), true, true, false, false), Some("here"));
        assert_eq!(needs_everyone_confirm(&all, Some(100), true, true, false, false), None);
        assert_eq!(needs_everyone_confirm(&all, None, true, true, false, false), None);
        assert_eq!(needs_everyone_confirm(&all, Some(500), true, false, false, false), None);
        assert_eq!(needs_everyone_confirm(&all, Some(500), true, true, true, false), None);
        assert_eq!(needs_everyone_confirm(&all, Some(500), true, true, false, true), None);
        assert_eq!(needs_everyone_confirm(&all, Some(500), false, true, false, false), None);
        assert_eq!(mass_mention_of(&[json!({"type": "here"}), json!({"type": "everyone"})]), Some("everyone"));
        assert_eq!(everyone_confirm_copy("everyone", 1284).1, "This will notify 1,284 members.");
        assert_eq!(everyone_confirm_copy("here", 150).1, "@here notifies every member who is online right now — up to 150 people.");
    }

    #[test]
    fn upload_limits_copy() {
        let f = |n: &str, mb: u64| (n.to_owned(), mb * 1024 * 1024);
        let v = filter_uploads(&[f("a.bin", 200), f("b.txt", 1)], false);
        assert_eq!(v.ok, vec![1]);
        assert!(v.upgrade);
        assert_eq!(v.message.unwrap(), "\"a.bin\" exceeds the 100 MB free-tier upload limit.");
        let v = filter_uploads(&[f("a", 200), f("b", 300)], false);
        assert_eq!(v.message.unwrap(), "2 files exceed the 100 MB free-tier upload limit.");
        let v = filter_uploads(&[f("big.iso", 3 * 1024)], true);
        assert!(v.ok.is_empty() && !v.upgrade);
        assert_eq!(v.message.unwrap(), "File too large: \"big.iso\" exceeds the 2 GB upload limit and won't be attached.");
        assert_eq!(filter_uploads(&[f("ok", 100)], false).message, None);
        assert_eq!(format_upload_limit(FREE_UPLOAD_BYTES), "100 MB");
        assert_eq!(format_upload_limit(PAID_UPLOAD_BYTES), "2 GB");
    }

    #[test]
    fn trigger_is_caret_aware_and_allows_spaces() {
        let t = mention_trigger("hi @Server Adm", 14).unwrap();
        assert_eq!((t.start, t.end, t.query.as_str()), (3, 14, "server adm"));
        // caret in the middle: only the text before it counts
        let t = mention_trigger("hello @al and more", 9).unwrap();
        assert_eq!((t.start, t.end, t.query.as_str()), (6, 9, "al"));
        assert!(mention_trigger("mail@x.com", 10).is_none());
        assert!(mention_trigger("@a\nb", 4).is_none());
        assert!(mention_trigger("@a>b", 4).is_none());
        assert!(mention_trigger("@a @b", 5).unwrap().query == "b");
        assert!(mention_trigger(&format!("@{}", "x".repeat(33)), 34).is_none());
        assert!(mention_trigger(&format!("@{}", "x".repeat(32)), 33).is_some());
        assert_eq!(mention_trigger("@Al ", 4).unwrap().query, "al"); // trailing space trimmed
        // emoji before: UTF-16 offsets
        assert_eq!(mention_trigger("😀 @b", 6).unwrap().start, 3);
    }

    #[test]
    fn insert_at_caret_keeps_the_tail() {
        let (t, c) = mention_insert("hello @al and more", 6, 9, "@Alice");
        assert_eq!(t, "hello @Alice and more");
        assert_eq!(c, 13);
        let (t, _) = mention_insert("@a", 0, 2, "@Alice");
        assert_eq!(t, "@Alice ");
    }

    #[test]
    fn ranking_prefix_before_substring_and_nicknames() {
        let c = vec![cand("everyone", "everyone", None, None), cand("here", "here", None, None),
            cand("user", "bob", Some("Alice the great"), None), cand("user", "malice", None, None), cand("user", "alice", None, None)];
        let r = rank_mentions(&c, "ali", 10);
        assert_eq!(r.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(), vec!["bob", "alice", "malice"]);
        assert_eq!(rank_mentions(&c, "", 2).len(), 2);
        assert_eq!(rank_mentions(&c, "zzz", 10).len(), 0);
        let acc = vec![cand("user", "José", None, None)];
        assert_eq!(rank_mentions(&acc, "jose", 10).len(), 1);
        let many: Vec<MentionCand> = (0..15).map(|i| cand("user", &format!("u{i}"), None, None)).collect();
        assert_eq!(rank_mentions(&many, "u", 10).len(), 10);
    }

    #[test]
    fn describe_rows_disambiguates() {
        let a = cand("user", "sam", None, Some(7));
        let b = cand("user", "sam", None, Some(42));
        let vis = vec![a.clone(), b.clone()];
        assert_eq!(describe_user_row(&a, &vis), ("sam".into(), Some("#0007".into())));
        let n = cand("user", "bob", Some("Robert"), Some(1));
        assert_eq!(describe_user_row(&n, &[n.clone()]), ("Robert".into(), Some("bob".into())));
        let solo = cand("user", "solo", None, Some(1));
        assert_eq!(describe_user_row(&solo, &[solo.clone()]), ("solo".into(), None));
        assert_eq!(mention_hint(&cand("everyone", "everyone", None, None)), Some("Notify all members"));
        assert_eq!(mention_hint(&cand("here", "here", None, None)), Some("Notify online members"));
        assert_eq!(mention_hint(&cand("role", "Mods", None, None)), Some("Role"));
    }
}
