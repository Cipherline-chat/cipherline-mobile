//! Role ICONS (desktop `utils/roleStyle.ts` `roleIconOf` / `getTopIconRole`, `RoleIconBadge`, `RoleIconPicker`,
//! `roleIconPickerModel.ts`; API `RolesService.setRoleIcon / clearRoleIcon`, `UpdateRoleDto.icon_emoji`).
//!
//! A role carries at most one icon: a single unicode emoji (`icon_emoji`) or an uploaded image
//! (`icon_attachment_id` + `icon_key_b64` + `icon_nonce_b64`: stored like a server emoji, key on the role row, 128 px).
//! A member shows the icon of the highest-position role they hold that has one ([`top_icon_role`]); one icon per member.
//! Owner decision 2026-11-22 (desktop): shown in the member list, profile role pills, role list / editor — never next to
//! message author names. A server that predates the feature sends none of the fields and every function here degrades to
//! "no icon".
//!
//! Images come through the server-emoji machinery: `POST /attachments/emoji-downloads` (accepts `role_icons/<sid>/`),
//! the CIPHERTEXT cached on disk under `<media_dir>/own/role_icons/<attachment_id>.enc`, decrypted in memory per use.
use cl_crypto::blob;
use cl_crypto::encoding::{b64, from_b64};
use cl_net::reqwest::Method;
use cl_net::NetError;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::OnceLock;
use unicode_segmentation::UnicodeSegmentation;

use crate::engine::Engine;
use crate::own_sync::emojis::sniff_mime;
use crate::own_sync::files;
use crate::server_admin::AdminRole;
use crate::server_mod::RoleRow;
use crate::{Result, SyncError};

const SUB: &str = "role_icons";
/// Desktop / API `ROLE_ICON_EMOJI_MAX_UNITS` (UTF-16 code units).
pub const ROLE_ICON_EMOJI_MAX_UNITS: usize = 32;
/// Desktop `ROLE_ICON_MAX_UPLOAD_BYTES`.
pub const ROLE_ICON_MAX_UPLOAD_BYTES: usize = 5 * 1024 * 1024;
/// A processed icon is <= 256 KiB; anything much bigger is not one.
const MAX_CIPHERTEXT: usize = 2 * 1024 * 1024;

pub const UNAVAILABLE_MESSAGE: &str = "Role icons aren't available on this Cipherline server yet.";
pub const OFFLINE_MESSAGE: &str = "Couldn't reach the server. Check your connection and try again.";
const GENERIC_MESSAGE: &str = "Could not update the role icon. Check your connection and try again.";

/// The four wire fields of a role's icon. Absent on a server that predates the feature.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RoleIconFields {
    #[serde(default)]
    pub emoji: Option<String>,
    #[serde(default)]
    pub attachment_id: Option<String>,
    #[serde(default)]
    pub key_b64: Option<String>,
    #[serde(default)]
    pub nonce_b64: Option<String>,
}

fn sv(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_owned)
}

impl RoleIconFields {
    /// From a `GET /servers/:sid/roles` row.
    pub fn from_json(r: &Value) -> Self {
        Self { emoji: sv(r, "icon_emoji"), attachment_id: sv(r, "icon_attachment_id"), key_b64: sv(r, "icon_key_b64"), nonce_b64: sv(r, "icon_nonce_b64") }
    }
}

/// What a role's icon is (desktop `RoleIcon`).
#[derive(Clone, Debug, PartialEq)]
pub enum RoleIcon {
    Emoji { emoji: String, role_name: String, role_id: String },
    Image { attachment_id: String, role_name: String, role_id: String },
}

impl RoleIcon {
    pub fn role_id(&self) -> &str {
        match self { Self::Emoji { role_id, .. } | Self::Image { role_id, .. } => role_id }
    }
    pub fn role_name(&self) -> &str {
        match self { Self::Emoji { role_name, .. } | Self::Image { role_name, .. } => role_name }
    }
    /// Desktop `RoleIconBadge` label.
    pub fn label(&self) -> String {
        format!("{} role icon", self.role_name())
    }
}

/// A role as far as icons are concerned (implemented by the members-cache row and the admin row).
pub trait IconRole {
    fn role_id(&self) -> &str;
    fn role_name(&self) -> &str;
    fn position(&self) -> i64;
    fn is_everyone(&self) -> bool;
    fn icon_fields(&self) -> &RoleIconFields;
}

