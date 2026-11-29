//! FFI for server lifecycle (docs/handoff/srv-lifecycle.md): create / leave / delete / transfer,
//! the rail layout, icons and banners, your nickname, invites with limits, storage status.
//! A separate file so it merges cleanly with the other server lanes.
use super::{join, ClEngine, ClError};

/// One slot of the rail: a server, or a folder of at least two.
#[derive(uniffi::Record)]
pub struct RailItemFfi {
    /// `server` | `folder`
    pub kind: String,
    /// The server id, or the folder id.
    pub id: String,
    /// `srv:<id>` / `fld:<id>` — what the move calls take.
    pub key: String,
    /// Folder only.
    pub name: String,
    /// Folder only: `lume` | `glow` | `flash` | `ok` | `slate`.
    pub color: Option<String>,
    /// Folder only.
    pub server_ids: Vec<String>,
    /// Folder only: summed alert badge, else one quiet dot (0 = none).
    pub badge_count: u32,
    pub badge_quiet: bool,
}

#[derive(uniffi::Record)]
pub struct InviteLinkFfi {
    pub code: String,
    pub url: String,
    pub expires_at: Option<String>,
    pub max_uses: Option<i64>,
    pub uses: i64,
}

#[derive(uniffi::Record)]
pub struct StorageBannerFfi {
    pub notice_id: String,
    /// `calm` | `amber` | `red` | `neutral` | `ok`
    pub tone: String,
    pub lead: String,
    pub text: String,
    /// `keep_pro` | `resubscribe` | `transfer` | `learn_more`
    pub actions: Vec<String>,
    pub dismissible: bool,
    pub no_pro_members: bool,
}

#[derive(uniffi::Record)]
pub struct ServerRetentionFfi {
    pub message: String,
    pub attachment: String,
    /// This server has its own windows (else the defaults for servers apply).
    pub custom: bool,
}

#[derive(uniffi::Record)]
pub struct ServerUsageFfi {
    pub messages: u32,
    pub bytes: u64,
}

#[derive(uniffi::Record)]
pub struct MemberPickFfi {
    pub user_id: String,
    pub label: String,
}

