//! FFI for server administration, lane A (docs/handoff/srv-admin.md). Logic is in
//! `cl_sync::server_admin`; this only converts types. A separate file so it merges cleanly.
use cl_sync::server_admin as sa;

use super::{join, ClEngine, ClError};

#[derive(uniffi::Record)]
pub struct SettingsAccessFfi {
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
    pub can_manage_channels: bool,
}

#[derive(uniffi::Record, Clone)]
pub struct AdminRoleFfi {
    pub role_id: String,
    pub name: String,
    /// `#rrggbb`, none when the role has no colour.
    pub color_hex: Option<String>,
    pub position: i64,
    /// Decimal string (u64 bits).
    pub permissions: String,
    pub mentionable: bool,
    pub hoisted: bool,
    pub is_everyone: bool,
    /// The role's own icon (emoji or image), none when it has none or on a server without role icons.
    pub icon: Option<super::srv_members::RoleIconFfi>,
    /// Gradient end `#rrggbb` (none = solid, or no primary colour). Set with `set_role_secondary_color`.
    #[uniffi(default = None)]
    pub secondary_hex: Option<String>,
}

#[derive(uniffi::Record)]
pub struct PermRowFfi {
    pub key: String,
    pub label: String,
    pub description: String,
    pub bit: u64,
    pub danger: bool,
}

#[derive(uniffi::Record)]
pub struct PermGroupFfi {
    pub title: String,
    pub rows: Vec<PermRowFfi>,
}

#[derive(uniffi::Record)]
pub struct ChipStateFfi {
    pub own: bool,
    pub via_everyone: bool,
    pub effective: bool,
}

#[derive(uniffi::Record, Clone)]
pub struct OverrideFfi {
    /// `role` | `member`
    pub target_kind: String,
    pub target_id: String,
    pub allow: u64,
    pub deny: u64,
}

#[derive(uniffi::Record)]
pub struct PreviewRowFfi {
    pub bit: u64,
    pub why: String,
    pub allowed: bool,
}

#[derive(uniffi::Record)]
pub struct PresetFfi {
    /// `public` | `private` | `readonly` | `staff` | `custom`
    pub id: String,
    pub role_ids: Vec<String>,
    pub member_ids: Vec<String>,
}

#[derive(uniffi::Record)]
pub struct ChannelOrderItemFfi {
    pub channel_id: String,
    pub category_id: Option<String>,
}

#[derive(uniffi::Record)]
pub struct ServerOverviewFfi {
    pub name: String,
    pub description: String,
    pub owner_user_id: Option<String>,
    /// `all` | `mentions`
    pub default_notification_level: String,
    pub system_channel_id: Option<String>,
}

#[derive(uniffi::Record)]
pub struct RosterMemberFfi {
    pub user_id: String,
    pub username: String,
    pub nickname: Option<String>,
    pub role_ids: Vec<String>,
}

fn role_ffi(r: sa::AdminRole) -> AdminRoleFfi {
    let icon = cl_sync::role_icon::role_icon_of(&r).map(super::srv_members::icon_ffi);
    AdminRoleFfi { icon, secondary_hex: cl_sync::role_gradient::secondary_hex_packed(r.color, r.secondary_color), color_hex: sa::role_color_hex(r.color), role_id: r.role_id, name: r.name, position: r.position, permissions: r.permissions.to_string(), mentionable: r.mentionable, hoisted: r.hoisted, is_everyone: r.is_everyone }
}

fn ov_in(o: OverrideFfi) -> sa::Override {
    sa::Override { target_kind: o.target_kind, target_id: o.target_id, allow: o.allow, deny: o.deny }
}

fn preset_id(p: sa::Preset) -> &'static str {
    match p { sa::Preset::Public => "public", sa::Preset::Private => "private", sa::Preset::ReadOnly => "readonly", sa::Preset::Staff => "staff" }
}