impl IconRole for RoleRow {
    fn role_id(&self) -> &str { &self.role_id }
    fn role_name(&self) -> &str { &self.name }
    fn position(&self) -> i64 { self.position }
    fn is_everyone(&self) -> bool { self.is_everyone }
    fn icon_fields(&self) -> &RoleIconFields { &self.icon }
}

impl IconRole for AdminRole {
    fn role_id(&self) -> &str { &self.role_id }
    fn role_name(&self) -> &str { &self.name }
    fn position(&self) -> i64 { self.position }
    fn is_everyone(&self) -> bool { self.is_everyone }
    fn icon_fields(&self) -> &RoleIconFields { &self.icon }
}

/// Desktop `roleIconOf`: null for @everyone; the emoji when non-empty and at most 32 UTF-16 units; else an image only
/// when the attachment id, key AND nonce are all present; else none (so an emoji wins if both are somehow set).
pub fn role_icon_of<R: IconRole>(role: &R) -> Option<RoleIcon> {
    if role.is_everyone() { return None; }
    let f = role.icon_fields();
    if let Some(e) = f.emoji.as_deref().filter(|e| !e.is_empty() && e.encode_utf16().count() <= ROLE_ICON_EMOJI_MAX_UNITS) {
        return Some(RoleIcon::Emoji { emoji: e.to_owned(), role_name: role.role_name().to_owned(), role_id: role.role_id().to_owned() });
    }
    match (&f.attachment_id, &f.key_b64, &f.nonce_b64) {
        (Some(a), Some(_), Some(_)) => Some(RoleIcon::Image { attachment_id: a.clone(), role_name: role.role_name().to_owned(), role_id: role.role_id().to_owned() }),
        _ => None,
    }
}

/// Desktop `getTopIconRole`: of the roles the member holds (never @everyone) that carry an icon, the highest `position`.
/// The list is walked in order and a role replaces the best only on a STRICTLY greater position, so a tie keeps the first.
pub fn top_icon_role<'a, R: IconRole>(role_ids: &[String], roles: &'a [R]) -> Option<&'a R> {
    let mut best: Option<&R> = None;
    for r in roles {
        if r.is_everyone() || !role_ids.iter().any(|id| id == r.role_id()) { continue; }
        if role_icon_of(r).is_none() { continue; }
        if best.is_none_or(|b| r.position() > b.position()) { best = Some(r); }
    }
    best
}

/// The icon a member shows (desktop `buildMemberRoleDecor` → `.icon`).
pub fn member_icon<R: IconRole>(role_ids: &[String], roles: &[R]) -> Option<RoleIcon> {
    top_icon_role(role_ids, roles).and_then(role_icon_of)
}

// ── emoji validation (API `roleIconEmojiError`) ─────────────────────────────────────

struct Pats { allowed: Regex, picto: Regex, regional: Regex }

fn pats() -> &'static Pats {
    static P: OnceLock<Pats> = OnceLock::new();
    P.get_or_init(|| Pats {
        allowed: Regex::new(r"^[\p{Extended_Pictographic}\p{Emoji_Component}\u{200D}\u{FE0F}\u{20E3}]+$").expect("role icon regex"),
        picto: Regex::new(r"\p{Extended_Pictographic}").expect("role icon regex"),
        regional: Regex::new(r"[\x{1F1E6}-\x{1F1FF}]{2}").expect("role icon regex"),
    })
}

/// The server's single-emoji rule, checked on the phone first so a bad pick never costs a request.
/// Exactly one grapheme cluster, only emoji code points, at most 32 UTF-16 units; a bare digit / # / * is not an emoji.
pub fn role_icon_emoji_error(value: &str) -> Option<&'static str> {
    const ONE: &str = "Pick a single standard emoji.";
    if value.is_empty() { return Some(ONE); }
    if value.encode_utf16().count() > ROLE_ICON_EMOJI_MAX_UNITS { return Some(ONE); }
    if value.graphemes(true).count() != 1 { return Some(ONE); }
    let p = pats();
    if !p.allowed.is_match(value) { return Some(ONE); }
    if !p.picto.is_match(value) && !p.regional.is_match(value) && !value.contains('\u{20E3}') { return Some(ONE); }
    None
}

/// Desktop `roleIconFileError`: the pre-check on a picked image (the server re-checks both).
pub fn role_icon_file_error(mime: &str, len: usize) -> Option<&'static str> {
    if !matches!(mime, "image/png" | "image/jpeg" | "image/webp" | "image/gif") { return Some("Pick a PNG, JPEG, WebP or GIF image."); }
    if len > ROLE_ICON_MAX_UPLOAD_BYTES { return Some("That image is over 5 MB. Pick a smaller one."); }
    if len == 0 { return Some("That file is empty."); }
    None
}

