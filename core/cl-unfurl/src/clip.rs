//! Reads the playable video a clip PAGE publishes (desktop `media-embed/clip-page.ts`).
//!
//! Sources, in order of trust: JSON-LD `VideoObject.contentUrl` (Medal's is the real file); `og:video:secure_url`,
//! `og:video`, `og:video:url`; `twitter:player:stream`. A candidate must be https, on the provider's media hosts, and look like
//! a video: a .mp4/.webm/.mov path, or a declared video type on an extension-less path (Medal's redirecting API URL). A path
//! with an image extension never counts (Imgur's page labels a .gif as video/mp4). File-extension candidates rank first.
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;

use crate::html::{json_ld_video_urls, meta_tags};
use crate::links::{media_host_allowed, ClipProvider};
use crate::text::clean_text;

#[derive(Clone, Debug, PartialEq)]
pub struct ClipMedia { pub url: String, pub width: Option<u32>, pub height: Option<u32>, pub title: Option<String> }

/// og:title / twitter:title without the provider's boilerplate.
pub fn clip_title(raw: Option<&str>, provider: ClipProvider) -> Option<String> {
    static MEDAL: OnceLock<Regex> = OnceLock::new();
    static STREAM: OnceLock<Regex> = OnceLock::new();
    static TENOR: OnceLock<Regex> = OnceLock::new();
    let mut t = clean_text(raw.unwrap_or(""), 300);
    match provider {
        ClipProvider::Medal => t = MEDAL.get_or_init(|| Regex::new(r"(?i)\s+-\s+Clipped (?:.{1,80} )?with Medal\.tv$").unwrap()).replace(&t, "").into_owned(),
        ClipProvider::Streamable => t = STREAM.get_or_init(|| Regex::new(r#"(?i)^Watch "(.*)" \| Streamable$"#).unwrap()).replace(&t, "$1").into_owned(),
        ClipProvider::Tenor => t = TENOR.get_or_init(|| Regex::new(r"(?i)\s+-\s+Discover & Share GIFs$").unwrap()).replace(&t, "").into_owned(),
        _ => {}
    }
    Some(clean_text(&t, 120)).filter(|s| !s.is_empty())
}

fn dim(v: Option<&String>) -> Option<u32> {
    let s = v?;
    (s.len() <= 5 && !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten().filter(|n| *n > 0)
}

/// The video to play for `provider`'s page, or None when it publishes none we accept.
pub fn parse_clip_page(html: &str, provider: ClipProvider) -> Option<ClipMedia> {
    static VIDEO_EXT: OnceLock<Regex> = OnceLock::new();
    static IMAGE_EXT: OnceLock<Regex> = OnceLock::new();
    let video_ext = VIDEO_EXT.get_or_init(|| Regex::new(r"(?i)\.(mp4|m4v|webm|mov)$").unwrap());
    let image_ext = IMAGE_EXT.get_or_init(|| Regex::new(r"(?i)\.(gif|gifv|jpe?g|png|webp|avif|bmp)$").unwrap());
    let metas = meta_tags(html);
    let mut type_for: HashMap<String, String> = HashMap::new();
    let mut candidates: Vec<String> = json_ld_video_urls(html);
    // og:video* in order, pairing each URL with the og:video:type that follows it.
    let mut last_og: Option<String> = None;
    for (key, content) in &metas {
        match key.as_str() {
            "og:video" | "og:video:url" | "og:video:secure_url" => { candidates.push(content.clone()); last_og = Some(content.clone()); }
            "og:video:type" => { if let Some(l) = &last_og { type_for.insert(l.clone(), content.to_ascii_lowercase()); } }
            _ => {}
        }
    }
    for (key, content) in &metas { if key == "twitter:player:stream" { candidates.push(content.clone()); } }
    for (key, content) in &metas {
        if key == "twitter:player:stream:content_type" { for c in &candidates { type_for.entry(c.clone()).or_insert_with(|| content.to_ascii_lowercase()); } }
    }

    let mut ok: Vec<(String, bool)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for c in &candidates {
        let Ok(u) = url::Url::parse(c) else { continue };
        if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() { continue; }
        if !media_host_allowed(provider, u.host_str().unwrap_or_default()) { continue; }
        if u.as_str().len() > 2048 || seen.contains(u.as_str()) { continue; }
        if image_ext.is_match(u.path()) { continue; }
        let ext = video_ext.is_match(u.path());
        let declared = type_for.get(c).map(|d| d.split(';').next().unwrap_or("").trim().to_owned());
        if !ext && !declared.is_some_and(|d| matches!(d.as_str(), "video/mp4" | "video/webm" | "video/quicktime")) { continue; }
        seen.insert(u.to_string());
        ok.push((u.to_string(), ext));
    }
    let best = ok.iter().find(|(_, e)| *e).or(ok.first())?.0.clone();
    let get = |k: &str| metas.iter().find(|(mk, _)| mk == k).map(|(_, c)| c.clone());
    Some(ClipMedia {
        url: best,
        width: dim(get("og:video:width").as_ref()),
        height: dim(get("og:video:height").as_ref()),
        title: clip_title(get("og:title").or_else(|| get("twitter:title")).as_deref(), provider),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn medal_prefers_the_json_ld_file_and_follows_the_redirecting_api_url_by_declared_type() {
        let html = r#"<meta property="og:video" content="https://medal.tv/api/content/abc/socialVideoUrl"><meta property="og:video:type" content="video/mp4">
            <meta property="og:video:width" content="1920"><meta property="og:video:height" content="1080"><meta property="og:title" content="Nice - Clipped Valorant with Medal.tv">
            <script type="application/ld+json">{"@type":"VideoObject","contentUrl":"https://cdn.medal.tv/mediac/x.mp4?auth=exp=1~hmac=2"}</script>"#;
        let m = parse_clip_page(html, ClipProvider::Medal).unwrap();
        assert_eq!(m.url, "https://cdn.medal.tv/mediac/x.mp4?auth=exp=1~hmac=2");
        assert_eq!((m.width, m.height, m.title.as_deref()), (Some(1920), Some(1080), Some("Nice")));
        let only_api = r#"<meta property="og:video" content="https://medal.tv/api/content/abc/socialVideoUrl"><meta property="og:video:type" content="video/mp4">"#;
        assert_eq!(parse_clip_page(only_api, ClipProvider::Medal).unwrap().url, "https://medal.tv/api/content/abc/socialVideoUrl");
    }

    #[test]
    fn candidates_off_the_providers_hosts_or_that_are_images_never_count() {
        let evil = r#"<meta property="og:video" content="https://evil.example/x.mp4">"#;
        assert!(parse_clip_page(evil, ClipProvider::Medal).is_none());
        let http = r#"<meta property="og:video" content="http://cdn.medal.tv/x.mp4">"#;
        assert!(parse_clip_page(http, ClipProvider::Medal).is_none());
        let port = r#"<meta property="og:video" content="https://cdn.medal.tv:8443/x.mp4">"#;
        assert!(parse_clip_page(port, ClipProvider::Medal).is_none());
        let gif = r#"<meta property="og:video" content="https://i.imgur.com/AbCdE12.gif"><meta property="og:video:type" content="video/mp4">"#;
        assert!(parse_clip_page(gif, ClipProvider::Imgur).is_none(), "Imgur labels a .gif as video/mp4");
        let untyped = r#"<meta property="og:video" content="https://medal.tv/api/content/abc/socialVideoUrl">"#;
        assert!(parse_clip_page(untyped, ClipProvider::Medal).is_none(), "an extensionless path needs a declared video type");
    }

    #[test]
    fn titles_lose_their_boilerplate() {
        assert_eq!(clip_title(Some("Watch \"My clip\" | Streamable"), ClipProvider::Streamable).as_deref(), Some("My clip"));
        assert_eq!(clip_title(Some("Cat dance - Discover & Share GIFs"), ClipProvider::Tenor).as_deref(), Some("Cat dance"));
        assert_eq!(clip_title(Some("   "), ClipProvider::Imgur), None);
    }
}
