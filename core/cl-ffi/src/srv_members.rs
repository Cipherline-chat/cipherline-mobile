//! FFI for audit lane B (members, moderation, bans, invites, emoji management, audit log).
//! Logic lives in `cl_sync::server_mod`; this file only maps types.
use cl_sync::server_mod as sm;

use super::{join, ClEngine, ClError};

#[derive(uniffi::Record)]
pub struct ServerAccessFfi {
    pub is_owner: bool,
    pub can_kick: bool,
    pub can_ban: bool,
    pub can_mute: bool,
    pub can_manage_roles: bool,
    pub can_manage_nicknames: bool,
    pub can_change_own_nickname: bool,
    pub can_create_invite: bool,
    pub tab_members: bool,
    pub tab_invites: bool,
    pub tab_bans: bool,
    pub tab_audit: bool,
    pub tab_emojis: bool,
}

/// A role's icon as the phones draw it: an emoji, or an image to load with `role_icon_image(server, role_id)`
/// (`image_id` = the attachment id, a stable cache key: it changes when the icon changes). Absent = no icon.
#[derive(uniffi::Record, Clone)]
pub struct RoleIconFfi {
    pub role_id: String,
    pub role_name: String,
    pub emoji: Option<String>,
    pub image_id: Option<String>,
    /// "<role name> role icon" (the VoiceOver / TalkBack label).
    pub label: String,
}

pub(crate) fn icon_ffi(i: cl_sync::role_icon::RoleIcon) -> RoleIconFfi {
    let label = i.label();
    match i {
        cl_sync::role_icon::RoleIcon::Emoji { emoji, role_name, role_id } => RoleIconFfi { role_id, role_name, emoji: Some(emoji), image_id: None, label },
        cl_sync::role_icon::RoleIcon::Image { attachment_id, role_name, role_id } => RoleIconFfi { role_id, role_name, emoji: None, image_id: Some(attachment_id), label },
    }
}

#[derive(uniffi::Record)]
pub struct SrvMemberFfi {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    pub nickname: Option<String>,
    pub display_name: String,
    pub role_ids: Vec<String>,
    /// Top coloured role, `#rrggbb`.
    pub color: Option<String>,
    /// `online` | `away` | `dnd` | `offline`
    pub status: String,
    pub on_mobile: bool,
    pub game: Option<String>,
    pub is_owner: bool,
    pub is_me: bool,
    pub muted_until: Option<String>,
    pub is_muted: bool,
    /// The icon of the highest role they hold that has one (one icon per member); never on @everyone.
    pub icon: Option<RoleIconFfi>,
    /// Gradient end `#rrggbb` of their colour role (names fade `color` → this, left to right); none = solid.
    #[uniffi(default = None)]
    pub secondary_color: Option<String>,
}

#[derive(uniffi::Record)]
pub struct SrvMemberGroupFfi {
    pub key: String,
    pub title: String,
    pub members: Vec<SrvMemberFfi>,
}

#[derive(uniffi::Record)]
pub struct SrvMemberListFfi {
    pub groups: Vec<SrvMemberGroupFfi>,
    /// A restricted channel's viewer set is not known yet.
    pub loading: bool,
    pub restricted: bool,
}

#[derive(uniffi::Record)]
pub struct SrvRoleFfi {
    pub role_id: String,
    pub name: String,
    pub color: Option<String>,
    pub position: i64,
    pub hoisted: bool,
    pub icon: Option<RoleIconFfi>,
    /// Gradient end `#rrggbb` (swatch dots draw `color` → this at 135°); none = solid.
    #[uniffi(default = None)]
    pub secondary_color: Option<String>,
}

#[derive(uniffi::Record)]
pub struct SrvInviteFfi {
    pub code: String,
    pub link: String,
    pub inviter: String,
    pub created_at: String,
    pub created_ago: String,
    pub expires_at: Option<String>,
    pub max_uses: Option<u32>,
    pub uses: u32,
    /// `active` | `expired` | `exhausted`
    pub state: String,
    pub summary: String,
}

#[derive(uniffi::Record)]
pub struct SrvInviteUseFfi {
    pub user: String,
    pub ago: String,
}

#[derive(uniffi::Record)]
pub struct SrvInviteFriendFfi {
    pub user_id: String,
    pub name: String,
    pub tag: String,
    /// "Recent chat" | "New friend" | ""
    pub sub: String,
    pub in_server: bool,
}

#[derive(uniffi::Record)]
pub struct SrvBanFfi {
    pub user_id: String,
    pub name: String,
    pub reason: Option<String>,
    pub banned_at: String,
}

#[derive(uniffi::Record)]
pub struct SrvAuditFfi {
    pub id: String,
    pub action: String,
    pub tone: String,
    pub created_at: String,
    pub actor: String,
    pub target: Option<String>,
}

