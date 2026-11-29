//! The signed-in user's own presence and picture — desktop `useUserStatus` / `userStatusModel` /
//! `customStatus.ts` (status + custom status, `PATCH /auth/status`), `presence:idle`, and
//! `ProfilePane`'s avatar / banner upload (`avatarUpload.ts`: encrypt on device, upload the
//! ciphertext, hand the key to the server's key store, then `PATCH /auth/profile`).
//!
//! The server enforces every rule here independently (expiry is applied on every read there);
//! this mirrors them for immediate feedback only.
use cl_crypto::blob;
use cl_crypto::encoding::b64;
use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::{Result, SyncError};

/// Mirrors the API DTO (`CUSTOM_STATUS_TEXT_MAX`).
pub const CUSTOM_STATUS_TEXT_MAX: usize = 100;
/// Desktop `IMAGE_MAX_BYTES` — the largest picture the picker accepts.
pub const IMAGE_MAX_BYTES: usize = 10 * 1024 * 1024;
const MINUTE_MS: i64 = 60_000;

/// What the user chose (the server's truth, `GET /auth/me`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnStatus {
    /// online · away · dnd · offline ("Invisible").
    pub status: String,
    pub text: Option<String>,
    pub emoji: Option<String>,
    /// ISO instant the custom status clears; `None` = never.
    pub expires_at: Option<String>,
}

/// Desktop `CLEAR_AFTER_OPTIONS` (id, label).
pub const CLEAR_AFTER: [(&str, &str); 5] =
    [("never", "Don’t clear"), ("30m", "30 minutes"), ("1h", "1 hour"), ("4h", "4 hours"), ("today", "Today")];

/// Desktop `expiresAtFor`: the instant (ms since epoch) a status picked now should clear.
/// `end_of_today_ms` is the end of the viewer's LOCAL day (the server only ever sees an instant).
pub fn clear_after_ms(option: &str, now_ms: i64, end_of_today_ms: i64) -> Option<i64> {
    match option {
        "30m" => Some(now_ms + 30 * MINUTE_MS),
        "1h" => Some(now_ms + 60 * MINUTE_MS),
        "4h" => Some(now_ms + 240 * MINUTE_MS),
        "today" => Some(end_of_today_ms),
        _ => None,
    }
}

/// Is a stored expiry (ISO) behind `now_ms`? An unparseable one counts as not expired.
pub fn is_expired(expires_at: Option<&str>, now_ms: i64) -> bool {
    expires_at.and_then(cl_crypto::time::parse_iso_ms).is_some_and(|t| t <= now_ms)
}

fn iso_from_ms(ms: i64) -> String {
    cl_crypto::time::to_iso(ms)
}

/// The status line's text, checked like the API DTO (`Status text cannot be only spaces.`, no
/// control / format characters, ≤ 100 chars). `Ok(None)` clears it.
pub fn validate_status_text(text: &str) -> std::result::Result<Option<String>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    if text.trim().is_empty() {
        return Err("Status text cannot be only spaces.".into());
    }
    if text.chars().any(|c| c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}')) {
        return Err("Status text cannot contain control characters.".into());
    }
    if text.chars().count() > CUSTOM_STATUS_TEXT_MAX {
        return Err(format!("Keep it under {CUSTOM_STATUS_TEXT_MAX} characters."));
    }
    Ok(Some(text.to_owned()))
}

/// Pick the idle threshold (minutes) from the saved setting: one of the offered choices, else 5.
pub fn idle_minutes(saved: Option<&str>) -> u32 {
    saved.and_then(|s| s.trim().parse::<f64>().ok()).map(|f| f as u32).filter(|m| [1, 2, 5, 10, 15, 30].contains(m)).unwrap_or(5)
}

fn parse_own(v: &Value) -> OwnStatus {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned).filter(|x| !x.is_empty());
    // `chosen_status` is the stored choice; `status` is what is published (an auto-away shows
    // as 'away' there), so the picker shows the choice.
    let status = s("chosen_status").or_else(|| s("status")).filter(|x| matches!(x.as_str(), "online" | "away" | "dnd" | "offline")).unwrap_or_else(|| "online".into());
    let expires_at = s("custom_status_expires_at");
    let gone = is_expired(expires_at.as_deref(), cl_net::api::now_ms());
    let (text, emoji) = if gone { (None, None) } else { (s("custom_status_text"), s("custom_status_emoji")) };
    let expires_at = if gone || (text.is_none() && emoji.is_none()) { None } else { expires_at };
    OwnStatus { status, text, emoji, expires_at }
}

/// Which picture slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageKind {
    Avatar,
    Banner,
}

