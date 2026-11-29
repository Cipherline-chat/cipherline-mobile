//! The sender-side unfurler (desktop `unfurl/unfurl.ts`, with the 2026-11-23 fixes and page snapshots): one link in, a draft embed + the
//! preview pictures' raw bytes out.
//!
//! Which links get what:
//!   YouTube      oEmbed (title, channel) + i.ytimg.com thumbnail; the page is not fetched while those two answer. kind `player`.
//!   Twitch, X / Twitter, TikTok, Reddit   [`crate::social`]: a player (Twitch, TikTok) or a post card (X, Reddit).
//!   Medal, Streamable, Imgur pages, Tenor   the clip page (provider hosts only on every hop): the video file, title, game, duration,
//!                thumbnail. kind `video`. Tenor is a GIF: its media is marked `loop` and carries the file's real width / height.
//!   Giphy, Imgur .gifv, direct image / video files   nothing: the receiver's own local embed plays them from the URL.
//!   Anything else   OpenGraph / Twitter / JSON-LD / `<title>` / meta description, plus the page's oEmbed when the page itself lacks a title
//!                or image, plus the site's icon. kind `card`. EVERY such link gets a card: a page with no metadata, a bot wall, an error
//!                status or an unreachable host still gets the minimal one (site = the host, plus the site's icon when the site answered).
//!
//! A web page that was read fine but gave no picture comes back with `snapshot: true`: the phone may then render the page in a locked-down
//! hidden WebView ([`crate::snapshot`]) and use that as the picture. Google Drive file pages publish no og:image; the viewer's own first-page
//! picture is used instead ([`crate::html::drive_picture`]), so they need none.
//!
//! After a provider adapter (YouTube, Twitch, X, TikTok, Reddit, a clip page), one shared step ([`with_page_fallback`]) reads the link's own
//! page for whatever the adapter left empty: the picture, title, description, site, colour. It never replaces what the adapter found.
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::clip::{clip_title, parse_clip_page};
use crate::fetch::{fetch_icon, fetch_image_ua, fetch_text, shape, FetchError, HostOk, Net, TextOpts, HEAD_MAX, HTML_MAX, OEMBED_MAX, PREVIEW_UA, TIMEOUT, UA};
use crate::html::*;
use crate::links::*;
use crate::social::{unfurl_social, Ctx, Fetched};
use crate::text::clean_text;
use crate::media_probe::{probe_media, ProbeFail, Probe, PROBE_BYTES, PROBE_TIMEOUT};
use crate::media_sniff::{is_expiring_media_url, is_short_loop, MediaFacts};
use crate::page_media::{is_gif_page_host, is_klipy_media_host, is_klipy_page_url, page_media};

/// Site icons tried per page (its best ones, then /favicon.ico).
const ICON_TRIES: usize = 3;

type Usable<'a> = Option<&'a (dyn Fn(&PageMeta) -> bool + Send + Sync)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not an acceptable URL.
    Invalid,
    /// A link the receiver's own local embed handles (direct media, Giphy, Imgur .gifv).
    Local,
    /// Nothing worth showing.
    Empty,
    /// The site could not be read (an answer: a deleted video, a refusal).
    Failed,
    /// The site could not be read, because of a passing failure (a timeout, a reset, a 5xx / 429): worth trying again, never remembered as "no preview".
    Transient,
}

#[derive(Debug, Default)]
pub struct Unfurled {
    /// The draft embed: the wire object minus its pictures.
    pub embed: Map<String, Value>,
    /// The preview picture (thumbnail / poster).
    pub image: Option<Fetched>,
    /// The author's picture (a tweet's avatar, a TikTok author, a Twitch channel); on a `card`, the SITE's icon (its favicon; may be an .ico).
    pub icon: Option<Fetched>,
    /// A post's pictures in order (a tweet's photos, a Reddit gallery), at most 4.
    pub images: Vec<Fetched>,
    /// A web page that was read fine (a real page: no wall, no error status) but gave no picture: the phone may take a snapshot of it.
    pub snapshot: bool,
    /// The link is a page (not a wall, an error or a bare file) the phone may still snapshot as a LAST resort when every earlier picture failed
    /// (a provider picture that is one flat colour, a frame grab that failed). Desktop `snapshotable`.
    pub snapshotable: bool,
    /// The sender may attach a COPY of the media (an expiring link, desktop `CopyOffer`, 2026-11-24).
    pub copy: Option<CopyOffer>,
    /// A request failed TRANSIENTLY even on its retry (a timeout, a reset, a 5xx / 429, a challenge page) and the card has no picture: what is here is
    /// the best that could be made right now, not the answer. The sender does not remember it as the link's preview; the composer offers Retry
    /// (desktop `transient`, 2026-11-28).
    pub transient: bool,
}

