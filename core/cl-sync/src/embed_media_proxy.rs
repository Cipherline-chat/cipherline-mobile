//! The phone's `clmedia://` (desktop `electron/media-embed/media-protocol.ts` + `media-registry.ts` + `clip-page.ts`):
//! the platform video player (a Media3 DataSource on Android, an AVAssetResourceLoader on iOS) pulls a link embed's video
//! THROUGH THE CORE, with byte ranges, so a clip starts at once and seeks without downloading the whole file. There is no
//! listening socket and no cleartext loopback: the player calls `open` / `read` / `close` across the FFI.
//!
//! Why not let the player fetch the provider directly: it would connect wherever the URL (or a redirect) points, with its
//! own cookies / referrer / UA, and nothing would stop a message from aiming it at the LAN. Every stream here:
//!   - names a registered token (128-bit random, minted only by `Engine::play_embed_media` on the user's press);
//!   - goes out through the guarded client (https only, every hop's addresses resolved and checked against private /
//!     loopback / link-local ranges — the connection uses exactly the checked addresses), at most 5 redirects, each hop
//!     https and on the provider's own media hosts, no cookies, no referrer, one stock browser UA;
//!   - asks for ONE byte range the core builds itself;
//!   - must come back as an allowed video / image type (a CDN's octet-stream only for a path with a media extension),
//!     under 1 GiB, with a 15 s deadline for the headers and a 30 s idle timeout while streaming.
//! Nothing is logged (no URL, no token).
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::link_embed_media::MediaHosts;

const MAX_ENTRIES: usize = 64;
const ENTRY_TTL: Duration = Duration::from_secs(6 * 3600);
const MAX_VIDEO_BYTES: u64 = 1024 * 1024 * 1024;
const HEADERS_TIMEOUT: Duration = Duration::from_secs(15);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 5;
const MAX_STREAMS: usize = 8;
const CLIP_CACHE_TTL: Duration = Duration::from_secs(20 * 60);
/// A stock desktop Chrome, nothing app-identifying (desktop EMBED_FETCH_UA).
pub const EMBED_FETCH_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
/// The scheme of a registered media handle (`clmedia://<token>.mp4`), never a network URL.
pub const SCHEME: &str = "clmedia";

struct Entry { url: String, hosts: MediaHosts, at: Instant, /** a decrypted media COPY served from memory (no network) */ local: Option<(std::sync::Arc<Vec<u8>>, &'static str)> }

fn registry() -> &'static Mutex<HashMap<String, Entry>> {
    static R: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// Register a media URL a link embed on screen is about to play; the `clmedia://` handle the player opens.
pub async fn register_async(url: &str, hosts: MediaHosts) -> std::io::Result<String> {
    let u = url::Url::parse(url).map_err(|_| std::io::Error::other("bad url"))?;
    if u.scheme() != "https" || !crate::public_fetch::url_allowed(&u) || !hosts.allows(u.host_str().unwrap_or_default()) {
        return Err(std::io::Error::other("refused"));
    }
    let mut t = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut t);
    let token: String = t.iter().map(|b| format!("{b:02x}")).collect();
    let ext = [".mp4", ".webm", ".mov", ".m4v"].into_iter().find(|e| u.path().to_ascii_lowercase().ends_with(e)).unwrap_or(".mp4");
    let mut r = registry().lock().unwrap_or_else(|e| e.into_inner());
    r.retain(|_, e| e.at.elapsed() < ENTRY_TTL);
    while r.len() >= MAX_ENTRIES {
        let oldest = r.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| k.clone());
        match oldest { Some(k) => { r.remove(&k); } None => break }
    }
    r.insert(token.clone(), Entry { url: u.to_string(), hosts, at: Instant::now(), local: None });
    Ok(format!("{SCHEME}://{token}{ext}"))
}

