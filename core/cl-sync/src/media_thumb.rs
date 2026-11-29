//! Encrypted thumbnails for pictures (inline images, profile pictures), so re-opening a chat or the app never decrypts a whole file.
//!
//! Before this, every inline image decrypted its full ciphertext (AES-GCM, SHA-256 of the plaintext, a copy across the FFI) each
//! time it had to be drawn after the in-memory cache lost it: every cold start, and every re-open after the OS trimmed memory.
//! A thumbnail is the platform's own downsample of that picture (ImageIO / BitmapFactory decode it; the core has no image
//! decoder for HEIC and friends, so the core only STORES and returns the bytes the platform made), kept on disk at the size it is
//! drawn, so the next open is one small read and one small decrypt.
//!
//! **Nothing plaintext is ever on disk.** A thumbnail is sealed with AES-256-GCM under the key the picture already has:
//! - an inline image: the message's own `file_key_b64` (it lives inside the E2EE message content, in the encrypted database). The
//!   thumbnail therefore shares the picture's life: delete the message, or lose the database key, and it cannot be read;
//! - a profile picture: the file key kept under `avatar_key:<id>` in the encrypted database (the same key its cached ciphertext uses).
//!
//! The AAD binds a file to its scope and size bucket, so renaming a file or serving one bucket's bytes as another's fails to open.
//! File layout: `version(1) ‖ iv(12) ‖ ciphertext ‖ tag(16)`; a fresh random IV per write. The server never sees any of this.
//!
//! The API is synchronous and reads/writes small files: platforms call it OFF the main thread (it is a SQLite read plus ~10 KB of
//! file I/O, not a network call). `None` always means "make it the slow way"; nothing here ever fails a picture.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use cl_crypto::blob;
use cl_crypto::encoding::from_b64;
use cl_store::repo;
use serde_json::Value;

use crate::avatars::valid_id;
use crate::engine::Engine;
use crate::{Result, SyncError};

/// Thumbnail sizes (longest side, pixels). A request is rounded UP to one of these so a few sizes cover every screen density.
pub const BUCKETS: [u32; 6] = [128, 256, 384, 512, 768, 1024];
/// Largest thumbnail file accepted (a 1024 px JPEG is ~150 KB; this refuses anything that is clearly not a thumbnail).
pub const MAX_THUMB_BYTES: usize = 768 * 1024;
/// Inline-image thumbnails are kept under this many bytes in total; the oldest are removed past it.
pub const MEDIA_THUMB_CAP: u64 = 64 * 1024 * 1024;
/// Profile-picture thumbnails (tiny) have their own, smaller allowance.
pub const AVATAR_THUMB_CAP: u64 = 8 * 1024 * 1024;

/// 2: pictures that were sideways (EXIF orientation ignored) had thumbnails cached sideways; a new version makes every old one a miss so it is redrawn upright.
const VERSION: u8 = 2;
const EXT: &str = "thm";

/// The bucket a request for `px` is served from: the smallest one that is at least `px`, else the largest.
pub fn bucket_for(px: u32) -> u32 {
    BUCKETS.iter().copied().find(|b| *b >= px).unwrap_or(BUCKETS[BUCKETS.len() - 1])
}

fn aad(scope: &str, id: &str, bucket: u32) -> Vec<u8> {
    format!("cl-thumb-v{VERSION}|{scope}|{id}|{bucket}").into_bytes()
}

fn seal_thumb(key: &[u8], scope: &str, id: &str, bucket: u32, plain: &[u8]) -> Option<Vec<u8>> {
    let iv = blob::generate_iv();
    let ct = blob::seal_aad(key, &iv, plain, &aad(scope, id, bucket)).ok()?;
    let mut out = Vec::with_capacity(1 + iv.len() + ct.len());
    out.push(VERSION);
    out.extend_from_slice(&iv);
    out.extend(ct);
    Some(out)
}

fn open_thumb(key: &[u8], scope: &str, id: &str, bucket: u32, file: &[u8]) -> Option<Vec<u8>> {
    if file.len() < 1 + blob::IV_LEN + blob::TAG_LEN || file[0] != VERSION {
        return None;
    }
    blob::open_aad(key, &file[1..1 + blob::IV_LEN], &file[1 + blob::IV_LEN..], &aad(scope, id, bucket)).ok().map(|p| p.to_vec())
}

/// Write beside, then rename: a reader never sees half a file.
fn write_atomic(path: &Path, bytes: &[u8]) -> bool {
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() { return false; }
    }
    let tmp = path.with_extension("thm.tmp");
    if std::fs::write(&tmp, bytes).is_err() || std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

/// Remove the oldest `.thm` files of `dir` until it holds at most 80 % of `cap` (only once it is over `cap`). Returns bytes removed.
pub(crate) fn prune_dir(dir: &Path, cap: u64) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some(EXT))
        .filter_map(|e| { let m = e.metadata().ok()?; Some((m.modified().ok()?, m.len(), e.path())) })
        .collect();
    let total: u64 = files.iter().map(|f| f.1).sum();
    if total <= cap { return 0; }
    files.sort_by_key(|f| f.0);
    let target = cap / 5 * 4;
    let (mut left, mut freed) = (total, 0u64);
    for (_, len, p) in files {
        if left <= target { break; }
        if std::fs::remove_file(&p).is_ok() { left -= len; freed += len; }
    }
    freed
}

