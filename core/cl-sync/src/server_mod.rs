//! Server members, moderation, bans, invites, emoji management and the audit log (audit lane B,
//! `docs/audit/servers-2026-11-13.md` §2c). Desktop sources: `ServerSettingsModal.tsx` (Members /
//! Invites / Emojis / Bans / Audit tabs), `ServerInviteModal.tsx`, `MemberActionDialog.tsx`,
//! `ServerContextPanel.tsx` (member list + member menu), `utils/inviteLimits.ts`,
//! `utils/inviteFriends.ts`, `utils/channelViewerCache.ts`, `utils/presenceState.ts`,
//! `utils/roleColor.ts`, `utils/serverSettingsAccess.ts`.
//!
//! The server enforces every one of these (KICK/BAN/MUTE/MANAGE_NICKNAMES/MANAGE_ROLES/
//! CREATE_INVITE/MANAGE_SERVER/VIEW_AUDIT_LOG/MANAGE_EMOJIS + role hierarchy); the gates here are
//! UX mirrors, exactly as on desktop.
//!
//! Stateless by design: the member rows and roles are cached in the store (`srv_members_v1:<id>`)
//! so the panel paints at once; the channel-viewer sets live in the store too (they are plain ids
//! of people the roster already lists, and are never load-bearing for privacy).
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use cl_store::repo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::own_sync::emojis::{is_emoji_name, sniff_mime};
use crate::{Result, SyncError};

type M = cl_net::reqwest::Method;

// ── permission bits (packages/shared/permissions.ts) and UX gating ────────────────────────

pub mod bits {
    pub const ADMINISTRATOR: u64 = 1 << 0;
    pub const MANAGE_SERVER: u64 = 1 << 1;
    pub const MANAGE_ROLES: u64 = 1 << 2;
    pub const KICK_MEMBERS: u64 = 1 << 4;
    pub const BAN_MEMBERS: u64 = 1 << 5;
    pub const CREATE_INVITE: u64 = 1 << 6;
    pub const MUTE_MEMBERS: u64 = 1 << 7;
    pub const VIEW_AUDIT_LOG: u64 = 1 << 8;
    pub const CHANGE_NICKNAME: u64 = 1 << 9;
    pub const MANAGE_NICKNAMES: u64 = 1 << 10;
    pub const MANAGE_EMOJIS: u64 = 1 << 13;
}

/// What the viewer may do in a server. Owner and ADMINISTRATOR short-circuit every bit
/// (desktop `serverSettingsAccess`, `ServerContextPanel` `can*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Access {
    pub is_owner: bool,
    pub perms: u64,
}

impl Access {
    fn all(&self) -> bool {
        self.is_owner || self.perms & bits::ADMINISTRATOR != 0
    }
    fn has(&self, bit: u64) -> bool {
        self.all() || self.perms & bit != 0
    }
    pub fn can_kick(&self) -> bool { self.has(bits::KICK_MEMBERS) }
    pub fn can_ban(&self) -> bool { self.has(bits::BAN_MEMBERS) }
    pub fn can_mute(&self) -> bool { self.has(bits::MUTE_MEMBERS) }
    pub fn can_manage_roles(&self) -> bool { self.has(bits::MANAGE_ROLES) }
    pub fn can_manage_nicknames(&self) -> bool { self.has(bits::MANAGE_NICKNAMES) }
    pub fn can_change_own_nickname(&self) -> bool { self.has(bits::CHANGE_NICKNAME) }
    pub fn can_create_invite(&self) -> bool { self.has(bits::CREATE_INVITE) }
    pub fn can_manage_emojis(&self) -> bool { self.has(bits::MANAGE_EMOJIS) }
    /// Members tab: any of kick / ban / mute / nicknames / roles.
    pub fn tab_members(&self) -> bool {
        self.all() || self.perms & (bits::KICK_MEMBERS | bits::BAN_MEMBERS | bits::MUTE_MEMBERS | bits::MANAGE_NICKNAMES | bits::MANAGE_ROLES) != 0
    }
    pub fn tab_invites(&self) -> bool { self.has(bits::MANAGE_SERVER) }
    pub fn tab_bans(&self) -> bool { self.has(bits::BAN_MEMBERS) }
    pub fn tab_audit(&self) -> bool { self.has(bits::VIEW_AUDIT_LOG) }
    pub fn tab_emojis(&self) -> bool { self.has(bits::MANAGE_EMOJIS) }
    /// Any of the lane-B tabs is open to the viewer.
    pub fn any_tab(&self) -> bool {
        self.tab_members() || self.tab_invites() || self.tab_bans() || self.tab_audit() || self.tab_emojis()
    }
}

// ── time ──────────────────────────────────────────────────────────────────────────────────

/// `YYYY-MM-DDTHH:MM:SS[.fff](Z|±hh:mm)` → epoch ms (the shape Postgres/TypeORM serialise).
pub fn parse_iso_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let mut i = 19;
    let mut frac_ms = 0i64;
    if b.get(i) == Some(&b'.') {
        let digits: String = s[i + 1..].chars().take_while(char::is_ascii_digit).collect();
        i += 1 + digits.len();
        frac_ms = format!("{:0<3}", &digits[..digits.len().min(3)]).parse().ok()?;
    }
    let off_min = match s.get(i..) {
        None | Some("") | Some("Z") | Some("z") => 0,
        Some(t) if t.len() == 6 && (t.starts_with('+') || t.starts_with('-')) => {
            let sign = if t.starts_with('-') { -1 } else { 1 };
            sign * (t[1..3].parse::<i64>().ok()? * 60 + t[4..6].parse::<i64>().ok()?)
        }
        _ => return None,
    };
    // days from civil (Howard Hinnant)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi - off_min) * 60_000 + se * 1000 + frac_ms)
}

/// Desktop `relativeTime` (Invites tab): "just now", "5m ago", "3h ago", "2d ago".
pub fn relative_time(iso: &str, now_ms: i64) -> String {
    let Some(t) = parse_iso_ms(iso) else { return String::new() };
    let diff = (now_ms - t).max(0);
    let (mins, hours, days) = (diff / 60_000, diff / 3_600_000, diff / 86_400_000);
    if mins < 1 { "just now".into() } else if mins < 60 { format!("{mins}m ago") } else if hours < 24 { format!("{hours}h ago") } else { format!("{days}d ago") }
}

/// Is a `muted_until` stamp still in the future?
pub fn is_muted(muted_until: Option<&str>, now_ms: i64) -> bool {
    muted_until.and_then(parse_iso_ms).is_some_and(|t| t > now_ms)
}

// ── invites (utils/inviteLimits.ts) ───────────────────────────────────────────────────────

/// `expires_in_seconds` — the API's `@Min(60)`.
pub const EXPIRY_MIN_SECONDS: i64 = 60;
/// `@Max(60 * 60 * 24 * 30)`: 30 days.
pub const EXPIRY_MAX_SECONDS: i64 = 60 * 60 * 24 * 30;
pub const USES_MIN: i64 = 1;
pub const USES_MAX: i64 = 1000;

/// A custom expiry value + unit (`minutes` | `hours` | `days`) in whole seconds.
pub fn to_seconds(value: f64, unit: &str) -> i64 {
    if !value.is_finite() { return 0; }
    let per = match unit { "minutes" => 60.0, "hours" => 3600.0, "days" => 86_400.0, _ => 60.0 };
    (value * per).round() as i64
}

/// Clamp to the API's range; `None` (never expires) passes through.
pub fn clamp_expiry(n: Option<i64>) -> Option<i64> {
    n.map(|n| n.clamp(EXPIRY_MIN_SECONDS, EXPIRY_MAX_SECONDS))
}

