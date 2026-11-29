//! Link embeds under a text message — desktop ChatPane's `MessageEmbed`, `ServerInviteEmbed`,
//! `utils/imageHosts.ts` and `utils/youtubeLink.ts`. Everything here is decided on this device:
//! no link-preview server exists, and nothing is fetched unless the rules below allow it.
//!
//! Up to three distinct links per message, each one of:
//!   - a Cipherline invite (`https://cipherline.chat/invite/CODE`) → the invite card;
//!   - a YouTube video → the player card;
//!   - a KLIPY media URL → the KLIPY rules (opt-in or tap to load);
//!   - an image URL (by extension, or a known media-only host) → inline, loading automatically
//!     only as `privacy.image_auto_load` allows (always / known hosts (default) / never);
//!   - anything else → the plain link card (domain, path, the URL).
//! A message that is nothing but an image or invite link hides its text (desktop T18).
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use crate::engine::Engine;
use crate::{Result, SyncError};

#[derive(Clone, Debug, PartialEq)]
pub enum Embed {
    Invite { code: String },
    YouTube { id: String, url: String },
    Klipy { url: String },
    Image { url: String, auto_load: bool, gif: bool },
    Link { url: String, domain: String, path: String },
    /// A preview the SENDER built inside the encrypted message (`link_embeds`), validated against the links this reader
    /// found in the text. `display` is how it is drawn: `web` (card), `youtube`, `video` (clip / file player), `frame`
    /// (Twitch / TikTok player), `post` (X / Reddit card) — decided from the reader's own parse of the link.
    Sender { embed: serde_json::Value, display: &'static str, gif_auto: bool },
    /// Desktop `LocalLinkCard` (2026-11-23 fixes): a link with no sender preview and no local media gets the MINIMAL web card
    /// built from the link alone (`{ url, kind: card, site: host }`); nothing is fetched.
    LocalCard { embed: serde_json::Value },
    /// A video built from the link alone (desktop VideoLinkEmbed / GifLoopEmbed): a direct file or a clip page.
    /// `gif_loop`: a Tenor / GIPHY / Imgur .gifv loop, drawn and played like a GIF.
    Video { url: String, gif_loop: bool, auto_load: bool },
    /// A Twitch / TikTok player the link itself names (desktop `localPlayerFor`): click to play, nothing before.
    Frame { url: String, provider: String, id: String },
}

/// Desktop SenderEmbed's dispatch (origin/main, with embeds-media-everywhere 2026-11-24): how a validated sender embed is drawn, or None =
/// the link's local embed instead (a YouTube / Twitch / TikTok id that is not the one the visible link names, a `post` on a link that is no
/// post, an `image` without media). Displays:
///   `youtube` · `frame` (Twitch / TikTok) · `post` (X / Reddit) · `web` (card) ·
///   `gif`     a GIF-like loop at its real shape: a GIF host's link whatever kind the sender gave it, or `video` + `media.loop` (a short silent
///             video found by its bytes, on any site, or its copy);
///   `image`   a picture / GIF at its real size: the sender's COPY (`media.file`) when there is one, else the file when it is the link itself,
///             on the link's own site or on a known image CDN (anything else is drawn as its card: no remote load of an unrelated host);
///   `klipy`   KLIPY's GIF (a KLIPY page link) under KLIPY's opt-in;
///   `video`   the clip / file player: a clip page, a direct video link, a copy, or a file on the link's own site.
pub fn sender_display(e: &serde_json::Value) -> Option<&'static str> {
    use crate::link_providers as lp;
    let url = e.get("url")?.as_str()?;
    let kind = e.get("kind")?.as_str()?;
    let player = |k: &str| e.get("player").and_then(|p| p.get(k)).and_then(serde_json::Value::as_str);
    let m = e.get("media");
    let ms = |k: &str| m.and_then(|m| m.get(k));
    let media_url = ms("url").and_then(serde_json::Value::as_str);
    let has_file = ms("file").is_some();
    let gif_host = lp::clip_link_of(url).as_ref().and_then(lp::gif_loop_media_host).is_some();
    match kind {
        "player" if player("provider") == Some("youtube") => (lp::parse_youtube_link(url).map(|l| l.id).as_deref() == player("id")).then_some("youtube"),
        "player" => lp::trusted_frame_player(url, player("provider")?, player("id")?).then_some("frame"),
        "post" => lp::post_provider(url).map(|_| "post"),
        "video" if gif_host || ms("loop") == Some(&serde_json::Value::Bool(true)) => Some("gif"),
        "image" => {
            let mu = media_url?;
            if !has_file && crate::klipy::is_media_url(mu) { return Some("klipy"); }
            let known = url::Url::parse(mu).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).is_some_and(|h| host_known(&h, false));
            let loadable = mu == url || crate::embed_copy_read::is_same_site(url, mu) || known;
            Some(if has_file || loadable { "image" } else { "web" })
        }
        "video" => {
            if lp::clip_link_of(url).is_some() || lp::is_direct_video_url(url) || has_file { return Some("video"); }
            Some(if media_url.is_some_and(|mu| mu == url || crate::embed_copy_read::is_same_site(url, mu)) { "video" } else { "web" })
        }
        "card" => Some("web"),
        _ => None,
    }
}

