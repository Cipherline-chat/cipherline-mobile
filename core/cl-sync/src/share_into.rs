//! Share INTO Cipherline: what the system share sheet (Android `ACTION_SEND`, the iOS Share Extension) can send to, and the send itself.
//!
//! Owner 2026-11-25: the old flow listed only the first 12 (Android) / 20 (iOS) DMs and groups — never a server channel, no search.
//! Here every place this account can post to is a destination:
//! * DMs and group chats (a DM with someone who is no longer a friend is frozen: no composer there, so not offered);
//! * every TEXT channel of every server, but only where the cached permissions allow SEND_MESSAGES (and ATTACH_FILES when files are
//!   being shared) — the composer's own gates (`chat_perms::gates`), so the share sheet offers exactly what the chat would allow;
//! * "Recent" first: the places with the newest activity.
//!
//! Sending reuses the normal E2EE paths only (`queue_attachment` / `send_reply` → outbox → `transmit`): one message per file, then the
//! text as its own message (desktop order). Nothing here sees plaintext beyond what those paths already do.
//!
//! **Two processes (iOS).** The Share Extension sends from its own process on the shared database. An item it queues carries a HOLD
//! (`xproc_hold:<id>` = until-ms) written in the same transaction as the outbox row, and the app's outbox flush skips held items, so an
//! item is never transmitted by both. The extension transmits its own items (`share_transmit`, allowed in lean mode) and drops each hold
//! as the item settles; whatever it cannot finish (time, memory, offline) it releases to the app, and a hold left by a killed extension
//! simply expires.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use cl_net::api::now_ms;
use cl_store::repo;

use crate::chat_perms::{filter_uploads, gates, NO_ATTACH_COPY, NO_SEND_PLACEHOLDER};
use crate::engine::Engine;
use crate::servers::{channel_list_order, is_call_channel};
use crate::{Result, SyncError};

/// At most this many destinations per share (owner brief).
pub const MAX_DESTINATIONS: usize = 5;
/// How many places the "Recent" section shows.
pub const RECENT_COUNT: usize = 6;
/// `meta` key prefix of a cross-process send hold (value: until, ms since the epoch).
pub const HOLD_PREFIX: &str = "xproc_hold:";
/// A hold left behind by an extension that was killed mid-send is void after this; the app then sends the item.
pub const HOLD_TTL_MS: i64 = 15 * 60_000;

