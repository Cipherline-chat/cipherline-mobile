//! FFI for the srv-extras lane (docs/handoff/srv-extras.md): the Storage tab, permission-override
//! clipboard, Discord template import, channel-key lifecycle. Own file so it merges cleanly.
use super::{join, ClEngine, ClError};
use cl_sync::server_storage as ss;

#[derive(uniffi::Record)]
pub struct StorageTierFfi { pub label: String, pub quota: String, pub current: bool, pub unlocked: bool }

#[derive(uniffi::Record)]
pub struct StorageChannelFfi {
    pub channel_id: String,
    pub name: String,
    pub saves_label: String,
    pub total: String,
    pub pct: u32,
    pub messages: String,
    pub text_saves: String,
    pub attachments: String,
    pub files: String,
}

#[derive(uniffi::Record)]
pub struct StorageGraceFfi {
    pub state: String,
    /// `calm` | `amber` | `red` | `neutral` | `ok`
    pub tone: String,
    pub headline: String,
    pub until: String,
    pub lead: String,
    pub text: String,
    pub usage_line: String,
    pub fit_pct: u32,
    /// `keep_pro` | `resubscribe` | `transfer` | `learn_more`
    pub actions: Vec<String>,
    pub no_pro_members: bool,
    pub can_free_space: bool,
}

#[derive(uniffi::Record)]
pub struct StorageDetailFfi {
    pub used: String,
    pub limit: String,
    pub pct: u32,
    /// `lume` | `amber` | `red`
    pub fill: String,
    pub tier_label: String,
    pub flat_plan: bool,
    pub tier_note: String,
    pub member_count: u64,
    pub tiers: Vec<StorageTierFfi>,
    pub has_split: bool,
    pub saves: String,
    pub emojis: String,
    pub warning: String,
    pub channels: Vec<StorageChannelFfi>,
    pub empty: bool,
    pub grace: Option<StorageGraceFfi>,
}