/// Desktop `ALLOWED_IMAGE_MIME_TYPES`, validated from the bytes' own signature (never the name).
pub fn sniff_image_mime(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

impl Engine {
    /// `GET /auth/me`: the status choice, custom status and its expiry.
    pub async fn own_status(&self) -> Result<OwnStatus> {
        let me: Value = self.api.request(cl_net::reqwest::Method::GET, "/auth/me", None::<&()>, true).await?;
        let o = parse_own(&me);
        let changed = self.own_status_cached().status != o.status;
        let _ = self.with_store(|s| repo::meta_set(s.conn(), "own_status", &json!({ "status": o.status, "text": o.text, "emoji": o.emoji, "expires_at": o.expires_at }).to_string()));
        // Member lists / DM rows draw your own dot from this cache: redraw when it moved (e.g. set on another device).
        if changed { self.emit(crate::engine::EngineEvent::FriendsChanged); }
        Ok(o)
    }

    /// The last status this device saw (store cache) so the avatar dot is right instantly.
    pub fn own_status_cached(&self) -> OwnStatus {
        let raw = self.with_read(|s| repo::meta_get(s.conn(), "own_status")).ok().flatten();
        let Some(v) = raw.and_then(|r| serde_json::from_str::<Value>(&r).ok()) else { return OwnStatus { status: "online".into(), ..Default::default() } };
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let expires_at = s("expires_at");
        let gone = is_expired(expires_at.as_deref(), cl_net::api::now_ms());
        OwnStatus { status: s("status").unwrap_or_else(|| "online".into()), text: if gone { None } else { s("text") }, emoji: if gone { None } else { s("emoji") }, expires_at: if gone { None } else { expires_at } }
    }

    /// Desktop `pushStatus`: `PATCH /auth/status`. `expires_at_ms`: `Some(Some(t))` clears the
    /// custom status at `t`, `Some(None)` never, `None` leaves the stored expiry alone. The game is
    /// not mentioned (a phone never detects one), so a desktop's stays.
    pub async fn set_own_status(&self, status: &str, text: Option<&str>, emoji: Option<&str>, expires_at_ms: Option<Option<i64>>) -> Result<OwnStatus> {
        if !matches!(status, "online" | "away" | "dnd" | "offline") {
            return Err(SyncError::State("Pick a status.".into()));
        }
        let text = validate_status_text(text.unwrap_or("")).map_err(SyncError::State)?;
        let emoji = emoji.filter(|e| !e.is_empty() && e.chars().count() <= 40).map(str::to_owned);
        let mut body = json!({ "status": status, "custom_status_text": text, "custom_status_emoji": emoji });
        // An expiry already behind us means the status is over: send it cleared (desktop does the same).
        let now = cl_net::api::now_ms();
        match expires_at_ms {
            Some(Some(t)) if t <= now => { body["custom_status_text"] = Value::Null; body["custom_status_emoji"] = Value::Null; body["custom_status_expires_at"] = Value::Null; }
            Some(Some(t)) if text.is_some() || emoji.is_some() => body["custom_status_expires_at"] = iso_from_ms(t).into(),
            Some(_) => body["custom_status_expires_at"] = Value::Null,
            None => {}
        }
        let v: Value = self.api.request(cl_net::reqwest::Method::PATCH, "/auth/status", Some(&body), true).await.map_err(|e| {
            let m = e.to_string();
            SyncError::State(if m.is_empty() { "Couldn’t save your status.".into() } else { m })
        })?;
        let o = OwnStatus {
            status: v.get("status").and_then(Value::as_str).unwrap_or(status).to_owned(),
            text: v.get("custom_status_text").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned),
            emoji: v.get("custom_status_emoji").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned),
            expires_at: v.get("custom_status_expires_at").and_then(Value::as_str).map(str::to_owned),
        };
        let _ = self.with_store(|s| repo::meta_set(s.conn(), "own_status", &json!({ "status": o.status, "text": o.text, "emoji": o.emoji, "expires_at": o.expires_at }).to_string()));
        self.emit(crate::engine::EngineEvent::FriendsChanged);
        Ok(o)
    }

    /// `presence:idle {idle}` — this connection is (no longer) away. The server decides 'away'
    /// across all of the user's devices, so a phone in use keeps a desktop left idle at home from
    /// marking the person away.
    ///
    /// presence-wake: ignored while the app is off screen. "Idle" is a claim about a person at the screen; a backgrounded phone has no one
    /// there, and an idle report from a process that a push woke (the idle timer keeps running, a stale `idle = true` is re-sent on every
    /// connect) is exactly how a phone nobody touched showed as "away on mobile". The foreground return re-announces (`false`).
    pub fn report_idle(&self, idle: bool) {
        if self.in_background.load(std::sync::atomic::Ordering::Relaxed) { return }
        if let Some(g) = self.gateway.lock().unwrap().as_ref() {
            g.send("presence:idle", json!({ "idle": idle }));
        }
    }

    /// Desktop `saveImage`: encrypt `bytes` here (AES-256-GCM, fresh key), upload the ciphertext,
    /// put the key in the server's key store (friends fetch it on demand), then point the profile
    /// at the new attachment. Returns the attachment id.
    pub async fn set_profile_image(&self, kind: ImageKind, bytes: Vec<u8>) -> Result<String> {
        if bytes.is_empty() || bytes.len() > IMAGE_MAX_BYTES {
            return Err(SyncError::State(format!("File is {:.1} MB. Maximum is {} MB.", bytes.len() as f64 / 1_048_576.0, IMAGE_MAX_BYTES / 1_048_576)));
        }
        let Some(mime) = sniff_image_mime(&bytes) else { return Err(SyncError::State("Use JPG, PNG, WEBP, or GIF.".into())) };
        // Explicit images (D3a): a picture everyone sees is refused at Porn + Hentai >= 0.6, on this device, before anything is uploaded.
        self.explicit_identity_gate(&bytes).await?;
        let fail = |what: &str| SyncError::State(format!("Your {what} could not be uploaded. Try again."));
        let what = if kind == ImageKind::Avatar { "avatar" } else { "banner" };
        let key = blob::generate_file_key();
        let iv = blob::generate_iv();
        let ct = tokio::task::spawn_blocking({ let k = key.clone(); move || blob::seal(k.as_ref(), &iv, &bytes) })
            .await.map_err(|e| SyncError::State(e.to_string()))?.map_err(|e| SyncError::Crypto(e.to_string()))?;
        let init: Value = self.api.request(cl_net::reqwest::Method::POST, "/attachments/initiate", Some(&json!({ "size_bytes": ct.len(), "mime_type": mime })), true).await.map_err(|_| fail(what))?;
        let (att, url) = (init.get("attachment_id").and_then(Value::as_str), init.get("upload_url").and_then(Value::as_str));
        let (Some(att), Some(url)) = (att, url) else { return Err(fail(what)) };
        self.api.put_blob(url, mime, ct.clone(), |_| {}).await.map_err(|_| fail(what))?;
        let (kb, nb) = (b64(key.as_ref()), b64(&iv));
        let _: Value = self.api.request(cl_net::reqwest::Method::PATCH, &format!("/attachments/{att}/key"), Some(&json!({ "file_key_b64": kb, "file_nonce_b64": nb })), true).await.map_err(|_| fail(what))?;
        let field = if kind == ImageKind::Avatar { "avatar_url" } else { "banner_url" };
        let _: Value = self.api.request(cl_net::reqwest::Method::PATCH, "/auth/profile", Some(&json!({ field: att })), true).await.map_err(|_| fail(what))?;
        // Show it at once: keep the key and the ciphertext like a downloaded picture.
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &format!("avatar_key:{att}"), &format!("{kb}.{nb}")));
        if let Some(p) = self.avatar_cache_path(att) {
            if let Some(dir) = p.parent() { let _ = tokio::fs::create_dir_all(dir).await; }
            let _ = tokio::fs::write(&p, &ct).await;
        }
        if kind == ImageKind::Avatar {
            if let Some(me) = self.user_id() {
                let _ = self.with_store(|s| repo::set_user_avatar(s.conn(), &me, Some(att)));
            }
        }
        self.emit(crate::engine::EngineEvent::FriendsChanged);
        Ok(att.to_owned())
    }

    /// Group photo (desktop `GroupSettingsModal` / `CreateGroupModal`): the same encrypt-then-upload
    /// as a profile picture, declared as a `group_icon` of this conversation so every member can
    /// fetch its key, then `PATCH /conversations/:id { avatar_attachment }`. Returns the attachment id.
    pub async fn set_group_image(&self, conversation_id: &str, bytes: Vec<u8>) -> Result<String> {
        if !crate::avatars::valid_id(conversation_id) {
            return Err(SyncError::State("no such group".into()));
        }
        if bytes.is_empty() || bytes.len() > IMAGE_MAX_BYTES {
            return Err(SyncError::State(format!("File is {:.1} MB. Maximum is {} MB.", bytes.len() as f64 / 1_048_576.0, IMAGE_MAX_BYTES / 1_048_576)));
        }
        let Some(mime) = sniff_image_mime(&bytes) else { return Err(SyncError::State("Use JPG, PNG, WEBP, or GIF.".into())) };
        self.explicit_identity_gate(&bytes).await?;
        let fail = || SyncError::State("The group photo could not be uploaded. Try again.".into());
        let key = blob::generate_file_key();
        let iv = blob::generate_iv();
        let ct = tokio::task::spawn_blocking({ let k = key.clone(); move || blob::seal(k.as_ref(), &iv, &bytes) })
            .await.map_err(|e| SyncError::State(e.to_string()))?.map_err(|e| SyncError::Crypto(e.to_string()))?;
        let init: Value = self.api.request(cl_net::reqwest::Method::POST, "/attachments/initiate",
            Some(&json!({ "size_bytes": ct.len(), "mime_type": mime, "conversation_id": conversation_id, "purpose": "group_icon" })), true).await.map_err(|_| fail())?;
        let (att, url) = (init.get("attachment_id").and_then(Value::as_str), init.get("upload_url").and_then(Value::as_str));
        let (Some(att), Some(url)) = (att, url) else { return Err(fail()) };
        self.api.put_blob(url, mime, ct.clone(), |_| {}).await.map_err(|_| fail())?;
        let (kb, nb) = (b64(key.as_ref()), b64(&iv));
        let _: Value = self.api.request(cl_net::reqwest::Method::PATCH, &format!("/attachments/{att}/key"), Some(&json!({ "file_key_b64": kb, "file_nonce_b64": nb })), true).await.map_err(|_| fail())?;
        let _: Value = self.api.request(cl_net::reqwest::Method::PATCH, &format!("/conversations/{conversation_id}"), Some(&json!({ "avatar_attachment": att })), true).await?;
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &format!("avatar_key:{att}"), &format!("{kb}.{nb}")));
        if let Some(p) = self.avatar_cache_path(att) {
            if let Some(dir) = p.parent() { let _ = tokio::fs::create_dir_all(dir).await; }
            let _ = tokio::fs::write(&p, &ct).await;
        }
        self.emit(crate::engine::EngineEvent::ConversationsChanged);
        Ok(att.to_owned())
    }

    /// Remove the avatar / banner (`avatar_url: ''`).
    pub async fn remove_profile_image(&self, kind: ImageKind) -> Result<()> {
        let field = if kind == ImageKind::Avatar { "avatar_url" } else { "banner_url" };
        let _: Value = self.api.request(cl_net::reqwest::Method::PATCH, "/auth/profile", Some(&json!({ field: "" })), true).await?;
        if kind == ImageKind::Avatar {
            if let Some(me) = self.user_id() {
                let _ = self.with_store(|s| repo::set_user_avatar(s.conn(), &me, None));
            }
        }
        self.emit(crate::engine::EngineEvent::FriendsChanged);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_after_matches_desktop() {
        let now = 1_000_000;
        assert_eq!(clear_after_ms("never", now, 9), None);
        assert_eq!(clear_after_ms("30m", now, 9), Some(now + 1_800_000));
        assert_eq!(clear_after_ms("1h", now, 9), Some(now + 3_600_000));
        assert_eq!(clear_after_ms("4h", now, 9), Some(now + 14_400_000));
        assert_eq!(clear_after_ms("today", now, 9), Some(9));
    }

    #[test]
    fn status_text_rules() {
        assert_eq!(validate_status_text(""), Ok(None));
        assert!(validate_status_text("   ").is_err());
        assert!(validate_status_text("a\u{202E}b").is_err());
        assert!(validate_status_text("tab\there").is_err());
        assert!(validate_status_text(&"x".repeat(101)).is_err());
        assert_eq!(validate_status_text(&"x".repeat(100)).unwrap().unwrap().len(), 100);
        assert_eq!(validate_status_text("in a meeting").unwrap().as_deref(), Some("in a meeting"));
    }

    #[test]
    fn idle_minutes_snaps_to_choices() {
        assert_eq!(idle_minutes(None), 5);
        assert_eq!(idle_minutes(Some("10")), 10);
        assert_eq!(idle_minutes(Some("7")), 5);
        assert_eq!(idle_minutes(Some("junk")), 5);
    }

    #[test]
    fn own_status_prefers_the_choice_and_drops_an_expired_custom_status() {
        let o = parse_own(&json!({ "status": "away", "chosen_status": "dnd", "custom_status_text": "heads down", "custom_status_emoji": "🔥" }));
        assert_eq!((o.status.as_str(), o.text.as_deref(), o.emoji.as_deref()), ("dnd", Some("heads down"), Some("🔥")));
        let gone = parse_own(&json!({ "status": "online", "custom_status_text": "old", "custom_status_expires_at": "2020-01-01T00:00:00.000Z" }));
        assert_eq!((gone.text, gone.emoji), (None, None));
        assert_eq!(parse_own(&json!({ "status": "hacked" })).status, "online");
    }

    #[test]
    fn image_signatures() {
        assert_eq!(sniff_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_image_mime(b"GIF89a...."), Some("image/gif"));
        assert_eq!(sniff_image_mime(b"RIFFxxxxWEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_image_mime(b"<svg xmlns"), None);
    }
}