static PUTS: AtomicU32 = AtomicU32::new(0);

/// One avatar's row of a batch read.
#[derive(Debug, Clone, PartialEq)]
pub struct AvatarThumb {
    pub user_id: String,
    /// The user's current avatar attachment id (none = no picture). Read here so the platform never asks per avatar on the main thread.
    pub avatar_id: Option<String>,
    /// The decrypted thumbnail of THAT picture, when one is on disk.
    pub thumb: Option<Vec<u8>>,
}

impl Engine {
    fn media_thumb_path(&self, attachment_id: &str, bucket: u32) -> Option<PathBuf> {
        if !valid_id(attachment_id) { return None; }
        self.cfg.media_dir.as_ref().map(|d| d.join("thumbs").join(format!("{attachment_id}.{bucket}.{EXT}")))
    }

    fn avatar_thumb_path(&self, avatar_id: &str, bucket: u32) -> Option<PathBuf> {
        if !valid_id(avatar_id) { return None; }
        self.cfg.media_dir.as_ref().map(|d| d.join("avatars").join(format!("{avatar_id}.{bucket}.{EXT}")))
    }

    /// `(attachment id, file key)` of a message's attachment, from the encrypted database. None for an own upload still in flight,
    /// a swept attachment, or a message without a usable key.
    fn media_thumb_key(&self, message_id: &str) -> Option<(String, zeroize::Zeroizing<[u8; blob::KEY_LEN]>)> {
        let (m, md) = self.with_read(|s| -> cl_store::Result<_> { Ok((repo::message(s.conn(), message_id)?, repo::media_for_message(s.conn(), message_id)?)) }).ok()?;
        let (m, md) = m.zip(md)?;
        if md.state == "uploading" || md.state == "gone" || m.deleted { return None; }
        let content: Value = serde_json::from_str(&m.content_json).ok()?;
        let key = blob::file_key_from_b64(content.get("file_key_b64")?.as_str()?).ok()?;
        Some((md.attachment_id, key))
    }

    /// The thumbnail of a message's picture at (the bucket of) `max_px`, decrypted. None = there is none yet (draw it the slow way
    /// and call [`Engine::media_thumb_put`]). Never touches the network and never decrypts the picture itself.
    pub fn media_thumb_get(&self, message_id: &str, max_px: u32) -> Option<Vec<u8>> {
        let bucket = bucket_for(max_px);
        let (att, key) = self.media_thumb_key(message_id)?;
        let file = std::fs::read(self.media_thumb_path(&att, bucket)?).ok()?;
        open_thumb(&key[..], "media", &att, bucket, &file)
    }

    /// Keep `bytes` (an already-downsampled picture, JPEG / PNG / WebP / HEIC) as the thumbnail of a message's picture. The file on disk is
    /// ciphertext. A no-op (Ok) when there is nowhere to write or no key to seal it under.
    pub fn media_thumb_put(&self, message_id: &str, max_px: u32, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() || bytes.len() > MAX_THUMB_BYTES {
            return Err(SyncError::State("that isn't a thumbnail".into()));
        }
        let bucket = bucket_for(max_px);
        let Some((att, key)) = self.media_thumb_key(message_id) else { return Ok(()) };
        let Some(path) = self.media_thumb_path(&att, bucket) else { return Ok(()) };
        let Some(file) = seal_thumb(&key[..], "media", &att, bucket, bytes) else { return Ok(()) };
        write_atomic(&path, &file);
        self.maybe_prune_thumbs();
        Ok(())
    }

    /// Profile-picture thumbnails of many people in ONE call (one database read for the lot, one small file read per person with a
    /// picture): the avatar id and, when on disk, the decrypted thumbnail of that exact picture. Replaces one `avatar_id` FFI call per
    /// avatar view. A changed picture has a new id, so a stale thumbnail is never returned for it.
    pub fn avatar_thumbs(&self, user_ids: &[String], max_px: u32) -> Vec<AvatarThumb> {
        let bucket = bucket_for(max_px);
        let rows: Vec<(String, Option<String>, Option<String>)> = self.with_read(|s| {
            user_ids.iter().map(|u| {
                let id = repo::user_avatar(s.conn(), u).ok().flatten().filter(|i| valid_id(i));
                let key = id.as_ref().and_then(|i| repo::meta_get(s.conn(), &crate::avatars::key_meta(i)).ok().flatten());
                (u.clone(), id, key)
            }).collect()
        });
        rows.into_iter().map(|(user_id, avatar_id, key)| {
            let thumb = avatar_id.as_deref().zip(key.as_deref()).and_then(|(id, k)| {
                let file_key = from_b64(k.split_once('.')?.0).ok()?;
                let file = std::fs::read(self.avatar_thumb_path(id, bucket)?).ok()?;
                open_thumb(&file_key, "avatar", id, bucket, &file)
            });
            AvatarThumb { user_id, avatar_id, thumb }
        }).collect()
    }