/// Register a decrypted media COPY (`media.file`, desktop embeds-media-everywhere): the player streams it from memory through the same
/// `open` / `read` calls, with no request to any host. The plaintext never touches the disk.
pub fn register_bytes(bytes: std::sync::Arc<Vec<u8>>, mime: &str) -> String {
    let mut t = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut t);
    let token: String = t.iter().map(|b| format!("{b:02x}")).collect();
    let (served, ext): (&'static str, &str) = match mime { "video/webm" => ("video/webm", ".webm"), "video/quicktime" => ("video/quicktime", ".mov"), _ => ("video/mp4", ".mp4") };
    let mut r = registry().lock().unwrap_or_else(|e| e.into_inner());
    r.retain(|_, e| e.at.elapsed() < ENTRY_TTL);
    while r.len() >= MAX_ENTRIES {
        let oldest = r.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| k.clone());
        match oldest { Some(k) => { r.remove(&k); } None => break }
    }
    r.insert(token.clone(), Entry { url: String::new(), hosts: MediaHosts::Any, at: Instant::now(), local: Some((bytes, served)) });
    format!("{SCHEME}://{token}{ext}")
}

/// Forget one registered handle (`clmedia://<token>.<ext>`), e.g. a frame grab's when it is done.
pub fn reset_handle(handle_url: &str) {
    if let Some(t) = token_of(handle_url) { registry().lock().unwrap_or_else(|e| e.into_inner()).remove(&t); }
}

/// Forget every registered URL and open stream (sign-out / account switch).
pub fn reset() {
    registry().lock().unwrap_or_else(|e| e.into_inner()).clear();
    clip_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    streams().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// The type to serve, or None = refuse (desktop media-protocol: allowed video / image types; octet-stream only for a
/// media-extension path, re-labelled from it).
pub fn served_type(content_type: &str, path: &str) -> Option<&'static str> {
    let ct = content_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    let by_ext = |p: &str| -> Option<&'static str> {
        let p = p.to_ascii_lowercase();
        [(".mp4", "video/mp4"), (".m4v", "video/mp4"), (".webm", "video/webm"), (".mov", "video/quicktime"), (".gif", "image/gif"), (".png", "image/png"), (".jpg", "image/jpeg"), (".jpeg", "image/jpeg"), (".webp", "image/webp")]
            .into_iter().find(|(e, _)| p.ends_with(e)).map(|(_, t)| t)
    };
    match ct.as_str() {
        "video/mp4" => Some("video/mp4"), "video/webm" => Some("video/webm"), "video/quicktime" => Some("video/quicktime"), "video/x-m4v" => Some("video/mp4"),
        "image/gif" => Some("image/gif"), "image/png" => Some("image/png"), "image/jpeg" => Some("image/jpeg"), "image/webp" => Some("image/webp"),
        "application/octet-stream" | "binary/octet-stream" => by_ext(path),
        _ => None,
    }
}

fn media_client() -> Option<&'static cl_net::reqwest::Client> {
    static C: OnceLock<Option<cl_net::reqwest::Client>> = OnceLock::new();
    C.get_or_init(|| crate::public_fetch::guarded_client_manual_redirects().ok()).as_ref()
}

/// One open read of a registered media URL.
struct Stream { resp: Option<cl_net::reqwest::Response>, pending: Vec<u8>, sent: u64, at: Instant }

fn streams() -> &'static Mutex<HashMap<u64, std::sync::Arc<tokio::sync::Mutex<Stream>>>> {
    static S: OnceLock<Mutex<HashMap<u64, std::sync::Arc<tokio::sync::Mutex<Stream>>>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// What an opened stream is: its handle, the served type, the bytes this read will return (if known) and the file's total.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened { pub handle: u64, pub mime: String, pub length: Option<u64>, pub total: Option<u64> }

/// The token of a `clmedia://<token>.<ext>` handle.
pub fn token_of(handle_url: &str) -> Option<String> {
    let rest = handle_url.strip_prefix(SCHEME)?.strip_prefix("://")?;
    let t = rest.split(['.', '/', '?']).next()?;
    (t.len() == 32 && t.bytes().all(|c| c.is_ascii_hexdigit())).then(|| t.to_owned())
}

