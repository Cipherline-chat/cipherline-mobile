//! Server lifecycle (docs/handoff/srv-lifecycle.md; spec `docs/audit/servers-2026-11-13.md`
//! §1 / lane D): create, leave, delete and transfer; the rail's order + folders; server icons
//! and banners; your per-server nickname; invite links with limits; server storage status and
//! its banner; and the realtime events `server:removed` / `server:updated` / the storage trio.
//!
//! Desktop is the source of truth: `CreateServerModal`, `Dashboard.tsx` (leave), `servers.service`
//! (create / leave / delete / transfer), `rail/serverFolders.ts` + `useServerRailLayout.ts`,
//! `ServerIcon.tsx`, `ServerMemberOptionsModal.tsx`, `ServerInviteModal.tsx` + `inviteLimits.ts`,
//! `utils/serverStorageGrace.ts` (the banner words, ported here so both apps share them).
use cl_net::reqwest::Method;
use cl_store::repo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::rail::{self, RailLayout};
use crate::{Result, SyncError};

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned)
}

/// The API's message, without the "(HTTP 403)" tail (`NetError`'s Display adds it).
pub(crate) fn api_message(e: &cl_net::api::NetError) -> String {
    match e {
        cl_net::api::NetError::Api { message, .. } if !message.is_empty() => message.clone(),
        other => other.to_string(),
    }
}

/// An id that may name a URL path segment.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn need_id(id: &str) -> Result<()> {
    if valid_id(id) { Ok(()) } else { Err(SyncError::State("Unknown server".into())) }
}

// ── pure rules ─────────────────────────────────────────────────────────────────────────

/// Desktop `CreateServerModal` + the API's `CreateServerDto`: 2–50 characters of
/// `[a-zA-Z0-9 '\-_.]`.
pub fn check_server_name(raw: &str) -> std::result::Result<String, String> {
    let t = raw.trim();
    if t.chars().count() < 2 { return Err("Server name must be at least 2 characters".into()); }
    if t.chars().count() > 50 { return Err("Server name must be 50 characters or less".into()); }
    if !t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '\'' | '-' | '_' | '.')) {
        return Err("Letters, numbers, spaces and . - _ ' only".into());
    }
    Ok(t.to_owned())
}

/// What the name field keeps as you type (desktop strips the rest).
pub fn filter_server_name(raw: &str) -> String {
    raw.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '\'' | '-' | '_' | '.')).take(50).collect()
}

pub const EXPIRY_MIN_SECONDS: i64 = 60;
pub const EXPIRY_MAX_SECONDS: i64 = 60 * 60 * 24 * 30;
pub const USES_MIN: i64 = 1;
pub const USES_MAX: i64 = 1000;

/// Desktop `clampExpirySeconds` / `clampUses`: None = never / unlimited.
pub fn clamp_expiry(n: Option<i64>) -> Option<i64> { n.map(|v| v.clamp(EXPIRY_MIN_SECONDS, EXPIRY_MAX_SECONDS)) }
pub fn clamp_uses(n: Option<i64>) -> Option<i64> { n.map(|v| v.clamp(USES_MIN, USES_MAX)) }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InviteLink {
    pub code: String,
    pub url: String,
    pub expires_at: Option<String>,
    pub max_uses: Option<i64>,
    pub uses: i64,
    pub created_at: Option<String>,
}

fn parse_invite(v: &Value) -> Option<InviteLink> {
    let code = s(v, "code")?;
    Some(InviteLink {
        url: format!("https://cipherline.chat/invite/{code}"),
        code,
        expires_at: s(v, "expires_at"),
        max_uses: v.get("max_uses").and_then(Value::as_i64),
        uses: v.get("uses").and_then(Value::as_i64).unwrap_or(0),
        created_at: s(v, "created_at"),
    })
}

/// Desktop `isInviteUsable`.
pub fn invite_usable(i: &InviteLink, now_ms: i64) -> bool {
    if let Some(at) = i.expires_at.as_deref().and_then(cl_crypto::time::parse_iso_ms) { if at <= now_ms { return false; } }
    if let Some(m) = i.max_uses { if i.uses >= m { return false; } }
    true
}

/// Desktop `newestUsableInvite`.
pub fn newest_usable_invite(list: &[InviteLink], now_ms: i64) -> Option<InviteLink> {
    list.iter().filter(|i| invite_usable(i, now_ms))
        .max_by_key(|i| i.created_at.as_deref().and_then(cl_crypto::time::parse_iso_ms).unwrap_or(0)).cloned()
}

/// The invite code in a deep link: `cipherline://invite/CODE` (desktop `deep-link.ts`) or
/// `https://cipherline.chat/invite/CODE` (optionally `www.`, a query or fragment after it).
pub fn deep_link_invite_code(url: &str) -> Option<String> {
    let t = url.trim();
    let lower = t.to_ascii_lowercase();
    let rest = ["cipherline://invite/", "https://cipherline.chat/invite/", "https://www.cipherline.chat/invite/"].iter()
        .find_map(|p| lower.starts_with(p).then(|| &t[p.len()..]))?;
    let code: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    let tail = &rest[code.len()..];
    (!code.is_empty() && code.len() <= 64 && (tail.is_empty() || tail.starts_with(['/', '?', '#']))).then_some(code)
}

// ── storage grace (packages/shared/storage-grace.ts + utils/serverStorageGrace.ts) ───────

const MB: u64 = 1024 * 1024;
const GB: u64 = 1024 * MB;
pub const FREE_STORAGE_BYTES: u64 = 25 * MB;
pub const GRACE_DAYS: u32 = 60;

/// Desktop `formatBytes` ("47 MB" / "1.2 GB").
pub fn format_bytes(b: u64) -> String {
    if b < 1024 { format!("{b} B") }
    else if b < MB { format!("{:.0} KB", b as f64 / 1024.0) }
    else if b < GB { format!("{:.*} MB", if b < 10 * MB { 1 } else { 0 }, b as f64 / MB as f64) }
    else { format!("{:.*} GB", if b < 10 * GB { 1 } else { 0 }, b as f64 / GB as f64) }
}

/// "Oct 12, 2026" (en-US `dateStyle: 'medium'`).
pub fn format_date(iso: &str) -> Option<String> {
    let ms = cl_crypto::time::parse_iso_ms(iso)?;
    let days = ms.div_euclid(86_400_000);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    const NAMES: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    Some(format!("{} {d}, {y}", NAMES[(m - 1) as usize]))
}

/// What `GET /servers/:id/storage-status` says (the audience-scoped payload).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct StorageStatus {
    pub server_id: String,
    /// `owner` | `manager` | `member`
    pub audience: String,
    /// `ok` | `pending` | `grace` | `pruned` | `resolved`
    pub state: String,
    pub usage_bytes: Option<u64>,
    pub limit_bytes: Option<u64>,
    pub pro_ends_at: Option<String>,
    pub grace_deadline: Option<String>,
    pub days_left: Option<i64>,
    /// Owner only: members who have Pro (a transfer to one ends the grace).
    pub pro_member_count: Option<u32>,
    /// Owner only: user ids of those members (desktop `transfer.pro_member_ids`: "Pro" chip + "Show Pro members only").
    #[serde(default)]
    pub pro_member_ids: Vec<String>,
    pub emojis_deleted: u32,
    pub saves_removed: u32,
    pub resolved_reason: Option<String>,
    pub pruned_at: Option<String>,
    pub notice_id: Option<String>,
    pub dismissible: bool,
}

