//! Server administration, lane A (docs/handoff/srv-admin.md): server-level permissions and the
//! settings-tab gating, the full role editor model, channel / category CRUD + reorder, per-role
//! and per-member permission overrides, and the client-side effective-permission mirror.
//!
//! Desktop is the source of truth: `packages/shared/permissions.ts` (bits), `roles/permissions.ts`
//! (labels + descriptions + override-editor rows), `utils/serverSettingsAccess.ts`,
//! `roles/{roleOrder,roleReorderMath}.ts`, `utils/roleColor.ts`, `channelPerms/{effectivePermissions,
//! channelPresets,saveOverrides}.ts`. Everything here is a UX mirror: the server enforces each of
//! these independently (hierarchy, escalation, self-lockout).
use std::collections::HashSet;

use cl_store::repo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

// ── permission bits (packages/shared/permissions.ts) ──────────────────────────────────

pub mod bits {
    pub const ADMINISTRATOR: u64 = 1 << 0;
    pub const MANAGE_SERVER: u64 = 1 << 1;
    pub const MANAGE_ROLES: u64 = 1 << 2;
    pub const MANAGE_CHANNELS: u64 = 1 << 3;
    pub const KICK_MEMBERS: u64 = 1 << 4;
    pub const BAN_MEMBERS: u64 = 1 << 5;
    pub const CREATE_INVITE: u64 = 1 << 6;
    pub const MUTE_MEMBERS: u64 = 1 << 7;
    pub const VIEW_AUDIT_LOG: u64 = 1 << 8;
    pub const CHANGE_NICKNAME: u64 = 1 << 9;
    pub const MANAGE_NICKNAMES: u64 = 1 << 10;
    pub const MODERATE_CALL_MEDIA: u64 = 1 << 11;
    pub const MANAGE_CALL_MEMBERS: u64 = 1 << 12;
    pub const MANAGE_EMOJIS: u64 = 1 << 13;
    /// Card styles on messages in this channel (desktop STYLE_MESSAGES, bit 14).
    pub const STYLE_MESSAGES: u64 = 1 << 14;
    pub const VIEW_CHANNEL: u64 = 1 << 16;
    pub const SEND_MESSAGES: u64 = 1 << 17;
    pub const MANAGE_MESSAGES: u64 = 1 << 18;
    pub const EMBED_LINKS: u64 = 1 << 19;
    pub const ATTACH_FILES: u64 = 1 << 20;
    pub const READ_MESSAGE_HISTORY: u64 = 1 << 21;
    pub const MENTION_EVERYONE: u64 = 1 << 22;
    pub const ADD_REACTIONS: u64 = 1 << 23;
    pub const CONNECT: u64 = 1 << 24;
    pub const SPEAK: u64 = 1 << 25;
    pub const VIDEO: u64 = 1 << 26;
    pub const SCREEN_SHARE: u64 = 1 << 27;
    pub const PRIORITY_SPEAKER: u64 = 1 << 28;
    pub const ANNOTATE: u64 = 1 << 29;
    pub const SAVE_MESSAGES: u64 = 1 << 30;
    pub const START_CALLS: u64 = 1 << 31;

    /// `ALL_PERMISSIONS`: the OR of every defined bit (an owner / administrator resolves to it).
    pub const ALL: u64 = ADMINISTRATOR | MANAGE_SERVER | MANAGE_ROLES | MANAGE_CHANNELS | KICK_MEMBERS | BAN_MEMBERS
        | CREATE_INVITE | MUTE_MEMBERS | VIEW_AUDIT_LOG | CHANGE_NICKNAME | MANAGE_NICKNAMES | MODERATE_CALL_MEDIA
        | MANAGE_CALL_MEMBERS | MANAGE_EMOJIS | VIEW_CHANNEL | SEND_MESSAGES | MANAGE_MESSAGES | EMBED_LINKS
        | ATTACH_FILES | READ_MESSAGE_HISTORY | MENTION_EVERYONE | ADD_REACTIONS | CONNECT | SPEAK | VIDEO
        | SCREEN_SHARE | PRIORITY_SPEAKER | ANNOTATE | SAVE_MESSAGES | START_CALLS;
}

pub fn parse_bits(s: &str) -> u64 {
    s.trim().parse::<u64>().unwrap_or(0)
}

/// `hasPermission`.
pub fn has(perms: u64, bit: u64) -> bool {
    perms & bit == bit
}

// ── permission descriptors (roles/permissions.ts) ─────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelKind {
    Text,
    Huddle,
}

impl ChannelKind {
    pub fn parse(s: &str) -> Self {
        if s == "huddle" { Self::Huddle } else { Self::Text }
    }
    fn ix(self) -> usize {
        match self { Self::Text => 0, Self::Huddle => 1 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Access,
    Participate,
    Moderate,
}

pub struct Desc {
    pub key: &'static str,
    pub label: &'static str,
    pub bit: u64,
    pub danger: bool,
    pub description: &'static str,
    /// Extra channel kinds this descriptor opts into beyond its group's.
    pub extra_kinds: &'static [ChannelKind],
    pub server_only: bool,
    pub section: Section,
    /// Per-kind wording in a channel editor: [text, huddle].
    pub ch_label: [Option<&'static str>; 2],
    pub ch_desc: [Option<&'static str>; 2],
}

pub struct Group {
    pub title: &'static str,
    pub kinds: &'static [ChannelKind],
    pub perms: &'static [Desc],
}

use ChannelKind::{Huddle, Text};
use Section::{Access, Moderate, Participate};

const fn d(key: &'static str, label: &'static str, bit: u64, description: &'static str) -> Desc {
    Desc { key, label, bit, danger: false, description, extra_kinds: &[], server_only: false, section: Participate, ch_label: [None, None], ch_desc: [None, None] }
}

pub static GROUPS: &[Group] = &[
    Group { title: "General Server", kinds: &[], perms: &[
        Desc { danger: true, ..d("ADMINISTRATOR", "Administrator", bits::ADMINISTRATOR, "Bypasses every other permission. Grant only to fully trusted roles.") },
        d("MANAGE_SERVER", "Manage Server", bits::MANAGE_SERVER, "Edit server name, icon, banner."),
        d("MANAGE_ROLES", "Manage Roles", bits::MANAGE_ROLES, "Create, edit, delete, and assign roles below their own."),
        Desc { extra_kinds: &[Huddle], section: Moderate, ch_label: [None, Some("Manage Calls")], ch_desc: [None, Some("Rename or end calls in this channel.")],
            ..d("MANAGE_CHANNELS", "Manage Channels", bits::MANAGE_CHANNELS, "Create, edit, delete channels & categories.") },
        d("VIEW_AUDIT_LOG", "View Audit Log", bits::VIEW_AUDIT_LOG, "Read the moderation history."),
        d("CREATE_INVITE", "Create Invite", bits::CREATE_INVITE, "Generate invite links to this server."),
        d("MANAGE_EMOJIS", "Manage Emojis", bits::MANAGE_EMOJIS, "Add, rename, and delete this server's custom emojis."),
    ] },
    Group { title: "Membership", kinds: &[], perms: &[
        d("KICK_MEMBERS", "Kick Members", bits::KICK_MEMBERS, "Remove members from the server."),
        d("BAN_MEMBERS", "Ban Members", bits::BAN_MEMBERS, "Permanently remove members and prevent re-joining."),
        d("MUTE_MEMBERS", "Mute Members (Text)", bits::MUTE_MEMBERS, "Server-wide text timeout — disables sending messages."),
        d("CHANGE_NICKNAME", "Change Own Nick", bits::CHANGE_NICKNAME, "Change your own nickname on this server."),
        d("MANAGE_NICKNAMES", "Manage Nicknames", bits::MANAGE_NICKNAMES, "Edit other members' nicknames."),
    ] },
    Group { title: "Text Channels", kinds: &[Text], perms: &[
        Desc { extra_kinds: &[Huddle], section: Access, ch_label: [Some("View Channel"), Some("View Calls Channel")],
            ch_desc: [Some("See this channel in the list."), Some("See this Calls channel and who is in its calls.")],
            ..d("VIEW_CHANNEL", "View Channels", bits::VIEW_CHANNEL, "See text channels.") },
        Desc { ch_desc: [Some("Post messages."), None], ..d("SEND_MESSAGES", "Send Messages", bits::SEND_MESSAGES, "") },
        Desc { section: Moderate, ..d("MANAGE_MESSAGES", "Manage Messages", bits::MANAGE_MESSAGES, "Delete others' messages, and pin messages (pinning also saves the message to the server).") },
        Desc { section: Moderate, ch_desc: [Some("Keep a message permanently instead of deleting it after 30 days."), None],
            ..d("SAVE_MESSAGES", "Save Messages to Server", bits::SAVE_MESSAGES, "Save messages to server — keep a message permanently instead of deleting it after 30 days. Saved messages count toward the server's storage.") },
        Desc { ch_desc: [Some("Show link previews."), None], ..d("EMBED_LINKS", "Embed Links", bits::EMBED_LINKS, "") },
        Desc { ch_desc: [Some("Upload files and images."), None], ..d("ATTACH_FILES", "Attach Files", bits::ATTACH_FILES, "") },
        Desc { section: Access, ch_desc: [Some("Read messages sent before they opened the channel."), None], ..d("READ_MESSAGE_HISTORY", "Read Message History", bits::READ_MESSAGE_HISTORY, "") },
        d("MENTION_EVERYONE", "Mention @everyone", bits::MENTION_EVERYONE, "Notify everyone or all online members at once."),
        Desc { ch_desc: [Some("React to messages."), None], ..d("ADD_REACTIONS", "Add Reactions", bits::ADD_REACTIONS, "") },
    ] },
    Group { title: "Voice & Calls", kinds: &[Huddle], perms: &[
        Desc { section: Access, ch_desc: [None, Some("Join calls in this channel. Starting a new one also needs Start Calls.")],
            ..d("CONNECT", "Connect", bits::CONNECT, "Join voice channels and Calls-channel calls.") },
        Desc { section: Access, ch_desc: [None, Some("Start a new call in this channel. Members without it can still join calls that are already running.")],
            ..d("START_CALLS", "Start Calls", bits::START_CALLS, "Start a new call in call channels. Members without it can still join calls that are already running.") },
        Desc { ch_desc: [None, Some("Unmute their microphone.")], ..d("SPEAK", "Speak", bits::SPEAK, "") },
        Desc { ch_desc: [None, Some("Turn their camera on.")], ..d("VIDEO", "Video", bits::VIDEO, "") },
        Desc { ch_desc: [None, Some("Share their screen.")], ..d("SCREEN_SHARE", "Screen Share", bits::SCREEN_SHARE, "") },
        d("ANNOTATE", "Annotate", bits::ANNOTATE, "Ask to draw on a camera or screen share during a call. The person streaming still has to approve each request."),
        Desc { section: Moderate, ..d("PRIORITY_SPEAKER", "Priority Speaker", bits::PRIORITY_SPEAKER, "Lowers others' volume while you speak.") },
        Desc { server_only: true, ..d("MODERATE_CALL_MEDIA", "Moderate Call Media", bits::MODERATE_CALL_MEDIA, "Server-mute, server-deafen, and turn off members' camera or screen share in calls.") },
        Desc { server_only: true, ..d("MANAGE_CALL_MEMBERS", "Manage Call Members", bits::MANAGE_CALL_MEMBERS, "Move members between calls and disconnect them from calls.") },
    ] },
];

/// One row of a channel / category override editor.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelPermRow {
    pub key: &'static str,
    pub bit: u64,
    pub label: &'static str,
    pub description: String,
    pub section: Section,
}

fn applies(g: &Group, p: &Desc, kind: ChannelKind) -> bool {
    !p.server_only && (g.kinds.contains(&kind) || p.extra_kinds.contains(&kind))
}

/// The override editor's rows for one channel kind, in role-editor order (`channelPermissionRows`).
pub fn channel_permission_rows(kind: ChannelKind) -> Vec<ChannelPermRow> {
    let mut out: Vec<ChannelPermRow> = Vec::new();
    for g in GROUPS {
        for p in g.perms {
            if !applies(g, p, kind) || out.iter().any(|r| r.key == p.key) { continue; }
            let i = kind.ix();
            let description = p.ch_desc[i].unwrap_or(p.description);
            out.push(ChannelPermRow { key: p.key, bit: p.bit, label: p.ch_label[i].unwrap_or(p.label), description: description.to_owned(), section: p.section });
        }
    }
    out
}

pub fn section_title(kind: ChannelKind, s: Section) -> &'static str {
    match (kind, s) {
        (_, Access) => "Access",
        (Text, Participate) => "Messaging",
        (Huddle, Participate) => "In a call",
        (_, Moderate) => "Moderation",
    }
}

/// The same rows bucketed into the editor's sections, empty sections dropped.
pub fn channel_permission_sections(kind: ChannelKind) -> Vec<(&'static str, Vec<ChannelPermRow>)> {
    let rows = channel_permission_rows(kind);
    [Access, Participate, Moderate].into_iter()
        .map(|s| (section_title(kind, s), rows.iter().filter(|r| r.section == s).cloned().collect::<Vec<_>>()))
        .filter(|(_, r)| !r.is_empty())
        .collect()
}

/// Every bit the editor for this kind shows — the scope of "Allow all" etc.
pub fn channel_permission_mask(kind: ChannelKind) -> u64 {
    channel_permission_rows(kind).iter().fold(0, |m, r| m | r.bit)
}

// ── role-editor helpers ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChipState {
    pub own: bool,
    pub via_everyone: bool,
    pub effective: bool,
}

/// `permissionChipState`: own = this role grants it, via_everyone = @everyone does (an OR, so
/// clearing `own` will not remove it), effective = what holders end up with.
pub fn chip_state(role_bits: u64, everyone_bits: u64, bit: u64, is_everyone_role: bool) -> ChipState {
    let own = has(role_bits, bit);
    let via_everyone = !is_everyone_role && has(everyone_bits, bit);
    ChipState { own, via_everyone, effective: own || via_everyone }
}

/// `countGroup`: (own, via-@everyone-only, total) for a group's header counter.
pub fn count_group(group: &Group, role_bits: u64, everyone_bits: u64, is_everyone_role: bool) -> (u32, u32, u32) {
    let (mut own, mut via) = (0, 0);
    for p in group.perms {
        let s = chip_state(role_bits, everyone_bits, p.bit, is_everyone_role);
        if s.own { own += 1 } else if s.via_everyone { via += 1 }
    }
    (own, via, group.perms.len() as u32)
}

/// `togglePermissionBit`.
pub fn toggle_bit(bits: u64, bit: u64) -> u64 {
    if has(bits, bit) { bits & !bit } else { bits | bit }
}

/// `roleColorHexFromInt`: `#rrggbb`, `None` for -1 ("no colour").
pub fn role_color_hex(c: i64) -> Option<String> {
    if c == -1 { None } else { Some(format!("#{:06x}", (c as u32) & 0xff_ffff)) }
}

/// `#rrggbb` / `rrggbb` → the packed int the API stores.
pub fn role_color_from_hex(hex: &str) -> Option<i64> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) { return None; }
    i64::from_str_radix(h, 16).ok()
}

/// The roster / role JSON `color` field: an int (the API), or a legacy `#rrggbb` string.
pub fn role_color_of_json(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Number(n) => role_color_hex(n.as_i64()?),
        Value::String(s) => role_color_from_hex(s).and_then(role_color_hex),
        _ => None,
    }
}

// ── admin role model ──────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AdminRole {
    pub role_id: String,
    pub name: String,
    /// Packed 24-bit RGB; -1 = no colour.
    pub color: i64,
    pub position: i64,
    pub permissions: u64,
    pub mentionable: bool,
    pub hoisted: bool,
    pub is_everyone: bool,
    /// Role icon (emoji or image refs); empty on a server that predates role icons.
    #[serde(default)]
    pub icon: crate::role_icon::RoleIconFields,
    /// GRADIENT end colour, packed 24-bit RGB; `None` = solid (-1 / absent on the wire, or a server that predates gradients).
    #[serde(default)]
    pub secondary_color: Option<i64>,
}

/// `sortRolesForDisplay`: highest position first, @everyone pinned last (stable).
pub fn sort_roles_for_display(roles: &mut [AdminRole]) {
    roles.sort_by(|a, b| a.is_everyone.cmp(&b.is_everyone).then(b.position.cmp(&a.position)));
}

/// `computeMovePosition`: the position that puts `draggable[from]` at index `to`, halfway
/// between its new neighbours (`draggable` is highest-position first, @everyone excluded).
pub fn compute_move_position(draggable: &[AdminRole], from: usize, to: usize) -> i64 {
    let mut order: Vec<&AdminRole> = draggable.iter().collect();
    if from >= order.len() { return 1; }
    let moved = order.remove(from);
    let to = to.min(order.len());
    order.insert(to, moved);
    let upper = if to > 0 { order[to - 1].position } else { order.get(1).map(|r| r.position).unwrap_or(0) + 1000 };
    let lower = if to + 1 < order.len() { order[to + 1].position } else { 0 };
    ((upper + lower).div_euclid(2)).max(1)
}