/// Desktop `CopyOffer`: the link's media file may be copied by the sender (an expiring / signed URL whose file is within the cap for its
/// type); readers then show the decrypted copy and never load the link.
#[derive(Debug, Clone, PartialEq)]
pub struct CopyOffer { pub media_url: String, pub mime: String, pub bytes: Option<u64> }

/// Desktop `COPY_MAX_BYTES` / `copyCapFor` (= packages/shared `linkEmbedCopyCap`).
pub const COPY_MAX_IMAGE: u64 = 8 * 1024 * 1024;
pub const COPY_MAX_VIDEO: u64 = 25 * 1024 * 1024;
pub fn copy_cap_for(mime: &str) -> u64 { if mime.starts_with("image/") { COPY_MAX_IMAGE } else { COPY_MAX_VIDEO } }

const fn clip_noun(p: ClipProvider) -> &'static str {
    match p { ClipProvider::Medal => "Medal clip", ClipProvider::Streamable => "Streamable video", ClipProvider::Imgur => "Imgur video", ClipProvider::Tenor => "Tenor GIF", ClipProvider::Giphy => "GIPHY GIF" }
}

/// No picture of the link itself (a post's author picture / a card's site icon do not count).
fn no_picture(r: &Unfurled) -> bool { r.image.is_none() && r.images.is_empty() }
/// The card has no title of its own (YouTube's oEmbed said nothing).
fn meta_missing(r: &Unfurled) -> bool { !r.embed.contains_key("title") }

/// A provider page's result: the phone may still snapshot it as a last resort.
fn snapshotable(mut r: Unfurled) -> Unfurled { r.snapshotable = true; r }

fn video_mime(u: &str) -> &'static str {
    let p = url::Url::parse(u).map(|u| u.path().to_ascii_lowercase()).unwrap_or_default();
    if p.ends_with(".webm") { "video/webm" } else if p.ends_with(".mov") { "video/quicktime" } else { "video/mp4" }
}

fn host_label(u: &str) -> String {
    url::Url::parse(u).ok().and_then(|u| u.host_str().map(|h| h.strip_prefix("www.").unwrap_or(h).to_owned())).unwrap_or_default()
}

/// YouTube's public oEmbed: title + channel.
pub fn parse_youtube_oembed(body: &str) -> Option<(String, String)> {
    let j: Value = serde_json::from_str(body).ok()?;
    let o = j.as_object()?;
    let title = clean_text(o.get("title").and_then(Value::as_str).unwrap_or(""), 200);
    if title.is_empty() { return None; }
    Some((title, clean_text(o.get("author_name").and_then(Value::as_str).unwrap_or(""), 200)))
}

fn put(m: &mut Map<String, Value>, k: &str, v: impl Into<Value>) { m.insert(k.to_owned(), v.into()); }
fn put_opt(m: &mut Map<String, Value>, k: &str, v: Option<impl Into<Value>>) { if let Some(v) = v { m.insert(k.to_owned(), v.into()); } }

async fn first_image<N: Net>(net: &N, candidates: &[Option<&str>], ua: &str) -> Option<Fetched> {
    for u in candidates.iter().flatten() {
        if let Ok((bytes, mime)) = fetch_image_ua(net, u, None, ua).await { return Some(Fetched { bytes, mime }); }
    }
    None
}

/// The first of a page's icons that fetches as a raster image, within one overall deadline.
pub async fn first_icon<N: Net>(net: &N, candidates: &[IconCandidate], ua: &str) -> Option<Fetched> {
    let started = Instant::now();
    for c in candidates.iter().take(ICON_TRIES) {
        let Some(left) = TIMEOUT.checked_sub(started.elapsed()).filter(|d| !d.is_zero()) else { break };
        if let Ok((bytes, mime)) = fetch_icon(net, &c.url, ua, left).await { return Some(Fetched { bytes, mime }); }
    }
    None
}

// ── Reading a page ─────────────────────────────────────────────────────────────────────────────────────────────────