/// Open `handle_url` at byte `offset` (and at most `length` bytes, if given): ONE ranged request, every redirect judged here.
pub async fn open(handle_url: &str, offset: u64, length: Option<u64>) -> std::io::Result<Opened> {
    let err = |m: &str| std::io::Error::other(m.to_owned());
    let token = token_of(handle_url).ok_or_else(|| err("bad handle"))?;
    let (url, hosts, local) = {
        let r = registry().lock().unwrap_or_else(|e| e.into_inner());
        r.get(&token).filter(|e| e.at.elapsed() < ENTRY_TTL).map(|e| (e.url.clone(), e.hosts, e.local.clone())).ok_or_else(|| err("unknown handle"))?
    };
    if let Some((bytes, mime)) = local {
        // A copy in memory: the requested range, no request anywhere.
        let total = bytes.len() as u64;
        if offset > total { return Err(err("range")); }
        let end = match length.filter(|l| *l > 0) { Some(l) => (offset + l).min(total), None => total };
        let slice = bytes[offset as usize..end as usize].to_vec();
        let mut h = [0u8; 8];
        rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut h);
        let handle = u64::from_le_bytes(h) >> 11;
        let len = slice.len() as u64;
        let mut s = streams().lock().unwrap_or_else(|e| e.into_inner());
        while s.len() >= MAX_STREAMS { let k = *s.keys().next().unwrap(); s.remove(&k); }
        s.insert(handle, std::sync::Arc::new(tokio::sync::Mutex::new(Stream { resp: None, pending: slice, sent: 0, at: Instant::now() })));
        return Ok(Opened { handle, mime: mime.to_owned(), length: Some(len), total: Some(total) });
    }
    let client = media_client().ok_or_else(|| err("no client"))?;
    let range = match length.filter(|l| *l > 0) { Some(l) => format!("bytes={offset}-{}", offset + l - 1), None => format!("bytes={offset}-") };
    let opened = tokio::time::timeout(HEADERS_TIMEOUT, async {
        let mut cur = url::Url::parse(&url).ok()?;
        for _ in 0..=MAX_REDIRECTS {
            if cur.scheme() != "https" || !crate::public_fetch::url_allowed(&cur) || !hosts.allows(cur.host_str().unwrap_or_default()) { return None; }
            let resp = client.get(cur.clone()).header("User-Agent", EMBED_FETCH_UA).header("Accept", "*/*").header("Range", range.clone()).send().await.ok()?;
            if resp.status().is_redirection() {
                let loc = resp.headers().get("location")?.to_str().ok()?.to_owned();
                cur = cur.join(&loc).ok()?;
                continue;
            }
            return Some((resp, cur));
        }
        None
    }).await.ok().flatten();
    let (resp, final_url) = opened.ok_or_else(|| err("upstream"))?;
    let status = resp.status().as_u16();
    if status != 200 && status != 206 { return Err(err("upstream status")); }
    if status == 200 && offset > 0 { return Err(err("no range support")); }
    let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let mime = served_type(&ctype, final_url.path()).ok_or_else(|| err("type"))?;
    let len = resp.content_length();
    let total = resp.headers().get("content-range").and_then(|v| v.to_str().ok()).and_then(|c| c.rsplit('/').next()).and_then(|t| t.parse::<u64>().ok())
        .or(if status == 200 { len } else { None });
    if total.is_some_and(|t| t > MAX_VIDEO_BYTES) || len.is_some_and(|l| l > MAX_VIDEO_BYTES) { return Err(err("too large")); }
    let mut h = [0u8; 8];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut h);
    let handle = u64::from_le_bytes(h) >> 11; // fits a JS / Swift / Kotlin integer comfortably
    let mut s = streams().lock().unwrap_or_else(|e| e.into_inner());
    s.retain(|_, st| st.try_lock().map(|x| x.at.elapsed() < Duration::from_secs(600)).unwrap_or(true));
    while s.len() >= MAX_STREAMS { let k = *s.keys().next().unwrap(); s.remove(&k); }
    s.insert(handle, std::sync::Arc::new(tokio::sync::Mutex::new(Stream { resp: Some(resp), pending: Vec::new(), sent: 0, at: Instant::now() })));
    Ok(Opened { handle, mime: mime.to_owned(), length: len, total })
}