fn role_from_json(r: &Value) -> Option<AdminRole> {
    Some(AdminRole {
        role_id: sv(r, "role_id").or_else(|| sv(r, "id"))?,
        name: sv(r, "name").unwrap_or_default(),
        color: r.get("color").and_then(Value::as_i64).unwrap_or(-1),
        position: r.get("position").and_then(Value::as_i64).unwrap_or(0),
        permissions: r.get("permissions").map(|p| match p { Value::String(s) => parse_bits(s), Value::Number(n) => n.as_u64().unwrap_or(0), _ => 0 }).unwrap_or(0),
        mentionable: r.get("mentionable").and_then(Value::as_bool).unwrap_or(false),
        hoisted: r.get("hoisted").and_then(Value::as_bool).unwrap_or(false),
        is_everyone: r.get("is_everyone").and_then(Value::as_bool).unwrap_or(false),
        icon: crate::role_icon::RoleIconFields::from_json(r),
        secondary_color: r.get("secondary_color").and_then(Value::as_i64).filter(|c| (0..=0xff_ffff).contains(c)),
    })
}

fn sv(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned)
}

// ── settings-tab gating (utils/serverSettingsAccess.ts) ───────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettingsAccess {
    pub is_owner: bool,
    pub overview: bool,
    pub storage: bool,
    pub roles: bool,
    pub members: bool,
    pub invites: bool,
    pub bans: bool,
    pub audit: bool,
    pub emojis: bool,
    pub can_open: bool,
    pub can_create_invite: bool,
    /// MANAGE_CHANNELS or ADMINISTRATOR (`ServerChannelList` `canManage`): owners resolve to ALL.
    pub can_manage_channels: bool,
}

pub fn settings_access(perms: u64, is_owner: bool) -> SettingsAccess {
    let all = is_owner || has(perms, bits::ADMINISTRATOR);
    let h = |b: u64| all || has(perms, b);
    let mut a = SettingsAccess {
        is_owner,
        overview: h(bits::MANAGE_SERVER),
        storage: h(bits::MANAGE_SERVER),
        roles: h(bits::MANAGE_ROLES),
        members: all || has(perms, bits::KICK_MEMBERS) || has(perms, bits::BAN_MEMBERS) || has(perms, bits::MUTE_MEMBERS)
            || has(perms, bits::MANAGE_NICKNAMES) || has(perms, bits::MANAGE_ROLES),
        invites: h(bits::MANAGE_SERVER),
        bans: h(bits::BAN_MEMBERS),
        audit: h(bits::VIEW_AUDIT_LOG),
        emojis: h(bits::MANAGE_EMOJIS),
        can_open: false,
        can_create_invite: h(bits::CREATE_INVITE),
        can_manage_channels: h(bits::MANAGE_CHANNELS),
    };
    a.can_open = a.overview || a.storage || a.roles || a.members || a.invites || a.bans || a.audit || a.emojis;
    a
}

// ── overrides + the effective-permission mirror (channelPerms/effectivePermissions.ts) ─

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Override {
    /// `role` | `member`
    pub target_kind: String,
    pub target_id: String,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Clone, Debug)]
pub struct Tier {
    pub kind: &'static str, // "category" | "channel"
    pub label: String,
    pub overrides: Vec<Override>,
}

pub enum Subject<'a> {
    Member { user_id: &'a str, role_ids: &'a [String], muted_until_ms: Option<i64> },
    Role { role_id: &'a str },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    Owner,
    Admin(String),
    Base { allowed: bool, role: Option<String> },
    Override { allowed: bool, tier_kind: &'static str, tier_label: String, target: &'static str, role: Option<String> },
    Muted,
}

pub struct Resolution {
    pub perms: u64,
    /// `owner` | `admin` when the short-circuit applied.
    pub short_circuit: Option<&'static str>,
    base: u64,
    base_sources: Vec<AdminRole>,
    steps: Vec<Step>,
    muted: bool,
    reason_fixed: Option<Reason>,
}

struct Step {
    allow: u64,
    deny: u64,
    tier_kind: &'static str,
    tier_label: String,
    target: &'static str,
    /// Role overrides contributing to this step (role name, allow, deny, position).
    roles: Vec<(String, u64, u64, i64)>,
    everyone_name: Option<String>,
}

pub const MUTE_STRIPPED: u64 = bits::SEND_MESSAGES | bits::SPEAK;

fn apply_override(perms: u64, allow: u64, deny: u64) -> u64 {
    (perms & !deny) | allow
}

/// `resolveEffective`: owner → all; base = @everyone OR assigned roles; ADMINISTRATOR → all;
/// per tier (category then channel) @everyone override → union of role overrides → member
/// override; an active timeout strips SEND_MESSAGES + SPEAK. Bit-exact with the API's resolver.
pub fn resolve_effective(roles: &[AdminRole], owner_user_id: Option<&str>, tiers: &[Tier], subject: &Subject, now_ms: i64) -> Resolution {
    let everyone = roles.iter().find(|r| r.is_everyone);
    let everyone_id = everyone.map(|r| r.role_id.as_str());
    let blank = |perms, sc, reason: Reason| Resolution { perms, short_circuit: sc, base: perms, base_sources: vec![], steps: vec![], muted: false, reason_fixed: Some(reason) };
    if let Subject::Member { user_id, .. } = subject {
        if owner_user_id.is_some_and(|o| o.eq_ignore_ascii_case(user_id)) {
            return blank(bits::ALL, Some("owner"), Reason::Owner);
        }
    }
    let assigned_ids: Vec<&str> = match subject {
        Subject::Member { role_ids, .. } => role_ids.iter().map(String::as_str).collect(),
        Subject::Role { role_id } => if Some(*role_id) == everyone_id { vec![] } else { vec![*role_id] },
    };
    let assigned: HashSet<&str> = assigned_ids.iter().copied().collect();
    let assigned_roles: Vec<&AdminRole> = assigned_ids.iter().filter_map(|id| roles.iter().find(|r| r.role_id == *id)).collect();
    let mut sources: Vec<AdminRole> = everyone.cloned().into_iter().collect();
    sources.extend(assigned_roles.iter().map(|r| (*r).clone()));
    let mut perms = sources.iter().fold(0, |m, r| m | r.permissions);
    if has(perms, bits::ADMINISTRATOR) {
        let name = sources.iter().filter(|r| has(r.permissions, bits::ADMINISTRATOR)).max_by_key(|r| r.position).map(|r| r.name.clone()).unwrap_or_else(|| "a role".into());
        return blank(bits::ALL, Some("admin"), Reason::Admin(name));
    }
    let base = perms;
    let mut steps: Vec<Step> = Vec::new();
    for t in tiers {
        let mk = |allow, deny, target, roles, everyone_name| Step { allow, deny, tier_kind: t.kind, tier_label: t.label.clone(), target, roles, everyone_name };
        if let Some(ev) = everyone_id.and_then(|id| t.overrides.iter().find(|o| o.target_kind == "role" && o.target_id == id)) {
            steps.push(mk(ev.allow, ev.deny, "everyone", vec![], everyone.map(|r| r.name.clone())));
        }
        let role_ovs: Vec<&Override> = t.overrides.iter().filter(|o| o.target_kind == "role" && Some(o.target_id.as_str()) != everyone_id && assigned.contains(o.target_id.as_str())).collect();
        let (mut allow, mut deny) = (0u64, 0u64);
        for o in &role_ovs { allow |= o.allow; deny |= o.deny; }
        if allow != 0 || deny != 0 {
            let rs = role_ovs.iter().map(|o| { let r = roles.iter().find(|r| r.role_id == o.target_id); (r.map(|r| r.name.clone()).unwrap_or_default(), o.allow, o.deny, r.map(|r| r.position).unwrap_or(-1)) }).collect();
            steps.push(mk(allow, deny, "role", rs, None));
        }
        if let Subject::Member { user_id, .. } = subject {
            if let Some(mo) = t.overrides.iter().find(|o| o.target_kind == "member" && o.target_id.eq_ignore_ascii_case(user_id)) {
                steps.push(mk(mo.allow, mo.deny, "member", vec![], None));
            }
        }
    }
    for s in &steps { perms = apply_override(perms, s.allow, s.deny); }
    let muted = matches!(subject, Subject::Member { muted_until_ms: Some(t), .. } if *t > now_ms);
    if muted { perms &= !MUTE_STRIPPED; }
    Resolution { perms, short_circuit: None, base, base_sources: sources, steps, muted, reason_fixed: None }
}

impl Resolution {
    pub fn has(&self, bit: u64) -> bool {
        has(self.perms, bit)
    }

    /// `explain`: which layer decided this bit.
    pub fn explain(&self, bit: u64) -> Reason {
        if let Some(r) = &self.reason_fixed { return r.clone(); }
        let mut on = has(self.base, bit);
        let mut reason = if on {
            Reason::Base { allowed: true, role: self.base_sources.iter().filter(|r| has(r.permissions, bit)).max_by_key(|r| r.position).map(|r| r.name.clone()) }
        } else { Reason::Base { allowed: false, role: None } };
        for s in &self.steps {
            for (is_allow, mask) in [(false, s.deny), (true, s.allow)] {
                if !has(mask, bit) { continue; }
                on = is_allow;
                let role = match s.target {
                    "everyone" => s.everyone_name.clone(),
                    "role" => s.roles.iter().filter(|(_, a, dn, _)| has(if is_allow { *a } else { *dn }, bit)).max_by_key(|x| x.3).map(|x| x.0.clone()),
                    _ => None,
                };
                reason = Reason::Override { allowed: is_allow, tier_kind: s.tier_kind, tier_label: s.tier_label.clone(), target: s.target, role };
            }
        }
        if on && self.muted && has(MUTE_STRIPPED, bit) { reason = Reason::Muted; }
        reason
    }
}

pub fn reason_allows(r: &Reason) -> bool {
    match r {
        Reason::Owner | Reason::Admin(_) => true,
        Reason::Muted => false,
        Reason::Base { allowed, .. } | Reason::Override { allowed, .. } => *allowed,
    }
}

fn mention(role: &str) -> String {
    if role.starts_with('@') { role.to_owned() } else { format!("@{role}") }
}

/// `describeReason` — desktop's wording.
pub fn describe_reason(r: &Reason) -> String {
    match r {
        Reason::Owner => "Server owner — everything allowed".into(),
        Reason::Admin(n) => format!("Admin via {} — everything allowed", mention(n)),
        Reason::Muted => "Removed by an active server timeout".into(),
        Reason::Base { allowed: false, .. } => "No role grants this".into(),
        Reason::Base { role: Some(n), .. } => format!("Allowed by {}{}", mention(n), if n.starts_with('@') { "" } else { " role" }),
        Reason::Base { role: None, .. } => "Allowed by role".into(),
        Reason::Override { allowed, tier_label, target, role, .. } => {
            let verb = if *allowed { "Allowed" } else { "Denied" };
            let who = if *target == "member" { "member override".to_owned() } else { role.as_deref().map(mention).unwrap_or_else(|| "a role".into()) };
            format!("{verb} by {tier_label} ({who})")
        }
    }
}

enum RotateOutcome {
    Done,
    /// Go round again through the normal path with this epoch-at-signal (None = unconditional).
    Retrigger(Option<i64>),
}

// ── override drafts, presets, save order (overrideDraft / channelPresets / saveOverrides) ─

pub type Draft = std::collections::BTreeMap<String, (u64, u64)>;

pub fn role_key(id: &str) -> String { format!("role:{id}") }
pub fn member_key(id: &str) -> String { format!("member:{id}") }

pub fn draft_from_rows(rows: &[Override]) -> Draft {
    rows.iter().filter(|o| o.allow != 0 || o.deny != 0)
        .map(|o| (if o.target_kind == "member" { member_key(&o.target_id) } else { role_key(&o.target_id) }, (o.allow, o.deny)))
        .collect()
}

/// What changed between two drafts: upserts (key, allow, deny) and deletes (key). The
/// @everyone upsert goes first, like desktop's save order.
pub fn diff_draft(baseline: &Draft, draft: &Draft, everyone_key: Option<&str>) -> (Vec<(String, u64, u64)>, Vec<String>) {
    let mut ups: Vec<(String, u64, u64)> = draft.iter().filter(|(k, v)| baseline.get(*k) != Some(v) && (v.0 != 0 || v.1 != 0)).map(|(k, v)| (k.clone(), v.0, v.1)).collect();
    ups.sort_by_key(|(k, _, _)| Some(k.as_str()) != everyone_key);
    let dels = baseline.keys().filter(|k| draft.get(*k).is_none_or(|v| v.0 == 0 && v.1 == 0)).cloned().collect();
    (ups, dels)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Public,
    Private,
    ReadOnly,
    Staff,
}

pub const STAFF_SIGNAL: u64 = bits::MANAGE_SERVER | bits::MANAGE_ROLES | bits::MANAGE_CHANNELS | bits::MANAGE_MESSAGES | bits::KICK_MEMBERS
    | bits::BAN_MEMBERS | bits::MUTE_MEMBERS | bits::MODERATE_CALL_MEDIA | bits::MANAGE_CALL_MEMBERS;

/// `staffRoleIds`: non-@everyone, non-admin roles that carry a moderation bit, highest first.
pub fn staff_role_ids(roles: &[AdminRole]) -> Vec<String> {
    let mut v: Vec<&AdminRole> = roles.iter().filter(|r| !r.is_everyone && !has(r.permissions, bits::ADMINISTRATOR) && r.permissions & STAFF_SIGNAL != 0).collect();
    v.sort_by(|a, b| b.position.cmp(&a.position));
    v.into_iter().map(|r| r.role_id.clone()).collect()
}

pub fn readonly_bits(kind: ChannelKind) -> u64 {
    if kind == Huddle { bits::SPEAK | bits::VIDEO | bits::SCREEN_SHARE } else { bits::SEND_MESSAGES }
}

/// `buildPreset`.
pub fn build_preset(id: Preset, kind: ChannelKind, everyone_role_id: &str, role_ids: &[String], member_ids: &[String], everyone_view_inherited_denied: bool) -> Draft {
    let mut out = Draft::new();
    let ev = role_key(everyone_role_id);
    let v = bits::VIEW_CHANNEL;
    let grant = |out: &mut Draft, b: u64| {
        for r in role_ids.iter().filter(|r| *r != everyone_role_id) { out.insert(role_key(r), (b, 0)); }
        for u in member_ids { out.insert(member_key(u), (b, 0)); }
    };
    match id {
        Preset::Public => { if everyone_view_inherited_denied { out.insert(ev, (v, 0)); } }
        Preset::Private | Preset::Staff => { out.insert(ev, (0, v)); grant(&mut out, v); }
        Preset::ReadOnly => {
            let b = readonly_bits(kind);
            out.insert(ev, (if everyone_view_inherited_denied { v } else { 0 }, b));
            grant(&mut out, b);
        }
    }
    out
}

/// `detectPreset`: which preset a draft is, plus the roles / members it names.
pub fn detect_preset(draft: &Draft, kind: ChannelKind, everyone_role_id: &str, staff_ids: &[String], mask: u64) -> (Option<Preset>, Vec<String>, Vec<String>) {
    let v = bits::VIEW_CHANNEL;
    let ev = role_key(everyone_role_id);
    let vis = |b: Option<&(u64, u64)>| b.map(|x| (x.0 & mask, x.1 & mask)).unwrap_or((0, 0));
    let entries: Vec<(&String, (u64, u64))> = draft.iter().map(|(k, b)| (k, vis(Some(b)))).filter(|(_, b)| b.0 != 0 || b.1 != 0).collect();
    let others: Vec<&(&String, (u64, u64))> = entries.iter().filter(|(k, _)| **k != ev).collect();
    let ev_bits = vis(draft.get(&ev));
    let role_ids: Vec<String> = others.iter().filter_map(|(k, _)| k.strip_prefix("role:").map(str::to_owned)).collect();
    let member_ids: Vec<String> = others.iter().filter_map(|(k, _)| k.strip_prefix("member:").map(str::to_owned)).collect();
    let only_grant = |b: u64| others.iter().all(|(_, x)| x.0 == b && x.1 == 0);
    if entries.is_empty() || (others.is_empty() && ev_bits == (v, 0)) { return (Some(Preset::Public), vec![], vec![]); }
    if ev_bits == (0, v) && only_grant(v) {
        let same_staff = member_ids.is_empty() && role_ids.len() == staff_ids.len() && role_ids.iter().all(|r| staff_ids.contains(r));
        return (Some(if same_staff && !role_ids.is_empty() { Preset::Staff } else { Preset::Private }), role_ids, member_ids);
    }
    let ro = readonly_bits(kind);
    if ev_bits.1 == ro && (ev_bits.0 == 0 || ev_bits.0 == v) && only_grant(ro) { return (Some(Preset::ReadOnly), role_ids, member_ids); }
    (None, role_ids, member_ids)
}

/// Desktop's plain-text name rule (`PLAIN_TEXT_REGEX`): letters, numbers, space, `'`, `-`, `_`, `.`.
pub fn is_plain_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '\'' | '-' | '_' | '.'))
}

/// Strip what the name rule does not allow (`toPlainText`).
pub fn to_plain_name(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '\'' | '-' | '_' | '.')).collect()
}

// ── engine: server-level permissions ──────────────────────────────────────────────────

fn perms_key(sid: &str) -> String { format!("server_perms_v1:{sid}") }
fn roles_key(sid: &str) -> String { format!("server_roles_v1:{sid}") }

fn err(e: impl ToString) -> SyncError {
    SyncError::State(e.to_string())
}

