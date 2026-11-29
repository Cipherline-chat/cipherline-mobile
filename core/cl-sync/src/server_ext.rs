//! Server channels, round 2 (docs/handoff/servers-complete.md): the channel read cursor and
//! unread / mention badges, older-history paging, the member + role roster (mentions), channel
//! mention notifications, server pins and saves, notification levels, invites.
//!
//! Desktop is the source of truth: `utils/unreadBadges.ts` (badges), `utils/channelReadSync.ts`
//! (cursor), `utils/notificationDecision.ts` + `mentionTokens.ts` (what pings), `pins.controller`
//! (pins / saves). Kept in its own file, away from `servers.rs` / `channels.rs`, so it merges
//! cleanly with the calls work.
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use cl_store::repo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::servers::Channel;
use crate::{Result, SyncError};

// ── pure rules ─────────────────────────────────────────────────────────────────────────

/// Desktop `NotifMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifMode {
    All,
    Mentions,
    None,
}

impl NotifMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "all" => Some(Self::All),
            "mentions" => Some(Self::Mentions),
            "none" => Some(Self::None),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Mentions => "mentions",
            Self::None => "none",
        }
    }
}

/// Desktop `resolveBadge`: what a badge draws (count, quiet?) — `None` = nothing.
/// A mention shows the MENTION count and stands in for the unread badge (mentions are a subset
/// of unread, never added to it); muted hides plain unread but never a mention; @mentions-only
/// makes the unread badge quiet rather than absent.
pub fn resolve_badge(unread: u32, mentions: u32, mode: NotifMode) -> Option<(u32, bool)> {
    if mentions > 0 {
        return Some((mentions, false));
    }
    if mode == NotifMode::None {
        return None;
    }
    (unread > 0).then_some((unread, mode == NotifMode::Mentions))
}

/// What the badge said when a channel was opened: `(count, at_ms, level, unread fetch had failed)`.
type OpenBaseline = (u32, i64, &'static str, bool);
fn open_baselines() -> &'static Mutex<HashMap<String, OpenBaseline>> { static B: OnceLock<Mutex<HashMap<String, OpenBaseline>>> = OnceLock::new(); B.get_or_init(Default::default) }

/// Per server: did the LAST read of `GET /servers/:id/unread` fail (so the counts held are older than they look)?
fn unread_fetch_failed() -> &'static Mutex<HashMap<String, bool>> { static F: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new(); F.get_or_init(Default::default) }
pub(crate) fn note_unread_fetch(key: &str, ok: bool) { unread_fetch_failed().lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_owned(), !ok); }
fn last_unread_fetch_failed(key: &str) -> bool { unread_fetch_failed().lock().unwrap_or_else(|e| e.into_inner()).get(key).copied().unwrap_or(false) }

/// The diagnostics line for an open that revealed `revealed` messages when the badge said `said`, or `None` when that is no gap:
/// a level of "none" (muted by the person, a timed / category / server mute, or the level set to nothing) draws NO plain-unread badge by
/// design (`resolve_badge`; desktop `resolveBadge`) and the live path never counts it, so "said 0" is the expected state there.
fn unread_gap_line(revealed: u32, said: u32, level: &str, fetch_failed: bool) -> Option<String> {
    if level == NotifMode::None.as_str() || revealed <= said { return None; }
    let fetch = if fetch_failed { "the last unread fetch failed" } else { "the last unread fetch was ok" };
    Some(format!("opening a channel revealed {revealed} new message(s) from others but its badge said {said} (level {level}, {fetch}): the unread state was behind"))
}

impl Engine {
    /// A newest-page read of a channel that was just opened found `revealed` messages from others this device had not stored.
    /// When that is more than the badge said at the moment of opening AND the badge was supposed to show them, the unread state was
    /// behind: leave a diagnostics line (counts and the level only, no ids) so the next occurrence is provable from a report.
    /// Returns the line (tests).
    pub(crate) fn note_open_reveal(&self, channel_id: &str, revealed: u32) -> Option<String> {
        let (said, at, level, failed) = open_baselines().lock().unwrap_or_else(|e| e.into_inner()).remove(&self.stamp_key(channel_id))?;
        if cl_net::api::now_ms() - at > 60_000 { return None; }
        let line = unread_gap_line(revealed, said, level, failed)?;
        crate::diagnostics::record_delivery("unread_gap", &line);
        Some(line)
    }
}

/// A placeholder row that is withheld BY DESIGN (the member may not read this history), not a message waiting for its key.
fn withheld_history(m: &repo::Message) -> bool {
    m.placeholder && m.content_json.contains("\"history_restricted\"")
}

/// Desktop `channelTextMentionsViewer` on decrypted text: a `<@u:ME:…>` token, `@everyone` /
/// `@here` (in the text, or the row's `mentions_everyone` flag), or a `<@r:ROLE:…>` token for a
/// role the viewer holds in that server.
pub fn text_mentions_viewer(text: &str, me: &str, mentions_everyone: bool, my_roles: &HashSet<String>) -> bool {
    if me.is_empty() {
        return false;
    }
    if mentions_everyone || crate::text::mentions_me(text, me) {
        return true;
    }
    crate::text::segments(text, Some(me)).iter().any(|s| matches!(s, crate::text::Segment::RoleMention { id, .. } if my_roles.contains(id)))
}

/// Desktop `extractMentionsFromText`: the `mentions` array carried inside a channel message's
/// content (deduplicated, in order of first appearance).
pub fn extract_mentions(text: &str) -> Vec<Value> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for seg in crate::text::segments(text, None) {
        let (key, v) = match seg {
            crate::text::Segment::UserMention { id: Some(id), .. } => (format!("u:{id}"), json!({ "type": "user", "id": id })),
            crate::text::Segment::UserMention { id: None, label, .. } => (label.clone(), json!({ "type": label })),
            crate::text::Segment::RoleMention { id, .. } => (format!("r:{id}"), json!({ "type": "role", "id": id })),
            _ => continue,
        };
        if seen.insert(key) {
            out.push(v);
        }
    }
    out
}

/// Does the content's `mentions` array (or text) include @everyone / @here?
pub fn mentions_everyone(mentions: &[Value]) -> bool {
    mentions.iter().any(|m| matches!(m.get("type").and_then(Value::as_str), Some("everyone" | "here")))
}

/// Desktop `resolveNotification`, channel side, for a message from someone else.
#[derive(Debug, PartialEq, Eq)]
pub struct Decision {
    pub is_mention: bool,
    pub counts_mention: bool,
    pub counts_unread: bool,
    /// Notify (banner + sound): the level allows it, or it is a mention.
    pub alerts: bool,
}

pub fn decide(is_mention: bool, mode: NotifMode, seen: bool) -> Decision {
    Decision {
        is_mention,
        counts_mention: !seen && is_mention,
        counts_unread: !seen && mode != NotifMode::None,
        alerts: (mode == NotifMode::All || is_mention) && !seen,
    }
}

// ── roster cache (members + roles) ─────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RosterMember {
    pub user_id: String,
    pub username: String,
    pub nickname: Option<String>,
    pub role_ids: Vec<String>,
    #[serde(default)]
    pub discriminator: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RosterRole {
    pub role_id: String,
    pub name: String,
    pub color: Option<String>,
    pub mentionable: bool,
    pub position: i64,
    /// Gradient end `#rrggbb` (role_gradient.rs); none = solid / a server that predates gradients.
    #[serde(default)]
    pub secondary_color: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Roster {
    pub members: Vec<RosterMember>,
    pub roles: Vec<RosterRole>,
    pub fetched_at: i64,
}

/// One entry of the composer's @ list.
#[derive(Clone, Debug, PartialEq)]
pub struct Mentionable {
    /// `user` | `role` | `everyone` | `here`
    pub kind: String,
    pub id: String,
    pub label: String,
    pub color: Option<String>,
}

/// A pinned / server-saved message list of a channel (server ids).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ChannelPins {
    pub pinned: Vec<String>,
    pub saved: Vec<String>,
}

/// Permission bits (packages/shared/permissions.ts).
pub mod perm {
    pub const MANAGE_MESSAGES: u64 = 1 << 18;
    pub const ATTACH_FILES: u64 = 1 << 20;
    pub const MENTION_EVERYONE: u64 = 1 << 22;
    pub const SAVE_MESSAGES: u64 = 1 << 30;
    pub const SEND_MESSAGES: u64 = 1 << 17;
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned)
}

fn roster_key(server_id: &str) -> String {
    format!("server_roster_v1:{server_id}")
}
fn pins_key(channel_id: &str) -> String {
    format!("channel_pins_v1:{channel_id}")
}
fn notified_key(channel_id: &str) -> String {
    format!("channel_notified_at:{channel_id}")
}
fn counted_key(channel_id: &str) -> String {
    format!("channel_counted_at:{channel_id}")
}
const ROSTER_TTL_MS: i64 = 5 * 60_000;
// ── the newest page's "is this a message" flags (for the unread reconcile) ────────────

fn reconcile_stamps() -> &'static Mutex<HashMap<String, i64>> { static R: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new(); R.get_or_init(Default::default) }
const RECONCILE_EVERY_MS: i64 = 20_000;
pub(crate) const RECONCILE_MAX_CHANNELS: usize = 12;
fn reconcile_due(server_id: &str, now: i64) -> bool { reconcile_stamps().lock().unwrap_or_else(|e| e.into_inner()).get(server_id).is_none_or(|t| now - *t >= RECONCILE_EVERY_MS) }
fn note_reconcile_started(server_id: &str, now: i64) { reconcile_stamps().lock().unwrap_or_else(|e| e.into_inner()).insert(server_id.to_owned(), now); }

/// When a server's layout (with the server's raw unread counts) was last read in full, per engine + server. Lets ONE wake pass read each
/// server once instead of twice (battery-2): `refresh_read_state` starts the pass with a layout read per server and `sync_unread_channels`
/// used to repeat the same four GETs right after.
fn layout_stamps() -> &'static Mutex<HashMap<String, i64>> { static R: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new(); R.get_or_init(Default::default) }
pub(crate) fn note_layout_read(key: &str, now: i64) { layout_stamps().lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_owned(), now); }
/// Was the layout read in full at or after `since` (the moment this wake pass began)? Never an older read: a message that triggered
/// THIS wake may not have existed when an earlier one was taken, and a slow read of this pass that has not landed yet must be waited for.
fn layout_read_since(key: &str, since_ms: i64) -> bool { layout_stamps().lock().unwrap_or_else(|e| e.into_inner()).get(key).is_some_and(|t| *t >= since_ms) }

/// How long a remembered page verdict may be used: it describes the page read just before, nothing older.
const TAIL_FRESH_MS: i64 = 30_000;

fn tails() -> &'static Mutex<HashMap<String, (Vec<bool>, i64)>> { static T: OnceLock<Mutex<HashMap<String, (Vec<bool>, i64)>>> = OnceLock::new(); T.get_or_init(Default::default) }

/// Per row from someone else, oldest first, of the NEWEST page just read (never an older page, a heal by ids or a single
/// inline row): a message (true) or something the server counts but a person would not (an edit / delete / reaction row, a
/// tombstoned original).
pub(crate) fn remember_unread_tail(channel_id: &str, tail: Vec<bool>, now: i64) {
    let mut t = tails().lock().unwrap_or_else(|e| e.into_inner());
    if t.len() > 512 { t.clear(); }
    t.insert(channel_id.to_owned(), (tail, now));
}
/// The verdict of the newest page, only while it is fresh. Anything older is not evidence about the server's CURRENT count.
fn unread_tail(channel_id: &str, now: i64) -> Option<Vec<bool>> {
    tails().lock().unwrap_or_else(|e| e.into_inner()).get(channel_id).filter(|(_, at)| now - *at <= TAIL_FRESH_MS).map(|(t, _)| t.clone())
}

/// Does reading this page tell us about the channel's NEWEST rows? Only the newest page does.
pub(crate) fn is_newest_page(cov: &Option<crate::history_cov::PageRequest>) -> bool { matches!(cov, Some(crate::history_cov::PageRequest::Newest { .. })) }

/// How many of the newest `server_count` rows (the ones the server counted) are messages. A page shorter than the
/// count says nothing about the older rows: those are assumed to be messages (never lower on a guess).
pub(crate) fn countable_in_tail(tail: &[bool], server_count: u32) -> u32 {
    let n = server_count as usize;
    let seen = tail.iter().rev().take(n);
    let mut real = seen.filter(|m| **m).count() as u32;
    if tail.len() < n { real += (n - tail.len()) as u32; }
    real
}

fn rotation() -> &'static Mutex<HashMap<String, usize>> { static R: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new(); R.get_or_init(Default::default) }

/// Splits the counted channels into this pass's verification window (`max` of them, starting `start` places in, wrapping) and the rest.
/// Every channel is in a window within ceil(n / max) consecutive passes.
pub(crate) fn reconcile_split(counted: &[(String, u32)], start: usize, max: usize) -> (Vec<(String, u32)>, Vec<(String, u32)>) {
    if counted.is_empty() { return (Vec::new(), Vec::new()); }
    let n = counted.len();
    let at = start % n;
    let order: Vec<(String, u32)> = counted.iter().cycle().skip(at).take(n).cloned().collect();
    let cut = max.min(n);
    (order[..cut].to_vec(), order[cut..].to_vec())
}

const FIRST_SIGHT_MS: i64 = 2 * 60_000;
#[cfg(test)]
const SID_TEST: &str = "11111111-1111-4111-8111-111111111111";
const READ_DEBOUNCE_MS: i64 = 1_500;