/// A DM or group as the share sheet needs it (the platform's list row already resolved the name).
#[derive(Clone, Debug, PartialEq)]
pub struct ChatIn {
    pub id: String,
    /// `dm` | `group`
    pub kind: String,
    pub title: String,
    pub other_user_id: Option<String>,
    pub is_self: bool,
    pub activity_ms: i64,
    /// A DM with someone who is no longer a friend (no composer there).
    pub frozen: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChannelIn {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub can_send: bool,
    pub can_attach: bool,
    /// EMBED_LINKS: a shared link (Chrome's share) can only go where links may be posted.
    pub can_embed: bool,
    pub activity_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerIn {
    pub server_id: String,
    pub name: String,
    /// The server icon's attachment id (the platforms draw it as everywhere else).
    pub icon_attachment: Option<String>,
    /// In the server's own list order.
    pub channels: Vec<ChannelIn>,
}

/// One destination.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareTarget {
    /// The conversation id (DM / group) or the channel id.
    pub id: String,
    /// `dm` | `group` | `self` | `channel`
    pub kind: String,
    /// The chat's name, or the channel's name WITHOUT the `#`.
    pub title: String,
    pub server_id: Option<String>,
    pub server_name: Option<String>,
    pub other_user_id: Option<String>,
    /// A channel's server icon (attachment id).
    pub server_icon: Option<String>,
    /// Newest activity (ms), 0 = none known.
    pub activity_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShareServer {
    pub server_id: String,
    pub name: String,
    pub icon_attachment: Option<String>,
    pub channels: Vec<ShareTarget>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShareTargets {
    /// Empty while searching.
    pub recent: Vec<ShareTarget>,
    pub chats: Vec<ShareTarget>,
    pub servers: Vec<ShareServer>,
}

fn chat_target(c: &ChatIn) -> ShareTarget {
    ShareTarget {
        id: c.id.clone(),
        kind: if c.is_self { "self".into() } else { c.kind.clone() },
        title: c.title.clone(),
        server_id: None,
        server_name: None,
        other_user_id: c.other_user_id.clone(),
        server_icon: None,
        activity_ms: c.activity_ms,
    }
}

/// What the share carries, for the channel permission check.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShareNeeds {
    pub files: bool,
    /// The shared text contains a URL (the server refuses it without EMBED_LINKS).
    pub link: bool,
}

/// May this channel take the share? A text channel with SEND_MESSAGES, plus ATTACH_FILES when files ride along and EMBED_LINKS when
/// a link does.
pub fn channel_eligible(c: &ChannelIn, needs: ShareNeeds) -> bool {
    c.kind == "text" && !is_call_channel(&c.kind) && c.can_send && (!needs.files || c.can_attach) && (!needs.link || c.can_embed)
}

/// The search words: lowercased, split on whitespace, a leading `#` / `@` dropped (people type `#general`).
pub fn query_words(query: &str) -> Vec<String> {
    query.split_whitespace().map(|w| w.trim_start_matches(['#', '@']).to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// 0 = the title starts with the first word, 1 = a word of the title does, 2 = it only contains it; None = no match (every word must
/// appear in the title or, for a channel, its server's name).
pub fn match_rank(title: &str, extra: Option<&str>, words: &[String]) -> Option<u8> {
    if words.is_empty() { return Some(2); }
    let t = title.to_lowercase();
    let hay = match extra { Some(x) => format!("{t} {}", x.to_lowercase()), None => t.clone() };
    if !words.iter().all(|w| hay.contains(w.as_str())) { return None; }
    let first = &words[0];
    if t.starts_with(first.as_str()) { return Some(0); }
    if t.split(|c: char| !c.is_alphanumeric()).any(|p| p.starts_with(first.as_str())) { return Some(1); }
    Some(2)
}

/// Build the share sheet's lists. Pure: the engine gathers the inputs ([`Engine::share_inputs`]).
pub fn build_targets(chats: &[ChatIn], servers: &[ServerIn], needs: ShareNeeds, query: &str) -> ShareTargets {
    let words = query_words(query);
    let chat_list: Vec<&ChatIn> = chats.iter().filter(|c| !c.frozen).collect();
    let mut out = ShareTargets::default();
    if words.is_empty() {
        let mut chats_sorted: Vec<ShareTarget> = chat_list.iter().map(|c| chat_target(c)).collect();
        chats_sorted.sort_by(|a, b| b.activity_ms.cmp(&a.activity_ms).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())));
        let mut all_recent: Vec<ShareTarget> = chats_sorted.iter().filter(|t| t.activity_ms > 0).cloned().collect();
        for s in servers {
            let channels: Vec<ShareTarget> = s.channels.iter().filter(|c| channel_eligible(c, needs)).map(|c| channel_target(s, c)).collect();
            all_recent.extend(channels.iter().filter(|t| t.activity_ms > 0).cloned());
            if !channels.is_empty() { out.servers.push(ShareServer { server_id: s.server_id.clone(), name: s.name.clone(), icon_attachment: s.icon_attachment.clone(), channels }); }
        }
        all_recent.sort_by(|a, b| b.activity_ms.cmp(&a.activity_ms));
        all_recent.truncate(RECENT_COUNT);
        out.recent = all_recent;
        out.chats = chats_sorted;
        return out;
    }
    let mut ranked: Vec<(u8, ShareTarget)> = chat_list.iter().filter_map(|c| match_rank(&c.title, None, &words).map(|r| (r, chat_target(c)))).collect();
    ranked.sort_by(|(ra, a), (rb, b)| ra.cmp(rb).then(b.activity_ms.cmp(&a.activity_ms)).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())));
    out.chats = ranked.into_iter().map(|(_, t)| t).collect();
    for s in servers {
        // The server's own name matching every word brings all of its channels.
        let server_hit = match_rank(&s.name, None, &words).is_some();
        let channels: Vec<ShareTarget> = s.channels.iter()
            .filter(|c| channel_eligible(c, needs))
            .filter(|c| server_hit || match_rank(&c.name, Some(&s.name), &words).is_some())
            .map(|c| channel_target(s, c)).collect();
        if !channels.is_empty() { out.servers.push(ShareServer { server_id: s.server_id.clone(), name: s.name.clone(), icon_attachment: s.icon_attachment.clone(), channels }); }
    }
    out
}