/// The API's message for a failed call, without the transport suffix, for the UI.
pub fn clean_error(e: &cl_net::NetError) -> String {
    match e {
        cl_net::NetError::Api { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// The member_join hand-off's waits; tests run them 100x faster.
fn join_scale(ms: u64) -> u64 { if cfg!(test) { ms / 100 } else { ms } }

fn nerr(e: cl_net::NetError) -> SyncError {
    SyncError::State(clean_error(&e))
}

use cl_net::reqwest::Method;

impl Engine {
    /// Cached server-level bits (0 = not loaded yet). The owner is every bit by definition.
    pub fn server_perms(&self, server_id: &str) -> u64 {
        if self.is_server_owner(server_id) { return bits::ALL; }
        self.with_read(|st| repo::meta_get(st.conn(), &perms_key(server_id))).ok().flatten().map(|s| parse_bits(&s)).unwrap_or(0)
    }

    /// `GET /servers/:id/me/permissions` → cached; an event fires when the bits changed.
    pub async fn refresh_server_perms(&self, server_id: &str) -> Result<u64> {
        let v: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/me/permissions"), None::<&()>, true).await.map_err(nerr)?;
        let p = parse_bits(v.get("permissions").and_then(Value::as_str).unwrap_or("0"));
        let before = self.with_store(|st| repo::meta_get(st.conn(), &perms_key(server_id))).ok().flatten();
        let now = p.to_string();
        if before.as_deref() != Some(&now) {
            self.with_store(|st| repo::meta_set(st.conn(), &perms_key(server_id), &now))?;
            self.emit(EngineEvent::ServersChanged);
        }
        Ok(p)
    }

    pub fn server_settings_access(&self, server_id: &str) -> SettingsAccess {
        settings_access(self.server_perms(server_id), self.is_server_owner(server_id))
    }

    // ── roles ─────────────────────────────────────────────────────────────────────────

    pub fn admin_roles(&self, server_id: &str) -> Vec<AdminRole> {
        self.with_read(|st| repo::meta_get(st.conn(), &roles_key(server_id))).ok().flatten()
            .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub(crate) fn put_roles_pub(&self, server_id: &str, roles: &[AdminRole]) { self.put_roles(server_id, roles) }

    fn put_roles(&self, server_id: &str, roles: &[AdminRole]) {
        if let Ok(j) = serde_json::to_string(roles) {
            let _ = self.with_store(|st| repo::meta_set(st.conn(), &roles_key(server_id), &j));
        }
        self.emit(EngineEvent::ServersChanged);
    }

    /// `GET /servers/:sid/roles`, sorted for display.
    pub async fn refresh_admin_roles(&self, server_id: &str) -> Result<Vec<AdminRole>> {
        let v: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/roles"), None::<&()>, true).await.map_err(nerr)?;
        let mut roles: Vec<AdminRole> = v.as_array().into_iter().flatten().filter_map(role_from_json).collect();
        sort_roles_for_display(&mut roles);
        self.put_roles(server_id, &roles);
        Ok(roles)
    }

    pub async fn create_role(&self, server_id: &str, name: &str) -> Result<AdminRole> {
        let name = name.trim();
        if name.is_empty() { return Err(err("Role name is required")); }
        if !is_plain_name(name) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
        let v: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/roles"), Some(&json!({ "name": name })), true).await.map_err(nerr)?;
        let created = role_from_json(&v).ok_or_else(|| err("Failed to create role"))?;
        let _ = self.refresh_admin_roles(server_id).await;
        let _ = self.refresh_roster(server_id, true).await;
        Ok(created)
    }

    /// One PATCH with any of the editable fields (`None` = untouched). The cache is updated
    /// optimistically by the caller's refresh; a failure leaves the cache as it was.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_role(&self, server_id: &str, role_id: &str, name: Option<&str>, color: Option<i64>, permissions: Option<u64>, mentionable: Option<bool>, hoisted: Option<bool>, position: Option<i64>) -> Result<()> {
        let mut body = serde_json::Map::new();
        if let Some(n) = name {
            let n = n.trim();
            if n.is_empty() || n.len() > 50 { return Err(err("Role name must be 1–50 characters")); }
            if !is_plain_name(n) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
            body.insert("name".into(), n.into());
        }
        if let Some(c) = color { body.insert("color".into(), c.into()); }
        if let Some(p) = permissions { body.insert("permissions".into(), p.to_string().into()); }
        if let Some(m) = mentionable { body.insert("mentionable".into(), m.into()); }
        if let Some(h) = hoisted { body.insert("hoisted".into(), h.into()); }
        if let Some(p) = position { body.insert("position".into(), p.into()); }
        if body.is_empty() { return Ok(()); }
        // Optimistic cache edit (desktop `onSaved` before the await), rolled back on failure.
        let before = self.admin_roles(server_id);
        let mut next = before.clone();
        if let Some(r) = next.iter_mut().find(|r| r.role_id == role_id) {
            if let Some(n) = name { r.name = n.trim().to_owned(); }
            if let Some(c) = color { r.color = c; }
            if let Some(p) = permissions { r.permissions = p; }
            if let Some(m) = mentionable { r.mentionable = m; }
            if let Some(h) = hoisted { r.hoisted = h; }
            if let Some(p) = position { r.position = p; }
        }
        sort_roles_for_display(&mut next);
        self.put_roles(server_id, &next);
        match self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/roles/{role_id}"), Some(&Value::Object(body)), true).await {
            Ok(_) => { let _ = self.refresh_roster(server_id, true).await; Ok(()) }
            Err(e) => { self.put_roles(server_id, &before); Err(nerr(e)) }
        }
    }

    pub async fn delete_role(&self, server_id: &str, role_id: &str) -> Result<()> {
        let _: Value = self.api.request(Method::DELETE, &format!("/servers/{server_id}/roles/{role_id}"), None::<&()>, true).await.map_err(nerr)?;
        let _ = self.refresh_admin_roles(server_id).await;
        let _ = self.refresh_roster(server_id, true).await;
        Ok(())
    }

    /// Move a role from index `from` to `to` in the draggable list (highest first, @everyone
    /// excluded) — `PATCH {position}` at the midpoint.
    pub async fn move_role(&self, server_id: &str, role_id: &str, to_index: usize) -> Result<()> {
        let roles: Vec<AdminRole> = self.admin_roles(server_id).into_iter().filter(|r| !r.is_everyone).collect();
        let from = roles.iter().position(|r| r.role_id == role_id).ok_or_else(|| err("Role not found"))?;
        let pos = compute_move_position(&roles, from, to_index);
        self.update_role(server_id, role_id, None, None, None, None, None, Some(pos)).await
    }

    pub async fn assign_role(&self, server_id: &str, user_id: &str, role_id: &str, assign: bool) -> Result<()> {
        let m = if assign { Method::PUT } else { Method::DELETE };
        let _: Value = self.api.request(m, &format!("/servers/{server_id}/members/{user_id}/roles/{role_id}"), None::<&()>, true).await.map_err(nerr)?;
        let _ = self.refresh_roster(server_id, true).await;
        Ok(())
    }

    // ── server overview ───────────────────────────────────────────────────────────────

    /// `PATCH /servers/:id` with only the fields given (desktop sends only what changed).
    /// `description`: empty clears. `system_channel_id`: `Some("")` turns system messages off.
    pub async fn update_server(&self, server_id: &str, name: Option<&str>, description: Option<&str>, default_notification_level: Option<&str>, system_channel_id: Option<&str>) -> Result<()> {
        let mut body = serde_json::Map::new();
        if let Some(n) = name {
            let n = n.trim();
            if n.len() < 2 { return Err(err("Server name must be at least 2 characters")); }
            if n.len() > 50 || !is_plain_name(n) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
            body.insert("name".into(), n.into());
        }
        if let Some(d) = description {
            if d.chars().count() > 1000 { return Err(err("Description is too long (1000 max)")); }
            body.insert("description".into(), d.trim().into());
        }
        if let Some(l) = default_notification_level {
            if !matches!(l, "all" | "mentions") { return Err(err("Unknown notification level")); }
            body.insert("default_notification_level".into(), l.into());
        }
        if let Some(c) = system_channel_id { body.insert("system_channel_id".into(), c.into()); }
        if body.is_empty() { return Ok(()); }
        let _: Value = self.api.request(Method::PATCH, &format!("/servers/{server_id}"), Some(&Value::Object(body)), true).await.map_err(nerr)?;
        let _ = self.refresh_servers().await;
        Ok(())
    }

    /// Encrypt + upload a server icon or banner (`kind` = `icon` | `banner`; already cropped /
    /// resized by the UI; `webp` keeps animation, else JPEG) and PATCH the server with the
    /// attachment, key and nonce (server-stored: the image is public-by-design, like desktop).
    pub async fn set_server_image(&self, server_id: &str, kind: &str, bytes: Vec<u8>, mime: &str) -> Result<()> {
        if !matches!(kind, "icon" | "banner") { return Err(err("Unknown image kind")); }
        if !matches!(mime, "image/webp" | "image/jpeg" | "image/png") { return Err(err("Pick a JPG, PNG or WebP image")); }
        if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 { return Err(err("That image is too large")); }
        self.explicit_identity_gate(&bytes).await?;
        use cl_crypto::{blob, encoding::b64};
        let key = blob::generate_file_key();
        let iv = blob::generate_iv();
        let ct = { let k = key.to_vec(); tokio::task::spawn_blocking(move || blob::seal(&k, &iv, &bytes)).await.map_err(err)?.map_err(err)? };
        let init: cl_net::dto::InitiatedAttachment = self.api.request(Method::POST, "/attachments/initiate", Some(&json!({ "size_bytes": ct.len(), "mime_type": mime })), true).await.map_err(nerr)?;
        self.api.put_blob(&init.upload_url, mime, ct, |_| {}).await.map_err(nerr)?;
        let body = json!({
            format!("{kind}_attachment"): init.attachment_id,
            format!("{kind}_key_b64"): b64(key.as_ref()),
            format!("{kind}_nonce_b64"): b64(&iv),
        });
        let _: Value = self.api.request(Method::PATCH, &format!("/servers/{server_id}"), Some(&body), true).await.map_err(nerr)?;
        let _ = self.refresh_servers().await;
        Ok(())
    }

    /// Remove the server's icon or banner (`PATCH {icon_attachment: ""}`).
    pub async fn clear_server_image(&self, server_id: &str, kind: &str) -> Result<()> {
        if !matches!(kind, "icon" | "banner") { return Err(err("Unknown image kind")); }
        let _: Value = self.api.request(Method::PATCH, &format!("/servers/{server_id}"), Some(&json!({ format!("{kind}_attachment"): "" })), true).await.map_err(nerr)?;
        let _ = self.refresh_servers().await;
        Ok(())
    }

    // ── channels + categories ─────────────────────────────────────────────────────────

    /// `POST /servers/:id/channels`; then mint + distribute the channel's first key (desktop
    /// `onCreated`) so the audience can read it at once. Returns the new channel id.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_channel(&self, server_id: &str, name: &str, kind: &str, category_id: Option<&str>, topic: Option<&str>, member_limit: Option<u32>, max_calls: Option<u32>, end_call_when_starter_leaves: bool) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 50 { return Err(err("Channel name must be 1–50 characters")); }
        if !is_plain_name(name) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
        if !matches!(kind, "text" | "huddle") { return Err(err("Unknown channel type")); }
        let mut body = json!({ "name": name, "kind": kind });
        if let Some(c) = category_id.filter(|c| !c.is_empty()) { body["parent_category_id"] = c.into(); }
        if kind == "huddle" {
            if let Some(m) = member_limit.filter(|m| (1..=99).contains(m)) { body["member_limit"] = m.into(); }
            if let Some(m) = max_calls.filter(|m| (1..=50).contains(m)) { body["max_calls"] = m.into(); }
            if end_call_when_starter_leaves { body["end_call_when_starter_leaves"] = true.into(); }
        } else if let Some(t) = topic.map(str::trim).filter(|t| !t.is_empty()) {
            if t.chars().count() > 500 { return Err(err("Topic is too long (500 max)")); }
            body["topic"] = t.into();
        }
        let v: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/channels"), Some(&body), true).await.map_err(nerr)?;
        let id = sv(&v, "channel_id").ok_or_else(|| err("Failed to create channel"))?;
        let _ = self.refresh_server_layout(server_id).await;
        Ok(id)
    }

    /// Mint the channel's key and hand it to its audience (call AFTER the overrides settled).
    pub async fn mint_channel_key(&self, server_id: &str, channel_id: &str) {
        if kind_of(self.server_layout(server_id).as_ref(), channel_id).as_deref() == Some("huddle") { return; }
        let _ = self.mint_first_channel_key(server_id, channel_id).await;
    }

    /// Edit a channel. `None` = untouched. `topic`: empty clears; `category_id`: `Some("")` moves
    /// it out of its category.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_channel(&self, server_id: &str, channel_id: &str, name: Option<&str>, topic: Option<&str>, category_id: Option<&str>, member_limit: Option<Option<u32>>, max_calls: Option<Option<u32>>, end_call_when_starter_leaves: Option<bool>) -> Result<()> {
        let mut body = serde_json::Map::new();
        if let Some(n) = name {
            let n = n.trim();
            if n.is_empty() || n.chars().count() > 50 { return Err(err("Channel name must be 1–50 characters")); }
            if !is_plain_name(n) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
            body.insert("name".into(), n.into());
        }
        if let Some(t) = topic {
            if t.chars().count() > 500 { return Err(err("Topic is too long (500 max)")); }
            body.insert("topic".into(), t.into());
        }
        if let Some(c) = category_id { body.insert("parent_category_id".into(), c.into()); }
        if let Some(m) = member_limit { body.insert("member_limit".into(), m.map(Value::from).unwrap_or(Value::Null)); }
        if let Some(m) = max_calls { body.insert("max_calls".into(), m.map(Value::from).unwrap_or(Value::Null)); }
        if let Some(b) = end_call_when_starter_leaves { body.insert("end_call_when_starter_leaves".into(), b.into()); }
        if body.is_empty() { return Ok(()); }
        let _: Value = self.api.request(Method::PATCH, &format!("/servers/{server_id}/channels/{channel_id}"), Some(&Value::Object(body)), true).await.map_err(nerr)?;
        let _ = self.refresh_server_layout(server_id).await;
        Ok(())
    }

    /// Desktop sends `icon_name` (lucide picker) and `call_naming` inside the create/edit body;
    /// here they follow as one extra PATCH. `icon_name`: `Some("")` clears. `call_naming`: the
    /// whole setting (Calls channels only). No-op when both are `None`.
    pub async fn patch_channel_extras(&self, server_id: &str, channel_id: &str, icon_name: Option<&str>, call_naming: Option<Value>) -> Result<()> {
        let mut body = serde_json::Map::new();
        if let Some(i) = icon_name {
            if i.chars().count() > 32 { return Err(err("Icon name is too long")); }
            body.insert("icon_name".into(), i.into());
        }
        if let Some(n) = call_naming { body.insert("call_naming".into(), n); }
        if body.is_empty() { return Ok(()); }
        let _: Value = self.api.request(Method::PATCH, &format!("/servers/{server_id}/channels/{channel_id}"), Some(&Value::Object(body)), true).await.map_err(nerr)?;
        let _ = self.refresh_server_layout(server_id).await;
        Ok(())
    }

    pub async fn delete_channel(&self, server_id: &str, channel_id: &str) -> Result<()> {
        let _: Value = self.api.request(Method::DELETE, &format!("/servers/{server_id}/channels/{channel_id}"), None::<&()>, true).await.map_err(nerr)?;
        let _ = self.refresh_server_layout(server_id).await;
        Ok(())
    }

    /// `PATCH …/channels/reorder`: the full ordered list of (channel, category). Uncategorised =
    /// `None`. Optimistic in the cached layout; rolled back on failure.
    pub async fn reorder_channels(&self, server_id: &str, items: &[(String, Option<String>)]) -> Result<()> {
        let before = self.server_layout(server_id);
        if let Some(mut l) = before.clone() {
            for (i, (cid, cat)) in items.iter().enumerate() {
                if let Some(c) = l.channels.iter_mut().find(|c| c.channel_id == *cid) { c.position = i as i64; c.category_id = cat.clone(); }
            }
            let _ = self.cache_put_pub(&format!("server_layout_v1:{server_id}"), &l);
            self.emit(EngineEvent::ServersChanged);
        }
        let body = json!({ "items": items.iter().map(|(c, p)| json!({ "channel_id": c, "parent_category_id": p })).collect::<Vec<_>>() });
        match self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/channels/reorder"), Some(&body), true).await {
            Ok(_) => { let _ = self.refresh_server_layout(server_id).await; Ok(()) }
            Err(e) => { if let Some(l) = before { let _ = self.cache_put_pub(&format!("server_layout_v1:{server_id}"), &l); self.emit(EngineEvent::ServersChanged); } Err(nerr(e)) }
        }
    }

    pub async fn create_category(&self, server_id: &str, name: &str, kind: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 50 { return Err(err("Category name must be 1–50 characters")); }
        if !is_plain_name(name) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
        if !matches!(kind, "text" | "huddle") { return Err(err("Unknown category type")); }
        let v: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/categories"), Some(&json!({ "name": name, "kind": kind })), true).await.map_err(nerr)?;
        let _ = self.refresh_server_layout(server_id).await;
        sv(&v, "category_id").ok_or_else(|| err("Failed to create category"))
    }

    pub async fn rename_category(&self, server_id: &str, category_id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 50 { return Err(err("Category name must be 1–50 characters")); }
        if !is_plain_name(name) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
        let _: Value = self.api.request(Method::PATCH, &format!("/servers/{server_id}/categories/{category_id}"), Some(&json!({ "name": name })), true).await.map_err(nerr)?;
        let _ = self.refresh_server_layout(server_id).await;
        Ok(())
    }

    pub async fn delete_category(&self, server_id: &str, category_id: &str) -> Result<()> {
        let _: Value = self.api.request(Method::DELETE, &format!("/servers/{server_id}/categories/{category_id}"), None::<&()>, true).await.map_err(nerr)?;
        let _ = self.refresh_server_layout(server_id).await;
        Ok(())
    }

    pub async fn reorder_categories(&self, server_id: &str, category_ids: &[String]) -> Result<()> {
        let _: Value = self.api.request(Method::PATCH, &format!("/servers/{server_id}/categories/reorder"), Some(&json!({ "category_ids": category_ids })), true).await.map_err(nerr)?;
        let _ = self.refresh_server_layout(server_id).await;
        Ok(())
    }

    // ── overrides ─────────────────────────────────────────────────────────────────────

    fn override_base(server_id: &str, scope: &str, id: &str) -> String {
        format!("/servers/{server_id}/{}/{id}/overrides", if scope == "category" { "categories" } else { "channels" })
    }

    /// `GET …/overrides` for a channel or a category (`scope` = `channel` | `category`).
    pub async fn list_overrides(&self, server_id: &str, scope: &str, id: &str) -> Result<Vec<Override>> {
        let v: Value = self.api.request(Method::GET, &Self::override_base(server_id, scope, id), None::<&()>, true).await.map_err(nerr)?;
        Ok(v.as_array().into_iter().flatten().filter_map(|o| Some(Override {
            target_kind: if sv(o, "target_kind")? == "member" { "member".into() } else { "role".into() },
            target_id: sv(o, "target_id")?,
            allow: parse_bits(o.get("allow_bits").and_then(Value::as_str).unwrap_or("0")),
            deny: parse_bits(o.get("deny_bits").and_then(Value::as_str).unwrap_or("0")),
        })).collect())
    }

    /// Save a draft against the stored baseline (desktop `saveOverrideDiff`): @everyone first within
    /// a round, and rounds ordered so that no step takes away a permission the editor needs to make
    /// the NEXT one (self-lockout: denying @everyone VIEW before granting your own role it would be
    /// refused). Returns the failures' messages (empty = all applied).
    pub async fn save_overrides(&self, server_id: &str, scope: &str, id: &str, baseline: &[Override], draft: &[Override]) -> Result<Vec<String>> {
        let layout = self.server_layout(server_id).unwrap_or_default();
        let cat_id = if scope == "category" { None } else { layout.channels.iter().find(|c| c.channel_id == id).and_then(|c| c.category_id.clone()) };
        let ctx = self.override_ctx(server_id, scope, cat_id.as_deref()).await?;
        let (failures, _) = self.apply_override_diff(&ctx, &Self::override_base(server_id, scope, id), baseline, draft).await;
        let _ = self.refresh_server_layout(server_id).await;
        Ok(failures)
    }

    /// Everything [Self::apply_override_diff] needs to resolve "my" permissions as a draft evolves. Read
    /// BEFORE a create so the writes after it start at once (no round-trip in the visibility window).
    async fn override_ctx(&self, server_id: &str, scope: &str, category_id: Option<&str>) -> Result<OverrideCtx> {
        let roles = if self.admin_roles(server_id).is_empty() { self.refresh_admin_roles(server_id).await? } else { self.admin_roles(server_id) };
        let everyone_key = roles.iter().find(|r| r.is_everyone).map(|r| role_key(&r.role_id));
        let me = self.user_id().unwrap_or_default();
        let owner = self.servers().and_then(|l| l.into_iter().find(|s| s.server_id == server_id)).and_then(|s| s.owner_user_id);
        let my_roles: Vec<String> = self.roster_cached(server_id).and_then(|r| r.members.into_iter().find(|m| m.user_id == me)).map(|m| m.role_ids).unwrap_or_default();
        let inherited: Vec<Tier> = match category_id.filter(|c| !c.is_empty()) {
            Some(c) => vec![Tier { kind: "category", label: "category".into(), overrides: self.list_overrides(server_id, "category", c).await.unwrap_or_default() }],
            None => vec![],
        };
        Ok(OverrideCtx { roles, everyone_key, me, owner, my_roles, inherited, scope: if scope == "category" { "category" } else { "channel" } })
    }

    /// Apply `draft` over `baseline` at `path` (desktop `saveOverrideDiff`): @everyone first within a
    /// round, and rounds ordered so that no step takes away a permission the editor needs to make the
    /// NEXT one (self-lockout: denying @everyone VIEW before granting your own role it would be
    /// refused). Returns the failures' messages and the rows the server now holds (as far as known).
    async fn apply_override_diff(&self, ctx: &OverrideCtx, path: &str, baseline: &[Override], draft: &[Override]) -> (Vec<String>, Draft) {
        let base = draft_from_rows(baseline);
        let want = draft_from_rows(draft);
        let (ups, dels) = diff_draft(&base, &want, ctx.everyone_key.as_deref());
        let to_rows = |d: &Draft| -> Vec<Override> { d.iter().map(|(k, (a, dn))| { let (kind, tid) = k.split_once(':').unwrap_or(("role", k)); Override { target_kind: kind.into(), target_id: tid.into(), allow: *a, deny: *dn } }).collect() };
        let mine = |d: &Draft| -> u64 {
            let mut tiers = ctx.inherited.clone();
            tiers.push(Tier { kind: ctx.scope, label: "this".into(), overrides: to_rows(d) });
            resolve_effective(&ctx.roles, ctx.owner.as_deref(), &tiers, &Subject::Member { user_id: &ctx.me, role_ids: &ctx.my_roles, muted_until_ms: None }, 0).perms
        };
        #[derive(Clone)]
        enum Change { Up(String, u64, u64), Del(String) }
        let apply = |d: &Draft, c: &Change| -> Draft { let mut n = d.clone(); match c { Change::Up(k, a, dn) => { n.insert(k.clone(), (*a, *dn)); } Change::Del(k) => { n.remove(k); } } n };
        let mut pending: Vec<Change> = ups.into_iter().map(|(k, a, d)| Change::Up(k, a, d)).chain(dels.into_iter().map(Change::Del)).collect();
        let mut current = base;
        let mut failures = Vec::new();
        while !pending.is_empty() {
            let m = mine(&current);
            let safe: Vec<usize> = (0..pending.len()).filter(|i| m & !mine(&apply(&current, &pending[*i])) == 0).collect();
            // Nothing is safe to send. If an earlier step already failed (typically a grant to a role
            // at or above yours), sending the rest would only lock you out of what you are editing.
            if safe.is_empty() && !failures.is_empty() {
                failures.push(format!("{} change{} skipped so you would not lose access to this", pending.len(), if pending.len() == 1 { "" } else { "s" }));
                break;
            }
            let round: Vec<usize> = if safe.is_empty() { vec![0] } else { safe };
            // @everyone's upsert leads the round.
            let mut order = round.clone();
            order.sort_by_key(|i| !matches!(&pending[*i], Change::Up(k, ..) if Some(k.as_str()) == ctx.everyone_key.as_deref()));
            for i in &order {
                let c = pending[*i].clone();
                let res = match &c {
                    Change::Up(k, a, dn) => { let (kind, tid) = k.split_once(':').unwrap_or(("role", k)); let body = json!({ "target_kind": kind, "target_id": tid, "allow_bits": a.to_string(), "deny_bits": dn.to_string() }); self.api.request::<Value>(Method::PATCH, path, Some(&body), true).await }
                    Change::Del(k) => { let (kind, tid) = k.split_once(':').unwrap_or(("role", k)); self.api.request::<Value>(Method::DELETE, &format!("{path}/{kind}/{tid}"), None::<&()>, true).await }
                };
                match res { Ok(_) => current = apply(&current, &c), Err(e) => failures.push(override_error(&e)) }
            }
            let done: HashSet<usize> = round.into_iter().collect();
            pending = pending.into_iter().enumerate().filter(|(i, _)| !done.contains(i)).map(|(_, c)| c).collect();
        }
        (failures, current)
    }

    /// POST a create that carries `permission_overrides`. `Ok(Some(reply))` = created with its restriction in the same
    /// transaction; `Ok(None)` = the API predates the field (answers exactly HTTP 400 "property permission_overrides should
    /// not exist"; nothing was created) and the caller must use the create-then-apply path. EVERY other failure is returned
    /// as an error with nothing created — the restriction is never dropped to make a create succeed. The answer is remembered
    /// for this engine's session (reset when the socket (re)opens) so a later create does not pay a refused round trip.
    async fn post_create_with_overrides(&self, path: &str, mut body: Value, wire: Vec<Value>) -> Result<Option<Value>> {
        use std::sync::atomic::Ordering::Relaxed;
        if self.create_overrides_cap.load(Relaxed) == CREATE_OVERRIDES_NO { return Ok(None); }
        body["permission_overrides"] = Value::Array(wire);
        match self.api.request::<Value>(Method::POST, path, Some(&body), true).await {
            Ok(v) => { self.create_overrides_cap.store(CREATE_OVERRIDES_YES, Relaxed); Ok(Some(v)) }
            Err(e) if overrides_field_unknown(&e) => { self.create_overrides_cap.store(CREATE_OVERRIDES_NO, Relaxed); Ok(None) }
            Err(e) => Err(err(override_error(&e))),
        }
    }

    /// CREATE a channel with every setting of its settings page in ONE submit (desktop
    /// ChannelSettingsDialog create; channel-create lane). The API's create takes no permission
    /// overrides, so a restricted channel is necessarily visible to every member between the create
    /// and its first override write — this keeps that window as short as the client can make it and
    /// never leaves a channel less private than asked:
    ///   1. roles / roster / the category's rules are read BEFORE the create (no round-trip after it);
    ///   2. a restricted channel is created with no topic / icon / call names (that metadata only
    ///      follows once it is hidden), then its overrides go out at once, @everyone first;
    ///   3. if the view restriction did not land, the channel is DELETED again (rolled back);
    ///   4. topic / icon / call names follow in one PATCH; the first key is minted for the final audience.
    /// Whatever could not be applied comes back in words in [ChannelCreateOutcome::not_applied].
    pub async fn create_channel_full(&self, server_id: &str, spec: &NewChannel) -> Result<ChannelCreateOutcome> {
        validate_new_channel(spec)?;
        let wire = overrides_wire(&spec.overrides)?;
        // One atomic create: the server writes the overrides in the create's own transaction, so there is no visible window.
        if !wire.is_empty() {
            if let Some(v) = self.post_create_with_overrides(&format!("/servers/{server_id}/channels"), create_body(spec, false), wire.clone()).await? {
                let id = sv(&v, "channel_id").ok_or_else(|| err("Failed to create channel"))?;
                let _ = self.refresh_server_layout(server_id).await;
                self.mint_channel_key(server_id, &id).await;
                return Ok(ChannelCreateOutcome { channel_id: Some(id), ..Default::default() });
            }
            // else: the API predates `permission_overrides` — the two-step path below.
        }
        // (1) read first.
        let _ = self.refresh_roster(server_id, false).await;
        let ctx = if wire.is_empty() { None } else { Some(self.override_ctx(server_id, "channel", spec.category_id.as_deref()).await?) };
        let everyone_id = ctx.as_ref().and_then(|c| c.everyone_key.clone());
        let restricted = everyone_id.as_deref().map(|k| restricts_view(&draft_from_rows(&spec.overrides), k)).unwrap_or(false);
        // (2) create.
        let body = create_body(spec, restricted);
        let v: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/channels"), Some(&body), true).await.map_err(nerr)?;
        let id = sv(&v, "channel_id").ok_or_else(|| err("Failed to create channel"))?;
        let mut out = ChannelCreateOutcome { channel_id: Some(id.clone()), ..Default::default() };
        if let Some(ctx) = ctx.as_ref() {
            let (failures, applied) = self.apply_override_diff(ctx, &Self::override_base(server_id, "channel", &id), &[], &spec.overrides).await;
            // (3) never leave it less private than asked.
            if restricted && !everyone_id.as_deref().map(|k| restricts_view(&applied, k)).unwrap_or(false) {
                match self.api.request::<Value>(Method::DELETE, &format!("/servers/{server_id}/channels/{id}"), None::<&()>, true).await {
                    Ok(_) => {
                        let _ = self.refresh_server_layout(server_id).await;
                        let why = failures.first().cloned().unwrap_or_else(|| "the server refused it".into());
                        return Err(err(format!("Couldn't make the channel private ({why}), so it was not created")));
                    }
                    Err(_) => { out.exposed = true; }
                }
            }
            if !failures.is_empty() { out.not_applied.push(format!("{} permission change{}: {}", failures.len(), if failures.len() == 1 { "" } else { "s" }, failures.join("; "))); }
        }
        // (4) the rest of the settings.
        if let Some(extra) = extras_body(spec, restricted).filter(|_| restricted) {
            if let Err(e) = self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/channels/{id}"), Some(&extra), true).await {
                let what: Vec<&str> = [("topic", "topic"), ("icon_name", "icon"), ("call_naming", "call names")].iter().filter(|(k, _)| extra.get(*k).is_some()).map(|(_, w)| *w).collect();
                out.not_applied.push(format!("{}: {}", what.join(", "), clean_error(&e)));
            }
        }
        let _ = self.refresh_server_layout(server_id).await;
        if !out.exposed { self.mint_channel_key(server_id, &id).await; }
        Ok(out)
    }

    /// CREATE a category / sub-category with its permissions in ONE submit (owner 2026-11-20: "when
    /// creating categories I don't see anywhere to set their permissions"). Same rules as
    /// [Self::create_channel_full]: the category's rules are read first, a restricted category is
    /// created with its name / type / parent only, its overrides follow at once (@everyone first), it is
    /// deleted again when the view restriction did not land, then icon + divider look follow.
    pub async fn create_category_full(&self, server_id: &str, spec: &NewCategory) -> Result<ChannelCreateOutcome> {
        let name = spec.name.trim();
        if name.is_empty() || name.chars().count() > 50 { return Err(err("Category name must be 1–50 characters")); }
        if !is_plain_name(name) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
        if !matches!(spec.kind.as_str(), "text" | "huddle") { return Err(err("Unknown category type")); }
        if spec.parent_id.is_some() && spec.kind != "text" { return Err(err("Calls categories have no sub-categories")); }
        if let Some(st) = spec.header_style.as_deref() { if !crate::channel_layout::is_label_divider_style(st) { return Err(err("Pick a divider style")); } }
        let color = match spec.header_color.as_deref() { Some(c) => Some(crate::channel_layout::normalize_divider_color(c).ok_or_else(|| err("color must be a #rrggbb hex colour"))?), None => None };
        let wire = overrides_wire(&spec.overrides)?;
        if !wire.is_empty() {
            let (body, extra) = category_bodies(spec, color.as_deref(), false);
            debug_assert!(extra.is_none());
            if let Some(v) = self.post_create_with_overrides(&format!("/servers/{server_id}/categories"), body, wire.clone()).await? {
                let id = sv(&v, "category_id").ok_or_else(|| err("Failed to create category"))?;
                let _ = self.refresh_server_layout(server_id).await;
                return Ok(ChannelCreateOutcome { channel_id: Some(id), ..Default::default() });
            }
        }
        let _ = self.refresh_roster(server_id, false).await;
        // A sub-category inherits its parent: the guard resolves through it.
        let ctx = if wire.is_empty() { None } else { Some(self.override_ctx(server_id, "category", spec.parent_id.as_deref()).await?) };
        let everyone = ctx.as_ref().and_then(|c| c.everyone_key.clone());
        let restricted = everyone.as_deref().map(|k| restricts_view(&draft_from_rows(&spec.overrides), k)).unwrap_or(false);
        let (body, extra) = category_bodies(spec, color.as_deref(), restricted);
        let v: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/categories"), Some(&body), true).await.map_err(nerr)?;
        let id = sv(&v, "category_id").ok_or_else(|| err("Failed to create category"))?;
        let mut out = ChannelCreateOutcome { channel_id: Some(id.clone()), ..Default::default() };
        if let Some(ctx) = ctx.as_ref() {
            let (failures, applied) = self.apply_override_diff(ctx, &Self::override_base(server_id, "category", &id), &[], &spec.overrides).await;
            if restricted && !everyone.as_deref().map(|k| restricts_view(&applied, k)).unwrap_or(false) {
                match self.api.request::<Value>(Method::DELETE, &format!("/servers/{server_id}/categories/{id}"), None::<&()>, true).await {
                    Ok(_) => {
                        let _ = self.refresh_server_layout(server_id).await;
                        let why = failures.first().cloned().unwrap_or_else(|| "the server refused it".into());
                        return Err(err(format!("Couldn't make the category private ({why}), so it was not created")));
                    }
                    Err(_) => out.exposed = true,
                }
            }
            if !failures.is_empty() { out.not_applied.push(format!("{} permission change{}: {}", failures.len(), if failures.len() == 1 { "" } else { "s" }, failures.join("; "))); }
        }
        if let Some(x) = extra {
            if let Err(e) = self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/categories/{id}"), Some(&x), true).await {
                out.not_applied.push(format!("icon / look: {}", clean_error(&e)));
            }
        }
        let _ = self.refresh_server_layout(server_id).await;
        Ok(out)
    }

    /// `GET …/channels/:cid/viewers`: who can see a restricted channel (`None` = everyone).
    pub async fn channel_viewers(&self, server_id: &str, channel_id: &str) -> Result<Option<Vec<String>>> {
        let v: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/channels/{channel_id}/viewers"), None::<&()>, true).await.map_err(nerr)?;
        if v.get("all").and_then(Value::as_bool) == Some(true) { return Ok(None); }
        Ok(Some(v.get("user_ids").and_then(Value::as_array).into_iter().flatten().filter_map(|x| x.as_str().map(str::to_owned)).collect()))
    }

    /// Effective permissions of the signed-in user in a channel, resolved client-side from the
    /// cached roles + roster (the editor preview; gating uses the server's `my_permissions`).
    pub async fn preview_permissions(&self, server_id: &str, scope: &str, id: &str, subject_kind: &str, subject_id: &str) -> Result<(u64, Vec<(u64, String, bool)>)> {
        let roles = if self.admin_roles(server_id).is_empty() { self.refresh_admin_roles(server_id).await? } else { self.admin_roles(server_id) };
        let roster = self.refresh_roster(server_id, false).await?;
        let layout = self.server_layout(server_id).unwrap_or_default();
        let mut tiers: Vec<Tier> = Vec::new();
        let chan_id = if scope == "channel" { Some(id) } else { None };
        let cat_id = if scope == "category" { Some(id.to_owned()) } else { chan_id.and_then(|c| layout.channels.iter().find(|x| x.channel_id == c)).and_then(|c| c.category_id.clone()) };
        if let Some(cat) = &cat_id {
            let name = layout.categories.iter().find(|c| c.category_id == *cat).map(|c| c.name.clone()).unwrap_or_default();
            tiers.push(Tier { kind: "category", label: format!("‘{name}’ category"), overrides: self.list_overrides(server_id, "category", cat).await.unwrap_or_default() });
        }
        if let Some(c) = chan_id {
            tiers.push(Tier { kind: "channel", label: "this channel".into(), overrides: self.list_overrides(server_id, "channel", c).await.unwrap_or_default() });
        }
        let owner = self.servers().and_then(|l| l.into_iter().find(|s| s.server_id == server_id)).and_then(|s| s.owner_user_id);
        let member = roster.members.iter().find(|m| m.user_id == subject_id);
        let role_ids = member.map(|m| m.role_ids.clone()).unwrap_or_default();
        let subject = if subject_kind == "role" { Subject::Role { role_id: subject_id } } else { Subject::Member { user_id: subject_id, role_ids: &role_ids, muted_until_ms: None } };
        let res = resolve_effective(&roles, owner.as_deref(), &tiers, &subject, cl_net::api::now_ms());
        let kind = if let Some(c) = chan_id { ChannelKind::parse(&kind_of(Some(&layout), c).unwrap_or_default()) } else { ChannelKind::parse(layout.categories.iter().find(|c| Some(&c.category_id) == cat_id.as_ref()).map(|c| c.kind.as_str()).unwrap_or("text")) };
        let rows = channel_permission_rows(kind).into_iter().map(|r| (r.bit, describe_reason(&res.explain(r.bit)), res.has(r.bit))).collect();
        Ok((res.perms, rows))
    }

    // ── realtime ──────────────────────────────────────────────────────────────────────

    /// Layout changed on the server: re-read it, then ask for Sender Keys of channels this
    /// device holds none for (desktop `server:channels_changed` → request missing keys).
    pub(crate) async fn on_layout_changed(&self, server_id: &str) {
        let Ok(layout) = self.refresh_server_layout(server_id).await else { return };
        self.keys_for_layout(server_id, &layout).await;
    }

    /// wake-cost: the same key plan from the layout this phone already holds (a foreground return whose cached layout is current does not re-read
    /// the channel list, but a key that is missing is still asked for).
    pub(crate) async fn keys_for_cached_layout(&self, server_id: &str) {
        let Some(layout) = self.server_layout(server_id) else { return };
        self.keys_for_layout(server_id, &layout).await;
    }

    async fn keys_for_layout(&self, server_id: &str, layout: &crate::servers::ServerLayout) {
        // Desktop `requestMissingChannelKeys` on a channel-list / permission change: pull, then the same plan + queue + repair sweep
        // as a server open (paced, batched, deduped; a channel just granted is asked for at once). Foreground and background alike:
        // this fires from a live event, not from a timer, and a newly visible channel's key is what delivery needs.
        let _ = self.pull_channel_keys(server_id).await;
        let channels: Vec<crate::key_prefetch::PrefetchChannel> = layout.channels.iter().map(|c| crate::key_prefetch::PrefetchChannel {
            channel_id: c.channel_id.clone(), kind: c.kind.clone(), latest_epoch: Some(c.latest_epoch), my_permissions: c.my_permissions.clone(),
        }).collect();
        self.prefetch_channels(server_id, &channels, crate::key_prefetch::Mode::Event).await;
        // Pinned messages stay readable: ask for any pinned epoch we lack (hourly, back-off; key_lifecycle.rs).
        let _ = self.refresh_protected_epochs(server_id, false).await;
    }


    /// `server:channel_key_rotation_needed` (and the periodic sweep): somebody lost access to a
    /// channel (a text channel on kick / ban / leave / role edit, or a Calls channel), or its epoch is
    /// old, so its Sender Key must move on. Every remaining holder gets the signal; each waits a
    /// 0.5-3.5 s jitter, stands down when another holder already registered a newer epoch
    /// (`epoch_at_signal`), else mints the next epoch, registers it and hands it to the post-change
    /// audience (desktop `rotateCallsChannelKey`). Never rotates a channel this device holds no key
    /// for. A second signal inside the jitter window rides the same rotation (the LATEST reason
    /// wins); one landing while it runs queues exactly ONE follow-up (that rotation's recipient list
    /// was read before the access change). The slot is a guard: a panic or a cancelled task frees it.
    pub(crate) async fn rotate_after_access_loss(&self, server_id: &str, channel_id: &str, reason: &str, epoch_at_signal: Option<i64>) {
        use crate::key_rotation::{rotation_signal, Signal};
        let Signal::Owner(guard) = rotation_signal(channel_id, reason, epoch_at_signal) else { return };
        let mut rounds = 0;
        loop {
            if !self.rotation_eligible(server_id, channel_id).await { return; }
            let jitter = 500 + (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) as u64 % 3000);
            tokio::time::sleep(std::time::Duration::from_millis(jitter)).await;
            let (reason, at) = guard.take_armed();
            let again = match self.rotate_once(server_id, channel_id, &reason, at).await {
                RotateOutcome::Done => None,
                // Stood down but the other holder's epoch never reached us, or the claim / lookup never
                // went through: go round again through the NORMAL path (fresh jitter, fresh GET /epoch).
                RotateOutcome::Retrigger(a) => Some((reason, a)),
            };
            rounds += 1;
            if !guard.finish(again.filter(|_| rounds < 4)) { break; }
        }
    }

    /// Kind / permission / key gates (desktop `mayMintChannelKey` + `decideRotationAction`).
    async fn rotation_eligible(&self, server_id: &str, channel_id: &str) -> bool {
        use crate::key_rotation::can_mint_channel_key;
        if self.held_epochs(channel_id).is_empty() { return false; }
        let mut ch = self.server_layout(server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id));
        if ch.is_none() {
            ch = self.refresh_server_layout(server_id).await.ok().and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id));
        }
        let Some(ch) = ch else { return false };
        crate::key_serve::carries_sender_keys(&ch.kind) && can_mint_channel_key(&ch.kind, ch.my_permissions.parse::<u64>().ok())
    }

    async fn rotate_once(&self, server_id: &str, channel_id: &str, reason: &str, epoch_at_signal: Option<i64>) -> RotateOutcome {
        use crate::key_rotation::{compute_rotation_epoch, epoch_reason, resolve_claim, rotation_already_done, should_verify_after_stand_down, ClaimOutcome};
        use zeroize::Zeroize;
        let Some(local) = self.keyring(channel_id).latest_epoch(channel_id) else { return RotateOutcome::Done };
        // Fresh arbitrated latest, with a retry ladder. A lost-access rotation must not silently give
        // up (the removed member's key would stay live): fall back to local + 1 and let the server's
        // arbitration decide. A periodic one just waits for the next sweep.
        let server_latest = match self.registered_epoch_ladder(channel_id).await {
            Some(v) => v,
            None if should_verify_after_stand_down(reason) => i64::from(local),
            None => return RotateOutcome::Done,
        };
        let layout_latest = self.server_layout(server_id).and_then(|l| l.channels.iter().find(|c| c.channel_id == channel_id).map(|c| c.latest_epoch)).unwrap_or(0);
        if !crate::key_rotation::plausible_server_latest(server_latest, local, layout_latest) { return RotateOutcome::Done; }
        if rotation_already_done(server_latest, epoch_at_signal) {
            // Another holder already rotated past the access change; its epoch excludes whoever lost
            // access. A lost-access rotation verifies we received it (20 s) and, if not, goes round
            // again through the normal path; a periodic one is simply done (nobody lost access).
            if !should_verify_after_stand_down(reason) { return RotateOutcome::Done; }
            tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            let _ = self.pull_channel_keys(server_id).await;
            if self.held_epochs(channel_id).contains(&(server_latest as u32)) { return RotateOutcome::Done; }
            return RotateOutcome::Retrigger(Some(server_latest));
        }
        let Some(target) = compute_rotation_epoch(server_latest, self.keyring(channel_id).latest_epoch(channel_id)) else { return RotateOutcome::Done };
        // Mint on a COPY: the key enters the real keyring (and so the sending path) only once the server
        // says it won the epoch. A lost / failed claim leaves nothing behind that a send could encrypt under.
        let mut copy = self.keyring(channel_id);
        let Ok(mut minted) = copy.rotate(channel_id, Some(target), cl_net::api::now_ms()) else { return RotateOutcome::Done };
        let Some(key) = copy.key(channel_id, minted.epoch) else { return RotateOutcome::Done };
        let fp = cl_crypto::channel::keyring::key_fingerprint(&key);
        drop(copy);
        let mut claim: Option<Value> = None;
        for delay_ms in [0u64, 500, 1500] {
            if delay_ms > 0 { tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await; }
            if let Ok(c) = self.api.request::<Value>(Method::POST, &format!("/channels/{channel_id}/epoch"),
                Some(&json!({ "epoch": minted.epoch, "fingerprint_b64": fp, "rotation_reason": epoch_reason(reason) })), true).await { claim = Some(c); break; }
        }
        let mut key_b64 = std::mem::take(&mut minted.key_b64);
        let outcome = resolve_claim(claim.as_ref(), &fp);
        if outcome == ClaimOutcome::Won {
            let (epoch, rotates_at) = (i64::from(minted.epoch), minted.rotates_at.clone());
            let saved = self.update_keyring(channel_id, |kr| kr.set(channel_id, epoch, &key_b64, &rotates_at, None).is_ok());
            key_b64.zeroize();
            if !matches!(saved, Ok(true)) { return RotateOutcome::Done; }
        } else {
            key_b64.zeroize();
        }
        match outcome {
            ClaimOutcome::Failed => return if should_verify_after_stand_down(reason) { RotateOutcome::Retrigger(epoch_at_signal) } else { RotateOutcome::Done },
            ClaimOutcome::Lost => { let _ = self.request_channel_keys_forced(server_id, channel_id, &[minted.epoch]).await; return RotateOutcome::Done; }
            ClaimOutcome::Won => {}
        }
        let mut devices = None;
        for delay_ms in [0u64, 500, 1500] {
            if delay_ms > 0 { tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await; }
            if let Ok(d) = self.api.request::<Value>(Method::GET, &format!("/servers/{server_id}/channels/{channel_id}/recipient-devices"), None::<&()>, true).await { devices = Some(d); break; }
        }
        if let Some(devices) = devices {
            let _ = self.distribute_channel_key(server_id, channel_id, minted.epoch, devices.as_array().map(|a| a.as_slice()).unwrap_or(&[]), reason).await;
        }
        RotateOutcome::Done
    }


    /// `server:member_joined` on this (holder) device — desktop `runMemberJoinDistribution`. The joiner's OWN key requests drive what it
    /// gets: after a short jittered moment, if the joiner has asked, this device answers through the ordinary serve pass (routed, deduped
    /// against the other holders, every check of `serve_key_requests`), and only when no request of the joiner's shows up ~35 s after
    /// the join (a client that never asks) does it push every held epoch to the joiner's devices itself. This used to push every held
    /// epoch of every channel to every joiner at once, from every online holder — the herd desktop removed on 2026-10-11.
    pub(crate) async fn serve_keys_to(&self, server_id: &str, user_id: &str) -> Result<crate::key_serve::MemberJoinOutcome> {
        use crate::key_serve::{JoinerAsked, MemberJoinOutcome as Out};
        if Some(user_id) == self.user_id().as_deref() { return Ok(Out::NothingHeld); }
        // phone-battery-keys: a backgrounded phone does not serve keys (the joiner's requests go to online members).
        if self.backgrounded() && !crate::key_cooldown::disabled_for_tests() { return Ok(Out::Unknown); }
        // A device that KNOWS it holds no key of the server's keyed channels (typically it joined a moment ago itself) can neither serve
        // nor distribute anything: no hand-off checks at all (desktop holdsNoKeys).
        if let Some(layout) = self.server_layout(server_id) {
            let keyed: Vec<&str> = layout.channels.iter().filter(|c| crate::key_serve::carries_sender_keys(&c.kind)).map(|c| c.channel_id.as_str()).collect();
            if !keyed.is_empty() && keyed.iter().all(|c| self.held_epochs(c).is_empty()) { return Ok(Out::NothingHeld); }
        }
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
        tokio::time::sleep(std::time::Duration::from_millis(join_scale(crate::key_serve::join_handoff_delay_ms(seed)))).await;
        let path = format!("/servers/{server_id}/key-requests/pending?epochs=1&all=1&requester={user_id}&summary=1");
        let mut listed_ok = false;
        for attempt in 0..=crate::key_serve::JOIN_HANDOFF_RECHECKS_MS.len() {
            if let Ok(v) = self.api.request::<Value>(Method::GET, &path, None::<&()>, true).await {
                listed_ok = true;
                if let JoinerAsked::Asked { serve_now } = crate::key_serve::joiner_asked(&v, user_id) {
                    // None of it is ours to answer now (routed to another holder, which was pushed, or already answered): a pass could only
                    // list nothing. Ours comes with the escalation's push.
                    if serve_now != Some(false) { let _ = self.serve_key_requests(server_id).await; }
                    return Ok(Out::Handoff);
                }
            }
            if let Some(wait) = crate::key_serve::JOIN_HANDOFF_RECHECKS_MS.get(attempt) {
                tokio::time::sleep(std::time::Duration::from_millis(join_scale(*wait))).await;
            }
        }
        // Never got an answer: nothing pushed blind at an API that is failing; the joiner's requests and the connect sweeps cover it.
        if !listed_ok { return Ok(Out::Unknown); }
        // The joiner asked for nothing we can see: distribute on our own (the one-shot safety net for a client that does not ask).
        let devices: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/members/{user_id}/devices"), None::<&()>, true).await.map_err(nerr)?;
        let target: Vec<Value> = devices.as_array().into_iter().flatten().map(|d| { let mut d = d.clone(); d["user_id"] = user_id.into(); d }).collect();
        if target.is_empty() { return Ok(Out::NoBundle); }
        // Fetched FRESH (desktop: the cached list can be empty for a server this session has not opened, which skipped distribution).
        let list: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/channels"), None::<&()>, true).await.map_err(nerr)?;
        for c in list.as_array().into_iter().flatten() {
            let (Some(cid), kind) = (c.get("channel_id").and_then(Value::as_str), c.get("kind").and_then(Value::as_str).unwrap_or("text")) else { continue };
            // Text AND Calls channels carry a Sender Key (desktop `carriesSenderKeys`); a Calls channel only needs its newest epoch.
            if !crate::key_serve::carries_sender_keys(kind) { continue; }
            let held = crate::key_serve::epochs_for_kind(kind, self.held_epochs(cid));
            if held.is_empty() || !self.distributor_can_view(server_id, cid, user_id).await { continue; }
            // Every held epoch of the channel in ONE batched, paced POST (not one POST per epoch).
            let _ = self.distribute_channel_keys(server_id, cid, &held, &target, "member_joined").await;
        }
        Ok(Out::Distributed)
    }

    /// `server:permissions_changed`: re-read your server bits, the channel list (fresh
    /// `my_permissions`), the roles, and the roster.
    pub(crate) async fn on_permissions_changed(&self, server_id: &str) {
        let _ = self.refresh_server_perms(server_id).await;
        self.on_layout_changed(server_id).await;
        let _ = self.refresh_admin_roles(server_id).await;
        let _ = self.refresh_roster(server_id, true).await;
    }
}