fn preset_of(id: &str) -> Option<sa::Preset> {
    Some(match id { "public" => sa::Preset::Public, "private" => sa::Preset::Private, "readonly" => sa::Preset::ReadOnly, "staff" => sa::Preset::Staff, _ => return None })
}

fn rows_ffi(rows: Vec<sa::ChannelPermRow>) -> Vec<PermRowFfi> {
    rows.into_iter().map(|r| PermRowFfi { key: r.key.into(), label: r.label.into(), description: r.description, bit: r.bit, danger: false }).collect()
}

macro_rules! runv {
    ($self:ident, $e:ident => $body:expr) => {{
        let $e = $self.engine.clone();
        $self.rt.spawn(async move { $body }).await.map_err(join)??
    }};
}

macro_rules! run {
    ($self:ident, $e:ident => $body:expr) => {{
        let $e = $self.engine.clone();
        Ok($self.rt.spawn(async move { $body }).await.map_err(join)??)
    }};
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    // ── server-level permissions ─────────────────────────────────────────────────────
    /// Your cached server-level bits (0 = not loaded; owners are every bit).
    pub fn server_permissions(&self, server_id: String) -> u64 {
        self.engine.server_perms(&server_id)
    }

    pub async fn refresh_server_permissions(&self, server_id: String) -> Result<u64, ClError> {
        run!(self, e => e.refresh_server_perms(&server_id).await)
    }

    pub fn server_settings_access(&self, server_id: String) -> SettingsAccessFfi {
        let a = self.engine.server_settings_access(&server_id);
        SettingsAccessFfi { is_owner: a.is_owner, overview: a.overview, storage: a.storage, roles: a.roles, members: a.members, invites: a.invites, bans: a.bans, audit: a.audit, emojis: a.emojis, can_open: a.can_open, can_create_invite: a.can_create_invite, can_manage_channels: a.can_manage_channels }
    }

    /// The cached members of a server with their role ids (refresh with `refresh_roster`).
    pub fn roster_members(&self, server_id: String) -> Vec<RosterMemberFfi> {
        let Some(r) = self.engine.roster_cached(&server_id) else { return Vec::new() };
        let mut v: Vec<RosterMemberFfi> = r.members.into_iter().map(|m| RosterMemberFfi { user_id: m.user_id, username: m.username, nickname: m.nickname.filter(|n| !n.trim().is_empty()), role_ids: m.role_ids }).collect();
        v.sort_by_key(|m| m.nickname.clone().unwrap_or_else(|| m.username.clone()).to_lowercase());
        v
    }

    // ── overview ─
    pub fn server_overview(&self, server_id: String) -> Option<ServerOverviewFfi> {
        let s = self.engine.servers()?.into_iter().find(|s| s.server_id == server_id)?;
        Some(ServerOverviewFfi {
            name: s.name,
            description: s.description.unwrap_or_default(),
            owner_user_id: s.owner_user_id,
            default_notification_level: if s.default_notification_level.as_deref() == Some("mentions") { "mentions".into() } else { "all".into() },
            system_channel_id: s.system_channel_id,
        })
    }
    /// Only the fields given are sent. `description` empty clears; `system_channel_id` empty = off.
    pub async fn update_server(&self, server_id: String, name: Option<String>, description: Option<String>, default_notification_level: Option<String>, system_channel_id: Option<String>) -> Result<(), ClError> {
        run!(self, e => e.update_server(&server_id, name.as_deref(), description.as_deref(), default_notification_level.as_deref(), system_channel_id.as_deref()).await)
    }

    /// `kind` = `icon` | `banner`; `mime` = image/webp | image/jpeg | image/png (already cropped).
    pub async fn set_server_image(&self, server_id: String, kind: String, bytes: Vec<u8>, mime: String) -> Result<(), ClError> {
        run!(self, e => e.set_server_image(&server_id, &kind, bytes, &mime).await)
    }

    pub async fn clear_server_image(&self, server_id: String, kind: String) -> Result<(), ClError> {
        run!(self, e => e.clear_server_image(&server_id, &kind).await)
    }

    // ── roles ─────────────────────────────────────────────────────────────────────────
    pub fn admin_roles(&self, server_id: String) -> Vec<AdminRoleFfi> {
        self.engine.admin_roles(&server_id).into_iter().map(role_ffi).collect()
    }

    pub async fn refresh_admin_roles(&self, server_id: String) -> Result<Vec<AdminRoleFfi>, ClError> {
        let r: Vec<sa::AdminRole> = runv!(self, e => e.refresh_admin_roles(&server_id).await);
        Ok(r.into_iter().map(role_ffi).collect())
    }

    /// A role's icon image, decrypted (fetched through the server-emoji route and cached on first use). None = no image
    /// icon, or it cannot be loaded right now.
    pub async fn role_icon_image(&self, server_id: String, role_id: String) -> Option<super::ImageBytesFfi> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.role_icon_image(&server_id, &role_id, true).await }).await.ok().flatten()
            .map(|(bytes, mime)| super::ImageBytesFfi { bytes, mime })
    }

    /// Set the role's icon to one standard emoji (replaces an image icon). Needs MANAGE_ROLES and a role below your highest.
    /// A failure carries our own wording, never the server's text.
    pub async fn set_role_icon_emoji(&self, server_id: String, role_id: String, emoji: String) -> Result<(), ClError> {
        run!(self, e => e.set_role_icon_emoji(&server_id, &role_id, &emoji).await)
    }

    /// Set the role's icon to a picked / positioned image (PNG, JPEG, WebP or GIF, <= 5 MB; the server crops it to a 128 px square).
    pub async fn set_role_icon_image(&self, server_id: String, role_id: String, bytes: Vec<u8>, mime: String) -> Result<(), ClError> {
        run!(self, e => e.set_role_icon_image(&server_id, &role_id, &bytes, &mime).await)
    }

    /// Remove the role's icon, whichever kind it is.
    pub async fn clear_role_icon(&self, server_id: String, role_id: String) -> Result<(), ClError> {
        run!(self, e => e.clear_role_icon(&server_id, &role_id).await)
    }

    pub async fn create_role(&self, server_id: String, name: String) -> Result<AdminRoleFfi, ClError> {
        let r: sa::AdminRole = runv!(self, e => e.create_role(&server_id, &name).await);
        Ok(role_ffi(r))
    }

    /// Any field `None` is untouched. `color_hex`: `""` = no colour.
    pub async fn update_role(&self, server_id: String, role_id: String, name: Option<String>, color_hex: Option<String>, permissions: Option<u64>, mentionable: Option<bool>, hoisted: Option<bool>) -> Result<(), ClError> {
        let color = match color_hex.as_deref() {
            None => None,
            Some("") => Some(-1),
            Some(h) => Some(sa::role_color_from_hex(h).ok_or_else(|| ClError::Failed { message: "Pick a colour like #25e0c8".into() })?),
        };
        run!(self, e => e.update_role(&server_id, &role_id, name.as_deref(), color, permissions, mentionable, hoisted, None).await)
    }

    pub async fn delete_role(&self, server_id: String, role_id: String) -> Result<(), ClError> {
        run!(self, e => e.delete_role(&server_id, &role_id).await)
    }

    /// Move a role to `to_index` in the hierarchy list (highest first, @everyone excluded).
    pub async fn move_role(&self, server_id: String, role_id: String, to_index: u32) -> Result<(), ClError> {
        run!(self, e => e.move_role(&server_id, &role_id, to_index as usize).await)
    }

    pub async fn assign_role(&self, server_id: String, user_id: String, role_id: String, assign: bool) -> Result<(), ClError> {
        run!(self, e => e.assign_role(&server_id, &user_id, &role_id, assign).await)
    }

    // ── channels / categories ────────────────────────────────────────────────────────
    /// Returns the new channel id. Mint the key with `finish_channel_create` after overrides.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_channel(&self, server_id: String, name: String, kind: String, category_id: Option<String>, topic: Option<String>, member_limit: Option<u32>, max_calls: Option<u32>, end_call_when_starter_leaves: bool) -> Result<String, ClError> {
        run!(self, e => e.create_channel(&server_id, &name, &kind, category_id.as_deref(), topic.as_deref(), member_limit, max_calls, end_call_when_starter_leaves).await)
    }

    /// Mint + hand out the new channel's first key to its final audience.
    pub async fn finish_channel_create(&self, server_id: String, channel_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.mint_channel_key(&server_id, &channel_id).await }).await.map_err(join)?;
        Ok(())
    }

    /// `topic` empty clears; `category_id` `Some("")` moves it out of its category.
    #[allow(clippy::too_many_arguments)]
    pub async fn update_channel(&self, server_id: String, channel_id: String, name: Option<String>, topic: Option<String>, category_id: Option<String>) -> Result<(), ClError> {
        run!(self, e => e.update_channel(&server_id, &channel_id, name.as_deref(), topic.as_deref(), category_id.as_deref(), None, None, None).await)
    }

    pub async fn update_calls_channel(&self, server_id: String, channel_id: String, name: Option<String>, category_id: Option<String>, member_limit: u32, max_calls: u32, end_call_when_starter_leaves: bool) -> Result<(), ClError> {
        let (ml, mc) = (Some((member_limit > 0).then_some(member_limit)), Some((max_calls > 0).then_some(max_calls)));
        run!(self, e => e.update_channel(&server_id, &channel_id, name.as_deref(), None, category_id.as_deref(), ml, mc, Some(end_call_when_starter_leaves)).await)
    }

    pub async fn delete_channel(&self, server_id: String, channel_id: String) -> Result<(), ClError> {
        run!(self, e => e.delete_channel(&server_id, &channel_id).await)
    }

    pub async fn reorder_channels(&self, server_id: String, items: Vec<ChannelOrderItemFfi>) -> Result<(), ClError> {
        let items: Vec<(String, Option<String>)> = items.into_iter().map(|i| (i.channel_id, i.category_id)).collect();
        run!(self, e => e.reorder_channels(&server_id, &items).await)
    }

    pub async fn create_category(&self, server_id: String, name: String, kind: String) -> Result<String, ClError> {
        run!(self, e => e.create_category(&server_id, &name, &kind).await)
    }

    pub async fn rename_category(&self, server_id: String, category_id: String, name: String) -> Result<(), ClError> {
        run!(self, e => e.rename_category(&server_id, &category_id, &name).await)
    }

    pub async fn delete_category(&self, server_id: String, category_id: String) -> Result<(), ClError> {
        run!(self, e => e.delete_category(&server_id, &category_id).await)
    }

    pub async fn reorder_categories(&self, server_id: String, category_ids: Vec<String>) -> Result<(), ClError> {
        run!(self, e => e.reorder_categories(&server_id, &category_ids).await)
    }

    // ── overrides ─────────────────────────────────────────────────────────────────────
    /// `scope` = `channel` | `category`.
    pub async fn list_overrides(&self, server_id: String, scope: String, id: String) -> Result<Vec<OverrideFfi>, ClError> {
        let v: Vec<sa::Override> = runv!(self, e => e.list_overrides(&server_id, &scope, &id).await);
        Ok(v.into_iter().map(|o| OverrideFfi { target_kind: o.target_kind, target_id: o.target_id, allow: o.allow, deny: o.deny }).collect())
    }

    /// Returns the failure messages (empty = everything saved).
    pub async fn save_overrides(&self, server_id: String, scope: String, id: String, baseline: Vec<OverrideFfi>, draft: Vec<OverrideFfi>) -> Result<Vec<String>, ClError> {
        let (b, d): (Vec<_>, Vec<_>) = (baseline.into_iter().map(ov_in).collect(), draft.into_iter().map(ov_in).collect());
        run!(self, e => e.save_overrides(&server_id, &scope, &id, &b, &d).await)
    }

    /// `None` = every member can see it; else the user ids that can.
    pub async fn channel_viewers(&self, server_id: String, channel_id: String) -> Result<Option<Vec<String>>, ClError> {
        run!(self, e => e.channel_viewers(&server_id, &channel_id).await)
    }

    /// What a member / role resolves to in a channel or category, and why, per editor row.
    pub async fn preview_permissions(&self, server_id: String, scope: String, id: String, subject_kind: String, subject_id: String) -> Result<Vec<PreviewRowFfi>, ClError> {
        let (_, rows): (u64, Vec<(u64, String, bool)>) = runv!(self, e => e.preview_permissions(&server_id, &scope, &id, &subject_kind, &subject_id).await);
        Ok(rows.into_iter().map(|(bit, why, allowed)| PreviewRowFfi { bit, why, allowed }).collect())
    }
}

