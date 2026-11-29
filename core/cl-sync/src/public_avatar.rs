//! The public profile picture — desktop `utils/publicAvatar.ts` + `hooks/usePublicAvatarSync.ts`.
//!
//! The ONE profile image that is not end-to-end encrypted (owner decision 2026-10-06): besides the
//! encrypted avatar, the same cropped image goes up in plaintext to `PUT /users/me/public-avatar`
//! (`?source=<encrypted avatar attachment id>`), where the server re-encodes it (256x256 WebP, all
//! metadata stripped) for the public invite / referral page. Only the image bytes and that id are
//! sent. A removed avatar needs no call (`PATCH /auth/profile` clears the public copy server-side);
//! the startup self-heal ([`Engine::public_avatar_sync_action`]) covers avatars set from a client that
//! does not publish and a copy left behind.
//!
//! The caller supplies a still (first frame, at most [`STILL_MAX_PX`] on the long side) for an
//! animated or oversized avatar — drawing it is platform work; the rules and the wire are here.
use serde_json::Value;

use crate::engine::Engine;
use crate::own_profile::sniff_image_mime;
use crate::{Result, SyncError};

/// Server-side cap (`PUBLIC_AVATAR_MAX_INPUT_BYTES`).
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
/// Longest side of the still sent for an animated / oversized avatar.
pub const STILL_MAX_PX: u32 = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action { None, Upload, Remove }

/// What the sync should do given the profile's current encrypted avatar id and the server's record
/// of the public copy (desktop `decidePublicAvatarAction`):
/// avatar set + copy missing or made from another avatar → upload; no avatar + a copy exists → remove.
pub fn decide(avatar: Option<&str>, exists: bool, source: Option<&str>) -> Action {
    match avatar.filter(|a| !a.is_empty()) {
        Some(cur) => if exists && source == Some(cur) { Action::None } else { Action::Upload },
        None => if exists { Action::Remove } else { Action::None },
    }
}

impl Engine {
    /// `GET /users/me/public-avatar`, then decide. A stale copy with no avatar is deleted here
    /// (returns `Remove`); `Upload` means the caller should read its decrypted avatar and call
    /// [`Engine::publish_public_avatar`]. Fail-soft callers ignore errors.
    pub async fn public_avatar_sync_action(&self, avatar: Option<&str>) -> Result<Action> {
        let st: Value = self.api.request(cl_net::reqwest::Method::GET, "/users/me/public-avatar", None::<&()>, true).await?;
        let exists = st.get("exists").and_then(Value::as_bool).unwrap_or(false);
        let source = st.get("source").and_then(Value::as_str);
        let a = decide(avatar, exists, source);
        if a == Action::Remove {
            let _: Value = self.api.request(cl_net::reqwest::Method::DELETE, "/users/me/public-avatar", None::<&()>, true).await?;
        }
        Ok(a)
    }

    /// `PUT /users/me/public-avatar?source=<id>` with the plaintext (still) image.
    pub async fn publish_public_avatar(&self, source: &str, image: Vec<u8>) -> Result<()> {
        if !crate::avatars::valid_id(source) { return Err(SyncError::State("no such avatar".into())); }
        if image.is_empty() || image.len() > MAX_BYTES { return Err(SyncError::State("The public copy of the avatar is too large.".into())); }
        let Some(mime) = sniff_image_mime(&image) else { return Err(SyncError::State("Use JPG, PNG, WEBP, or GIF.".into())) };
        let _: Value = self.api.put_bytes(&format!("/users/me/public-avatar?source={source}"), mime, image).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_matches_desktop() {
        assert_eq!(decide(Some("a"), true, Some("a")), Action::None);
        assert_eq!(decide(Some("a"), true, Some("b")), Action::Upload);
        assert_eq!(decide(Some("a"), true, None), Action::Upload);
        assert_eq!(decide(Some("a"), false, None), Action::Upload);
        assert_eq!(decide(None, true, Some("a")), Action::Remove);
        assert_eq!(decide(Some(""), true, Some("a")), Action::Remove);
        assert_eq!(decide(None, false, None), Action::None);
    }
}