/// A page read for its preview. `Failed.reachable`: the site answered (any HTTP status, a non-HTML body).
pub enum PageRead {
    Ok { html: String, final_url: String, page: PageMeta, ua: &'static str },
    /// `media`: the link answered with an image / video instead of a page (an extensionless media URL).
    Failed { reachable: bool, media: bool, transient: bool },
}

fn is_network_error(e: &FetchError) -> bool { !matches!(e, FetchError::Http(_) | FetchError::Type | FetchError::MediaType) }

/// The page's head, read with the link-preview UA and, when that got nothing (an error status, a bot wall, a page with no title / description /
/// picture), once more with the browser UA. A bot wall is never returned. An unreachable host (DNS failure, refused by the guard, timeout) is not retried.
pub async fn read_page<N: Net>(net: &N, url: &str, host_ok: HostOk<'_>, usable: Usable<'_>) -> PageRead {
    let mut reachable = false;
    let mut media = false;
    let mut transient = false;
    let mut bare: Option<PageRead> = None;
    for ua in [PREVIEW_UA, UA] {
        let r = fetch_text(net, url, &TextOpts {
            truncate: true, html_head: true, stop_at: body_picture_stop(url), host_allowed: host_ok, user_agent: ua,
            ..TextOpts::new("text/html,application/xhtml+xml;q=0.9,*/*;q=0.1", &["text/html", "application/xhtml+xml"], HEAD_MAX)
        }).await;
        match r {
            Ok(t) => {
                reachable = true;
                let mut page = parse_page_meta(&t.text, &t.final_url);
                if page.image.is_none() { page.image = body_picture(&t.text, &t.final_url); }
                // 202 (AWS WAF's challenge), 204 and friends are not the page.
                if (t.status != 200 && t.status != 203) || is_bot_wall(&t.text, &page) || usable.is_some_and(|u| !u(&page)) { continue; }
                let has = page.title.is_some() || page.description.is_some() || page.image.is_some();
                let read = PageRead::Ok { html: t.text, final_url: t.final_url, page, ua };
                if has { return read; }
                if bare.is_none() { bare = Some(read); } // a real page with nothing in it: its icons still count
            }
            // An image / video (or a binary) where a page was expected: read it as media, not again as a page.
            Err(FetchError::MediaType) => { reachable = true; media = true; break; }
            Err(e) => { if e.is_transient() { transient = true; } if is_network_error(&e) { break; } reachable = true; }
        }
    }
    bare.unwrap_or(PageRead::Failed { reachable, media, transient })
}

/// A clip page; a transient failure is tried once more after `pause` (desktop: clip pages retry once with the same UA). Err = whether the failure was transient.
async fn fetch_html<N: Net>(net: &N, url: &str, host_ok: HostOk<'_>, pause: Duration) -> Result<(String, String), bool> {
    let mut transient = false;
    for attempt in 0..2 {
        match fetch_text(net, url, &TextOpts { truncate: true, host_allowed: host_ok, ..TextOpts::new("text/html,application/xhtml+xml;q=0.9,*/*;q=0.1", &["text/html", "application/xhtml+xml"], HTML_MAX) }).await {
            Ok(r) => return Ok((r.text, r.final_url)),
            Err(e) if e.is_transient() => { transient = true; if attempt == 0 { tokio::time::sleep(if pause.is_zero() { pause } else { crate::social::RETRY_DELAY }).await; } }
            Err(_) => return Err(false),
        }
    }
    Err(transient)
}

// ── Cards ──────────────────────────────────────────────────────────────────────────────────────────────────────────

/// The minimal card: the site (its host) and, when the site answered, its /favicon.ico.
async fn minimal_card<N: Net>(net: &N, url: &str, href: &str, reachable: bool) -> Unfurled {
    let mut embed = Map::new();
    put(&mut embed, "url", url);
    put(&mut embed, "kind", "card");
    put(&mut embed, "site", Some(host_label(href)).filter(|h| !h.is_empty()).unwrap_or_else(|| href.to_owned()));
    let icon = match default_favicon_url(href).filter(|_| reachable) { Some(f) => first_icon(net, &[IconCandidate { url: f, size: None }], PREVIEW_UA).await, None => None };
    Unfurled { embed, icon, ..Default::default() }
}

/// Any web page: its card from the page's own metadata, else the minimal card. Never "no card".
async fn page_card<N: Net>(net: &N, url: &str, href: &str) -> Unfurled {
    let (html, final_url, page, ua) = match read_page(net, href, None, None).await {
        PageRead::Ok { html, final_url, page, ua } => (html, final_url, page, ua),
        PageRead::Failed { reachable, media, transient } => {
            // The link answered with an image / video, not a page (an extensionless media URL).
            if media {
                if let Ok(p) = probe_media(net, href, PROBE_BYTES, PROBE_TIMEOUT).await {
                    if let Some(r) = direct_media_result(net, url, href, &p).await { return r; }
                }
            }
            let mut m = minimal_card(net, url, href, reachable).await;
            m.transient = transient;
            return m;
        }
    };
    if let Some(r) = page_media_result(net, url, href, &html, &final_url, &page, ua).await { return r; }
    let (mut title, mut author, mut site) = (page.title.clone(), page.author.clone(), page.site.clone());
    let mut thumb: Option<PageImage> = page.image.clone();
    if let Some(oe) = &page.oembed_url {
        if title.is_none() || thumb.is_none() {
            let got = fetch_text(net, oe, &TextOpts { user_agent: ua, ..TextOpts::new("application/json", &["application/json", "text/json", "application/json+oembed"], OEMBED_MAX) }).await;
            // (the page's own tags are all we have when this fails)
            if let Some(o) = got.ok().and_then(|r| parse_oembed_json(&r.text, &r.final_url)) {
                title = title.or(o.title); author = author.or(o.author); site = site.or(o.site); thumb = thumb.or(o.thumbnail);
            }
        }
    }
    // Google labels a Drive file page "Google Docs" (og:site_name); it is Drive.
    if is_drive_file_page(&final_url) { site = Some("Google Drive".into()); }
    let mut e = Map::new();
    put(&mut e, "url", url);
    put(&mut e, "kind", "card");
    put(&mut e, "site", site.unwrap_or_else(|| Some(host_label(&final_url)).filter(|h| !h.is_empty()).unwrap_or_else(|| host_label(href))));
    put_opt(&mut e, "title", title);
    put_opt(&mut e, "description", page.description.clone());
    put_opt(&mut e, "author", author);
    put_opt(&mut e, "color", page.color.clone());
    if page.large_image { put(&mut e, "image_large", true); }
    // The picture and the site's icon.
    let icons = icon_candidates(&html, &final_url);
    let thumb_url = [thumb.as_ref().map(|i| i.url.as_str())];
    let (image, icon) = tokio::join!(first_image(net, &thumb_url, ua), first_icon(net, &icons, ua));
    // A real page without a picture of its own: worth a snapshot (never for a wall, an error status or an unreachable host, which got the minimal card).
    let snapshot = image.is_none();
    Unfurled { embed: e, image, icon, snapshot, snapshotable: true, ..Default::default() }
}

/// The shared "no embed without a preview" step: after a provider adapter, read the link's own page for anything the adapter left empty (its
/// picture first; also title, description, site and colour on a non-post). Only gaps are filled; nothing the adapter found is replaced. A post's text
/// is the post's own words, so a page summary never becomes it; a post's page picture goes in `images`, anything else's in `image`. An author's /
/// channel's picture counts as the picture of a post or a player.
pub async fn with_page_fallback<N: Net>(net: &N, href: &str, mut r: Unfurled, usable: Usable<'_>) -> Unfurled {
    let kind = r.embed.get("kind").and_then(Value::as_str).unwrap_or("").to_owned();
    let post = kind == "post";
    // A post's author picture is part of the post; a player's (a TikTok author) is not a picture OF the video, so it still gets the page's. A Twitch
    // channel has no frame: its picture is the channel's.
    let channel = kind == "player" && r.embed.get("player").and_then(|p| p.get("id")).and_then(Value::as_str).is_some_and(|id| id.starts_with("channel:"));
    let has_picture = r.image.is_some() || !r.images.is_empty() || (post && r.icon.is_some()) || (channel && r.icon.is_some());
    let text_gap = !post && !r.embed.contains_key("title");
    if has_picture && !text_gap { return r; }
    let PageRead::Ok { page, ua, .. } = read_page(net, href, None, usable).await else { return r };
    if !post {
        if !r.embed.contains_key("title") { put_opt(&mut r.embed, "title", page.title.clone()); }
        if !r.embed.contains_key("description") { put_opt(&mut r.embed, "description", page.description.clone()); }
    }
    if !r.embed.contains_key("site") { put_opt(&mut r.embed, "site", page.site.clone()); }
    if !r.embed.contains_key("color") { put_opt(&mut r.embed, "color", page.color.clone()); }
    if has_picture { return r; }
    let Some(pi) = &page.image else { return r };
    let Some(img) = first_image(net, &[Some(pi.url.as_str())], ua).await else { return r };
    if post && !r.embed.contains_key("media") { r.images = vec![img]; } else { r.image = Some(img); }
    r
}

/// One link → a draft. `retry_pause` is the wait before Twitch's retry (zero in tests).
pub async fn unfurl_link<N: Net>(net: &N, url: &str, retry_pause: Duration) -> Result<Unfurled, Refusal> {
    static DIRECT: OnceLock<Regex> = OnceLock::new();
    let href = shape(url, false).map_err(|_| Refusal::Invalid)?;
    let href = href.as_str();

    // ── YouTube: oEmbed + thumbnail; the page only for a gap ──────────────────────────────────────────────────────
    if let Some(yt) = youtube_ref_of(href) {
        // (a transient oEmbed failure is tried once more, like a provider's JSON; desktop withRetry)
        let oembed_transient = std::sync::atomic::AtomicBool::new(false);
        let meta = async {
            let oe = youtube_oembed_url(&yt.id)?;
            let mut got = None;
            for attempt in 0..2 {
                match fetch_text(net, &oe, &TextOpts {
                    max_redirects: 2, host_allowed: Some(&|h: &str| h == "www.youtube.com" || h == "youtube.com"),
                    ..TextOpts::new("application/json", &["application/json", "text/json"], OEMBED_MAX)
                }).await {
                    Ok(r) => { got = Some(r); break; }
                    Err(e) if e.is_transient() => { if attempt == 0 { tokio::time::sleep(if retry_pause.is_zero() { retry_pause } else { crate::social::RETRY_DELAY }).await; } else { oembed_transient.store(true, std::sync::atomic::Ordering::SeqCst); } }
                    Err(_) => break,
                }
            }
            parse_youtube_oembed(&got?.text)
        };
        let thumbs = youtube_thumb_candidates(&yt.id);
        let thumb_refs: Vec<Option<&str>> = thumbs.iter().map(|s| Some(s.as_str())).collect();
        let (meta, image) = tokio::join!(meta, first_image(net, &thumb_refs, UA));
        let oembed_transient = oembed_transient.load(std::sync::atomic::Ordering::SeqCst);
        if meta.is_none() && image.is_none() { return Err(if oembed_transient { Refusal::Transient } else { Refusal::Failed }); }
        let mut e = Map::new();
        put(&mut e, "url", url);
        put(&mut e, "kind", "player");
        put(&mut e, "site", "YouTube");
        let mut player = json!({ "provider": "youtube", "id": yt.id });
        if yt.start > 0 { player["start_s"] = yt.start.into(); }
        put(&mut e, "player", player);
        if let Some((t, a)) = meta { put(&mut e, "title", t); if !a.is_empty() { put(&mut e, "author", a); } }
        if yt.short { put(&mut e, "tag", "Short"); }
        let mut r = snapshotable(with_page_fallback(net, href, Unfurled { embed: e, image, ..Default::default() }, None).await);
        r.transient = oembed_transient && meta_missing(&r);
        return Ok(r);
    }

    // ── Twitch, X / Twitter, TikTok, Reddit ───────────────────────────────────────────────────────────────────────
    let ctx = Ctx::new(net, retry_pause);
    match unfurl_social(&ctx, url).await {
        Some(None) => {
            // A provider link the provider would not describe (an X / Reddit post, a TikTok short link that never resolved) still gets its page's
            // card, and with it a picture (never "no embed").
            let mut r = page_card(net, url, href).await;
            r.transient = (r.transient || ctx.transient()) && no_picture(&r);
            return Ok(r);
        }
        Some(Some(s)) => {
            let usable = s.page_usable;
            let r = Unfurled { embed: s.embed, image: s.image, icon: s.icon, images: s.images, snapshot: false, snapshotable: false, copy: None, transient: false };
            let check = move |p: &PageMeta| usable.is_none_or(|f| f(p));
            let mut r = snapshotable(with_page_fallback(net, href, r, Some(&check)).await);
            // A request that failed even on its retry, and no picture to show for it: the best card for now, not the answer.
            r.transient = ctx.transient() && no_picture(&r);
            return Ok(r);
        }
        None => {}
    }

    // ── Clip pages ────────────────────────────────────────────────────────────────────────────────────────────────
    if let Some(clip) = clip_link_of(href) {
        let provider = clip.provider;
        let Some(page_url) = clip.page_url.clone() else {
            // Giphy, Imgur .gifv: the GIF's file follows from the link (no page read: giphy.com refuses non-browser clients). The phone grabs a frame of it
            // for the picture and its shape.
            let Some(direct) = clip.direct_url.clone() else { return Err(Refusal::Local) };
            let mut e = Map::new();
            put(&mut e, "url", url);
            put(&mut e, "kind", "video");
            put(&mut e, "site", provider.site());
            put(&mut e, "media", json!({ "url": direct, "mime": "video/mp4", "loop": true }));
            return Ok(Unfurled { embed: e, ..Default::default() });
        };
        let fetched = fetch_html(net, &page_url, Some(&move |h: &str| page_host_allowed(provider, h)), retry_pause).await;
        let (text, fin) = match fetched {
            Ok(x) => x,
            Err(transient) => {
                // The clip page did not answer: still a clip card (readers read the page again on play), and the phone's picture chain gives it a picture.
                let mut e = Map::new();
                put(&mut e, "url", url);
                put(&mut e, "kind", "video");
                put(&mut e, "site", provider.site());
                put(&mut e, "title", clip_noun(provider));
                return Ok(Unfurled { embed: e, transient, ..Default::default() });
            }
        };
        let page = parse_page_meta(&text, &fin);
        let media = parse_clip_page(&text, provider);
        let medal = (provider == ClipProvider::Medal).then(|| medal_facts(page.title.as_deref(), &page_url));
        let title = match &medal { Some(m) => m.title.clone(), None => clip_title(page.title.as_deref(), provider) };
        // The file's real shape: og:video:width/height, else the page picture's (Tenor's GIF poster has the GIF's shape).
        let from_page = media.as_ref().is_none_or(|m| m.width.is_none() || m.height.is_none());
        let (width, height) = if from_page { (page.image.as_ref().and_then(|i| i.width), page.image.as_ref().and_then(|i| i.height)) } else { (media.as_ref().and_then(|m| m.width), media.as_ref().and_then(|m| m.height)) };
        let mut e = Map::new();
        put(&mut e, "url", url);
        put(&mut e, "kind", "video");
        put(&mut e, "site", provider.site());
        put_opt(&mut e, "title", title.clone());
        if provider != ClipProvider::Medal { put_opt(&mut e, "description", page.description.clone()); }
        put_opt(&mut e, "author", page.author.clone());
        put_opt(&mut e, "tag", medal.as_ref().and_then(|m| m.game.clone()));
        put_opt(&mut e, "color", page.color.clone());
        if let Some(m) = &media {
            let mut mm = Map::new();
            put(&mut mm, "url", m.url.clone());
            put(&mut mm, "mime", video_mime(&m.url));
            if let (Some(w), Some(h)) = (width, height) { put(&mut mm, "width", w); put(&mut mm, "height", h); }
            put_opt(&mut mm, "duration_s", page.duration_s);
            // Tenor publishes GIFs as silent loops: readers draw them as GIFs.
            if provider == ClipProvider::Tenor { put(&mut mm, "loop", true); }
            put(&mut e, "media", Value::Object(mm));
        }
        if title.is_none() { put(&mut e, "title", clip_noun(provider)); }
        let image = first_image(net, &[page.image.as_ref().map(|i| i.url.as_str())], UA).await;
        return Ok(snapshotable(with_page_fallback(net, href, Unfurled { embed: e, image, ..Default::default() }, None).await));
    }

    // ── A media file, decided by its BYTES (desktop 2026-11-24): a ranged GET of its first bytes ([`probe_media`]). The extension (tested on the
    //    path only, never the query: `a.gif?ex=...&hm=...`) and an expiring signature only say "probe it"; an extensionless link that answers with an
    //    image / video is caught by `page_card` below. ──────────────────────────────────────────────────────────────────────────────────────────
    let direct = DIRECT.get_or_init(|| Regex::new(r"(?i)\.(png|jpe?g|gif|webp|avif|bmp|mp4|m4v|webm|mov|gifv)$").unwrap());
    let path = url::Url::parse(href).map(|u| u.path().to_owned()).unwrap_or_default();
    // KLIPY's own media files: never fetched by the sender (readers' KLIPY rules).
    if is_klipy_media_host(href) { return Err(Refusal::Local); }
    if direct.is_match(&path) || is_expiring_media_url(href) {
        match probe_media(net, href, PROBE_BYTES, PROBE_TIMEOUT).await {
            Ok(p) => {
                if let Some(r) = direct_media_result(net, url, href, &p).await { return Ok(r); }
                // HTML behind a media-looking link (i.imgur.com/<id> -> an imgur.com page): read it as a page.
                if p.content_type.starts_with("text/html") || p.content_type.starts_with("application/xhtml") { return Ok(page_card(net, url, href).await); }
                // Anything else (JSON, text, an AVIF): the link stays visible with its card / the reader's embed.
                return if p.facts.is_some() { Err(Refusal::Local) } else { Ok(minimal_card(net, url, href, true).await) };
            }
            // A dead link (an expired Discord attachment: 404) gets the minimal card, so readers see a card naming the site, never an empty box.
            Err(ProbeFail::Http) => return Ok(minimal_card(net, url, href, true).await),
            Err(ProbeFail::Network) => {
                // Unreachable from here: a video card the reader may still play; an image the reader's own embed loads.
                let lp = path.to_ascii_lowercase();
                if [".mp4", ".m4v", ".webm", ".mov"].iter().any(|e| lp.ends_with(e)) {
                    let mut e = Map::new();
                    put(&mut e, "url", url);
                    put(&mut e, "kind", "video");
                    put(&mut e, "site", Some(host_label(href)).filter(|h| !h.is_empty()).unwrap_or_else(|| href.to_owned()));
                    put(&mut e, "media", json!({ "url": href, "mime": video_mime(href) }));
                    return Ok(Unfurled { embed: e, ..Default::default() });
                }
                return Err(Refusal::Local);
            }
        }
    }

    // ── Any other page: always a card (the minimal one when the page gave nothing) ────────────────────────────────
    Ok(page_card(net, url, href).await)
}

// ── Media by CONTENT (desktop 2026-11-24, embeds-media-everywhere) ────────────────────────────────────────────────

const EMBEDDABLE_IMAGE: [&str; 4] = ["image/gif", "image/png", "image/jpeg", "image/webp"];

/// May the sender attach a copy of this file (an expiring link, within the cap for its type)?
fn copy_offer(media_url: &str, also_url: Option<&str>, mime: &str, total: Option<u64>) -> Option<CopyOffer> {
    if is_klipy_media_host(media_url) { return None; }
    if !is_expiring_media_url(media_url) && !also_url.is_some_and(is_expiring_media_url) { return None; }
    if total.is_some_and(|t| t > copy_cap_for(mime)) { return None; }
    Some(CopyOffer { media_url: media_url.to_owned(), mime: mime.to_owned(), bytes: total })
}

fn sized(m: &mut Map<String, Value>, w: Option<u32>, h: Option<u32>) {
    if let (Some(w), Some(h)) = (w, h) { put(m, "width", w); put(m, "height", h); }
}

/// The media fields for a probed file, or None when it is not a type readers draw.
fn media_fields(media_url: &str, f: &MediaFacts) -> Option<(&'static str, Map<String, Value>)> {
    let mut m = Map::new();
    put(&mut m, "url", media_url);
    put(&mut m, "mime", f.mime);
    sized(&mut m, f.width, f.height);
    if f.mime.starts_with("image/") {
        if !EMBEDDABLE_IMAGE.contains(&f.mime) { return None; } // AVIF: the reader's local embed
        if f.animated == Some(true) { put(&mut m, "animated", true); }
        return Some(("image", m));
    }
    put_opt(&mut m, "duration_s", f.duration_s);
    if is_short_loop(Some(f)) { put(&mut m, "loop", true); }
    if f.has_audio == Some(false) { put(&mut m, "no_audio", true); }
    Some(("video", m))
}

/// A link that IS a media file (decided by its bytes): an image / GIF embed or a video embed at the file's real size, its picture (a small
/// file's own bytes, else the image fetched under the picture rules; a video's frame is grabbed by the phone), and the copy offer for an
/// expiring link.
async fn direct_media_result<N: Net>(net: &N, url: &str, href: &str, probe: &Probe) -> Option<Unfurled> {
    let facts = probe.facts.as_ref()?;
    let (kind, media) = media_fields(href, facts)?;
    let mime = media.get("mime").and_then(Value::as_str).unwrap_or_default().to_owned();
    let copy = copy_offer(href, Some(&probe.final_url), &mime, probe.total);
    let mut e = Map::new();
    put(&mut e, "url", url);
    put(&mut e, "kind", kind);
    put(&mut e, "site", Some(host_label(href)).filter(|h| !h.is_empty()).unwrap_or_else(|| href.to_owned()));
    put(&mut e, "media", Value::Object(media));
    let mut image = None;
    if kind == "image" && !is_klipy_media_host(href) {
        if probe.whole { image = Some(Fetched { bytes: probe.head.clone(), mime: facts.mime.to_owned() }); }
        // A copy brings its own bytes (the picture is made from it); otherwise fetch the picture (<= 5 MB).
        else if copy.is_none() { image = first_image(net, &[Some(href)], UA).await; }
    }
    Some(Unfurled { embed: e, image, copy, ..Default::default() })
}

/// A page that publishes ITS OWN media ([`page_media`]): a KLIPY page -> its GIF under the KLIPY rules (no file of KLIPY's fetched, stored or
/// copied); a page with a video file (og:video / twitter:player:stream / JSON-LD, any host) -> a video embed with the page's title, at the file's
/// real size, a short silent one drawn as a GIF; a GIF site's page with only a GIF -> that GIF. None: an ordinary page (its card).
async fn page_media_result<N: Net>(net: &N, url: &str, href: &str, html: &str, final_url: &str, page: &PageMeta, ua: &str) -> Option<Unfurled> {
    let pm = page_media(html, final_url);
    let host = url::Url::parse(final_url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
    let mut text = Map::new();
    put(&mut text, "url", url);
    put(&mut text, "kind", "card");
    put(&mut text, "site", page.site.clone().unwrap_or_else(|| Some(host_label(final_url)).filter(|h| !h.is_empty()).unwrap_or_else(|| host_label(href))));
    put_opt(&mut text, "title", page.title.clone());
    put_opt(&mut text, "description", page.description.clone());
    put_opt(&mut text, "author", page.author.clone());
    put_opt(&mut text, "color", page.color.clone());
    if is_klipy_page_url(href) {
        // KLIPY: the sender resolves the page to KLIPY's own GIF reference; readers load it from KLIPY only under the KLIPY opt-in.
        // No picture of KLIPY's media is made or attached.
        let gif = pm.gif.filter(|g| is_klipy_media_host(&g.url))?;
        let mut e = text;
        put(&mut e, "kind", "image");
        put(&mut e, "site", "KLIPY");
        let mut m = Map::new();
        put(&mut m, "url", gif.url.clone());
        put(&mut m, "mime", "image/gif");
        put(&mut m, "animated", true);
        sized(&mut m, gif.width, gif.height);
        put(&mut e, "media", Value::Object(m));
        return Some(Unfurled { embed: e, ..Default::default() });
    }
    if let Some(v) = &pm.video {
        let probe = probe_media(net, &v.url, PROBE_BYTES, PROBE_TIMEOUT).await;
        let p = probe.ok()?;
        // A dead or non-video file is no video: the page's card.
        if p.facts.as_ref().is_some_and(|f| !f.mime.starts_with("video/")) { return None; }
        let facts = p.facts.as_ref();
        let looped = match facts { Some(f) => is_short_loop(Some(f)), None => is_gif_page_host(&host) };
        let w = facts.and_then(|f| f.width).or(v.width);
        let h = facts.and_then(|f| f.height).or(v.height);
        let mime = facts.map(|f| f.mime).or(v.mime).unwrap_or("video/mp4");
        let copy = copy_offer(&v.url, Some(&p.final_url), mime, p.total);
        let duration = facts.and_then(|f| f.duration_s).or(page.duration_s);
        let mut e = text;
        put(&mut e, "kind", "video");
        let mut m = Map::new();
        put(&mut m, "url", v.url.clone());
        put(&mut m, "mime", mime);
        sized(&mut m, w, h);
        put_opt(&mut m, "duration_s", duration);
        if looped { put(&mut m, "loop", true); }
        if facts.and_then(|f| f.has_audio) == Some(false) { put(&mut m, "no_audio", true); }
        put(&mut e, "media", Value::Object(m));
        let image = match page.image.as_ref().filter(|i| !is_klipy_media_host(&i.url)) { Some(i) => first_image(net, &[Some(i.url.as_str())], ua).await, None => None };
        return Some(Unfurled { embed: e, image, copy, snapshotable: true, ..Default::default() });
    }
    if let Some(g) = pm.gif.as_ref().filter(|_| is_gif_page_host(&host)) {
        let p = probe_media(net, &g.url, 64 * 1024, PROBE_TIMEOUT).await.ok()?;
        let f = p.facts.as_ref().filter(|f| f.mime == "image/gif")?;
        let w = f.width.or(g.width);
        let h = f.height.or(g.height);
        let copy = copy_offer(&g.url, Some(&p.final_url), "image/gif", p.total);
        let image = if p.whole { Some(Fetched { bytes: p.head.clone(), mime: "image/gif".into() }) } else { match &page.image { Some(i) => first_image(net, &[Some(i.url.as_str())], ua).await, None => None } };
        let mut e = text;
        put(&mut e, "kind", "image");
        let mut m = Map::new();
        put(&mut m, "url", g.url.clone());
        put(&mut m, "mime", "image/gif");
        sized(&mut m, w, h);
        if f.animated != Some(false) { put(&mut m, "animated", true); }
        put(&mut e, "media", Value::Object(m));
        return Some(Unfurled { embed: e, image, copy, ..Default::default() });
    }
    None
}