#[derive(uniffi::Record)]
pub struct SrvEmojiQuotaFfi {
    pub used_bytes: u64,
    pub limit_bytes: u64,
    pub line: String,
    pub full: bool,
    pub full_message: String,
}

#[derive(uniffi::Record)]
pub struct MemberActionCopyFfi {
    pub title: String,
    pub subtitle: String,
    pub consequences: Vec<String>,
    pub hint: String,
    pub verb: String,
}

fn view(v: sm::MemberView, now: i64) -> SrvMemberFfi {
    SrvMemberFfi {
        display_name: v.display_name(), is_muted: sm::is_muted(v.row.muted_until.as_deref(), now),
        user_id: v.row.user_id, username: v.row.username, discriminator: v.row.discriminator, nickname: v.row.nickname, role_ids: v.row.role_ids,
        color: v.color, status: v.status, on_mobile: v.on_mobile, game: v.game, is_owner: v.is_owner, is_me: v.is_me, muted_until: v.row.muted_until, icon: v.icon.map(icon_ffi), secondary_color: v.secondary,
    }
}

fn inv(i: sm::InviteRow, now: i64) -> SrvInviteFfi {
    let state = sm::invite_state(&i, now);
    SrvInviteFfi {
        link: sm::invite_link(&i.code), inviter: sm::user_tag(i.inviter_username.as_deref(), i.inviter_discriminator), created_ago: sm::relative_time(&i.created_at, now),
        summary: if state == sm::InviteState::Active { sm::describe_invite(&i, now) } else { String::new() },
        state: state.as_str().into(), code: i.code, created_at: i.created_at, expires_at: i.expires_at, max_uses: i.max_uses, uses: i.uses,
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Cached access (UX gates only; the server enforces).
    pub fn srv_access(&self, server_id: String) -> ServerAccessFfi {
        let a = self.engine.server_access(&server_id);
        ServerAccessFfi { is_owner: a.is_owner, can_kick: a.can_kick(), can_ban: a.can_ban(), can_mute: a.can_mute(), can_manage_roles: a.can_manage_roles(),
            can_manage_nicknames: a.can_manage_nicknames(), can_change_own_nickname: a.can_change_own_nickname(), can_create_invite: a.can_create_invite(),
            tab_members: a.tab_members(), tab_invites: a.tab_invites(), tab_bans: a.tab_bans(), tab_audit: a.tab_audit(), tab_emojis: a.tab_emojis() }
    }

    pub async fn srv_access_refresh(&self, server_id: String) -> Result<ServerAccessFfi, ClError> {
        let e = self.engine.clone();
        let sid = server_id.clone();
        self.rt.spawn(async move { e.refresh_server_access(&sid).await }).await.map_err(join)??;
        Ok(self.srv_access(server_id))
    }

    /// Re-read member rows + roles (and the restricted channel's viewers when given).
    pub async fn srv_members_refresh(&self, server_id: String, channel_id: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        self.rt.spawn(async move {
            e.members_refresh(&server_id).await?;
            if let Some(cid) = channel_id {
                let restricted = e.server_layout(&server_id).and_then(|l| l.channels.into_iter().find(|c| c.channel_id == cid)).is_some_and(|c| c.view_scope == "restricted");
                if restricted { let _ = e.channel_viewers_refresh(&server_id, &cid).await; }
            }
            Ok::<(), cl_sync::SyncError>(())
        }).await.map_err(join)??;
        Ok(())
    }

    /// Grouped member list (online by hoisted role, Online, Offline); `query` filters by name.
    pub fn srv_member_list(&self, server_id: String, channel_id: Option<String>, query: String) -> SrvMemberListFfi {
        let now = cl_net::api::now_ms();
        let (g, loading, restricted) = self.engine.member_list(&server_id, channel_id.as_deref(), &query);
        SrvMemberListFfi { groups: g.into_iter().map(|g| SrvMemberGroupFfi { key: g.key, title: g.title, members: g.members.into_iter().map(|m| view(m, now)).collect() }).collect(), loading, restricted }
    }

    /// Flat member list (Members tab): name-sorted, filtered by username.
    pub fn srv_members_flat(&self, server_id: String, query: String) -> Vec<SrvMemberFfi> {
        let now = cl_net::api::now_ms();
        let mut v: Vec<sm::MemberView> = self.engine.member_views(&server_id).into_iter().filter(|m| sm::matches_search(&m.row, &query)).collect();
        v.sort_by_key(|m| m.display_name().to_lowercase());
        v.into_iter().map(|m| view(m, now)).collect()
    }

    pub fn srv_roles(&self, server_id: String) -> Vec<SrvRoleFfi> {
        self.engine.members_cached(&server_id).map(|c| c.roles).unwrap_or_default().into_iter().filter(|r| !r.is_everyone)
            .map(|r| SrvRoleFfi { secondary_color: cl_sync::role_gradient::secondary_hex(r.color.as_deref(), r.secondary_color.as_deref()), icon: cl_sync::role_icon::role_icon_of(&r).map(icon_ffi), role_id: r.role_id, name: r.name, color: r.color, position: r.position, hoisted: r.hoisted }).collect()
    }

    pub async fn srv_kick(&self, server_id: String, user_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.member_kick(&server_id, &user_id).await }).await.map_err(join)??)
    }
    pub async fn srv_ban(&self, server_id: String, user_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.member_ban(&server_id, &user_id).await }).await.map_err(join)??)
    }
    pub async fn srv_unban(&self, server_id: String, user_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.member_unban(&server_id, &user_id).await }).await.map_err(join)??)
    }
    /// Text timeout in minutes (1..=10080); 0 ends it.
    pub async fn srv_mute(&self, server_id: String, user_id: String, minutes: u32) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.member_mute(&server_id, &user_id, minutes).await }).await.map_err(join)??)
    }
    pub async fn srv_set_nickname(&self, server_id: String, user_id: String, nickname: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.member_set_nickname(&server_id, &user_id, &nickname).await }).await.map_err(join)??)
    }
    pub async fn srv_set_role(&self, server_id: String, user_id: String, role_id: String, assigned: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.member_set_role(&server_id, &user_id, &role_id, assigned).await }).await.map_err(join)??)
    }
    pub async fn srv_transfer_ownership(&self, server_id: String, new_owner: String, password: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.transfer_ownership(&server_id, &new_owner, &password).await }).await.map_err(join)??)
    }

    pub async fn srv_bans(&self, server_id: String) -> Result<Vec<SrvBanFfi>, ClError> {
        let e = self.engine.clone();
        let l = self.rt.spawn(async move { e.bans_list(&server_id).await }).await.map_err(join)??;
        Ok(l.into_iter().map(|b| SrvBanFfi { name: if b.username.is_some() { sm::user_tag(b.username.as_deref(), b.discriminator) } else { "Unknown User".into() }, user_id: b.user_id, reason: b.ban_reason, banned_at: b.banned_at }).collect())
    }

    pub async fn srv_invites(&self, server_id: String) -> Result<Vec<SrvInviteFfi>, ClError> {
        let e = self.engine.clone();
        let l = self.rt.spawn(async move { e.invites_list(&server_id).await }).await.map_err(join)??;
        let now = cl_net::api::now_ms();
        Ok(l.into_iter().map(|i| inv(i, now)).collect())
    }
    /// Expiry in seconds (None = never) and max uses (None = unlimited), clamped like desktop.
    pub async fn srv_invite_create(&self, server_id: String, expires_in_seconds: Option<i64>, max_uses: Option<i64>) -> Result<SrvInviteFfi, ClError> {
        let e = self.engine.clone();
        let i = self.rt.spawn(async move { let i = e.invite_create_with(&server_id, expires_in_seconds, max_uses).await?; e.invite_remember(&server_id, &i); Ok::<_, cl_sync::SyncError>(i) }).await.map_err(join)??;
        Ok(inv(i, cl_net::api::now_ms()))
    }
    /// Invite People's opening link: newest usable, else a fresh 7-day one.
    pub async fn srv_invite_open(&self, server_id: String) -> Result<SrvInviteFfi, ClError> {
        let e = self.engine.clone();
        let i = self.rt.spawn(async move { e.invite_open_default(&server_id).await }).await.map_err(join)??;
        Ok(inv(i, cl_net::api::now_ms()))
    }
    pub async fn srv_invite_revoke(&self, server_id: String, code: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.invite_revoke(&server_id, &code).await }).await.map_err(join)??)
    }
    pub async fn srv_invite_uses(&self, server_id: String, code: String) -> Result<Vec<SrvInviteUseFfi>, ClError> {
        let e = self.engine.clone();
        let l = self.rt.spawn(async move { e.invite_uses(&server_id, &code).await }).await.map_err(join)??;
        let now = cl_net::api::now_ms();
        Ok(l.into_iter().map(|(_, n, d, at)| SrvInviteUseFfi { user: sm::user_tag(n.as_deref(), d), ago: sm::relative_time(&at, now) }).collect())
    }
    /// Friends for Invite People: recent five (empty query) or a name search.
    pub fn srv_invite_friends(&self, server_id: String, query: String) -> Vec<SrvInviteFriendFfi> {
        let all = self.engine.invite_friends(&server_id);
        let rows = if query.trim().is_empty() { sm::recent_invite_friends(&all, sm::RECENT_INVITE_LIMIT) } else { sm::search_invite_friends(&all, &query) };
        rows.into_iter().map(|f| SrvInviteFriendFfi { tag: f.discriminator.map(|d| format!("#{d:04}")).unwrap_or_default(),
            sub: match f.reason { "message" => "Recent chat", "new-friend" => "New friend", _ => "" }.into(), in_server: f.in_server, user_id: f.user_id, name: f.username }).collect()
    }
    pub async fn srv_invite_send(&self, user_id: String, code: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.invite_send_to_friend(&user_id, &code).await }).await.map_err(join)??)
    }

    /// 50 audit rows; pass the last row's `created_at` as `before` for more.
    pub async fn srv_audit(&self, server_id: String, before: Option<String>) -> Result<Vec<SrvAuditFfi>, ClError> {
        let e = self.engine.clone();
        let l = self.rt.spawn(async move { e.audit_log(&server_id, before.as_deref()).await }).await.map_err(join)??;
        Ok(l.into_iter().map(|a| SrvAuditFfi { tone: sm::audit_tone(&a.action).into(), id: a.id, action: a.action, created_at: a.created_at, actor: a.actor_username.unwrap_or_else(|| "Unknown User".into()),
            target: a.target_user_id.map(|_| a.target_username.unwrap_or_else(|| "Unknown User".into())) }).collect())
    }

    pub async fn srv_emoji_quota(&self, server_id: String) -> Option<SrvEmojiQuotaFfi> {
        let e = self.engine.clone();
        let count = e.server_emojis(&server_id).map(|l| l.len() as u32).unwrap_or(0);
        let q = self.rt.spawn(async move { e.server_storage(&server_id).await }).await.ok()??;
        let n = q.emoji_count.unwrap_or(count);
        let line = format!("{n} emoji{}{} — counts toward server storage · {} / {}", if n == 1 { "" } else { "s" }, q.emoji_bytes.map(|b| format!(" · {}", sm::format_bytes(b))).unwrap_or_default(), sm::format_bytes(q.used_bytes), sm::format_bytes(q.limit_bytes));
        Some(SrvEmojiQuotaFfi { used_bytes: q.used_bytes, limit_bytes: q.limit_bytes, line, full: q.full(), full_message: sm::emoji_quota_message(q.limit_bytes, None, q.flat_plan) })
    }
    pub async fn srv_emoji_upload(&self, server_id: String, name: String, bytes: Vec<u8>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.emoji_upload(&server_id, &name, bytes).await }).await.map_err(join)??)
    }
    pub async fn srv_emoji_rename(&self, server_id: String, emoji_id: String, name: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.emoji_rename(&server_id, &emoji_id, &name).await }).await.map_err(join)??)
    }
    pub async fn srv_emoji_delete(&self, server_id: String, emoji_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.emoji_delete(&server_id, &emoji_id).await }).await.map_err(join)??)
    }
}

