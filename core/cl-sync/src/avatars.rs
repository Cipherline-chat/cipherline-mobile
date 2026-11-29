//! Profile pictures, the way desktop loads them (`hooks/useEncryptedAvatar.ts`).
//!
//! A user's avatar is an encrypted attachment (`users.avatar_url` on the API is its id). The key
//! comes from the authorised `GET /attachments/:id/key` (`file_key_b64` + `file_nonce_b64`), the
//! ciphertext from the presigned `GET /attachments/:id/download`, and it is decrypted on this
//! device with AES-256-GCM. Like message attachments, only CIPHERTEXT is cached on disk
//! (`<media_dir>/avatars/<id>.enc`); its key lives in the encrypted database, and the image is
//! decrypted in memory each time it is needed. Nothing here ever reaches the server in the clear.
use std::path::PathBuf;

use cl_crypto::blob;
use cl_crypto::encoding::from_b64;
use cl_store::repo;
use serde_json::Value;

use crate::engine::Engine;
use crate::{Result, SyncError};

pub(crate) fn key_meta(id: &str) -> String {
    format!("avatar_key:{id}")
}

/// Attachment ids are UUIDs; anything else is refused before it can name a path or a URL.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Hard ceiling on the CIPHERTEXT of a profile picture, banner or server icon/banner. Product limits are a few MB at most;
/// without this a friend (or a server owner) could point an avatar at a multi-GiB object that every launch would buffer.
pub(crate) const MAX_IMAGE_CIPHERTEXT: usize = 10 * 1024 * 1024;

/// Long side of a notification still (iOS draws a banner picture at ~120 px, Android's large icon at ~64 dp; `NotifAvatarPlan.side` = 192).
pub(crate) const STILL_MAX_SIDE: u32 = 256;

/// Meta key of an avatar's still: `<b64 AES-256 key>` once `<media_dir>/avatars/<id>.still` exists, or `none` when the picture is not an
/// animation (so nothing is sniffed twice).
fn still_meta(id: &str) -> String {
    format!("avatar_still:{id}")
}

fn oversize_meta(att: &str) -> String {
    format!("oversize:{att}")
}

impl Engine {
    /// Whether an earlier fetch of this attachment found it bigger than its kind allows (remembered, so it is not re-fetched on
    /// every launch).
    pub(crate) fn is_known_oversize(&self, att: &str) -> bool {
        self.with_read(|s| repo::meta_get(s.conn(), &oversize_meta(att))).ok().flatten().is_some()
    }

    /// Fetch a small image's ciphertext with a hard byte cap enforced while streaming. A body over `max_bytes` is dropped and the
    /// attachment is remembered as oversize.
    pub(crate) async fn get_capped_image_blob(&self, att: &str, url: &str, max_bytes: usize) -> Option<Vec<u8>> {
        if self.is_known_oversize(att) {
            return None;
        }
        match self.api.get_blob_capped(url, max_bytes, |_| {}).await {
            Ok(b) if b.is_empty() => None,
            Ok(b) => Some(b),
            Err(e) => {
                if e.is_too_large() {
                    let _ = self.with_store(|s| repo::meta_set(s.conn(), &oversize_meta(att), "1"));
                }
                None
            }
        }
    }

    /// `None` for an id that is not a plain attachment id (security-3: the id of a picture this device uploads comes back from the
    /// server, and `../../core.db` must never become a path this code writes ciphertext to).
    pub(crate) fn avatar_cache_path(&self, id: &str) -> Option<PathBuf> {
        if !valid_id(id) { return None; }
        self.cfg.media_dir.as_ref().map(|d| d.join("avatars").join(format!("{id}.enc")))
    }

    /// Record a user's avatar id from an API object carrying `avatar_url` (absent = unknown,
    /// null/empty = no picture).
    pub(crate) fn note_avatar(&self, user_id: &str, v: &Value) {
        let Some(field) = v.get("avatar_url") else { return };
        let id = field.as_str().filter(|s| valid_id(s));
        let _ = self.with_store(|s| repo::set_user_avatar(s.conn(), user_id, id));
    }

    pub fn avatar_id(&self, user_id: &str) -> Option<String> {
        self.with_read(|s| repo::user_avatar(s.conn(), user_id)).ok().flatten()
    }