fn is_uuid(x: &str) -> bool {
    x.len() == 36 && x.chars().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

impl Engine {
    // ── notification levels (local, per device account — desktop `serverNotifPrefs`) ────

    /// A channel's effective level: its own override, else the server's, else the server's
    /// default, else All (desktop `effectiveChannelMode`).
    pub fn channel_notif_mode(&self, server_id: &str, channel_id: &str) -> NotifMode {
        // A timed / until-turned-off mute (its own, its category's or its server's) is an overlay that reads as "none"
        // everywhere the level is read (desktop `effChannelNotifPrefs`); see `timed_mute`.
        if self.channel_muted(server_id, channel_id) { return NotifMode::None; }
        self.setting(&format!("notif.channel.{channel_id}")).and_then(|v| NotifMode::parse(&v))
            .unwrap_or_else(|| self.server_notif_mode(server_id))
    }

    pub fn server_notif_mode(&self, server_id: &str) -> NotifMode {
        self.setting(&format!("notif.server.{server_id}")).and_then(|v| NotifMode::parse(&v))
            .or_else(|| self.servers().and_then(|l| l.into_iter().find(|x| x.server_id == server_id)).and_then(|x| x.default_notification_level).and_then(|v| NotifMode::parse(&v)))
            .unwrap_or(NotifMode::All)
    }

    pub fn set_server_notif_mode(&self, server_id: &str, mode: NotifMode) -> Result<()> {
        self.set_setting(&format!("notif.server.{server_id}"), Some(mode.as_str()))?;
        self.emit(EngineEvent::ServersChanged);
        Ok(())
    }

    // ── counts in the cached layout ────────────────────────────────────────────────────

    /// Edit one channel of a cached layout in place. Returns whether anything changed.
    fn patch_channel(&self, server_id: &str, channel_id: &str, f: impl FnOnce(&mut Channel)) -> bool {
        let Some(mut layout) = self.server_layout(server_id) else { return false };
        let Some(c) = layout.channels.iter_mut().find(|c| c.channel_id == channel_id) else { return false };
        let before = (c.unread, c.mentions);
        f(c);
        let changed = before != (c.unread, c.mentions);
        if changed {
            let _ = self.cache_put_pub(&format!("server_layout_v1:{server_id}"), &layout);
            self.emit(EngineEvent::ServersChanged);
        }
        changed
    }

    /// Raise (never lower) a channel's unread count to at least `n`.
    pub(crate) fn patch_channel_unread_floor(&self, server_id: &str, channel_id: &str, n: u32) {
        self.patch_channel(server_id, channel_id, |c| { if c.unread < n { c.unread = n; } });
    }

    /// Raise a channel's unread count by `n` (a live member-event row).
    pub(crate) fn bump_channel_unread(&self, server_id: &str, channel_id: &str, n: u32) {
        self.patch_channel(server_id, channel_id, |c| { c.unread += n; });
    }

    /// Clear a channel's counts locally (opening it, or another device read it).
    pub(crate) fn clear_channel_counts(&self, channel_id: &str) -> bool {
        let Some(sid) = self.server_of_channel(channel_id) else { return false };
        self.patch_channel(&sid, channel_id, |c| { c.unread = 0; c.mentions = 0; })
    }

    /// The viewer reads a channel: counts clear at once, then the server cursor moves
    /// (`POST /channels/:cid/read`; `x-device-id` keeps the resulting `channel:read` off us).
    pub fn mark_channel_read(&self, channel_id: &str) {
        // What the badge said when the person opened it: the baseline the next newest-page read is compared with (`note_open_reveal`).
        let sid = self.server_of_channel(channel_id);
        let said = sid.as_deref().and_then(|sid| self.server_layout(sid)).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id)).map(|c| c.unread).unwrap_or(0);
        // The level the badge was drawn under: a muted / "nothing" channel shows no plain-unread badge on purpose, so its 0 is not a gap.
        let level = sid.as_deref().map(|sid| self.channel_notif_mode(sid, channel_id)).unwrap_or(NotifMode::All).as_str();
        let failed = sid.as_deref().is_some_and(|sid| last_unread_fetch_failed(&self.stamp_key(sid)));
        open_baselines().lock().unwrap_or_else(|e| e.into_inner()).insert(self.stamp_key(channel_id), (said, cl_net::api::now_ms(), level, failed));
        let changed = self.clear_channel_counts(channel_id);
        // A burst of live messages costs one request (desktop debounces the same way).
        {
            static LAST: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, i64>>> = std::sync::OnceLock::new();
            let now = cl_net::api::now_ms();
            let mut m = LAST.get_or_init(Default::default).lock().unwrap();
            if !changed && m.get(channel_id).is_some_and(|t| now - t < READ_DEBOUNCE_MS) { return; }
            m.insert(channel_id.to_owned(), now);
        }
        let e = self.arc();
        let cid = channel_id.to_owned();
        tokio::spawn(async move {
            let _ = e.api.request::<Value>(cl_net::reqwest::Method::POST, &format!("/channels/{cid}/read"), Some(&json!({})), true).await;
        });
    }

    /// Server tile / menu "Mark as Read": every channel with counts.
    pub fn mark_server_read(&self, server_id: &str) {
        let ids: Vec<String> = self.server_layout(server_id).map(|l| l.channels.into_iter().filter(|c| c.unread > 0 || c.mentions > 0).map(|c| c.channel_id).collect()).unwrap_or_default();
        for id in ids {
            self.mark_channel_read(&id);
        }
    }

    /// `channel:read` from one of this user's OTHER devices: clear the badge like opening it.
    pub(crate) fn on_channel_read_event(&self, data: &Value) {
        // Untrusted payload: malformed means dropped, never coerced (desktop parseChannelReadEvent).
        let (Some(cid), Some(sid), Some(at)) = (s(data, "channel_id"), s(data, "server_id"), s(data, "last_read_at")) else { return };
        if !is_uuid(&cid) || !is_uuid(&sid) || cl_crypto::time::parse_iso_ms(&at).is_none() { return; }
        // Another device read up to `at`. Messages that arrived AFTER that moment are still unread here: the event may be
        // delivered after a newer message was already counted, and clearing everything would swallow it (a read on the desktop
        // must never hide what came in behind it). Count what is newer than the cursor, then let the server settle the number.
        let me = self.user_id().unwrap_or_default();
        let at_iso = cl_crypto::time::to_iso(cl_crypto::time::parse_iso_ms(&at).unwrap_or(0));
        let newer = self.with_store(|st| repo::messages_before(st.conn(), &cid, None, 100)).unwrap_or_default().iter()
            .filter(|m| !m.deleted && !withheld_history(m) && m.author_user_id.as_deref().is_some_and(|a| a != me) && m.order_at.as_str() > at_iso.as_str()).count() as u32;
        self.patch_channel(&sid, &cid, |c| { c.unread = c.unread.min(newer); if newer == 0 { c.mentions = 0; } });
        if newer > 0 {
            self.recount_mentions(&sid, &cid, newer);
            let e = self.arc();
            tokio::spawn(async move { let _ = e.refresh_server_layout(&sid).await; });
        }
    }

    /// (unread, mentions) summed over a server's channels that may show a badge, and the
    /// resolved badge (desktop `serverChannelBadges` + `resolveBadge` with the server's level).
    pub fn server_badge(&self, server_id: &str) -> Option<(u32, bool)> {
        let layout = self.server_layout(server_id)?;
        let (mut unread, mut mentions) = (0u32, 0u32);
        // Muted channels' plain unread is left out of the server's total, their mentions are not (desktop `withoutMuted`).
        let (mutes, now) = (self.mutes(), cl_net::api::now_ms());
        let scope = crate::timed_mute::Scope::of(&layout);
        let server_muted = crate::timed_mute::is_muted(&mutes, server_id, now);
        for c in layout.channels.iter().filter(|c| c.kind == "text") {
            let muted = !mutes.is_empty() && crate::timed_mute::is_muted_in_scope(&mutes, &crate::timed_mute::scope_ids(&c.channel_id, server_id, &scope), now);
            if !muted { unread += c.unread; }
            mentions += c.mentions;
        }
        resolve_badge(unread, mentions, if server_muted { NotifMode::None } else { self.server_notif_mode(server_id) })
    }

    /// The channel row's badge.
    pub fn channel_badge(&self, server_id: &str, channel_id: &str) -> Option<(u32, bool)> {
        let c = self.server_layout(server_id)?.channels.into_iter().find(|c| c.channel_id == channel_id)?;
        resolve_badge(c.unread, c.mentions, self.channel_notif_mode(server_id, channel_id))
    }

    // ── roster ─────────────────────────────────────────────────────────────────────────

    pub fn roster_cached(&self, server_id: &str) -> Option<Roster> {
        let raw = self.with_read(|st| repo::meta_get(st.conn(), &roster_key(server_id))).ok().flatten()?;
        serde_json::from_str(&raw).ok()
    }

    /// `GET /servers/:id/members` + `/roles` (cached 5 min). Also files every member's name, so
    /// a channel's authors read as people, not "Someone".
    /// A cached roster no older than `ttl_ms`, else a fresh read (the push-wake pass trusts it longer than a screen does).
    pub(crate) async fn refresh_roster_within(&self, server_id: &str, ttl_ms: i64) -> Result<Roster> {
        if let Some(r) = self.roster_cached(server_id) { if cl_net::api::now_ms() - r.fetched_at < ttl_ms { return Ok(r); } }
        self.refresh_roster(server_id, true).await
    }

    pub async fn refresh_roster(&self, server_id: &str, force: bool) -> Result<Roster> {
        if !force {
            if let Some(r) = self.roster_cached(server_id) {
                if cl_net::api::now_ms() - r.fetched_at < ROSTER_TTL_MS { return Ok(r); }
            }
        }
        let (mp, rp) = (format!("/servers/{server_id}/members"), format!("/servers/{server_id}/roles"));
        let (members, roles) = tokio::join!(
            self.api.request::<Value>(cl_net::reqwest::Method::GET, &mp, None::<&()>, true),
            self.api.request::<Value>(cl_net::reqwest::Method::GET, &rp, None::<&()>, true),
        );
        let members = members?;
        // Remember each member's picture id, so a banner can show their face (not only a friend's).
        for m in members.as_array().into_iter().flatten() {
            if let Some(uid) = s(m, "user_id") { self.note_avatar(&uid, m); }
        }
        let members: Vec<RosterMember> = members.as_array().into_iter().flatten().filter_map(|m| {
            let role_ids = match m.get("role_ids") {
                Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
                // A Postgres array literal, as desktop also tolerates: `{a,b}`.
                Some(Value::String(t)) if t.starts_with('{') => t.trim_matches(|c| c == '{' || c == '}').split(',').filter(|x| !x.is_empty()).map(str::to_owned).collect(),
                _ => Vec::new(),
            };
            Some(RosterMember { user_id: s(m, "user_id")?, username: s(m, "username").unwrap_or_default(), nickname: s(m, "nickname"), role_ids, discriminator: m.get("discriminator").and_then(Value::as_u64).map(|d| d as u32) })
        }).collect();
        let mut roles: Vec<RosterRole> = roles.ok().and_then(|r| r.as_array().cloned()).unwrap_or_default().iter().filter_map(|r| {
            Some(RosterRole {
                role_id: s(r, "role_id").or_else(|| s(r, "id"))?,
                name: s(r, "name").unwrap_or_default(),
                color: crate::server_mod::role_color_hex(r.get("color")),
                mentionable: r.get("mentionable").and_then(Value::as_bool).unwrap_or(false),
                position: r.get("position").and_then(Value::as_i64).unwrap_or(0),
                secondary_color: crate::role_gradient::secondary_of_json(r.get("secondary_color")),
            })
        }).collect();
        roles.sort_by_key(|r| std::cmp::Reverse(r.position));
        let roster = Roster { members, roles, fetched_at: cl_net::api::now_ms() };
        let json = serde_json::to_string(&roster).map_err(|e| SyncError::State(e.to_string()))?;
        self.with_store(|st| -> cl_store::Result<()> {
            repo::meta_set(st.conn(), &roster_key(server_id), &json)?;
            for m in &roster.members {
                if !m.username.is_empty() { repo::upsert_user(st.conn(), &m.user_id, Some(&m.username), None)?; }
            }
            Ok(())
        })?;
        Ok(roster)
    }

    /// The viewer's role ids in a server (cache only).
    pub fn my_role_ids(&self, server_id: &str) -> HashSet<String> {
        let me = self.user_id().unwrap_or_default();
        self.roster_cached(server_id).and_then(|r| r.members.into_iter().find(|m| m.user_id == me)).map(|m| m.role_ids.into_iter().collect()).unwrap_or_default()
    }

    /// Does this channel message ping the viewer (roles from the cached roster)?
    pub fn channel_text_pings_me(&self, server_id: &str, text: &str, mentions_everyone_flag: bool) -> bool {
        let me = self.user_id().unwrap_or_default();
        // A configured keyword is a mention too (desktop `decideChannelMessage` -> `resolveNotification`).
        text_mentions_viewer(text, &me, mentions_everyone_flag, &self.my_role_ids(server_id)) || self.text_hits_keyword(text)
    }

    /// The composer's @ list for a channel: @everyone / @here when the viewer may use them,
    /// mentionable roles, then members (never yourself).
    pub fn mentionables(&self, server_id: &str, channel_id: &str) -> Vec<Mentionable> {
        let me = self.user_id().unwrap_or_default();
        let Some(roster) = self.roster_cached(server_id) else { return Vec::new() };
        let mut out = Vec::new();
        if self.channel_perms(server_id, channel_id) & perm::MENTION_EVERYONE != 0 {
            for w in ["everyone", "here"] {
                out.push(Mentionable { kind: w.into(), id: String::new(), label: w.into(), color: None });
            }
        }
        out.extend(roster.roles.iter().filter(|r| r.mentionable).map(|r| Mentionable { kind: "role".into(), id: r.role_id.clone(), label: r.name.clone(), color: r.color.clone() }));
        out.extend(roster.members.iter().filter(|m| m.user_id != me && !m.username.is_empty())
            .map(|m| Mentionable { kind: "user".into(), id: m.user_id.clone(), label: m.username.clone(), color: None }));
        out
    }

    /// The viewer's permission bits in a channel (from the cached layout; 0 = unknown).
    pub fn channel_perms(&self, server_id: &str, channel_id: &str) -> u64 {
        self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id))
            .and_then(|c| c.my_permissions.parse::<u64>().ok()).unwrap_or(0)
    }

    // ── older history ──────────────────────────────────────────────────────────────────

    /// Page the channel's history older than what this device has PROVEN loaded: from the
    /// bottom gap's cursor (history_cov.rs), so rows cached from an earlier session never hide a
    /// hole. Returns the rows fetched (0 = the top of history).
    pub async fn sync_channel_older(&self, server_id: &str, channel_id: &str) -> Result<u32> {
        if self.channel_reaches_start(channel_id) { return Ok(0); }
        let cov = self.coverage_of(channel_id);
        if let Some(lo) = cov.first().and_then(|s| s.lo.clone()) {
            return self.sync_channel_page(server_id, channel_id, crate::history_cov::Page::Before(lo)).await;
        }
        // No coverage this session (the newest page has not been fetched yet): oldest row held.
        let oldest = self.with_store(|st| -> cl_store::Result<Option<String>> {
            Ok(st.conn().query_row(
                "SELECT server_id FROM messages WHERE conversation_id = ?1 AND server_id IS NOT NULL ORDER BY order_at ASC, id ASC LIMIT 1",
                [channel_id], |r| r.get::<_, Option<String>>(0),
            ).ok().flatten())
        })?;
        let Some(oldest) = oldest else { return Ok(0) };
        self.sync_channel(server_id, channel_id, Some(&oldest)).await
    }

    // ── live messages: counts, mentions ────────────────────────────────────────────────

    /// A `channel:message_new` (after the page was synced): count it, per desktop's decision.
    /// Once per message: the newest counted time is remembered, so a re-sync never recounts.
    pub(crate) fn count_new_channel_messages(&self, server_id: &str, channel_id: &str, evt_mentions_everyone: bool) {
        let me = self.user_id().unwrap_or_default();
        // First sight of a channel: only what arrived in the last two minutes is news.
        let since = self.with_store(|st| repo::meta_get(st.conn(), &counted_key(channel_id))).ok().flatten()
            .or_else(|| Some(cl_crypto::time::to_iso(cl_net::api::now_ms() - FIRST_SIGHT_MS)));
        let recent = self.with_store(|st| repo::messages_before(st.conn(), channel_id, None, 30)).unwrap_or_default();
        let muted = self.channel_muted(server_id, channel_id);
        let mode = self.channel_notif_mode(server_id, channel_id);
        let (mut unread, mut mentions) = (0u32, 0u32);
        let mut newest = since.clone();
        for m in recent.iter().filter(|m| !m.deleted && !withheld_history(m) && m.author_user_id.as_deref().is_some_and(|a| a != me)) {
            if since.as_deref().is_some_and(|s| m.order_at.as_str() <= s) { continue; }
            let text = m.body_text.clone().unwrap_or_default();
            // A message this device cannot read (no key yet) is still a message, and it MAY be a mention: an indicator must
            // never depend on being able to decrypt, so it counts as a possible ping (it only matters in quieter modes).
            // Muted: only a direct @mention rings or counts. A message that cannot be read yet is still a POSSIBLE mention (an indicator
            // never depends on decrypting), as in every quieter level.
            let ping = (m.placeholder && mode != NotifMode::All) || (!m.placeholder && self.channel_pings_me_in(muted, server_id, &text, evt_mentions_everyone && recent.last().is_some_and(|l| l.id == m.id)));
            let d = decide(ping, mode, false);
            if d.counts_unread { unread += 1; }
            if d.counts_mention { mentions += 1; }
            newest = Some(m.order_at.clone());
        }
        if let Some(n) = newest {
            let _ = self.with_store(|st| repo::meta_set(st.conn(), &counted_key(channel_id), &n));
        }
        if unread > 0 || mentions > 0 {
            self.patch_channel(server_id, channel_id, |c| { c.unread += unread; c.mentions += mentions; });
        }
    }

    /// App woke (push) or returned: for each server, sync the channels the server says have
    /// unread messages, then recount mentions from what was pulled (desktop reconcile).
    pub async fn sync_unread_channels(&self) -> Result<()> { self.sync_unread_channels_reusing(None).await }

    /// `sync_unread_channels`, but a server whose layout (and the server's unread counts with it) was read in full at or after
    /// `reuse_since_ms` is not read again: the wake path reads every server's layout first (`refresh_read_state`) and the counts
    /// it got are the ones this pass needs. `None` = always read (the plain behaviour).
    pub(crate) async fn sync_unread_channels_reusing(&self, reuse_since_ms: Option<i64>) -> Result<()> {
        for sv in self.servers().unwrap_or_default() {
            // This pass does the reconcile itself: the layout read below must not start a second one.
            note_reconcile_started(&self.stamp_key(&sv.server_id), cl_net::api::now_ms());
            let reused = if reuse_since_ms.is_some_and(|since| layout_read_since(&self.stamp_key(&sv.server_id), since)) { self.server_layout(&sv.server_id) } else { None };
            let layout = match reused { Some(l) => l, None => { if self.refresh_server_counts(&sv.server_id, false).await.is_err() { continue; } let Some(l) = self.server_layout(&sv.server_id) else { continue }; l } };
            let counted: Vec<(String, u32)> = layout.channels.iter().filter(|c| c.kind == "text" && c.unread > 0).map(|c| (c.channel_id.clone(), c.unread)).collect();
            // battery-2: the roster (members + roles: names, pictures and role pings for the banner and the mention count) is only
            // needed for a server that has something to pull; a push used to refetch every server's member list once its 5-minute
            // cache had lapsed, however quiet that server was. Best effort and bounded: a slow roster must not hold the counts back.
            if counted.is_empty() { continue; }
            let _ = tokio::time::timeout(std::time::Duration::from_secs(4), self.refresh_roster(&sv.server_id, false)).await;
            self.reconcile_server_unread(&sv.server_id, &counted).await;
        }
        Ok(())
    }

    /// Sync each counted channel's newest page, then lower a badge to what the page really holds ONLY when the server still
    /// says the same number afterwards (a message that arrived between the count and the page could otherwise be read as the
    /// reaction before it). When in doubt, do not lower. Then recount mentions.
    pub(crate) async fn reconcile_server_unread(&self, server_id: &str, counted: &[(String, u32)]) -> Vec<String> {
        // One channel at a time, each checked right after its own page: the verdict is seconds old when it is used (a slow link
        // made a batch-then-check pass outlive the verdict's freshness, so the ghost badges survived). Bounded per pass; the rest
        // keep the server's raw count (never lowered on a guess) until the next pass.
        // The window ROTATES: with more than RECONCILE_MAX_CHANNELS counted channels, a fixed "first N" starved the rest for good
        // (real unread channels stay counted, so they kept the same N slots and a reaction-only channel past them never got lowered).
        // Returns the channels whose page could not be read (the caller retries them on its next trigger).
        let key = self.stamp_key(server_id);
        let start = rotation().lock().unwrap_or_else(|e| e.into_inner()).get(&key).copied().unwrap_or(0);
        let (window, beyond) = reconcile_split(counted, start, RECONCILE_MAX_CHANNELS);
        rotation().lock().unwrap_or_else(|e| e.into_inner()).insert(key, start.wrapping_add(RECONCILE_MAX_CHANNELS));
        let mut failed: Vec<String> = Vec::new();
        let local_unread = |cid: &str, dflt: u32| self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|x| x.channel_id == cid)).map(|x| x.unread).unwrap_or(dflt);
        for (cid, before) in window.iter() {
            // wake-cost: a channel already judged from its newest page at exactly this count only needs what is new since: a delta page.
            // Anything new in it (a message not stored before) throws the judgement away and goes the long way below.
            // wake-cost: the raw count GREW since the judgement (a new message, usually): judge only the new rows, from the delta page alone, instead
            // of re-reading and re-decrypting the newest 100 rows. The last `delta` rows from others in the page are the ones the server just
            // counted; if some of them are not messages (a reaction / edit / delete) the server's count is verified before anything is lowered,
            // exactly like the long way. Anything this cannot decide (a delta that was not one complete page, a stale base) goes the long way.
            if let Some((raw0, real0)) = self.lowered_memo(cid).filter(|(raw0, _)| *before > *raw0) {
                let delta = *before - raw0;
                let pulled = self.pull_channel_delta(server_id, cid).await;
                let tail = crate::wake_pass::take_delta_tail(cid);
                match pulled {
                    Ok((_, revealed, true)) if tail.is_some() => {
                        let real_add = countable_in_tail(tail.as_deref().unwrap_or(&[]), delta);
                        let verified = real_add >= delta || self.server_unread_counts(server_id).await.as_ref().and_then(|m| m.get(cid)).copied() == Some(*before);
                        if verified {
                            // the new messages seen in the page are a floor under a stale base
                            let real_new = (real0 + real_add).max(revealed).min(*before);
                            self.patch_channel(server_id, cid, |c| { c.unread = real_new; if real_new == 0 { c.mentions = 0; } });
                            self.note_lowered_memo(cid, *before, real_new);
                            self.note_pulled(cid, *before);
                            self.recount_mentions(server_id, cid, real_new);
                            continue;
                        }
                    }
                    Err(_) => { failed.push(cid.clone()); continue; }
                    _ => {}
                }
                self.drop_lowered_memo(cid);
                self.patch_channel(server_id, cid, |c| { c.unread = *before; });
            }
            if self.memo_matches(cid, *before) {
                match self.pull_channel_delta(server_id, cid).await {
                    Ok((_, 0, _)) => { self.note_pulled(cid, *before); self.recount_mentions(server_id, cid, local_unread(cid, *before)); continue; }
                    Ok(_) => { self.drop_lowered_memo(cid); self.patch_channel(server_id, cid, |c| { c.unread = *before; }); }
                    Err(_) => { failed.push(cid.clone()); continue; }
                }
            }
            if self.sync_channel(server_id, cid, None).await.is_ok() { self.note_pulled(cid, *before); } else { failed.push(cid.clone()); }
            // wake-cost: the verification request (is the server's count still the same number?) only matters when the page says some of the
            // counted rows are not messages (a reaction / edit / delete the server counts): nothing to lower = nothing to verify.
            let tail_verdict = unread_tail(&self.stamp_key(cid), cl_net::api::now_ms());
            let ghost = tail_verdict.as_ref().is_some_and(|t| countable_in_tail(t, *before) < *before);
            let mut judged = tail_verdict.is_some();
            if ghost {
                let after = self.server_unread_counts(server_id).await;
                if after.as_ref().and_then(|m| m.get(cid)).copied() == Some(*before) { self.reconcile_unread_with_page(server_id, cid, *before); } else { judged = false; }
            }
            let unread_now = local_unread(cid, *before);
            if judged { self.note_lowered_memo(cid, *before, unread_now); }
            self.recount_mentions(server_id, cid, unread_now);
        }
        // What is beyond the bound still gets its page (messages and mentions land), just no lowering.
        for (cid, unread) in beyond.iter() {
            let pulled = if self.memo_matches(cid, *unread) { self.pull_channel_delta(server_id, cid).await.map(|_| ()) } else { self.sync_channel(server_id, cid, None).await.map(|_| ()) };
            if pulled.is_ok() { self.note_pulled(cid, *unread); } else { failed.push(cid.clone()); }
            self.recount_mentions(server_id, cid, *unread);
        }
        failed
    }

    /// Throttle key: per engine (tests run many engines in one process, all with a server called "s").
    pub(crate) fn stamp_key(&self, server_id: &str) -> String { format!("{}:{server_id}", self as *const Engine as usize) }

    /// A layout read put the server's raw counts back (edit / delete / reaction rows included): re-derive them in the
    /// background, at most once every 20 s per server.
    pub(crate) fn reconcile_after_layout(&self, server_id: &str, layout: &crate::servers::ServerLayout) {
        let counted: Vec<(String, u32)> = layout.channels.iter().filter(|c| c.kind == "text" && c.unread > 0).map(|c| (c.channel_id.clone(), c.unread)).collect();
        if counted.is_empty() || !self.is_signed_in() { return; }
        let now = cl_net::api::now_ms();
        let key = self.stamp_key(server_id);
        if !reconcile_due(&key, now) { return; }
        note_reconcile_started(&key, now);
        let (e, sid) = (self.arc(), server_id.to_owned());
        tokio::spawn(async move { e.reconcile_server_unread(&sid, &counted).await; });
    }

    /// `GET /servers/:sid/unread` as a map (None when the call failed).
    pub(crate) async fn server_unread_counts(&self, server_id: &str) -> Option<HashMap<String, u32>> {
        Some(self.server_unread_rows(server_id).await?.into_iter().map(|r| (r.channel_id, r.count)).collect())
    }

    /// `GET /servers/:sid/unread` as rows (None when the call failed).
    pub(crate) async fn server_unread_rows(&self, server_id: &str) -> Option<Vec<crate::wake_pass::UnreadRow>> {
        let v: Value = match self.api.request(cl_net::reqwest::Method::GET, &format!("/servers/{server_id}/unread?include_system=1"), None::<&()>, true).await {
            Ok(v) => { self.cooldown_note_ok(); v }
            Err(e) => { self.cooldown_note_error(&e); note_unread_fetch(&self.stamp_key(server_id), false); return None }
        };
        let rows = crate::wake_pass::parse_unread_rows(&v);
        note_unread_fetch(&self.stamp_key(server_id), rows.is_some());
        rows
    }

    /// The server's unread count counts every row from someone else after the read cursor: a delete, an edit, a
    /// reaction and the tombstoned original all count, although a person sees nothing new. Lower `unread` to what
    /// the NEWEST page really holds (the newest `count` rows from others that are messages, readable or not).
    /// `count` is the server's number, verified unchanged after the page was read. Never raises; does nothing without
    /// a fresh newest-page verdict.
    pub(crate) fn reconcile_unread_with_page(&self, server_id: &str, channel_id: &str, count: u32) {
        let Some(tail) = unread_tail(&self.stamp_key(channel_id), cl_net::api::now_ms()) else { return };
        if count == 0 { return; }
        let real = countable_in_tail(&tail, count);
        if real < count { self.patch_channel(server_id, channel_id, |c| { c.unread = real.min(c.unread); if real == 0 { c.mentions = 0; } }); }
    }

    /// Of the newest `unread` messages from others in a channel, how many ping the viewer.
    pub(crate) fn recount_mentions(&self, server_id: &str, channel_id: &str, unread: u32) {
        let me = self.user_id().unwrap_or_default();
        let recent = self.with_store(|st| repo::messages_before(st.conn(), channel_id, None, 100)).unwrap_or_default();
        // Undecryptable rows (no key yet) are counted as possible pings: the badge must not depend on decrypting.
        let muted = self.channel_muted(server_id, channel_id);
        let quiet = self.channel_notif_mode(server_id, channel_id) != NotifMode::All;
        let pings = recent.iter().rev()
            .filter(|m| !m.deleted && !withheld_history(m) && m.author_user_id.as_deref().is_some_and(|a| a != me))
            .take(unread as usize)
            .filter(|m| if m.placeholder { quiet } else { self.channel_pings_me_in(muted, server_id, m.body_text.as_deref().unwrap_or(""), false) }).count() as u32;
        self.patch_channel(server_id, channel_id, |c| { c.mentions = pings; });
    }

    /// Channel messages that deserve a banner and have not had one (mentions always; every
    /// message when the level is All) — the channel half of `take_notifications`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn take_channel_notifications(&self) -> Vec<crate::push::PendingNotification> {
        let mut lost = false;
        self.take_channel_notifications_round(&mut lost)
    }

    /// One round of [`Engine::take_channel_notifications`]; `lost` is set when another process moved a channel's cursor first (ios-nse).
    pub(crate) fn take_channel_notifications_round(&self, lost: &mut bool) -> Vec<crate::push::PendingNotification> {
        if self.notify_hold_until.load(std::sync::atomic::Ordering::SeqCst) > cl_net::api::now_ms() { return Vec::new(); }
        let me = self.user_id().unwrap_or_default();
        // People the viewer blocked never ring the phone (they may still share a server).
        let blocked: HashSet<String> = self.friends().map(|f| f.blocked.into_iter().map(|p| p.user_id).collect()).unwrap_or_default();
        let mut out = Vec::new();
        // Read ONCE per pass: a mute that has lapsed by the time a push arrives rings, one still running does not (clock read here).
        let (mutes, now) = (self.mutes(), cl_net::api::now_ms());
        for sv in self.servers().unwrap_or_default() {
            let Some(layout) = self.server_layout(&sv.server_id) else { continue };
            let scope = crate::timed_mute::Scope::of(&layout);
            // A muted channel counts no plain unread but a direct mention is still news (unread 0, mentions > 0).
            for c in layout.channels.iter().filter(|c| c.kind == "text" && (c.unread > 0 || c.mentions > 0)) {
                let since = self.with_store(|st| repo::meta_get(st.conn(), &notified_key(&c.channel_id))).ok().flatten();
                let since_raw = since.clone();
                // perf-2: runs after every message, for every text channel with anything unread. Loading and cloning 50 whole rows per channel
                // is only needed when something past the cursor can exist. Two cases come out with no banner AND no change to the cursor, exactly
                // as the code below would: nobody else wrote in the newest 50 (`theirs` empty, `continue` before any write), or the newest row
                // by someone else IS the cursor (`fresh` empty, the cursor write is a no-op, `alerting` empty). Anything else (including a cursor
                // that is NOT equal, which the code below may move) goes the long way. `channel_skip_equals_the_full_scan` in the tests below.
                let others = self.with_read(|st| repo::newest_others_in_window(st.conn(), &c.channel_id, &me, 50)).unwrap_or_default();
                match others.iter().find(|(_, a)| !blocked.contains(a)) {
                    None => continue,
                    Some((at, _)) if since.as_deref() == Some(at.as_str()) => continue,
                    _ => {}
                }
                let recent = self.with_store(|st| repo::messages_before(st.conn(), &c.channel_id, None, 50)).unwrap_or_default();
                let theirs: Vec<_> = recent.iter().filter(|m| !m.placeholder && !m.deleted && m.author_user_id.as_deref().is_some_and(|a| a != me && !blocked.contains(a))).cloned().collect();
                let Some(newest) = theirs.last() else { continue };
                let since = since.unwrap_or_else(|| cl_crypto::time::to_iso(cl_net::api::now_ms() - FIRST_SIGHT_MS));
                let muted = crate::timed_mute::is_muted_in_scope(&mutes, &crate::timed_mute::scope_ids(&c.channel_id, &sv.server_id, &scope), now);
                let mode = if muted { NotifMode::None } else { self.channel_notif_mode(&sv.server_id, &c.channel_id) };
                // Only the newest `unread` (server-counted, so it already excludes what another device read).
                let unread_ids: HashSet<&str> = theirs.iter().rev().take((c.unread as usize).max(c.mentions as usize)).map(|m| m.id.as_str()).collect();
                let fresh: Vec<_> = theirs.iter().filter(|m| m.order_at > since && unread_ids.contains(m.id.as_str())).collect();
                let alerting: Vec<_> = fresh.iter().filter(|m| {
                    let ping = self.channel_pings_me_in(muted, &sv.server_id, m.body_text.as_deref().unwrap_or(""), false);
                    decide(ping, mode, false).alerts
                }).collect();
                // ios-nse: compare-and-set, the claim across processes (see `take_notifications`). Lost = another process announced these.
                if !self.with_store(|st| repo::meta_cas(st.conn(), &notified_key(&c.channel_id), since_raw.as_deref(), &newest.order_at)).unwrap_or(false) {
                    if since_raw.as_deref() != Some(newest.order_at.as_str()) { *lost = true; }
                    continue;
                }
                let Some(last) = alerting.last() else { continue };
                let line = |m: &&&repo::Message| {
                    let p = crate::notif_preview::notif_preview(&m.kind, m.body_text.as_deref(), &m.content_json);
                    crate::push::NotificationLine {
                        author_user_id: m.author_user_id.clone(),
                        author_name: self.channel_author_name(&sv.server_id, m.author_user_id.as_deref()),
                        text: p.text,
                        at_ms: cl_crypto::time::parse_iso_ms(&m.sent_at).unwrap_or_else(cl_net::api::now_ms),
                        message_id: m.id.clone(),
                        media: p.media.map(str::to_owned),
                    }
                };
                // The whole unread stack (not only what is new since the last banner), so it still reads as a
                // conversation after each update; messages the level did not ask for stay out of it.
                let unread_pool: Vec<_> = theirs.iter().rev().take((c.unread as usize).max(alerting.len()).max(1)).collect::<Vec<_>>().into_iter().rev().collect();
                let stack: Vec<_> = unread_pool.into_iter().filter(|m| {
                    let ping = self.channel_pings_me_in(muted, &sv.server_id, m.body_text.as_deref().unwrap_or(""), false);
                    decide(ping, mode, false).alerts
                }).collect();
                let lines: Vec<_> = stack.iter().rev().take(6).collect::<Vec<_>>().into_iter().rev().map(|m| line(&m)).collect();
                let newest_line = lines.last().cloned().expect("alerting is not empty");
                out.push(crate::push::PendingNotification {
                    conversation_id: c.channel_id.clone(),
                    title: format!("#{} \u{b7} {}", c.name, sv.name),
                    body: format!("{}: {}", newest_line.author_name, newest_line.text),
                    count: alerting.len() as u32,
                    is_group: true,
                    sender_user_id: last.author_user_id.clone(),
                    lines,
                    is_mention: alerting.iter().any(|m| self.channel_pings_me_in(muted, &sv.server_id, m.body_text.as_deref().unwrap_or(""), false)),
                    badge: crate::notify_rules::source_badge(self.badge_prefs_pub(), crate::notify_rules::BadgeSource { unread: c.unread, mentions: c.mentions, mode }),
                    server: Some(crate::push::ServerPlace { server_id: sv.server_id.clone(), server_name: sv.name.clone(), channel_name: c.name.clone() }),
                    reaction_only: false,
                });
            }
        }
        out
    }

    /// How a server member reads in a banner: their nickname in that server, else their name.
    pub fn channel_author_name(&self, server_id: &str, user_id: Option<&str>) -> String {
        let Some(u) = user_id else { return "Someone".into() };
        let nick = self.roster_cached(server_id)
            .and_then(|r| r.members.into_iter().find(|m| m.user_id == u))
            .and_then(|m| m.nickname.filter(|n| !n.trim().is_empty()));
        nick.or_else(|| self.user_name(u)).unwrap_or_else(|| "Someone".into())
    }

    // ── pins and server saves ──────────────────────────────────────────────────────────

    pub fn channel_pins_cached(&self, channel_id: &str) -> ChannelPins {
        self.with_read(|st| repo::meta_get(st.conn(), &pins_key(channel_id))).ok().flatten().and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default()
    }

    /// `GET /channels/:cid/saves` (every saved row, pinned or not, with `is_pinned`).
    /// Pins also land in the thread's own pin set, so a pinned message reads as pinned.
    pub async fn refresh_channel_pins(&self, channel_id: &str) -> Result<ChannelPins> {
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, &format!("/channels/{channel_id}/saves"), None::<&()>, true).await?;
        let mut pins = ChannelPins::default();
        for r in v.as_array().into_iter().flatten() {
            let Some(mid) = s(r, "message_id") else { continue };
            pins.saved.push(mid.clone());
            if r.get("is_pinned").and_then(Value::as_bool).unwrap_or(false) { pins.pinned.push(mid); }
        }
        // A pinned message this phone does not hold (older than the newest page it loaded, or pinned before it joined
        // / was installed) is fetched by id, exactly as desktop loads server-saved/pinned rows (`?ids=`), so it shows in
        // the Pinned panel and carries its pin marker. Without this the pin list named messages nobody could resolve
        // and the panel stayed empty for anything but the last page.
        let server_id = v.as_array().into_iter().flatten().find_map(|r| s(r, "server_id"));
        if let Some(sid) = server_id {
            let missing: Vec<String> = self.with_read(|st| pins.pinned.iter().filter(|m| repo::resolve_reply_target(st.conn(), channel_id, m).ok().flatten().is_none()).cloned().collect());
            if !missing.is_empty() {
                let _ = self.fetch_channel_rows_by_ids(&sid, channel_id, &missing).await;
            }
        }
        let json = serde_json::to_string(&pins).map_err(|e| SyncError::State(e.to_string()))?;
        let at = cl_net::api::now_ms();
        let pinned_local: HashSet<String> = self.with_store(|st| -> cl_store::Result<HashSet<String>> {
            repo::meta_set(st.conn(), &pins_key(channel_id), &json)?;
            let want: HashSet<String> = pins.pinned.iter().filter_map(|sid| repo::resolve_target(st.conn(), channel_id, sid).ok().flatten()).collect();
            let have: HashSet<String> = repo::pinned_ids(st.conn(), channel_id)?.into_iter().collect();
            for id in want.difference(&have) { repo::set_pin_authoritative(st.conn(), channel_id, id, true, at)?; }
            for id in have.difference(&want) { repo::set_pin_authoritative(st.conn(), channel_id, id, false, at)?; }
            Ok(want)
        })?;
        let _ = pinned_local;
        self.emit(EngineEvent::MessagesChanged(vec![channel_id.to_owned()]));
        Ok(pins)
    }

    /// Local ids of the messages saved to the SERVER in this channel (the amber archive glyph).
    pub fn channel_server_saved_ids(&self, channel_id: &str) -> Vec<String> {
        let saved = self.channel_pins_cached(channel_id).saved;
        self.with_read(|st| saved.iter().filter_map(|sid| repo::resolve_target(st.conn(), channel_id, sid).ok().flatten()).collect::<Vec<_>>())
    }

    /// The attachment ids a message carries (the server needs them: the body is encrypted).
    fn attachment_ids_of(&self, local_id: &str) -> Vec<String> {
        self.with_read(|st| repo::message(st.conn(), local_id)).ok().flatten()
            .and_then(|m| serde_json::from_str::<Value>(&m.content_json).ok())
            .and_then(|v| v.get("attachment_id").and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned))
            .into_iter().collect()
    }

    /// Pin / unpin / save / unsave a channel message. `what`: `pins` | `saves`; `add`: POST vs DELETE.
    pub async fn channel_pin_action(&self, channel_id: &str, local_message_id: &str, what: &str, add: bool) -> Result<()> {
        let sid = self.with_store(|st| repo::server_id_of(st.conn(), local_message_id))?
            .ok_or_else(|| SyncError::State("This message hasn’t reached the server yet.".into()))?;
        let path = format!("/channels/{channel_id}/{what}/{sid}");
        let r: std::result::Result<Value, _> = if add {
            self.api.request(cl_net::reqwest::Method::POST, &path, Some(&json!({ "attachment_ids": self.attachment_ids_of(local_message_id) })), true).await
        } else {
            self.api.request(cl_net::reqwest::Method::DELETE, &path, None::<&()>, true).await
        };
        match r {
            Ok(_) => {}
            // Desktop keeps the optimistic state on these.
            Err(e) if add && e.to_string().contains("ALREADY_") => {}
            Err(e) if !add && e.status() == Some(404) => {}
            Err(e) => {
                let m = e.to_string();
                return Err(SyncError::State(if m.contains("STORAGE_QUOTA") { "This server is out of storage for saved messages.".into() }
                    else if e.status() == Some(403) { "You don’t have permission to do that in this channel.".into() } else { m }));
            }
        }
        self.refresh_channel_pins(channel_id).await.map(|_| ())
    }

    // ── invites ────────────────────────────────────────────────────────────────────────

    /// A fresh invite link (desktop ServerInviteModal default: 7 days, unlimited uses).
    pub async fn create_invite(&self, server_id: &str) -> Result<String> {
        let v: Value = self.api.request(cl_net::reqwest::Method::POST, &format!("/servers/{server_id}/invites"), Some(&json!({ "expires_in_seconds": 168 * 3600 })), true).await
            .map_err(|e| SyncError::State(if e.status() == Some(403) { "You don’t have permission to invite people to this server.".into() } else { e.to_string() }))?;
        let code = s(&v, "code").ok_or_else(|| SyncError::State("The server sent no invite.".into()))?;
        Ok(format!("https://cipherline.chat/invite/{code}"))
    }

    #[cfg(test)]
    pub(crate) fn patch_channel_perms_for_test(&self, bits: u64) {
        let Some(mut l) = self.server_layout(SID_TEST) else { return };
        for c in l.channels.iter_mut() { c.my_permissions = bits.to_string(); }
        let _ = self.cache_put_pub(&format!("server_layout_v1:{SID_TEST}"), &l);
    }

    // ── events ─────────────────────────────────────────────────────────────────────────

    pub(crate) fn on_server_event_ext(&self, name: &str, data: &Value) -> bool {
        match name {
            "channel:read" => { self.on_channel_read_event(data); true }
            // Discord import: a claim changed, an import's rows were removed, or your own link / claims changed (discord_claims.rs).
            "import:author_claim" | "channel:import_removed" | "discord:claims_changed" | "discord:link_changed" => self.on_discord_event(name, data),
            "server:stickers_updated" => { self.on_sticker_event(data); true }
            "server:emojis_updated" => {
                if let Some(sid) = s(data, "server_id") {
                    let e = self.arc();
                    tokio::spawn(async move { let _ = e.refresh_server_emojis(&sid).await; });
                }
                true
            }
            "channel:pins_changed" | "channel:saves_changed" => {
                if let Some(cid) = s(data, "channel_id") {
                    let e = self.arc();
                    tokio::spawn(async move { let _ = e.refresh_channel_pins(&cid).await; });
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod unread_tail_tests {
    use super::reconcile_split;

    fn chans(n: usize) -> Vec<(String, u32)> { (0..n).map(|i| (format!("c{i}"), 1)).collect() }

    #[test]
    fn the_verification_window_rotates_so_no_counted_channel_is_starved() {
        let all = chans(30);
        let mut seen = std::collections::HashSet::new();
        let mut start = 0;
        for _ in 0..3 {
            let (w, rest) = reconcile_split(&all, start, 12);
            assert!(w.len() <= 12 && w.len() + rest.len() == 30);
            seen.extend(w.into_iter().map(|c| c.0));
            start += 12;
        }
        assert_eq!(seen.len(), 30, "three passes of 12 cover 30 channels");
        assert_eq!(reconcile_split(&chans(5), 99, 12).0.len(), 5, "a short list is one window");
        assert!(reconcile_split(&[], 3, 12).0.is_empty());
    }

    use super::*;

    #[test]
    fn a_deleted_message_and_its_delete_row_are_not_news() {
        // oldest first: the tombstoned original, then the delete-action row.
        assert_eq!(countable_in_tail(&[false, false], 2), 0, "the server counted both rows; neither is a message");
        assert_eq!(countable_in_tail(&[true, false], 2), 1, "a real message plus a reaction row: one");
        assert_eq!(countable_in_tail(&[true, true, false], 1), 0, "only the newest `count` rows are the unread ones");
        assert_eq!(countable_in_tail(&[true], 3), 3, "a page shorter than the count says nothing about the older rows: never lower on a guess");
        assert_eq!(countable_in_tail(&[], 2), 2);
    }

    #[test]
    fn only_the_newest_page_is_evidence_and_only_while_fresh() {
        use crate::history_cov::{Page, PageRequest};
        assert!(is_newest_page(&Some(PageRequest::Newest { limit: 50 })));
        assert!(!is_newest_page(&None), "a heal by ids, a single inline row, a cursorless raw read: not a tail");
        let _ = Page::Newest;
        remember_unread_tail("tail-fresh", vec![false, false], 1_000);
        assert_eq!(unread_tail("tail-fresh", 1_000 + TAIL_FRESH_MS), Some(vec![false, false]));
        assert_eq!(unread_tail("tail-fresh", 1_000 + TAIL_FRESH_MS + 1), None, "a verdict from minutes ago says nothing about the count now");
        assert_eq!(unread_tail("tail-never", 1_000), None);
    }

    #[test]
    fn a_tail_longer_than_the_count_is_only_ever_read_from_its_newest_end() {
        // The review's example: the last row from others was a reaction, then ONE real message arrived. A stale tail
        // [true, false] against count 2 must not read as 1 (it is 2 rows: the message and the new one).
        assert_eq!(countable_in_tail(&[true, false], 1), 0, "if this tail WERE current the newest row is a reaction: that is why it must be fresh");
        assert_eq!(countable_in_tail(&[true, false], 2), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_follows_desktop_resolve_badge() {
        assert_eq!(resolve_badge(0, 0, NotifMode::All), None);
        assert_eq!(resolve_badge(5, 0, NotifMode::All), Some((5, false)));
        // A mention shows the mention count (not added to unread) and wins, even muted.
        assert_eq!(resolve_badge(5, 2, NotifMode::All), Some((2, false)));
        assert_eq!(resolve_badge(5, 2, NotifMode::None), Some((2, false)));
        // Muted hides plain unread; @mentions-only makes it quiet.
        assert_eq!(resolve_badge(5, 0, NotifMode::None), None);
        assert_eq!(resolve_badge(5, 0, NotifMode::Mentions), Some((5, true)));
    }

    #[test]
    fn mention_detection() {
        let roles: HashSet<String> = ["r1".to_string()].into_iter().collect();
        assert!(text_mentions_viewer("hi <@u:me:Me>", "me", false, &roles));
        assert!(!text_mentions_viewer("hi <@u:me2:Me>", "me", false, &roles));
        assert!(text_mentions_viewer("hey <@r:r1:Mods>", "me", false, &roles));
        assert!(!text_mentions_viewer("hey <@r:r2:Other>", "me", false, &roles));
        assert!(text_mentions_viewer("plain", "me", true, &roles), "the row's @everyone flag pings");
        assert!(text_mentions_viewer("@here look", "me", false, &roles));
        assert!(!text_mentions_viewer("<@u:me:Me>", "", false, &roles));
    }

    #[test]
    fn mentions_array_matches_desktop() {
        let m = extract_mentions("a <@u:1:Al> b <@u:1:Al> <@r:9:Mods> @everyone @here");
        assert_eq!(m, vec![json!({"type":"user","id":"1"}), json!({"type":"role","id":"9"}), json!({"type":"everyone"}), json!({"type":"here"})]);
        assert!(mentions_everyone(&m));
        assert!(!mentions_everyone(&extract_mentions("<@u:1:Al>")));
        assert!(extract_mentions("nothing here").is_empty());
    }

    #[test]
    fn decisions() {
        // All: unread and a banner; a mention also counts as one.
        assert_eq!(decide(false, NotifMode::All, false), Decision { is_mention: false, counts_mention: false, counts_unread: true, alerts: true });
        assert_eq!(decide(true, NotifMode::All, false), Decision { is_mention: true, counts_mention: true, counts_unread: true, alerts: true });
        // @mentions-only counts unread quietly but only a mention alerts.
        assert_eq!(decide(false, NotifMode::Mentions, false), Decision { is_mention: false, counts_mention: false, counts_unread: true, alerts: false });
        assert!(decide(true, NotifMode::Mentions, false).alerts);
        // Muted counts no plain unread; a mention still pings.
        assert!(!decide(false, NotifMode::None, false).counts_unread);
        assert!(decide(true, NotifMode::None, false).alerts && decide(true, NotifMode::None, false).counts_mention);
        // Looking at it: nothing counts, nothing alerts.
        assert_eq!(decide(true, NotifMode::All, true), Decision { is_mention: true, counts_mention: false, counts_unread: false, alerts: false });
    }

    #[test]
    fn read_event_ids_are_validated() {
        assert!(is_uuid("3b81b51b-6ea0-43e6-9873-0b310ae4db1a"));
        assert!(!is_uuid("not-a-uuid"));
        assert!(!is_uuid("3b81b51b-6ea0-43e6-9873-0b310ae4db1z"));
    }

    // ── engine-level: counts in the cached layout, mentions via the roster, notifications ──

    use crate::engine::{keys as k, EngineConfig};
    use crate::servers::{Server, ServerLayout};

    const SID: &str = "11111111-1111-4111-8111-111111111111";
    const CID: &str = "22222222-2222-4222-8222-222222222222";

    fn engine() -> std::sync::Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None,
            db_key: [7; 32],
            api: cl_net::ApiConfig {
                base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(),
                platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![],
            },
            device_name: "test".into(),
            media_dir: None,
        }).unwrap();
        e.with_store(|s| {
            repo::meta_set(s.conn(), k::USER_ID, "me").unwrap();
            repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap();
        });
        let server = Server { server_id: SID.into(), name: "Srv".into(), ..Default::default() };
        e.cache_put_pub("servers_cache_v1", &vec![server]).unwrap();
        let ch = Channel { channel_id: CID.into(), server_id: SID.into(), kind: "text".into(), name: "general".into(), unread: 3, mentions: 1, my_permissions: (perm::MENTION_EVERYONE | perm::ATTACH_FILES | perm::SEND_MESSAGES).to_string(), ..Default::default() };
        e.cache_put_pub(&format!("server_layout_v1:{SID}"), &ServerLayout { categories: vec![], channels: vec![ch], ..Default::default() }).unwrap();
        e
    }

    #[test]
    fn badges_follow_the_server_level() {
        let e = engine();
        // All: the mention count shows, alert colour.
        assert_eq!(e.server_badge(SID), Some((1, false)));
        assert_eq!(e.channel_badge(SID, CID), Some((1, false)));
        // Muted: a mention still shows; without one the badge is gone.
        e.set_server_notif_mode(SID, NotifMode::None).unwrap();
        assert_eq!(e.server_badge(SID), Some((1, false)));
        e.patch_channel(SID, CID, |c| c.mentions = 0);
        assert_eq!(e.server_badge(SID), None);
        // @mentions-only: plain unread shows quietly.
        e.set_server_notif_mode(SID, NotifMode::Mentions).unwrap();
        assert_eq!(e.server_badge(SID), Some((3, true)));
        // A channel's own level wins over its server's.
        e.set_setting(&format!("notif.channel.{CID}"), Some("none")).unwrap();
        assert_eq!(e.channel_badge(SID, CID), None);
    }

    #[test]
    fn opening_or_another_device_reading_clears_counts() {
        let e = engine();
        assert!(e.clear_channel_counts(CID));
        assert_eq!(e.server_badge(SID), None);
        assert!(!e.clear_channel_counts(CID), "nothing left to clear");
        // `channel:read` from another device: validated, then cleared; malformed is dropped.
        e.patch_channel(SID, CID, |c| { c.unread = 2; c.mentions = 2; });
        e.on_channel_read_event(&json!({ "channel_id": "nope", "server_id": SID, "last_read_at": "2026-11-12T00:00:00Z" }));
        assert_eq!(e.server_badge(SID), Some((2, false)));
        e.on_channel_read_event(&json!({ "channel_id": CID, "server_id": SID, "last_read_at": "2026-11-12T00:00:00Z" }));
        assert_eq!(e.server_badge(SID), None);
    }

    #[test]
    fn roster_drives_role_pings_and_the_at_list() {
        let e = engine();
        let roster = Roster {
            members: vec![
                RosterMember { user_id: "me".into(), username: "dawson".into(), nickname: None, role_ids: vec!["r1".into()], discriminator: None },
                RosterMember { user_id: "u2".into(), username: "alice".into(), nickname: None, role_ids: vec![], discriminator: None },
            ],
            roles: vec![
                RosterRole { role_id: "r1".into(), name: "Mods".into(), color: Some("#ff0000".into()), mentionable: true, position: 2, secondary_color: None },
                RosterRole { role_id: "r2".into(), name: "Quiet".into(), color: None, mentionable: false, position: 1, secondary_color: None },
            ],
            fetched_at: cl_net::api::now_ms(),
        };
        e.with_store(|s| repo::meta_set(s.conn(), &roster_key(SID), &serde_json::to_string(&roster).unwrap())).unwrap();
        assert!(e.channel_text_pings_me(SID, "yo <@r:r1:Mods>", false));
        assert!(!e.channel_text_pings_me(SID, "yo <@r:r2:Quiet>", false));
        assert!(e.channel_text_pings_me(SID, "anything", true), "the @everyone flag");
        let list = e.mentionables(SID, CID);
        let kinds: Vec<&str> = list.iter().map(|m| m.kind.as_str()).collect();
        // @everyone / @here (the viewer holds MENTION_EVERYONE), the mentionable role only, others (not me).
        assert_eq!(kinds, vec!["everyone", "here", "role", "user"]);
        assert_eq!(list[3].label, "alice");
    }

    #[test]
    fn a_blocked_member_and_your_own_other_device_never_ring_the_phone() {
        let e = engine();
        e.clear_channel_counts(CID);
        let now = cl_net::api::now_ms();
        let put = |id: &str, author: &str, text: &str, ago: i64| e.with_store(|s| {
            let at = cl_crypto::time::to_iso(now - ago);
            repo::insert_message(s.conn(), &repo::Message {
                id: id.into(), conversation_id: CID.into(), author_user_id: Some(author.into()), author_device_id: Some("d".into()),
                kind: "text".into(), content_json: "{}".into(), body_text: Some(text.into()), sent_at: at.clone(), order_at: at,
                status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
            }).unwrap();
        });
        put("b1", "pest", "you cannot see this", 5_000);
        put("b2", "me", "typed on my other device", 4_000);
        e.patch_channel(SID, CID, |c| { c.unread = 2; });
        let friends = crate::friends::Friends { blocked: vec![crate::friends::Person { user_id: "pest".into(), username: "pest".into(), discriminator: None, friend_table_id: "f".into(), at: None, badges: vec![] }], ..Default::default() };
        e.with_store(|s| repo::meta_set(s.conn(), "friends_cache_v1", &serde_json::to_string(&friends).unwrap())).unwrap();
        assert!(e.take_channel_notifications().is_empty(), "neither a blocked member nor your own message notifies");
        // Someone else still does.
        put("b3", "u2", "hello", 1_000);
        e.patch_channel(SID, CID, |c| { c.unread = 3; });
        let n = e.take_channel_notifications();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].lines.iter().map(|l| l.message_id.as_str()).collect::<Vec<_>>(), vec!["b3"]);
    }

    fn put_msg(e: &Engine, conv: &str, id: &str, author: &str, text: &str, ago: i64) {
        let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - ago);
        e.with_store(|s| repo::insert_message(s.conn(), &repo::Message {
            id: id.into(), conversation_id: conv.into(), author_user_id: Some(author.into()), author_device_id: Some("d".into()),
            kind: "text".into(), content_json: "{}".into(), body_text: Some(text.into()), sent_at: at.clone(), order_at: at,
            status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
        }).unwrap());
    }

    /// The owner's report: read on the desktop, the phone woke late and rang anyway. A banner may only be built from what
    /// is still unread, and never before the other devices' read state is in.
    #[test]
    fn nothing_rings_for_what_another_device_read_channel() {
        let e = engine();
        e.clear_channel_counts(CID);
        // Three messages arrived; the desktop read the first two (the server now counts 1 unread). The read one pings me.
        put_msg(&e, CID, "r1", "u2", "ping <@u:me:dawson> already read", 6_000);
        put_msg(&e, CID, "r2", "u2", "also read", 5_000);
        put_msg(&e, CID, "n1", "u2", "the only new one", 4_000);
        e.patch_channel(SID, CID, |c| { c.unread = 1; c.mentions = 0; });
        let n = e.take_channel_notifications();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].lines.iter().map(|l| l.message_id.as_str()).collect::<Vec<_>>(), vec!["n1"], "only the unread one");
        assert!(!n[0].is_mention, "a ping that was read elsewhere must not make the banner a mention");
        // Everything read elsewhere: no banner at all.
        let e = engine();
        put_msg(&e, CID, "r1", "u2", "ping <@u:me:dawson>", 6_000);
        e.patch_channel(SID, CID, |c| { c.unread = 0; c.mentions = 0; });
        assert!(e.take_channel_notifications().is_empty());
    }

    #[test]
    fn nothing_rings_for_what_another_device_read_dm() {
        let e = engine();
        let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 60_000);
        e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Sage".into()), other_user_id: Some("u2".into()), created_at: at, last_order_at: None, hidden_at: None })).unwrap();
        put_msg(&e, "dm1", "d1", "u2", "ping <@u:me:dawson> read on desktop", 6_000);
        put_msg(&e, "dm1", "d2", "u2", "read on desktop too", 5_000);
        // The desktop read up to d2 (the server's read cursor), then one more arrived.
        let cursor = cl_crypto::time::to_iso(cl_net::api::now_ms() - 4_500);
        e.apply_read_cursor("dm1", &cursor);
        put_msg(&e, "dm1", "d3", "u2", "brand new", 3_000);
        let n = e.take_notifications();
        let dm: Vec<_> = n.iter().filter(|x| x.conversation_id == "dm1").collect();
        assert_eq!(dm.len(), 1);
        assert_eq!(dm[0].lines.iter().map(|l| l.message_id.as_str()).collect::<Vec<_>>(), vec!["d3"]);
        assert!(!dm[0].is_mention, "the read ping must not count");
        // The whole conversation read elsewhere: nothing.
        let e2 = engine();
        let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 60_000);
        e2.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Sage".into()), other_user_id: Some("u2".into()), created_at: at, last_order_at: None, hidden_at: None })).unwrap();
        put_msg(&e2, "dm1", "d1", "u2", "hello", 6_000);
        e2.apply_read_cursor("dm1", &cl_crypto::time::to_iso(cl_net::api::now_ms()));
        assert!(e2.take_notifications().iter().all(|x| x.conversation_id != "dm1"));
    }

    /// ios-double-notif: a wake pass (`handle_wake`) and the socket's `MessagesChanged` (`onForegroundMessages`) both call
    /// `take_notifications`, from two threads. The notified cursor was read, and written ~100 lines later, with nothing between: both
    /// passes read the OLD cursor, both built the same banner, both posted it ("every notification twice" on iPhone).
    /// One message must come out of exactly one pass, however many race.
    #[test]
    fn concurrent_passes_announce_a_message_once() {
        for round in 0..20 {
            let e = engine();
            let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 60_000);
            e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Sage".into()), other_user_id: Some("u2".into()), created_at: at, last_order_at: None, hidden_at: None })).unwrap();
            put_msg(&e, "dm1", "d1", "u2", "hello", 2_000);
            let gate = std::sync::Arc::new(std::sync::Barrier::new(6));
            let hs: Vec<_> = (0..6).map(|_| { let e = e.clone(); let g = gate.clone(); std::thread::spawn(move || { g.wait(); e.take_notifications().into_iter().filter(|x| x.conversation_id == "dm1").count() }) }).collect();
            let total: usize = hs.into_iter().map(|h| h.join().unwrap()).sum();
            assert_eq!(total, 1, "round {round}: one message, one announcement");
        }
    }

    /// Same race, server-channel half (`take_channel_notifications` reads its own `channel_notified_at` cursor and writes it later).
    #[test]
    fn concurrent_passes_announce_a_channel_message_once() {
        for round in 0..20 {
            let e = engine();
            e.clear_channel_counts(CID);
            put_msg(&e, CID, "n1", "u2", "hello channel", 2_000);
            e.patch_channel(SID, CID, |c| { c.unread = 1; c.mentions = 0; });
            let gate = std::sync::Arc::new(std::sync::Barrier::new(6));
            let hs: Vec<_> = (0..6).map(|_| { let e = e.clone(); let g = gate.clone(); std::thread::spawn(move || { g.wait(); e.take_notifications().into_iter().filter(|x| x.conversation_id == CID).count() }) }).collect();
            let total: usize = hs.into_iter().map(|h| h.join().unwrap()).sum();
            assert_eq!(total, 1, "round {round}: one channel message, one announcement");
        }
    }

    /// perf-1: `take_notifications` skips a chat whose newest message is not past its notified cursor (one lookup instead of loading 50
    /// messages); it must never swallow a message that arrives afterwards.
    #[test]
    fn a_chat_with_nothing_new_is_skipped_but_a_later_message_still_rings() {
        let e = engine();
        let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 60_000);
        e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "dm1".into(), kind: "dm".into(), title: Some("Sage".into()), other_user_id: Some("u2".into()), created_at: at, last_order_at: None, hidden_at: None })).unwrap();
        put_msg(&e, "dm1", "d1", "u2", "first", 6_000);
        let n = e.take_notifications();
        assert_eq!(n.iter().filter(|x| x.conversation_id == "dm1").count(), 1, "the first message rings");
        for _ in 0..3 { assert!(e.take_notifications().iter().all(|x| x.conversation_id != "dm1"), "nothing new: nothing built"); }
        put_msg(&e, "dm1", "d2", "u2", "second", 1_000);
        let n = e.take_notifications();
        let dm: Vec<_> = n.iter().filter(|x| x.conversation_id == "dm1").collect();
        assert_eq!(dm.len(), 1, "a message that arrives after the skip rings");
        assert_eq!(dm[0].count, 1);
        assert_eq!(dm[0].lines.last().map(|l| l.message_id.as_str()), Some("d2"));
    }

    /// late-notif: a late wake whose read-cursor refresh failed must not announce an hour-old message (another device may have read it); a
    /// fresh one still rings; once the cursors are read the old one is judged on its merits (read -> never; unread -> rings, late but real).
    #[test]
    fn an_old_message_is_withheld_while_the_read_cursors_are_unverified() {
        let e = engine();
        let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 7_200_000);
        for id in ["old", "fresh"] {
            e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: id.into(), kind: "dm".into(), title: Some(id.into()), other_user_id: Some("u2".into()), created_at: at.clone(), last_order_at: None, hidden_at: None })).unwrap();
        }
        put_msg(&e, "old", "o1", "u2", "an hour ago", 3_600_000);
        put_msg(&e, "fresh", "f1", "u2", "just now", 5_000);
        e.read_state_unverified.store(true, std::sync::atomic::Ordering::SeqCst);
        let n = e.take_notifications();
        assert!(n.iter().all(|x| x.conversation_id != "old"), "old + unverified: withheld");
        assert!(n.iter().any(|x| x.conversation_id == "fresh"), "a recent message still rings while unverified");
        // The withheld chat consumed nothing: verified and still unread, it rings.
        e.read_state_unverified.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(e.take_notifications().iter().any(|x| x.conversation_id == "old"), "verified and unread: a late but real message rings");
        // Same again, but the other device read it meanwhile: the cursor arrives, nothing rings.
        put_msg(&e, "old", "o2", "u2", "another", 3_500_000);
        e.read_state_unverified.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(e.take_notifications().iter().all(|x| x.conversation_id != "old"));
        e.apply_read_cursor("old", &cl_crypto::time::to_iso(cl_net::api::now_ms()));
        e.read_state_unverified.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(e.take_notifications().iter().all(|x| x.conversation_id != "old"), "read elsewhere: never rings");
    }

    /// perf-2: the one-statement candidate list is exactly the conversations the old per-chat checks (`unread_count == 0` -> skip; then the
    /// perf-1 cursor skip) let through, in the same order, over every combination of unread / cursor / hidden / call bar / placeholder / deleted.
    #[test]
    fn candidate_equals_the_old_per_chat_checks() {
        let e = engine();
        let base = cl_net::api::now_ms() - 3_600_000;
        let iso = |ms: i64| cl_crypto::time::to_iso(base + ms);
        let mut n = 0;
        // unread kind x read cursor x notified cursor x newest-visible shape.
        for (ui, unread_kind) in ["none", "theirs", "mine", "call_key", "placeholder", "deleted"].iter().enumerate() {
            for read in [None, Some(500), Some(5_000)] {
                for cursor in [None, Some(""), Some("old"), Some("equal"), Some("future")] {
                    n += 1;
                    let id = format!("c{n:03}");
                    e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: id.clone(), kind: "dm".into(), title: Some(id.clone()), other_user_id: Some("u2".into()),
                        created_at: iso(0), last_order_at: Some(iso(10 + (n as i64 % 7) * 50 - (ui as i64))), hidden_at: if n % 11 == 0 { Some(iso(1)) } else { None } }).unwrap());
                    let mk = |mid: &str, author: &str, kind: &str, at: i64, placeholder: bool, deleted: bool| e.with_store(|s| repo::insert_message(s.conn(), &repo::Message {
                        id: format!("{id}-{mid}"), conversation_id: id.clone(), author_user_id: Some(author.into()), author_device_id: None, kind: kind.into(), content_json: "{}".into(),
                        body_text: Some("x".into()), sent_at: iso(at), order_at: iso(at), status: "received".into(), edited_at: None, deleted, placeholder, saved: false, reply_to_id: None }).unwrap());
                    mk("a", "me", "text", 100, false, false);
                    match *unread_kind {
                        "theirs" => { mk("b", "u2", "text", 1_000, false, false); },
                        "mine" => { mk("b", "me", "text", 1_000, false, false); },
                        "call_key" => { mk("b", "u2", "call_key", 1_000, false, false); },
                        "placeholder" => { mk("b", "u2", "text", 1_000, true, false); },
                        "deleted" => { mk("b", "u2", "text", 1_000, false, true); },
                        _ => {}
                    }
                    if let Some(r) = read { e.apply_read_cursor(&id, &iso(r)); }
                    let newest = e.with_read(|s| repo::newest_message(s.conn(), &id)).ok().flatten().map(|(_, at)| at);
                    let v = match cursor { None => None, Some("") => Some(String::new()), Some("old") => Some(iso(-50)), Some("equal") => newest.clone(), _ => Some(iso(9_000)) };
                    if let Some(v) = v { e.with_store(|s| repo::meta_set(s.conn(), &format!("notified_at:{id}"), &v)).unwrap(); }
                }
            }
        }
        let me = e.user_id().unwrap_or_default();
        let old: Vec<String> = e.with_read(|s| repo::conversations(s.conn())).unwrap().into_iter().filter(|c| {
            if e.unread_count(&c.id) == 0 { return false; }
            let since = e.with_read(|s| repo::meta_get(s.conn(), &format!("notified_at:{}", c.id))).ok().flatten().unwrap_or_default();
            !(!since.is_empty() && e.with_read(|s| repo::newest_message(s.conn(), &c.id)).ok().flatten().is_some_and(|(_, at)| at <= since))
        }).map(|c| c.id).collect();
        let new = e.with_read(|s| repo::notify_candidates(s.conn(), &me)).unwrap();
        assert!(old.len() >= 6 && old.len() < n, "the fixture must exercise both outcomes ({} of {n})", old.len());
        assert_eq!(new, old, "same chats, same order");
    }

    /// perf-2: when `take_channel_notifications` skips a channel without loading its rows, the full scan would also have built no banner and
    /// left the cursor where it is. Checked over every mix of authors in the newest rows, placeholders, blocked people, and cursor values
    /// against a model of the full scan; then end to end: the skip case still rings for a later message and a cursor that is NOT the newest
    /// is still moved by the long path.
    #[test]
    fn channel_skip_equals_the_full_scan() {
        // Model of the code the skip bypasses: (banner, cursor after).
        fn full_scan(rows: &[(i64, &str, bool)], since: Option<i64>, me: &str, blocked: &[&str]) -> (bool, Option<i64>) {
            let theirs: Vec<_> = rows.iter().filter(|(_, a, ph)| !ph && !a.is_empty() && *a != me && !blocked.contains(a)).collect();
            let Some(newest) = theirs.last() else { return (false, since) };
            let eff = since.unwrap_or(i64::MIN + 1);
            let fresh = theirs.iter().filter(|(at, _, _)| *at > eff).count();
            (fresh > 0, Some(newest.0))
        }
        fn skip(rows: &[(i64, &str, bool)], since: Option<i64>, me: &str, blocked: &[&str]) -> bool {
            // newest_others_in_window, newest first, then the blocked filter, exactly as the code does.
            let others: Vec<_> = rows.iter().rev().filter(|(_, a, ph)| !ph && !a.is_empty() && *a != me).collect();
            match others.iter().find(|(_, a, _)| !blocked.contains(a)) { None => true, Some((at, _, _)) => since == Some(*at) }
        }
        let authors = ["me", "u2", "u3", "pest"];
        let mut checked = 0;
        let mut skipped = 0;
        for mask in 0..4u32.pow(5) {
            let rows: Vec<(i64, &str, bool)> = (0..5).map(|i| (100 + i as i64 * 10, authors[((mask / 4u32.pow(i)) % 4) as usize], (mask + i) % 7 == 0)).collect();
            for since in [None, Some(95), Some(100), Some(120), Some(140), Some(141)] {
                for blocked in [&[][..], &["pest"][..], &["u2", "u3"][..]] {
                    checked += 1;
                    if skip(&rows, since, "me", blocked) {
                        skipped += 1;
                        let (banner, cursor) = full_scan(&rows, since, "me", blocked);
                        assert!(!banner, "skipped but the full scan would ring: {rows:?} since {since:?} blocked {blocked:?}");
                        assert_eq!(cursor, since, "skipped but the full scan would move the cursor: {rows:?} since {since:?}");
                    }
                }
            }
        }
        assert!(skipped > 1000 && skipped < checked, "both outcomes exercised ({skipped}/{checked})");

        // End to end.
        let e = engine();
        e.clear_channel_counts(CID);
        put_msg(&e, CID, "s1", "u2", "first", 5_000);
        e.patch_channel(SID, CID, |c| { c.unread = 1; });
        assert_eq!(e.take_channel_notifications().len(), 1, "the first message rings");
        let cursor = e.with_read(|s| repo::meta_get(s.conn(), &notified_key(CID))).unwrap();
        for _ in 0..3 { assert!(e.take_channel_notifications().is_empty(), "nothing new: skipped"); }
        assert_eq!(e.with_read(|s| repo::meta_get(s.conn(), &notified_key(CID))).unwrap(), cursor, "the skip leaves the cursor alone");
        put_msg(&e, CID, "s2", "u2", "second", 1_000);
        e.patch_channel(SID, CID, |c| { c.unread = 2; });
        let n = e.take_channel_notifications();
        assert_eq!(n.len(), 1, "a later message rings");
        assert_eq!(n[0].count, 1);
        // A cursor ahead of the newest message is moved back by the long path, as before.
        e.with_store(|s| repo::meta_set(s.conn(), &notified_key(CID), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 600_000))).unwrap();
        assert!(e.take_channel_notifications().is_empty());
        assert_eq!(e.with_read(|s| repo::meta_get(s.conn(), &notified_key(CID))).unwrap().as_deref(), Some(n_order_at(&e, "s2").as_str()), "not equal to the newest: the full scan still runs and sets it");
    }

    fn n_order_at(e: &Engine, id: &str) -> String {
        e.with_read(|s| s.conn().query_row("SELECT order_at FROM messages WHERE id = ?1", [id], |r| r.get::<_, String>(0))).unwrap()
    }

    #[test]
    fn no_banner_is_built_while_the_read_state_is_pending() {
        let e = engine();
        e.clear_channel_counts(CID);
        put_msg(&e, CID, "x1", "u2", "hello", 1_000);
        e.patch_channel(SID, CID, |c| { c.unread = 1; });
        // A (re)connect / wake begins: hold until the other devices' read state is in.
        e.hold_notifications(60_000);
        assert!(e.take_notifications().is_empty() && e.take_channel_notifications().is_empty(), "held: nothing built, nothing consumed");
        // The refresh finishes (here: offline, so it fails) and always lifts the hold; the banner is still owed.
        let ok = futures_block(e.refresh_read_state());
        assert!(!ok && !e.read_state_fresh(), "offline: reported stale, so the caller re-checks right after");
        assert_eq!(e.take_channel_notifications().len(), 1, "after the hold, the unread message still gets its banner");
    }

    fn futures_block<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f)
    }

    #[test]
    fn banner_author_reads_as_the_server_nickname() {
        let e = engine();
        let roster = Roster {
            members: vec![
                RosterMember { user_id: "u2".into(), username: "alice".into(), nickname: Some("Ali the Great".into()), role_ids: vec![], discriminator: None },
                RosterMember { user_id: "u3".into(), username: "bob".into(), nickname: Some("  ".into()), role_ids: vec![], discriminator: None },
            ],
            roles: vec![], fetched_at: cl_net::api::now_ms(),
        };
        e.with_store(|s| { repo::meta_set(s.conn(), &roster_key(SID), &serde_json::to_string(&roster).unwrap())?; repo::upsert_user(s.conn(), "u3", Some("bob"), None) }).unwrap();
        assert_eq!(e.channel_author_name(SID, Some("u2")), "Ali the Great");
        assert_eq!(e.channel_author_name(SID, Some("u3")), "bob", "a blank nickname falls back to the name");
        assert_eq!(e.channel_author_name(SID, Some("nobody")), "Someone");
        assert_eq!(e.channel_author_name(SID, None), "Someone");
    }

    #[test]
    fn at_everyone_needs_the_permission_and_rides_the_wire() {
        let e = engine();
        e.send_text(CID, "hi <@u:u2:alice> @here").unwrap();
        let sent: Vec<Value> = e.with_store(|s| repo::outbox_due(s.conn(), i64::MAX)).unwrap().iter().map(|o| serde_json::from_str(&o.content_json).unwrap()).collect();
        assert_eq!(sent[0]["mentions"], json!([{"type":"user","id":"u2"},{"type":"here"}]));
        // Without MENTION_EVERYONE the send is refused (desktop blocks it too).
        e.patch_channel_perms_for_test(0);
        assert!(e.send_text(CID, "@everyone").is_err());
        assert!(e.send_text(CID, "plain").is_ok());
    }

    #[test]
    fn live_messages_count_and_notify_by_level() {
        let e = engine();
        e.clear_channel_counts(CID);
        let now = cl_net::api::now_ms();
        let put = |id: &str, text: &str, ago: i64| e.with_store(|s| {
            let at = cl_crypto::time::to_iso(now - ago);
            repo::insert_message(s.conn(), &repo::Message {
                id: id.into(), conversation_id: CID.into(), author_user_id: Some("u2".into()), author_device_id: Some("d".into()),
                kind: "text".into(), content_json: "{}".into(), body_text: Some(text.into()), sent_at: at.clone(), order_at: at,
                status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
            }).unwrap();
        });
        put("m1", "hello", 5_000);
        put("m2", "psst <@u:me:dawson>", 4_000);
        e.count_new_channel_messages(SID, CID, false);
        let c = e.server_layout(SID).unwrap().channels.remove(0);
        assert_eq!((c.unread, c.mentions), (2, 1));
        // Counted once: a re-sync of the same page adds nothing.
        e.count_new_channel_messages(SID, CID, false);
        assert_eq!(e.server_layout(SID).unwrap().channels[0].unread, 2);
        // Notifications: level All pings for both.
        let n = e.take_channel_notifications();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].count, 2);
        assert_eq!(n[0].title, "#general · Srv");
        // The banner knows the server and the channel, and each line its message.
        assert_eq!(n[0].server, Some(crate::push::ServerPlace { server_id: SID.into(), server_name: "Srv".into(), channel_name: "general".into() }));
        assert_eq!(n[0].lines.iter().map(|l| l.message_id.as_str()).collect::<Vec<_>>(), vec!["m1", "m2"]);
        assert_eq!(n[0].lines[1].text, "psst @dawson");
        // Mentions-only: only the mention pings.
        put("m3", "chatter", 3_000);
        put("m4", "again <@u:me:dawson>", 2_000);
        e.set_server_notif_mode(SID, NotifMode::Mentions).unwrap();
        e.count_new_channel_messages(SID, CID, false);
        let n = e.take_channel_notifications();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].count, 1, "only the mention alerts under @mentions-only");
        assert!(n[0].body.contains("again"));
        // The stack keeps the unread pings (the older one too) and leaves the chatter out.
        assert_eq!(n[0].lines.iter().map(|l| l.message_id.as_str()).collect::<Vec<_>>(), vec!["m2", "m4"]);
    }

    // ── timed mute (desktop channelMute.ts): the wake path, counts and badges ──────────────────────────────────

    const CAT: &str = "33333333-3333-4333-8333-333333333333";
    const SUB: &str = "44444444-4444-4444-8444-444444444444";

    /// The fixture's channel placed under a sub-category of a category (the cascade chain), counts zeroed.
    fn nested(e: &Engine) {
        let ch = Channel { channel_id: CID.into(), server_id: SID.into(), kind: "text".into(), name: "general".into(), category_id: Some(SUB.into()), my_permissions: (perm::SEND_MESSAGES).to_string(), ..Default::default() };
        let cats = vec![
            crate::servers::Category { category_id: CAT.into(), name: "Top".into(), kind: "text".into(), ..Default::default() },
            crate::servers::Category { category_id: SUB.into(), name: "Sub".into(), kind: "text".into(), parent_category_id: Some(CAT.into()), ..Default::default() },
        ];
        e.cache_put_pub(&format!("server_layout_v1:{SID}"), &ServerLayout { categories: cats, channels: vec![ch], ..Default::default() }).unwrap();
    }

    fn mute_put_msg(e: &Engine, id: &str, text: &str, ago: i64) {
        let now = cl_net::api::now_ms();
        e.with_store(|s| {
            let at = cl_crypto::time::to_iso(now - ago);
            repo::insert_message(s.conn(), &repo::Message {
                id: id.into(), conversation_id: CID.into(), author_user_id: Some("u2".into()), author_device_id: Some("d".into()),
                kind: "text".into(), content_json: "{}".into(), body_text: Some(text.into()), sent_at: at.clone(), order_at: at,
                status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
            }).unwrap();
        });
    }

    /// One message arrives and the wake-path builders run: (unread, mentions, banners).
    fn arrive(e: &Engine, id: &str, text: &str) -> (u32, u32, usize) {
        mute_put_msg(e, id, text, 1_000);
        e.count_new_channel_messages(SID, CID, false);
        let c = e.server_layout(SID).unwrap().channels.remove(0);
        (c.unread, c.mentions, e.take_channel_notifications().len())
    }

    fn raw_until(e: &Engine, id: &str, until: Option<i64>) {
        let mut m = crate::timed_mute::MuteMap::new();
        m.insert(id.into(), until);
        e.set_setting(crate::timed_mute::SETTING, Some(&crate::timed_mute::serialize(&m))).unwrap();
        e.set_setting("notif.mutes_migrated", Some("1")).unwrap();
    }

    #[test]
    fn a_live_mute_silences_the_wake_path_and_an_expired_one_rings() {
        let now = cl_net::api::now_ms();
        for (scope, until, rings) in [
            (CID, Some(now + 60_000), false), (SUB, Some(now + 60_000), false), (CAT, Some(now + 60_000), false), (SID, Some(now + 60_000), false),
            (CID, None, false),
            // the mute lapsed by the time the push arrived: it rings, whatever the scope
            (CID, Some(now - 1), true), (CAT, Some(now - 1), true), (SID, Some(now - 1), true),
            // a mute on something else never reaches this channel
            ("55555555-5555-4555-8555-555555555555", None, true),
        ] {
            let e = engine();
            nested(&e);
            e.clear_channel_counts(CID);
            raw_until(&e, scope, until);
            let (unread, mentions, banners) = arrive(&e, "m1", "hello there");
            // the unread count is the server's (it counts every message); the PHONE's local count is what the mute zeroes
            assert_eq!(banners, usize::from(rings), "scope {scope} until {until:?}");
            assert_eq!((unread, mentions), (if rings { 1 } else { 0 }, 0), "scope {scope} until {until:?}");
        }
    }

    #[test]
    fn a_direct_mention_gets_through_a_mute_but_everyone_roles_and_keywords_do_not() {
        let e = engine();
        nested(&e);
        e.clear_channel_counts(CID);
        e.set_setting("notif.keywords", Some("deploy")).unwrap();
        raw_until(&e, SID, None);
        assert_eq!(arrive(&e, "m1", "@everyone look"), (0, 0, 0));
        assert_eq!(arrive(&e, "m2", "@here too"), (0, 0, 0));
        assert_eq!(arrive(&e, "m3", "please deploy now"), (0, 0, 0), "a keyword hit is silenced while muted");
        let (u, m, b) = arrive(&e, "m4", "psst <@u:me:dawson>");
        assert_eq!((u, m, b), (0, 1, 1), "a direct mention counts and rings (desktop: still notifies and badges)");
        // not muted: the same keyword and @everyone DO ring
        let e2 = engine();
        nested(&e2);
        e2.clear_channel_counts(CID);
        e2.set_setting("notif.keywords", Some("deploy")).unwrap();
        assert_eq!(arrive(&e2, "m1", "please deploy now").2, 1);
    }

    #[test]
    fn mute_removes_plain_unread_from_the_server_total_but_never_mentions() {
        let e = engine();
        nested(&e);
        e.patch_channel(SID, CID, |c| { c.unread = 4; c.mentions = 0; });
        assert_eq!(e.server_badge(SID), Some((4, false)));
        e.mute_set(CAT, crate::timed_mute::MuteDuration::Hour1).unwrap();
        assert_eq!(e.server_badge(SID), None, "the muted channel's plain unread is not in the server's total");
        assert_eq!(e.channel_badge(SID, CID), None);
        e.patch_channel(SID, CID, |c| { c.mentions = 2; });
        assert_eq!(e.server_badge(SID), Some((2, false)), "mentions are never removed");
        assert_eq!(e.channel_badge(SID, CID), Some((2, false)));
        e.unmute(CAT).unwrap();
        e.patch_channel(SID, CID, |c| { c.mentions = 0; });
        assert_eq!(e.server_badge(SID), Some((4, false)));
    }

    #[test]
    fn set_unmute_and_the_view_round_trip() {
        let e = engine();
        nested(&e);
        let t0 = cl_net::api::now_ms();
        let until = e.mute_set(CAT, crate::timed_mute::MuteDuration::Min15).unwrap().unwrap();
        assert!(until >= t0 + 900_000 && until <= cl_net::api::now_ms() + 900_000);
        assert_eq!(e.mute_state(CAT), Some(Some(until)));
        let v = e.mute_view(SID);
        assert!(!v.server_muted);
        assert_eq!(v.muted_categories, vec![CAT, SUB], "a category mute covers its sub-category");
        assert_eq!(v.muted_channels, vec![CID]);
        assert_eq!(v.own, vec![(CAT.to_owned(), Some(until))]);
        e.mute_set(SID, crate::timed_mute::MuteDuration::Forever).unwrap();
        assert!(e.mute_view(SID).server_muted);
        e.unmute(CAT).unwrap();
        e.unmute(SID).unwrap();
        e.unmute(SID).unwrap();
        assert_eq!(e.mutes().len(), 0);
        assert!(!e.channel_muted(SID, CID));
        // The record keeps TOMBSTONES for what was unmuted (that is what carries an unmute to the other devices); no live mute is exported.
        assert!(crate::timed_mute::parse(e.mutes_backup_blob().as_deref(), cl_net::api::now_ms()).is_empty(), "no live mute exported");
    }

    #[test]
    fn the_old_permanent_channel_mute_migrates_to_until_i_turn_it_back_on() {
        let e = engine();
        e.set_setting(&format!("notif.channel.{CID}"), Some("none")).unwrap();
        e.set_setting("notif.channel.other-chan", Some("mentions")).unwrap();
        assert!(e.channel_muted(SID, CID), "first read migrates");
        assert_eq!(e.mute_state(CID), Some(None));
        assert_eq!(e.channel_notif_override(CID), None, "the old level is cleared");
        assert_eq!(e.channel_notif_override("other-chan"), Some(NotifMode::Mentions), "other levels are untouched");
        // still there after another read, and unmuting really unmutes (the old level does not resurrect it)
        assert!(e.channel_muted(SID, CID));
        e.unmute(CID).unwrap();
        assert!(!e.channel_muted(SID, CID));
        assert_eq!(e.channel_notif_mode(SID, CID), NotifMode::All);
    }

    #[test]
    fn backup_export_matches_desktop_and_a_restore_merges() {
        let now = cl_net::api::now_ms();
        let e = engine();
        // desktop's own output for these records (channelMute.ts serializeMuteMap)
        let desktop = format!(r#"{{"v":1,"mutes":{{"{CID}":{{"until":{}}},"{SID}":{{"until":null}}}}}}"#, now + 3_600_000);
        e.merge_mutes_blob(&desktop).unwrap();
        assert!(e.channel_muted(SID, CID) && e.server_muted(SID));
        let out = e.mutes_backup_blob().unwrap();
        // The export is the v2 record (stamped entries + tombstones, docs/specs/mute-sync.md); what a v1 reader sees (`mutes[id].until`) is desktop's.
        let (o, d) = (serde_json::from_str::<Value>(&out).unwrap(), serde_json::from_str::<Value>(&desktop).unwrap());
        for id in [CID, SID] { assert_eq!(o["mutes"][id]["until"], d["mutes"][id]["until"]); }
        assert_eq!(o["v"], 2);
        assert_eq!(crate::timed_mute::parse(Some(&out), now), crate::timed_mute::parse(Some(&desktop), now), "the v1 parser reads the same live mutes out of both");
        // the phone sets a longer mute on the channel, desktop's backup holds a shorter one: restore keeps the longer
        e.mute_set(CID, crate::timed_mute::MuteDuration::Hour24).unwrap();
        e.merge_mutes_blob(&desktop).unwrap();
        assert!(e.mutes().get(CID).copied().flatten().unwrap() > now + 20 * 3_600_000);
        // and the other direction: what the phone exports parses with desktop's parser rules (v 1, until number|null)
        let v: Value = serde_json::from_str(&e.mutes_backup_blob().unwrap()).unwrap();
        assert_eq!(v["v"], 2, "a superset of v1: `mutes[id].until` as before, plus `at` and `gone`");
        assert!(v["mutes"][CID]["until"].is_i64() && v["mutes"][SID]["until"].is_null());
        // a lapsed record in a backup is dropped, garbage changes nothing
        e.merge_mutes_blob(&format!(r#"{{"v":1,"mutes":{{"zzz":{{"until":{}}}}}}}"#, now - 5)).unwrap();
        e.merge_mutes_blob("garbage").unwrap();
        assert!(!e.mutes().contains_key("zzz"));
    }

    #[test]
    fn expiry_is_judged_when_read_not_when_a_timer_fires() {
        let e = engine();
        nested(&e);
        let now = cl_net::api::now_ms();
        raw_until(&e, CID, Some(now + 300));
        assert!(e.channel_muted(SID, CID));
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!e.channel_muted(SID, CID), "lapsed with no timer involved");
        assert_eq!(e.channel_notif_mode(SID, CID), NotifMode::All);
        // reading wrote nothing: the stored record is untouched (a clock that goes back finds it live again)
        assert!(e.setting(crate::timed_mute::SETTING).unwrap().contains(CID));
    }
}

#[cfg(test)]
mod unread_page_tests {
    //! The unread reconcile and the entry points around it, against a faked API with a real channel key.
    use super::*;
    use crate::key_pacing::tests::{engine_on, serve};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const CH: &str = "c1";

    fn key() -> zeroize::Zeroizing<[u8; 32]> { cl_crypto::blob::generate_file_key() }

    /// One channel row from `u9`, encrypted under `k` for epoch 1.
    fn row(k: &[u8; 32], id: &str, at: &str, content: &str, deleted: bool) -> Value {
        use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
        let identity = cl_crypto::keys::generate_ed25519();
        let w = encrypt_channel_message(k, CH, 1, content, ChannelSender { user_id: Some("u9"), device_id: Some("d9") }, &identity).unwrap();
        json!({ "id": id, "kind": "message", "sender_device_id": "d9", "sender_user_id": "u9",
                "sender_identity_pub_b64": cl_crypto::encoding::b64(identity.verifying_key().as_bytes()),
                "epoch": 1, "nonce_b64": w.nonce_b64, "ciphertext_b64": w.ciphertext_b64, "signature_b64": w.signature_b64, "created_at": at, "deleted": deleted })
    }

    /// `unread_counts[n]` is what the n-th `GET /unread` answers (the last one repeats).
    fn api(page: Value, page_status: u16, unread_counts: Vec<u32>, hits: Arc<AtomicUsize>) -> impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static {
        let n = Arc::new(AtomicUsize::new(0));
        move |m, p, _| {
            if m != "GET" { return (200, "{}".into()); }
            if p.contains("/unread") {
                let i = n.fetch_add(1, Ordering::SeqCst);
                let c = unread_counts[i.min(unread_counts.len() - 1)];
                return (200, json!([{ "channel_id": CH, "unread_count": c }]).to_string());
            }
            if p.ends_with("/servers") { return (200, json!([{ "server_id": "s", "name": "S" }]).to_string()); }
            if p.ends_with("/channels") {
                return (200, json!([{ "channel_id": CH, "kind": "text", "name": "x", "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all" }]).to_string());
            }
            if p.contains("/channels/c1/messages") { hits.fetch_add(1, Ordering::SeqCst); return (page_status, page.to_string()); }
            (200, "[]".into())
        }
    }

    async fn setup(k: &[u8; 32], page: Value, counts: Vec<u32>) -> (Arc<Engine>, Arc<AtomicUsize>) {
        let (e, h, _) = setup_with(k, page, 200, counts).await;
        (e, h)
    }

    async fn setup_with(k: &[u8; 32], page: Value, page_status: u16, counts: Vec<u32>) -> (Arc<Engine>, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), api(page, page_status, counts, hits.clone())).await);
        e.update_keyring(CH, |kr| kr.set(CH, 1, &cl_crypto::encoding::b64(k), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 86_400_000), None).unwrap()).unwrap();
        e.refresh_servers().await.unwrap();
        e.refresh_server_layout("s").await.unwrap();
        (e, hits, log)
    }

    fn unread(e: &Engine) -> u32 { e.server_layout("s").and_then(|l| l.channels.into_iter().find(|c| c.channel_id == CH)).map(|c| c.unread).unwrap() }

    fn gets(log: &Arc<Mutex<Vec<String>>>, needle: &str) -> usize { log.lock().unwrap().iter().filter(|l| l.contains(needle) && l.contains("GET")).count() }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wake_pass_reads_each_servers_counts_once_and_not_its_layout() {
        // battery-2: the wake read every server's layout (categories, channels, unread, dividers) twice. wake-cost: a current cached layout is
        // not re-read at all by a wake; each server's counts are ONE request for the whole pass.
        let k = key();
        let (e, _, log) = setup_with(&k, json!([]), 200, vec![0]).await;
        let (cats, unreads) = (gets(&log, "/categories"), gets(&log, "/servers/s/unread"));
        let began = cl_net::api::now_ms();
        e.refresh_read_state().await;
        e.sync_unread_channels_reusing(Some(began)).await.unwrap();
        assert_eq!(gets(&log, "/categories") - cats, 0, "no layout read for a wake pass: {:?}", log.lock().unwrap());
        assert_eq!(gets(&log, "/servers/s/unread") - unreads, 1, "one counts read for the whole wake pass: {:?}", log.lock().unwrap());
        // The plain sweep (foreground, `engine.rs`) reads the counts again, still not the layout.
        let (cats, unreads) = (gets(&log, "/categories"), gets(&log, "/servers/s/unread"));
        e.sync_unread_channels().await.unwrap();
        assert_eq!(gets(&log, "/categories") - cats, 0);
        assert_eq!(gets(&log, "/servers/s/unread") - unreads, 1, "the plain sweep reads the counts every time");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wake_reads_each_counted_channels_page_once_and_still_delivers_it() {
        // battery-2: the wake pass's layout reads used to start a background reconcile AND the pass ran the same reconcile inline:
        // every counted channel's newest page was read twice per push.
        let k = key();
        let page = json!([row(&k, "m1", "2026-11-16T10:00:00.000Z", r#"{"type":"text","text":"hello channel","client_msg_id":"c-1"}"#, false)]);
        let (e, hits, log) = setup_with(&k, page, 200, vec![0, 1]).await; // setup's own layout read sees nothing unread (no background reconcile)
        let (layouts, unreads, pages) = (gets(&log, "/categories"), gets(&log, "/servers/s/unread"), hits.load(Ordering::SeqCst));
        e.on_wake().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(400)).await; // a stray background reconcile would land by now
        assert_eq!(gets(&log, "/categories") - layouts, 0, "a wake does not read the layout");
        assert_eq!(gets(&log, "/servers/s/unread") - unreads, 1, "one counts read per server per wake");
        assert_eq!(hits.load(Ordering::SeqCst) - pages, 1, "the counted channel's page is read once: {:?}", log.lock().unwrap());
        let got = e.with_store(|s| repo::messages_before(s.conn(), CH, None, 10)).unwrap();
        assert_eq!(got.len(), 1, "and the message is in the store, ready to notify");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_with_nothing_unread_does_not_refetch_its_member_list_on_a_wake() {
        let k = key();
        let (e, _, log) = setup_with(&k, json!([]), 200, vec![0]).await; // nothing unread anywhere
        let members = gets(&log, "/members");
        e.on_wake().await.unwrap();
        assert_eq!(gets(&log, "/members") - members, 0, "no roster read for a quiet server: {:?}", log.lock().unwrap());
        assert_eq!(gets(&log, "/roles"), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_layout_read_from_before_the_wake_began_is_never_reused() {
        // A message may have arrived after that read: a wake must ask the server again (a slow read of this pass that has not landed
        // counts as "not read yet", too).
        let k = key();
        let (e, _, log) = setup_with(&k, json!([]), 200, vec![0]).await;
        let before = gets(&log, "/servers/s/unread");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        e.sync_unread_channels_reusing(Some(cl_net::api::now_ms())).await.unwrap();
        assert_eq!(gets(&log, "/servers/s/unread") - before, 1, "setup's read predates this wake: read again");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_sent_and_deleted_message_is_lowered_to_nothing_when_the_server_count_is_unchanged() {
        let k = key();
        let page = json!([
            row(&k, "m1", "2026-11-16T10:00:00.000Z", r#"{"type":"text","text":"ghost","client_msg_id":"c-1"}"#, true),
            row(&k, "d1", "2026-11-16T10:00:01.000Z", r#"{"type":"delete","target_id":"c-1"}"#, false),
        ]);
        let (e, _) = setup(&k, page, vec![0, 2]).await; // setup's own layout read sees nothing unread (no background reconcile)
        e.sync_unread_channels().await.unwrap();
        assert_eq!(unread(&e), 0, "the server counted the tombstone and the delete row; neither is a new message");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_layout_read_that_brings_the_raw_count_back_is_re_derived_in_the_background() {
        let k = key();
        let page = json!([
            row(&k, "m1", "2026-11-16T10:00:00.000Z", r#"{"type":"text","text":"ghost","client_msg_id":"c-1"}"#, true),
            row(&k, "d1", "2026-11-16T10:00:01.000Z", r#"{"type":"delete","target_id":"c-1"}"#, false),
        ]);
        let (e, _) = setup(&k, page, vec![0, 2]).await;
        e.sync_unread_channels().await.unwrap();
        assert_eq!(unread(&e), 0);
        note_reconcile_started(&e.stamp_key("s"), 0); // twenty seconds later
        e.refresh_server_layout("s").await.unwrap(); // the UI re-reads the layout: the server's raw 2 is back...
        for _ in 0..100 { if unread(&e) == 0 { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
        assert_eq!(unread(&e), 0, "...and is lowered again by the background reconcile");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_real_message_that_arrived_after_the_count_is_never_hidden() {
        // The review's H1: the last row from someone else is a reaction; one real message is unread. The count moved (1 -> 2)
        // between the layout read and the check after the page, so nothing may be lowered.
        let k = key();
        let page = json!([
            row(&k, "m1", "2026-11-16T10:00:00.000Z", r#"{"type":"text","text":"real","client_msg_id":"c-1"}"#, false),
            row(&k, "r1", "2026-11-16T10:00:01.000Z", r#"{"type":"reaction","target_id":"c-1","emoji":"x","action":"add"}"#, false),
        ]);
        let (e, _) = setup(&k, page, vec![0, 1, 2]).await; // setup's layout read, the sweep's, the check after the page
        e.sync_unread_channels().await.unwrap();
        assert!(unread(&e) >= 1, "the badge must not be lowered when the server's number moved: {}", unread(&e));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_layout_refresh_alone_never_lowers_a_count_from_an_old_verdict() {
        let k = key();
        let (e, _) = setup(&k, json!([]), vec![1]).await;
        // A verdict from an older page (or one that was fresh long ago) must not be applied by a plain layout read.
        remember_unread_tail(&e.stamp_key(CH), vec![true, false], 1);
                e.refresh_server_layout("s").await.unwrap();
        assert_eq!(unread(&e), 1, "a plain layout refresh keeps the server's count");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_newest_page_read_leaves_a_verdict() {
        let k = key();
        let page = json!([row(&k, "m1", "2026-11-16T10:00:00.000Z", r#"{"type":"text","text":"a","client_msg_id":"c-1"}"#, false)]);
        let (e, _) = setup(&k, page, vec![0]).await;
        remember_unread_tail(&e.stamp_key(CH), vec![false, false, false], 1); // stale
        // A heal by ids and an inline single row are not newest pages: the old verdict must be untouched.
        e.ingest_live_channel_message("s", &json!({ "channel_id": CH, "message_id": "inline-1", "sender_device_id": "d9", "sender_user_id": "u9",
            "epoch": 1, "nonce_b64": "AAAA", "ciphertext_b64": "AAAA", "signature_b64": "AAAA", "created_at": "2026-11-16T10:00:09.000Z" })).await.unwrap();
        assert_eq!(tails().lock().unwrap().get(&e.stamp_key(CH)).map(|(t, at)| (t.len(), *at)), Some((3, 1)), "an inline row did not replace the verdict");
        e.sync_channel("s", CH, None).await.unwrap(); // the newest page
        let (t, at) = tails().lock().unwrap().get(&e.stamp_key(CH)).cloned().unwrap();
        assert_eq!(t, vec![true]);
        assert!(at > 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_page_read_falls_back_to_the_message_the_event_carries() {
        // A member without Read Message History gets a 403 for the page: the live event is the only way they see anything.
        let k = key();
        let (e, hits, _) = setup_with(&k, json!({}), 403, vec![0]).await;
        let mut m = row(&k, "ev-1", "2026-11-16T10:00:05.000Z", r#"{"type":"text","text":"live","client_msg_id":"c-9"}"#, false);
        let data = { let o = m.as_object_mut().unwrap(); o.insert("channel_id".into(), CH.into()); o.insert("server_id".into(), "s".into()); o.insert("message_id".into(), "ev-1".into()); m.clone() };
        assert!(e.on_server_event("channel:message_new", &data));
        for _ in 0..100 {
            if e.with_store(|s| repo::messages_before(s.conn(), CH, None, 10)).unwrap().iter().any(|r| r.body_text.as_deref() == Some("live")) { break; }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(hits.load(Ordering::SeqCst) >= 1, "the page route was tried first");
        let rows = e.with_store(|s| repo::messages_before(s.conn(), CH, None, 10)).unwrap();
        assert!(rows.iter().any(|r| r.body_text.as_deref() == Some("live")), "the inline message was ingested after the 403: {rows:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn coming_back_to_the_foreground_pulls_keys_asks_for_missing_channels_and_reconciles_counts() {
        let k = key();
        let (e, _, log) = setup_with(&k, json!([]), 200, vec![0]).await;
        // The layout lists epoch 1 for the channel; this device holds a DIFFERENT, older state: drop the key so it is missing.
        e.update_keyring(CH, |kr| *kr = cl_crypto::channel::keyring::ChannelKeyring::new()).unwrap();
        let count = |needle: &str| log.lock().unwrap().iter().filter(|l| l.contains(needle)).count();
        tokio::time::sleep(std::time::Duration::from_millis(800)).await; // let the setup's own spawned pulls settle
        let (p0, l0, u0, k0) = (count("channel-keys/pending"), count("/categories"), count("/unread"), count("key-request"));
        e.nudge();
        for _ in 0..100 {
            if count("channel-keys/pending") > p0 && count("/unread") > u0 && count("key-request") > k0 { break; }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(count("channel-keys/pending") > p0, "keys distributed while away are pulled");
        // wake-cost: the channel list itself is re-read only when the cached one is old or flagged; the key plan runs from the cached layout.
        assert_eq!(count("/categories"), l0, "a current cached layout is not re-read on every return");
        assert!(count("key-request") > k0, "and a channel whose latest epoch is not held is asked for (the layout event may have been missed)");
        assert!(count("/unread") > u0, "and the counts are reconciled");
    }

    // ── channel delivery: what a phone shows after a cold start, a reconnect, a missing key, a failed count ─────────────

    fn nowiso(back_s: i64) -> String { cl_crypto::time::to_iso(cl_net::api::now_ms() - back_s * 1000) }
    fn three(k: &[u8; 32]) -> Value {
        json!([
            row(k, "m1", &nowiso(30), r#"{"type":"text","text":"hello there","client_msg_id":"c-1"}"#, false),
            row(k, "m2", &nowiso(20), r#"{"type":"text","text":"hey <@u:user-a:Me> look at this","client_msg_id":"c-2"}"#, false),
            row(k, "m3", &nowiso(10), r#"{"type":"text","text":"and this","client_msg_id":"c-3"}"#, false),
        ])
    }
    fn badge(e: &Engine) -> Option<(u32, bool)> { e.channel_badge("s", CH) }
    fn forget_key(e: &Engine) { e.update_keyring(CH, |kr| *kr = cl_crypto::channel::keyring::ChannelKeyring::new()).unwrap(); }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cold_start_shows_the_servers_unread_and_finds_the_mention() {
        let k = key();
        let (e, _) = setup(&k, three(&k), vec![0, 3]).await; // the cached layout knew nothing
        e.sync_unread_channels().await.unwrap();
        assert_eq!(unread(&e), 3);
        assert_eq!(badge(&e), Some((1, false)), "the mention is the badge");
        let c = e.server_layout("s").unwrap().channels.remove(0);
        assert_eq!((c.unread, c.mentions), (3, 1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_that_cannot_be_decrypted_is_still_news_and_a_possible_mention_in_quiet_modes() {
        for mode in [NotifMode::All, NotifMode::Mentions, NotifMode::None] {
            let k = key();
            let (e, _) = setup(&k, three(&k), vec![0, 3]).await;
            forget_key(&e); // the key never reached this phone
            e.set_channel_notif_override(CH, Some(mode)).unwrap();
            e.sync_unread_channels().await.unwrap();
            assert_eq!(unread(&e), 3, "{mode:?}: the server's count is not undone by being unable to read");
            let b = badge(&e);
            assert!(b.is_some(), "{mode:?}: an indicator must never depend on decrypting, got {b:?}");
            if mode == NotifMode::All { assert_eq!(b, Some((3, false)), "plain count, not a red mention for every unreadable row"); }
            else { assert_eq!(b.map(|x| x.1), Some(false), "{mode:?}: shown as a possible mention (the loud form)"); }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_unread_fetch_never_wipes_the_counts() {
        let k = key();
        let calls = Arc::new(AtomicUsize::new(0));
        let c2 = calls.clone();
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log, move |m, p, _| {
            if m != "GET" { return (200, "{}".into()); }
            if p.contains("/unread") { return if c2.fetch_add(1, Ordering::SeqCst) == 0 { (200, json!([{ "channel_id": CH, "unread_count": 4 }]).to_string()) } else { (500, "{}".into()) }; }
            if p.ends_with("/servers") { return (200, json!([{ "server_id": "s", "name": "S" }]).to_string()); }
            if p.ends_with("/channels") { return (200, json!([{ "channel_id": CH, "kind": "text", "name": "x", "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all" }]).to_string()); }
            (200, "[]".into())
        }).await);
        let _ = &k;
        e.refresh_servers().await.unwrap();
        e.refresh_server_layout("s").await.unwrap();
        assert_eq!(unread(&e), 4);
        e.refresh_server_layout("s").await.unwrap(); // the count call fails (a throttle, a 5xx, a timeout)
        assert_eq!(unread(&e), 4, "a failed fetch is not 'nothing is unread'");
        assert!(crate::diagnostics::delivery_entries().iter().any(|d| d.kind == "unread_fetch"), "and it leaves a diagnostics line");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_socket_that_comes_back_re_reads_the_counts_and_finds_the_mention_without_opening_anything() {
        use cl_net::gateway::{ConnState, GatewayEvent};
        let k = key();
        let (e, _) = setup(&k, three(&k), vec![0, 3]).await;
        e.on_gateway_event(GatewayEvent::State(ConnState::Open));
        for _ in 0..150 { if unread(&e) == 3 && e.server_layout("s").unwrap().channels[0].mentions == 1 { break; } tokio::time::sleep(std::time::Duration::from_millis(100)).await; }
        let c = e.server_layout("s").unwrap().channels.remove(0);
        assert_eq!((c.unread, c.mentions), (3, 1), "reconnect raises the badge and finds the mention without opening the channel");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn opening_a_channel_whose_badge_was_behind_leaves_a_diagnostics_line() {
        let k = key();
        let (e, _) = setup(&k, three(&k), vec![0]).await; // the badge said nothing
        e.mark_channel_read(CH); // the person opens it
        e.sync_channel("s", CH, None).await.unwrap(); // ...and three messages are there
        assert!(crate::diagnostics::delivery_entries().iter().any(|d| d.kind == "unread_gap" && d.message.contains("3 new") && d.message.contains("said 0")),
            "{:?}", crate::diagnostics::delivery_entries().iter().filter(|d| d.kind == "unread_gap").collect::<Vec<_>>());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn opening_a_muted_channel_is_not_a_badge_gap() {
        // A muted channel shows no plain-unread badge BY DESIGN and the live path never counts it, so "the badge said 0" is the
        // expected state there, not a stale one.
        let k = key();
        let (e, _) = setup(&k, three(&k), vec![0]).await;
        e.mute_set(CH, crate::timed_mute::MuteDuration::Hour1).unwrap();
        e.mark_channel_read(CH);
        e.sync_channel("s", CH, None).await.unwrap();
        // (the page read already ran note_open_reveal and consumed the baseline: re-arm it to read the verdict)
        e.mark_channel_read(CH);
        assert_eq!(e.note_open_reveal(CH, 3), None, "a muted channel must not be reported as an unread gap");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unmuted_gap_names_the_level_and_the_fetch_state() {
        let k = key();
        let (e, _) = setup(&k, three(&k), vec![0]).await;
        e.set_setting(&format!("notif.channel.{CH}"), Some("mentions")).unwrap();
        note_unread_fetch(&e.stamp_key("s"), false);
        e.mark_channel_read(CH);
        let line = e.note_open_reveal(CH, 58).expect("an @mentions-only channel still draws a quiet count: 0 vs 58 is a gap");
        assert!(line.contains("revealed 58") && line.contains("said 0") && line.contains("level mentions") && line.contains("fetch failed"), "{line}");
    }

    #[test]
    fn the_gap_verdict_by_level() {
        assert_eq!(unread_gap_line(58, 0, "none", false), None, "muted / nothing: no badge by design");
        assert_eq!(unread_gap_line(3, 3, "all", false), None, "the badge was right");
        assert_eq!(unread_gap_line(2, 5, "all", false), None, "the badge said more");
        assert!(unread_gap_line(1, 0, "all", true).unwrap().contains("level all, the last unread fetch failed"));
        assert!(unread_gap_line(1, 0, "mentions", false).is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_live_message_without_a_key_still_raises_the_badge() {
        let k = key();
        let (e, _, _) = setup_with(&k, json!({}), 403, vec![0]).await;
        forget_key(&e);
        let mut m = row(&k, "ev-9", &nowiso(1), r#"{"type":"text","text":"hi","client_msg_id":"c-9"}"#, false);
        let data = { let o = m.as_object_mut().unwrap(); o.insert("channel_id".into(), CH.into()); o.insert("server_id".into(), "s".into()); o.insert("message_id".into(), "ev-9".into()); m.clone() };
        assert!(e.on_server_event("channel:message_new", &data));
        for _ in 0..100 { if unread(&e) >= 1 { break; } tokio::time::sleep(std::time::Duration::from_millis(100)).await; }
        assert_eq!(unread(&e), 1, "an unreadable live message is counted (it used to be skipped as a placeholder)");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_server_does_not_stop_the_other_servers_counts_from_loading_at_start() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log, move |m, p, _| {
            if m != "GET" { return (200, "{}".into()); }
            if p.ends_with("/servers") { return (200, json!([{ "server_id": "s1", "name": "A" }, { "server_id": "s2", "name": "B" }]).to_string()); }
            let sid = if p.contains("/servers/s1/") { "s1" } else { "s2" };
            if p.contains("/unread") {
                if sid == "s1" { std::thread::sleep(std::time::Duration::from_millis(4_600)); } // a slow first server (the 4 s budget is gone)
                return (200, json!([{ "channel_id": format!("{sid}-c"), "unread_count": 2 }]).to_string());
            }
            if p.ends_with("/channels") { return (200, json!([{ "channel_id": format!("{sid}-c"), "kind": "text", "name": "x", "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all" }]).to_string()); }
            (200, "[]".into())
        }).await);
        e.refresh_servers().await.unwrap();
        let ok = e.refresh_read_state().await;
        assert!(!ok, "the budget ran out waiting for the slow server");
        let n = |sid: &str| e.server_layout(sid).and_then(|l| l.channels.first().map(|c| c.unread)).unwrap_or(0);
        assert_eq!(n("s2"), 2, "the other server's counts were not dropped with the cancelled wait");
        for _ in 0..100 { if n("s1") == 2 { break; } tokio::time::sleep(std::time::Duration::from_millis(100)).await; }
        assert_eq!(n("s1"), 2, "and the slow one still lands when it answers");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_live_message_in_the_foreground_gets_its_banner_pass_after_the_unread_is_counted() {
        // The host builds banners on `MessagesChanged`. The page sync emits it before the live count raises `unread`; a banner
        // needs `unread > 0`, so without a second emit a foreground message never rang until something else happened.
        let k = key();
        let page = json!([row(&k, "lv1", &nowiso(1), r#"{"type":"text","text":"ping <@u:user-a:Me>","client_msg_id":"c-lv"}"#, false)]);
        let (e, _) = setup(&k, page, vec![0]).await;
        let mut rx = e.subscribe();
        let mut data = json!({ "channel_id": CH, "server_id": "s", "message_id": "lv1", "sender_user_id": "u9" });
        data["created_at"] = nowiso(1).into();
        assert!(e.on_server_event("channel:message_new", &data));
        for _ in 0..80 { if unread(&e) == 1 { break; } tokio::time::sleep(std::time::Duration::from_millis(100)).await; }
        assert_eq!(unread(&e), 1);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        // The order the host sees: the badge went up (ServersChanged), and a `MessagesChanged` must come AFTER it.
        let mut order: Vec<&'static str> = Vec::new();
        while let Ok(ev) = rx.try_recv() { match ev { crate::engine::EngineEvent::MessagesChanged(_) => order.push("M"), crate::engine::EngineEvent::ServersChanged => order.push("S"), _ => {} } }
        let last_s = order.iter().rposition(|x| *x == "S").expect("the count raised the badge");
        assert!(order.iter().rposition(|x| *x == "M").is_some_and(|m| m > last_s), "no banner pass after the count was raised: {order:?}");
        // And that pass finds the message to ring for.
        assert_eq!(e.take_channel_notifications().len(), 1, "a banner for the live message");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_live_message_in_a_channel_the_layout_does_not_know_yet_still_gets_a_badge() {
        let k = key();
        let page = json!([row(&k, "nc1", &nowiso(1), r#"{"type":"text","text":"first","client_msg_id":"c-nc"}"#, false)]);
        let (e, _) = setup(&k, page, vec![0, 1]).await;
        // The cached layout predates the channel: drop it from the cache.
        let mut l = e.server_layout("s").unwrap();
        l.channels.clear();
        e.cache_put_pub("server_layout_v1:s", &l).unwrap();
        let mut data = json!({ "channel_id": CH, "server_id": "s", "message_id": "nc1", "sender_user_id": "u9" });
        data["created_at"] = nowiso(1).into();
        assert!(e.on_server_event("channel:message_new", &data));
        for _ in 0..80 { if e.server_layout("s").is_some_and(|l| l.channels.iter().any(|c| c.unread == 1)) { break; } tokio::time::sleep(std::time::Duration::from_millis(100)).await; }
        assert_eq!(e.server_layout("s").unwrap().channels.iter().find(|c| c.channel_id == CH).map(|c| c.unread), Some(1), "counted once (the layout's own count), not dropped and not doubled");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_read_on_another_device_never_swallows_a_message_that_came_in_after_it() {
        const U: &str = "11111111-1111-4111-8111-111111111111";
        const SV: &str = "22222222-2222-4222-8222-222222222222";
        let k = key();
        let t1 = nowiso(30); let t2 = nowiso(10);
        let counts = Arc::new(AtomicUsize::new(0));
        let c2 = counts.clone();
        let log = Arc::new(Mutex::new(vec![]));
        let (t1c, t2c, kk) = (t1.clone(), t2.clone(), *k);
        let e = engine_on(serve(log, move |m, p, _| {
            if m != "GET" { return (200, "{}".into()); }
            if p.contains("/unread") { c2.fetch_add(1, Ordering::SeqCst); return (200, json!([{ "channel_id": U, "unread_count": 1 }]).to_string()); }
            if p.ends_with("/servers") { return (200, json!([{ "server_id": SV, "name": "S" }]).to_string()); }
            if p.ends_with("/channels") { return (200, json!([{ "channel_id": U, "kind": "text", "name": "x", "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all" }]).to_string()); }
            if p.contains("/messages") {
                use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
                let mk = |id: &str, at: &str, text: &str| { let identity = cl_crypto::keys::generate_ed25519();
                    let w = encrypt_channel_message(&kk, U, 1, &format!(r#"{{"type":"text","text":"{text}","client_msg_id":"c-{id}"}}"#), ChannelSender { user_id: Some("u9"), device_id: Some("d9") }, &identity).unwrap();
                    json!({ "id": id, "kind": "message", "sender_device_id": "d9", "sender_user_id": "u9", "sender_identity_pub_b64": cl_crypto::encoding::b64(identity.verifying_key().as_bytes()), "epoch": 1,
                            "nonce_b64": w.nonce_b64, "ciphertext_b64": w.ciphertext_b64, "signature_b64": w.signature_b64, "created_at": at, "deleted": false }) };
                return (200, json!([mk("r2", &t2c, "later"), mk("r1", &t1c, "early")]).to_string());
            }
            (200, "[]".into())
        }).await);
        e.update_keyring(U, |kr| kr.set(U, 1, &cl_crypto::encoding::b64(&k[..]), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 86_400_000), None).unwrap()).unwrap();
        e.refresh_servers().await.unwrap();
        e.refresh_server_layout(SV).await.unwrap();
        e.sync_channel(SV, U, None).await.unwrap(); // both messages are stored
        let unread = |e: &Engine| e.server_layout(SV).unwrap().channels[0].unread;
        e.patch_channel(SV, U, |c| c.unread = 2);
        // The desktop read up to between them; the event reaches the phone after the later message was counted.
        let between = cl_crypto::time::to_iso(cl_crypto::time::parse_iso_ms(&t1).unwrap() + 5_000);
        e.on_channel_read_event(&json!({ "channel_id": U, "server_id": SV, "last_read_at": between }));
        assert_eq!(unread(&e), 1, "the message after the cursor is still unread (a read event used to clear the lot)");
        let c = e.server_layout(SV).unwrap().channels[0].mentions;
        let _ = c;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn each_channel_is_reconciled_right_after_its_own_page_not_after_the_slowest_one() {
        // A slow link used to outlive the page verdict's freshness before the batch got to checking it (ghost badges survived).
        let k = key();
        let kk = *k;
        let counted = Arc::new(AtomicUsize::new(0));
        let c2 = counted.clone();
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log, move |m, p, _| {
            if m != "GET" { return (200, "{}".into()); }
            let ghost = |ch: &str| {
                use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
                let mk = |id: &str, at: &str, content: &str, del: bool| { let identity = cl_crypto::keys::generate_ed25519();
                    let w = encrypt_channel_message(&kk, ch, 1, content, ChannelSender { user_id: Some("u9"), device_id: Some("d9") }, &identity).unwrap();
                    json!({ "id": id, "kind": "message", "sender_device_id": "d9", "sender_user_id": "u9", "sender_identity_pub_b64": cl_crypto::encoding::b64(identity.verifying_key().as_bytes()), "epoch": 1,
                            "nonce_b64": w.nonce_b64, "ciphertext_b64": w.ciphertext_b64, "signature_b64": w.signature_b64, "created_at": at, "deleted": del }) };
                json!([mk(&format!("{ch}-d"), &nowiso(5), &format!(r#"{{"type":"delete","target_id":"c-{ch}"}}"#), false), mk(&format!("{ch}-m"), &nowiso(9), &format!(r#"{{"type":"text","text":"x","client_msg_id":"c-{ch}"}}"#), true)])
            };
            if p.contains("/unread") { let n = c2.fetch_add(1, Ordering::SeqCst); let c = if n == 0 { 0 } else { 2 }; return (200, json!([{ "channel_id": "ca", "unread_count": c }, { "channel_id": "cb", "unread_count": c }]).to_string()); }
            if p.ends_with("/servers") { return (200, json!([{ "server_id": "s", "name": "S" }]).to_string()); }
            if p.ends_with("/channels") { return (200, json!([{ "channel_id": "ca", "kind": "text", "name": "a", "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all" }, { "channel_id": "cb", "kind": "text", "name": "b", "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all" }]).to_string()); }
            if p.contains("/channels/ca/messages") { return (200, ghost("ca").to_string()); }
            if p.contains("/channels/cb/messages") { std::thread::sleep(std::time::Duration::from_millis(8_000)); return (200, ghost("cb").to_string()); }
            (200, "[]".into())
        }).await);
        for ch in ["ca", "cb"] { e.update_keyring(ch, |kr| kr.set(ch, 1, &cl_crypto::encoding::b64(&kk[..]), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 86_400_000), None).unwrap()).unwrap(); }
        e.refresh_servers().await.unwrap();
        e.refresh_server_layout("s").await.unwrap(); // sees nothing unread (first count answer is 0)
        let e2 = e.clone();
        let sweep = tokio::spawn(async move { e2.sync_unread_channels().await });
        let un = |ch: &str| e.server_layout("s").unwrap().channels.iter().find(|c| c.channel_id == ch).map(|c| c.unread).unwrap();
        for _ in 0..70 { if un("ca") == 0 { break; } tokio::time::sleep(std::time::Duration::from_millis(100)).await; } // 7 s of polling inside an 8 s slow page: margin for a loaded box
        assert_eq!(un("ca"), 0, "the first channel is lowered while the second channel's slow page is still loading");
        assert!(!sweep.is_finished(), "(and the pass really was still running)");
        let _ = sweep.await;
        assert_eq!(un("cb"), 0);
    }

    // ── channel-delivery-2: the belt-and-braces pass and the reconnect order ────────────────────────────────

    /// The first `GET /unread` (setup's layout read) says nothing is unread; every later one says `after`.
    fn api_unread_moves(page: Value, first: u32, after: u32, hits: Arc<AtomicUsize>, unread_gets: Arc<AtomicUsize>) -> impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static {
        move |m, p, _| {
            if m != "GET" { return (200, "{}".into()); }
            if p.contains("/unread") {
                let n = unread_gets.fetch_add(1, Ordering::SeqCst);
                return (200, json!([{ "channel_id": CH, "unread_count": if n == 0 { first } else { after } }]).to_string());
            }
            if p.ends_with("/servers") { return (200, json!([{ "server_id": "s", "name": "S" }]).to_string()); }
            if p.ends_with("/channels") { return (200, json!([{ "channel_id": CH, "kind": "text", "name": "x", "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all" }]).to_string()); }
            if p.contains("/channels/c1/messages") { hits.fetch_add(1, Ordering::SeqCst); return (200, page.to_string()); }
            (200, "[]".into())
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_the_phone_never_heard_about_is_pulled_by_the_pass_without_opening_the_channel() {
        let k = key();
        let page = json!([row(&k, "m1", &nowiso(10), r#"{"type":"text","text":"missed","client_msg_id":"c-1"}"#, false)]);
        let (hits, gets) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log, api_unread_moves(page, 0, 1, hits.clone(), gets)).await);
        e.update_keyring(CH, |kr| kr.set(CH, 1, &cl_crypto::encoding::b64(&k[..]), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 86_400_000), None).unwrap()).unwrap();
        e.refresh_servers().await.unwrap();
        e.refresh_server_layout("s").await.unwrap(); // the live frame was missed: nothing unread here
        assert_eq!(unread(&e), 0);
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing has been fetched for the channel");
        let pulled = e.reconcile_delivery("tick").await;
        assert_eq!(pulled, 1);
        assert_eq!(unread(&e), 1, "the badge is there");
        let rows = e.with_store(|st| repo::messages_before(st.conn(), CH, None, 10)).unwrap();
        assert!(rows.iter().any(|m| m.body_text.as_deref() == Some("missed")), "and the message is in the local store before the channel is opened");
        assert!(crate::diagnostics::delivery_entries().iter().any(|d| d.kind == "delivery_gap" && d.message.contains("server counted 1")), "the report says which stage missed it");
        // Not pulled again at the same number on every tick.
        let h = hits.load(Ordering::SeqCst);
        assert_eq!(e.reconcile_delivery("tick").await, 0);
        assert_eq!(hits.load(Ordering::SeqCst), h, "a settled channel costs no page read");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pass_that_could_not_reach_the_server_is_retried_shortly_and_leaves_a_line() {
        let k = key();
        let page = json!([row(&k, "m1", &nowiso(10), r#"{"type":"text","text":"late","client_msg_id":"c-1"}"#, false)]);
        let gets = Arc::new(AtomicUsize::new(0));
        let g2 = gets.clone();
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log, move |m, p, _| {
            if m != "GET" { return (200, "{}".into()); }
            if p.contains("/unread") {
                let n = g2.fetch_add(1, Ordering::SeqCst);
                if n == 1 { return (503, "{}".into()); } // the first request after a reconnect fails (DNS / reset)
                return (200, json!([{ "channel_id": CH, "unread_count": if n == 0 { 0 } else { 1 } }]).to_string());
            }
            if p.ends_with("/servers") { return (200, json!([{ "server_id": "s", "name": "S" }]).to_string()); }
            if p.ends_with("/channels") { return (200, json!([{ "channel_id": CH, "kind": "text", "name": "x", "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all" }]).to_string()); }
            if p.contains("/channels/c1/messages") { return (200, page.to_string()); }
            (200, "[]".into())
        }).await);
        e.update_keyring(CH, |kr| kr.set(CH, 1, &cl_crypto::encoding::b64(&k[..]), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 86_400_000), None).unwrap()).unwrap();
        e.refresh_servers().await.unwrap();
        e.refresh_server_layout("s").await.unwrap();
        assert_eq!(e.reconcile_delivery("open").await, 0, "the counts could not be read");
        assert!(crate::diagnostics::delivery_entries().iter().any(|d| d.kind == "unread_fetch" && d.message.contains("will retry")));
        for _ in 0..80 { if unread(&e) == 1 { break; } tokio::time::sleep(std::time::Duration::from_millis(100)).await; }
        assert_eq!(unread(&e), 1, "the retry found the message without any other trigger");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_dm_read_state_does_not_stop_the_channel_counts_after_a_reconnect() {
        // `refresh_read_state` used to read the DM cursors first and spawn the servers' layout reads afterwards, inside one 4 s budget: a call
        // that took longer cancelled the future before any server was asked.
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log, move |m, p, _| {
            if m != "GET" { return (200, "{}".into()); }
            if p.contains("/conversations/read-states") { std::thread::sleep(std::time::Duration::from_millis(4_800)); return (200, "[]".into()); }
            if p.ends_with("/servers") { return (200, json!([{ "server_id": "s", "name": "S" }]).to_string()); }
            if p.contains("/unread") { return (200, json!([{ "channel_id": CH, "unread_count": 3 }]).to_string()); }
            if p.ends_with("/channels") { return (200, json!([{ "channel_id": CH, "kind": "text", "name": "x", "my_permissions": "4294918143", "latest_epoch": 1, "view_scope": "all" }]).to_string()); }
            (200, "[]".into())
        }).await);
        e.refresh_servers().await.unwrap();
        let ok = e.refresh_read_state().await;
        assert!(!ok, "the budget ran out waiting for the DM call");
        for _ in 0..30 { if e.server_layout("s").is_some() { break; } tokio::time::sleep(std::time::Duration::from_millis(100)).await; }
        assert_eq!(e.server_layout("s").and_then(|l| l.channels.first().map(|c| c.unread)), Some(3), "the channel counts were read anyway");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn member_event_rows_in_a_history_page_are_stored_and_counted() {
        let k = key();
        let sys = |id: &str, ev: &str, subj: &str, at: &str| json!({ "id": id, "kind": "system", "system_event": ev, "system_subject_user_id": subj, "system_actor_user_id": null, "created_at": at });
        let page = json!([sys("sys-1", "member_join", "u7", &nowiso(30)), row(&k, "m1", &nowiso(20), r#"{"type":"text","text":"hi","client_msg_id":"c-1"}"#, false), sys("sys-2", "member_leave", "u8", &nowiso(10))]);
        let (e, _) = setup(&k, page, vec![3]).await;
        e.sync_channel("s", CH, None).await.unwrap();
        let rows = e.with_store(|st| repo::messages_before(st.conn(), CH, None, 10)).unwrap();
        let sysrows: Vec<_> = rows.iter().filter(|m| m.kind == "system").collect();
        assert_eq!(sysrows.len(), 2, "both member events were stored from history (they were dropped before): {:?}", rows.iter().map(|m| (&m.id, &m.kind)).collect::<Vec<_>>());
        let lines: Vec<String> = sysrows.iter().filter_map(|m| crate::system_rows::line(&serde_json::from_str(&m.content_json).unwrap(), |_| None)).collect();
        assert_eq!(lines, vec!["A former member joined the server.".to_string(), "A former member left the server.".to_string()]);
        // 3 counted by the server (2 member events + 1 message): the newest-page verdict agrees, nothing is lowered.
        e.reconcile_server_unread("s", &[(CH.to_string(), 3)]).await;
        assert_eq!(unread(&e), 3, "member events are news, like on desktop");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_live_member_event_counts_as_unread_unless_it_is_about_the_viewer() {
        let k = key();
        let (e, _) = setup(&k, json!([]), vec![0]).await;
        let me = e.user_id().unwrap_or_default();
        let at = nowiso(1);
        e.on_server_event("channel:system_message", &json!({ "channel_id": CH, "server_id": "s", "message_id": "sys-a", "created_at": at, "system_event": "member_join", "system_subject_user_id": "someone-else", "system_actor_user_id": null }));
        assert_eq!(unread(&e), 1);
        e.on_server_event("channel:system_message", &json!({ "channel_id": CH, "server_id": "s", "message_id": "sys-b", "created_at": nowiso(0), "system_event": "member_join", "system_subject_user_id": me, "system_actor_user_id": null }));
        assert_eq!(unread(&e), 1, "your own join is not news to you");
    }
}
