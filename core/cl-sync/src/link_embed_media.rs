//! Link embeds on the RECEIVER: settings, the sender's preview pictures, "Remove embed", and the play-time media fetch
//! (desktop ece717be4: `hooks/usePrivacySettings.ts` showEmbeds, `utils/embedPrefs.ts`, `components/embeds/useEmbedThumb.ts`,
//! ChatPane `removeLinkEmbed`, `electron/media-embed/*`).
//!
//! Privacy rules (docs/plans/embeds.md §2, §6):
//!   - drawing a sender's preview contacts NOBODY but Cipherline's own storage: the picture is inline in the message or an
//!     ordinary encrypted attachment (downloaded + AES-256-GCM decrypted with the key the message carries), checked to be
//!     the declared image type by magic bytes;
//!   - a video's provider is contacted only when the user presses play, and only through [`crate::public_fetch`]'s guarded
//!     client (https, public addresses only after DNS resolution, checked on every redirect, no cookies, no referrer), on
//!     that provider's own hosts ([`crate::link_providers::media_host_allowed`]); the platform player pulls the bytes through the
//!     core ([`crate::embed_media_proxy`]: open / read / close on a `clmedia://` handle registered here for a link on screen);
//!   - URLs and titles are never logged.
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::link_embeds as le;
use crate::link_providers as lp;
use crate::{Result, SyncError};

/// "Show embeds" (Settings → Privacy), desktop `cipherline_privacy_settings.showEmbeds`, default ON, backed up.
pub const SHOW_EMBEDS_KEY: &str = "privacy.show_embeds";
/// "Compact embeds" (Settings → Appearance → Link previews), desktop `cipherline_embed_prefs.compact`, default OFF,
/// per device (never backed up).
pub const COMPACT_EMBEDS_KEY: &str = "appearance.compact_embeds";

/// A thumbnail's ciphertext: the 150 KiB plaintext cap plus the GCM tag (and slack for a server-side envelope).
const THUMB_CIPHERTEXT_MAX: usize = le::THUMB_MAX_BYTES as usize + 1024;
const PAGE_MAX_BYTES: usize = 512 * 1024;
const OEMBED_MAX_BYTES: usize = 64 * 1024;

fn on(v: Option<String>, default: bool) -> bool {
    match v.as_deref() { Some("true" | "1") => true, Some("false" | "0") => false, _ => default }
}

impl Engine {
    pub fn show_embeds(&self) -> bool { on(self.setting(SHOW_EMBEDS_KEY), true) }
    pub fn compact_embeds(&self) -> bool { on(self.setting(COMPACT_EMBEDS_KEY), false) }