fn channel_target(s: &ServerIn, c: &ChannelIn) -> ShareTarget {
    ShareTarget {
        id: c.id.clone(),
        kind: "channel".into(),
        title: c.name.clone(),
        server_id: Some(s.server_id.clone()),
        server_name: Some(s.name.clone()),
        other_user_id: None,
        server_icon: s.icon_attachment.clone(),
        activity_ms: c.activity_ms,
    }
}

/// Every destination once (recent, chats, channels), for a lookup by id.
pub fn flatten(t: &ShareTargets) -> Vec<ShareTarget> {
    let mut seen = HashSet::new();
    t.recent.iter().chain(t.chats.iter()).chain(t.servers.iter().flat_map(|s| s.channels.iter()))
        .filter(|x| seen.insert(x.id.clone())).cloned().collect()
}

/// A file to share. The engine never touches `path` itself beyond linking / copying it once per destination: the caller deletes its
/// own copy after [`Engine::share_queue`] returns.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareFile {
    pub path: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

/// What one destination got: the queued message ids (in send order) and, if part of it was refused, why.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareQueued {
    pub target_id: String,
    pub message_ids: Vec<String>,
    pub error: Option<String>,
}

/// One message's state for the share sheet: `pending` | `retrying` | `sent` | `failed` (with the reason).
#[derive(Clone, Debug, PartialEq)]
pub struct ShareStatus {
    pub id: String,
    pub status: String,
    pub reason: Option<String>,
}

/// Validation shared by both platforms before anything is queued.
pub fn check_request(targets: &[String], files: &[ShareFile], text: Option<&str>, paid: bool) -> Result<()> {
    if targets.is_empty() { return Err(SyncError::State("Pick at least one chat.".into())); }
    if targets.len() > MAX_DESTINATIONS { return Err(SyncError::State(format!("You can share to up to {MAX_DESTINATIONS} chats at once."))); }
    if files.is_empty() && text.is_none_or(|t| t.trim().is_empty()) { return Err(SyncError::State("There's nothing to share.".into())); }
    let v = filter_uploads(&files.iter().map(|f| (f.name.clone(), f.size)).collect::<Vec<_>>(), paid);
    if let Some(m) = v.message { return Err(SyncError::State(m)); }
    Ok(())
}

/// A destination's own copy of a shared file (the outbox deletes each copy after its upload): a hard link when the file system allows
/// it, a copy otherwise.
fn link_or_copy(src: &Path, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).take(80).collect();
    let dst = dir.join(format!("{}-{}", cl_crypto::channel::random_uuid(), safe));
    if std::fs::hard_link(src, &dst).is_err() { std::fs::copy(src, &dst)?; }
    Ok(dst)
}

/// Clears the queue-time hold when dropped (also on an early return).
struct HoldGuard<'a>(&'a Engine);
impl Drop for HoldGuard<'_> {
    fn drop(&mut self) { *self.0.xproc.share_hold.lock().unwrap_or_else(|p| p.into_inner()) = None; }
}

impl Engine {
    /// The hold `send_content` stamps on what it queues right now (the share extension's own sends), if any.
    pub(crate) fn share_hold_until(&self) -> Option<i64> { *self.xproc.share_hold.lock().unwrap_or_else(|p| p.into_inner()) }