// ── pure helpers (sync, shared by both apps) ─────────────────────────────────────────

/// The role editor's four groups with every bit's desktop label + description.
#[uniffi::export]
pub fn permission_groups() -> Vec<PermGroupFfi> {
    sa::GROUPS.iter().map(|g| PermGroupFfi {
        title: g.title.into(),
        rows: g.perms.iter().map(|p| PermRowFfi { key: p.key.into(), label: p.label.into(), description: p.description.into(), bit: p.bit, danger: p.danger }).collect(),
    }).collect()
}

/// The override editor's sections for `kind` (`text` | `huddle`).
#[uniffi::export]
pub fn channel_permission_sections(kind: String) -> Vec<PermGroupFfi> {
    sa::channel_permission_sections(sa::ChannelKind::parse(&kind)).into_iter().map(|(t, rows)| PermGroupFfi { title: t.into(), rows: rows_ffi(rows) }).collect()
}

#[uniffi::export]
pub fn chip_state(role_bits: u64, everyone_bits: u64, bit: u64, is_everyone_role: bool) -> ChipStateFfi {
    let s = sa::chip_state(role_bits, everyone_bits, bit, is_everyone_role);
    ChipStateFfi { own: s.own, via_everyone: s.via_everyone, effective: s.effective }
}

#[uniffi::export]
pub fn toggle_permission_bit(bits: u64, bit: u64) -> u64 {
    sa::toggle_bit(bits, bit)
}