/// Clamp to 1..=1000; `None` (unlimited) passes through.
pub fn clamp_uses(n: Option<i64>) -> Option<i64> {
    n.map(|n| n.clamp(USES_MIN, USES_MAX))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct InviteRow {
    pub code: String,
    pub inviter_user_id: Option<String>,
    pub inviter_username: Option<String>,
    pub inviter_discriminator: Option<u32>,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub max_uses: Option<u32>,
    pub uses: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteState { Active, Expired, Exhausted }

impl InviteState {
    pub fn as_str(self) -> &'static str {
        match self { Self::Active => "active", Self::Expired => "expired", Self::Exhausted => "exhausted" }
    }
}

/// Desktop's row logic: expired wins the label, exhausted otherwise.
pub fn invite_state(i: &InviteRow, now_ms: i64) -> InviteState {
    if i.expires_at.as_deref().and_then(parse_iso_ms).is_some_and(|t| t <= now_ms) { return InviteState::Expired; }
    if i.max_uses.is_some_and(|m| i.uses >= m) { return InviteState::Exhausted; }
    InviteState::Active
}

/// The best invite to offer for sharing: the newest one still usable (`newestUsableInvite`).
pub fn newest_usable(list: &[InviteRow], now_ms: i64) -> Option<&InviteRow> {
    list.iter().filter(|i| invite_state(i, now_ms) == InviteState::Active).max_by_key(|i| parse_iso_ms(&i.created_at).unwrap_or(0))
}

pub fn invite_link(code: &str) -> String {
    format!("https://cipherline.chat/invite/{code}")
}

/// Desktop `describeInvite`: "Expires in 3h · 4 of 10 uses left" (only for a usable invite).
pub fn describe_invite(i: &InviteRow, now_ms: i64) -> String {
    let expiry = match i.expires_at.as_deref().and_then(parse_iso_ms) {
        None => "Never expires".to_owned(),
        Some(t) => {
            let h = ((t - now_ms) as f64 / 3_600_000.0).round() as i64;
            if h < 1 { "Expires in under an hour".into() } else if h < 24 { format!("Expires in {h}h") } else { format!("Expires in {} days", (h as f64 / 24.0).round() as i64) }
        }
    };
    let uses = match i.max_uses {
        None => "unlimited uses".to_owned(),
        Some(m) => format!("{} of {} uses left", m.saturating_sub(i.uses), m),
    };
    format!("{expiry} · {uses}")
}

/// `name#0042`, or just the name (desktop `displayName`).
pub fn user_tag(username: Option<&str>, disc: Option<u32>) -> String {
    match username.filter(|u| !u.is_empty()) {
        None => "Unknown".into(),
        Some(u) => match disc.filter(|d| *d > 0) { Some(d) => format!("{u}#{d:04}"), None => u.into() },
    }
}

pub fn parse_invites(v: &Value) -> Vec<InviteRow> {
    v.as_array().into_iter().flatten().filter_map(|x| {
        Some(InviteRow {
            code: sv(x, "code")?,
            inviter_user_id: sv(x, "inviter_user_id"),
            inviter_username: sv(x, "inviter_username"),
            inviter_discriminator: x.get("inviter_discriminator").and_then(Value::as_u64).map(|d| d as u32),
            created_at: sv(x, "created_at").unwrap_or_default(),
            expires_at: sv(x, "expires_at"),
            max_uses: x.get("max_uses").and_then(Value::as_u64).map(|m| m as u32),
            uses: x.get("uses").and_then(Value::as_u64).unwrap_or(0) as u32,
        })
    }).collect()
}

// ── invite friends (utils/inviteFriends.ts) ───────────────────────────────────────────────

/// How many friends the unfiltered list leads with.
pub const RECENT_INVITE_LIMIT: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct InviteFriend {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    /// Epoch ms of the most recent signal; 0 = none known.
    pub recent_at: i64,
    /// `message` | `new-friend`; empty when `recent_at` is 0.
    pub reason: &'static str,
    pub in_server: bool,
}

pub struct FriendSource {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    pub friends_since: Option<String>,
}

fn by_name(a: &InviteFriend, b: &InviteFriend) -> std::cmp::Ordering {
    a.username.to_lowercase().cmp(&b.username.to_lowercase()).then_with(|| a.user_id.cmp(&b.user_id))
}

/// Every offerable friend with their recency, most recent first; no signal = A–Z after. The
/// recency is the later of the last DM activity and the friendship's start; blocked people and
/// the viewer are never offered. `last_activity` maps a friend's user id → ms of the DM's last
/// message (this device only).
pub fn build_invite_friends(friends: &[FriendSource], last_activity: &HashMap<String, i64>, blocked: &HashSet<String>, me: &str, members: Option<&HashSet<String>>, now_ms: i64) -> Vec<InviteFriend> {
    let ok = |t: i64| t > 0 && t <= now_ms + 24 * 3_600_000;
    let mut seen = HashSet::new();
    let mut out: Vec<InviteFriend> = Vec::new();
    for f in friends {
        if f.user_id.is_empty() || f.user_id == me || blocked.contains(&f.user_id) || !seen.insert(f.user_id.clone()) { continue; }
        let msg_at = last_activity.get(&f.user_id).copied().filter(|t| ok(*t)).unwrap_or(0);
        let since_at = f.friends_since.as_deref().and_then(parse_iso_ms).filter(|t| ok(*t)).unwrap_or(0);
        let recent = msg_at.max(since_at);
        out.push(InviteFriend {
            user_id: f.user_id.clone(),
            username: { let u = f.username.trim(); if u.is_empty() { "Unknown".into() } else { u.to_owned() } },
            discriminator: f.discriminator,
            recent_at: recent,
            reason: if recent == 0 { "" } else if msg_at >= since_at { "message" } else { "new-friend" },
            in_server: members.is_some_and(|m| m.contains(&f.user_id)),
        });
    }
    out.sort_by(|a, b| b.recent_at.cmp(&a.recent_at).then_with(|| by_name(a, b)));
    out
}

/// The unfiltered list's lead: the `limit` most recent friends that have any signal.
pub fn recent_invite_friends(list: &[InviteFriend], limit: usize) -> Vec<InviteFriend> {
    list.iter().filter(|f| f.recent_at > 0).take(limit).cloned().collect()
}

/// Rank for a name match: 0 exact, 1 prefix, 2 word start, 3 anywhere, -1 none (the New Message
/// picker's `matchRank`).
fn match_rank(name: &str, q: &str) -> i32 {
    let (n, q) = (name.to_lowercase(), q.to_lowercase());
    if n == q { 0 } else if n.starts_with(&q) { 1 }
    else if n.split(|c: char| !c.is_alphanumeric()).any(|w| !w.is_empty() && w.starts_with(&q)) { 2 }
    else if n.contains(&q) { 3 } else { -1 }
}

/// Search every friend by name (`name`, `name#12`, `#12`); ties break on recency then A–Z.
pub fn search_invite_friends(list: &[InviteFriend], query: &str) -> Vec<InviteFriend> {
    let q = query.trim();
    if q.is_empty() { return Vec::new(); }
    let (name_part, tag_part) = match q.find('#') { Some(i) => (q[..i].trim(), q[i + 1..].trim()), None => (q, "") };
    let mut ranked: Vec<(i32, &InviteFriend)> = Vec::new();
    for f in list {
        let rank = if name_part.is_empty() { 0 } else { match_rank(&f.username, name_part) };
        if rank < 0 { continue; }
        if !tag_part.is_empty() {
            let Some(d) = f.discriminator else { continue };
            if !format!("{d:04}").starts_with(tag_part) && !d.to_string().starts_with(tag_part) { continue; }
        }
        ranked.push((rank, f));
    }
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.recent_at.cmp(&a.1.recent_at)).then_with(|| by_name(a.1, b.1)));
    ranked.into_iter().map(|(_, f)| f.clone()).collect()
}

// ── members, roles, presence, grouping ────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MemberRow {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    pub nickname: Option<String>,
    pub avatar_url: Option<String>,
    /// The members endpoint's own snapshot (`online` | `away` | `dnd` | `offline`).
    pub status: String,
    pub on_mobile: bool,
    pub muted_until: Option<String>,
    pub joined_at: Option<String>,
    pub role_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct RoleRow {
    pub role_id: String,
    pub name: String,
    /// `#rrggbb`; `None` = "no colour" (-1 on the wire).
    pub color: Option<String>,
    pub position: i64,
    pub hoisted: bool,
    pub is_everyone: bool,
    pub mentionable: bool,
    /// Role icon (emoji or image refs); empty on a server that predates role icons.
    #[serde(default)]
    pub icon: crate::role_icon::RoleIconFields,
    /// GRADIENT end colour `#rrggbb` (`secondary_color`, -1 / absent = solid); see `role_gradient.rs`.
    #[serde(default)]
    pub secondary_color: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MembersCache {
    pub members: Vec<MemberRow>,
    pub roles: Vec<RoleRow>,
    pub fetched_at: i64,
}

fn sv(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned)
}

/// A role colour off the wire: the packed int (`-1` = none) or an already-hex string.
pub fn role_color_hex(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Number(n) => {
            let c = n.as_i64()?;
            if c == -1 { None } else { Some(format!("#{:06x}", (c as u32) & 0x00ff_ffff)) }
        }
        Value::String(s) if s.starts_with('#') && s.len() == 7 => Some(s.to_lowercase()),
        _ => None,
    }
}

pub fn parse_members(v: &Value) -> Vec<MemberRow> {
    v.as_array().into_iter().flatten().filter_map(|m| {
        let role_ids = match m.get("role_ids") {
            Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
            Some(Value::String(t)) if t.starts_with('{') => t.trim_matches(|c| c == '{' || c == '}').split(',').filter(|x| !x.is_empty()).map(str::to_owned).collect(),
            _ => Vec::new(),
        };
        let status = sv(m, "status").filter(|s| matches!(s.as_str(), "online" | "away" | "dnd")).unwrap_or_else(|| "offline".into());
        Some(MemberRow {
            user_id: sv(m, "user_id")?,
            username: sv(m, "username").unwrap_or_default(),
            discriminator: m.get("discriminator").and_then(Value::as_u64).map(|d| d as u32),
            nickname: sv(m, "nickname").map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()),
            avatar_url: sv(m, "avatar_url"),
            on_mobile: status != "offline" && m.get("on_mobile").and_then(Value::as_bool).unwrap_or(false),
            status,
            muted_until: sv(m, "muted_until"),
            joined_at: sv(m, "joined_at"),
            role_ids,
        })
    }).collect()
}

pub fn parse_roles(v: &Value) -> Vec<RoleRow> {
    v.as_array().into_iter().flatten().filter_map(|r| {
        Some(RoleRow {
            role_id: sv(r, "role_id").or_else(|| sv(r, "id"))?,
            name: sv(r, "name").unwrap_or_default(),
            color: role_color_hex(r.get("color")),
            position: r.get("position").and_then(Value::as_i64).unwrap_or(0),
            hoisted: r.get("hoisted").and_then(Value::as_bool).unwrap_or(false),
            is_everyone: r.get("is_everyone").and_then(Value::as_bool).unwrap_or(false),
            mentionable: r.get("mentionable").and_then(Value::as_bool).unwrap_or(false),
            icon: crate::role_icon::RoleIconFields::from_json(r),
            secondary_color: crate::role_gradient::secondary_of_json(r.get("secondary_color")),
        })
    }).collect()
}

/// The member's highest-position coloured role's colour (desktop `getHighestRoleColor`).
pub fn top_color<'a>(role_ids: &[String], roles: &'a [RoleRow]) -> Option<&'a str> {
    roles.iter().filter(|r| !r.is_everyone && r.color.is_some() && role_ids.contains(&r.role_id)).max_by_key(|r| r.position).and_then(|r| r.color.as_deref())
}

/// The highest-position HOISTED role the member holds (desktop `getTopHoistedRole`).
pub fn top_hoisted<'a>(role_ids: &[String], roles: &'a [RoleRow]) -> Option<&'a RoleRow> {
    roles.iter().filter(|r| !r.is_everyone && r.hoisted && role_ids.contains(&r.role_id)).max_by_key(|r| r.position)
}

/// Desktop `resolvePresence`: a live event wins; once a complete presence snapshot has arrived,
/// anyone not in it is offline; before that, the members row's own snapshot is the fallback.
pub fn resolve_presence(live: Option<(&str, bool)>, fallback: Option<(&str, bool)>, authoritative: bool) -> (String, bool) {
    let norm = |s: &str| if matches!(s, "online" | "away" | "dnd") { s.to_owned() } else { "offline".to_owned() };
    if let Some((s, m)) = live { let s = norm(s); let m = s != "offline" && m; return (s, m); }
    match (authoritative, fallback) {
        (false, Some((s, m))) => { let s = norm(s); let m = s != "offline" && m; (s, m) }
        _ => ("offline".into(), false),
    }
}

/// Your own chosen status as a presence value: online / away / dnd; anything else (Offline = invisible) is offline.
pub fn own_presence_status(chosen: &str) -> String {
    if matches!(chosen, "online" | "away" | "dnd") { chosen.to_owned() } else { "offline".to_owned() }
}

