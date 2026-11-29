//! Attachments, the way desktop does them (`hooks/useAttachments.ts`, `utils/attachmentDownload.ts`).
//!
//! - **Send:** a fresh AES-256-GCM key + 12-byte IV per file. The file is encrypted on this
//!   device (`ct ‖ tag`), the CIPHERTEXT size goes to `POST /attachments/initiate`, the
//!   ciphertext is `PUT` to the presigned URL, and the key travels only inside the E2EE
//!   message: `{type:'attachment', attachment_id, filename, byte_size, mime, file_key_b64,
//!   file_nonce_b64, enc_alg:'aes256gcm', chunk_size:0, content_sha256_b64?}`. One file per
//!   message. The upload is part of the outbox flush, so a kill or a dead network retries it.
//! - **Receive:** `GET /attachments/:id/download` → presigned URL → ciphertext, cached on disk
//!   AS CIPHERTEXT (`<media_dir>/<attachment_id>.enc`) and decrypted in memory on demand. The
//!   plaintext SHA-256 (when the sender included one) must match — a mismatch is refused.
//! - **Gone:** a 404 on either step means the server swept it (retention / 14-day blob sweep):
//!   the row leaves the feed, no error, no retry (desktop A5).
use std::path::PathBuf;
use std::sync::Arc;

use cl_crypto::blob;
use cl_crypto::encoding::{b64, from_b64};
use cl_net::api::now_ms;
use cl_net::NetError;
use cl_store::repo::{self, Media};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

/// Desktop A1/A6: anything under this decrypts automatically; larger needs a tap.
pub const AUTO_DECRYPT_LIMIT: i64 = 50 * 1024 * 1024;
/// Desktop `MAX_HASHED_FILE_BYTES`: larger files are sent without the plaintext hash.
pub const MAX_HASHED_FILE_BYTES: usize = 64 * 1024 * 1024;