#[uniffi::export]
pub fn parse_permission_bits(s: String) -> u64 {
    sa::parse_bits(&s)
}

/// The "Who can access" preset for a draft (`custom` when it matches none).
#[uniffi::export]
pub fn detect_access_preset(draft: Vec<OverrideFfi>, kind: String, everyone_role_id: String, roles: Vec<AdminRoleFfi>) -> PresetFfi {
    let k = sa::ChannelKind::parse(&kind);
    let rows: Vec<sa::Override> = draft.into_iter().map(ov_in).collect();
    let admin: Vec<sa::AdminRole> = roles.into_iter().map(|r| sa::AdminRole { role_id: r.role_id, permissions: sa::parse_bits(&r.permissions), position: r.position, is_everyone: r.is_everyone, ..Default::default() }).collect();
    let (p, role_ids, member_ids) = sa::detect_preset(&sa::draft_from_rows(&rows), k, &everyone_role_id, &sa::staff_role_ids(&admin), sa::channel_permission_mask(k));
    PresetFfi { id: p.map(preset_id).unwrap_or("custom").into(), role_ids, member_ids }
}

/// The overrides a preset writes. `staff` ignores `role_ids` (it names every staff role).
#[uniffi::export]
pub fn build_access_preset(preset: String, kind: String, everyone_role_id: String, role_ids: Vec<String>, member_ids: Vec<String>, roles: Vec<AdminRoleFfi>) -> Vec<OverrideFfi> {
    let Some(p) = preset_of(&preset) else { return vec![] };
    let k = sa::ChannelKind::parse(&kind);
    let ids = if p == sa::Preset::Staff {
        let admin: Vec<sa::AdminRole> = roles.into_iter().map(|r| sa::AdminRole { role_id: r.role_id, permissions: sa::parse_bits(&r.permissions), position: r.position, is_everyone: r.is_everyone, ..Default::default() }).collect();
        sa::staff_role_ids(&admin)
    } else { role_ids };
    sa::build_preset(p, k, &everyone_role_id, &ids, &member_ids, false).into_iter().map(|(key, (allow, deny))| {
        let (kind, id) = key.split_once(':').unwrap_or(("role", &key));
        OverrideFfi { target_kind: kind.into(), target_id: id.into(), allow, deny }
    }).collect()
}