// ── failure wording ─────────────────────────────────────────────────────────────────

/// A 404 / 405 from a server that has no role-icon routes (the framework's "Cannot PUT ..."), or a 400 from a server whose
/// validation refuses the unknown `icon_emoji` property: "feature not on this server", never shown raw.
fn is_missing_feature(status: u16, message: &str) -> bool {
    let m = message.trim();
    match status {
        404 | 405 => m.is_empty() || m.starts_with("Cannot ") || m.eq_ignore_ascii_case("not found") || m.eq_ignore_ascii_case("method not allowed"),
        400 => m.contains("should not exist"),
        _ => false,
    }
}

/// Our own words for a failed role-icon call (desktop `roleIconErrorMessage`, plus the route-absent case). NEVER the
/// server's raw text.
pub fn role_icon_error_message(e: &NetError) -> String {
    match e {
        NetError::Api { status, message, code, .. } => {
            if is_missing_feature(*status, message) { return UNAVAILABLE_MESSAGE.into(); }
            match code.as_deref() {
                Some("EMOJI_INVALID_IMAGE") => return "That file isn't an image we can use. Try a PNG, JPEG, WebP or GIF.".into(),
                Some("EMOJI_TOO_LARGE") => return "That image is too large, even after resizing. Try a smaller or shorter one.".into(),
                Some("ROLE_ICON_ATTACHMENT_IN_USE") => return "That image is already another role's icon. Pick it again.".into(),
                _ => {}
            }
            match *status {
                429 => "Too many changes at once. Wait a few seconds and try again.".into(),
                403 => "You can't edit this role. It must be below your highest role.".into(),
                503 => UNAVAILABLE_MESSAGE.into(),
                400 if message.contains("single emoji") => "Pick a single standard emoji.".into(),
                _ => GENERIC_MESSAGE.into(),
            }
        }
        NetError::Offline(_) | NetError::Timeout => OFFLINE_MESSAGE.into(),
        _ => GENERIC_MESSAGE.into(),
    }
}

fn nerr(e: NetError) -> SyncError {
    SyncError::State(role_icon_error_message(&e))
}

fn decrypt_icon(f: &RoleIconFields, ct: &[u8]) -> Option<Vec<u8>> {
    let (k, iv) = (from_b64(f.key_b64.as_deref()?).ok()?, from_b64(f.nonce_b64.as_deref()?).ok()?);
    let plain = blob::decrypt_blob(&k, &iv, ct).ok()?.to_vec();
    sniff_mime(&plain)?;
    Some(plain)
}

impl Engine {
    /// A role's icon fields from what this device holds (the members cache first, then the admin roles).
    pub fn role_icon_fields(&self, server_id: &str, role_id: &str) -> Option<RoleIconFields> {
        let from_members = self.members_cached(server_id).and_then(|c| c.roles.into_iter().find(|r| r.role_id == role_id)).map(|r| r.icon);
        from_members.filter(|f| f.attachment_id.is_some()).or_else(|| self.admin_roles(server_id).into_iter().find(|r| r.role_id == role_id).map(|r| r.icon))
    }

    /// One role icon image, decrypted: from the disk cache, else fetched (batched route, same as server emoji) and cached.
    /// `network = false` answers from the cache only. `None`: the role has no image icon, or it cannot be loaded (yet).
    pub async fn role_icon_image(&self, server_id: &str, role_id: &str, network: bool) -> Option<(Vec<u8>, String)> {
        let f = self.role_icon_fields(server_id, role_id)?;
        let att = f.attachment_id.clone()?;
        f.key_b64.as_ref()?; f.nonce_b64.as_ref()?;
        if let Ok(ct) = files::read_sealed(self, SUB, &att) {
            if let Some(plain) = decrypt_icon(&f, &ct) {
                let mime = sniff_mime(&plain)?;
                return Some((plain, mime.to_owned()));
            }
            files::remove(self, SUB, &att); // a bad cache entry: refetch once
        }
        if !network { return None; }
        let lock = {
            let mut locks = self.media_locks.lock().unwrap();
            locks.entry(format!("role_icon:{att}")).or_default().clone()
        };
        let _held = lock.lock().await;
        if let Ok(ct) = files::read_sealed(self, SUB, &att) {
            if let Some(plain) = decrypt_icon(&f, &ct) { let mime = sniff_mime(&plain)?; return Some((plain, mime.to_owned())); }
        }
        let urls = self.emoji_download_urls(server_id, &[att.as_str()]).await?;
        let url = urls.into_iter().find(|(a, _)| *a == att)?.1;
        let ct = self.get_capped_image_blob(&att, &url, MAX_CIPHERTEXT).await?;
        let plain = decrypt_icon(&f, &ct)?;
        let _ = files::write_sealed(self, SUB, &att, &ct); // only what decrypts to a real image is kept
        let mime = sniff_mime(&plain)?;
        Some((plain, mime.to_owned()))
    }