    /// The live holds (id → until) another process put on outbox items.
    pub(crate) fn live_holds(&self) -> HashMap<String, i64> {
        let now = now_ms();
        self.with_read(|s| repo::meta_map_with_prefix(s.conn(), HOLD_PREFIX)).unwrap_or_default().into_iter()
            .filter_map(|(k, v)| Some((k.strip_prefix(HOLD_PREFIX)?.to_owned(), v.parse::<i64>().ok()?)))
            .filter(|(_, until)| *until > now).collect()
    }

    /// Drop the holds of these items: whatever is still in the outbox is the app's to send now.
    pub fn share_release(&self, ids: &[String]) {
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            for id in ids { repo::meta_delete(s.conn(), &format!("{HOLD_PREFIX}{id}"))?; }
            Ok(())
        });
    }

    /// The server inputs: every cached server with its channels in list order, its permission gates and newest activity.
    pub fn share_server_inputs(&self) -> Vec<ServerIn> {
        let servers = self.servers().unwrap_or_default();
        let layouts: Vec<_> = servers.iter().map(|s| (s, self.server_layout(&s.server_id))).collect();
        let ids: Vec<String> = layouts.iter().filter_map(|(_, l)| l.as_ref()).flat_map(|l| l.channels.iter().map(|c| c.channel_id.clone())).collect();
        let activity = self.last_activity_ms(&ids);
        layouts.into_iter().map(|(s, l)| {
            let channels = l.map(|l| {
                let o = channel_list_order(&l);
                o.loose.iter().chain(o.categories.iter().flat_map(|(_, v)| v.iter())).map(|&i| {
                    let c = &l.channels[i];
                    let g = gates(c.my_permissions.parse::<u64>().unwrap_or(0));
                    ChannelIn { id: c.channel_id.clone(), name: c.name.clone(), kind: c.kind.clone(), can_send: g.can_send, can_attach: g.can_attach, can_embed: g.can_embed, activity_ms: activity.get(&c.channel_id).copied().unwrap_or(0) }
                }).collect()
            }).unwrap_or_default();
            ServerIn { server_id: s.server_id.clone(), name: s.name.clone(), icon_attachment: s.icon_attachment.clone(), channels }
        }).collect()
    }

    /// Newest message time (ms) per conversation / channel id, in one statement.
    pub fn last_activity_ms(&self, ids: &[String]) -> HashMap<String, i64> {
        if ids.is_empty() { return HashMap::new(); }
        self.with_read(|s| -> cl_store::Result<HashMap<String, i64>> {
            let c = s.conn();
            let marks = vec!["?"; ids.len()].join(",");
            let mut st = c.prepare(&format!("SELECT conversation_id, MAX(order_at) FROM messages WHERE conversation_id IN ({marks}) AND deleted = 0 GROUP BY conversation_id"))?;
            let rows = st.query_map(cl_store::rusqlite::params_from_iter(ids.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
            let mut out = HashMap::new();
            for r in rows.flatten() {
                if let Some(ms) = r.1.as_deref().and_then(cl_crypto::time::parse_iso_ms) { out.insert(r.0, ms); }
            }
            Ok(out)
        }).unwrap_or_default()
    }

    /// The DMs whose other person is no longer a friend (one friends read for the whole list).
    pub fn frozen_dm_ids(&self) -> HashSet<String> {
        let me = self.user_id().unwrap_or_default();
        let Some(f) = self.friends() else { return HashSet::new() };
        let friends: HashSet<String> = f.accepted.into_iter().map(|p| p.user_id).collect();
        self.with_read(|s| repo::conversations(s.conn())).unwrap_or_default().into_iter()
            .filter(|c| c.kind == "dm")
            .filter(|c| c.other_user_id.as_deref().is_some_and(|o| o != me && !friends.contains(o)))
            .map(|c| c.id).collect()
    }

    /// Why this destination cannot take the share, or None. `known` = the share sheet's own list (same inputs).
    fn share_refusal(&self, target: &str, needs: ShareNeeds, known: &[ShareTarget]) -> Option<String> {
        if known.iter().any(|t| t.id == target) { return None; }
        if let Some(sid) = self.server_of_channel(target) {
            let g = gates(self.channel_perms(&sid, target));
            if !g.can_send { return Some(NO_SEND_PLACEHOLDER.to_owned() + "."); }
            if needs.files && !g.can_attach { return Some(NO_ATTACH_COPY.to_owned()); }
            if needs.link && !g.can_embed { return Some(crate::chat_perms::NO_EMBED_STRIP.to_owned()); }
        }
        if self.frozen_dm_ids().contains(target) { return Some("You can only message friends. This chat is read-only.".into()); }
        Some("That chat isn't available any more.".into())
    }

    /// Queue the share for each destination: one message per file, then the text (desktop order). `known` = the destinations the sheet
    /// offered (the share sheet's list, see `share_targets`); a target outside it is refused with the reason. `staging_dir` receives each
    /// destination's own copy of every file. `hold` = this is the iOS Share Extension: every queued item is held for this process.
    pub fn share_queue(&self, targets: &[String], files: &[ShareFile], text: Option<&str>, known: &[ShareTarget], staging_dir: &Path, hold: bool) -> Result<Vec<ShareQueued>> {
        let mut uniq: Vec<String> = Vec::new();
        for t in targets { if !uniq.contains(t) { uniq.push(t.clone()); } }
        let text = text.map(str::trim).filter(|t| !t.is_empty());
        check_request(&uniq, files, text, self.is_paid())?;
        for f in files {
            if !Path::new(&f.path).is_file() { return Err(SyncError::State(format!("\"{}\" is no longer on this device.", f.name))); }
        }
        // photo-orient: clean each shared picture / video ONCE, in place (the files are app-private copies): EXIF rotation baked in, GPS and other metadata gone.
        // FAIL CLOSED (security audit A9): the kind is read from the content; a picture / video that cannot be cleaned, or a format only the platform can re-encode
        // (HEIC / TIFF / RAW... the app / extension converts those to JPEG before this call), stops the whole share with a clear message. The original never goes out.
        for f in files {
            match crate::photo_prep::prepare_photo(&f.path, &f.mime) {
                Ok(crate::photo_prep::Prep::NeedsTranscode) => return Err(SyncError::State(format!("Couldn’t remove the location from \"{}\", so it wasn’t sent.", f.name))),
                Ok(_) => {}
                Err(_) => return Err(SyncError::State(format!("Couldn’t remove the location from \"{}\", so it wasn’t sent.", f.name))),
            }
        }
        let _guard = HoldGuard(self);
        if hold { *self.xproc.share_hold.lock().unwrap_or_else(|p| p.into_inner()) = Some(now_ms() + HOLD_TTL_MS); }
        let mut out = Vec::new();
        for target in &uniq {
            let mut q = ShareQueued { target_id: target.clone(), message_ids: Vec::new(), error: None };
            let needs = ShareNeeds { files: !files.is_empty(), link: text.is_some_and(crate::chat_perms::has_url) };
            if let Some(why) = self.share_refusal(target, needs, known) { q.error = Some(why); out.push(q); continue; }
            for f in files {
                let copy = match link_or_copy(Path::new(&f.path), staging_dir, &f.name) {
                    Ok(p) => p,
                    Err(_) => { q.error = Some(format!("Couldn't attach {}.", f.name)); break; }
                };
                match self.queue_attachment(target, &copy.to_string_lossy(), &f.name, &f.mime) {
                    Ok(id) => q.message_ids.push(id),
                    Err(e) => { let _ = std::fs::remove_file(&copy); q.error = Some(e.to_string()); break; }
                }
            }
            if q.error.is_none() {
                if let Some(t) = text {
                    match self.send_reply(target, t, None) {
                        Ok(id) => q.message_ids.push(id),
                        Err(e) => q.error = Some(e.to_string()),
                    }
                }
            }
            out.push(q);
        }
        Ok(out)
    }

    /// The share sheet's view of its messages.
    pub fn share_status(&self, ids: &[String]) -> Vec<ShareStatus> {
        let attempts: HashMap<String, i64> = self.with_read(|s| -> cl_store::Result<HashMap<String, i64>> {
            if ids.is_empty() { return Ok(HashMap::new()); }
            let marks = vec!["?"; ids.len()].join(",");
            let mut st = s.conn().prepare(&format!("SELECT id, attempts FROM outbox WHERE id IN ({marks})"))?;
            let rows = st.query_map(cl_store::rusqlite::params_from_iter(ids.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            Ok(rows.flatten().collect())
        }).unwrap_or_default();
        ids.iter().map(|id| {
            let st = self.message_status(id).unwrap_or_else(|| "failed".into());
            let status = match st.as_str() {
                "pending" if attempts.get(id).copied().unwrap_or(0) > 0 => "retrying".to_owned(),
                "pending" => "pending".to_owned(),
                "sent" | "received" => "sent".to_owned(),
                _ => "failed".to_owned(),
            };
            let reason = (status == "failed").then(|| self.send_failure_reason(id).unwrap_or_else(|| crate::send::NOT_DELIVERED.to_owned()));
            ShareStatus { id: id.clone(), status, reason }
        }).collect()
    }

    /// Retry failed share messages (back into the outbox, due now); `hold` as in [`Self::share_queue`].
    pub fn share_retry(&self, ids: &[String], hold: bool) -> Result<()> {
        let _guard = HoldGuard(self);
        if hold {
            let until = now_ms() + HOLD_TTL_MS;
            self.with_store(|s| -> cl_store::Result<()> {
                for id in ids { repo::meta_set(s.conn(), &format!("{HOLD_PREFIX}{id}"), &until.to_string())?; }
                Ok(())
            })?;
        }
        for id in ids { self.retry_message(id)?; }
        Ok(())
    }

    /// iOS Share Extension: transmit THESE outbox items from this process (lean mode included), in order, until `budget_ms` runs out.
    /// Each settles exactly like the app's flush would (sent / failed with the reason / back off). Whatever is not settled when this
    /// returns is released to the app (its hold dropped). Returns the statuses.
    pub async fn share_transmit(&self, ids: &[String], budget_ms: u64) -> Vec<ShareStatus> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(budget_ms);
        // A conversation whose earlier item backed off: its later items wait for the app (no overtaking).
        let mut held_convs: HashSet<String> = HashSet::new();
        for id in ids {
            if std::time::Instant::now() >= deadline { break; }
            let item = self.with_read(|s| repo::outbox_item(s.conn(), id)).ok().flatten();
            let Some(item) = item else { continue };
            if held_convs.contains(&item.conversation_id) { continue; }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let outcome = match tokio::time::timeout(left, self.transmit(&item)).await {
                Ok(o) => o,
                Err(_) => break,
            };
            if matches!(outcome, crate::send::Outcome::Retry(_)) { held_convs.insert(item.conversation_id.clone()); }
            self.settle_outbox_item(&item, &outcome, false);
            self.share_release(std::slice::from_ref(id));
        }
        self.share_release(ids);
        self.share_status(ids)
    }

    /// Is this engine in the middle of a share-extension queue (tests)?
    #[cfg(test)]
    pub(crate) fn share_holding(&self) -> bool { self.share_hold_until().is_some() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, kind: &str, title: &str, at: i64) -> ChatIn {
        ChatIn { id: id.into(), kind: kind.into(), title: title.into(), other_user_id: None, is_self: false, activity_ms: at, frozen: false }
    }
    fn chan(id: &str, name: &str, send: bool, attach: bool, at: i64) -> ChannelIn {
        ChannelIn { id: id.into(), name: name.into(), kind: "text".into(), can_send: send, can_attach: attach, can_embed: true, activity_ms: at }
    }
    const FILES: ShareNeeds = ShareNeeds { files: true, link: false };
    const TEXT: ShareNeeds = ShareNeeds { files: false, link: false };
    fn srv(id: &str, name: &str, channels: Vec<ChannelIn>) -> ServerIn { ServerIn { server_id: id.into(), name: name.into(), icon_attachment: None, channels } }

    fn ids(v: &[ShareTarget]) -> Vec<&str> { v.iter().map(|t| t.id.as_str()).collect() }

    #[test]
    fn every_chat_and_every_postable_channel_is_offered_not_just_the_first_few() {
        // The old pickers cut the list at 12 (Android) / 20 (iOS) and never listed a channel.
        let chats: Vec<ChatIn> = (0..40).map(|i| chat(&format!("c{i}"), if i % 3 == 0 { "group" } else { "dm" }, &format!("Chat {i}"), 1_000 + i)).collect();
        let servers = vec![srv("s1", "Gamers", vec![chan("g1", "general", true, true, 0), chan("g2", "memes", true, true, 5_000)])];
        let t = build_targets(&chats, &servers, FILES, "");
        assert_eq!(t.chats.len(), 40);
        assert_eq!(t.servers.len(), 1);
        assert_eq!(ids(&t.servers[0].channels), vec!["g1", "g2"], "server list order is kept");
        assert_eq!(t.servers[0].channels[0].server_name.as_deref(), Some("Gamers"));
    }

    #[test]
    fn recent_mixes_chats_and_channels_by_activity_and_skips_never_used_places() {
        let chats = vec![chat("a", "dm", "Ada", 10), chat("b", "dm", "Bo", 30), chat("z", "dm", "Zed", 0)];
        let servers = vec![srv("s", "S", vec![chan("ch", "general", true, true, 20)])];
        let t = build_targets(&chats, &servers, TEXT, "");
        assert_eq!(ids(&t.recent), vec!["b", "ch", "a"]);
        assert_eq!(ids(&t.chats), vec!["b", "a", "z"], "all chats, newest first");
    }

    #[test]
    fn recent_is_capped() {
        let chats: Vec<ChatIn> = (0..20).map(|i| chat(&format!("c{i}"), "dm", "x", 100 + i)).collect();
        assert_eq!(build_targets(&chats, &[], TEXT, "").recent.len(), RECENT_COUNT);
    }

    #[test]
    fn channels_need_send_and_attach_only_when_files_ride_along() {
        let servers = vec![srv("s", "S", vec![
            chan("ok", "ok", true, true, 0),
            chan("noattach", "noattach", true, false, 0),
            chan("readonly", "readonly", false, false, 0),
            ChannelIn { kind: "voice".into(), ..chan("voice", "voice", true, true, 0) },
            ChannelIn { kind: "huddle".into(), ..chan("huddle", "huddle", true, true, 0) },
        ])];
        let files = build_targets(&[], &servers, FILES, "");
        assert_eq!(ids(&files.servers[0].channels), vec!["ok"]);
        let text = build_targets(&[], &servers, TEXT, "");
        assert_eq!(ids(&text.servers[0].channels), vec!["ok", "noattach"], "a link / text needs only SEND_MESSAGES");
    }

    #[test]
    fn a_shared_link_needs_embed_links() {
        let mut nolinks = chan("nl", "no-links", true, true, 0);
        nolinks.can_embed = false;
        let servers = vec![srv("s", "S", vec![chan("ok", "ok", true, true, 0), nolinks])];
        let link = build_targets(&[], &servers, ShareNeeds { files: false, link: true }, "");
        assert_eq!(ids(&link.servers[0].channels), vec!["ok"]);
        assert_eq!(build_targets(&[], &servers, TEXT, "").servers[0].channels.len(), 2);
    }

    #[test]
    fn a_server_with_nowhere_to_post_is_left_out() {
        let servers = vec![srv("s", "S", vec![chan("ro", "rules", false, false, 0)])];
        assert!(build_targets(&[], &servers, TEXT, "").servers.is_empty());
    }

    #[test]
    fn frozen_dms_are_not_offered() {
        let mut f = chat("f", "dm", "Former friend", 50);
        f.frozen = true;
        let t = build_targets(&[f, chat("g", "group", "Group", 1)], &[], TEXT, "");
        assert_eq!(ids(&t.chats), vec!["g"]);
        assert_eq!(ids(&t.recent), vec!["g"]);
    }

    #[test]
    fn the_notes_to_self_chat_is_kind_self() {
        let mut me = chat("me", "dm", "Sam (You)", 5);
        me.is_self = true;
        assert_eq!(build_targets(&[me], &[], TEXT, "").chats[0].kind, "self");
    }

    #[test]
    fn search_matches_names_channels_and_server_names() {
        let chats = vec![chat("a", "dm", "Alice Wong", 1), chat("b", "dm", "Bob", 2), chat("w", "group", "Weekend plans", 3)];
        let servers = vec![
            srv("s1", "Book Club", vec![chan("g", "general", true, true, 0), chan("r", "reading-list", true, true, 0)]),
            srv("s2", "Gamers", vec![chan("g2", "general", true, true, 0)]),
        ];
        let t = build_targets(&chats, &servers, TEXT, "wo");
        assert_eq!(ids(&t.chats), vec!["a"], "a word of the name");
        assert!(t.recent.is_empty(), "no Recent while searching");
        let t = build_targets(&chats, &servers, TEXT, "#general");
        assert!(t.chats.is_empty());
        assert_eq!(t.servers.iter().map(|s| s.channels.len()).sum::<usize>(), 2, "the leading # is ignored; both servers' #general");
        let t = build_targets(&chats, &servers, TEXT, "book");
        assert_eq!(ids(&t.servers[0].channels), vec!["g", "r"], "a server name brings all its channels");
        let t = build_targets(&chats, &servers, TEXT, "gamers general");
        assert_eq!(t.servers.len(), 1);
        assert_eq!(t.servers[0].server_id, "s2", "words can span the server and channel name");
        assert!(build_targets(&chats, &servers, TEXT, "zzz").servers.is_empty());
    }

    #[test]
    fn search_ranks_prefix_then_word_then_substring() {
        let chats = vec![chat("sub", "dm", "Mandy", 99), chat("word", "dm", "Big Andy", 1), chat("pre", "dm", "Andrea", 0)];
        let t = build_targets(&chats, &[], TEXT, "and");
        assert_eq!(ids(&t.chats), vec!["pre", "word", "sub"]);
        assert_eq!(match_rank("x", None, &[]), Some(2));
        assert_eq!(query_words("  #Gen  @al "), vec!["gen", "al"]);
    }

    #[test]
    fn requests_are_checked_before_anything_is_queued() {
        let f = |n: &str, size: u64| ShareFile { path: "/x".into(), name: n.into(), mime: "image/jpeg".into(), size };
        assert!(check_request(&[], &[f("a", 1)], None, false).is_err());
        let six: Vec<String> = (0..6).map(|i| i.to_string()).collect();
        assert!(check_request(&six, &[f("a", 1)], None, false).unwrap_err().to_string().contains("up to 5"));
        assert!(check_request(&["t".into()], &[], Some("   "), false).is_err(), "nothing to share");
        assert!(check_request(&["t".into()], &[], Some("hi"), false).is_ok());
        let big = crate::chat_perms::FREE_UPLOAD_BYTES + 1;
        let e = check_request(&["t".into()], &[f("movie.mov", big)], None, false).unwrap_err().to_string();
        assert!(e.contains("movie.mov") && e.contains("free-tier"), "{e}");
        assert!(check_request(&["t".into()], &[f("movie.mov", big)], None, true).is_ok(), "paid limit is higher");
    }

    #[test]
    fn flatten_dedupes_recent_and_list_rows() {
        let chats = vec![chat("a", "dm", "A", 5)];
        let servers = vec![srv("s", "S", vec![chan("c", "c", true, true, 9)])];
        let t = build_targets(&chats, &servers, TEXT, "");
        assert_eq!(ids(&flatten(&t)), vec!["c", "a"]);
    }
}