#[uniffi::export]
pub fn plain_name(s: String) -> String {
    sa::to_plain_name(&s)
}

// ── role inheritance (dividers-roles lane; cl_sync::role_inheritance) ──────────────────────

/// One permission in the role editor: its effective state for a member holding the role (plus
/// the previewed roles) and where it comes from.
#[derive(uniffi::Record)]
pub struct RolePermLineFfi {
    pub bit: u64,
    /// This role's own bit (the toggle).
    pub own: bool,
    pub effective: bool,
    /// `own` | `admin` | `everyone` | `role` | `off`
    pub source: String,
    /// The role behind `admin` / `role`.
    pub source_name: Option<String>,
    /// Other grants of the same bit ("@everyone", "@Helper").
    pub also: Vec<String>,
}

#[derive(uniffi::Record)]
pub struct RoleSummaryFfi {
    /// Roles above, nearest first.
    pub above: Vec<String>,
    /// Roles below, nearest first.
    pub below: Vec<String>,
    pub from_everyone: u32,
    pub own: u32,
    pub own_redundant: u32,
    pub admin: bool,
    pub headline: String,
    pub detail: String,
}

fn editor_bits() -> Vec<u64> { sa::GROUPS.iter().flat_map(|g| g.perms.iter().map(|p| p.bit)).collect() }

