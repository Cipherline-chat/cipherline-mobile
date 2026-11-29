//! The READER's side of the sender's media copy (desktop `useEmbedMediaCopy.ts`, `mediaCopy.ts copyMatchesMime`, `sameSite.ts`;
//! 2026-11-24 embeds-media-everywhere).
//!
//! A sender-built embed whose `media.file` is set carries an encrypted copy of the linked media (an expiring link): the reader downloads it
//! from Cipherline's own attachment storage, decrypts it with the key in the message, checks its magic bytes against `media.mime`, and shows
//! / plays THAT. No request ever goes to `media.url`'s host. Pictures and GIF loops decrypt when shown; a video when play is pressed. The
//! video plays through the same `clmedia://` data-source path as a linked video, served from memory: the plaintext never touches the disk
//! (the ciphertext is cached like any embed picture).
use std::sync::Arc;

use serde_json::Value;

use crate::engine::Engine;
use crate::link_embeds as le;
use crate::{Result, SyncError};

/// The type of a media file's first bytes, for checking a decrypted copy (desktop `sniffMediaMime`); None when it is not media.
pub fn sniff_media_mime(b: &[u8]) -> Option<&'static str> {
    if b.len() >= 8 && b[..4] == [0x89, 0x50, 0x4e, 0x47] { return Some("image/png"); }
    if b.len() >= 3 && b[..3] == [0xff, 0xd8, 0xff] { return Some("image/jpeg"); }
    if b.len() >= 6 && &b[..4] == b"GIF8" { return Some("image/gif"); }
    if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" { return Some("image/webp"); }
    if b.len() >= 4 && b[..4] == [0x1a, 0x45, 0xdf, 0xa3] { return Some("video/webm"); }
    if b.len() >= 12 && &b[4..8] == b"ftyp" { return Some(if &b[8..12] == b"qt  " { "video/quicktime" } else { "video/mp4" }); }
    None
}

/// Do decrypted bytes really match the declared media type? (mp4 / QuickTime are one family.)
pub fn copy_matches_mime(declared: &str, head: &[u8]) -> bool {
    let fam = |m: &str| if m == "video/quicktime" { "video/mp4".to_owned() } else { m.to_owned() };
    sniff_media_mime(head).is_some_and(|got| fam(got) == fam(declared))
}

/// Desktop `siteOf`: the approximate registrable domain (the last two labels, three when the second-level label is a short public-suffix
/// part like co.uk / com.au).
pub fn site_of(hostname: &str) -> String {
    let l = hostname.to_lowercase();
    let parts: Vec<&str> = l.trim_end_matches('.').split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 2 { return parts.join("."); }
    let sld = parts[parts.len() - 2];
    let n = if ["co", "com", "net", "org", "gov", "edu", "ac", "or", "ne", "go"].contains(&sld) && parts[parts.len() - 1].chars().count() == 2 { 3 } else { 2 };
    parts[parts.len() - n..].join(".")
}

/// Is a sender-named media file on the SAME SITE as the visible link? A reader only loads / plays a file the link's own site serves, so a
/// message cannot make a reader fetch an unrelated host it never showed.
pub fn is_same_site(a: &str, b: &str) -> bool {
    match (url::Url::parse(a), url::Url::parse(b)) {
        (Ok(x), Ok(y)) if x.scheme() == "https" && y.scheme() == "https" => site_of(x.host_str().unwrap_or_default()) == site_of(y.host_str().unwrap_or_default()),
        _ => false,
    }
}