/// Resolved context for override writes (see `Engine::override_ctx`).
struct OverrideCtx {
    roles: Vec<AdminRole>,
    everyone_key: Option<String>,
    me: String,
    owner: Option<String>,
    my_roles: Vec<String>,
    inherited: Vec<Tier>,
    scope: &'static str,
}

/// A new channel with all of its settings (the create form's draft).
#[derive(Clone, Debug, Default)]
pub struct NewChannel {
    pub name: String,
    /// `text` | `huddle`
    pub kind: String,
    pub category_id: Option<String>,
    pub topic: Option<String>,
    pub icon_name: Option<String>,
    pub member_limit: Option<u32>,
    pub max_calls: Option<u32>,
    pub end_call_when_starter_leaves: bool,
    /// The call-names payload; `None` = the defaults.
    pub call_naming: Option<Value>,
    /// Permission overrides (role / member rows); empty = follows its category.
    pub overrides: Vec<Override>,
    /// Text channels: slowmode seconds (one of `SLOWMODE_OPTIONS_SECONDS`; 0 = off, not sent).
    pub slowmode_seconds: u32,
    /// Text channels: age-restricted (false = off, not sent).
    pub age_restricted: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelCreateOutcome {
    pub channel_id: Option<String>,
    /// The view restriction did not land AND the rollback delete failed: the channel exists and every
    /// member can see it. The caller must say so loudly and open its settings.
    pub exposed: bool,
    /// What the channel exists without, in words ("icon, topic: …", "2 permission changes: …").
    pub not_applied: Vec<String>,
}

pub fn validate_new_channel(s: &NewChannel) -> Result<()> {
    let name = s.name.trim();
    if name.is_empty() || name.chars().count() > 50 { return Err(err("Channel name must be 1–50 characters")); }
    if !is_plain_name(name) { return Err(err("Name may only contain letters, numbers, spaces, apostrophes, hyphens, underscores, and periods")); }
    if !matches!(s.kind.as_str(), "text" | "huddle") { return Err(err("Unknown channel type")); }
    if s.topic.as_deref().map(|t| t.trim().chars().count() > 500).unwrap_or(false) { return Err(err("Topic is too long (500 max)")); }
    if s.icon_name.as_deref().map(|i| i.chars().count() > 32).unwrap_or(false) { return Err(err("Icon name is too long")); }
    Ok(())
}

/// What the server's `permission_overrides` takes at most.
pub const MAX_CREATE_OVERRIDES: usize = 50;
pub(crate) const CREATE_OVERRIDES_UNKNOWN: u8 = 0;
pub(crate) const CREATE_OVERRIDES_YES: u8 = 1;
pub(crate) const CREATE_OVERRIDES_NO: u8 = 2;

/// The create body's `permission_overrides` rows: one per (kind, id) (the last wins, as in a draft), zero/zero rows left out,
/// bits as decimal strings. More than 50 rows is REFUSED before anything is sent (the server takes 50; sending a subset
/// and patching the rest would leave a window for exactly the rows that restrict, and the legacy path's per-row PATCHes
/// are not worth keeping for a form nobody fills that far): the person trims the list and adds the rest in the settings.
pub fn overrides_wire(rows: &[Override]) -> Result<Vec<Value>> {
    let d = draft_from_rows(rows);
    if d.len() > MAX_CREATE_OVERRIDES {
        return Err(err(format!("A new channel or category can start with at most {MAX_CREATE_OVERRIDES} permission rows. Remove some, then add the rest in its settings")));
    }
    Ok(d.iter().map(|(k, (a, dn))| { let (kind, tid) = k.split_once(':').unwrap_or(("role", k)); json!({ "target_kind": kind, "target_id": tid, "allow_bits": a.to_string(), "deny_bits": dn.to_string() }) }).collect())
}

/// Exactly the refusal of an API that predates `permission_overrides` (global `forbidNonWhitelisted`).
pub fn overrides_field_unknown(e: &cl_net::NetError) -> bool {
    matches!(e, cl_net::NetError::Api { status: 400, message, .. } if message.contains("property permission_overrides should not exist"))
}

/// Does this draft hide the channel from @everyone (`everyone_key` = `role:<id>`)?
pub fn restricts_view(d: &Draft, everyone_key: &str) -> bool {
    d.get(everyone_key).map(|(_, deny)| deny & bits::VIEW_CHANNEL != 0).unwrap_or(false)
}

/// The create POST. A `restricted` channel carries nothing but its name, type, place and call limits
/// until it is hidden (topic / icon / call names would be readable by everyone in the window).
pub fn create_body(s: &NewChannel, restricted: bool) -> Value {
    let mut body = json!({ "name": s.name.trim(), "kind": s.kind });
    if let Some(c) = s.category_id.as_deref().filter(|c| !c.is_empty()) { body["parent_category_id"] = c.into(); }
    if s.kind == "huddle" {
        if let Some(m) = s.member_limit.filter(|m| (1..=99).contains(m)) { body["member_limit"] = m.into(); }
        if let Some(m) = s.max_calls.filter(|m| (1..=50).contains(m)) { body["max_calls"] = m.into(); }
        if s.end_call_when_starter_leaves { body["end_call_when_starter_leaves"] = true.into(); }
    }
    // Desktop ChannelSettingsDialog: on a create each is sent only when switched on (off is the server default), so an API
    // that predates the fields still accepts an ordinary create.
    if s.kind == "text" {
        if s.slowmode_seconds > 0 && crate::channel_moderation::is_valid_slowmode_seconds(s.slowmode_seconds) { body["slowmode_seconds"] = s.slowmode_seconds.into(); }
        if s.age_restricted { body["age_restricted"] = true.into(); }
    }
    if !restricted {
        if let Some(e) = extras_body(s, false) { if let (Some(b), Some(x)) = (body.as_object_mut(), e.as_object()) { for (k, v) in x { b.insert(k.clone(), v.clone()); } } }
    }
    body
}

/// The settings that follow the create in one PATCH (restricted only; `None` = nothing to send).
pub fn extras_body(s: &NewChannel, _restricted: bool) -> Option<Value> {
    // (Unrestricted: the same fields ride inside the create body instead.)
    let mut m = serde_json::Map::new();
    if s.kind == "text" { if let Some(t) = s.topic.as_deref().map(str::trim).filter(|t| !t.is_empty()) { m.insert("topic".into(), t.into()); } }
    if let Some(i) = s.icon_name.as_deref().filter(|i| !i.is_empty()) { m.insert("icon_name".into(), i.into()); }
    if s.kind == "huddle" { if let Some(n) = s.call_naming.clone() { m.insert("call_naming".into(), n); } }
    (!m.is_empty()).then_some(Value::Object(m))
}

/// A new category / sub-category with all of its settings (the create form's draft).
#[derive(Clone, Debug, Default)]
pub struct NewCategory {
    pub name: String,
    /// `text` | `huddle`
    pub kind: String,
    /// Set = a sub-category of this top-level text category.
    pub parent_id: Option<String>,
    /// Sub-categories only (an approved channel icon).
    pub icon_name: Option<String>,
    /// Top-level only: a DIVIDER CATEGORY's label style + colour (`#rrggbb`).
    pub header_style: Option<String>,
    pub header_color: Option<String>,
    pub overrides: Vec<Override>,
}

/// The category create POST and (restricted only) the PATCH that follows once it is hidden.
pub fn category_bodies(s: &NewCategory, color: Option<&str>, restricted: bool) -> (Value, Option<Value>) {
    let mut body = json!({ "name": s.name.trim(), "kind": s.kind });
    if let Some(p) = s.parent_id.as_deref().filter(|p| !p.is_empty()) { body["parent_category_id"] = p.into(); }
    let mut extra = serde_json::Map::new();
    if s.parent_id.is_some() { if let Some(i) = s.icon_name.as_deref().filter(|i| !i.is_empty()) { extra.insert("icon_name".into(), i.into()); } }
    else if let Some(st) = s.header_style.as_deref() { extra.insert("header_style".into(), st.into()); extra.insert("header_color".into(), color.map(Value::from).unwrap_or(Value::Null)); }
    if restricted { return (body, (!extra.is_empty()).then_some(Value::Object(extra))); }
    if let Some(b) = body.as_object_mut() { for (k, v) in extra { b.insert(k, v); } }
    (body, None)
}

// ── "Add" menus (owner 2026-11-20: a category's + offers everything that can go there) ──────

/// One entry of an "Add" menu. `action`: `channel` | `calls_channel` | `category` | `calls_category` |
/// `subcategory` | `divider` | `calls_divider`; `container` = the category it goes in (pre-selected).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateEntry {
    pub action: &'static str,
    pub label: &'static str,
    pub container: Option<String>,
}