#[uniffi::export]
impl ClEngine {
    /// Every editor permission for `role_id` with `draft_bits` (unsaved edits), combined with
    /// `preview` (other role ids a member might also hold). Same rule as the server's resolver.
    pub fn role_permission_lines(&self, server_id: String, role_id: String, draft_bits: u64, preview: Vec<String>) -> Vec<RolePermLineFfi> {
        let roles = self.engine.admin_roles(&server_id);
        cl_sync::role_inheritance::role_permission_lines(&roles, &role_id, draft_bits, &preview, &editor_bits()).into_iter().map(|l| {
            use cl_sync::role_inheritance::Source;
            let (source, source_name) = match l.source {
                Source::Own => ("own", None), Source::Admin(n) => ("admin", Some(n)), Source::Everyone => ("everyone", None),
                Source::Role(n) => ("role", Some(n)), Source::Off => ("off", None),
            };
            RolePermLineFfi { bit: l.bit, own: l.own, effective: l.effective, source: source.into(), source_name, also: l.also }
        }).collect()
    }

    /// The role's place in the ladder + what it builds on.
    pub fn role_summary(&self, server_id: String, role_id: String, draft_bits: u64) -> Option<RoleSummaryFfi> {
        let roles = self.engine.admin_roles(&server_id);
        cl_sync::role_inheritance::role_summary(&roles, &role_id, draft_bits, &editor_bits()).map(|s| RoleSummaryFfi {
            above: s.above, below: s.below, from_everyone: s.from_everyone, own: s.own, own_redundant: s.own_redundant, admin: s.admin, headline: s.headline, detail: s.detail,
        })
    }
}