/// Desktop `isBareMediaLinkMessage`: the text is just one link whose embed is a picture / GIF. Its text is hidden ONLY while the embed shows
/// a picture that really rendered (desktop `[data-embed-rendered="media"]`, 2026-11-24 "never an invisible message"): a pending, blocked,
/// failed or expired picture, or Show embeds off, leaves the link visible.
pub fn is_bare_media_link(text: &str, raw: Option<&serde_json::Value>) -> bool {
    let t = text.trim();
    if t.is_empty() || t.chars().any(char::is_whitespace) || !(t.starts_with("http://") || t.starts_with("https://")) { return false; }
    if is_image_url(t) { return true; }
    if crate::link_providers::clip_link_of(t).as_ref().and_then(crate::link_providers::gif_loop_media_host).is_some() { return true; }
    let urls = crate::format::plain::embed_urls_of(t);
    if urls.len() != 1 { return false; }
    let list = crate::link_embeds::sanitize_link_embeds(raw, &urls);
    list.first().is_some_and(|e| {
        let k = e.get("kind").and_then(serde_json::Value::as_str);
        k == Some("image") || (k == Some("video") && e.get("media").and_then(|m| m.get("loop")) == Some(&serde_json::Value::Bool(true)))
    })
}

/// Desktop ChatPane's embed row for one text message (2026-11-23): every link the reader embeds (`embed_urls_of`), the
/// first five when the sender built any preview, else the first three. Per link: a theme link and an invite are always
/// drawn locally; then the sender's validated preview; else the link's local embed (at most three of those). With
/// "Show embeds" off only theme links and invites remain (no request to any linked site, no preview thumbnail).
pub fn row_embeds(text: &str, raw: Option<&serde_json::Value>, auto_mode: &str, show: bool) -> Vec<Embed> {
    let all = crate::format::plain::embed_urls_of(text);
    let sent = if raw.and_then(serde_json::Value::as_array).is_some_and(|a| !a.is_empty()) && !text.is_empty() {
        crate::link_embeds::sanitize_link_embeds(raw, &all)
    } else { vec![] };
    let cap = if sent.is_empty() { 3 } else { 5 };
    let mut local = 0;
    let mut out = Vec::new();
    for url in all.into_iter().take(cap) {
        if crate::app_theme::link::is_theme_link_url(&url) {
            out.push(Embed::Link { url, domain: String::new(), path: String::new() });
            continue;
        }
        if let Some(code) = invite_code(&url) { out.push(Embed::Invite { code }); continue; }
        if !show { continue; }
        if let Some(e) = sent.iter().find(|e| e.get("url").and_then(serde_json::Value::as_str) == Some(url.as_str())) {
            if let Some(display) = sender_display(e) {
                // A GIF loop / picture loads like an image from its media host (desktop GifLoopEmbed / ImageLinkEmbed: shouldAutoLoadImage);
                // the sender's COPY comes from Cipherline's own storage, so it always shows at once (no linked host is contacted).
                let has_copy = e.get("media").and_then(|m| m.get("file")).is_some();
                let host = crate::link_providers::clip_link_of(&url).as_ref().and_then(crate::link_providers::gif_loop_media_host).map(str::to_owned)
                    .or_else(|| e.get("media").and_then(|m| m.get("url")).and_then(serde_json::Value::as_str).and_then(|u| url::Url::parse(u).ok()).and_then(|u| u.host_str().map(str::to_ascii_lowercase)));
                let gif_auto = has_copy || host.is_some_and(|h| match auto_mode { "always" => true, "never" => false, _ => host_known(&h, false) });
                out.push(Embed::Sender { embed: e.clone(), display, gif_auto });
                continue;
            }
        }
        local += 1;
        if local > 3 { continue; }
        out.push(local_embed(url, auto_mode));
    }
    out
}