    /// The warm launch read: every known person who has a picture (at most `limit`), with their stored thumbnail. One call at
    /// start fills the app's in-memory avatar cache, so the first list frame already has the pictures.
    pub fn avatar_thumbs_known(&self, max_px: u32, limit: u32) -> Vec<AvatarThumb> {
        let ids: Vec<String> = self.with_read(|s| -> cl_store::Result<Vec<String>> {
            let mut st = s.conn().prepare_cached("SELECT id FROM users WHERE avatar_id IS NOT NULL LIMIT ?1")?;
            let rows = st.query_map([limit], |r| r.get::<_, String>(0))?;
            Ok(rows.filter_map(|r| r.ok()).collect())
        }).unwrap_or_default();
        self.avatar_thumbs(&ids, max_px).into_iter().filter(|a| a.thumb.is_some()).collect()
    }

    /// Keep `bytes` as the thumbnail of profile picture `avatar_id` (sealed under that picture's own file key; a no-op until the picture
    /// has been fetched once, because that is when its key is stored).
    pub fn avatar_thumb_put(&self, avatar_id: &str, max_px: u32, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() || bytes.len() > MAX_THUMB_BYTES {
            return Err(SyncError::State("that isn't a thumbnail".into()));
        }
        let bucket = bucket_for(max_px);
        let Some(path) = self.avatar_thumb_path(avatar_id, bucket) else { return Ok(()) };
        let Some(k) = self.with_read(|s| repo::meta_get(s.conn(), &crate::avatars::key_meta(avatar_id))).ok().flatten() else { return Ok(()) };
        let Some(file_key) = k.split_once('.').and_then(|(k, _)| from_b64(k).ok()) else { return Ok(()) };
        let Some(file) = seal_thumb(&file_key, "avatar", avatar_id, bucket, bytes) else { return Ok(()) };
        write_atomic(&path, &file);
        self.maybe_prune_thumbs();
        Ok(())
    }

    /// `(attachment id, file key)` of a server's icon or banner, from its row (the key arrives with the reference, so no avatar-key meta is needed).
    fn server_thumb_key(&self, server_id: &str, banner: bool) -> Option<(String, Vec<u8>)> {
        let sv = self.servers()?.into_iter().find(|x| x.server_id == server_id)?;
        let (att, key) = if banner { (sv.banner_attachment, sv.banner_key_b64) } else { (sv.icon_attachment, sv.icon_key_b64) };
        let (att, key) = (att?, from_b64(&key?).ok()?);
        valid_id(&att).then_some((att, key))
    }

    /// The stored thumbnail of a server's icon / banner (sealed under the key from its server row), or none.
    pub fn server_thumb_get(&self, server_id: &str, banner: bool, max_px: u32) -> Option<Vec<u8>> {
        let bucket = bucket_for(max_px);
        let (att, key) = self.server_thumb_key(server_id, banner)?;
        let file = std::fs::read(self.avatar_thumb_path(&att, bucket)?).ok()?;
        open_thumb(&key, "avatar", &att, bucket, &file)
    }

    /// Keep `bytes` as the thumbnail of a server's icon / banner (only for a STILL picture: an animation needs its full bytes to play).
    pub fn server_thumb_put(&self, server_id: &str, banner: bool, max_px: u32, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() || bytes.len() > MAX_THUMB_BYTES {
            return Err(SyncError::State("that isn't a thumbnail".into()));
        }
        let bucket = bucket_for(max_px);
        let Some((att, key)) = self.server_thumb_key(server_id, banner) else { return Ok(()) };
        let Some(path) = self.avatar_thumb_path(&att, bucket) else { return Ok(()) };
        let Some(file) = seal_thumb(&key, "avatar", &att, bucket, bytes) else { return Ok(()) };
        write_atomic(&path, &file);
        self.maybe_prune_thumbs();
        Ok(())
    }

    /// Delete every thumbnail of an attachment (its message was deleted, or the retention sweep dropped it).
    pub(crate) fn drop_media_thumbs(&self, attachment_id: &str) {
        for b in BUCKETS {
            if let Some(p) = self.media_thumb_path(attachment_id, b) { let _ = std::fs::remove_file(p); }
        }
    }

    /// Every 32nd write, trim each thumbnail directory to its allowance (a directory listing is the only cost).
    fn maybe_prune_thumbs(&self) {
        if PUTS.fetch_add(1, Ordering::Relaxed) % 32 != 31 { return; }
        if let Some(d) = &self.cfg.media_dir {
            prune_dir(&d.join("thumbs"), MEDIA_THUMB_CAP);
            prune_dir(&d.join("avatars"), AVATAR_THUMB_CAP);
        }
    }
}

#[cfg(test)]
#[path = "media_thumb_tests.rs"]
mod tests;
