//! The playable media a web PAGE publishes about itself (desktop `electron/unfurl/page-media.ts`, 2026-11-24
//! embeds-media-everywhere). Pure. Any host, not only the known clip providers:
//!
//!   video     og:video:secure_url / og:video / og:video:url (each paired with the og:video:type / :width / :height that follow it),
//!             twitter:player:stream (+ :content_type), JSON-LD VideoObject contentUrl. Only a real FILE counts: video/mp4 | webm |
//!             quicktime by its declared type or by its extension; an og:video that is an HTML player page is not one.
//!   animated  an og:image / twitter:image that is a GIF (image/gif, or .gif), paired with its own width / height; JSON-LD
//!             ImageObject contentUrl ending in .gif.
//!
//! Every URL leaving here is a checked https URL.
use serde_json::Value;

use crate::html::{abs_https, json_ld_video_urls, ld_blocks, meta_tags};

#[derive(Debug, Clone, PartialEq)]
pub struct PageMediaFile {
    pub url: String,
    pub mime: Option<&'static str>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageMedia {
    pub video: Option<PageMediaFile>,
    pub gif: Option<PageMediaFile>,
}

impl PageMediaFile {
    pub fn to_json(&self) -> Value {
        let mut m = serde_json::Map::new();
        m.insert("url".into(), self.url.clone().into());
        if let Some(v) = self.mime { m.insert("mime".into(), v.into()); }
        if let Some(v) = self.width { m.insert("width".into(), v.into()); }
        if let Some(v) = self.height { m.insert("height".into(), v.into()); }
        Value::Object(m)
    }
}
impl PageMedia {
    /// Desktop's `PageMedia` object as JSON.
    pub fn to_json(&self) -> Value {
        let mut m = serde_json::Map::new();
        if let Some(v) = &self.video { m.insert("video".into(), v.to_json()); }
        if let Some(g) = &self.gif { m.insert("gif".into(), g.to_json()); }
        Value::Object(m)
    }
}

/// JS `/^\d{1,5}$/.test(v.trim()) && Number(v) > 0`.
fn int(v: Option<&str>) -> Option<u32> {
    let t = v?.trim();
    ((1..=5).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse::<u32>().ok()).flatten().filter(|n| *n > 0)
}

fn ext_of(u: &str) -> String {
    let Ok(p) = url::Url::parse(u).map(|u| u.path().to_owned()) else { return String::new() };
    let Some(dot) = p.rfind('.') else { return String::new() };
    let e = &p[dot + 1..];
    if (2..=4).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()) { e.to_ascii_lowercase() } else { String::new() }
}

fn video_mime(url: &str, declared: Option<&str>) -> Option<&'static str> {
    let t = declared.unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if !t.is_empty() {
        return match t.as_str() { "video/mp4" | "video/x-m4v" => Some("video/mp4"), "video/webm" => Some("video/webm"), "video/quicktime" => Some("video/quicktime"), _ => None };
    }
    match ext_of(url).as_str() { "mp4" | "m4v" => Some("video/mp4"), "webm" => Some("video/webm"), "mov" => Some("video/quicktime"), _ => None }
}

/// `contentUrl` of every ImageObject in the page's JSON-LD that is a .gif (bounded).
fn json_ld_gif_urls(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for data in ld_blocks(html) {
        let mut queue: Vec<Value> = vec![data];
        let mut i = 0;
        while i < queue.len() && i < 500 {
            let node = std::mem::take(&mut queue[i]);
            i += 1;
            match node {
                Value::Array(a) => queue.extend(a.into_iter().take(50)),
                Value::Object(o) => {
                    let is_image = match o.get("@type") { Some(Value::String(t)) => t == "ImageObject", Some(Value::Array(a)) => a.iter().any(|t| t == "ImageObject"), _ => false };
                    if is_image { if let Some(u) = o.get("contentUrl").and_then(Value::as_str) { if ext_of(u) == "gif" { out.push(u.to_owned()); } } }
                    queue.extend(o.into_iter().map(|(_, v)| v).filter(|v| v.is_object() || v.is_array()));
                }
                _ => {}
            }
        }
    }
    out
}

#[derive(Default)]
struct Group { url: String, kind: Option<String>, width: Option<String>, height: Option<String> }