    /// Whether the user is a friend (or the signed-in user) — desktop only shows a sender's
    /// picture in a notification for them (`isFriendOrSelf`).
    pub fn is_friend_or_self(&self, user_id: &str) -> bool {
        if self.user_id().as_deref() == Some(user_id) {
            return true;
        }
        self.friends().is_some_and(|f| f.accepted.iter().any(|p| p.user_id == user_id))
    }

    /// The user's decrypted profile picture (`None`: no picture, or it can't be loaded).
    /// `network = false` answers from the on-device cache only (desktop's notifications never
    /// make a request for an avatar).
    pub async fn avatar(&self, user_id: &str, network: bool) -> Option<Vec<u8>> {
        let id = self.avatar_id(user_id).filter(|i| valid_id(i))?;
        self.profile_image(&id, network).await
    }

    /// Any profile image by its attachment id (a picture or a banner), decrypted on this device;
    /// the ciphertext is cached like an avatar's.
    pub async fn profile_image(&self, id: &str, network: bool) -> Option<Vec<u8>> {
        if !valid_id(id) {
            return None;
        }
        let id = id.to_owned();
        let lock = {
            let mut locks = self.media_locks.lock().unwrap();
            locks.entry(format!("avatar:{id}")).or_default().clone()
        };
        let _held = lock.lock().await;
        let path = self.avatar_cache_path(&id);
        let key = self.with_read(|s| repo::meta_get(s.conn(), &key_meta(&id))).ok().flatten();
        if let (Some(p), Some(k)) = (&path, &key) {
            if let Ok(ct) = tokio::fs::read(p).await {
                if let Some(plain) = decrypt(k, &ct).await {
                    return Some(plain);
                }
                // Bad cache (re-uploaded under the same id, truncated write): start over.
                let _ = tokio::fs::remove_file(p).await;
            }
        }
        if !network || self.is_known_oversize(&id) {
            return None;
        }
        self.download_avatar(&id, path).await.ok()
    }

    pub(crate) fn avatar_still_path(&self, id: &str) -> Option<PathBuf> {
        if !valid_id(id) { return None; }
        let shared = self.still_dir.lock().unwrap().clone();
        shared.or_else(|| self.cfg.media_dir.clone()).map(|d| d.join("avatars").join(format!("{id}.still")))
    }

    /// Keep avatar stills in `dir` instead of beside the ciphertext (iOS: the shared App Group cache, so the notification extension finds
    /// what the app warmed). Stills are encrypted under per-file keys held in the database, so a shared directory exposes nothing.
    pub fn set_still_dir(&self, dir: Option<PathBuf>) {
        *self.still_dir.lock().unwrap() = dir;
    }

    /// The user's profile picture as a STILL for surfaces that cannot animate (notification banners): an animated picture comes back
    /// as a small PNG of its first frame, anything else as the ordinary bytes (`avatar`). The still is derived once and cached next to
    /// the ciphertext, encrypted under its own random key (kept in the encrypted database), so a banner never has to download, decrypt
    /// or decode a multi-frame file. `network = false` answers from this device only.
    pub async fn avatar_still(&self, user_id: &str, network: bool) -> Option<Vec<u8>> {
        let id = self.avatar_id(user_id).filter(|i| valid_id(i))?;
        self.profile_image_still(&id, network).await
    }

    /// [`Engine::avatar_still`] by attachment id.
    pub async fn profile_image_still(&self, id: &str, network: bool) -> Option<Vec<u8>> {
        if !valid_id(id) { return None; }
        let meta = self.with_read(|s| repo::meta_get(s.conn(), &still_meta(id))).ok().flatten();
        if let (Some(k), Some(p)) = (meta.as_deref().filter(|m| *m != "none"), self.avatar_still_path(id)) {
            if let Ok(ct) = tokio::fs::read(&p).await {
                if let Some(png) = open_still(k, &ct).await { return Some(png); }
            }
            // Missing or unreadable (the OS purged a cache, a torn write): derive it again below.
        }
        let full = self.profile_image(id, network).await?;
        if meta.as_deref() == Some("none") { return Some(full); }
        let src = full.clone();
        let png = tokio::task::spawn_blocking(move || crate::animated_crop::first_frame_png(&src, STILL_MAX_SIDE)).await.ok().flatten();
        match png {
            Some(png) => {
                self.store_still(id, &png).await;
                Some(png)
            }
            None => {
                // Not an animation (or too big to composite safely): remember that, hand back the picture as it is.
                if crate::animated_crop::is_animated(&full) { return Some(full); }
                let _ = self.with_store(|s| repo::meta_set(s.conn(), &still_meta(id), "none"));
                Some(full)
            }
        }
    }