fn invite_ffi(i: cl_sync::server_life::InviteLink) -> InviteLinkFfi {
    InviteLinkFfi { code: i.code, url: i.url, expires_at: i.expires_at, max_uses: i.max_uses, uses: i.uses }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    // ── create / leave / delete / transfer ──
    /// Desktop "Create a Server": returns the new server's id (its #general is keyed already).
    pub async fn create_server(&self, name: String) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.create_server(&name).await }).await.map_err(join)??)
    }
    pub fn is_server_owner(&self, server_id: String) -> bool { self.engine.is_server_owner(&server_id) }
    pub async fn leave_server(&self, server_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.leave_server(&server_id).await }).await.map_err(join)??)
    }
    /// Owner only; `password` is the step-up (never stored).
    pub async fn delete_server_owned(&self, server_id: String, password: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.delete_server_owned(&server_id, &password).await }).await.map_err(join)??)
    }
    pub async fn transfer_server_owner(&self, server_id: String, new_owner_user_id: String, password: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.transfer_server_owner(&server_id, &new_owner_user_id, &password).await }).await.map_err(join)??)
    }
    /// Members you could hand the server to (cached roster; call `refresh_roster` first).
    pub fn transfer_candidates(&self, server_id: String) -> Vec<MemberPickFfi> {
        self.engine.transfer_candidates(&server_id).into_iter().map(|(user_id, label)| MemberPickFfi { user_id, label }).collect()
    }
    /// SRV-052: the members the storage status marks as Pro (the transfer picker's "Pro" chip / filter).
    pub fn pro_member_ids(&self, server_id: String) -> Vec<String> { self.engine.pro_member_ids(&server_id) }
    /// What the name field keeps as you type.
    pub fn filter_server_name(&self, raw: String) -> String { cl_sync::server_life::filter_server_name(&raw) }

    // ── the rail ──
    pub fn rail_layout(&self) -> Vec<RailItemFfi> {
        use cl_sync::rail::RailItem;
        let e = &self.engine;
        e.rail_layout().items.into_iter().map(|it| match it {
            RailItem::Server(id) => RailItemFfi { kind: "server".into(), key: cl_sync::rail::server_key(&id), id, name: String::new(), color: None, server_ids: vec![], badge_count: 0, badge_quiet: false },
            RailItem::Folder(f) => {
                let badges: Vec<(u32, bool)> = f.server_ids.iter().map(|s| e.server_badge(s).unwrap_or((0, false))).collect();
                let (badge_count, badge_quiet) = cl_sync::rail::aggregate_folder_badge(&badges).unwrap_or((0, false));
                RailItemFfi { kind: "folder".into(), key: cl_sync::rail::folder_key(&f.id), id: f.id, name: f.name, color: f.color, server_ids: f.server_ids, badge_count, badge_quiet }
            }
        }).collect()
    }
    pub fn rail_move_by(&self, key: String, delta: i32) -> Result<(), ClError> { Ok(self.engine.rail_move_by(&key, delta)?) }
    pub fn rail_group(&self, target_server_id: String, dragged_server_id: String) -> Result<(), ClError> { Ok(self.engine.rail_group(&target_server_id, &dragged_server_id)?) }
    pub fn rail_add_to_folder(&self, folder_id: String, server_id: String) -> Result<(), ClError> { Ok(self.engine.rail_add_to_folder(&folder_id, &server_id)?) }
    pub fn rail_remove_from_folder(&self, server_id: String) -> Result<(), ClError> { Ok(self.engine.rail_remove_from_folder(&server_id)?) }
    pub fn rail_move_in_folder(&self, folder_id: String, server_id: String, delta: i32) -> Result<(), ClError> { Ok(self.engine.rail_move_in_folder(&folder_id, &server_id, delta)?) }
    /// A finished drag on the rail: desktop `resolveRailDrop` + `applyRailDrop` (keys `srv:` /
    /// `fld:` / `fsrv:` / `fpop:`; `merge` = the merge dwell completed). True when something changed.
    pub fn rail_apply_drop(&self, active_key: String, over_key: Option<String>, after: bool, merge: bool) -> Result<bool, ClError> {
        Ok(self.engine.rail_apply_drop(&active_key, over_key.as_deref(), after, merge)?)
    }
    pub fn rail_ungroup(&self, folder_id: String) -> Result<(), ClError> { Ok(self.engine.rail_ungroup(&folder_id)?) }
    pub fn rail_rename_folder(&self, folder_id: String, name: String) -> Result<(), ClError> { Ok(self.engine.rail_rename_folder(&folder_id, &name)?) }
    pub fn rail_set_folder_color(&self, folder_id: String, color: Option<String>) -> Result<(), ClError> { Ok(self.engine.rail_set_folder_color(&folder_id, color.as_deref())?) }
    pub fn mark_folder_read(&self, folder_id: String) { let _g = self.rt.enter(); self.engine.mark_folder_read(&folder_id) }
    /// Channel context menu "Mark as Read".
    /// Spawns the read-cursor POST: enter the runtime first (a call from the UI thread has none — it
    /// panicked "no reactor running" from the channel menu's Mark as Read; subcategories lane).
    pub fn mark_channel_read(&self, channel_id: String) { let _g = self.rt.enter(); self.engine.mark_channel_read(&channel_id) }

    // ── icons ──
    /// The server's icon (or banner), decrypted; `None` = none / not loadable. Cached on disk.
    pub async fn server_image(&self, server_id: String, banner: bool) -> Option<Vec<u8>> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.server_image(&server_id, banner, true).await }).await.ok().flatten()
    }

    /// An encrypted image by its reference (an invite preview's icon).
    pub async fn inline_image(&self, attachment_id: String, key_b64: String, nonce_b64: String) -> Option<Vec<u8>> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.image_with_key(&attachment_id, &key_b64, &nonce_b64, true).await }).await.ok().flatten()
    }

    // ── your nickname + Server Options storage ──
    pub async fn my_nickname(&self, server_id: String) -> Result<Option<String>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.my_nickname(&server_id).await }).await.map_err(join)??)
    }
    pub async fn set_my_nickname(&self, server_id: String, nickname: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.set_my_nickname(&server_id, nickname.as_deref()).await }).await.map_err(join)??)
    }
    pub fn server_retention(&self, server_id: String) -> Option<ServerRetentionFfi> {
        self.engine.server_retention(&server_id).map(|(w, custom)| ServerRetentionFfi { message: w.message, attachment: w.attachment, custom })
    }
    /// `None` for both = back to the defaults.
    pub fn set_server_retention(&self, server_id: String, message: Option<String>, attachment: Option<String>) -> Result<(), ClError> {
        let w = match (message, attachment) { (Some(m), Some(a)) => Some(cl_sync::retention::ChatWindows { message: m, attachment: a }), _ => None };
        Ok(self.engine.set_server_retention(&server_id, w.as_ref())?)
    }
    pub fn server_retention_preview(&self, server_id: String, message: String, attachment: String) -> u32 {
        self.engine.server_retention_preview(&server_id, &cl_sync::retention::ChatWindows { message, attachment })
    }
    pub fn sweep_server(&self, server_id: String) -> u32 { self.engine.sweep_server(&server_id) }
    pub fn server_local_usage(&self, server_id: String) -> ServerUsageFfi {
        let (messages, bytes) = self.engine.server_local_usage(&server_id);
        ServerUsageFfi { messages, bytes }
    }
    pub fn format_bytes(&self, bytes: u64) -> String { cl_sync::server_life::format_bytes(bytes) }

    // ── invites ──
    pub async fn reusable_invite(&self, server_id: String) -> Result<Option<InviteLinkFfi>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.reusable_invite(&server_id).await }).await.map_err(join)??.map(invite_ffi))
    }
    /// `None` = never expires / unlimited uses.
    pub async fn create_invite_with(&self, server_id: String, expires_in_seconds: Option<i64>, max_uses: Option<i64>) -> Result<InviteLinkFfi, ClError> {
        let e = self.engine.clone();
        Ok(invite_ffi(self.rt.spawn(async move { e.create_invite_with(&server_id, expires_in_seconds, max_uses).await }).await.map_err(join)??))
    }
    pub async fn revoke_invite_code(&self, server_id: String, code: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.revoke_invite_code(&server_id, &code).await }).await.map_err(join)??)
    }
    /// DM the link to a friend (E2EE send); returns the DM's conversation id.
    pub async fn send_invite_to_friend(&self, friend_user_id: String, url: String) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.send_invite_to_friend(&friend_user_id, &url).await }).await.map_err(join)??)
    }

    // ── storage status ──
    pub async fn refresh_storage_status(&self, server_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.refresh_storage_status(&server_id).await }).await.map_err(join)??;
        Ok(())
    }
    pub fn storage_banner(&self, server_id: String) -> Option<StorageBannerFfi> {
        self.engine.storage_banner_for(&server_id).map(|b| StorageBannerFfi { notice_id: b.notice_id, tone: b.tone, lead: b.lead, text: b.text, actions: b.actions, dismissible: b.dismissible, no_pro_members: b.no_pro_members })
    }
    pub fn dismiss_storage_notice(&self, notice_id: String) -> Result<(), ClError> { Ok(self.engine.dismiss_storage_notice(&notice_id)?) }
}

/// The invite code in `cipherline://invite/CODE` or `https://cipherline.chat/invite/CODE` (a deep link).
#[uniffi::export]
pub fn deep_link_invite_code(url: String) -> Option<String> {
    cl_sync::server_life::deep_link_invite_code(&url)
}