pub fn page_media(html: &str, page_url: &str) -> PageMedia {
    let metas = meta_tags(html);
    let mut out = PageMedia::default();

    // ── video: og:video* groups in order (a URL key starts a group) ──
    let mut vids: Vec<Group> = Vec::new();
    for (key, content) in &metas {
        if key == "og:video" || key == "og:video:url" || key == "og:video:secure_url" {
            if let Some(last) = vids.last_mut() {
                // og:video then og:video:secure_url for the same file are one group.
                if last.url == *content || (key == "og:video:secure_url" && last.kind.is_none()) { last.url = content.clone(); continue; }
            }
            vids.push(Group { url: content.clone(), ..Default::default() });
        } else if let Some(g) = vids.last_mut() {
            match key.as_str() {
                "og:video:type" => { g.kind.get_or_insert_with(|| content.clone()); }
                "og:video:width" => { g.width.get_or_insert_with(|| content.clone()); }
                "og:video:height" => { g.height.get_or_insert_with(|| content.clone()); }
                _ => {}
            }
        }
    }
    let stream_type = metas.iter().find(|(k, _)| k == "twitter:player:stream:content_type").map(|(_, c)| c.clone());
    for (key, content) in &metas { if key == "twitter:player:stream" { vids.push(Group { url: content.clone(), kind: stream_type.clone(), ..Default::default() }); } }
    for u in json_ld_video_urls(html) { vids.push(Group { url: u, ..Default::default() }); }
    for g in &vids {
        let Some(url) = abs_https(Some(&g.url), page_url) else { continue };
        let Some(mime) = video_mime(&url, g.kind.as_deref()) else { continue };
        let (w, h) = (int(g.width.as_deref()), int(g.height.as_deref()));
        let sized = w.is_some() && h.is_some();
        out.video = Some(PageMediaFile { url, mime: Some(mime), width: if sized { w } else { None }, height: if sized { h } else { None } });
        break;
    }

    // ── animated picture: an og:image / twitter:image that is a GIF ──
    let mut imgs: Vec<Group> = Vec::new();
    for (key, content) in &metas {
        let base = if key.starts_with("og:image") { "og:image" } else if key.starts_with("twitter:image") { "twitter:image" } else { continue };
        let sub = &key[base.len()..];
        if sub.is_empty() || sub == ":url" || sub == ":secure_url" || sub == ":src" {
            if let Some(last) = imgs.last_mut() { if sub == ":secure_url" && last.kind.is_none() { last.url = content.clone(); continue; } }
            imgs.push(Group { url: content.clone(), ..Default::default() });
        } else if let Some(g) = imgs.last_mut() {
            match sub {
                ":type" => { g.kind.get_or_insert_with(|| content.clone()); }
                ":width" => { g.width.get_or_insert_with(|| content.clone()); }
                ":height" => { g.height.get_or_insert_with(|| content.clone()); }
                _ => {}
            }
        }
    }
    for u in json_ld_gif_urls(html) { imgs.push(Group { url: u, ..Default::default() }); }
    for g in &imgs {
        let Some(url) = abs_https(Some(&g.url), page_url) else { continue };
        let t = g.kind.as_deref().unwrap_or("").to_lowercase();
        if if t.is_empty() { ext_of(&url) != "gif" } else { t != "image/gif" } { continue; }
        let (w, h) = (int(g.width.as_deref()), int(g.height.as_deref()));
        let sized = w.is_some() && h.is_some();
        out.gif = Some(PageMediaFile { url, mime: Some("image/gif"), width: if sized { w } else { None }, height: if sized { h } else { None } });
        break;
    }
    out
}

/// Sites whose pages ARE one GIF: their page link is drawn as that GIF, not as a web card.
const GIF_PAGE_HOSTS: [&str; 12] = ["klipy.com", "tenor.com", "giphy.com", "imgur.com", "gfycat.com", "redgifs.com", "gifer.com", "gifdb.com", "imgflip.com", "makeagif.com", "reactiongifs.com", "gyazo.com"];

pub fn is_gif_page_host(hostname: &str) -> bool {
    let l = hostname.to_ascii_lowercase();
    let h = l.strip_prefix("www.").unwrap_or(&l);
    GIF_PAGE_HOSTS.iter().any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

/// A KLIPY web page (klipy.com/gifs/<slug>, /stickers/<slug>, /clips/<slug>, /memes/<slug>, …).
pub fn is_klipy_page_url(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else { return false };
    let h = u.host_str().unwrap_or_default().to_ascii_lowercase();
    if u.scheme() != "https" || (h != "klipy.com" && h != "www.klipy.com") { return false; }
    // /^\/[a-z-]+\/[^/]+/i
    let p = u.path();
    let Some(rest) = p.strip_prefix('/') else { return false };
    let Some((first, tail)) = rest.split_once('/') else { return false };
    !first.is_empty() && first.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-') && tail.chars().next().is_some_and(|c| c != '/')
}

/// KLIPY's media files: never fetched or copied by the sender (KLIPY's terms; readers follow the KLIPY opt-in).
pub fn is_klipy_media_host(u: &str) -> bool {
    url::Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).is_some_and(|h| matches!(h.as_str(), "static.klipy.com" | "static1.klipy.com" | "static2.klipy.com"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> Value { serde_json::from_str(include_str!("../../../test-vectors/link-embeds-media.json")).unwrap() }

    #[test]
    fn page_media_equals_desktop_on_saved_pages_and_hand_cases() {
        let v = vectors();
        for c in v["page_media"].as_array().unwrap() {
            let html = String::from_utf8_lossy(&std::fs::read(format!("{}/fixtures/{}", env!("CARGO_MANIFEST_DIR"), c["fixture"].as_str().unwrap())).unwrap()).into_owned();
            assert_eq!(page_media(&html, c["url"].as_str().unwrap()).to_json(), c["output"], "{}", c["fixture"]);
        }
        for c in v["page_media_hand"].as_array().unwrap() {
            assert_eq!(page_media(c["html"].as_str().unwrap(), c["url"].as_str().unwrap()).to_json(), c["output"], "{}", c["html"]);
        }
    }

    #[test]
    fn klipy_pages_and_gif_hosts_equal_desktop() {
        let v = vectors();
        for c in v["gif_page_hosts"].as_array().unwrap() { assert_eq!(is_gif_page_host(c["host"].as_str().unwrap()), c["output"].as_bool().unwrap(), "{c}"); }
        for c in v["klipy_pages"].as_array().unwrap() { assert_eq!(is_klipy_page_url(c["url"].as_str().unwrap()), c["output"].as_bool().unwrap(), "{c}"); }
    }
}