    async fn store_still(&self, id: &str, png: &[u8]) {
        let Some(p) = self.avatar_still_path(id) else { return };
        let key = blob::generate_file_key();
        let Ok(ct) = blob::encrypt_with_key(&key[..], png) else { return };
        if let Some(dir) = p.parent() { let _ = tokio::fs::create_dir_all(dir).await; }
        // Write beside, then rename: a reader (the notification extension) never sees half a file.
        let tmp = p.with_extension("still.tmp");
        if tokio::fs::write(&tmp, &ct).await.is_err() || tokio::fs::rename(&tmp, &p).await.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
            return;
        }
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &still_meta(id), &cl_crypto::encoding::b64(&key[..])));
    }

    /// Desktop's boot warm (`avatarWarmQueue`): fetch friends' pictures (and the user's own)
    /// in the background, one at a time, so a notification can show one without a request.
    pub(crate) fn warm_avatars(&self) {
        let e = self.arc();
        tokio::spawn(async move {
            let mut ids: Vec<String> = e.friends().map(|f| f.accepted.into_iter().map(|p| p.user_id).collect()).unwrap_or_default();
            ids.extend(e.user_id());
            for id in ids.into_iter().take(200) {
                // Already cached: nothing to do (no decrypt just to check).
                let cached = e.avatar_id(&id).filter(|a| valid_id(a)).is_some_and(|a| {
                    e.avatar_cache_path(&a).is_some_and(|p| p.exists())
                        && e.with_read(|s| repo::meta_get(s.conn(), &key_meta(&a))).ok().flatten().is_some()
                });
                let still_known = e.avatar_id(&id).filter(|a| valid_id(a))
                    .is_some_and(|a| e.with_read(|s| repo::meta_get(s.conn(), &still_meta(&a))).ok().flatten().is_some());
                if !cached || !still_known {
                    // Also leaves the first-frame still an animated picture's notification needs (once per picture).
                    let _ = e.avatar_still(&id, true).await;
                }
            }
        });
    }

    async fn download_avatar(&self, id: &str, path: Option<PathBuf>) -> Result<Vec<u8>> {
        let k: Value = self.api.request(cl_net::reqwest::Method::GET, &format!("/attachments/{id}/key"), None::<&()>, true).await?;
        let key = format!(
            "{}.{}",
            k.get("file_key_b64").and_then(Value::as_str).unwrap_or_default(),
            k.get("file_nonce_b64").and_then(Value::as_str).unwrap_or_default(),
        );
        let url = self.api.attachment_download_url(id).await?;
        let ct = self.get_capped_image_blob(id, &url, MAX_IMAGE_CIPHERTEXT).await
            .ok_or_else(|| SyncError::State("This picture can't be loaded.".into()))?;
        let plain = decrypt(&key, &ct).await.ok_or_else(|| SyncError::Crypto("Couldn't decrypt this picture.".into()))?;
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &key_meta(id), &key));
        if let Some(p) = path {
            if let Some(dir) = p.parent() {
                let _ = tokio::fs::create_dir_all(dir).await;
            }
            let _ = tokio::fs::write(&p, &ct).await;
        }
        Ok(plain)
    }
}

async fn open_still(key_b64: &str, ct: &[u8]) -> Option<Vec<u8>> {
    let k = from_b64(key_b64).ok()?;
    let ct = ct.to_vec();
    tokio::task::spawn_blocking(move || blob::decrypt_with_key(&k, &ct).ok().map(|p| p.to_vec())).await.ok()?
}