/// Has a complete `presence:snapshot` arrived this process (so "not listed" = offline)?
static PRESENCE_COMPLETE: AtomicBool = AtomicBool::new(false);
pub fn set_presence_authoritative(v: bool) { PRESENCE_COMPLETE.store(v, Ordering::Relaxed); }
pub fn presence_authoritative() -> bool { PRESENCE_COMPLETE.load(Ordering::Relaxed) }

/// One member as the panel / tabs draw it.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberView {
    pub row: MemberRow,
    pub status: String,
    pub on_mobile: bool,
    pub game: Option<String>,
    pub color: Option<String>,
    pub is_owner: bool,
    pub is_me: bool,
    /// The icon of the highest role the member holds that has one (desktop `buildMemberRoleDecor`); none on a server without role icons.
    pub icon: Option<crate::role_icon::RoleIcon>,
    /// Gradient end colour of the member's colour role (desktop `buildMemberRoleDecor().secondary`); none = solid.
    pub secondary: Option<String>,
}

impl MemberView {
    /// Desktop: `m.nickname ?? m.username ?? 'Unknown User'`.
    pub fn display_name(&self) -> String {
        self.row.nickname.clone().filter(|n| !n.is_empty()).or_else(|| Some(self.row.username.clone()).filter(|u| !u.is_empty())).unwrap_or_else(|| "Unknown User".into())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemberGroup {
    /// `role:<id>` | `online` | `offline`
    pub key: String,
    /// "Admins — 3", "Online — 12", "Offline — 40"
    pub title: String,
    pub role_id: Option<String>,
    pub members: Vec<MemberView>,
}

/// Desktop `ServerContextPanel` grouping: ONLINE members by their highest hoisted role (position
/// desc), then "Online — N" (no hoisted role), then one flat "Offline — N"; each sorted by name.
pub fn group_members(views: Vec<MemberView>, roles: &[RoleRow]) -> Vec<MemberGroup> {
    let by_name = |a: &MemberView, b: &MemberView| a.display_name().to_lowercase().cmp(&b.display_name().to_lowercase());
    let mut by_role: HashMap<String, Vec<MemberView>> = HashMap::new();
    let (mut online, mut offline) = (Vec::new(), Vec::new());
    for v in views {
        if v.status == "offline" { offline.push(v); continue; }
        match top_hoisted(&v.row.role_ids, roles) {
            Some(r) => by_role.entry(r.role_id.clone()).or_default().push(v),
            None => online.push(v),
        }
    }
    let mut hoisted: Vec<&RoleRow> = roles.iter().filter(|r| !r.is_everyone && r.hoisted).collect();
    hoisted.sort_by(|a, b| b.position.cmp(&a.position));
    let mut out = Vec::new();
    for r in hoisted {
        if let Some(mut m) = by_role.remove(&r.role_id) {
            m.sort_by(by_name);
            out.push(MemberGroup { key: format!("role:{}", r.role_id), title: format!("{} — {}", r.name, m.len()), role_id: Some(r.role_id.clone()), members: m });
        }
    }
    if !online.is_empty() { online.sort_by(by_name); out.push(MemberGroup { key: "online".into(), title: format!("Online — {}", online.len()), role_id: None, members: online }); }
    if !offline.is_empty() { offline.sort_by(by_name); out.push(MemberGroup { key: "offline".into(), title: format!("Offline — {}", offline.len()), role_id: None, members: offline }); }
    out
}

/// The Members tab's search: username substring, case-insensitive (`m.username ?? m.user_id`).
pub fn matches_search(m: &MemberRow, q: &str) -> bool {
    let q = q.trim().to_lowercase();
    q.is_empty() || (if m.username.is_empty() { m.user_id.clone() } else { m.username.clone() }).to_lowercase().contains(&q)
}

// ── channel viewers (utils/channelViewerCache.ts) ─────────────────────────────────────────

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Viewers {
    pub all: bool,
    pub ids: Vec<String>,
}

/// Parse `{ all: true }` / `{ all: false, user_ids }` strictly; anything else is a failure.
pub fn parse_viewers(v: &Value) -> Option<Viewers> {
    if v.get("all").and_then(Value::as_bool) == Some(true) { return Some(Viewers { all: true, ids: Vec::new() }); }
    if v.get("all").and_then(Value::as_bool) == Some(false) {
        let ids: Vec<String> = v.get("user_ids")?.as_array()?.iter().map(|x| x.as_str().map(str::to_owned)).collect::<Option<_>>()?;
        return Some(Viewers { all: false, ids });
    }
    None
}

// ── bans, audit ───────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BanRow {
    pub user_id: String,
    pub username: Option<String>,
    pub discriminator: Option<u32>,
    pub ban_reason: Option<String>,
    pub banned_at: String,
}

pub fn parse_bans(v: &Value) -> Vec<BanRow> {
    v.as_array().into_iter().flatten().filter_map(|b| Some(BanRow {
        user_id: sv(b, "user_id")?,
        username: sv(b, "username"),
        discriminator: b.get("discriminator").and_then(Value::as_u64).map(|d| d as u32),
        ban_reason: sv(b, "ban_reason"),
        banned_at: sv(b, "banned_at").unwrap_or_default(),
    })).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AuditRow {
    pub id: String,
    pub action: String,
    pub created_at: String,
    pub actor_username: Option<String>,
    pub target_user_id: Option<String>,
    pub target_username: Option<String>,
}

/// Desktop's page size; a full page means "Load more".
pub const AUDIT_PAGE: usize = 50;

pub fn parse_audit(v: &Value) -> Vec<AuditRow> {
    v.as_array().into_iter().flatten().filter_map(|e| Some(AuditRow {
        id: sv(e, "id").or_else(|| e.get("id").map(|i| i.to_string()))?,
        action: sv(e, "action")?,
        created_at: sv(e, "created_at").unwrap_or_default(),
        actor_username: sv(e, "actor_username"),
        target_user_id: sv(e, "target_user_id"),
        target_username: sv(e, "target_username"),
    })).collect()
}

/// Desktop `actionColor`: the tone of an audit action (`flash` danger, `ok`, `glow`, `lume`, `muted`).
pub fn audit_tone(action: &str) -> &'static str {
    match action {
        // category / divider events: sub-categories lane (desktop ServerSettingsModal AuditTab).
        "member.kick" | "member.ban" | "channel.delete" | "role.delete" | "category.delete" | "divider.delete" => "flash",
        "member.unban" => "ok",
        "member.mute" => "glow",
        "channel.create" | "role.create" | "server.update" | "category.create" | "divider.create" => "lume",
        _ => "muted",
    }
}

// ── emojis (Emojis tab, `useServerEmojis.ts`, `utils/emojiNames.ts`) ───────────────────────

/// 5 MiB — the raw upload cap (`EMOJI_MAX_BYTES`); the server crops to a 128 px square, so there
/// is no client-side resize (desktop uploads as-picked to keep transparency and animation).
pub const EMOJI_MAX_BYTES: usize = 5 * 1024 * 1024;
pub const EMOJI_COUNT_LIMIT: u32 = 1000;
pub const EMOJI_COUNT_NOTE_AT: u32 = 950;

/// The name an `<input>` should hold after typing/pasting `raw` (`sanitizeEmojiNameInput`):
/// lowercased, whitespace/dash → `_`, everything else outside `[a-z0-9_]` dropped, max 32.
pub fn sanitize_emoji_name_input(raw: &str) -> String {
    raw.to_lowercase().chars().map(|c| if c == '-' || c.is_whitespace() || ('\u{2010}'..='\u{2015}').contains(&c) || matches!(c, '\u{2212}' | '\u{fe58}' | '\u{fe63}' | '\u{ff0d}') { '_' } else { c })
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_').take(32).collect()
}

/// A best-effort default name from a picked file name (`nameFromFile`).
pub fn emoji_name_from_file(file: &str) -> String {
    let base = match file.rfind('.') { Some(i) if i > 0 => &file[..i], _ => file };
    let n: String = base.to_lowercase().chars().map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' { c } else { '_' }).take(32).collect();
    if n.is_empty() { "emoji".into() } else { n }
}

pub const NAME_RULE_COPY: &str = "Names may only use letters, numbers and underscores - no spaces or dashes (2-32 characters).";

/// Desktop `validateEmojiUpload` + the name rules; `Err` is the toast text.
pub fn validate_emoji_upload(bytes: &[u8], name: &str, taken: &[String]) -> std::result::Result<(String, &'static str), String> {
    let Some(mime) = sniff_mime(bytes) else {
        return Err("Unsupported file type. Use JPG, PNG, WEBP, or GIF.".into());
    };
    if bytes.len() > EMOJI_MAX_BYTES {
        return Err(format!("File is {:.1} MB. Maximum is 5 MB.", bytes.len() as f64 / 1024.0 / 1024.0));
    }
    let name = name.trim().to_lowercase();
    if !is_emoji_name(&name) { return Err(NAME_RULE_COPY.into()); }
    if taken.iter().any(|t| *t == name) { return Err(format!("An emoji named \"{name}\" already exists on this server.")); }
    Ok((name, mime))
}

pub fn format_bytes(n: u64) -> String {
    if n < 1024 { format!("{n} B") } else if n < 1024 * 1024 { format!("{:.1} KB", n as f64 / 1024.0) }
    else if n < 1024 * 1024 * 1024 { format!("{:.1} MB", n as f64 / 1_048_576.0) } else { format!("{:.2} GB", n as f64 / 1_073_741_824.0) }
}

/// Desktop `emojiQuotaExceededMessage`.
pub fn emoji_quota_message(limit_bytes: u64, used_bytes: Option<u64>, flat_plan: bool) -> String {
    let limit = format_bytes(limit_bytes);
    let used = used_bytes.map(|u| format!("{} of {limit} used", format_bytes(u))).unwrap_or_else(|| format!("{limit} limit"));
    // Store compliance (docs/store-compliance.md): no "upgrade to Pro" nudge in a phone app (desktop keeps it).
    let _ = flat_plan;
    let upgrade = "";
    format!("This emoji doesn't fit in the server's storage ({used}). Remove some emojis or server saves to make room{upgrade}.")
}

pub fn emoji_count_message(limit: Option<u32>) -> String {
    let l = limit.unwrap_or(EMOJI_COUNT_LIMIT);
    format!("This server has reached its maximum of {} custom emojis. Remove one you no longer use to add another.", group_thousands(l))
}

pub fn emoji_near_message(count: u32) -> String {
    format!("This server has {} custom emojis — close to the maximum of {}.", group_thousands(count), group_thousands(EMOJI_COUNT_LIMIT))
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StorageQuota {
    pub used_bytes: u64,
    pub limit_bytes: u64,
    pub emoji_bytes: Option<u64>,
    pub emoji_count: Option<u32>,
    pub flat_plan: bool,
}

impl StorageQuota {
    /// A server with NO room left at all is pre-blocked (the processed size isn't known yet).
    pub fn full(&self) -> bool { self.limit_bytes > 0 && self.used_bytes >= self.limit_bytes }
}

/// An API error body → desktop's toast for it (`None` = not one of the emoji refusals).
pub fn emoji_error_copy(body: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(body).ok()?;
    match v.get("code").and_then(Value::as_str)? {
        "STORAGE_QUOTA_EXCEEDED" => {
            let limit = v.get("limit_bytes").and_then(Value::as_u64).unwrap_or(0);
            let used = v.get("used_bytes").and_then(Value::as_u64);
            let flat = v.get("storage_plan").and_then(Value::as_str) == Some("flat25");
            Some(("Server storage full".into(), emoji_quota_message(limit, used, flat)))
        }
        "EMOJI_COUNT_LIMIT" => Some(("Emoji limit reached".into(), emoji_count_message(v.get("limit").and_then(Value::as_u64).map(|l| l as u32)))),
        _ => None,
    }
}

// ── moderation copy (`MemberActionDialog.tsx`) ────────────────────────────────────────────

/// `(title, subtitle, consequences, hint, confirm verb)` of the kick / ban confirmation.
pub fn member_action_copy(kind: &str, member: &str, server: &str) -> (String, &'static str, [&'static str; 2], &'static str, &'static str) {
    match kind {
        "ban" => (format!("Ban {member} from {server}?"), "They are removed and kept out until you unban them.",
            ["Removed from the server and its channels", "Can not rejoin, even with an invite link"], "Undo in Settings → Bans", "Ban"),
        _ => (format!("Kick {member} from {server}?"), "They are removed from the server right away.",
            ["Removed from the server and its channels", "Can rejoin with an invite link"], "Use Ban to keep them out", "Kick"),
    }
}

/// Mute (timeout) range of desktop's number input: 1 to 10 080 minutes (7 days).
pub const MUTE_MIN_MINUTES: u32 = 1;
pub const MUTE_MAX_MINUTES: u32 = 10_080;

pub fn clamp_mute_minutes(m: u32) -> u32 { m.clamp(MUTE_MIN_MINUTES, MUTE_MAX_MINUTES) }

/// Nickname limit (`SetNicknameDto`, desktop Identity tab): 32 characters.
pub const NICKNAME_MAX: usize = 32;

// ── engine ────────────────────────────────────────────────────────────────────────────────

fn members_key(sid: &str) -> String { format!("srv_members_v1:{sid}") }
fn access_key(sid: &str) -> String { format!("srv_access_v1:{sid}") }
fn viewers_key(cid: &str) -> String { format!("srv_viewers_v1:{cid}") }
/// The slot `OwnDataChanged` carries when a server's member rows changed.
pub const MEMBERS_CHANGED_SLOT: &str = "server_members";

impl Engine {
    fn mod_get<T: for<'de> Deserialize<'de>>(&self, key: &str) -> Option<T> {
        let raw = self.with_read(|st| repo::meta_get(st.conn(), key)).ok().flatten()?;
        serde_json::from_str(&raw).ok()
    }
    fn mod_put<T: Serialize>(&self, key: &str, v: &T) {
        if let Ok(json) = serde_json::to_string(v) { let _ = self.with_store(|st| repo::meta_set(st.conn(), key, &json)); }
    }