    /// What a successful write changed: re-read the roles (editor) and the roster (member list, profiles).
    async fn after_role_icon_write(&self, server_id: &str, old_att: Option<&str>) {
        let _ = self.refresh_admin_roles(server_id).await;
        if self.members_cached(server_id).is_some() { let _ = self.members_refresh(server_id).await; }
        let _ = self.refresh_roster(server_id, true).await;
        if let Some(a) = old_att { files::remove(self, SUB, a); }
    }

    fn editable_role(&self, server_id: &str, role_id: &str) -> Result<AdminRole> {
        let r = self.admin_roles(server_id).into_iter().find(|r| r.role_id == role_id).ok_or_else(|| SyncError::State("Role not found.".into()))?;
        if r.is_everyone { return Err(SyncError::State("The @everyone role can't have an icon.".into())); }
        Ok(r)
    }

    /// `PATCH /servers/:sid/roles/:rid { icon_emoji }`: an emoji replaces an image icon on the server.
    pub async fn set_role_icon_emoji(&self, server_id: &str, role_id: &str, emoji: &str) -> Result<()> {
        if let Some(m) = role_icon_emoji_error(emoji) { return Err(SyncError::State(m.into())); }
        let role = self.editable_role(server_id, role_id)?;
        let old = role.icon.attachment_id.clone();
        self.api.request::<Value>(Method::PATCH, &format!("/servers/{server_id}/roles/{role_id}"), Some(&json!({ "icon_emoji": emoji })), true).await.map_err(nerr)?;
        self.after_role_icon_write(server_id, old.as_deref()).await;
        Ok(())
    }

    /// Encrypt the (already positioned / cropped) image, upload it as a role-icon attachment, then
    /// `PUT /servers/:sid/roles/:rid/icon`. The server decrypts once, resizes to 128 px and re-encrypts under a fresh key.
    pub async fn set_role_icon_image(&self, server_id: &str, role_id: &str, bytes: &[u8], mime: &str) -> Result<()> {
        if let Some(m) = role_icon_file_error(mime, bytes.len()) { return Err(SyncError::State(m.into())); }
        let role = self.editable_role(server_id, role_id)?;
        self.explicit_identity_gate(bytes).await?;
        let old = role.icon.attachment_id.clone();
        let key = blob::generate_file_key();
        let (ct, iv) = blob::encrypt_blob(key.as_ref(), bytes).map_err(|e| SyncError::Crypto(e.to_string()))?;
        let init = self.api.initiate_role_icon(ct.len() as u64, mime, server_id).await.map_err(nerr)?;
        self.api.put_blob(&init.upload_url, mime, ct, |_| {}).await.map_err(nerr)?;
        let body = json!({ "attachment_id": init.attachment_id, "key_b64": b64(key.as_ref()), "nonce_b64": b64(&iv) });
        self.api.request::<Value>(Method::PUT, &format!("/servers/{server_id}/roles/{role_id}/icon"), Some(&body), true).await.map_err(nerr)?;
        self.after_role_icon_write(server_id, old.as_deref()).await;
        Ok(())
    }

    /// `DELETE /servers/:sid/roles/:rid/icon` (either kind; idempotent).
    pub async fn clear_role_icon(&self, server_id: &str, role_id: &str) -> Result<()> {
        let role = self.editable_role(server_id, role_id)?;
        let old = role.icon.attachment_id.clone();
        self.api.request::<Value>(Method::DELETE, &format!("/servers/{server_id}/roles/{role_id}/icon"), None::<&()>, true).await.map_err(nerr)?;
        self.after_role_icon_write(server_id, old.as_deref()).await;
        Ok(())
    }
}

#[cfg(test)]
#[path = "role_icon_tests.rs"]
mod tests;