/// Desktop A19 (`utils/fileSafety.ts`): strip bidi overrides/isolates, zero-width and control
/// characters from every displayed or saved filename, and path separators.
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !crate::invisible::is_invisible(*c, false))
        .map(|c| if c == '/' || c == '\\' { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').to_owned();
    if trimmed.is_empty() { "file".into() } else { trimmed.chars().take(200).collect() }
}

/// Content fields this device keeps locally and never sends (prefixed `_`).
fn strip_private(v: &mut Value) {
    strip_private_keys(v);
}

/// Remove every local-only (`_`-prefixed) key from content that arrived from OUTSIDE this device (a peer's envelope, a channel row,
/// a backup or history-transfer vault). `_local_path` names a file this device will delete or read; a sender must never be able
/// to choose it (security-1 F-01). Returns whether anything was removed. Call AFTER the one wire-level `_fk` has been lifted out.
pub(crate) fn strip_private_keys(v: &mut Value) -> bool {
    let mut removed = false;
    if let Value::Object(m) = v {
        m.retain(|k, _| { let keep = !k.starts_with('_'); removed |= !keep; keep });
    }
    removed
}

/// A staged-upload path is only ever `<app files>/media/outgoing/<name>` (Android `filesDir`, iOS Application Support). Defence in depth
/// for [`Engine::drop_media_files`]: even if a hostile `_local_path` were stored, nothing outside that directory is touched.
pub(crate) fn is_outgoing_staging_path(p: &str) -> bool {
    let path = std::path::Path::new(p);
    if !path.is_absolute() || p.contains("..") { return false; }
    let mut comps = path.components().rev();
    let (Some(_file), Some(dir), Some(parent)) = (comps.next(), comps.next(), comps.next()) else { return false };
    dir.as_os_str() == "outgoing" && parent.as_os_str() == "media"
}

impl Engine {
    pub(crate) fn media_path(&self, attachment_id: &str) -> Option<PathBuf> {
        let safe: String = attachment_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        self.cfg.media_dir.as_ref().map(|d| d.join(format!("{safe}.enc")))
    }

    fn emit_media(&self, message_id: &str, conversation_id: &str, state: &str, progress: f32) {
        self.emit(EngineEvent::Media { message_id: message_id.into(), conversation_id: conversation_id.into(), state: state.into(), progress });
    }

    /// Queue a file for sending. `local_path` is an app-private copy the engine now OWNS: it is
    /// deleted once the ciphertext is uploaded (or the message is discarded).
    pub fn queue_attachment(&self, conversation_id: &str, local_path: &str, filename: &str, mime: &str) -> Result<String> {
        let size = std::fs::metadata(local_path).map_err(|e| SyncError::State(format!("can't read the file: {e}")))?.len();
        let key = blob::generate_file_key();
        let iv = blob::generate_iv();
        let id = cl_crypto::channel::random_uuid();
        let mime = if mime.is_empty() { "application/octet-stream" } else { mime };
        let content = json!({
            "client_msg_id": id,
            "type": "attachment",
            "attachment_id": "",
            "filename": sanitize_filename(filename),
            "byte_size": size,
            "mime": mime,
            "file_key_b64": b64(key.as_ref()),
            "file_nonce_b64": b64(&iv),
            "enc_alg": "aes256gcm",
            "chunk_size": 0,
            "_local_path": local_path,
        });
        let local_id = format!("local-{id}");
        self.with_store(|s| {
            repo::ensure_media(s.conn(), &Media {
                attachment_id: local_id.clone(), message_id: id.clone(), conversation_id: conversation_id.into(), mime: mime.into(),
                byte_size: size as i64, state: "uploading".into(), width: None, height: None, error: None,
            })
        })?;
        self.send_content(conversation_id, content)
    }

    /// Called by the outbox before an item is encrypted: performs the upload for an attachment
    /// that has none yet, and returns the content to send (private fields stripped).
    pub(crate) async fn prepare_outgoing(&self, item_id: &str, conversation_id: &str, content_json: &str) -> std::result::Result<String, (bool, String)> {
        let mut v: Value = serde_json::from_str(content_json).map_err(|e| (false, e.to_string()))?;
        let pending_upload = v.get("type").and_then(Value::as_str) == Some("attachment")
            && v.get("attachment_id").and_then(Value::as_str).is_none_or(str::is_empty);
        if pending_upload {
            let path = v.get("_local_path").and_then(Value::as_str).unwrap_or_default().to_owned();
            let plain = tokio::fs::read(&path).await.map_err(|_| (false, "The file is no longer on this device.".to_owned()))?;
            // Explicit images (D3a): the sender's device labels the picture ONCE, here, before it is encrypted; a Block server refuses it.
            self.explicit_label_outgoing(item_id, conversation_id, &mut v, Some(&plain)).await?;
            let key = from_b64(v["file_key_b64"].as_str().unwrap_or_default()).map_err(|e| (false, e.to_string()))?;
            let iv: [u8; 12] = from_b64(v["file_nonce_b64"].as_str().unwrap_or_default()).ok().and_then(|x| x.try_into().ok()).ok_or((false, "bad nonce".to_owned()))?;
            let mime = v["mime"].as_str().unwrap_or("application/octet-stream").to_owned();
            let sha = (plain.len() <= MAX_HASHED_FILE_BYTES).then(|| b64(&Sha256::digest(&plain)));
            let ct = tokio::task::spawn_blocking(move || blob::seal(&key, &iv, &plain)).await.map_err(|e| (true, e.to_string()))?.map_err(|e| (false, e.to_string()))?;
            let net = |e: NetError| { let retry = e.is_transient() || crate::send::is_session_expiry(&e); (retry, if retry { e.to_string() } else { crate::send::refusal_text(&e, false) }) };
            let init = self.api.initiate_attachment(ct.len() as u64, &mime, conversation_id, self.server_of_channel(conversation_id).is_some()).await.map_err(net)?;
            let me = self.arc();
            let (mid, cid) = (item_id.to_owned(), conversation_id.to_owned());
            let last = Arc::new(std::sync::Mutex::new(-1i32));
            self.api
                .put_blob(&init.upload_url, &mime, ct.clone(), move |p| {
                    let step = (p * 20.0) as i32; // every 5 %
                    let mut l = last.lock().unwrap();
                    if step != *l {
                        *l = step;
                        me.emit_media(&mid, &cid, "uploading", p);
                    }
                })
                .await
                .map_err(net)?;
            if let Some(cache) = self.media_path(&init.attachment_id) {
                let _ = tokio::fs::create_dir_all(cache.parent().unwrap()).await;
                let _ = tokio::fs::write(&cache, &ct).await;
            }
            let _ = tokio::fs::remove_file(&path).await;
            v["attachment_id"] = init.attachment_id.clone().into();
            if let Some(h) = sha {
                v["content_sha256_b64"] = h.into();
            }
            if let Value::Object(m) = &mut v {
                m.remove("_local_path");
            }
            let updated = v.to_string();
            let local_id = format!("local-{item_id}");
            self.with_store(|s| -> cl_store::Result<()> {
                repo::set_message_content(s.conn(), item_id, &updated)?;
                repo::set_outbox_content(s.conn(), item_id, &updated)?;
                repo::rekey_media(s.conn(), &local_id, &init.attachment_id)?;
                repo::set_media_state(s.conn(), &init.attachment_id, if self.cfg.media_dir.is_some() { "cached" } else { "remote" }, None)
            })
            .map_err(|e| (true, e.to_string()))?;
            self.emit_media(item_id, conversation_id, "cached", 1.0);
        }
        if !pending_upload {
            // Stickers and KLIPY GIFs get their label here (attachments above, with their bytes in hand).
            self.explicit_label_outgoing(item_id, conversation_id, &mut v, None).await?;
        }
        strip_private(&mut v);
        Ok(v.to_string())
    }

    /// Record a received attachment (pipeline).
    pub(crate) fn note_received_attachment(c: &cl_store::rusqlite::Connection, message_id: &str, conversation_id: &str, content: &Value) -> cl_store::Result<()> {
        let Some(att) = content.get("attachment_id").and_then(Value::as_str).filter(|s| !s.is_empty()) else { return Ok(()) };
        repo::ensure_media(c, &Media {
            attachment_id: att.into(),
            message_id: message_id.into(),
            conversation_id: conversation_id.into(),
            mime: content.get("mime").and_then(Value::as_str).unwrap_or("application/octet-stream").into(),
            byte_size: content.get("byte_size").and_then(Value::as_i64).unwrap_or(0),
            state: "remote".into(),
            width: None,
            height: None,
            error: None,
        })
    }

    /// The decrypted bytes of a message's attachment: from the local upload copy, the
    /// ciphertext cache, or the server (downloading and caching it). Concurrent calls for the
    /// same attachment share one download.
    pub async fn fetch_media(&self, message_id: &str) -> Result<Vec<u8>> {
        let (m, media) = self.with_read(|s| -> cl_store::Result<_> { Ok((repo::message(s.conn(), message_id)?, repo::media_for_message(s.conn(), message_id)?)) })?;
        let (m, media) = match (m, media) {
            (Some(m), Some(md)) => (m, md),
            _ => return Err(SyncError::State("no attachment".into())),
        };
        let content: Value = serde_json::from_str(&m.content_json).unwrap_or(Value::Null);
        if media.state == "uploading" {
            let path = content.get("_local_path").and_then(Value::as_str).unwrap_or_default();
            return tokio::fs::read(path).await.map_err(|_| SyncError::State("The file is no longer on this device.".into()));
        }
        if media.state == "gone" {
            return Err(SyncError::State("Attachment no longer available".into()));
        }
        let lock = {
            let mut locks = self.media_locks.lock().unwrap();
            locks.entry(media.attachment_id.clone()).or_default().clone()
        };
        let _held = lock.lock().await;
        let cache = self.media_path(&media.attachment_id);
        let cached = match &cache {
            Some(p) => tokio::fs::read(p).await.ok(),
            None => None,
        };
        let ct = match cached {
            Some(ct) => ct,
            None => self.download_ciphertext(&m, &media).await?,
        };
        let key = from_b64(content["file_key_b64"].as_str().unwrap_or_default()).map_err(|e| SyncError::Crypto(e.to_string()))?;
        let iv = from_b64(content["file_nonce_b64"].as_str().unwrap_or_default()).map_err(|e| SyncError::Crypto(e.to_string()))?;
        let plain = match tokio::task::spawn_blocking(move || blob::decrypt_blob(&key, &iv, &ct)).await.map_err(|e| SyncError::State(e.to_string()))? {
            Ok(p) => p,
            Err(_) => {
                self.fail_media(&media, "Couldn't decrypt this file.");
                if let Some(p) = &cache { let _ = tokio::fs::remove_file(p).await; }
                return Err(SyncError::Crypto("Couldn't decrypt this file.".into()));
            }
        };
        if let Some(expected) = content.get("content_sha256_b64").and_then(Value::as_str) {
            if b64(&Sha256::digest(&plain[..])) != expected {
                self.fail_media(&media, "This file doesn't match what was sent.");
                return Err(SyncError::Crypto("This file doesn't match what was sent.".into()));
            }
        }
        Ok(plain.to_vec())
    }

    /// One download through the queue (media_gate.rs): at most a few at once, the newest request first; a throttle (429, `Retry-After` honoured), a
    /// 5xx or a dropped connection backs off with jitter and tries again (the slot is free while it waits, and a cancelled call leaves the queue), so
    /// a fast fling through un-downloaded pictures never ends as a failure card. Only a real failure (or exhausted retries) is returned.
    async fn download_ciphertext(&self, m: &repo::Message, media: &Media) -> Result<Vec<u8>> {
        // The size this message DECLARED (inside its E2EE content) bounds the download: a server cannot make us buffer more.
        let cap = download_cap(media.byte_size);
        let mut attempt = 0u32;
        let ct = loop {
            let permit = self.download_gate.start().await;   // waits out a throttle first, then queues for a slot
            let r = self.download_once(m, media, cap).await;
            drop(permit);
            match r {
                Ok(ct) => break ct,
                Err(e) if e.status() == Some(404) => return Err(self.mark_gone(m, media)),
                Err(e) => match crate::media_gate::retry_wait(&e, attempt, crate::media_gate::jitter_unit()) {
                    Some(wait) => {
                        attempt += 1;
                        // A throttle holds the whole queue (every row waits out the same Retry-After together); anything else just waits its own turn.
                        if e.status() == Some(429) { self.download_gate.note_throttle(wait); } else { tokio::time::sleep(wait).await; }
                    }
                    None => return Err(e.into()),
                },
            }
        };
        if let Some(p) = self.media_path(&media.attachment_id) {
            let _ = tokio::fs::create_dir_all(p.parent().unwrap()).await;
            let _ = tokio::fs::write(&p, &ct).await;
            let _ = self.with_store(|s| repo::set_media_state(s.conn(), &media.attachment_id, "cached", None));
        }
        self.emit_media(&m.id, &m.conversation_id, "cached", 1.0);
        Ok(ct)
    }

    /// One attempt: signed URL (the rate-limited call; no in-line 429 wait, the caller schedules it) then the blob.
    async fn download_once(&self, m: &repo::Message, media: &Media, cap: usize) -> std::result::Result<Vec<u8>, cl_net::NetError> {
        self.emit_media(&m.id, &m.conversation_id, "downloading", 0.0);
        let url = self.api.attachment_download_url_no_wait(&media.attachment_id).await?;
        let me = self.arc();
        let (mid, cid) = (m.id.clone(), m.conversation_id.clone());
        let last = std::sync::Mutex::new(-1i32);
        self.api
            .get_blob_capped(&url, cap, move |p| {
                let step = (p * 20.0) as i32;
                let mut l = last.lock().unwrap();
                if step != *l {
                    *l = step;
                    me.emit_media(&mid, &cid, "downloading", p);
                }
            })
            .await
    }

    /// Desktop A5: a swept attachment's row leaves the feed — locally, nothing is sent.
    fn mark_gone(&self, m: &repo::Message, media: &Media) -> SyncError {
        let _ = self.with_store(|s| -> cl_store::Result<()> {
            repo::set_media_state(s.conn(), &media.attachment_id, "gone", None)?;
            s.conn().execute("UPDATE messages SET deleted = 1 WHERE id = ?1", [&m.id])?;
            Ok(())
        });
        self.emit(EngineEvent::MessagesChanged(vec![m.conversation_id.clone()]));
        SyncError::State("Attachment no longer available".into())
    }

    fn fail_media(&self, media: &Media, why: &str) {
        let _ = self.with_store(|s| repo::set_media_state(s.conn(), &media.attachment_id, "failed", Some(why)));
        self.emit_media(&media.message_id, &media.conversation_id, "failed", 0.0);
    }

    /// Decrypt a message's attachment into `dest` (save to device, share, video playback).
    /// `(mime, sanitized filename, plaintext size)` of a message's attachment, without fetching it.
    pub fn media_identity(&self, message_id: &str) -> Result<(String, String, i64)> {
        let (m, md) = self.with_read(|s| -> cl_store::Result<_> { Ok((repo::message(s.conn(), message_id)?, repo::media_for_message(s.conn(), message_id)?)) })?;
        let (m, md) = m.zip(md).ok_or_else(|| SyncError::State("no attachment".into()))?;
        let v: Value = serde_json::from_str(&m.content_json).unwrap_or(Value::Null);
        let name = v.get("filename").and_then(Value::as_str).map(sanitize_filename).unwrap_or_else(|| "file".into());
        Ok((md.mime, name, md.byte_size))
    }

    pub async fn export_media(&self, message_id: &str, dest: &str) -> Result<()> {
        let plain = self.fetch_media(message_id).await?;
        tokio::fs::write(dest, plain).await.map_err(|e| SyncError::State(e.to_string()))
    }

    /// The platform measured the image: remember it so the row reserves the right box next time.
    pub fn set_media_dims(&self, message_id: &str, width: i64, height: i64) -> Result<()> {
        if let Some(md) = self.with_read(|s| repo::media_for_message(s.conn(), message_id))? {
            self.with_store(|s| repo::set_media_dims(s.conn(), &md.attachment_id, width, height))?;
        }
        Ok(())
    }

    /// Remove the cached ciphertext and any local upload copy of a message's attachment.
    pub(crate) fn drop_media_files(&self, message_id: &str, content_json: &str) {
        if let Ok(Some(md)) = self.with_read(|s| repo::media_for_message(s.conn(), message_id)) {
            if let Some(p) = self.media_path(&md.attachment_id) {
                let _ = std::fs::remove_file(p);
            }
            self.drop_media_thumbs(&md.attachment_id);
        }
        if let Ok(v) = serde_json::from_str::<Value>(content_json) {
            if let Some(p) = v.get("_local_path").and_then(Value::as_str).filter(|p| is_outgoing_staging_path(p) || crate::share_outbox::is_share_outbox_path(p)) {
                let _ = std::fs::remove_file(p);
            }
        }
        let _ = now_ms();
    }
}

/// Slack on top of the declared plaintext size for the AES-GCM tag and container framing.
const OVERHEAD_ALLOWANCE: usize = 1024 * 1024;
/// What an attachment whose declared size is missing, zero or negative may download: the free-plan upload limit (100 MB) plus
/// slack. Legitimate senders always declare the size; a hostile one must not turn "unknown" into the 2 GiB paid ceiling.
const UNKNOWN_SIZE_CAP: usize = 100 * 1000 * 1000 + OVERHEAD_ALLOWANCE;

/// Byte cap for downloading an attachment's ciphertext, enforced on the real byte count while streaming.
fn download_cap(declared_size: i64) -> usize {
    if declared_size > 0 {
        usize::try_from(declared_size).unwrap_or(usize::MAX).saturating_add(OVERHEAD_ALLOWANCE).min(cl_net::api::MAX_BLOB_BODY)
    } else {
        UNKNOWN_SIZE_CAP
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_nonsense_declared_size_does_not_lift_the_download_cap() {
        // P-06: `byte_size` 0 / negative / absent used to fall back to the 2 GiB ceiling.
        for declared in [0, -1, i64::MIN] {
            assert_eq!(download_cap(declared), UNKNOWN_SIZE_CAP, "{declared}");
        }
        assert!(UNKNOWN_SIZE_CAP <= 128 * 1024 * 1024);
        // a normal declared size still gets exactly its size plus the container overhead
        assert_eq!(download_cap(5_000_000), 5_000_000 + OVERHEAD_ALLOWANCE);
        // and a paid-size attachment is still allowed whole
        assert_eq!(download_cap(2 * 1024 * 1024 * 1024), 2 * 1024 * 1024 * 1024 + OVERHEAD_ALLOWANCE);
        assert_eq!(download_cap(i64::MAX), cl_net::api::MAX_BLOB_BODY);
    }

    #[test]
    fn filenames_are_made_safe() {
        assert_eq!(sanitize_filename("invoice\u{202E}fdp.exe"), "invoicefdp.exe");
        assert_eq!(sanitize_filename("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(sanitize_filename("a\u{200B}b\u{0007}c.png"), "abc.png");
        // security-3 L-21
        assert_eq!(sanitize_filename("evil.apk\u{2060}"), "evil.apk");
        assert_eq!(sanitize_filename("a\u{00AD}b\u{034F}c\u{061C}d\u{FFF9}e\u{E0041}f"), "abcdef");
        assert_eq!(sanitize_filename("cat \u{1F431}\u{FE0F}.png"), "cat \u{1F431}\u{FE0F}.png", "emoji variation selectors survive");
        assert_eq!(sanitize_filename("   "), "file");
        assert_eq!(sanitize_filename("photo.jpg"), "photo.jpg");
    }
}