/// `key` is `"<file_key_b64>.<file_nonce_b64>"`.
pub(crate) async fn decrypt(key: &str, ct: &[u8]) -> Option<Vec<u8>> {
    let (k, iv) = key.split_once('.')?;
    let (k, iv) = (from_b64(k).ok()?, from_b64(iv).ok()?);
    let ct = ct.to_vec();
    tokio::task::spawn_blocking(move || blob::decrypt_blob(&k, &iv, &ct).ok().map(|p| p.to_vec())).await.ok()?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Engine, EngineConfig};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Serves `size` zero bytes with NO Content-Length (the worst case: the cap must hold while streaming); counts requests.
    async fn serve(size: usize) -> (u16, Arc<AtomicUsize>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                h.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut b = [0u8; 2048];
                    let _ = s.read(&mut b).await;
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").await;
                    let chunk = vec![0u8; 64 * 1024];
                    for _ in 0..(size / chunk.len()) { if s.write_all(&chunk).await.is_err() { break; } }
                });
            }
        });
        (port, hits)
    }

    fn engine(port: u16) -> Arc<Engine> {
        Engine::open(EngineConfig {
            db_path: None, db_key: [5; 32],
            api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap()
    }

    /// security-2 P-07: an avatar / emoji / server image bigger than its kind allows is cut off while streaming, dropped, and
    /// remembered so the next launch does not fetch it again.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_oversized_image_is_dropped_and_not_fetched_again() {
        let (port, hits) = serve(MAX_IMAGE_CIPHERTEXT * 3).await;
        let e = engine(port);
        let url = format!("http://127.0.0.1:{port}/blob");
        assert!(!e.is_known_oversize("att-1"));
        assert!(e.get_capped_image_blob("att-1", &url, MAX_IMAGE_CIPHERTEXT).await.is_none());
        assert!(e.is_known_oversize("att-1"), "remembered");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(e.get_capped_image_blob("att-1", &url, MAX_IMAGE_CIPHERTEXT).await.is_none());
        assert_eq!(hits.load(Ordering::SeqCst), 1, "no second request for a remembered oversize image");
        // a normal-size image downloads
        let (port2, _) = serve(64 * 1024).await;
        let e2 = engine(port2);
        let got = e2.get_capped_image_blob("att-2", &format!("http://127.0.0.1:{port2}/blob"), MAX_IMAGE_CIPHERTEXT).await.unwrap();
        assert_eq!(got.len(), 64 * 1024);
        assert!(!e2.is_known_oversize("att-2"));
    }

    /// security-3: the cache path only ever names a file inside `<media>/avatars`, whatever id the server hands back.
    #[test]
    fn an_avatar_cache_path_cannot_leave_its_directory() {
        let dir = std::env::temp_dir().join(format!("cl-avatar-path-{}", std::process::id()));
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [5; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: Some(dir.clone()),
        }).unwrap();
        let ok = e.avatar_cache_path("0f8fad5b-d9cb-469f-a165-70867728950e").unwrap();
        assert_eq!(ok, dir.join("avatars").join("0f8fad5b-d9cb-469f-a165-70867728950e.enc"));
        for bad in ["../../core.db", "..", "a/b", "a\\b", "", "a.b", "x\0y", &"a".repeat(65)] {
            assert!(e.avatar_cache_path(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_image_cap_is_small_and_well_under_the_blob_cap() {
        assert!(MAX_IMAGE_CIPHERTEXT <= 10 * 1024 * 1024);
        assert!(MAX_IMAGE_CIPHERTEXT * 100 < cl_net::api::MAX_BLOB_BODY);
    }

    // ── notification stills ──────────────────────────────────────────────────────────────────────────

    /// A GIF of `n` frames of seeded noise (incompressible, so a big one is MULTI-MEGABYTE like a real animated picture).
    fn noisy_gif(w: u16, h: u16, n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = gif::Encoder::new(&mut out, w, h, &[]).unwrap();
            e.set_repeat(gif::Repeat::Infinite).unwrap();
            let mut x = 0x2545F491u32;
            for _ in 0..n {
                let mut px = vec![0u8; w as usize * h as usize * 3];
                for b in px.iter_mut() { x ^= x << 13; x ^= x >> 17; x ^= x << 5; *b = (x >> 8) as u8; }
                let mut fr = gif::Frame::from_rgb_speed(w, h, &px, 30);
                fr.delay = 8;
                e.write_frame(&fr).unwrap();
            }
        }
        out
    }

    /// An engine with a media dir whose avatar `id` is cached the way a download leaves it (ciphertext file + key in the database).
    async fn engine_with_cached_avatar(tag: &str, id: &str, plain: &[u8]) -> (Arc<Engine>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("cl-avatar-still-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [5; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "ios".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: Some(dir.clone()),
        }).unwrap();
        let key = blob::generate_file_key();
        let (ct, iv) = blob::encrypt_blob(&key[..], plain).unwrap();
        std::fs::create_dir_all(dir.join("avatars")).unwrap();
        std::fs::write(dir.join("avatars").join(format!("{id}.enc")), &ct).unwrap();
        let k = format!("{}.{}", cl_crypto::encoding::b64(&key[..]), cl_crypto::encoding::b64(&iv));
        e.with_store(|s| repo::meta_set(s.conn(), &key_meta(id), &k)).unwrap();
        (e, dir)
    }

    /// The bug: an animated picture bigger than the iOS extension's 4 MiB decode cap (a 10 MiB upload is allowed) never became a banner
    /// picture. Now a cache-only read returns a small PNG of the first frame, and keeps doing so with the ciphertext gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_big_animated_avatar_becomes_a_small_png_still_and_is_cached() {
        let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let gif = noisy_gif(480, 480, 18);
        assert!(gif.len() > 4 * 1024 * 1024, "fixture must exceed the extension's 4 MiB cap, got {}", gif.len());
        assert!(gif.len() <= MAX_IMAGE_CIPHERTEXT, "and still be an upload the API accepts, got {}", gif.len());
        let (e, dir) = engine_with_cached_avatar("gif", id, &gif).await;
        let png = e.profile_image_still(id, false).await.expect("still");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "a PNG");
        assert!(png.len() < 400 * 1024, "small enough for an extension, got {}", png.len());
        let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
        assert_eq!((w, h), (STILL_MAX_SIDE, STILL_MAX_SIDE), "shrunk to the notification size");
        // The still is cached ENCRYPTED, and survives the big ciphertext being gone (another process / the OS purged it).
        let on_disk = std::fs::read(dir.join("avatars").join(format!("{id}.still"))).unwrap();
        assert!(!on_disk.windows(4).any(|w| w == b"IDAT") && !on_disk.starts_with(b"\x89PNG"), "no plaintext on disk");
        std::fs::remove_file(dir.join("avatars").join(format!("{id}.enc"))).unwrap();
        assert_eq!(e.profile_image_still(id, false).await.expect("from the still cache"), png);
        // A torn / purged still is derived again from the ciphertext when it is still there; with neither, there is no picture.
        std::fs::remove_file(dir.join("avatars").join(format!("{id}.still"))).unwrap();
        assert!(e.profile_image_still(id, false).await.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A still picture is handed back exactly as before (no re-encode, no still file), and remembered as "not an animation".
    #[tokio::test(flavor = "multi_thread")]
    async fn a_still_avatar_is_returned_unchanged_and_gets_no_still_file() {
        let id = "11111111-d9cb-469f-a165-70867728950e";
        let still_gif = noisy_gif(64, 64, 1);
        let (e, dir) = engine_with_cached_avatar("still", id, &still_gif).await;
        assert_eq!(e.profile_image_still(id, false).await.unwrap(), still_gif);
        assert!(!dir.join("avatars").join(format!("{id}.still")).exists());
        let m = e.with_read(|s| repo::meta_get(s.conn(), &still_meta(id))).unwrap();
        assert_eq!(m.as_deref(), Some("none"));
        assert_eq!(e.profile_image_still(id, false).await.unwrap(), still_gif, "second read, via the remembered verdict");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_or_malformed_avatar_has_no_still() {
        let (e, dir) = engine_with_cached_avatar("none", "22222222-0000-0000-0000-000000000000", b"x").await;
        assert!(e.profile_image_still("33333333-0000-0000-0000-000000000000", false).await.is_none());
        assert!(e.profile_image_still("../../core.db", false).await.is_none());
        assert!(e.avatar_still_path("a/b").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