pub fn parse_storage_status(server_id: &str, v: &Value) -> StorageStatus {
    let u = |k: &str| v.get(k).and_then(Value::as_u64);
    let prune = v.get("prune_summary").filter(|p| p.is_object());
    StorageStatus {
        server_id: s(v, "server_id").unwrap_or_else(|| server_id.to_owned()),
        audience: s(v, "audience").unwrap_or_else(|| "member".into()),
        state: s(v, "state").unwrap_or_else(|| "ok".into()),
        usage_bytes: u("usage_bytes"),
        limit_bytes: u("limit_bytes"),
        pro_ends_at: s(v, "pro_ends_at"),
        grace_deadline: s(v, "grace_deadline"),
        days_left: v.get("days_left").and_then(Value::as_i64),
        pro_member_count: v.get("transfer").and_then(|t| t.get("pro_member_count")).and_then(Value::as_u64).map(|n| n as u32),
        pro_member_ids: v.get("transfer").and_then(|t| t.get("pro_member_ids")).and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
        emojis_deleted: prune.and_then(|p| p.get("emojis_deleted")).and_then(Value::as_u64).unwrap_or(0) as u32,
        saves_removed: prune.and_then(|p| p.get("saves_removed")).and_then(Value::as_u64).unwrap_or(0) as u32,
        resolved_reason: s(v, "resolved_reason"),
        pruned_at: s(v, "pruned_at"),
        notice_id: s(v, "notice_id"),
        dismissible: v.get("dismissible").and_then(Value::as_bool).unwrap_or(false),
    }
}

/// A storage notice as words + buttons. `tone`: `calm` | `amber` | `red` | `neutral` | `ok`;
/// `actions`: `keep_pro` | `resubscribe` | `transfer` | `learn_more` (phone has no Storage tab,
/// so desktop's `manage_storage` is dropped).
#[derive(Clone, Debug, PartialEq)]
pub struct StorageBanner {
    pub notice_id: String,
    pub tone: String,
    pub lead: String,
    pub text: String,
    pub actions: Vec<String>,
    pub dismissible: bool,
    pub no_pro_members: bool,
}

pub fn days_left_label(d: i64) -> String {
    if d <= 0 { "Trimming soon".into() } else { format!("{d} day{} left", if d == 1 { "" } else { "s" }) }
}

fn urgency(d: i64) -> &'static str { if d <= 3 { "red" } else if d <= 14 { "amber" } else { "calm" } }

fn days_for(st: &StorageStatus, now_ms: i64) -> i64 {
    if let Some(d) = st.days_left { return d.max(0); }
    st.grace_deadline.as_deref().and_then(cl_crypto::time::parse_iso_ms).map(|t| ((t - now_ms) as f64 / 86_400_000.0).ceil().max(0.0) as i64).unwrap_or(0)
}

fn on_date(iso: Option<&str>) -> String {
    iso.and_then(format_date).map(|d| format!("on {d}")).unwrap_or_else(|| "soon".into())
}