/// Desktop `MessageEmbed` for a link without a sender preview (`embedKindOf` order: youtube, video, clip, image, then a
/// Twitch / TikTok player the link names, then the plain link card).
pub fn local_embed(url: String, auto_mode: &str) -> Embed {
    use crate::link_providers as lp;
    if let Some(id) = youtube_id(&url) { return Embed::YouTube { id, url }; }
    let clip = lp::clip_link_of(&url);
    if lp::is_direct_video_url(&url) || clip.is_some() {
        let loop_host = clip.as_ref().and_then(lp::gif_loop_media_host);
        // A GIF-like loop auto-loads like an image (desktop GifLoopEmbed: shouldAutoLoadImage on its media host).
        let auto_load = loop_host.is_some_and(|h| match auto_mode { "always" => true, "never" => false, _ => host_known(h, false) });
        return Embed::Video { url, gif_loop: loop_host.is_some(), auto_load };
    }
    // (an http image link is never loaded: desktop fetches https only; it gets the minimal card below)
    if is_image_url(&url) && split(&url).is_some_and(|s| s.0 == "https") {
        if crate::klipy::is_media_url(&url) { return Embed::Klipy { url }; }
        let host = split(&url).map(|s| s.1).unwrap_or_default();
        let auto_load = match auto_mode { "always" => true, "never" => false, _ => host_known(&host, false) };
        let gif = split(&url).is_some_and(|s| s.2.to_ascii_lowercase().ends_with(".gif"));
        return Embed::Image { url, auto_load, gif };
    }
    if let Some(r) = lp::twitch_ref_of(&url) { return Embed::Frame { provider: "twitch".into(), id: lp::twitch_player_id(&r), url }; }
    if let Some(id) = lp::tiktok_ref_of(&url).and_then(|r| r.id) { return Embed::Frame { provider: "tiktok".into(), id, url }; }
    // Any other link: the minimal web card from the link alone (desktop LocalLinkCard): no request, no third-party metadata.
    let site = crate::link_providers::host_of(&url);
    Embed::LocalCard { embed: serde_json::json!({ "url": url, "kind": "card", "site": if site.is_empty() { url.clone() } else { site } }) }
}

/// Hosts desktop treats as image CDNs: (host, suffix match, any path is an image).
const KNOWN_IMAGE_HOSTS: [(&str, bool, bool); 6] = [
    (".giphy.com", true, false),
    (".tenor.com", true, false),
    ("i.imgur.com", false, true),
    ("cdn.discordapp.com", false, false),
    ("media.discordapp.net", false, false),
    ("pbs.twimg.com", false, true),
];