    /// The decoded bytes of a sender's preview picture (`thumb`, `author_icon`, a post image), or an error = draw the
    /// card without it (desktop: expired attachment 404, refused, wrong type). `image` is the VALIDATED EmbedImage JSON.
    pub async fn embed_image(&self, image: &Value) -> Result<Vec<u8>> {
        let bad = || SyncError::State("No picture".into());
        let img = le::sanitize_embed_image(Some(image)).ok_or_else(bad)?;
        let mime = img["mime"].as_str().unwrap_or_default().to_owned();
        let bytes = if let Some(b64) = img.get("inline_b64").and_then(Value::as_str) {
            cl_crypto::encoding::from_b64(b64).map_err(|_| bad())?
        } else {
            let att = img["attachment_id"].as_str().ok_or_else(bad)?.to_owned();
            let key = format!("{}.{}", img["file_key_b64"].as_str().unwrap_or_default(), img["file_nonce_b64"].as_str().unwrap_or_default());
            let size = img["byte_size"].as_u64().unwrap_or(0) as usize;
            let path = self.avatar_cache_path(&att);
            let mut plain = None;
            if let Some(p) = &path {
                if let Ok(ct) = tokio::fs::read(p).await { plain = crate::avatars::decrypt(&key, &ct).await; }
            }
            if plain.is_none() {
                let url = self.api.attachment_download_url(&att).await.map_err(|_| bad())?;
                let ct = self.get_capped_image_blob(&att, &url, THUMB_CIPHERTEXT_MAX).await.ok_or_else(bad)?;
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
            plain
        };
        if !le::image_magic_matches(&mime, &bytes) { return Err(bad()); }
        Ok(bytes)
    }

    /// "Remove embed" on your own message (desktop ChatPane `removeLinkEmbed`): an edit with the same text, font, size and
    /// `#channel` links, and `embeds` = the message's valid previews minus the one for `url` (an empty list removes them).
    pub fn remove_embed(&self, message_id: &str, url: &str) -> Result<()> {
        let (m, me) = self.mine(message_id)?;
        if m.kind != "text" { return Err(SyncError::State("only text messages have link previews".into())); }
        if matches!(m.status.as_str(), "pending" | "failed") { return Err(SyncError::State("This message hasn't been sent yet.".into())); }
        let content: Value = serde_json::from_str(&m.content_json).unwrap_or(json!({}));
        let text = content.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
        let rest = le::without_embed(&content, url);
        let mut control = json!({ "type": "edit", "target_id": message_id, "text": text, "embeds": rest });
        if let Some(r) = content.get("channel_refs").filter(|r| r.as_array().is_some_and(|a| !a.is_empty())) { control["channel_refs"] = r.clone(); }
        for k in ["font", "size"] { if let Some(v) = content.get(k).filter(|v| v.is_string()) { control[k] = v.clone(); } }
        let mut v = content.clone();
        le::with_edit(&mut v, &control);
        self.with_store(|s| cl_store::repo::apply_edit(s.conn(), &m.conversation_id, message_id, &me, &v.to_string(), &text, &cl_crypto::time::to_iso(cl_net::api::now_ms())))?;
        self.emit(crate::engine::EngineEvent::MessagesChanged(vec![m.conversation_id.clone()]));
        self.queue_control(&m.conversation_id, control)
    }

    /// The title + channel of a YouTube video from YouTube's public oEmbed (desktop `youTubeMetaFor`), for a LOCAL YouTube
    /// card (a link with no sender preview) — fetched only while "Load images from links" is not Never, like the poster.
    pub async fn youtube_meta(&self, id: &str) -> Result<(String, String)> {
        if !le::is_player_id("youtube", id) { return Err(SyncError::State("Not a YouTube video".into())); }
        let url = format!("https://www.youtube.com/oembed?url={}&format=json", url::form_urlencoded::byte_serialize(format!("https://www.youtube.com/watch?v={id}").as_bytes()).collect::<String>());
        let (body, ctype) = crate::public_fetch::fetch_capped(embed_client()?, &url, OEMBED_MAX_BYTES).await.ok_or_else(|| SyncError::State("unavailable".into()))?;
        if !ctype.contains("json") { return Err(SyncError::State("unavailable".into())); }
        let v: Value = serde_json::from_slice(&body).map_err(|_| SyncError::State("unavailable".into()))?;
        let title = le::clean_embed_text(v.get("title"), 200).ok_or_else(|| SyncError::State("unavailable".into()))?;
        Ok((title, le::clean_embed_text(v.get("author_name"), 120).unwrap_or_default()))
    }

    /// PLAY: the `clmedia://` handle the platform player pulls a video embed through (embed_media_proxy). Only on the user's
    /// press. `sender_media`: the sender's `media.url` (validated), tried first when it is on the provider's own media host;
    /// else (or `fresh`, after it failed: Medal's signed URLs last ~6.5 h) the clip page is fetched now and read
    /// (desktop `registerSenderClipMedia` / `resolveClip` / `registerDirectMedia` / `registerSenderPostMedia`).
    pub async fn play_embed_media(&self, link: &str, sender_media: Option<&str>, fresh: bool) -> Result<String> {
        let refused = || SyncError::State("This video can't be played here.".into());
        let target: (String, MediaHosts) = if let Some(post) = lp::post_provider(link) {
            // A post's video: only its own media host (video.twimg.com / v.redd.it), a video path.
            let m = sender_media.ok_or_else(refused)?;
            let u = url::Url::parse(m).map_err(|_| refused())?;
            let host_ok = |h: &str| if post == "x" { h == "video.twimg.com" } else { h == "v.redd.it" };
            if u.scheme() != "https" || !host_ok(u.host_str().unwrap_or_default()) || !video_path(u.path()) { return Err(refused()); }
            (u.to_string(), MediaHosts::Post(post))
        } else if let Some(clip) = lp::clip_link_of(link) {
            let from_sender = sender_media.filter(|_| !fresh).and_then(|m| url::Url::parse(m).ok())
                .filter(|u| u.scheme() == "https" && u.port().is_none() && u.username().is_empty() && lp::media_host_allowed(clip.provider, u.host_str().unwrap_or_default()) && !image_path(u.path()))
                .map(|u| u.to_string());
            let url = match (from_sender, &clip.direct_url) {
                (Some(u), _) => u,
                (None, Some(d)) => d.clone(),
                (None, None) => self.resolve_clip_page(&clip).await?,
            };
            (url, MediaHosts::Clip(clip.provider))
        } else if lp::is_direct_video_url(link) {
            (url::Url::parse(link).map_err(|_| refused())?.to_string(), MediaHosts::Any)
        } else if let Some(m) = sender_media.filter(|m| *m == link || crate::embed_copy_read::is_same_site(link, m)) {
            // A video file on the link's OWN site that the sender found by its bytes (an extensionless link, a page's og:video, a short
            // silent loop; desktop 2026-11-24 `directMedia`): played like a direct video link, never an unrelated host.
            let u = url::Url::parse(m).map_err(|_| refused())?;
            if u.scheme() != "https" || !u.username().is_empty() || u.port().is_some() { return Err(refused()); }
            (u.to_string(), MediaHosts::Any)
        } else {
            return Err(refused());
        };
        crate::embed_media_proxy::register_async(&target.0, target.1).await.map_err(|_| refused())
    }

    /// The video file a SENDER's frame grab may read for `link`: the media the sender's own unfurler found (`media`), accepted only by the rules
    /// that govern playing it (a post's own media host, a clip provider's media hosts, a direct video link itself). None = not grabbable.
    /// Never fetches; the bytes go through the same guarded client as playback (`embed_media_proxy`).
    pub(crate) fn grab_target(link: &str, media: &str) -> Option<(String, MediaHosts)> {
        let u = url::Url::parse(media).ok()?;
        if u.scheme() != "https" || !u.username().is_empty() || u.port().is_some() { return None; }
        let host = u.host_str().unwrap_or_default();
        if let Some(post) = lp::post_provider(link) {
            let host_ok = if post == "x" { host == "video.twimg.com" } else { host == "v.redd.it" };
            return (host_ok && video_path(u.path())).then(|| (u.to_string(), MediaHosts::Post(post)));
        }
        if let Some(clip) = lp::clip_link_of(link) {
            return (lp::media_host_allowed(clip.provider, host) && !image_path(u.path())).then(|| (u.to_string(), MediaHosts::Clip(clip.provider)));
        }
        if lp::is_direct_video_url(link) && media == link { return Some((u.to_string(), MediaHosts::Any)); }
        None
    }

    /// Fetch a clip PAGE (on the user's press) and read the video it publishes (desktop clip-page.ts). Cached 20 min.
    async fn resolve_clip_page(&self, clip: &lp::ClipLink) -> Result<String> {
        let none = || SyncError::State("This clip has no video we can play.".into());
        let page = clip.page_url.clone().ok_or_else(none)?;
        if let Some(hit) = crate::embed_media_proxy::clip_cache_get(&page) { return Ok(hit); }
        let u = url::Url::parse(&page).map_err(|_| none())?;
        if !lp::page_host_allowed(clip.provider, u.host_str().unwrap_or_default()) { return Err(none()); }
        let (body, ctype) = crate::public_fetch::fetch_capped(embed_client()?, &page, PAGE_MAX_BYTES).await.ok_or_else(|| SyncError::State("Couldn't reach the clip's site.".into()))?;
        if !ctype.contains("html") { return Err(none()); }
        let html = String::from_utf8_lossy(&body);
        let media = crate::embed_media_proxy::parse_clip_page(&html, clip.provider).ok_or_else(none)?;
        crate::embed_media_proxy::clip_cache_put(&page, &media);
        Ok(media)
    }
}

impl Engine {
    /// Upload a (re-encoded) preview picture as an encrypted attachment and return its EmbedImage JSON (desktop
    /// `uploadThumb`: fresh AES-256-GCM key + IV, MIME `application/octet-stream`). ≤ 12 KiB rides inline instead.
    /// Used by `cl-cli send-embeds` fixtures; the phone's sender side (lane embeds-send) may use it as well.
    pub async fn upload_embed_image(&self, conversation_id: &str, bytes: &[u8], mime: &str, width: u32, height: u32) -> Result<Value> {
        if !le::THUMB_MIMES.contains(&mime) || !le::image_magic_matches(mime, bytes) { return Err(SyncError::State("not a preview picture".into())); }
        if bytes.len() as i64 > le::THUMB_MAX_BYTES { return Err(SyncError::State("picture too large".into())); }
        if bytes.len() as i64 <= le::THUMB_INLINE_MAX_BYTES {
            return Ok(json!({ "mime": mime, "width": width, "height": height, "inline_b64": cl_crypto::encoding::b64(bytes) }));
        }
        let mut key = [0u8; 32];
        let mut iv = [0u8; 12];
        rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut key);
        rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut iv);
        let plain = bytes.to_vec();
        let ct = cl_crypto::blob::seal(&key, &iv, &plain).map_err(|e| SyncError::Crypto(e.to_string()))?;
        let init = self.api.initiate_attachment(ct.len() as u64, "application/octet-stream", conversation_id, self.server_of_channel(conversation_id).is_some()).await?;
        self.api.put_blob(&init.upload_url, "application/octet-stream", ct, |_| {}).await?;
        Ok(json!({ "mime": mime, "width": width, "height": height, "attachment_id": init.attachment_id, "file_key_b64": cl_crypto::encoding::b64(&key),
            "file_nonce_b64": cl_crypto::encoding::b64(&iv), "byte_size": bytes.len() }))
    }

    /// Edit your own text message to `text` with these previews (`embeds`: Some(array) replaces, Some(empty) removes, None
    /// leaves the field out = readers keep the original's), keeping its font / size / `#channel` links (desktop's edit
    /// with a rebuilt `embeds`). Used by "Remove embed" fixtures and the sender lane's re-built previews.
    pub fn edit_with_embeds(&self, message_id: &str, text: &str, embeds: Option<&[Value]>) -> Result<()> {
        self.edit_with_embeds_flagged(message_id, text, embeds, false)
    }

    /// [`Self::edit_with_embeds`]; `embeds_only` = a late link preview (desktop lateAttach: same text, refs, font and size, new
    /// `embeds`, flagged `embeds_only: true`), which every reader — this device too — leaves unmarked when
    /// `link_embeds::is_embeds_only_edit` holds.
    pub fn edit_with_embeds_flagged(&self, message_id: &str, text: &str, embeds: Option<&[Value]>, embeds_only: bool) -> Result<()> {
        let (m, me) = self.mine(message_id)?;
        if m.kind != "text" { return Err(SyncError::State("only text messages can be edited".into())); }
        let content: Value = serde_json::from_str(&m.content_json).unwrap_or(json!({}));
        let mut control = json!({ "type": "edit", "target_id": message_id, "text": text });
        if let Some(e) = embeds { control["embeds"] = Value::Array(le::sanitize_link_embeds(Some(&Value::Array(e.to_vec())), &crate::format::plain::embed_urls_of(text))); }
        if embeds_only { control["embeds_only"] = true.into(); }
        if let Some(r) = content.get("channel_refs").filter(|r| r.as_array().is_some_and(|a| !a.is_empty())) { control["channel_refs"] = r.clone(); }
        for k in ["font", "size"] { if let Some(v) = content.get(k).filter(|v| v.is_string()) { control[k] = v.clone(); } }
        let mut v = content.clone();
        v["text"] = text.into();
        le::with_edit(&mut v, &control);
        self.with_store(|s| le::store_edit(s.conn(), &m.conversation_id, message_id, &me, &m.content_json, &v, text, &control, &cl_crypto::time::to_iso(cl_net::api::now_ms())))?;
        self.emit(crate::engine::EngineEvent::MessagesChanged(vec![m.conversation_id.clone()]));
        self.queue_control(&m.conversation_id, control)
    }
}

/// Which hosts a registered media URL (and its redirects) may be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaHosts { Clip(&'static str), Post(&'static str), Any }

impl MediaHosts {
    pub fn allows(self, host: &str) -> bool {
        match self {
            MediaHosts::Clip(p) => lp::media_host_allowed(p, host),
            MediaHosts::Post(p) => if p == "x" { host == "video.twimg.com" } else { host == "v.redd.it" },
            MediaHosts::Any => true,
        }
    }
}

fn video_path(p: &str) -> bool { let p = p.to_ascii_lowercase(); [".mp4", ".m4v", ".webm", ".mov"].iter().any(|e| p.ends_with(e)) }
fn image_path(p: &str) -> bool { let p = p.to_ascii_lowercase(); [".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif"].iter().any(|e| p.ends_with(e)) }

/// The guarded client (public addresses only, checked per hop; no cookies, no referrer) — one per process.
pub(crate) fn embed_client() -> Result<&'static cl_net::reqwest::Client> {
    static C: std::sync::OnceLock<std::result::Result<cl_net::reqwest::Client, String>> = std::sync::OnceLock::new();
    C.get_or_init(crate::public_fetch::guarded_client).as_ref().map_err(|e| SyncError::State(e.clone()))
}