/// Where an "Add" menu was opened.
#[derive(Clone, Copy, Debug)]
pub enum CreateWhere<'a> {
    /// The server header / empty list / Organise "Add".
    Top,
    /// The Calls block's own header.
    Calls,
    /// A category's +: `calls` = a Calls category, `sub` = a sub-category.
    Category { id: &'a str, calls: bool, sub: bool },
}

/// Every item that can be created at [CreateWhere] (desktop ServerChannelList `buildAddMenu`, its
/// blank-space menu and the Calls panel's menus; the server refuses a Calls channel in a text
/// category and vice versa, a sub-category in a sub-category or in Calls, and dividers / sub-categories
/// on an API without the channel layout). Everything needs Manage Channels: empty without it.
pub fn create_menu(w: CreateWhere, can_manage: bool, layout_supported: bool) -> Vec<CreateEntry> {
    if !can_manage { return vec![]; }
    let e = |action, label, container: Option<&str>| CreateEntry { action, label, container: container.map(str::to_owned) };
    let mut v = Vec::new();
    match w {
        CreateWhere::Top => {
            v.push(e("channel", "Channel", None));
            v.push(e("calls_channel", "Calls channel", None));
            v.push(e("category", "Category", None));
            if layout_supported { v.push(e("divider", "Divider", None)); }
        }
        CreateWhere::Calls => {
            v.push(e("calls_channel", "Calls channel", None));
            v.push(e("calls_category", "Calls category", None));
            if layout_supported { v.push(e("calls_divider", "Divider", None)); }
        }
        CreateWhere::Category { id, calls: true, .. } => {
            v.push(e("calls_channel", "Calls channel", Some(id)));
            if layout_supported { v.push(e("calls_divider", "Divider", Some(id))); }
        }
        CreateWhere::Category { id, calls: false, sub } => {
            v.push(e("channel", "Channel", Some(id)));
            if layout_supported && !sub { v.push(e("subcategory", "Sub-category", Some(id))); }
            if layout_supported { v.push(e("divider", "Divider", Some(id))); }
        }
    }
    v
}