/// The next chunk of an open stream, at most `max` bytes; empty = the end (or the stream was closed / timed out).
pub async fn read(handle: u64, max: usize) -> std::io::Result<Vec<u8>> {
    let st = streams().lock().unwrap_or_else(|e| e.into_inner()).get(&handle).cloned().ok_or_else(|| std::io::Error::other("closed"))?;
    let mut st = st.lock().await;
    st.at = Instant::now();
    let max = max.clamp(1, 4 * 1024 * 1024);
    if st.pending.is_empty() {
        let Some(resp) = st.resp.as_mut() else { return Ok(Vec::new()) };
        let chunk = match tokio::time::timeout(IDLE_TIMEOUT, resp.chunk()).await {
            Ok(Ok(Some(c))) => c,
            Ok(Ok(None)) => return Ok(Vec::new()),
            _ => return Err(std::io::Error::other("stalled")),
        };
        st.sent += chunk.len() as u64;
        if st.sent > MAX_VIDEO_BYTES { return Err(std::io::Error::other("too large")); }
        st.pending = chunk.to_vec();
    }
    // Hand back at most `max` now; the rest stays for the next read.
    let n = st.pending.len().min(max);
    Ok(st.pending.drain(..n).collect())
}

pub fn close(handle: u64) { streams().lock().unwrap_or_else(|e| e.into_inner()).remove(&handle); }

// ── clip pages (desktop clip-page.ts) ──────────────────────────────────────

fn clip_cache() -> &'static Mutex<HashMap<String, (String, Instant)>> {
    static C: OnceLock<Mutex<HashMap<String, (String, Instant)>>> = OnceLock::new();
    C.get_or_init(Default::default)
}
pub fn clip_cache_get(page: &str) -> Option<String> {
    clip_cache().lock().unwrap_or_else(|e| e.into_inner()).get(page).filter(|(_, at)| at.elapsed() < CLIP_CACHE_TTL).map(|(u, _)| u.clone())
}
pub fn clip_cache_put(page: &str, media: &str) {
    let mut c = clip_cache().lock().unwrap_or_else(|e| e.into_inner());
    c.retain(|_, (_, at)| at.elapsed() < CLIP_CACHE_TTL);
    if c.len() >= 64 { c.clear(); }
    c.insert(page.to_owned(), (media.to_owned(), Instant::now()));
}

/// Desktop `decodeEntities`.
pub fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let end = after.find(';').filter(|e| *e <= 8);
        let mut done = false;
        if let Some(e) = end {
            let body = &after[..e];
            let ch = if let Some(n) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
                (1..=6).contains(&n.len()).then(|| u32::from_str_radix(n, 16).ok()).flatten()
            } else if let Some(n) = body.strip_prefix('#') {
                ((1..=7).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit())).then(|| n.parse::<u32>().ok()).flatten()
            } else if (2..=6).contains(&body.len()) && body.bytes().all(|c| c.is_ascii_alphabetic()) {
                match body.to_ascii_lowercase().as_str() { "amp" => Some(38), "quot" => Some(34), "apos" => Some(39), "lt" => Some(60), "gt" => Some(62), "nbsp" => Some(32), _ => None }
            } else { None };
            if let Some(c) = ch.filter(|c| *c > 0 && *c <= 0x10ffff).and_then(char::from_u32) { out.push(c); rest = &after[e + 1..]; done = true; }
        }
        if !done { out.push('&'); rest = after; }
    }
    out.push_str(rest);
    out
}