/// Kick / ban confirmation copy (desktop `MemberActionDialog`).
#[uniffi::export]
pub fn srv_member_action_copy(kind: String, member: String, server: String) -> MemberActionCopyFfi {
    let (title, sub, rows, hint, verb) = sm::member_action_copy(&kind, &member, &server);
    MemberActionCopyFfi { title, subtitle: sub.into(), consequences: rows.iter().map(|s| (*s).into()).collect(), hint: hint.into(), verb: verb.into() }
}

#[uniffi::export]
pub fn srv_sanitize_emoji_name(raw: String) -> String { sm::sanitize_emoji_name_input(&raw) }
#[uniffi::export]
pub fn srv_emoji_name_from_file(file: String) -> String { sm::emoji_name_from_file(&file) }
/// `None` = fine; otherwise the toast text (type/size/name rules, taken names).
#[uniffi::export]
pub fn srv_emoji_check(bytes: Vec<u8>, name: String, taken: Vec<String>) -> Option<String> { sm::validate_emoji_upload(&bytes, &name, &taken).err() }
/// Invite limits: seconds for a custom expiry (value + `minutes|hours|days`), clamped; `None` = never.
#[uniffi::export]
pub fn srv_expiry_seconds(value: f64, unit: String) -> i64 { sm::clamp_expiry(Some(sm::to_seconds(value, &unit))).unwrap_or(sm::EXPIRY_MIN_SECONDS) }
#[uniffi::export]
pub fn srv_clamp_uses(n: i64) -> i64 { sm::clamp_uses(Some(n)).unwrap_or(1) }
#[uniffi::export]
pub fn srv_clamp_mute_minutes(m: u32) -> u32 { sm::clamp_mute_minutes(m) }