fn kind_of(layout: Option<&crate::servers::ServerLayout>, channel_id: &str) -> Option<String> {
    layout?.channels.iter().find(|c| c.channel_id == channel_id).map(|c| c.kind.clone())
}

fn override_error(e: &cl_net::NetError) -> String {
    match e {
        cl_net::NetError::Api { code: Some(c), .. } if c == "OVERRIDE_HIERARCHY" => "that role or member is at or above your highest role".into(),
        cl_net::NetError::Api { code: Some(c), .. } if c == "OVERRIDE_MISSING_PERMISSION" => "you can only change permissions you have here yourself".into(),
        cl_net::NetError::Api { code: Some(c), .. } if c == "OVERRIDE_INVALID_BITS" => "the permission values were not valid".into(),
        other => clean_error(other),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT_EVERYONE: u64 = bits::VIEW_CHANNEL | bits::SEND_MESSAGES | bits::READ_MESSAGE_HISTORY | bits::ADD_REACTIONS | bits::EMBED_LINKS
        | bits::ATTACH_FILES | bits::CHANGE_NICKNAME | bits::CONNECT | bits::START_CALLS | bits::SPEAK | bits::VIDEO | bits::ANNOTATE | bits::SCREEN_SHARE | bits::CREATE_INVITE;

    fn role(id: &str, name: &str, pos: i64, perms: u64, everyone: bool) -> AdminRole {
        AdminRole { role_id: id.into(), name: name.into(), color: -1, position: pos, permissions: perms, mentionable: false, hoisted: false, is_everyone: everyone, icon: Default::default(), secondary_color: None }
    }

    #[test]
    fn all_permissions_is_every_defined_bit_with_no_overlap() {
        let all: Vec<&Desc> = GROUPS.iter().flat_map(|g| g.perms.iter()).collect();
        assert_eq!(all.len(), 30, "every bit appears exactly once in the role editor");
        let mut seen = 0u64;
        for d in &all { assert_eq!(seen & d.bit, 0, "duplicate bit {}", d.key); seen |= d.bit; }
        assert_eq!(seen, bits::ALL);
        assert_eq!(bits::START_CALLS, 1u64 << 31);
    }

    #[test]
    fn toggle_round_trips_high_bits() {
        for n in [24u32, 25, 26, 27, 28, 29, 30, 31, 32, 40, 62] {
            let b = 1u64 << n;
            let set = toggle_bit(0, b);
            assert_eq!(set, b);
            assert_eq!(toggle_bit(set, b), 0);
        }
        let off = toggle_bit(bits::ALL, bits::ANNOTATE);
        assert_eq!(off, bits::ALL & !bits::ANNOTATE);
        assert_eq!(toggle_bit(off, bits::ANNOTATE), bits::ALL);
    }

    #[test]
    fn chip_state_separates_own_from_everyone() {
        let s = chip_state(bits::KICK_MEMBERS, DEFAULT_EVERYONE, bits::KICK_MEMBERS, false);
        assert_eq!(s, ChipState { own: true, via_everyone: false, effective: true });
        let s = chip_state(0, DEFAULT_EVERYONE, bits::CONNECT, false);
        assert_eq!(s, ChipState { own: false, via_everyone: true, effective: true });
        let held = chip_state(bits::SEND_MESSAGES, DEFAULT_EVERYONE, bits::SEND_MESSAGES, false);
        assert!(held.own && held.via_everyone);
        // @everyone itself inherits nothing.
        assert_eq!(chip_state(DEFAULT_EVERYONE, DEFAULT_EVERYONE, bits::CONNECT, true), ChipState { own: true, via_everyone: false, effective: true });
        assert_eq!(chip_state(0, DEFAULT_EVERYONE, bits::BAN_MEMBERS, false), ChipState { own: false, via_everyone: false, effective: false });
    }

    #[test]
    fn count_group_tallies() {
        let text = GROUPS.iter().find(|g| g.title == "Text Channels").unwrap();
        let inherited = text.perms.iter().filter(|p| has(DEFAULT_EVERYONE, p.bit)).count() as u32;
        let (own, via, total) = count_group(text, bits::SEND_MESSAGES | bits::MANAGE_MESSAGES, DEFAULT_EVERYONE, false);
        assert_eq!((own, total), (2, text.perms.len() as u32));
        assert_eq!(via, inherited - 1);
        assert_eq!(count_group(text, DEFAULT_EVERYONE, DEFAULT_EVERYONE, true).1, 0);
    }

    #[test]
    fn text_channel_rows_are_the_nine_text_bits() {
        let mut keys: Vec<&str> = channel_permission_rows(Text).iter().map(|r| r.key).collect();
        keys.sort();
        let mut want = vec!["VIEW_CHANNEL", "SEND_MESSAGES", "MANAGE_MESSAGES", "SAVE_MESSAGES", "EMBED_LINKS", "ATTACH_FILES", "READ_MESSAGE_HISTORY", "MENTION_EVERYONE", "ADD_REACTIONS"];
        want.sort();
        assert_eq!(keys, want);
    }

    #[test]
    fn calls_channel_rows_and_wording() {
        let rows = channel_permission_rows(Huddle);
        let keys: Vec<&str> = rows.iter().map(|r| r.key).collect();
        for k in ["VIEW_CHANNEL", "MANAGE_CHANNELS", "CONNECT", "START_CALLS", "SPEAK", "VIDEO", "SCREEN_SHARE", "ANNOTATE", "PRIORITY_SPEAKER"] {
            assert!(keys.contains(&k), "{k}");
        }
        assert!(!keys.contains(&"MODERATE_CALL_MEDIA") && !keys.contains(&"MANAGE_CALL_MEMBERS"));
        assert_eq!(rows.iter().find(|r| r.key == "MANAGE_CHANNELS").unwrap().label, "Manage Calls");
        assert_eq!(rows.iter().find(|r| r.key == "VIEW_CHANNEL").unwrap().label, "View Calls Channel");
        assert_eq!(keys.iter().position(|k| *k == "START_CALLS"), keys.iter().position(|k| *k == "CONNECT").map(|i| i + 1));
        let sc = rows.iter().find(|r| r.key == "START_CALLS").unwrap();
        assert_eq!(sc.description, "Start a new call in this channel. Members without it can still join calls that are already running.");
        assert_eq!(channel_permission_mask(Huddle) & bits::SEND_MESSAGES, 0);
        assert_eq!(channel_permission_mask(Huddle) & bits::START_CALLS, bits::START_CALLS);
    }

    #[test]
    fn sections_are_ordered_and_named_per_kind() {
        let s = channel_permission_sections(Text);
        assert_eq!(s.iter().map(|x| x.0).collect::<Vec<_>>(), ["Access", "Messaging", "Moderation"]);
        assert_eq!(s[0].1.iter().map(|r| r.key).collect::<Vec<_>>(), ["VIEW_CHANNEL", "READ_MESSAGE_HISTORY"]);
        assert_eq!(channel_permission_sections(Huddle)[1].0, "In a call");
    }

    #[test]
    fn call_media_bits_keep_their_renamed_wording() {
        let d = GROUPS.iter().flat_map(|g| g.perms.iter()).find(|d| d.bit == 1 << 11).unwrap();
        assert_eq!((d.label, d.server_only), ("Moderate Call Media", true));
        let d = GROUPS.iter().flat_map(|g| g.perms.iter()).find(|d| d.bit == 1 << 12).unwrap();
        assert_eq!(d.label, "Manage Call Members");
    }

    #[test]
    fn settings_tab_visibility() {
        let none = settings_access(DEFAULT_EVERYONE, false);
        assert!(!none.can_open && none.can_create_invite);
        let owner = settings_access(0, true);
        assert!(owner.overview && owner.roles && owner.members && owner.bans && owner.audit && owner.emojis && owner.can_open);
        let admin = settings_access(bits::ADMINISTRATOR, false);
        assert!(admin.storage && admin.invites && admin.can_manage_channels);
        let kicker = settings_access(bits::KICK_MEMBERS, false);
        assert!(kicker.members && !kicker.bans && !kicker.overview && kicker.can_open);
        assert!(settings_access(bits::MANAGE_ROLES, false).members);
        assert!(settings_access(bits::MANAGE_NICKNAMES, false).members);
        assert!(settings_access(bits::MANAGE_EMOJIS, false).emojis && !settings_access(bits::MANAGE_EMOJIS, false).overview);
        let m = settings_access(bits::MANAGE_SERVER, false);
        assert!(m.overview && m.storage && m.invites && !m.roles);
        assert!(settings_access(bits::MANAGE_CHANNELS, false).can_manage_channels);
        assert!(!settings_access(bits::MANAGE_CHANNELS, false).can_open);
    }

    #[test]
    fn role_order_puts_everyone_last() {
        let mut v = vec![role("e", "everyone", 0, 0, true), role("a", "a", 5, 0, false), role("b", "b", 9, 0, false), role("c", "c", 5, 0, false)];
        sort_roles_for_display(&mut v);
        assert_eq!(v.iter().map(|r| r.role_id.as_str()).collect::<Vec<_>>(), ["b", "a", "c", "e"]);
    }

    #[test]
    fn move_position_is_the_midpoint() {
        let v = vec![role("a", "a", 4000, 0, false), role("b", "b", 3000, 0, false), role("c", "c", 1000, 0, false)];
        // c to the top: above a, +1000 past the end
        assert_eq!(compute_move_position(&v, 2, 0), 4500);
        // a to the bottom: lower bound 0
        assert_eq!(compute_move_position(&v, 0, 2), (1000 + 0) / 2);
        // b between a and c stays between
        let p = compute_move_position(&v, 1, 1);
        assert!(p < 4000 && p > 1000);
        // never below 1
        let w = vec![role("a", "a", 1, 0, false), role("b", "b", 1, 0, false)];
        assert_eq!(compute_move_position(&w, 0, 1), 1);
    }

    #[test]
    fn role_colours() {
        assert_eq!(role_color_hex(-1), None);
        assert_eq!(role_color_hex(0x25E0C8).as_deref(), Some("#25e0c8"));
        assert_eq!(role_color_hex(0), Some("#000000".into()));
        assert_eq!(role_color_from_hex("#25E0C8"), Some(0x25E0C8));
        assert_eq!(role_color_from_hex("25e0c8"), Some(0x25E0C8));
        assert_eq!(role_color_from_hex("#25e0c"), None);
        assert_eq!(role_color_from_hex("#gggggg"), None);
        // The API sends an int; the old roster parser only read strings.
        assert_eq!(role_color_of_json(Some(&json!(0xff0000))).as_deref(), Some("#ff0000"));
        assert_eq!(role_color_of_json(Some(&json!(-1))), None);
        assert_eq!(role_color_of_json(Some(&json!("#00ff00"))).as_deref(), Some("#00ff00"));
        assert_eq!(role_color_of_json(None), None);
    }

    #[test]
    fn plain_name_rule() {
        assert!(is_plain_name("General chat-2.0_x's"));
        assert!(!is_plain_name("no#hash") && !is_plain_name("") && !is_plain_name("émoji"));
        assert_eq!(to_plain_name("a#b!c d"), "abc d");
    }

    fn fixture() -> Vec<AdminRole> {
        vec![
            role("ev", "@everyone", 0, DEFAULT_EVERYONE, true),
            role("mod", "Mods", 2000, bits::MANAGE_MESSAGES | bits::KICK_MEMBERS, false),
            role("adm", "Admins", 5000, bits::ADMINISTRATOR, false),
        ]
    }

    #[test]
    fn owner_and_admin_short_circuit() {
        let roles = fixture();
        let r = resolve_effective(&roles, Some("o"), &[], &Subject::Member { user_id: "o", role_ids: &[], muted_until_ms: None }, 0);
        assert_eq!((r.perms, r.short_circuit), (bits::ALL, Some("owner")));
        assert_eq!(describe_reason(&r.explain(bits::BAN_MEMBERS)), "Server owner — everything allowed");
        let ids = vec!["adm".to_string()];
        let r = resolve_effective(&roles, Some("o"), &[], &Subject::Member { user_id: "u", role_ids: &ids, muted_until_ms: None }, 0);
        assert_eq!(r.short_circuit, Some("admin"));
        assert_eq!(describe_reason(&r.explain(bits::BAN_MEMBERS)), "Admin via @Admins — everything allowed");
    }

    #[test]
    fn override_tiers_apply_in_order() {
        let roles = fixture();
        let ids = vec!["mod".to_string()];
        let cat = Tier { kind: "category", label: "‘Staff’ category".into(), overrides: vec![
            Override { target_kind: "role".into(), target_id: "ev".into(), allow: 0, deny: bits::VIEW_CHANNEL },
            Override { target_kind: "role".into(), target_id: "mod".into(), allow: bits::VIEW_CHANNEL, deny: 0 },
        ] };
        let chan = Tier { kind: "channel", label: "this channel".into(), overrides: vec![
            Override { target_kind: "member".into(), target_id: "u".into(), allow: 0, deny: bits::SEND_MESSAGES },
        ] };
        let tiers = vec![cat, chan];
        let r = resolve_effective(&roles, None, &tiers, &Subject::Member { user_id: "u", role_ids: &ids, muted_until_ms: None }, 0);
        // @everyone denied, the role's allow wins; member override removes SEND.
        assert!(r.has(bits::VIEW_CHANNEL) && !r.has(bits::SEND_MESSAGES));
        assert_eq!(describe_reason(&r.explain(bits::VIEW_CHANNEL)), "Allowed by ‘Staff’ category (@Mods)");
        assert_eq!(describe_reason(&r.explain(bits::SEND_MESSAGES)), "Denied by this channel (member override)");
        assert_eq!(describe_reason(&r.explain(bits::KICK_MEMBERS)), "Allowed by @Mods role");
        assert_eq!(describe_reason(&r.explain(bits::BAN_MEMBERS)), "No role grants this");
        // A plain member (no Mods role) cannot see it.
        let r = resolve_effective(&roles, None, &tiers, &Subject::Member { user_id: "x", role_ids: &[], muted_until_ms: None }, 0);
        assert!(!r.has(bits::VIEW_CHANNEL));
        assert_eq!(describe_reason(&r.explain(bits::VIEW_CHANNEL)), "Denied by ‘Staff’ category (@@everyone)".replace("@@", "@"));
    }

    #[test]
    fn timeout_strips_send_and_speak() {
        let roles = fixture();
        let m = |until| Subject::Member { user_id: "u", role_ids: &[], muted_until_ms: until };
        let r = resolve_effective(&roles, None, &[], &m(Some(2_000)), 1_000);
        assert!(!r.has(bits::SEND_MESSAGES) && !r.has(bits::SPEAK) && r.has(bits::VIEW_CHANNEL));
        assert_eq!(r.explain(bits::SEND_MESSAGES), Reason::Muted);
        assert!(resolve_effective(&roles, None, &[], &m(Some(500)), 1_000).has(bits::SEND_MESSAGES));
    }

    #[test]
    fn role_subject_ignores_member_overrides() {
        let roles = fixture();
        let t = Tier { kind: "channel", label: "this channel".into(), overrides: vec![Override { target_kind: "role".into(), target_id: "mod".into(), allow: bits::MENTION_EVERYONE, deny: 0 }] };
        let r = resolve_effective(&roles, None, &[t], &Subject::Role { role_id: "mod" }, 0);
        assert!(r.has(bits::MENTION_EVERYONE) && r.has(bits::KICK_MEMBERS));
        let ev = resolve_effective(&roles, None, &[], &Subject::Role { role_id: "ev" }, 0);
        assert_eq!(ev.perms, DEFAULT_EVERYONE);
    }

    #[test]
    fn draft_diff_sends_everyone_first_and_deletes_cleared() {
        let rows = vec![
            Override { target_kind: "role".into(), target_id: "old".into(), allow: 1, deny: 0 },
            Override { target_kind: "role".into(), target_id: "gone".into(), allow: 0, deny: 2 },
        ];
        let base = draft_from_rows(&rows);
        let mut want = base.clone();
        want.insert(role_key("aaa"), (4, 0));
        want.insert(role_key("ev"), (0, bits::VIEW_CHANNEL));
        want.remove(&role_key("gone"));
        want.insert(role_key("old"), (0, 0)); // cleared in place
        let (ups, dels) = diff_draft(&base, &want, Some("role:ev"));
        assert_eq!(ups[0].0, "role:ev");
        assert_eq!(ups.len(), 2);
        let mut d = dels; d.sort();
        assert_eq!(d, ["role:gone", "role:old"]);
        // nothing changed → nothing to do
        assert_eq!(diff_draft(&base, &base, None), (vec![], vec![]));
    }

    #[test]
    fn presets_build_and_detect_round_trip() {
        let mask = channel_permission_mask(Text);
        let roles = vec!["mod".to_string()];
        let none: Vec<String> = vec![];
        assert!(build_preset(Preset::Public, Text, "ev", &[], &[], false).is_empty());
        let p = build_preset(Preset::Public, Text, "ev", &[], &[], true);
        assert_eq!(p.get("role:ev"), Some(&(bits::VIEW_CHANNEL, 0)));
        let private = build_preset(Preset::Private, Text, "ev", &roles, &none, false);
        assert_eq!(private.get("role:ev"), Some(&(0, bits::VIEW_CHANNEL)));
        assert_eq!(private.get("role:mod"), Some(&(bits::VIEW_CHANNEL, 0)));
        let staff_ids = vec!["mod".to_string()];
        assert_eq!(detect_preset(&private, Text, "ev", &staff_ids, mask).0, Some(Preset::Staff));
        assert_eq!(detect_preset(&private, Text, "ev", &["other".to_string()], mask).0, Some(Preset::Private));
        let ro = build_preset(Preset::ReadOnly, Text, "ev", &roles, &none, false);
        assert_eq!(ro.get("role:ev"), Some(&(0, bits::SEND_MESSAGES)));
        assert_eq!(detect_preset(&ro, Text, "ev", &none, mask).0, Some(Preset::ReadOnly));
        assert_eq!(detect_preset(&Draft::new(), Text, "ev", &none, mask).0, Some(Preset::Public));
        let mut custom = Draft::new();
        custom.insert(role_key("x"), (0, bits::ADD_REACTIONS));
        assert_eq!(detect_preset(&custom, Text, "ev", &none, mask).0, None);
        // Calls read-only mutes speak/video/share
        assert_eq!(readonly_bits(Huddle), bits::SPEAK | bits::VIDEO | bits::SCREEN_SHARE);
    }

    #[test]
    fn staff_roles_exclude_admins_and_everyone() {
        let mut roles = fixture();
        roles.push(role("jr", "Jr", 1000, bits::BAN_MEMBERS, false));
        roles.push(role("plain", "Plain", 500, bits::SEND_MESSAGES, false));
        assert_eq!(staff_role_ids(&roles), ["mod", "jr"]);
    }

    #[test]
    fn role_json_parsing_reads_the_wire_shape() {
        let r = role_from_json(&json!({ "role_id": "r1", "name": "Mods", "color": 2_500_000, "position": 2000, "permissions": "2147483648", "mentionable": true, "hoisted": true, "is_everyone": false })).unwrap();
        assert_eq!((r.color, r.permissions, r.mentionable, r.hoisted), (2_500_000, 1u64 << 31, true, true));
        assert_eq!(role_from_json(&json!({ "name": "x" })), None);
    }

    #[test]
    fn lockout_guard_premise_grant_first_keeps_my_view() {
        // save_overrides sends a change only when it takes nothing away from MY resolved bits.
        let roles = fixture();
        let ids = vec!["mod".to_string()];
        let me = |ovs: Vec<Override>| resolve_effective(&roles, None, &[Tier { kind: "channel", label: "c".into(), overrides: ovs }], &Subject::Member { user_id: "u", role_ids: &ids, muted_until_ms: None }, 0).perms;
        let deny_everyone = Override { target_kind: "role".into(), target_id: "ev".into(), allow: 0, deny: bits::VIEW_CHANNEL };
        let grant_mod = Override { target_kind: "role".into(), target_id: "mod".into(), allow: bits::VIEW_CHANNEL, deny: 0 };
        let none = me(vec![]);
        assert!(none & !me(vec![deny_everyone.clone()]) != 0, "denying @everyone first would lock me out of VIEW");
        assert_eq!(none & !me(vec![grant_mod.clone()]), 0, "granting my role first loses nothing");
        assert_eq!(me(vec![grant_mod.clone()]) & !me(vec![grant_mod, deny_everyone]), 0, "then the deny is safe");
    }

    // ── channel-create lane ──

    fn spec(kind: &str) -> NewChannel {
        NewChannel { name: " ops ".into(), kind: kind.into(), category_id: Some("c1".into()), topic: Some(" secret plans ".into()), icon_name: Some("Lock".into()),
            member_limit: Some(5), max_calls: Some(2), end_call_when_starter_leaves: true, call_naming: Some(json!({"style":"fixed"})), overrides: vec![], ..Default::default() }
    }

    #[test]
    fn create_body_open_channel_carries_everything_in_one_post() {
        let b = create_body(&spec("text"), false);
        assert_eq!(b["name"], "ops");
        assert_eq!(b["parent_category_id"], "c1");
        assert_eq!(b["topic"], "secret plans");
        assert_eq!(b["icon_name"], "Lock");
        assert!(b.get("member_limit").is_none(), "call limits are Calls-only");
        assert!(b.get("call_naming").is_none());
    }

    #[test]
    fn create_body_restricted_channel_holds_back_metadata_until_hidden() {
        let s = spec("text");
        let b = create_body(&s, true);
        assert!(b.get("topic").is_none() && b.get("icon_name").is_none(), "nothing readable beyond the name in the window: {b}");
        let x = extras_body(&s, true).unwrap();
        assert_eq!(x["topic"], "secret plans");
        assert_eq!(x["icon_name"], "Lock");
    }

    #[test]
    fn create_body_calls_channel_limits_and_naming() {
        let s = spec("huddle");
        let open = create_body(&s, false);
        assert_eq!(open["member_limit"], 5);
        assert_eq!(open["max_calls"], 2);
        assert_eq!(open["end_call_when_starter_leaves"], true);
        assert_eq!(open["call_naming"]["style"], "fixed");
        assert!(open.get("topic").is_none(), "topic is text-only");
        let hidden = create_body(&s, true);
        assert_eq!(hidden["member_limit"], 5, "limits are not metadata worth hiding; they go with the create");
        assert!(hidden.get("call_naming").is_none());
        assert_eq!(extras_body(&s, true).unwrap()["call_naming"]["style"], "fixed");
    }

    #[test]
    fn create_body_out_of_range_limits_and_no_category() {
        let mut s = spec("huddle");
        s.member_limit = Some(0); s.max_calls = Some(51); s.category_id = Some(String::new()); s.end_call_when_starter_leaves = false;
        let b = create_body(&s, false);
        assert!(b.get("member_limit").is_none() && b.get("max_calls").is_none() && b.get("parent_category_id").is_none() && b.get("end_call_when_starter_leaves").is_none());
    }

    #[test]
    fn extras_body_none_when_nothing_follows() {
        let mut s = spec("text");
        s.topic = Some("   ".into()); s.icon_name = None;
        assert_eq!(extras_body(&s, true), None);
    }

    #[test]
    fn restricts_view_reads_the_everyone_deny() {
        let mut d = Draft::new();
        assert!(!restricts_view(&d, "role:ev"));
        d.insert("role:ev".into(), (0, bits::SEND_MESSAGES));
        assert!(!restricts_view(&d, "role:ev"), "read-only is not hidden");
        d.insert("role:ev".into(), (0, bits::VIEW_CHANNEL | bits::SEND_MESSAGES));
        assert!(restricts_view(&d, "role:ev"));
        assert!(!restricts_view(&d, "role:other"));
        // The private preset IS a view restriction.
        let roles = vec![role("ev", "@everyone", 0, DEFAULT_EVERYONE, true), role("mod", "Mods", 1, 0, false)];
        let p = build_preset(Preset::Private, ChannelKind::Text, "ev", &["mod".into()], &[], false);
        let _ = roles;
        assert!(restricts_view(&p, "role:ev"));
    }

    #[test]
    fn validate_new_channel_rules() {
        assert!(validate_new_channel(&spec("text")).is_ok());
        let mut s = spec("text"); s.name = "  ".into(); assert!(validate_new_channel(&s).is_err());
        let mut s = spec("text"); s.name = "a".repeat(51); assert!(validate_new_channel(&s).is_err());
        let mut s = spec("text"); s.name = "no/slash".into(); assert!(validate_new_channel(&s).is_err());
        let mut s = spec("voice"); s.name = "x".into(); assert!(validate_new_channel(&s).is_err(), "voice is legacy: not creatable");
        let mut s = spec("text"); s.topic = Some("t".repeat(501)); assert!(validate_new_channel(&s).is_err());
        let mut s = spec("text"); s.icon_name = Some("i".repeat(33)); assert!(validate_new_channel(&s).is_err());
    }

    fn actions(v: &[CreateEntry]) -> Vec<&str> { v.iter().map(|e| e.action).collect() }

    #[test]
    fn create_menu_per_place() {
        assert_eq!(actions(&create_menu(CreateWhere::Top, true, true)), ["channel", "calls_channel", "category", "divider"]);
        assert_eq!(actions(&create_menu(CreateWhere::Calls, true, true)), ["calls_channel", "calls_category", "calls_divider"]);
        let cat = create_menu(CreateWhere::Category { id: "c1", calls: false, sub: false }, true, true);
        assert_eq!(actions(&cat), ["channel", "subcategory", "divider"]);
        assert!(cat.iter().all(|e| e.container.as_deref() == Some("c1")), "pre-selects the category");
        assert_eq!(actions(&create_menu(CreateWhere::Category { id: "s1", calls: false, sub: true }, true, true)), ["channel", "divider"], "one nesting level");
        assert_eq!(actions(&create_menu(CreateWhere::Category { id: "h1", calls: true, sub: false }, true, true)), ["calls_channel", "calls_divider"], "Calls has no sub-categories");
    }

    #[test]
    fn create_menu_old_api_and_no_permission() {
        assert_eq!(actions(&create_menu(CreateWhere::Top, true, false)), ["channel", "calls_channel", "category"]);
        assert_eq!(actions(&create_menu(CreateWhere::Category { id: "c1", calls: false, sub: false }, true, false)), ["channel"], "one entry: the + may go straight to it");
        assert_eq!(actions(&create_menu(CreateWhere::Category { id: "h1", calls: true, sub: false }, true, false)), ["calls_channel"]);
        assert!(create_menu(CreateWhere::Top, false, true).is_empty());
        assert!(create_menu(CreateWhere::Category { id: "c1", calls: false, sub: false }, false, true).is_empty());
    }


    #[test]
    fn category_bodies_rules() {
        let sub = NewCategory { name: " Wood ".into(), kind: "text".into(), parent_id: Some("p".into()), icon_name: Some("Hammer".into()), header_style: Some("pill".into()), ..Default::default() };
        let (b, x) = category_bodies(&sub, None, false);
        assert_eq!(b["parent_category_id"], "p");
        assert_eq!(b["icon_name"], "Hammer");
        assert!(b.get("header_style").is_none(), "a sub-category has no divider look");
        assert!(x.is_none());
        let (b, x) = category_bodies(&sub, None, true);
        assert!(b.get("icon_name").is_none());
        assert_eq!(x.unwrap()["icon_name"], "Hammer");
        let top = NewCategory { name: "Ops".into(), kind: "huddle".into(), header_style: Some("pill".into()), icon_name: Some("X".into()), ..Default::default() };
        let (b, _) = category_bodies(&top, Some("#112233"), false);
        assert_eq!(b["header_style"], "pill");
        assert_eq!(b["header_color"], "#112233");
        assert!(b.get("icon_name").is_none(), "icons are sub-category only");
        let plain = NewCategory { name: "Ops".into(), kind: "text".into(), ..Default::default() };
        assert_eq!(category_bodies(&plain, None, true), (json!({"name":"Ops","kind":"text"}), None));
    }

    // ── create with `permission_overrides` (atomic private create) against a scripted HTTP server ──────────

    mod atomic_create {
        use super::*;
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        type Log = Arc<Mutex<Vec<(String, String, Value)>>>;

        /// Logs (method, path, JSON body); `route(method, path, body)` answers.
        async fn serve(log: Log, route: impl Fn(&str, &str, &Value) -> (u16, String) + Send + Sync + 'static) -> u16 {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            let route = Arc::new(route);
            tokio::spawn(async move {
                loop {
                    let Ok((mut sock, _)) = l.accept().await else { break };
                    let (log, route) = (log.clone(), route.clone());
                    tokio::spawn(async move {
                        let mut raw = Vec::new();
                        let mut buf = vec![0u8; 65536];
                        loop {
                            let n = sock.read(&mut buf).await.unwrap_or(0);
                            if n == 0 { break; }
                            raw.extend_from_slice(&buf[..n]);
                            let text = String::from_utf8_lossy(&raw).to_string();
                            if let Some(i) = text.find("\r\n\r\n") {
                                let want = text[..i].lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                                if raw.len() >= i + 4 + want { break; }
                            }
                        }
                        let text = String::from_utf8_lossy(&raw).to_string();
                        let mut first = text.lines().next().unwrap_or("").split(' ');
                        let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                        let b: Value = text.split("\r\n\r\n").nth(1).and_then(|b| serde_json::from_str(b).ok()).unwrap_or(Value::Null);
                        log.lock().unwrap().push((m.clone(), p.clone(), b.clone()));
                        let (code, out) = route(&m, &p, &b);
                        let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).as_bytes()).await;
                    });
                }
            });
            port
        }

        const OLD_REFUSAL: &str = r#"{"statusCode":400,"message":["property permission_overrides should not exist"],"error":"Bad Request"}"#;
        const NO: std::sync::atomic::Ordering = std::sync::atomic::Ordering::Relaxed;

        fn base_route(m: &str, p: &str) -> Option<(u16, String)> {
            if m == "GET" && p.ends_with("/roles") { return Some((200, r#"[{"role_id":"ev","name":"@everyone","is_everyone":true,"position":0,"permissions":"1"}]"#.into())); }
            if m == "GET" && (p.ends_with("/members") || p.contains("/categories?") || p.contains("/channels") || p.contains("/unread") || p.contains("/dividers") || p.ends_with("/overrides")) { return Some((200, "[]".into())); }
            if m == "PATCH" || m == "DELETE" { return Some((200, "{}".into())); }
            None
        }

        fn engine(port: u16) -> Arc<Engine> { crate::key_pacing::tests::engine_on(port) }
        fn posts(log: &Log) -> Vec<(String, Value)> { log.lock().unwrap().iter().filter(|(m, p, _)| m == "POST" && (p.ends_with("/channels") || p.ends_with("/categories"))).map(|(_, p, b)| (p.clone(), b.clone())).collect() }
        fn writes(log: &Log, method: &str) -> Vec<(String, Value)> { log.lock().unwrap().iter().filter(|(m, ..)| m == method).map(|(_, p, b)| (p.clone(), b.clone())).collect() }

        fn rows() -> Vec<Override> {
            vec![
                Override { target_kind: "role".into(), target_id: "ev".into(), allow: 0, deny: bits::VIEW_CHANNEL },
                Override { target_kind: "role".into(), target_id: "r2".into(), allow: bits::VIEW_CHANNEL, deny: 0 },
                Override { target_kind: "member".into(), target_id: "u9".into(), allow: 0, deny: 0 },
            ]
        }
        fn private_channel() -> NewChannel { NewChannel { name: "secret".into(), kind: "text".into(), topic: Some("hush".into()), icon_name: Some("lock".into()), overrides: rows(), ..Default::default() } }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_new_server_gets_one_create_with_the_overrides_and_no_patch() {
            let log: Log = Default::default();
            let e = engine(serve(log.clone(), |m, p, _| base_route(m, p).unwrap_or((200, r#"{"channel_id":"c1"}"#.into()))).await);
            let out = e.create_channel_full("s", &private_channel()).await.unwrap();
            assert_eq!(out.channel_id.as_deref(), Some("c1"));
            assert!(out.not_applied.is_empty() && !out.exposed);
            let p = posts(&log);
            assert_eq!(p.len(), 1, "one create");
            let b = &p[0].1;
            assert_eq!(b["topic"], "hush", "topic rides in the same create");
            assert_eq!(b["icon_name"], "lock");
            assert_eq!(b["permission_overrides"], json!([
                { "target_kind": "role", "target_id": "ev", "allow_bits": "0", "deny_bits": bits::VIEW_CHANNEL.to_string() },
                { "target_kind": "role", "target_id": "r2", "allow_bits": bits::VIEW_CHANNEL.to_string(), "deny_bits": "0" },
            ]), "zero/zero row left out, bits are decimal strings");
            assert!(writes(&log, "PATCH").is_empty() && writes(&log, "DELETE").is_empty(), "no PATCH, no rollback");
            assert!(!log.lock().unwrap().iter().any(|(m, p, _)| m == "GET" && (p.ends_with("/roles") || p.ends_with("/members"))), "nothing read before the create");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn an_old_server_falls_back_on_the_exact_refusal_remembers_it_and_keeps_the_protections() {
            let log: Log = Default::default();
            let e = engine(serve(log.clone(), |m, p, b| {
                if let Some(r) = base_route(m, p) { return r; }
                if b.get("permission_overrides").is_some() { return (400, OLD_REFUSAL.into()); }
                (200, r#"{"channel_id":"c2"}"#.into())
            }).await);
            let out = e.create_channel_full("s", &private_channel()).await.unwrap();
            assert_eq!(out.channel_id.as_deref(), Some("c2"));
            let p = posts(&log);
            assert_eq!(p.len(), 2, "the probe, then the plain create");
            assert!(p[0].1.get("permission_overrides").is_some());
            assert!(p[1].1.get("permission_overrides").is_none() && p[1].1.get("topic").is_none() && p[1].1.get("icon_name").is_none(), "topic / icon held back until hidden: {}", p[1].1);
            let patches = writes(&log, "PATCH");
            let first_override = patches.iter().position(|(p, _)| p.ends_with("/channels/c2/overrides")).expect("overrides applied");
            let topic = patches.iter().position(|(p, b)| p.ends_with("/channels/c2") && b["topic"] == "hush").expect("topic follows");
            assert!(first_override < topic, "hidden first, topic after");
            assert_eq!(patches[first_override].1["target_id"], "ev", "@everyone first");
            // Remembered: the second create skips the probe.
            e.create_channel_full("s", &private_channel()).await.unwrap();
            assert_eq!(posts(&log).iter().filter(|(_, b)| b.get("permission_overrides").is_some()).count(), 1, "probed once per session");
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn any_other_refusal_surfaces_and_creates_nothing_and_is_never_retried_without_the_restriction() {
            let cases: Vec<(u16, &str)> = vec![
                (403, r#"{"message":"no","code":"OVERRIDE_MISSING_PERMISSION"}"#),
                (403, r#"{"message":"no","code":"OVERRIDE_HIERARCHY"}"#),
                (400, r#"{"message":"bad bits","code":"OVERRIDE_INVALID_BITS"}"#),
                (400, r#"{"message":"dup","code":"OVERRIDE_DUPLICATE_TARGET"}"#),
                (400, r#"{"message":["allow_bits must be a string","property permission_overrides.0.foo should not exist"]}"#),
                (400, r#"{"message":"property name should not exist"}"#),
                (404, r#"{"message":"Cannot POST"}"#),
                (500, r#"{"message":"boom"}"#),
            ];
            for (code, reply) in cases {
                let log: Log = Default::default();
                let r = reply.to_owned();
                let e = engine(serve(log.clone(), move |m, p, _| base_route(m, p).unwrap_or((code, r.clone()))).await);
                assert!(e.create_channel_full("s", &private_channel()).await.is_err(), "{code} {reply}");
                assert!(!posts(&log).is_empty() && posts(&log).iter().all(|(_, b)| b.get("permission_overrides").is_some()), "{code} {reply}: only restricted creates were sent");
                assert!(writes(&log, "PATCH").is_empty(), "{code}: nothing applied");
                let cat = NewCategory { name: "Vault".into(), kind: "text".into(), overrides: rows(), ..Default::default() };
                assert!(e.create_category_full("s", &cat).await.is_err());
                assert!(posts(&log).iter().all(|(_, b)| b.get("permission_overrides").is_some()), "{code}: category not retried plain");
                assert_eq!(e.create_overrides_cap.load(NO), crate::server_admin::CREATE_OVERRIDES_UNKNOWN, "{code}: no capability learned from it");
            }
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn an_unreachable_server_does_not_fall_back_either() {
            let port = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap().port() };
            let e = engine(port);
            assert!(e.create_channel_full("s", &private_channel()).await.is_err());
            assert_eq!(e.create_overrides_cap.load(NO), crate::server_admin::CREATE_OVERRIDES_UNKNOWN);
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn categories_sub_categories_and_divider_categories_carry_their_overrides_in_the_one_create() {
            let log: Log = Default::default();
            let e = engine(serve(log.clone(), |m, p, _| base_route(m, p).unwrap_or((200, r#"{"category_id":"k1"}"#.into()))).await);
            let top = NewCategory { name: "Staff".into(), kind: "text".into(), overrides: rows(), ..Default::default() };
            let sub = NewCategory { name: "Mods".into(), kind: "text".into(), parent_id: Some("p1".into()), icon_name: Some("shield".into()), overrides: rows(), ..Default::default() };
            let style = ["line", "plain", "label", "bar"].into_iter().find(|s| crate::channel_layout::is_label_divider_style(s)).expect("a divider style exists");
            let div = NewCategory { name: "Zone".into(), kind: "text".into(), header_style: Some(style.into()), header_color: Some("#112233".into()), overrides: rows(), ..Default::default() };
            for c in [&top, &sub, &div] {
                assert_eq!(e.create_category_full("s", c).await.unwrap().channel_id.as_deref(), Some("k1"));
            }
            let p = posts(&log);
            assert_eq!(p.len(), 3);
            assert!(p.iter().all(|(path, b)| path.ends_with("/servers/s/categories") && b["permission_overrides"].as_array().map(Vec::len) == Some(2)));
            assert_eq!(p[1].1["parent_category_id"], "p1");
            assert_eq!(p[1].1["icon_name"], "shield", "sub-category icon in the same create");
            assert_eq!(p[2].1["header_style"], style);
            assert_eq!(p[2].1["header_color"], "#112233", "divider look in the same create");
            assert!(writes(&log, "PATCH").is_empty() && writes(&log, "DELETE").is_empty());
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn an_old_server_still_gets_categories_two_step_with_the_icon_held_back() {
            let log: Log = Default::default();
            let e = engine(serve(log.clone(), |m, p, b| {
                if let Some(r) = base_route(m, p) { return r; }
                if b.get("permission_overrides").is_some() { return (400, OLD_REFUSAL.into()); }
                (200, r#"{"category_id":"k2"}"#.into())
            }).await);
            let sub = NewCategory { name: "Mods".into(), kind: "text".into(), parent_id: Some("p1".into()), icon_name: Some("shield".into()), overrides: rows(), ..Default::default() };
            assert_eq!(e.create_category_full("s", &sub).await.unwrap().channel_id.as_deref(), Some("k2"));
            let p = posts(&log);
            assert_eq!(p.len(), 2);
            assert!(p[1].1.get("icon_name").is_none());
            let patches = writes(&log, "PATCH");
            assert!(patches.iter().any(|(p, _)| p.ends_with("/categories/k2/overrides")));
            assert!(patches.iter().any(|(p, b)| p.ends_with("/categories/k2") && b["icon_name"] == "shield"));
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn a_plain_create_is_unchanged() {
            let log: Log = Default::default();
            let e = engine(serve(log.clone(), |m, p, _| base_route(m, p).unwrap_or((200, r#"{"channel_id":"c3"}"#.into()))).await);
            let plain = NewChannel { name: "general".into(), kind: "text".into(), topic: Some("hi".into()), ..Default::default() };
            e.create_channel_full("s", &plain).await.unwrap();
            // all-zero rows are not a restriction either
            let zero = NewChannel { name: "zeros".into(), kind: "text".into(), overrides: vec![Override { target_kind: "role".into(), target_id: "ev".into(), allow: 0, deny: 0 }], ..Default::default() };
            e.create_channel_full("s", &zero).await.unwrap();
            let p = posts(&log);
            assert_eq!(p.len(), 2);
            assert!(p.iter().all(|(_, b)| b.get("permission_overrides").is_none()), "the key is omitted, not sent as []");
            assert_eq!(p[0].1["topic"], "hi");
            assert!(writes(&log, "PATCH").is_empty());
            assert_eq!(e.create_overrides_cap.load(NO), crate::server_admin::CREATE_OVERRIDES_UNKNOWN);
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn more_than_fifty_rows_is_refused_before_anything_is_sent() {
            let log: Log = Default::default();
            let e = engine(serve(log.clone(), |m, p, _| base_route(m, p).unwrap_or((200, r#"{"channel_id":"c4"}"#.into()))).await);
            let many = |n: usize| (0..n).map(|i| Override { target_kind: "member".into(), target_id: format!("u{i}"), allow: 0, deny: bits::VIEW_CHANNEL }).collect::<Vec<_>>();
            let spec = |n| NewChannel { name: "big".into(), kind: "text".into(), overrides: many(n), ..Default::default() };
            let msg = e.create_channel_full("s", &spec(51)).await.unwrap_err().to_string();
            assert!(msg.contains("at most 50"), "{msg}");
            assert!(log.lock().unwrap().is_empty(), "nothing sent");
            e.create_channel_full("s", &spec(50)).await.unwrap();
            assert_eq!(posts(&log)[0].1["permission_overrides"].as_array().unwrap().len(), 50);
            // duplicates collapse to one row per target before counting
            let dup = NewChannel { name: "dups".into(), kind: "text".into(), overrides: [many(30), many(30)].concat(), ..Default::default() };
            e.create_channel_full("s", &dup).await.unwrap();
            assert_eq!(posts(&log)[1].1["permission_overrides"].as_array().unwrap().len(), 30);
        }

        #[tokio::test(flavor = "multi_thread")]
        async fn the_capability_is_probed_again_after_a_reconnect() {
            let log: Log = Default::default();
            let upgraded = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let up = upgraded.clone();
            let e = engine(serve(log.clone(), move |m, p, b| {
                if let Some(r) = base_route(m, p) { return r; }
                if b.get("permission_overrides").is_some() && !up.load(NO) { return (400, OLD_REFUSAL.into()); }
                (200, r#"{"channel_id":"c5"}"#.into())
            }).await);
            e.set_runtime_handle(tokio::runtime::Handle::current());
            e.create_channel_full("s", &private_channel()).await.unwrap();
            assert_eq!(e.create_overrides_cap.load(NO), crate::server_admin::CREATE_OVERRIDES_NO);
            upgraded.store(true, NO);
            e.on_gateway_event(cl_net::gateway::GatewayEvent::State(cl_net::gateway::ConnState::Open));
            assert_eq!(e.create_overrides_cap.load(NO), crate::server_admin::CREATE_OVERRIDES_UNKNOWN);
            log.lock().unwrap().clear();
            e.create_channel_full("s", &private_channel()).await.unwrap();
            let p = posts(&log);
            assert!(p.iter().any(|(_, b)| b.get("permission_overrides").is_some() && b["topic"] == "hush"), "re-probed and took the atomic path");
            assert_eq!(e.create_overrides_cap.load(NO), crate::server_admin::CREATE_OVERRIDES_YES);
        }
    }
}