impl Engine {
    /// The decrypted copy of an embed's media (`media.file`, validated against `mime`), or an error = draw the sender's picture / the link
    /// card. Downloaded from Cipherline's storage only; ciphertext cached like any embed picture.
    pub async fn embed_media_copy(&self, file: &Value, mime: &str) -> Result<Vec<u8>> {
        let bad = || SyncError::State("This copy couldn't be opened.".into());
        let f = le::sanitize_media_file(Some(file), mime).ok_or_else(bad)?;
        let att = f["attachment_id"].as_str().ok_or_else(bad)?.to_owned();
        let key = format!("{}.{}", f["file_key_b64"].as_str().unwrap_or_default(), f["file_nonce_b64"].as_str().unwrap_or_default());
        let size = f["byte_size"].as_u64().unwrap_or(0) as usize;
        let path = self.avatar_cache_path(&att);
        let mut plain = None;
        if let Some(p) = &path { if let Ok(ct) = tokio::fs::read(p).await { plain = crate::avatars::decrypt(&key, &ct).await; } }
        if plain.is_none() {
            let url = self.api.attachment_download_url(&att).await.map_err(|_| bad())?;
            // The ciphertext is the plaintext + the 16-byte GCM tag; never more than the copy cap allows.
            let ct = self.get_capped_image_blob(&att, &url, le::media_copy_cap(mime) as usize + 1024).await.ok_or_else(bad)?;
            plain = crate::avatars::decrypt(&key, &ct).await;
            if plain.is_some() {
                if let Some(p) = path {
                    if let Some(dir) = p.parent() { let _ = tokio::fs::create_dir_all(dir).await; }
                    let _ = tokio::fs::write(&p, &ct).await;
                }
            }
        }
        let plain = plain.ok_or_else(bad)?;
        if size != 0 && plain.len() != size { return Err(bad()); }
        if !copy_matches_mime(mime, &plain) { return Err(bad()); }
        Ok(plain)
    }

    /// PLAY a video copy (only on the user's press): a `clmedia://` handle the platform player streams it from, served from memory.
    pub async fn play_embed_copy(&self, file: &Value, mime: &str) -> Result<String> {
        if !mime.starts_with("video/") { return Err(SyncError::State("not a video".into())); }
        let bytes = self.embed_media_copy(file, mime).await?;
        Ok(crate::embed_media_proxy::register_bytes(Arc::new(bytes), mime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> Value { serde_json::from_str(include_str!("../../../test-vectors/link-embeds-media.json")).unwrap() }

    #[test]
    fn same_site_equals_desktop() {
        let v = vectors();
        for c in v["same_site"].as_array().unwrap() { assert_eq!(is_same_site(c["a"].as_str().unwrap(), c["b"].as_str().unwrap()), c["output"].as_bool().unwrap(), "{c}"); }
        for c in v["site_of"].as_array().unwrap() { assert_eq!(site_of(c["host"].as_str().unwrap()), c["output"].as_str().unwrap(), "{c}"); }
    }

    #[test]
    fn a_decrypted_copy_must_be_the_declared_type() {
        let gif = b"GIF89a\x01\x00\x01\x00";
        assert!(copy_matches_mime("image/gif", gif));
        assert!(!copy_matches_mime("image/png", gif));
        let mov = b"\x00\x00\x00\x14ftypqt  \x00\x00";
        assert!(copy_matches_mime("video/mp4", mov) && copy_matches_mime("video/quicktime", b"\x00\x00\x00\x14ftypisom\x00\x00"));
        assert!(!copy_matches_mime("video/mp4", b"<!doctype html>"));
    }

    #[test]
    fn the_contract_keeps_copies_and_animation_exactly_as_desktop() {
        let v = vectors();
        for c in v["singles"].as_array().unwrap() {
            assert_eq!(le::sanitize_link_embed(&c["input"]).unwrap_or(Value::Null), c["output"], "{}", c["input"]);
        }
        let e: Vec<Value> = v["attachment_ids"]["embeds"].as_array().unwrap().clone();
        assert_eq!(serde_json::to_value(le::attachment_ids(Some(&Value::Array(e.clone())))).unwrap(), v["attachment_ids"]["output"]);
        assert_eq!(le::report_text(&e), v["report"]["output"].as_str().unwrap());
        for c in v["copy_caps"].as_array().unwrap() { assert_eq!(le::media_copy_cap(c["mime"].as_str().unwrap()), c["cap"].as_i64().unwrap()); }
    }
}