    // ── access (UX gates) ───────────────────────────────────────────────────────────────

    /// `GET /servers/:id/me/permissions` (a decimal bitfield), cached. Owners get everything.
    pub async fn refresh_server_access(&self, server_id: &str) -> Result<Access> {
        let v: Value = self.api.request(M::GET, &format!("/servers/{server_id}/me/permissions"), None::<&()>, true).await?;
        let perms = v.get("permissions").or_else(|| v.get("my_permissions")).and_then(|p| p.as_str().and_then(|s| s.parse::<u64>().ok()).or_else(|| p.as_u64())).unwrap_or(0);
        self.mod_put(&access_key(server_id), &perms.to_string());
        Ok(self.server_access(server_id))
    }

    /// The viewer's access from the cache (nothing known = nothing allowed, except what ownership gives).
    pub fn server_access(&self, server_id: &str) -> Access {
        let me = self.user_id();
        let is_owner = self.servers().and_then(|l| l.into_iter().find(|s| s.server_id == server_id)).and_then(|s| s.owner_user_id).is_some_and(|o| Some(o) == me);
        let perms = self.mod_get::<String>(&access_key(server_id)).and_then(|s| s.parse().ok()).unwrap_or(0);
        Access { is_owner, perms }
    }

    // ── members ─────────────────────────────────────────────────────────────────────────

    /// `GET /servers/:id/members` + `/roles` (full rows: presence snapshot, avatars, timeouts),
    /// cached; avatar ids are filed so pictures load for non-friends too (desktop
    /// `bypassFriendGate`).
    pub async fn members_refresh(&self, server_id: &str) -> Result<()> {
        let (mp, rp) = (format!("/servers/{server_id}/members"), format!("/servers/{server_id}/roles"));
        let (members, roles) = tokio::join!(
            self.api.request::<Value>(M::GET, &mp, None::<&()>, true),
            self.api.request::<Value>(M::GET, &rp, None::<&()>, true),
        );
        let members = members?;
        for m in members.as_array().into_iter().flatten() {
            if let Some(id) = m.get("user_id").and_then(Value::as_str) { self.note_avatar(id, m); }
        }
        let rows = parse_members(&members);
        let _ = self.with_store(|st| -> cl_store::Result<()> {
            for m in &rows { if !m.username.is_empty() { repo::upsert_user(st.conn(), &m.user_id, Some(&m.username), None)?; } }
            Ok(())
        });
        let old = self.mod_get::<MembersCache>(&members_key(server_id));
        let mut roles_v = roles.ok().map(|r| parse_roles(&r)).unwrap_or_else(|| old.map(|o| o.roles).unwrap_or_default());
        roles_v.sort_by_key(|r| std::cmp::Reverse(r.position));
        self.mod_put(&members_key(server_id), &MembersCache { members: rows, roles: roles_v, fetched_at: cl_net::api::now_ms() });
        self.emit(EngineEvent::OwnDataChanged(MEMBERS_CHANGED_SLOT.into()));
        Ok(())
    }

    pub fn members_cached(&self, server_id: &str) -> Option<MembersCache> {
        self.mod_get(&members_key(server_id))
    }

    /// The members as drawn: live presence over the rows' snapshot, owner / me marks, colours.
    pub fn member_views(&self, server_id: &str) -> Vec<MemberView> {
        let Some(c) = self.members_cached(server_id) else { return Vec::new() };
        let me = self.user_id().unwrap_or_default();
        let owner = self.servers().and_then(|l| l.into_iter().find(|s| s.server_id == server_id)).and_then(|s| s.owner_user_id).unwrap_or_default();
        let auth = presence_authoritative();
        let my_status = self.own_status_cached().status;
        let presence = self.presence.lock().unwrap();
        c.members.iter().map(|m| {
            let live = presence.get(&m.user_id);
            let is_me = m.user_id == me;
            // Desktop `livePresence`: YOUR row is your own chosen status (the gateway never lists you in your own presence
            // map, so a "live" lookup would fall through to "online" and DND / Idle / Offline would never show here).
            let (status, on_mobile) = if is_me { (own_presence_status(&my_status), false) }
                else { resolve_presence(live.map(|p| (p.status.as_str(), p.on_mobile)), Some((m.status.as_str(), m.on_mobile)), auth) };
            // Games are a desktop signal: none while only on a phone.
            let game = live.and_then(|p| p.game.clone()).filter(|_| status != "offline" && !on_mobile);
            MemberView { icon: crate::role_icon::member_icon(&m.role_ids, &c.roles), secondary: crate::role_gradient::member_secondary(&m.role_ids, &c.roles), color: top_color(&m.role_ids, &c.roles).map(str::to_owned), is_owner: m.user_id == owner, is_me, status, on_mobile, game, row: m.clone() }
        }).collect()
    }

    // ── channel viewers ─────────────────────────────────────────────────────────────────

    pub fn channel_viewers_cached(&self, channel_id: &str) -> Option<Viewers> {
        self.mod_get(&viewers_key(channel_id))
    }

    /// `GET /servers/:sid/channels/:cid/viewers`; a bad shape is an error and keeps what we had.
    pub async fn channel_viewers_refresh(&self, server_id: &str, channel_id: &str) -> Result<Viewers> {
        let v: Value = self.api.request(M::GET, &format!("/servers/{server_id}/channels/{channel_id}/viewers"), None::<&()>, true).await?;
        let viewers = parse_viewers(&v).ok_or_else(|| SyncError::State("malformed viewers response".into()))?;
        self.mod_put(&viewers_key(channel_id), &viewers);
        self.emit(EngineEvent::OwnDataChanged(MEMBERS_CHANGED_SLOT.into()));
        Ok(viewers)
    }