/// (scheme, host, path, query) of an http(s) URL; None for anything else or with userinfo.
fn split(url: &str) -> Option<(&str, String, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme_l = scheme.to_ascii_lowercase();
    if scheme_l != "https" && scheme_l != "http" { return None; }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.contains('@') || authority.is_empty() { return None; }
    let host = authority.split(':').next()?.to_ascii_lowercase();
    // The host this module classifies (known CDN or not) MUST be the host the fetch connects to. `\` ends the authority for a
    // WHATWG parser (reqwest) but not for the slicing above, so `https://evil.example\.tenor.com/p.gif` looked like a tenor.com
    // image and auto-loaded from evil.example (security-1 F-05). Anything the URL parser reads differently is not an embed.
    if url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).as_deref() != Some(host.as_str()) { return None; }
    let tail = &rest[end..];
    let tail = tail.split('#').next().unwrap_or("");
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    Some((if scheme_l == "https" { "https" } else { "http" }, host, path, query))
}

fn host_known(host: &str, extensionless_only: bool) -> bool {
    KNOWN_IMAGE_HOSTS.iter().any(|(h, suffix, extless)| (!extensionless_only || *extless) && if *suffix { host.ends_with(h) } else { host == *h })
}

pub fn is_image_url(url: &str) -> bool {
    let Some((_, host, path, _)) = split(url) else { return false };
    let p = path.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".gif", ".webp", ".avif", ".bmp"].iter().any(|e| p.ends_with(e)) || host_known(&host, true)
}

/// Desktop `extractYouTubeId` (= `parseYouTubeLink(url).id`): YouTube's own hosts only (incl. music.youtube.com),
/// youtu.be/ID, /watch?v=ID, /embed|shorts|live/ID.
pub fn youtube_id(url: &str) -> Option<String> {
    crate::link_providers::parse_youtube_link(url).map(|l| l.id)
}

/// The poster image for a YouTube video id: desktop's own `https://img.youtube.com/vi/ID/mqdefault.jpg` (PinnedMessagesPanel).
/// Built here from a validated id, so the host is pinned and a caller cannot turn the thumbnail path into a fetch of anything else.
pub fn youtube_thumbnail_url(id: &str) -> Option<String> {
    (id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then(|| format!("https://img.youtube.com/vi/{id}/mqdefault.jpg"))
}

/// Desktop INVITE_URL_RE: exactly `https?://cipherline.chat/invite/CODE`.
pub fn invite_code(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://cipherline.chat/invite/").or_else(|| lower.strip_prefix("http://cipherline.chat/invite/"))?;
    let code = &url[url.len() - rest.len()..];
    (!code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then(|| code.to_owned())
}

/// The embeds under one text message (at most three distinct links).
pub fn embeds(text: &str, auto_mode: &str) -> Vec<Embed> {
    let mut seen: Vec<String> = Vec::new();
    // Desktop embedUrlsOf: bare URLs and masked-link destinations; never a URL in code, inside a spoiler (a card would
    // show what it hides), in a link's label, or written `<url>` (the sender opted out of the embed).
    for u in crate::format::plain::embed_urls_of(text) {
        if !seen.contains(&u) { seen.push(u); }
        if seen.len() == 3 { break; }
    }
    seen.into_iter().map(|url| {
        if let Some(code) = invite_code(&url) { return Embed::Invite { code }; }
        if let Some(id) = youtube_id(&url) { return Embed::YouTube { id, url }; }
        if is_image_url(&url) {
            if crate::klipy::is_media_url(&url) { return Embed::Klipy { url }; }
            let host = split(&url).map(|s| s.1).unwrap_or_default();
            let auto_load = match auto_mode { "always" => true, "never" => false, _ => host_known(&host, false) };
            let gif = split(&url).is_some_and(|s| s.2.to_ascii_lowercase().ends_with(".gif"));
            return Embed::Image { url, auto_load, gif };
        }
        let (domain, path) = split(&url).map(|(_, h, p, _)| (h.trim_start_matches("www.").to_owned(), if p == "/" { String::new() } else { p.to_owned() })).unwrap_or_else(|| (url.clone(), String::new()));
        Embed::Link { url, domain, path }
    }).collect()
}

/// A message that is nothing but an invite link shows only its card (desktop `stripBareCardLinks`). A bare IMAGE link no longer hides its
/// text up front: see [`is_bare_media_link`] (hidden only once the picture really rendered, desktop 2026-11-24).
pub fn hides_text(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty() && !t.chars().any(char::is_whitespace) && (t.starts_with("http://") || t.starts_with("https://")) && invite_code(t).is_some()
}

/// Desktop `isPermanentInviteFailure`: the server said no for good. 404 = unknown code; **400 = "Invite expired" / "Invite
/// exhausted"** (`InvitesService.previewInvite`) — counting only 404/410 made every expired or used-up invite read as a
/// transient "Couldn't reach the server. Trying again…" with a retry loop. Anything else (429 throttle, 5xx, network) is
/// transient and retried.
pub fn invite_failure_is_permanent(status: Option<u16>) -> bool {
    matches!(status, Some(400 | 404 | 410))
}

/// An invite's preview (GET /invites/:code/preview).
#[derive(Clone, Debug, Default)]
pub struct InvitePreview {
    pub server_id: String,
    pub name: String,
    pub description: Option<String>,
    pub member_count: u64,
    /// "3d left", "5h left", "Expires soon", "Expired".
    pub expiry_label: Option<String>,
    /// "2 uses left".
    pub uses_label: Option<String>,
    pub joined: bool,
    /// The icon: attachment id + key + nonce (public by design; `image_with_key`).
    pub icon: Option<(String, String, String)>,
}

fn remote_client() -> Result<&'static cl_net::reqwest::Client> {
    static C: OnceLock<std::result::Result<cl_net::reqwest::Client, String>> = OnceLock::new();
    // Peer-chosen URLs: https only on every hop (N-01), public addresses only (checked on resolve and on every redirect) (F-05).
    C.get_or_init(|| crate::public_fetch::guarded_https_client(|_| true)).as_ref().map_err(|e| SyncError::State(e.clone()))
}

/// The client for an image on a KNOWN media CDN (it may load without a tap): every redirect hop must ALSO be a known CDN, so an open
/// redirect on one cannot send a reader's phone to an arbitrary host with no tap (security audit N-01).
fn known_client() -> Result<&'static cl_net::reqwest::Client> {
    static C: OnceLock<std::result::Result<cl_net::reqwest::Client, String>> = OnceLock::new();
    C.get_or_init(|| crate::public_fetch::guarded_https_client(|u| u.host_str().is_some_and(|h| host_known(&h.to_ascii_lowercase(), false))))
        .as_ref().map_err(|e| SyncError::State(e.clone()))
}