fn detail_ffi(d: ss::StorageDetail) -> StorageDetailFfi {
    StorageDetailFfi {
        used: d.used, limit: d.limit, pct: d.pct, fill: d.fill, tier_label: d.tier_label, flat_plan: d.flat_plan, tier_note: d.tier_note, member_count: d.member_count,
        tiers: d.tiers.into_iter().map(|t| StorageTierFfi { label: t.label, quota: t.quota, current: t.current, unlocked: t.unlocked }).collect(),
        has_split: d.has_split, saves: d.saves, emojis: d.emojis, warning: d.warning, empty: d.empty,
        channels: d.channels.into_iter().map(|c| StorageChannelFfi { channel_id: c.channel_id, name: c.name, saves_label: c.saves_label, total: c.total, pct: c.pct, messages: c.messages, text_saves: c.text_saves, attachments: c.attachments, files: c.files }).collect(),
        grace: d.grace.map(|g| StorageGraceFfi { state: g.state, tone: g.tone, headline: g.headline, until: g.until, lead: g.lead, text: g.text, usage_line: g.usage_line, fit_pct: g.fit_pct, actions: g.actions, no_pro_members: g.no_pro_members, can_free_space: g.can_free_space }),
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Server Settings → Storage (meter, tier ladder, split, per-channel rows, grace card).
    pub async fn server_storage_detail(&self, server_id: String) -> Result<StorageDetailFfi, ClError> {
        let e = self.engine.clone();
        Ok(detail_ffi(self.rt.spawn(async move { e.server_storage_detail(&server_id).await }).await.map_err(join)??))
    }
}

// ── override editor bulk ops (cl_sync::override_edit) ─────────────────────────────────

use super::OverrideFfi;
use cl_sync::{override_edit as oe, server_admin as sa};

fn ov_to(o: OverrideFfi) -> sa::Override { sa::Override { target_kind: o.target_kind, target_id: o.target_id, allow: o.allow, deny: o.deny } }
fn ov_from(o: sa::Override) -> OverrideFfi { OverrideFfi { target_kind: o.target_kind, target_id: o.target_id, allow: o.allow, deny: o.deny } }
fn ovs_in(v: Vec<OverrideFfi>) -> Vec<sa::Override> { v.into_iter().map(ov_to).collect() }
fn ovs_out(v: Vec<sa::Override>) -> Vec<OverrideFfi> { v.into_iter().map(ov_from).collect() }

/// Every bit the override editor shows for a channel kind (`text` | `huddle`).
#[uniffi::export]
pub fn override_mask(kind: String) -> u64 { sa::channel_permission_mask(sa::ChannelKind::parse(&kind)) }

/// Set every bit of `mask` on one target: `tri` -1 deny, 0 inherit, 1 allow.
#[uniffi::export]
pub fn override_set_mask(draft: Vec<OverrideFfi>, target_kind: String, target_id: String, mask: u64, tri: i32) -> Vec<OverrideFfi> {
    ovs_out(oe::set_mask(&ovs_in(draft), &target_kind, &target_id, mask, tri))
}

/// Paste a copied target's bits onto one target (only `mask` bits change).
#[uniffi::export]
pub fn override_paste_target(draft: Vec<OverrideFfi>, target_kind: String, target_id: String, from_allow: u64, from_deny: u64, mask: u64) -> Vec<OverrideFfi> {
    ovs_out(oe::overlay_target(&ovs_in(draft), &target_kind, &target_id, from_allow, from_deny, mask))
}

/// Paste a whole copied override set over this one ("Paste all", "Copy from…").
#[uniffi::export]
pub fn override_replace_all(draft: Vec<OverrideFfi>, from: Vec<OverrideFfi>, mask: u64) -> Vec<OverrideFfi> {
    ovs_out(oe::replace_all(&ovs_in(draft), &ovs_in(from), mask))
}

#[uniffi::export]
pub fn override_count(draft: Vec<OverrideFfi>, mask: u64) -> u32 { oe::count_targets(&ovs_in(draft), mask) }

// ── Discord template import (cl_sync::server_template) ────────────────────────────────

use cl_sync::server_template as st;

#[derive(uniffi::Record)]
pub struct TemplateChannelFfi { pub name: String, pub private: bool, pub system: bool, pub topic: String }
#[derive(uniffi::Record)]
pub struct TemplateGroupFfi { pub category: String, pub private: bool, pub channels: Vec<TemplateChannelFfi> }
#[derive(uniffi::Record)]
pub struct TemplateRoleFfi { pub name: String, pub color: String }
#[derive(uniffi::Record)]
pub struct TemplateSkippedFfi { pub item: String, pub reason: String }
#[derive(uniffi::Record)]
pub struct TemplatePreviewFfi {
    pub code: String,
    pub template_name: String,
    pub server_name: String,
    pub text: Vec<TemplateGroupFfi>,
    pub calls: Vec<TemplateGroupFfi>,
    pub roles: Vec<TemplateRoleFfi>,
    pub channel_count: u32,
    pub role_count: u32,
    pub warnings: Vec<String>,
    pub skipped: Vec<TemplateSkippedFfi>,
}

fn groups_ffi(g: Vec<st::PreviewGroup>) -> Vec<TemplateGroupFfi> {
    g.into_iter().map(|g| TemplateGroupFfi { category: g.category, private: g.private, channels: g.channels.into_iter().map(|c| TemplateChannelFfi { name: c.name, private: c.private, system: c.system, topic: c.topic }).collect() }).collect()
}

/// Instant feedback before a round trip (the API re-checks).
#[uniffi::export]
pub fn looks_like_template_link(input: String) -> bool { st::looks_like_template_link(&input) }

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Step 1: the API fetches + maps the template (this device never contacts Discord).
    pub async fn preview_discord_template(&self, link: String) -> Result<TemplatePreviewFfi, ClError> {
        let e = self.engine.clone();
        let p = self.rt.spawn(async move { e.preview_discord_template(&link).await }).await.map_err(join)??;
        Ok(TemplatePreviewFfi {
            code: p.code, template_name: p.template_name, server_name: p.server_name, text: groups_ffi(p.text), calls: groups_ffi(p.calls),
            roles: p.roles.into_iter().map(|r| TemplateRoleFfi { name: r.name, color: r.color }).collect(),
            channel_count: p.channel_count, role_count: p.role_count, warnings: p.warnings,
            skipped: p.skipped.into_iter().map(|(item, reason)| TemplateSkippedFfi { item, reason }).collect(),
        })
    }

    /// Step 2: build the server; returns its id. The remaining channel keys mint in the background.
    pub async fn import_discord_template(&self, code: String, name: String) -> Result<String, ClError> {
        let e = self.engine.clone();
        let sid = self.rt.spawn({ let e = e.clone(); async move { e.import_discord_template(&code, &name).await } }).await.map_err(join)??;
        let (e2, sid2) = (e, sid.clone());
        self.rt.spawn(async move { e2.mint_template_channel_keys(&sid2).await });
        Ok(sid)
    }
}

#[derive(uniffi::Record)]
pub struct ServerUsageFullFfi { pub messages: u32, pub message_bytes: u64, pub attachments: u32, pub attachment_bytes: u64 }

#[uniffi::export]
impl ClEngine {
    /// Server Options → Storage → Usage: cached messages + attachment files on this device.
    pub fn server_local_usage_full(&self, server_id: String) -> ServerUsageFullFfi {
        let (messages, message_bytes, attachments, attachment_bytes) = self.engine.server_local_usage_full(&server_id);
        ServerUsageFullFfi { messages, message_bytes, attachments, attachment_bytes }
    }
}