    /// The panel: grouped members, narrowed to a restricted channel's viewers. `loading` = a
    /// restricted channel's viewer set is not known yet (desktop shows a spinner); a FAILED first
    /// fetch degrades to the unfiltered roster, as desktop does (it only ever narrows a roster the
    /// server already handed this account).
    pub fn member_list(&self, server_id: &str, channel_id: Option<&str>, query: &str) -> (Vec<MemberGroup>, bool, bool) {
        let c = self.members_cached(server_id);
        let mut views = self.member_views(server_id);
        let restricted = channel_id.and_then(|cid| self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == cid))).is_some_and(|c| c.view_scope == "restricted");
        let mut loading = false;
        if restricted {
            match channel_id.and_then(|cid| self.channel_viewers_cached(cid)) {
                Some(v) if !v.all => { let ids: HashSet<&String> = v.ids.iter().collect(); views.retain(|m| ids.contains(&m.row.user_id)); }
                Some(_) => {}
                None => loading = true,
            }
        }
        if !query.trim().is_empty() { views.retain(|m| matches_search(&m.row, query) || m.display_name().to_lowercase().contains(&query.trim().to_lowercase())); }
        let roles = c.map(|c| c.roles).unwrap_or_default();
        if loading { views.clear(); }
        (group_members(views, &roles), loading, restricted)
    }

    // ── moderation ──────────────────────────────────────────────────────────────────────

    async fn mod_post(&self, method: M, path: &str, body: Option<Value>, server_id: &str, nope: &str) -> Result<Value> {
        let r = self.api.request::<Value>(method, path, body.as_ref(), true).await;
        match r {
            Ok(v) => { self.after_member_change(server_id).await; Ok(v) }
            Err(e) => { let m = clean_error(&e.to_string()); Err(SyncError::State(if m.is_empty() { nope.to_owned() } else { m })) }
        }
    }

    /// A moderator's own action: re-read the member rows and the mention roster at once (the
    /// matching `server:members_changed` event also arrives, but this paints sooner).
    async fn after_member_change(&self, server_id: &str) {
        let _ = self.members_refresh(server_id).await;
        let _ = self.refresh_roster(server_id, true).await;
        self.emit(EngineEvent::ServersChanged);
    }

    pub async fn member_kick(&self, server_id: &str, user_id: &str) -> Result<()> {
        self.mod_post(M::POST, &format!("/servers/{server_id}/members/{user_id}/kick"), Some(json!({})), server_id, "Failed to kick").await.map(|_| ())
    }
    pub async fn member_ban(&self, server_id: &str, user_id: &str) -> Result<()> {
        self.mod_post(M::POST, &format!("/servers/{server_id}/members/{user_id}/ban"), Some(json!({})), server_id, "Failed to ban").await.map(|_| ())
    }
    pub async fn member_unban(&self, server_id: &str, user_id: &str) -> Result<()> {
        self.mod_post(M::POST, &format!("/servers/{server_id}/members/{user_id}/unban"), Some(json!({})), server_id, "Failed to unban").await.map(|_| ())
    }
    /// Text timeout; `minutes == 0` ends it (the API's `duration_seconds: 0`).
    pub async fn member_mute(&self, server_id: &str, user_id: &str, minutes: u32) -> Result<()> {
        let secs = if minutes == 0 { 0 } else { clamp_mute_minutes(minutes) * 60 };
        self.mod_post(M::POST, &format!("/servers/{server_id}/members/{user_id}/mute"), Some(json!({ "duration_seconds": secs })), server_id, "Failed to mute").await.map(|_| ())
    }
    /// Another member's nickname (MANAGE_NICKNAMES) — or your own (CHANGE_NICKNAME) through the
    /// same route; empty clears it. ≤ 32 characters.
    pub async fn member_set_nickname(&self, server_id: &str, user_id: &str, nickname: &str) -> Result<()> {
        let n = nickname.trim();
        if n.chars().count() > NICKNAME_MAX { return Err(SyncError::State(format!("Nicknames are at most {NICKNAME_MAX} characters."))); }
        let body = if n.is_empty() { json!({ "nickname": Value::Null }) } else { json!({ "nickname": n }) };
        self.mod_post(M::PATCH, &format!("/servers/{server_id}/members/{user_id}/nickname"), Some(body), server_id, "Failed to set nickname").await.map(|_| ())
    }
    /// Assign (`PUT`) or remove (`DELETE`) a role (MANAGE_ROLES; the server enforces hierarchy).
    pub async fn member_set_role(&self, server_id: &str, user_id: &str, role_id: &str, assigned: bool) -> Result<()> {
        let m = if assigned { M::PUT } else { M::DELETE };
        self.mod_post(m, &format!("/servers/{server_id}/members/{user_id}/roles/{role_id}"), if assigned { Some(json!({})) } else { None }, server_id, "Couldn't change that role").await.map(|_| ())
    }
    /// Owner only, with the account password as a step-up (never cached or logged).
    pub async fn transfer_ownership(&self, server_id: &str, new_owner: &str, password: &str) -> Result<()> {
        let r = self.api.request::<Value>(M::POST, &format!("/servers/{server_id}/transfer"), Some(&json!({ "new_owner_user_id": new_owner, "password": password })), true).await
            .map_err(|e| SyncError::State(if e.to_string().is_empty() { "Failed to transfer ownership".into() } else { e.to_string() }))?;
        let _ = r;
        let _ = self.refresh_servers().await;
        self.after_member_change(server_id).await;
        Ok(())
    }

    // ── bans ────────────────────────────────────────────────────────────────────────────

    pub async fn bans_list(&self, server_id: &str) -> Result<Vec<BanRow>> {
        let v: Value = self.api.request(M::GET, &format!("/servers/{server_id}/bans"), None::<&()>, true).await?;
        Ok(parse_bans(&v))
    }

    // ── invites ─────────────────────────────────────────────────────────────────────────

    /// All invites, history included (MANAGE_SERVER).
    pub async fn invites_list(&self, server_id: &str) -> Result<Vec<InviteRow>> {
        let v: Value = self.api.request(M::GET, &format!("/servers/{server_id}/invites"), None::<&()>, true).await?;
        Ok(parse_invites(&v))
    }

    /// `POST /servers/:sid/invites` with the dialog's limits (clamped to the API's range; `None`
    /// = never expires / unlimited uses). Returns the new invite.
    pub async fn invite_create_with(&self, server_id: &str, expires_in_seconds: Option<i64>, max_uses: Option<i64>) -> Result<InviteRow> {
        let mut body = serde_json::Map::new();
        if let Some(u) = clamp_uses(max_uses) { body.insert("max_uses".into(), u.into()); }
        if let Some(e) = clamp_expiry(expires_in_seconds) { body.insert("expires_in_seconds".into(), e.into()); }
        let v: Value = self.api.request(M::POST, &format!("/servers/{server_id}/invites"), Some(&Value::Object(body)), true).await
            .map_err(|e| SyncError::State(if e.status() == Some(403) { "You don’t have permission to invite people to this server.".into() } else if e.to_string().is_empty() { "Could not create an invite link.".into() } else { e.to_string() }))?;
        parse_invites(&json!([v])).into_iter().next().ok_or_else(|| SyncError::State("The server sent no invite.".into()))
    }

    /// The link the Invite People dialog opens on: the newest still-usable invite (listing needs
    /// MANAGE_SERVER, so a 403 just means "make one"), remembered per server for this session of
    /// the process so reopening doesn't mint another.
    pub async fn invite_open_default(&self, server_id: &str) -> Result<InviteRow> {
        let key = format!("srv_invite_session_v1:{server_id}");
        let now = cl_net::api::now_ms();
        let existing = match self.invites_list(server_id).await {
            Ok(list) => newest_usable(&list, now).cloned(),
            Err(_) => self.mod_get::<InviteRow>(&key).filter(|i| invite_state(i, now) == InviteState::Active),
        };
        if let Some(i) = existing { return Ok(i); }
        let made = self.invite_create_with(server_id, Some(168 * 3600), None).await?;
        self.mod_put(&key, &made);
        Ok(made)
    }

    /// Remember an invite this device made, so the dialog can find it again without MANAGE_SERVER.
    pub fn invite_remember(&self, server_id: &str, inv: &InviteRow) {
        self.mod_put(&format!("srv_invite_session_v1:{server_id}"), inv);
    }

    pub async fn invite_revoke(&self, server_id: &str, code: &str) -> Result<()> {
        let _: Value = self.api.request(M::DELETE, &format!("/servers/{server_id}/invites/{code}"), None::<&()>, true).await?;
        Ok(())
    }

    /// Who joined through an invite: `(user_id, username, discriminator, joined_at)`.
    pub async fn invite_uses(&self, server_id: &str, code: &str) -> Result<Vec<(String, Option<String>, Option<u32>, String)>> {
        let v: Value = self.api.request(M::GET, &format!("/servers/{server_id}/invites/{code}/uses"), None::<&()>, true).await?;
        Ok(v.as_array().into_iter().flatten().map(|u| (sv(u, "user_id").unwrap_or_default(), sv(u, "username"), u.get("discriminator").and_then(Value::as_u64).map(|d| d as u32), sv(u, "joined_at").unwrap_or_default())).collect())
    }

    /// The friends Invite People offers, recency-ordered (see [`build_invite_friends`]).
    pub fn invite_friends(&self, server_id: &str) -> Vec<InviteFriend> {
        let Some(f) = self.friends() else { return Vec::new() };
        let me = self.user_id().unwrap_or_default();
        let sources: Vec<FriendSource> = f.accepted.iter().map(|p| FriendSource { user_id: p.user_id.clone(), username: p.username.clone(), discriminator: p.discriminator, friends_since: p.at.clone() }).collect();
        let blocked: HashSet<String> = f.blocked.iter().map(|p| p.user_id.clone()).collect();
        let mut last: HashMap<String, i64> = HashMap::new();
        if let Ok(convs) = self.with_read(|s| repo::conversations(s.conn())) {
            for c in convs.iter().filter(|c| c.kind == "dm") {
                if let (Some(o), Some(t)) = (&c.other_user_id, c.last_order_at.as_deref().and_then(parse_iso_ms)) { last.entry(o.clone()).and_modify(|x| *x = (*x).max(t)).or_insert(t); }
            }
        }
        let members: Option<HashSet<String>> = self.members_cached(server_id).map(|c| c.members.into_iter().map(|m| m.user_id).collect());
        build_invite_friends(&sources, &last, &blocked, &me, members.as_ref(), cl_net::api::now_ms())
    }

    /// DM an invite to a friend as a `server_invite` message (the normal E2EE send path).
    pub async fn invite_send_to_friend(&self, user_id: &str, code: &str) -> Result<()> {
        let conv = self.open_dm(user_id).await?;
        let id = self.send_content(&conv, json!({ "type": "server_invite", "code": code }))?;
        self.flush_outbox().await;
        let sent = self.with_store(|s| repo::message(s.conn(), &id)).ok().flatten().is_some_and(|m| m.status == "sent");
        if sent { Ok(()) } else { Err(SyncError::State("Could not send the invite.".into())) }
    }

    // ── audit log ───────────────────────────────────────────────────────────────────────

    /// 50 newest entries, or the 50 before `before` (the last row's `created_at`: the API pages by
    /// timestamp — desktop passes the row id, which the API reads as a date and cannot parse).
    pub async fn audit_log(&self, server_id: &str, before: Option<&str>) -> Result<Vec<AuditRow>> {
        let mut path = format!("/servers/{server_id}/audit_log?limit={AUDIT_PAGE}");
        if let Some(b) = before { path.push_str("&before="); path.push_str(&url_component(b)); }
        let v: Value = self.api.request(M::GET, &path, None::<&()>, true).await?;
        Ok(parse_audit(&v))
    }

    // ── emojis ──────────────────────────────────────────────────────────────────────────

    /// `GET /servers/:sid/storage` for the emoji meter (display only; the API enforces).
    pub async fn server_storage(&self, server_id: &str) -> Option<StorageQuota> {
        let v: Value = self.api.request(M::GET, &format!("/servers/{server_id}/storage"), None::<&()>, true).await.ok()?;
        Some(StorageQuota {
            used_bytes: v.get("used_bytes").and_then(Value::as_u64)?,
            limit_bytes: v.get("limit_bytes").and_then(Value::as_u64)?,
            emoji_bytes: v.get("emoji_bytes").and_then(Value::as_u64),
            emoji_count: v.get("emoji_count").and_then(Value::as_u64).map(|c| c as u32),
            flat_plan: v.get("storage_plan").and_then(Value::as_str) == Some("flat25"),
        })
    }

    fn emoji_failure(e: cl_net::api::NetError) -> SyncError {
        let body = e.to_string();
        match emoji_error_copy(&body) {
            Some((_, copy)) => SyncError::State(copy),
            None => SyncError::State(if body.is_empty() { "Upload failed".into() } else { body }),
        }
    }

    /// Desktop `confirmAdd`: validate, encrypt the picture client-side (AES-256-GCM, a fresh key —
    /// the server only uses it to resize), `POST /attachments/initiate {server_id}`, PUT the
    /// ciphertext, then register `{name, attachment_id, key_b64, nonce_b64}`. The server
    /// centre-crops to 128 px and re-encrypts; there is no client-side resize (desktop doesn't).
    pub async fn emoji_upload(&self, server_id: &str, name: &str, bytes: Vec<u8>) -> Result<()> {
        use cl_crypto::blob;
        use cl_crypto::encoding::b64;
        let taken: Vec<String> = self.server_emojis(server_id).unwrap_or_default().into_iter().map(|e| e.name).collect();
        let (name, mime) = validate_emoji_upload(&bytes, name, &taken).map_err(SyncError::State)?;
        self.explicit_asset_gate(&bytes, &name, "emoji").await?;
        let key = blob::generate_file_key();
        let iv = blob::generate_iv();
        let ct = tokio::task::spawn_blocking({ let (k, iv) = (key.clone(), iv); move || blob::seal(k.as_ref(), &iv, &bytes) })
            .await.map_err(|e| SyncError::State(e.to_string()))?.map_err(|e| SyncError::Crypto(e.to_string()))?;
        let init: Value = self.api.request(M::POST, "/attachments/initiate", Some(&json!({ "size_bytes": ct.len(), "mime_type": mime, "server_id": server_id })), true).await.map_err(Self::emoji_failure)?;
        let (att, url) = (sv(&init, "attachment_id"), sv(&init, "upload_url"));
        let (Some(att), Some(url)) = (att, url) else { return Err(SyncError::State("The server sent no upload URL.".into())) };
        self.api.put_blob(&url, mime, ct, |_| {}).await.map_err(Self::emoji_failure)?;
        let _: Value = self.api.request(M::POST, &format!("/servers/{server_id}/emojis"), Some(&json!({ "name": name, "attachment_id": att, "key_b64": b64(key.as_ref()), "nonce_b64": b64(&iv) })), true).await.map_err(Self::emoji_failure)?;
        let _ = self.refresh_server_emojis(server_id).await;
        Ok(())
    }

    pub async fn emoji_rename(&self, server_id: &str, emoji_id: &str, name: &str) -> Result<()> {
        let name = name.trim().to_lowercase();
        if !is_emoji_name(&name) { return Err(SyncError::State(NAME_RULE_COPY.into())); }
        let _: Value = self.api.request(M::PATCH, &format!("/servers/{server_id}/emojis/{emoji_id}"), Some(&json!({ "name": name })), true).await
            .map_err(|e| SyncError::State(if e.to_string().is_empty() { "Rename failed".into() } else { e.to_string() }))?;
        let _ = self.refresh_server_emojis(server_id).await;
        Ok(())
    }

    pub async fn emoji_delete(&self, server_id: &str, emoji_id: &str) -> Result<()> {
        let _: Value = self.api.request(M::DELETE, &format!("/servers/{server_id}/emojis/{emoji_id}"), None::<&()>, true).await
            .map_err(|e| SyncError::State(if e.to_string().is_empty() { "Delete failed".into() } else { e.to_string() }))?;
        let _ = self.refresh_server_emojis(server_id).await;
        Ok(())
    }

    // ── events ──────────────────────────────────────────────────────────────────────────

    /// Side effects of server events this lane cares about (the generic handling in
    /// `on_server_event` still runs): `server:members_changed` forces the roster and the member
    /// rows to reload (W4 — the 5-minute roster cache used to hide kicks and nicknames), and a
    /// permission change re-reads the viewer's access and the restricted channels' viewer sets.
    pub(crate) fn on_server_mod_event(&self, name: &str, data: &Value) {
        let Some(sid) = sv(data, "server_id") else { return };
        match name {
            "server:members_changed" | "server:member_joined" | "server:member_left" => {
                let e = self.arc();
                tokio::spawn(async move {
                    let _ = e.refresh_roster(&sid, true).await;
                    if e.members_cached(&sid).is_some() { let _ = e.members_refresh(&sid).await; }
                    e.refresh_restricted_viewers(&sid).await;
                });
            }
            "server:permissions_changed" | "server:channels_changed" => {
                let e = self.arc();
                let perms = name == "server:permissions_changed";
                tokio::spawn(async move {
                    if perms { let _ = e.refresh_server_access(&sid).await; let _ = e.refresh_roster(&sid, true).await; }
                    if e.members_cached(&sid).is_some() { let _ = e.members_refresh(&sid).await; }
                    e.refresh_restricted_viewers(&sid).await;
                });
            }
            _ => {}
        }
    }

    /// Revalidate the viewer sets this device already holds for a server's restricted channels.
    async fn refresh_restricted_viewers(&self, server_id: &str) {
        let Some(l) = self.server_layout(server_id) else { return };
        for c in l.channels.iter().filter(|c| c.view_scope == "restricted" && self.channel_viewers_cached(&c.channel_id).is_some()) {
            let _ = self.channel_viewers_refresh(server_id, &c.channel_id).await;
        }
    }
}