fn image_cache() -> &'static Mutex<VecDeque<(String, Vec<u8>)>> {
    static M: OnceLock<Mutex<VecDeque<(String, Vec<u8>)>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// Forget every cached remote image (sign-out / account switch).
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn reset_cache() { image_cache().lock().unwrap_or_else(|e| e.into_inner()).clear(); }

const REMOTE_IMAGE_MAX: usize = 20 * 1024 * 1024;

impl Engine {
    /// `always` · `known` (default: known image hosts only) · `never` (desktop imageAutoLoad).
    pub fn image_auto_load(&self) -> String {
        self.setting("privacy.image_auto_load").filter(|v| matches!(v.as_str(), "always" | "known" | "never")).unwrap_or_else(|| "known".into())
    }

    pub async fn invite_preview(&self, code: &str) -> Result<InvitePreview> {
        if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(SyncError::State("Invite unavailable".into()));
        }
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, &format!("/invites/{code}/preview"), None::<&()>, true).await
            .map_err(|e| SyncError::State(if invite_failure_is_permanent(e.status()) { "Invite expired".into() } else { "Invite unavailable".into() }))?;
        let sid = v["server_id"].as_str().unwrap_or_default().to_owned();
        let expiry_label = v["expires_at"].as_str().and_then(cl_crypto::time::parse_iso_ms).map(|at| {
            let ms = at - cl_net::api::now_ms();
            if ms <= 0 { "Expired".to_owned() }
            else if ms >= 86_400_000 { format!("{}d left", ms / 86_400_000) }
            else if ms >= 3_600_000 { format!("{}h left", ms / 3_600_000) }
            else { "Expires soon".to_owned() }
        });
        let uses_label = v["max_uses"].as_u64().filter(|m| *m > 0).map(|m| {
            let left = m.saturating_sub(v["uses"].as_u64().unwrap_or(0));
            format!("{left} use{} left", if left == 1 { "" } else { "s" })
        });
        Ok(InvitePreview {
            joined: self.servers().is_some_and(|s| s.iter().any(|x| x.server_id == sid)),
            server_id: sid,
            name: v["server_name"].as_str().unwrap_or("Server").chars().take(100).collect(),
            description: v["server_description"].as_str().map(|d| d.chars().take(300).collect()),
            member_count: v["member_count"].as_u64().unwrap_or(0),
            expiry_label, uses_label,
            icon: match (v["server_icon"].as_str(), v["server_icon_key_b64"].as_str(), v["server_icon_nonce_b64"].as_str()) {
                (Some(a), Some(k), Some(n)) if !a.is_empty() => Some((a.to_owned(), k.to_owned(), n.to_owned())),
                _ => None,
            },
        })
    }

    /// A YouTube video's poster (mqdefault, 320x180 JPEG), through the SAME guarded fetch as any peer-chosen image link
    /// (public addresses only, size cap, no referrer, no cookies). The only host contacted is `img.youtube.com`, as on desktop.
    pub async fn youtube_thumbnail(&self, id: &str) -> Result<Vec<u8>> {
        let url = youtube_thumbnail_url(id).ok_or_else(|| SyncError::State("Not a YouTube video".into()))?;
        self.remote_image(&url).await
    }

    /// An image link's bytes (http(s) image URLs only; ≤ 20 MB; memory only). Our own headers
    /// and cookies never go with it, and no referrer.
    pub async fn remote_image(&self, url: &str) -> Result<Vec<u8>> {
        if !is_image_url(url) || crate::klipy::is_media_url(url) { return Err(SyncError::State("Not an image link".into())); }
        if let Some(hit) = image_cache().lock().unwrap().iter().find(|(u, _)| u == url).map(|(_, b)| b.clone()) { return Ok(hit); }
        let bad = || SyncError::State("Couldn't load this image.".into());
        // https only (desktop: net:fetch-binary refuses anything else; the Rust core's sockets are outside the platforms' cleartext rules).
        let u = url::Url::parse(url).map_err(|_| bad())?;
        if u.scheme() != "https" { return Err(bad()); }
        let known = u.host_str().is_some_and(|h| host_known(&h.to_ascii_lowercase(), false));
        let client = if known { known_client()? } else { remote_client()? };
        let (bytes, ctype) = crate::public_fetch::fetch_capped(client, url, REMOTE_IMAGE_MAX).await.ok_or_else(bad)?;
        if !ctype.starts_with("image/") { return Err(bad()); }
        let mut c = image_cache().lock().unwrap();
        c.push_back((url.to_owned(), bytes.clone()));
        while c.len() > 24 { c.pop_front(); }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn expired_and_used_up_invites_are_permanent_failures() {
        // The dev API answers an expired / exhausted invite 400, an unknown code 404 (seen live).
        assert!(invite_failure_is_permanent(Some(400)));
        assert!(invite_failure_is_permanent(Some(404)));
        assert!(invite_failure_is_permanent(Some(410)));
        // Throttle / server / network trouble is transient: the retry loop, never "expired".
        for s in [Some(429), Some(500), Some(502), Some(503), Some(401), None] {
            assert!(!invite_failure_is_permanent(s), "{s:?}");
        }
    }
    use super::*;

    #[test]
    fn links_classify_like_desktop() {
        assert_eq!(youtube_id("https://youtu.be/dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(youtube_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(youtube_id("https://youtube.com/shorts/dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(youtube_id("https://evil.com/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(youtube_id("https://user@youtube.com/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(invite_code("https://cipherline.chat/invite/Kk3Qm9ZEE_U").as_deref(), Some("Kk3Qm9ZEE_U"));
        assert_eq!(invite_code("https://cipherline.chat/invite/a/b"), None);
        assert!(is_image_url("https://example.com/cat.PNG"));
        assert!(is_image_url("https://i.imgur.com/abc"));
        assert!(!is_image_url("https://imgur.com/abc"));
        let e = embeds("see https://media.tenor.com/x.gif and https://example.com/a.jpg and https://github.com/x/y and https://github.com/x/y and more https://z.io", "known");
        assert_eq!(e.len(), 3);
        assert!(matches!(&e[0], Embed::Image { auto_load: true, gif: true, .. }));
        assert!(matches!(&e[1], Embed::Image { auto_load: false, .. }));
        assert_eq!(e[2], Embed::Link { url: "https://github.com/x/y".into(), domain: "github.com".into(), path: "/x/y".into() });
        assert!(matches!(&embeds("https://static1.klipy.com/a/b.webp", "known")[0], Embed::Klipy { .. }));
        assert!(!hides_text(" https://example.com/a.png "), "a bare image link keeps its text until the picture renders (desktop 2026-11-24)");
        assert!(is_bare_media_link(" https://example.com/a.png ", None));
        assert!(hides_text("https://cipherline.chat/invite/abc"));
        assert!(!hides_text("look https://example.com/a.png"));
    }

    #[test]
    fn every_youtube_url_shape_yields_the_id_and_a_pinned_thumbnail_url() {
        let id = "dQw4w9WgXcQ";
        for u in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "https://youtube.com/watch?v=dQw4w9WgXcQ&t=42s", "https://m.youtube.com/watch?feature=share&v=dQw4w9WgXcQ",
            "https://www.youtube.com/watch?si=abc123&v=dQw4w9WgXcQ&t=1m2s", "https://youtu.be/dQw4w9WgXcQ", "https://youtu.be/dQw4w9WgXcQ?t=30&si=AbCdEf",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ?si=x", "https://youtube.com/live/dQw4w9WgXcQ?feature=share", "https://www.youtube.com/embed/dQw4w9WgXcQ",
            "http://youtu.be/dQw4w9WgXcQ#t=5",
        ] {
            assert_eq!(youtube_id(u).as_deref(), Some(id), "{u}");
            assert_eq!(embeds(u, "known"), vec![Embed::YouTube { id: id.into(), url: u.into() }], "{u}");
        }
        assert_eq!(youtube_thumbnail_url(id).as_deref(), Some("https://img.youtube.com/vi/dQw4w9WgXcQ/mqdefault.jpg"));
        // The URL is built only from a validated id: nothing else can ride along.
        for bad in ["", "short", "dQw4w9WgXcQ/../x", "dQw4w9WgXc?", "dQw4w9WgXcQQ", "dQw4w9WgX@Q"] { assert_eq!(youtube_thumbnail_url(bad), None, "{bad}"); }
        // ...and it is a URL the guarded image fetch accepts (an image link on a public host), not a loophole around the guard.
        assert!(is_image_url(&youtube_thumbnail_url(id).unwrap()));
    }

    /// security-1 F-05: the host we classify is the host the fetch connects to. A masked link keeps its destination verbatim
    /// (`format/markdown.rs` `target_at` allows `\`), and reqwest ends the authority at `\`.
    #[test]
    fn a_backslash_cannot_smuggle_a_known_cdn_suffix_onto_another_host() {
        for u in ["https://evil.example\\.tenor.com/p.gif", "https://127.0.0.1\\.giphy.com/x.gif", "https://evil.example\\@i.imgur.com/a.png"] {
            assert!(!is_image_url(u), "is_image_url {u}");
            let e = embeds(&format!("[.]({u})"), "known");
            assert!(e.iter().all(|x| !matches!(x, Embed::Image { .. })), "masked {u} -> {e:?}");
        }
        assert!(is_image_url("https://media.tenor.com/x.gif") && is_image_url("https://i.imgur.com/abc"));
    }
}