fn attrs_of(tag: &str) -> HashMap<String, String> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"([a-zA-Z_:][-a-zA-Z0-9_:.]*)[ \t\n\r\x0C]*=[ \t\n\r\x0C]*(?:"([^"]*)"|'([^']*)'|([^ \t\n\r\x0C"'=<>`]+))"#).expect("attr regex"));
    let mut out = HashMap::new();
    for c in re.captures_iter(tag) {
        let k = c[1].to_ascii_lowercase();
        let v = c.get(2).or(c.get(3)).or(c.get(4)).map(|m| m.as_str()).unwrap_or_default();
        out.entry(k).or_insert_with(|| decode_entities(v));
    }
    out
}

/// Every `<meta property|name|itemprop=… content=…>` in document order, keys lower-cased.
pub fn meta_tags(html: &str) -> Vec<(String, String)> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find("<meta") {
        let start = from + i;
        let after = start + 5;
        from = after;
        if lower.as_bytes().get(after).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') { continue; }
        let Some(end) = lower[after..].find('>') else { break };
        let a = attrs_of(&html[start..after + end + 1]);
        let key = a.get("property").or(a.get("name")).or(a.get("itemprop")).map(|k| k.trim().to_lowercase()).unwrap_or_default();
        if let (false, Some(c)) = (key.is_empty(), a.get("content")) { out.push((key, c.trim().to_owned())); }
    }
    out
}

/// `contentUrl` of every VideoObject in the page's JSON-LD blocks (≤ 16 blocks, ≤ 500 nodes each, breadth-first).
pub fn json_ld_video_urls(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let (mut from, mut blocks) = (0, 0);
    while let Some(i) = lower[from..].find("<script") {
        let start = from + i;
        from = start + 7;
        let Some(head_end) = lower[from..].find('>').map(|e| from + e) else { break };
        let head = &lower[start..head_end];
        let Some(close) = lower[head_end..].find("</script>").map(|e| head_end + e) else { break };
        from = close;
        if !head.contains("application/ld+json") { continue; }
        blocks += 1;
        if blocks > 16 { break; }
        let Ok(data) = serde_json::from_str::<serde_json::Value>(&html[head_end + 1..close]) else { continue };
        let mut queue = std::collections::VecDeque::from([data]);
        let mut n = 0;
        while let Some(node) = queue.pop_front() {
            n += 1;
            if n > 500 { break; }
            match node {
                serde_json::Value::Array(a) => queue.extend(a),
                serde_json::Value::Object(o) => {
                    let is_video = match o.get("@type") { Some(serde_json::Value::String(t)) => t == "VideoObject", Some(serde_json::Value::Array(a)) => a.iter().any(|t| t == "VideoObject"), _ => false };
                    if is_video { if let Some(u) = o.get("contentUrl").and_then(|u| u.as_str()) { out.push(u.to_owned()); } }
                    for v in o.into_iter().map(|(_, v)| v) { if v.is_object() || v.is_array() { queue.push_back(v); } }
                }
                _ => {}
            }
        }
    }
    out
}

/// Desktop `parseClipPage`: the video to play for `provider`'s page, or None.
pub fn parse_clip_page(html: &str, provider: &str) -> Option<String> {
    let metas = meta_tags(html);
    let mut type_for: HashMap<String, String> = HashMap::new();
    let mut candidates: Vec<String> = json_ld_video_urls(html);
    let mut last_og: Option<String> = None;
    for (k, c) in &metas {
        if matches!(k.as_str(), "og:video" | "og:video:url" | "og:video:secure_url") { candidates.push(c.clone()); last_og = Some(c.clone()); }
        else if k == "og:video:type" { if let Some(l) = &last_og { type_for.insert(l.clone(), c.to_lowercase()); } }
    }
    for (k, c) in &metas { if k == "twitter:player:stream" { candidates.push(c.clone()); } }
    for (k, c) in &metas {
        if k == "twitter:player:stream:content_type" { for cand in &candidates { type_for.entry(cand.clone()).or_insert_with(|| c.to_lowercase()); } }
    }
    let mut ok: Vec<(String, bool)> = Vec::new();
    for c in &candidates {
        let Ok(u) = url::Url::parse(c) else { continue };
        if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() { continue; }
        if !crate::link_providers::media_host_allowed(provider, u.host_str().unwrap_or_default()) { continue; }
        let href = u.to_string();
        if href.len() > 2048 || ok.iter().any(|(h, _)| *h == href) { continue; }
        let p = u.path().to_ascii_lowercase();
        if [".gif", ".gifv", ".jpg", ".jpeg", ".png", ".webp", ".avif", ".bmp"].iter().any(|e| p.ends_with(e)) { continue; }
        let ext = [".mp4", ".m4v", ".webm", ".mov"].iter().any(|e| p.ends_with(e));
        let declared_video = type_for.get(c).map(|d| d.split(';').next().unwrap_or_default().trim().to_owned()).is_some_and(|d| matches!(d.as_str(), "video/mp4" | "video/webm" | "video/quicktime"));
        if !ext && !declared_video { continue; }
        ok.push((href, ext));
    }
    ok.iter().find(|(_, e)| *e).or(ok.first()).map(|(u, _)| u.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_and_types() {
        assert_eq!(token_of("clmedia://0123456789abcdef0123456789abcdef.mp4").as_deref(), Some("0123456789abcdef0123456789abcdef"));
        for bad in ["https://0123456789abcdef0123456789abcdef.mp4", "clmedia://short.mp4", "clmedia://../../etc/passwd"] { assert_eq!(token_of(bad), None, "{bad}"); }
        assert_eq!(served_type("video/mp4; codecs=avc1", "/x"), Some("video/mp4"));
        assert_eq!(served_type("application/octet-stream", "/clip.MP4"), Some("video/mp4"));
        assert_eq!(served_type("application/octet-stream", "/clip"), None);
        assert_eq!(served_type("text/html", "/clip.mp4"), None, "a page is never served as media");
    }

    #[tokio::test]
    async fn only_https_media_on_the_providers_own_hosts_is_registered() {
        use crate::link_embed_media::MediaHosts;
        assert!(register_async("https://evil.example/a.mp4", MediaHosts::Clip("medal")).await.is_err(), "another host");
        assert!(register_async("http://cdn.medal.tv/a.mp4", MediaHosts::Clip("medal")).await.is_err(), "http");
        assert!(register_async("https://127.0.0.1/a.mp4", MediaHosts::Any).await.is_err(), "a private literal");
        assert!(register_async("https://u:p@cdn.medal.tv/a.mp4", MediaHosts::Clip("medal")).await.is_err(), "credentials");
        assert!(register_async("https://example.com/a.mp4", MediaHosts::Post("x")).await.is_err(), "a post's video only on video.twimg.com");
        let h = register_async("https://cdn.medal.tv/a.mp4?auth=1", MediaHosts::Clip("medal")).await.unwrap();
        assert!(h.starts_with("clmedia://") && h.ends_with(".mp4") && token_of(&h).is_some(), "{h}");
        // An unknown handle opens nothing (no request).
        assert!(open("clmedia://00000000000000000000000000000000.mp4", 0, None).await.is_err());
        assert!(read(12345, 10).await.is_err());
    }

    #[test]
    fn clip_pages_read_like_desktop() {
        let medal = r#"<html><head><meta property="og:video" content="https://medal.tv/api/content/abc/socialVideoUrl"><meta property="og:video:type" content="video/mp4">
            <script type="application/ld+json">{"@type":"VideoObject","contentUrl":"https://cdn.medal.tv/mediac/x.mp4?auth=exp%3D1~hmac%3D2"}</script>
            <meta name="twitter:player:stream" content="https://evil.example/x.mp4"></head></html>"#;
        assert_eq!(parse_clip_page(medal, "medal").as_deref(), Some("https://cdn.medal.tv/mediac/x.mp4?auth=exp%3D1~hmac%3D2"));
        let medal_api_only = r#"<META PROPERTY="og:video" CONTENT="https://medal.tv/api/content/abc/socialVideoUrl"><meta property="og:video:type" content="video/mp4">"#;
        assert_eq!(parse_clip_page(medal_api_only, "medal").as_deref(), Some("https://medal.tv/api/content/abc/socialVideoUrl"));
        // Imgur labels a .gif as video/mp4: never counts; the twitter stream mp4 does.
        let imgur = r#"<meta property="og:video" content="https://i.imgur.com/a.gif"><meta property="og:video:type" content="video/mp4"><meta name="twitter:player:stream" content="https://i.imgur.com/a.mp4">"#;
        assert_eq!(parse_clip_page(imgur, "imgur").as_deref(), Some("https://i.imgur.com/a.mp4"));
        // Another host, http, a port: nothing.
        let bad = r#"<meta property="og:video" content="https://evil.example/a.mp4"><meta property="og:video" content="http://cdn.medal.tv/a.mp4"><meta property="og:video" content="https://cdn.medal.tv:8443/a.mp4">"#;
        assert_eq!(parse_clip_page(bad, "medal"), None);
        assert_eq!(decode_entities("a&amp;b&#x41;&#66;&bogus;&"), "a&bAB&bogus;&");
    }
}