fn cap(t: &str) -> String {
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Desktop `buildStorageBannerModel`. `dismissed`: the notice ids this viewer hid.
pub fn storage_banner(st: &StorageStatus, server_name: &str, dismissed: &[String], now_ms: i64) -> Option<StorageBanner> {
    let notice_id = st.notice_id.clone()?;
    if st.state == "ok" { return None; }
    if st.dismissible && dismissed.contains(&notice_id) { return None; }
    let free = format_bytes(FREE_STORAGE_BYTES);
    let base = |tone: &str, lead: String, text: String, actions: &[&str]| StorageBanner {
        notice_id: notice_id.clone(), tone: tone.into(), lead, text, actions: actions.iter().map(|a| (*a).to_owned()).collect(), dismissible: st.dismissible, no_pro_members: false,
    };
    let audience = st.audience.as_str();
    match st.state.as_str() {
        "pending" => {
            if audience != "owner" { return None; }
            let lead = st.pro_ends_at.as_deref().and_then(format_date).map(|d| format!("Your Pro plan ends {d}.")).unwrap_or_else(|| "Your Pro plan is ending.".into());
            let use_ = match st.usage_bytes { Some(u) => format!("{server_name} uses {} of storage, more than the free {free}. ", format_bytes(u)), None => format!("{server_name} uses more than the free {free} of storage. ") };
            Some(base("calm", lead, format!("{use_}After Pro ends you'll have {GRACE_DAYS} days to transfer ownership to a Pro member, or it'll be trimmed to {free}."), &["keep_pro", "learn_more"]))
        }
        "grace" => {
            let days = days_for(st, now_ms);
            let when = on_date(st.grace_deadline.as_deref());
            match audience {
                "owner" => {
                    let mut b = base(urgency(days), format!("{}:", days_left_label(days)), format!("{server_name} will be trimmed to {free} {when}. Oldest emojis are removed first, then the oldest saved messages."), &["transfer", "resubscribe"]);
                    b.no_pro_members = st.pro_member_count == Some(0);
                    Some(b)
                }
                "manager" => Some(base(urgency(days), format!("{}:", days_left_label(days)), format!("{server_name} is over its {free} storage limit and will be trimmed {when}, unless the owner moves it to a Pro member, resubscribes, or space is freed. Oldest emojis go first, then the oldest saved messages."), &["learn_more"])),
                _ => Some(base("neutral", String::new(), format!("{server_name} is over its storage limit. {}, its oldest custom emojis and saved messages will be removed to bring it back to {free}.", cap(&when)), &["learn_more"])),
            }
        }
        "pruned" => {
            let when = on_date(st.pruned_at.as_deref());
            if audience == "member" {
                return Some(base("neutral", String::new(), format!("{server_name} was trimmed to {free} {when}. Some of its oldest custom emojis and saved messages were removed."), &["learn_more"]));
            }
            let plural = |n: u32, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
            let mut parts = Vec::new();
            if st.emojis_deleted > 0 { parts.push(plural(st.emojis_deleted, "emoji", "emojis")); }
            if st.saves_removed > 0 { parts.push(plural(st.saves_removed, "saved message", "saved messages")); }
            let summary = if parts.is_empty() { String::new() } else { format!(": removed {}", parts.join(" and ")) };
            Some(base("neutral", String::new(), format!("We trimmed {server_name} to {free} {when}{summary}."), &["learn_more"]))
        }
        "resolved" => {
            if audience == "member" { return None; }
            let owner = audience == "owner";
            let t = match st.resolved_reason.as_deref() {
                Some("owner_pro") => if owner { format!("you have Pro again, so nothing in {server_name} will be removed.") } else { format!("the owner of {server_name} has Pro again, so nothing will be removed.") },
                Some("transfer_pro") => format!("{server_name} now belongs to a member with Pro, so nothing will be removed."),
                Some("under_limit") => format!("{server_name} is back under {free}, so nothing will be removed."),
                _ => format!("nothing in {server_name} will be removed."),
            };
            Some(base("ok", "You're all set:".into(), t, &[]))
        }
        _ => None,
    }
}

// ── keys ───────────────────────────────────────────────────────────────────────────────

/// The saved layout (desktop v2 JSON). `history_vault` reads / writes the same meta key.
pub(crate) const RAIL_SETTING: &str = "rail.layout";
const DISMISSED_SETTING: &str = "storage.dismissed_notices";
fn storage_key(server_id: &str) -> String { format!("server_storage_status_v1:{server_id}") }

impl Engine {
    // ── the rail ───────────────────────────────────────────────────────────────────────

    fn current_server_ids(&self) -> Vec<String> {
        self.servers().unwrap_or_default().into_iter().map(|x| x.server_id).collect()
    }

    fn rail_saved(&self) -> RailLayout {
        self.setting(RAIL_SETTING).map(|raw| rail::parse_str(&raw)).unwrap_or_default()
    }

    /// The layout to draw: what the person saved, aligned to the servers they're in now.
    /// (Not persisted by reading — only their own edits are, like desktop's dirty flag.)
    pub fn rail_layout(&self) -> RailLayout {
        rail::reconcile(&self.rail_saved(), &self.current_server_ids())
    }

    fn rail_commit(&self, op: impl FnOnce(&RailLayout) -> RailLayout) -> Result<()> {
        let base = self.rail_layout();
        let next = op(&base);
        if next == base { return Ok(()); }
        self.rail_save_local(&rail::serialize(&next))?;
        self.emit(EngineEvent::ServersChanged);
        Ok(())
    }

    pub fn rail_move_by(&self, key: &str, delta: i32) -> Result<()> { self.rail_commit(|l| rail::move_by(l, key, delta)) }
    pub fn rail_group(&self, target_id: &str, dragged_id: &str) -> Result<()> {
        let fid = format!("f{}", &cl_crypto::channel::random_uuid()[..8]);
        self.rail_commit(|l| rail::create_folder(l, target_id, dragged_id, &fid, rail::DEFAULT_FOLDER_NAME))
    }
    pub fn rail_add_to_folder(&self, folder_id: &str, server_id: &str) -> Result<()> { self.rail_commit(|l| rail::add_server_to_folder(l, folder_id, server_id, None)) }
    pub fn rail_remove_from_folder(&self, server_id: &str) -> Result<()> { self.rail_commit(|l| rail::remove_from_folder(l, server_id)) }
    pub fn rail_ungroup(&self, folder_id: &str) -> Result<()> { self.rail_commit(|l| rail::ungroup_folder(l, folder_id)) }
    pub fn rail_rename_folder(&self, folder_id: &str, name: &str) -> Result<()> { self.rail_commit(|l| rail::rename_folder(l, folder_id, name)) }
    pub fn rail_set_folder_color(&self, folder_id: &str, color: Option<&str>) -> Result<()> { self.rail_commit(|l| rail::set_folder_color(l, folder_id, color)) }
    /// A finished drag on the rail (desktop `useRailFolderDnd` → `resolveRailDrop` + `applyRailDrop`).
    /// Keys are `srv:` / `fld:` / `fsrv:` (a server shown inside an expanded folder) / `fpop:`;
    /// `merge` = the merge highlight was armed (the dwell completed). Returns whether anything changed.
    pub fn rail_apply_drop(&self, active_key: &str, over_key: Option<&str>, after: bool, merge: bool) -> Result<bool> {
        let side = if after { rail::Side::After } else { rail::Side::Before };
        let base = self.rail_layout();
        let action = rail::resolve_drop(&base, active_key, over_key, side, merge);
        if action == rail::DropAction::None { return Ok(false); }
        let fid = format!("f{}", &cl_crypto::channel::random_uuid()[..8]);
        let next = rail::apply_drop(&base, &action, || fid);
        if next == base { return Ok(false); }
        self.rail_save_local(&rail::serialize(&next))?;
        self.emit(EngineEvent::ServersChanged);
        Ok(true)
    }

    /// A move of one server inside its folder (the phone's reorder within a folder).
    pub fn rail_move_in_folder(&self, folder_id: &str, server_id: &str, delta: i32) -> Result<()> {
        self.rail_commit(|l| {
            let Some(f) = rail::find_folder(l, folder_id) else { return l.clone() };
            let Some(at) = f.server_ids.iter().position(|x| x == server_id) else { return l.clone() };
            let to = (at as i32 + delta).clamp(0, f.server_ids.len() as i32 - 1) as usize;
            if to == at { return l.clone(); }
            // `add_server_to_folder` inserts before the target index once the server is detached.
            let idx = if to > at { to + 1 } else { to };
            rail::add_server_to_folder(l, folder_id, server_id, Some(idx))
        })
    }

    /// "Mark folder as read": every member server.
    pub fn mark_folder_read(&self, folder_id: &str) {
        let layout = self.rail_layout();
        if let Some(f) = rail::find_folder(&layout, folder_id) {
            for sid in &f.server_ids { self.mark_server_read(sid); }
        }
    }

    // ── create / leave / delete / transfer ─────────────────────────────────────────────

    /// Desktop `CreateServerModal` → `POST /servers`; then (like Dashboard's `onCreateServer`) the
    /// layout is loaded and every never-keyed text channel (#general) is minted and distributed at
    /// once, so the first message doesn't wait on it. Returns the new server's id.
    pub async fn create_server(&self, name: &str) -> Result<String> {
        let name = check_server_name(name).map_err(SyncError::State)?;
        let v: Value = self.api.request(Method::POST, "/servers", Some(&json!({ "name": name })), true).await
            .map_err(|e| SyncError::State(match e.status() { Some(_) => api_message(&e), None => "Failed to create server".into() }))?;
        let sid = s(&v, "server_id").ok_or_else(|| SyncError::State("Failed to create server".into()))?;
        let _ = self.refresh_servers().await;
        // Best effort from here: the server exists; a hiccup must not report "failed to create".
        if let Ok(layout) = self.refresh_server_layout(&sid).await {
            for c in layout.channels.iter().filter(|c| c.kind == "text") {
                let _ = self.mint_first_channel_key(&sid, &c.channel_id).await;
            }
            let _ = self.request_channel_keys_for_missing(&sid).await;
        }
        Ok(sid)
    }

    async fn request_channel_keys_for_missing(&self, server_id: &str) -> Result<()> {
        let _ = self.pull_channel_keys(server_id).await;
        Ok(())
    }

    pub fn is_server_owner(&self, server_id: &str) -> bool {
        let me = self.user_id();
        me.is_some() && self.servers().unwrap_or_default().iter().any(|x| x.server_id == server_id && x.owner_user_id == me)
    }

    /// Desktop leave: `POST /servers/:id/leave` (the owner can't — transfer or delete first), then the
    /// local clean-up (rail folder, roster, per-server retention) and a fresh server list.
    pub async fn leave_server(&self, server_id: &str) -> Result<()> {
        need_id(server_id)?;
        if self.is_server_owner(server_id) {
            return Err(SyncError::State("Owner — cannot leave. Transfer ownership or delete the server first.".into()));
        }
        let _: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/leave"), Some(&json!({})), true).await
            .map_err(|e| SyncError::State(api_message(&e)))?;
        self.forget_server_local(server_id);
        let _ = self.refresh_servers().await;
        Ok(())
    }

    /// Owner only; the account password is the step-up (never stored). `DELETE /servers/:id {password}`.
    pub async fn delete_server_owned(&self, server_id: &str, password: &str) -> Result<()> {
        need_id(server_id)?;
        if password.is_empty() { return Err(SyncError::State("Enter your password to confirm.".into())); }
        let _: Value = self.api.request(Method::DELETE, &format!("/servers/{server_id}"), Some(&json!({ "password": password })), true).await
            .map_err(|e| SyncError::State(api_message(&e)))?;
        self.forget_server_local(server_id);
        let _ = self.refresh_servers().await;
        Ok(())
    }

    /// Owner only: `POST /servers/:id/transfer {new_owner_user_id, password}`. Irreversible.
    pub async fn transfer_server_owner(&self, server_id: &str, new_owner_user_id: &str, password: &str) -> Result<()> {
        need_id(server_id)?;
        if !valid_id(new_owner_user_id) { return Err(SyncError::State("Pick a member.".into())); }
        if password.is_empty() { return Err(SyncError::State("Enter your password to confirm.".into())); }
        let _: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/transfer"), Some(&json!({ "new_owner_user_id": new_owner_user_id, "password": password })), true).await
            .map_err(|e| SyncError::State(api_message(&e)))?;
        let _ = self.refresh_servers().await;
        let _ = self.refresh_roster(server_id, true).await;
        let _ = self.refresh_storage_status(server_id).await;
        Ok(())
    }

    /// Members you could hand the server to: the cached roster minus yourself.
    /// Members the last storage status says have Pro (empty when unknown / not the owner's view).
    pub fn pro_member_ids(&self, server_id: &str) -> Vec<String> {
        self.storage_status_cached(server_id).map(|s| s.pro_member_ids).unwrap_or_default()
    }

    pub fn transfer_candidates(&self, server_id: &str) -> Vec<(String, String)> {
        let me = self.user_id();
        self.roster_cached(server_id).map(|r| r.members.into_iter().filter(|m| Some(&m.user_id) != me.as_ref())
            .map(|m| { let label = m.nickname.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| m.username.clone()); (m.user_id, label) }).collect()).unwrap_or_default()
    }

    /// Everything this device keeps about a server it is no longer in (desktop leave handler):
    /// the rail slot (a folder may dissolve — persisted now, so a re-join lands at the end),
    /// caches, the per-server retention override and notification level.
    pub(crate) fn forget_server_local(&self, server_id: &str) {
        let layout = self.rail_layout();
        let next = rail::forget_server(&layout, server_id);
        if next != layout { let _ = self.set_setting(RAIL_SETTING, Some(&rail::serialize(&next))); }
        let _ = self.with_store(|st| -> cl_store::Result<()> {
            for k in [format!("server_layout_v1:{server_id}"), format!("server_roster_v1:{server_id}"), format!("server_retention:{server_id}"), storage_key(server_id)] {
                repo::meta_delete(st.conn(), &k)?;
            }
            Ok(())
        });
        let _ = self.set_setting(&format!("notif.server.{server_id}"), None);
        if self.setting("servers.last_selected").as_deref() == Some(server_id) { let _ = self.set_setting("servers.last_selected", None); }
        // Drop it from the cached list now, so the rail never shows a server you've just left.
        if let Some(list) = self.servers() {
            let kept: Vec<_> = list.into_iter().filter(|x| x.server_id != server_id).collect();
            let _ = self.cache_put_pub("servers_cache_v1", &kept);
        }
        self.emit(EngineEvent::ServersChanged);
    }

    // ── your nickname in a server (desktop ServerMemberOptionsModal → Identity) ────────

    /// `GET /servers/:id/me` → your nickname there (None = you use your username).
    pub async fn my_nickname(&self, server_id: &str) -> Result<Option<String>> {
        need_id(server_id)?;
        let v: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/me"), None::<&()>, true).await
            .map_err(|e| SyncError::State(api_message(&e)))?;
        Ok(s(&v, "nickname"))
    }

    /// `PATCH /servers/:id/members/:me/nickname {nickname}` — ≤ 32 characters; empty clears it (null).
    pub async fn set_my_nickname(&self, server_id: &str, nickname: Option<&str>) -> Result<()> {
        need_id(server_id)?;
        let me = self.user_id().ok_or_else(|| SyncError::State("Not signed in".into()))?;
        let nick = nickname.map(str::trim).filter(|n| !n.is_empty());
        if nick.is_some_and(|n| n.chars().count() > 32) { return Err(SyncError::State("A nickname can be at most 32 characters.".into())); }
        let _: Value = self.api.request(Method::PATCH, &format!("/servers/{server_id}/members/{me}/nickname"), Some(&json!({ "nickname": nick })), true).await
            .map_err(|e| SyncError::State(if matches!(e.status(), Some(_)) { api_message(&e) } else { "Failed to save nickname".into() }))?;
        let _ = self.refresh_servers().await;
        let _ = self.refresh_roster(server_id, true).await;
        Ok(())
    }

    // ── per-server retention + local usage (Server Options → Storage) ──────────────────

    pub(crate) fn server_channel_ids(&self, server_id: &str) -> Vec<String> {
        self.server_layout(server_id).map(|l| l.channels.into_iter().filter(|c| c.kind == "text").map(|c| c.channel_id).collect()).unwrap_or_default()
    }

    /// The windows in force for the server's channels (its own override, else the defaults).
    pub fn server_retention(&self, server_id: &str) -> Option<(crate::retention::ChatWindows, bool)> {
        let cid = self.server_channel_ids(server_id).into_iter().next()?;
        Some((self.chat_windows(&cid), self.chat_retention_override(&cid).is_some()))
    }

    /// Give the server its own windows (None = back to the defaults). What falls outside goes
    /// with the next sweep (≤ 5 minutes) or at once with `sweep_server`.
    pub fn set_server_retention(&self, server_id: &str, windows: Option<&crate::retention::ChatWindows>) -> Result<()> {
        let cid = self.server_channel_ids(server_id).into_iter().next().ok_or_else(|| SyncError::State("This server's channels aren't loaded yet.".into()))?;
        self.set_chat_retention(&cid, windows)
    }

    /// Messages the windows would remove from this server's channels right now.
    pub fn server_retention_preview(&self, server_id: &str, windows: &crate::retention::ChatWindows) -> u32 {
        self.server_channel_ids(server_id).iter().map(|c| self.retention_preview(c, windows)).sum()
    }

    /// "Purge Now": run the sweep over this server's channels.
    pub fn sweep_server(&self, server_id: &str) -> u32 {
        self.server_channel_ids(server_id).iter().map(|c| self.sweep_retention(Some(c))).sum()
    }

    /// `(cached messages, their stored size in bytes)` for the server's channels on this device.
    pub fn server_local_usage(&self, server_id: &str) -> (u32, u64) {
        let ids: Vec<String> = self.server_channel_ids(server_id).into_iter().filter(|i| valid_id(i)).collect();
        if ids.is_empty() { return (0, 0); }
        let list = ids.iter().map(|i| format!("'{i}'")).collect::<Vec<_>>().join(",");
        let sql = format!("SELECT COUNT(*), COALESCE(SUM(LENGTH(content_json)), 0) FROM messages WHERE deleted = 0 AND conversation_id IN ({list})");
        self.with_read(|st| st.conn().query_row(&sql, [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).ok())
            .map(|(n, b)| (n.max(0) as u32, b.max(0) as u64)).unwrap_or((0, 0))
    }

    /// Desktop's Usage card: cached messages, their JSON bytes, and the attachment files + bytes held
    /// on this device for the server's channels (the footprint is the SUM: attachments aren't in the JSON).
    pub fn server_local_usage_full(&self, server_id: &str) -> (u32, u64, u32, u64) {
        let (n, b) = self.server_local_usage(server_id);
        let ids: Vec<String> = self.server_channel_ids(server_id).into_iter().filter(|i| valid_id(i)).collect();
        if ids.is_empty() { return (n, b, 0, 0); }
        let rows: Vec<repo::MediaStat> = ids.iter().flat_map(|id| self.with_read(|st| repo::media_rows(st.conn(), Some(id), true)).unwrap_or_default()).collect();
        let (ac, ab) = (rows.len() as i64, rows.iter().map(|r| self.stored_media_bytes(r)).sum::<u64>() as i64);
        (n, b, ac.max(0) as u32, ab.max(0) as u64)
    }

    // ── icons + banners (desktop ServerIcon: encrypted attachment, key stored on the server row) ──

    /// The server's icon (or banner) decrypted on this device; ciphertext cached on disk like an
    /// avatar. `network = false` answers from the cache only.
    pub async fn server_image(&self, server_id: &str, banner: bool, network: bool) -> Option<Vec<u8>> {
        let sv = self.servers()?.into_iter().find(|x| x.server_id == server_id)?;
        let (att, key_b64, nonce_b64) = if banner { (sv.banner_attachment, sv.banner_key_b64, sv.banner_nonce_b64) } else { (sv.icon_attachment, sv.icon_key_b64, sv.icon_nonce_b64) };
        self.image_with_key(&att?, &key_b64?, &nonce_b64?, network).await
    }

    /// An encrypted image whose key + nonce arrive with its reference (a server row, an invite preview).
    pub async fn image_with_key(&self, att: &str, key_b64: &str, nonce_b64: &str, network: bool) -> Option<Vec<u8>> {
        let att = att.to_owned();
        if !crate::avatars::valid_id(&att) { return None; }
        let key = format!("{key_b64}.{nonce_b64}");
        let path = self.avatar_cache_path(&att);
        if let Some(p) = &path {
            if let Ok(ct) = tokio::fs::read(p).await {
                if let Some(plain) = crate::avatars::decrypt(&key, &ct).await { return Some(plain); }
                let _ = tokio::fs::remove_file(p).await;
            }
        }
        if !network { return None; }
        let lock = { let mut locks = self.media_locks.lock().unwrap(); locks.entry(format!("srvimg:{att}")).or_default().clone() };
        let _held = lock.lock().await;
        if self.is_known_oversize(&att) { return None; }
        let url = self.api.attachment_download_url(&att).await.ok()?;
        let ct = self.get_capped_image_blob(&att, &url, crate::avatars::MAX_IMAGE_CIPHERTEXT).await?;
        let plain = crate::avatars::decrypt(&key, &ct).await?;
        if let Some(p) = path {
            if let Some(dir) = p.parent() { let _ = tokio::fs::create_dir_all(dir).await; }
            let _ = tokio::fs::write(&p, &ct).await;
        }
        Some(plain)
    }

    // ── invites (desktop ServerInviteModal) ────────────────────────────────────────────

    /// Invites the server lists (`GET /servers/:id/invites` is an audit log: it includes dead ones).
    pub async fn list_invites_for(&self, server_id: &str) -> Result<Vec<InviteLink>> {
        need_id(server_id)?;
        let v: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/invites"), None::<&()>, true).await
            .map_err(|e| SyncError::State(if e.status() == Some(403) { "You don’t have permission to invite people to this server.".into() } else { api_message(&e) }))?;
        Ok(v.as_array().into_iter().flatten().filter_map(parse_invite).collect())
    }

    /// The newest still-usable invite, if the server has one (so opening Invite doesn't litter it).
    /// The server only shows the invite list to MANAGE_SERVER; making an invite needs just CREATE_INVITE. A member who may
    /// invite but not manage gets 403 on the list: that means "nothing to reuse", not "may not invite" (the create call is
    /// what answers that).
    pub async fn reusable_invite(&self, server_id: &str) -> Result<Option<InviteLink>> {
        need_id(server_id)?;
        let r: std::result::Result<Value, _> = self.api.request(Method::GET, &format!("/servers/{server_id}/invites"), None::<&()>, true).await;
        match r {
            Ok(v) => Ok(newest_usable_invite(&v.as_array().into_iter().flatten().filter_map(parse_invite).collect::<Vec<_>>(), cl_net::api::now_ms())),
            Err(e) if e.status() == Some(403) => Ok(None),
            Err(e) => Err(SyncError::State(api_message(&e))),
        }
    }

    /// `POST /servers/:id/invites {max_uses?, expires_in_seconds?}` — None = unlimited / never.
    pub async fn create_invite_with(&self, server_id: &str, expires_in_seconds: Option<i64>, max_uses: Option<i64>) -> Result<InviteLink> {
        need_id(server_id)?;
        let mut body = serde_json::Map::new();
        if let Some(e) = clamp_expiry(expires_in_seconds) { body.insert("expires_in_seconds".into(), json!(e)); }
        if let Some(m) = clamp_uses(max_uses) { body.insert("max_uses".into(), json!(m)); }
        let v: Value = self.api.request(Method::POST, &format!("/servers/{server_id}/invites"), Some(&Value::Object(body)), true).await
            .map_err(|e| SyncError::State(if e.status() == Some(403) { "You don’t have permission to invite people to this server.".into() } else { api_message(&e) }))?;
        parse_invite(&v).ok_or_else(|| SyncError::State("The server sent no invite.".into()))
    }

    /// Revoke an invite this dialog made (`DELETE /servers/:id/invites/:code`); best effort.
    pub async fn revoke_invite_code(&self, server_id: &str, code: &str) -> Result<()> {
        need_id(server_id)?;
        if !valid_id(code) { return Ok(()); }
        let _: Value = self.api.request(Method::DELETE, &format!("/servers/{server_id}/invites/{code}"), None::<&()>, true).await
            .map_err(|e| SyncError::State(api_message(&e)))?;
        Ok(())
    }

    /// DM the invite link to a friend through the normal E2EE send path (a lone invite URL goes as
    /// a typed `server_invite` message). Returns the DM's conversation id.
    pub async fn send_invite_to_friend(&self, friend_user_id: &str, url: &str) -> Result<String> {
        if crate::embeds::invite_code(url).is_none() { return Err(SyncError::State("Not an invite link".into())); }
        let conv = self.open_dm(friend_user_id).await?;
        self.send_text(&conv, url)?;
        Ok(conv)
    }

    // ── storage status (desktop useServerStorageStatus) ───────────────────────────────

    pub fn storage_status_cached(&self, server_id: &str) -> Option<StorageStatus> {
        let raw = self.with_read(|st| repo::meta_get(st.conn(), &storage_key(server_id))).ok().flatten()?;
        serde_json::from_str(&raw).ok()
    }

    /// `GET /servers/:id/storage-status` (10 per 10 s: call on server open and on the push, not on a timer).
    pub async fn refresh_storage_status(&self, server_id: &str) -> Result<StorageStatus> {
        need_id(server_id)?;
        let v: Value = self.api.request(Method::GET, &format!("/servers/{server_id}/storage-status"), None::<&()>, true).await
            .map_err(|e| SyncError::State(api_message(&e)))?;
        let st = parse_storage_status(server_id, &v);
        let json = serde_json::to_string(&st).map_err(|e| SyncError::State(e.to_string()))?;
        self.with_store(|s| repo::meta_set(s.conn(), &storage_key(server_id), &json))?;
        self.emit(EngineEvent::ServersChanged);
        Ok(st)
    }

    fn dismissed_notices(&self) -> Vec<String> {
        self.setting(DISMISSED_SETTING).and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default()
    }

    /// The banner for a server, from the cached status (None = show nothing).
    pub fn storage_banner_for(&self, server_id: &str) -> Option<StorageBanner> {
        let st = self.storage_status_cached(server_id)?;
        let name = self.servers()?.into_iter().find(|x| x.server_id == server_id)?.name;
        storage_banner(&st, &name, &self.dismissed_notices(), cl_net::api::now_ms())
    }

    /// Hide a dismissible notice for good (kept per account, most recent last, capped at 50).
    pub fn dismiss_storage_notice(&self, notice_id: &str) -> Result<()> {
        let mut ids = self.dismissed_notices();
        ids.retain(|i| i != notice_id);
        ids.push(notice_id.to_owned());
        let n = ids.len();
        if n > 50 { ids.drain(..n - 50); }
        self.set_setting(DISMISSED_SETTING, Some(&serde_json::to_string(&ids).unwrap_or_default()))?;
        self.emit(EngineEvent::ServersChanged);
        Ok(())
    }

    // ── realtime ───────────────────────────────────────────────────────────────────────

    /// `server:removed {server_id, reason: kick|ban|deleted}` — forget it and tell the UI why;
    /// `server:updated` also refreshes the server LIST (a rename / icon change); the storage trio
    /// refetches the status. Returns true when the event is fully handled.
    pub(crate) fn on_server_life_event(&self, name: &str, data: &Value) -> bool {
        match name {
            "server:removed" => {
                if let Some(sid) = s(data, "server_id") {
                    let reason = s(data, "reason").filter(|r| matches!(r.as_str(), "kick" | "ban" | "deleted")).unwrap_or_else(|| "removed".into());
                    let name = self.servers().and_then(|l| l.into_iter().find(|x| x.server_id == sid)).map(|x| x.name).unwrap_or_default();
                    self.forget_server_local(&sid);
                    self.emit(EngineEvent::ServerRemoved { server_id: sid, server_name: name, reason });
                }
                let e = self.arc();
                tokio::spawn(async move { let _ = e.refresh_servers().await; });
                true
            }
            "server:updated" => {
                let e = self.arc();
                tokio::spawn(async move { let _ = e.refresh_servers().await; });
                false
            }
            "server:owner_lapsed" | "server:owner_grace_cleared" | "server:storage_status_changed" => {
                if let Some(sid) = s(data, "server_id") {
                    let e = self.arc();
                    tokio::spawn(async move { let _ = e.refresh_storage_status(&sid).await; });
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_name_rules_match_desktop_and_dto() {
        assert_eq!(check_server_name("  My Awesome Server ").unwrap(), "My Awesome Server");
        assert_eq!(check_server_name("a").unwrap_err(), "Server name must be at least 2 characters");
        assert_eq!(check_server_name(" a ").unwrap_err(), "Server name must be at least 2 characters");
        assert!(check_server_name("ab").is_ok());
        assert!(check_server_name(&"x".repeat(50)).is_ok());
        assert_eq!(check_server_name(&"x".repeat(51)).unwrap_err(), "Server name must be 50 characters or less");
        assert!(check_server_name("it's-a_b.c 9").is_ok());
        assert!(check_server_name("bad<name>").is_err());
        assert!(check_server_name("émoji").is_err());
        assert_eq!(filter_server_name("a<b>c é!d"), "abc d");
        assert_eq!(filter_server_name(&"y".repeat(80)).len(), 50);
    }

    #[test]
    fn invite_limits_clamp_like_desktop() {
        assert_eq!(clamp_expiry(None), None);
        assert_eq!(clamp_expiry(Some(5)), Some(60));
        assert_eq!(clamp_expiry(Some(3600)), Some(3600));
        assert_eq!(clamp_expiry(Some(10_000_000)), Some(2_592_000));
        assert_eq!(clamp_uses(None), None);
        assert_eq!(clamp_uses(Some(0)), Some(1));
        assert_eq!(clamp_uses(Some(5000)), Some(1000));
    }

    fn inv(code: &str, created: &str, exp: Option<&str>, max: Option<i64>, uses: i64) -> InviteLink {
        InviteLink { code: code.into(), url: String::new(), expires_at: exp.map(str::to_owned), max_uses: max, uses, created_at: Some(created.into()) }
    }

    #[test]
    fn newest_usable_invite_skips_dead_ones() {
        let now = cl_crypto::time::parse_iso_ms("2026-11-13T12:00:00.000Z").unwrap();
        let list = vec![
            inv("old", "2026-11-01T00:00:00.000Z", None, None, 0),
            inv("expired", "2026-11-12T00:00:00.000Z", Some("2026-11-12T06:00:00.000Z"), None, 0),
            inv("full", "2026-11-12T01:00:00.000Z", None, Some(3), 3),
            inv("live", "2026-11-10T00:00:00.000Z", Some("2026-11-20T00:00:00.000Z"), Some(5), 1),
        ];
        assert_eq!(newest_usable_invite(&list, now).unwrap().code, "live");
        assert_eq!(newest_usable_invite(&list[1..3], now), None);
        assert_eq!(newest_usable_invite(&[], now), None);
    }

    #[test]
    fn bytes_and_dates_format_like_desktop() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(25 * MB), "25 MB");
        assert_eq!(format_bytes(5 * MB), "5.0 MB");
        assert_eq!(format_bytes(3 * GB), "3.0 GB");
        assert_eq!(format_date("2026-10-12T08:30:00.000Z").as_deref(), Some("Oct 12, 2026"));
        assert_eq!(format_date("2024-02-29T23:59:59.000Z").as_deref(), Some("Feb 29, 2024"));
        assert_eq!(format_date("2026-01-01T00:00:00.000Z").as_deref(), Some("Jan 1, 2026"));
        assert_eq!(format_date("nope"), None);
    }

    fn status(state: &str, audience: &str) -> StorageStatus {
        StorageStatus { server_id: "s".into(), audience: audience.into(), state: state.into(), notice_id: Some("n1".into()), dismissible: matches!(state, "pruned" | "resolved"), ..Default::default() }
    }
    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn storage_banner_audience_x_state_matrix() {
        // ok / no notice id: nothing
        assert!(storage_banner(&status("ok", "owner"), "Srv", &[], NOW).is_none());
        let mut no_id = status("grace", "owner"); no_id.notice_id = None;
        assert!(storage_banner(&no_id, "Srv", &[], NOW).is_none());

        // grace, owner: urgency by days, transfer + resubscribe, "no Pro members" flag
        let mut g = status("grace", "owner");
        g.days_left = Some(12); g.grace_deadline = Some("2026-11-25T00:00:00.000Z".into()); g.pro_member_count = Some(0);
        let b = storage_banner(&g, "Srv", &[], NOW).unwrap();
        assert_eq!((b.tone.as_str(), b.lead.as_str()), ("amber", "12 days left:"));
        assert_eq!(b.actions, vec!["transfer", "resubscribe"]);
        assert!(b.no_pro_members);
        assert!(b.text.contains("Srv will be trimmed to 25 MB on Nov 25, 2026."));
        g.days_left = Some(3); assert_eq!(storage_banner(&g, "Srv", &[], NOW).unwrap().tone, "red");
        g.days_left = Some(30); assert_eq!(storage_banner(&g, "Srv", &[], NOW).unwrap().tone, "calm");
        g.days_left = Some(0); assert_eq!(storage_banner(&g, "Srv", &[], NOW).unwrap().lead, "Trimming soon:");
        g.days_left = Some(1); assert_eq!(storage_banner(&g, "Srv", &[], NOW).unwrap().lead, "1 day left:");

        // grace, manager / member
        let mut m = status("grace", "manager"); m.days_left = Some(5);
        assert_eq!(storage_banner(&m, "Srv", &[], NOW).unwrap().actions, vec!["learn_more"]);
        let mut mem = status("grace", "member"); mem.grace_deadline = Some("2026-11-25T00:00:00.000Z".into()); mem.days_left = Some(5);
        let b = storage_banner(&mem, "Srv", &[], NOW).unwrap();
        assert_eq!((b.tone.as_str(), b.lead.as_str()), ("neutral", ""));
        assert!(b.text.contains("On Nov 25, 2026, its oldest custom emojis"));

        // pending: owner only
        let mut p = status("pending", "owner"); p.pro_ends_at = Some("2026-12-01T00:00:00.000Z".into()); p.usage_bytes = Some(40 * MB);
        let b = storage_banner(&p, "Srv", &[], NOW).unwrap();
        assert_eq!(b.lead, "Your Pro plan ends Dec 1, 2026.");
        assert!(b.text.contains("uses 40 MB of storage, more than the free 25 MB"));
        assert_eq!(b.actions, vec!["keep_pro", "learn_more"]);
        p.audience = "manager".into(); assert!(storage_banner(&p, "Srv", &[], NOW).is_none());

        // pruned: summary for owner/manager, neutral for members
        let mut pr = status("pruned", "owner"); pr.pruned_at = Some("2026-11-10T00:00:00.000Z".into()); pr.emojis_deleted = 3; pr.saves_removed = 1;
        assert_eq!(storage_banner(&pr, "Srv", &[], NOW).unwrap().text, "We trimmed Srv to 25 MB on Nov 10, 2026: removed 3 emojis and 1 saved message.");
        pr.audience = "member".into();
        assert!(storage_banner(&pr, "Srv", &[], NOW).unwrap().text.starts_with("Srv was trimmed to 25 MB on Nov 10, 2026."));

        // resolved: owner/manager only; dismissal honoured for dismissible notices only
        let mut r = status("resolved", "owner"); r.resolved_reason = Some("owner_pro".into());
        assert_eq!(storage_banner(&r, "Srv", &[], NOW).unwrap().text, "you have Pro again, so nothing in Srv will be removed.");
        assert!(storage_banner(&r, "Srv", &["n1".into()], NOW).is_none(), "dismissed");
        r.audience = "member".into(); assert!(storage_banner(&r, "Srv", &[], NOW).is_none());
        let mut gd = status("grace", "owner"); gd.days_left = Some(9);
        assert!(storage_banner(&gd, "Srv", &["n1".into()], NOW).is_some(), "a running countdown can't be dismissed");
    }

    #[test]
    fn storage_status_parses_the_audience_payload() {
        let v = json!({ "server_id": "s1", "audience": "owner", "state": "grace", "usage_bytes": 31_457_280u64, "limit_bytes": 26_214_400u64,
            "days_left": 12, "grace_deadline": "2026-11-25T00:00:00.000Z", "transfer": { "pro_member_count": 2, "pro_member_ids": ["u1", "u2"] },
            "prune_summary": { "emojis_deleted": 4, "saves_removed": 7 }, "notice_id": "abc", "dismissible": false });
        let st = parse_storage_status("fallback", &v);
        assert_eq!((st.server_id.as_str(), st.audience.as_str(), st.state.as_str()), ("s1", "owner", "grace"));
        assert_eq!((st.usage_bytes, st.days_left, st.pro_member_count, st.emojis_deleted, st.saves_removed), (Some(31_457_280), Some(12), Some(2), 4, 7));
        assert_eq!(st.pro_member_ids, vec!["u1".to_string(), "u2".to_string()]);
        // a member's payload has no usage, no transfer block
        let m = parse_storage_status("s2", &json!({ "audience": "member", "state": "ok" }));
        assert_eq!((m.server_id.as_str(), m.usage_bytes, m.pro_member_count), ("s2", None, None));
    }

    #[test]
    fn deep_links_yield_invite_codes() {
        assert_eq!(deep_link_invite_code("cipherline://invite/Kk3Qm9ZEE_U").as_deref(), Some("Kk3Qm9ZEE_U"));
        assert_eq!(deep_link_invite_code("https://cipherline.chat/invite/abc-123").as_deref(), Some("abc-123"));
        assert_eq!(deep_link_invite_code("HTTPS://Cipherline.chat/invite/AbC?x=1").as_deref(), Some("AbC"));
        assert_eq!(deep_link_invite_code("https://www.cipherline.chat/invite/abc/").as_deref(), Some("abc"));
        assert_eq!(deep_link_invite_code("https://cipherline.chat/ref/ABC"), None);
        assert_eq!(deep_link_invite_code("https://evil.example/invite/abc"), None);
        assert_eq!(deep_link_invite_code("https://cipherline.chat.evil.com/invite/abc"), None);
        assert_eq!(deep_link_invite_code("cipherline://invite/"), None);
        assert_eq!(deep_link_invite_code("cipherline://invite/a%2Fb"), None);
    }

    #[test]
    fn invite_parse_builds_the_link() {
        let i = parse_invite(&json!({ "code": "Kk3Qm9ZEE_U", "expires_at": null, "max_uses": 10, "uses": 2, "created_at": "2026-11-13T00:00:00.000Z" })).unwrap();
        assert_eq!(i.url, "https://cipherline.chat/invite/Kk3Qm9ZEE_U");
        assert_eq!((i.max_uses, i.uses, i.expires_at), (Some(10), 2, None));
        assert!(parse_invite(&json!({ "uses": 1 })).is_none());
    }

    #[test]
    fn ids_that_would_break_a_path_are_refused() {
        assert!(valid_id("3b81b51b-6ea0-43e6-9873-0b310ae4db1a"));
        assert!(!valid_id(""));
        assert!(!valid_id("a/b"));
        assert!(!valid_id("a?x=1"));
        assert!(need_id("../x").is_err());
    }

    // ── engine-level: rail persistence, local clean-up, removal event ──

    use crate::engine::{keys as k, EngineConfig};
    use crate::servers::{Channel, Server, ServerLayout};

    fn engine(ids: &[&str]) -> std::sync::Arc<Engine> {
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
        e.with_store(|s| { repo::meta_set(s.conn(), k::USER_ID, "me").unwrap(); repo::meta_set(s.conn(), k::DEVICE_ID, "dev").unwrap(); });
        let list: Vec<Server> = ids.iter().map(|id| Server { server_id: (*id).into(), name: format!("Srv {id}"), owner_user_id: Some("someone".into()), ..Default::default() }).collect();
        e.cache_put_pub("servers_cache_v1", &list).unwrap();
        e
    }

    fn keys(e: &Engine) -> Vec<String> { e.rail_layout().items.iter().map(|i| i.key()).collect() }

    #[test]
    fn rail_edits_persist_and_reconcile_against_the_server_list() {
        let e = engine(&["a", "b", "c"]);
        assert_eq!(keys(&e), vec!["srv:a", "srv:b", "srv:c"]);
        e.rail_move_by("srv:c", -2).unwrap();
        assert_eq!(keys(&e), vec!["srv:c", "srv:a", "srv:b"]);
        e.rail_group("a", "b").unwrap();
        assert_eq!(e.rail_layout().items.len(), 2);
        // a new server joins at the end; a vanished one drops (the folder dissolves)
        e.cache_put_pub("servers_cache_v1", &vec![Server { server_id: "c".into(), ..Default::default() }, Server { server_id: "a".into(), ..Default::default() }, Server { server_id: "d".into(), ..Default::default() }]).unwrap();
        assert_eq!(keys(&e), vec!["srv:c", "srv:a", "srv:d"]);
        // reading never persisted that reconcile: b comes back where it was if it returns
        e.cache_put_pub("servers_cache_v1", &vec![Server { server_id: "c".into(), ..Default::default() }, Server { server_id: "a".into(), ..Default::default() }, Server { server_id: "b".into(), ..Default::default() }]).unwrap();
        assert_eq!(e.rail_layout().items.len(), 2, "c + the a/b folder");
    }

    #[test]
    fn rail_drops_apply_desktop_rules_and_persist() {
        let e = engine(&["a", "b", "c", "d"]);
        // a held on c (merge armed) → a folder in c's slot
        assert!(e.rail_apply_drop("srv:a", Some("srv:c"), true, true).unwrap());
        let l = e.rail_layout();
        let fid = match &l.items[1] { rail::RailItem::Folder(f) => { assert_eq!(f.server_ids, vec!["c", "a"]); f.id.clone() } x => panic!("{x:?}") };
        // d dropped before the folder's member a (inside the expanded folder) → joins at that slot
        assert!(e.rail_apply_drop("srv:d", Some("fsrv:a"), false, false).unwrap());
        assert!(matches!(&e.rail_layout().items[1], rail::RailItem::Folder(f) if f.server_ids == vec!["c", "d", "a"]));
        // a member dragged out next to b
        assert!(e.rail_apply_drop("fsrv:c", Some("srv:b"), false, false).unwrap());
        assert_eq!(keys(&e), vec!["srv:c", "srv:b", format!("fld:{fid}").as_str()]);
        // a no-op / nonsense drop changes nothing and says so
        assert!(!e.rail_apply_drop("srv:b", Some("srv:b"), true, true).unwrap());
        assert!(!e.rail_apply_drop("fld:nope", Some("srv:b"), true, false).unwrap());
        // persisted in desktop's v2 form
        let saved: serde_json::Value = serde_json::from_str(&e.setting(RAIL_SETTING).unwrap()).unwrap();
        assert_eq!(saved["v"], 2);
    }

    #[test]
    fn leaving_forgets_the_server_everywhere_local() {
        let e = engine(&["a", "b", "c"]);
        e.rail_group("a", "b").unwrap();
        e.cache_put_pub("server_layout_v1:a", &ServerLayout { categories: vec![], channels: vec![Channel { channel_id: "ch".into(), server_id: "a".into(), kind: "text".into(), ..Default::default() }], ..Default::default() }).unwrap();
        e.set_setting("notif.server.a", Some("none")).unwrap();
        e.set_setting("servers.last_selected", Some("a")).unwrap();
        e.forget_server_local("a");
        assert!(e.servers().unwrap().iter().all(|s| s.server_id != "a"));
        assert!(e.server_layout("a").is_none());
        assert_eq!(e.setting("notif.server.a"), None);
        assert_eq!(e.setting("servers.last_selected"), None);
        // the b/a folder dissolved in the saved layout, so a re-join lands at the end
        let saved = rail::parse_str(&e.setting(RAIL_SETTING).unwrap());
        assert!(!rail::flatten_server_ids(&saved).contains(&"a".to_string()));
        assert_eq!(saved.items.len(), 2);
    }

    #[tokio::test]
    async fn the_owner_cannot_leave() {
        let e = engine(&["a"]);
        e.cache_put_pub("servers_cache_v1", &vec![Server { server_id: "a".into(), owner_user_id: Some("me".into()), ..Default::default() }]).unwrap();
        assert!(e.is_server_owner("a"));
        let err = e.leave_server("a").await.unwrap_err().to_string();
        assert!(err.contains("Owner"), "{err}");
        // and nothing was dropped locally
        assert!(e.servers().unwrap().iter().any(|s| s.server_id == "a"));
    }

    #[tokio::test]
    async fn destructive_calls_demand_a_password_and_a_member() {
        let e = engine(&["a"]);
        assert!(e.delete_server_owned("a", "").await.is_err());
        assert!(e.transfer_server_owner("a", "u1", "").await.is_err());
        assert!(e.transfer_server_owner("a", "../x", "pw").await.is_err());
        assert!(e.create_server("x").await.is_err(), "too short, refused before any request");
    }

    #[test]
    fn server_removed_event_cleans_up_and_tells_the_ui() {
        let e = engine(&["a", "b"]);
        let mut rx = e.subscribe();
        // inside a runtime-less test `on_server_life_event` still emits; the refresh spawn needs a runtime, so use one
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            assert!(e.on_server_life_event("server:removed", &json!({ "server_id": "a", "reason": "ban" })));
        });
        assert!(e.servers().unwrap().iter().all(|s| s.server_id != "a"));
        let mut saw = None;
        while let Ok(ev) = rx.try_recv() { if let EngineEvent::ServerRemoved { server_id, server_name, reason } = ev { saw = Some((server_id, server_name, reason)); } }
        assert_eq!(saw, Some(("a".into(), "Srv a".into(), "ban".into())));
        // an unknown reason is not echoed back as one of ours
        rt.block_on(async { e.on_server_life_event("server:removed", &json!({ "server_id": "b", "reason": "<script>" })); });
        let mut r = None;
        while let Ok(ev) = rx.try_recv() { if let EngineEvent::ServerRemoved { reason, .. } = ev { r = Some(reason); } }
        assert_eq!(r.as_deref(), Some("removed"));
    }
}