/// The API's message without the transport's " (HTTP 403)" suffix (desktop shows the message only).
pub fn clean_error(m: &str) -> String {
    match m.rfind(" (HTTP ") { Some(i) if m.ends_with(')') && m[i + 7..m.len() - 1].bytes().all(|b| b.is_ascii_digit()) => m[..i].to_owned(), _ => m.to_owned() }
}

fn url_component(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000; // 2027-01-15T08:00:00Z

    #[test]
    fn iso_parsing() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_iso_ms("2027-01-15T08:00:00Z"), Some(NOW));
        assert_eq!(parse_iso_ms("2027-01-15T08:00:00.250Z"), Some(NOW + 250));
        assert_eq!(parse_iso_ms("2027-01-15T10:00:00+02:00"), Some(NOW));
        assert_eq!(parse_iso_ms("2027-01-15T08:00:00.123456+00:00"), Some(NOW + 123));
        assert_eq!(parse_iso_ms("nonsense"), None);
        assert_eq!(parse_iso_ms("2027-13-15T08:00:00Z"), None);
    }

    #[test]
    fn relative_times_match_desktop() {
        assert_eq!(relative_time("2027-01-15T08:00:00Z", NOW + 30_000), "just now");
        assert_eq!(relative_time("2027-01-15T08:00:00Z", NOW + 5 * 60_000), "5m ago");
        assert_eq!(relative_time("2027-01-15T08:00:00Z", NOW + 3 * 3_600_000), "3h ago");
        assert_eq!(relative_time("2027-01-15T08:00:00Z", NOW + 49 * 3_600_000), "2d ago");
        assert_eq!(relative_time("2027-01-15T08:00:00Z", NOW - 1000), "just now", "clock skew never goes negative");
    }

    #[test]
    fn mute_state() {
        assert!(is_muted(Some("2027-01-15T09:00:00Z"), NOW));
        assert!(!is_muted(Some("2027-01-15T07:00:00Z"), NOW));
        assert!(!is_muted(None, NOW));
        assert!(!is_muted(Some("junk"), NOW));
    }

    #[test]
    fn invite_limits_clamp_like_desktop() {
        assert_eq!(clamp_expiry(None), None, "never expires passes through");
        assert_eq!(clamp_expiry(Some(1)), Some(60));
        assert_eq!(clamp_expiry(Some(60)), Some(60));
        assert_eq!(clamp_expiry(Some(60 * 60 * 24 * 31)), Some(60 * 60 * 24 * 30));
        assert_eq!(clamp_uses(None), None);
        assert_eq!(clamp_uses(Some(0)), Some(1));
        assert_eq!(clamp_uses(Some(5000)), Some(1000));
        assert_eq!(clamp_uses(Some(25)), Some(25));
        assert_eq!(to_seconds(90.0, "minutes"), 5400);
        assert_eq!(to_seconds(2.0, "hours"), 7200);
        assert_eq!(to_seconds(1.5, "days"), 129_600);
        assert_eq!(to_seconds(f64::NAN, "days"), 0);
        // "30 min" is the 0.5 h preset: 1800 s, inside the range.
        assert_eq!(clamp_expiry(Some((0.5f64 * 3600.0).round() as i64)), Some(1800));
    }

    fn inv(code: &str, created: &str, expires: Option<&str>, max: Option<u32>, uses: u32) -> InviteRow {
        InviteRow { code: code.into(), created_at: created.into(), expires_at: expires.map(Into::into), max_uses: max, uses, ..Default::default() }
    }

    #[test]
    fn invite_liveness_and_newest_usable() {
        let dead_exp = inv("a", "2027-01-14T08:00:00Z", Some("2027-01-15T07:00:00Z"), None, 0);
        let dead_used = inv("b", "2027-01-15T06:00:00Z", None, Some(3), 3);
        let old_ok = inv("c", "2027-01-10T08:00:00Z", None, None, 0);
        let new_ok = inv("d", "2027-01-15T07:00:00Z", Some("2027-01-16T08:00:00Z"), Some(10), 4);
        assert_eq!(invite_state(&dead_exp, NOW), InviteState::Expired);
        assert_eq!(invite_state(&dead_used, NOW), InviteState::Exhausted);
        assert_eq!(invite_state(&new_ok, NOW), InviteState::Active);
        let list = [dead_exp, dead_used, old_ok, new_ok];
        assert_eq!(newest_usable(&list, NOW).map(|i| i.code.as_str()), Some("d"), "newest first among the usable");
        assert!(newest_usable(&list[..2], NOW).is_none(), "every invite spent");
    }

    #[test]
    fn invite_description() {
        assert_eq!(describe_invite(&inv("x", "", None, None, 0), NOW), "Never expires · unlimited uses");
        assert_eq!(describe_invite(&inv("x", "", Some("2027-01-15T11:00:00Z"), Some(10), 4), NOW), "Expires in 3h · 6 of 10 uses left");
        assert_eq!(describe_invite(&inv("x", "", Some("2027-01-15T08:20:00Z"), None, 0), NOW), "Expires in under an hour · unlimited uses");
        assert_eq!(describe_invite(&inv("x", "", Some("2027-01-22T08:00:00Z"), Some(1), 0), NOW), "Expires in 7 days · 1 of 1 uses left");
        assert_eq!(invite_link("AbC-_1"), "https://cipherline.chat/invite/AbC-_1");
    }

    #[test]
    fn invites_parse_the_wire() {
        let v = json!([{ "code": "abc", "server_id": "s", "inviter_user_id": "u", "inviter_username": "alice", "inviter_discriminator": 42,
            "created_at": "2027-01-15T08:00:00.000Z", "expires_at": null, "max_uses": 5, "uses": 2 }, { "nocode": 1 }]);
        let l = parse_invites(&v);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].max_uses, l[0].uses, l[0].expires_at.clone()), (Some(5), 2, None));
        assert_eq!(user_tag(l[0].inviter_username.as_deref(), l[0].inviter_discriminator), "alice#0042");
        assert_eq!(user_tag(None, None), "Unknown");
        assert_eq!(user_tag(Some("bob"), Some(0)), "bob");
    }

    fn fs(id: &str, name: &str, disc: Option<u32>, since: Option<&str>) -> FriendSource {
        FriendSource { user_id: id.into(), username: name.into(), discriminator: disc, friends_since: since.map(Into::into) }
    }

    #[test]
    fn invite_friends_order_by_recency_and_skip_blocked() {
        let friends = [
            fs("a", "Alice", Some(1), Some("2027-01-01T00:00:00Z")),
            fs("b", "Bob", Some(2), Some("2027-01-15T07:00:00Z")),   // added an hour ago
            fs("c", "Cara", Some(3), None),                            // no signal
            fs("d", "Dan", Some(4), Some("2027-01-02T00:00:00Z")),
            fs("e", "Eve", None, None),                                // blocked
            fs("me", "Me", None, None),
            fs("a", "AliceDup", None, None),
        ];
        let mut last = HashMap::new();
        last.insert("a".to_string(), NOW - 60_000); // chatted a minute ago: beats Bob
        last.insert("d".to_string(), NOW + 10 * 24 * 3_600_000); // far future = bad data, ignored
        let blocked: HashSet<String> = ["e".to_string()].into_iter().collect();
        let members: HashSet<String> = ["d".to_string()].into_iter().collect();
        let l = build_invite_friends(&friends, &last, &blocked, "me", Some(&members), NOW);
        let ids: Vec<&str> = l.iter().map(|f| f.user_id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "d", "c"], "message > new friend > older; no-signal last; blocked/self/dup dropped");
        assert_eq!((l[0].reason, l[1].reason, l[2].reason, l[3].reason), ("message", "new-friend", "new-friend", ""));
        assert!(l[2].in_server && !l[0].in_server);
        let recent = recent_invite_friends(&l, 2);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent_invite_friends(&l, RECENT_INVITE_LIMIT).len(), 3, "only friends with a signal lead");
    }

    #[test]
    fn invite_friend_search() {
        let friends = [fs("1", "marie", Some(12), None), fs("2", "Mario", Some(1234), None), fs("3", "Sam Marlow", Some(5), None), fs("4", "zed", None, None)];
        let l = build_invite_friends(&friends, &HashMap::new(), &HashSet::new(), "me", None, NOW);
        let names = |q: &str| search_invite_friends(&l, q).into_iter().map(|f| f.username).collect::<Vec<_>>();
        assert_eq!(names("mari"), ["marie", "Mario"], "prefix before word-start/anywhere, then A-Z");
        assert_eq!(names("mar"), ["marie", "Mario", "Sam Marlow"]);
        assert_eq!(names("mari#12"), ["marie", "Mario"], "12 matches #0012 (padded) and #1234 (prefix)");
        assert_eq!(names("#12"), ["marie", "Mario"]);
        assert_eq!(names("mari#99"), Vec::<String>::new());
        assert_eq!(names("zed#1"), Vec::<String>::new(), "no discriminator never matches a tag");
        assert_eq!(names("  "), Vec::<String>::new());
    }

    #[test]
    fn access_gates_mirror_desktop() {
        let none = Access::default();
        assert!(!none.any_tab() && !none.can_kick());
        let owner = Access { is_owner: true, perms: 0 };
        assert!(owner.tab_members() && owner.tab_audit() && owner.can_manage_emojis() && owner.can_create_invite());
        let admin = Access { is_owner: false, perms: bits::ADMINISTRATOR };
        assert!(admin.tab_bans() && admin.tab_invites());
        let mute_only = Access { is_owner: false, perms: bits::MUTE_MEMBERS };
        assert!(mute_only.tab_members() && mute_only.can_mute() && !mute_only.can_kick() && !mute_only.tab_bans());
        let nick = Access { is_owner: false, perms: bits::MANAGE_NICKNAMES };
        assert!(nick.tab_members() && nick.can_manage_nicknames());
        let emoji = Access { is_owner: false, perms: bits::MANAGE_EMOJIS };
        assert!(emoji.tab_emojis() && emoji.any_tab() && !emoji.tab_members());
        let invite = Access { is_owner: false, perms: bits::CREATE_INVITE };
        assert!(invite.can_create_invite() && !invite.tab_invites(), "CREATE_INVITE alone makes links but doesn't open the Invites tab");
        // High bits survive: the u64 the API sends is not truncated.
        assert!(Access { is_owner: false, perms: (1u64 << 40) | bits::VIEW_AUDIT_LOG }.tab_audit());
    }

    fn role(id: &str, name: &str, pos: i64, hoisted: bool, color: Option<&str>) -> RoleRow {
        RoleRow { role_id: id.into(), name: name.into(), position: pos, hoisted, color: color.map(Into::into), ..Default::default() }
    }
    fn view(id: &str, name: &str, nick: Option<&str>, status: &str, roles: &[&str]) -> MemberView {
        MemberView {
            row: MemberRow { user_id: id.into(), username: name.into(), nickname: nick.map(Into::into), status: status.into(), role_ids: roles.iter().map(|r| r.to_string()).collect(), ..Default::default() },
            status: status.into(), on_mobile: false, game: None, color: None, is_owner: false, is_me: false, icon: None, secondary: None,
        }
    }

    #[test]
    fn grouping_matches_the_desktop_panel() {
        let everyone = RoleRow { role_id: "ev".into(), name: "@everyone".into(), is_everyone: true, hoisted: true, ..Default::default() };
        let roles = vec![everyone, role("mod", "Moderators", 5, true, Some("#ff0000")), role("adm", "Admins", 9, true, None), role("vip", "VIP", 3, false, Some("#00ff00"))];
        let views = vec![
            view("1", "zoe", None, "online", &["mod"]),
            view("2", "amy", None, "online", &["mod", "adm"]),   // highest hoisted = Admins
            view("3", "bob", Some("Aaron"), "dnd", &["vip"]),    // VIP isn't hoisted → Online
            view("4", "cat", None, "offline", &["adm"]),         // offline = flat, whatever the role
            view("5", "dan", None, "away", &[]),
            view("6", "eve", None, "offline", &[]),
        ];
        let g = group_members(views, &roles);
        let shape: Vec<(String, Vec<String>)> = g.iter().map(|g| (g.title.clone(), g.members.iter().map(|m| m.display_name()).collect())).collect();
        assert_eq!(shape, vec![
            ("Admins — 1".to_string(), vec!["amy".to_string()]),
            ("Moderators — 1".to_string(), vec!["zoe".to_string()]),
            ("Online — 2".to_string(), vec!["Aaron".to_string(), "dan".to_string()]),
            ("Offline — 2".to_string(), vec!["cat".to_string(), "eve".to_string()]),
        ]);
        assert_eq!(g[0].key, "role:adm");
        assert_eq!(g[2].key, "online");
        assert!(group_members(vec![], &roles).is_empty());
    }

    #[test]
    fn colour_and_hoist_pick_the_highest_position() {
        let roles = vec![role("a", "A", 1, false, Some("#111111")), role("b", "B", 4, true, None), role("c", "C", 3, true, Some("#333333"))];
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(top_color(&ids(&["a", "b", "c"]), &roles), Some("#333333"), "B has no colour so C wins");
        assert_eq!(top_hoisted(&ids(&["a", "b", "c"]), &roles).map(|r| r.role_id.as_str()), Some("b"));
        assert_eq!(top_hoisted(&ids(&["a"]), &roles), None);
        assert_eq!(top_color(&[], &roles), None);
    }

    #[test]
    fn role_colours_off_the_wire() {
        assert_eq!(role_color_hex(Some(&json!(-1))), None, "-1 = no colour");
        assert_eq!(role_color_hex(Some(&json!(0xff0000))), Some("#ff0000".into()));
        assert_eq!(role_color_hex(Some(&json!(255))), Some("#0000ff".into()), "padded");
        assert_eq!(role_color_hex(Some(&json!("#ABCDEF"))), Some("#abcdef".into()));
        assert_eq!(role_color_hex(Some(&json!("red"))), None);
        assert_eq!(role_color_hex(None), None);
    }

    #[test]
    fn presence_resolution_follows_desktop() {
        // Live wins and an offline live entry carries no phone icon.
        assert_eq!(resolve_presence(Some(("dnd", true)), Some(("online", false)), true), ("dnd".into(), true));
        assert_eq!(resolve_presence(Some(("offline", true)), None, false), ("offline".into(), false));
        // No live entry: the row's snapshot until a complete presence snapshot has arrived…
        assert_eq!(resolve_presence(None, Some(("online", true)), false), ("online".into(), true));
        // …after which "not listed" means offline, whatever the row says.
        assert_eq!(resolve_presence(None, Some(("online", true)), true), ("offline".into(), false));
        assert_eq!(resolve_presence(None, None, false), ("offline".into(), false));
        // An unknown status string never renders as present.
        assert_eq!(resolve_presence(Some(("invisible", false)), None, false).0, "offline");
        // Your own row is your chosen status, whatever the presence map says (it never lists you).
        assert_eq!(own_presence_status("dnd"), "dnd");
        assert_eq!(own_presence_status("away"), "away");
        assert_eq!(own_presence_status("offline"), "offline");
        assert_eq!(own_presence_status("invisible"), "offline");
    }

    #[test]
    fn members_parse_the_wire() {
        let v = json!([
            { "user_id": "u1", "username": "amy", "discriminator": 7, "nickname": "  A  ", "avatar_url": "av1", "status": "online", "on_mobile": true, "muted_until": "2027-01-15T09:00:00Z", "role_ids": ["r1", "r2"] },
            { "user_id": "u2", "username": "bob", "status": "offline", "on_mobile": true, "nickname": "  ", "role_ids": "{r3,r4}" },
            { "user_id": "u3", "status": "weird" },
            { "username": "no id" },
        ]);
        let m = parse_members(&v);
        assert_eq!(m.len(), 3);
        assert_eq!((m[0].nickname.as_deref(), m[0].on_mobile, m[0].role_ids.len()), (Some("A"), true, 2));
        assert_eq!((m[1].nickname.clone(), m[1].on_mobile, m[1].role_ids.clone()), (None, false, vec!["r3".to_string(), "r4".to_string()]));
        assert_eq!(m[2].status, "offline");
        let roles = parse_roles(&json!([{ "role_id": "r1", "name": "Mods", "color": 16711680, "position": 3, "hoisted": true, "is_everyone": false, "mentionable": true }, { "role_id": "r0", "name": "@everyone", "color": -1, "position": 0, "is_everyone": true }]));
        assert_eq!(roles[0].color.as_deref(), Some("#ff0000"));
        assert!(roles[0].hoisted && roles[0].mentionable && roles[1].is_everyone && roles[1].color.is_none());
    }

    #[test]
    fn member_search_is_a_username_substring() {
        let m = MemberRow { user_id: "u1".into(), username: "MariaK".into(), ..Default::default() };
        assert!(matches_search(&m, "aria") && matches_search(&m, "  MARIA ") && matches_search(&m, ""));
        assert!(!matches_search(&m, "zed"));
        let nameless = MemberRow { user_id: "abc-123".into(), ..Default::default() };
        assert!(matches_search(&nameless, "abc"), "falls back to the id like desktop");
    }

    #[test]
    fn viewers_parse_strictly() {
        assert_eq!(parse_viewers(&json!({ "all": true })), Some(Viewers { all: true, ids: vec![] }));
        assert_eq!(parse_viewers(&json!({ "all": false, "user_ids": ["a", "b"] })).unwrap().ids, ["a", "b"]);
        assert_eq!(parse_viewers(&json!({ "all": false })), None, "a restricted answer without ids is malformed");
        assert_eq!(parse_viewers(&json!({ "all": false, "user_ids": ["a", 3] })), None);
        assert_eq!(parse_viewers(&json!({})), None);
        assert_eq!(parse_viewers(&json!("all")), None);
    }

    #[test]
    fn emoji_names_follow_the_desktop_rules() {
        assert_eq!(sanitize_emoji_name_input("Red Heart"), "red_heart");
        assert_eq!(sanitize_emoji_name_input("red-heart"), "red_heart");
        assert_eq!(sanitize_emoji_name_input("Ünï!cöde"), "ncde");
        assert_eq!(sanitize_emoji_name_input(&"a".repeat(40)).len(), 32);
        assert_eq!(emoji_name_from_file("My Cool-Pic.png"), "my_cool_pic");
        assert_eq!(emoji_name_from_file(".png"), "_png", "a leading dot is not an extension");
        assert_eq!(emoji_name_from_file("***.png"), "___");
        assert_eq!(emoji_name_from_file(""), "emoji");
    }

    const PNG: [u8; 12] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0];

    #[test]
    fn emoji_upload_validation() {
        let taken = vec!["wave".to_string()];
        assert_eq!(validate_emoji_upload(&PNG, " Party ", &taken), Ok(("party".into(), "image/png")), "lowercased + trimmed");
        assert_eq!(validate_emoji_upload(&PNG, "wave", &taken), Err("An emoji named \"wave\" already exists on this server.".into()));
        assert_eq!(validate_emoji_upload(&PNG, "a", &taken), Err(NAME_RULE_COPY.into()), "2 characters minimum");
        assert_eq!(validate_emoji_upload(&PNG, "no spaces", &taken), Err(NAME_RULE_COPY.into()));
        assert_eq!(validate_emoji_upload(&PNG, &"x".repeat(33), &taken), Err(NAME_RULE_COPY.into()));
        assert!(validate_emoji_upload(&PNG, &"x".repeat(32), &taken).is_ok());
        assert_eq!(validate_emoji_upload(b"GIF89a....", "ok", &[]).unwrap().1, "image/gif");
        assert_eq!(validate_emoji_upload(b"<svg></svg>", "ok", &[]), Err("Unsupported file type. Use JPG, PNG, WEBP, or GIF.".into()));
        let mut big = PNG.to_vec();
        big.resize(EMOJI_MAX_BYTES + 1, 0);
        assert_eq!(validate_emoji_upload(&big, "ok", &[]), Err("File is 5.0 MB. Maximum is 5 MB.".into()));
        big.truncate(EMOJI_MAX_BYTES);
        assert!(validate_emoji_upload(&big, "ok", &[]).is_ok(), "exactly 5 MiB is allowed");
    }

    #[test]
    fn emoji_refusals_use_desktop_copy() {
        let (t, m) = emoji_error_copy(r#"{"code":"STORAGE_QUOTA_EXCEEDED","limit_bytes":26214400,"used_bytes":26000000,"storage_plan":"flat25"}"#).unwrap();
        assert_eq!(t, "Server storage full");
        assert_eq!(m, "This emoji doesn't fit in the server's storage (24.8 MB of 25.0 MB used). Remove some emojis or server saves to make room.");
        let (t, m) = emoji_error_copy(r#"{"code":"EMOJI_COUNT_LIMIT","limit":1000}"#).unwrap();
        assert_eq!((t.as_str(), m.as_str()), ("Emoji limit reached", "This server has reached its maximum of 1,000 custom emojis. Remove one you no longer use to add another."));
        assert!(emoji_error_copy(r#"{"code":"OTHER"}"#).is_none());
        assert!(emoji_error_copy("not json").is_none());
        assert_eq!(emoji_near_message(950), "This server has 950 custom emojis — close to the maximum of 1,000.");
        assert!(StorageQuota { used_bytes: 10, limit_bytes: 10, ..Default::default() }.full());
        assert!(!StorageQuota { used_bytes: 9, limit_bytes: 10, ..Default::default() }.full());
        assert!(!StorageQuota::default().full(), "an unknown limit never pre-blocks");
    }

    #[test]
    fn moderation_copy_matches_the_dialog() {
        let (t, sub, rows, hint, verb) = member_action_copy("kick", "Amy", "Crew");
        assert_eq!((t.as_str(), verb, hint), ("Kick Amy from Crew?", "Kick", "Use Ban to keep them out"));
        assert_eq!(sub, "They are removed from the server right away.");
        assert_eq!(rows[1], "Can rejoin with an invite link");
        let (t, sub, rows, hint, verb) = member_action_copy("ban", "Amy", "Crew");
        assert_eq!((t.as_str(), verb, hint), ("Ban Amy from Crew?", "Ban", "Undo in Settings → Bans"));
        assert_eq!(sub, "They are removed and kept out until you unban them.");
        assert_eq!(rows[1], "Can not rejoin, even with an invite link");
        assert_eq!((clamp_mute_minutes(0), clamp_mute_minutes(10), clamp_mute_minutes(99_999)), (1, 10, 10_080));
    }

    #[test]
    fn audit_and_bans_parse() {
        let a = parse_audit(&json!([{ "id": "e1", "action": "member.kick", "created_at": "2027-01-15T08:00:00Z", "actor_username": "amy", "target_user_id": "u2", "target_username": "bob" }, { "id": 7, "action": "invite.create", "created_at": "x" }, { "id": "e3" }]));
        assert_eq!(a.len(), 2, "a row without an action is dropped");
        assert_eq!((a[0].actor_username.as_deref(), a[0].target_username.as_deref()), (Some("amy"), Some("bob")));
        assert_eq!(a[1].id, "7");
        assert_eq!(audit_tone("member.ban"), "flash");
        assert_eq!(audit_tone("member.unban"), "ok");
        assert_eq!(audit_tone("member.mute"), "glow");
        assert_eq!(audit_tone("role.create"), "lume");
        assert_eq!(audit_tone("invite.create"), "muted");
        let b = parse_bans(&json!([{ "user_id": "u", "username": "bob", "discriminator": 3, "ban_reason": null, "banned_at": "2027-01-15T08:00:00Z" }]));
        assert_eq!((b[0].username.as_deref(), b[0].ban_reason.clone()), (Some("bob"), None));
        assert_eq!(url_component("2027-01-15T08:00:00.000Z"), "2027-01-15T08%3A00%3A00.000Z");
    }

    #[test]
    fn transport_suffix_is_stripped() {
        assert_eq!(clean_error("Cannot moderate a member with an equal or higher role (HTTP 403)"), "Cannot moderate a member with an equal or higher role");
        assert_eq!(clean_error("plain"), "plain");
        assert_eq!(clean_error("odd (HTTP x)"), "odd (HTTP x)");
    }

    #[test]
    fn thousands_grouping() {
        assert_eq!((group_thousands(7), group_thousands(1000), group_thousands(1_234_567)), ("7".into(), "1,000".into(), "1,234,567".into()));
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
    }
}
