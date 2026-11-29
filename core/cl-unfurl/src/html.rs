//! Reads a web page's preview metadata (desktop `unfurl/parse-page.ts` + the tag scanners of `media-embed/clip-page.ts`).
//!
//! Sources, best first for each field:
//!   title        og:title, twitter:title, JSON-LD headline/name, `<title>`
//!   description  og:description, twitter:description, `<meta name=description>`, JSON-LD description
//!   site         og:site_name, application-name, JSON-LD publisher.name
//!   author       article:author / author meta (not a URL), JSON-LD author.name
//!   image        og:image:secure_url, og:image(:url), twitter:image(:src), JSON-LD image / thumbnailUrl
//!   colour       theme-color (`#rgb` / `#rrggbb` only)
//!   oEmbed       `<link rel=alternate type=application/json+oembed href=…>`
//!   duration     JSON-LD VideoObject duration (ISO 8601)
//!
//! The page is only SCANNED for these tags with bounded regular expressions. Nothing is rendered as HTML, nothing runs,
//! and every value that leaves here is plain text ([`crate::text::clean_text`]) or a checked https URL.
use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::text::{clean_text, normalize_color};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageImage { pub url: String, pub width: Option<u32>, pub height: Option<u32> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageMeta {
    pub title: Option<String>,
    pub description: Option<String>,
    pub site: Option<String>,
    pub author: Option<String>,
    pub color: Option<String>,
    pub image: Option<PageImage>,
    /// twitter:card = summary_large_image (a hint: wide picture under the text).
    pub large_image: bool,
    pub oembed_url: Option<String>,
    pub duration_s: Option<f64>,
    /// og:type (lower-case), e.g. article, video.other.
    pub kind: Option<String>,
}

const TITLE: usize = 256;
const DESCRIPTION: usize = 350;
const SITE: usize = 80;
const AUTHOR: usize = 120;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex { cell.get_or_init(|| Regex::new(pat).unwrap()) }

/// An https URL (relative ones resolved against the page) without credentials or a port.
pub fn abs_https(raw: Option<&str>, base: &str) -> Option<String> {
    let v = raw?.trim();
    if v.is_empty() || v.len() > 2048 { return None; }
    let b = url::Url::parse(base).ok();
    let u = match &b { Some(b) => b.join(v).ok()?, None => url::Url::parse(v).ok()? };
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() { return None; }
    (u.as_str().len() <= 2048).then(|| u.to_string())
}

pub fn decode_entities(s: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)&(#x[0-9a-f]{1,6}|#\d{1,7}|[a-z]{2,6});").replace_all(s, |c: &regex::Captures| {
        let all = c.get(0).unwrap().as_str();
        let body = &c[1];
        if let Some(num) = body.strip_prefix('#') {
            let code = match num.strip_prefix(['x', 'X']) { Some(h) => u32::from_str_radix(h, 16).ok(), None => num.parse::<u32>().ok() };
            return match code.filter(|c| *c > 0).and_then(char::from_u32) { Some(ch) => ch.to_string(), None => all.to_owned() };
        }
        match body.to_ascii_lowercase().as_str() {
            "amp" => "&".into(), "quot" => "\"".into(), "apos" => "'".into(), "lt" => "<".into(), "gt" => ">".into(), "nbsp" => " ".into(),
            _ => all.to_owned(),
        }
    }).into_owned()
}

/// A tag's attributes, lower-cased names, first occurrence wins, values entity-decoded.
pub fn attrs_of(tag: &str) -> HashMap<String, String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r#"([a-zA-Z_:][-a-zA-Z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))"#);
    let mut out = HashMap::new();
    for m in r.captures_iter(tag) {
        let k = m[1].to_ascii_lowercase();
        out.entry(k).or_insert_with(|| decode_entities(m.get(2).or(m.get(3)).or(m.get(4)).map_or("", |x| x.as_str())));
    }
    out
}

/// Every `<meta property|name=… content=…>` in document order, keys lower-cased.
pub fn meta_tags(html: &str) -> Vec<(String, String)> {
    static R: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    for m in re(&R, r"(?i)<meta\b[^>]*>").find_iter(html) {
        let a = attrs_of(m.as_str());
        let key = a.get("property").or(a.get("name")).or(a.get("itemprop")).map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
        if let (false, Some(c)) = (key.is_empty(), a.get("content")) { out.push((key, c.trim().to_owned())); }
    }
    out
}

/// `<link …>` attributes in document order (bounded).
pub fn link_tags(html: &str) -> Vec<HashMap<String, String>> {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)<link\b[^>]*>").find_iter(html).take(400).map(|m| attrs_of(m.as_str())).collect()
}

/// `<title>` text, entity-decoded.
pub fn html_title(html: &str) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let m = re(&R, r"(?is)<title\b[^>]*>(.*?)</title>").captures(html)?;
    Some(decode_entities(&m[1].chars().take(2000).collect::<String>()))
}

/// ISO 8601 duration (PT1H2M3.5S) → seconds.
pub fn iso_duration_seconds(v: &str) -> Option<f64> {
    static R: OnceLock<Regex> = OnceLock::new();
    let m = re(&R, r"(?i)^P(?:(\d{1,3})D)?(?:T(?:(\d{1,3})H)?(?:(\d{1,4})M)?(?:(\d{1,6}(?:\.\d{1,3})?)S)?)?$").captures(v.trim())?;
    if (1..=4).all(|i| m.get(i).is_none()) { return None; }
    let n = |i: usize| m.get(i).map_or(0.0, |x| x.as_str().parse::<f64>().unwrap_or(0.0));
    let s = n(1) * 86400.0 + n(2) * 3600.0 + n(3) * 60.0 + n(4);
    (s > 0.0 && s <= 86400.0).then(|| (s * 100.0).round() / 100.0)
}

fn dim(v: &Value) -> Option<u32> {
    let s = match v { Value::Number(n) => n.to_string(), Value::String(s) => s.trim().to_owned(), _ => return None };
    (s.len() <= 5 && !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten().filter(|n| *n > 0)
}

fn dim_str(v: Option<&str>) -> Option<u32> { dim(&Value::String(v?.to_owned())) }

#[derive(Default)]
struct LdFacts { title: Option<String>, description: Option<String>, author: Option<String>, publisher: Option<String>, image: Option<PageImage>, duration_s: Option<f64> }

const ARTICLE_TYPES: [&str; 15] = ["article", "newsarticle", "reportagenewsarticle", "blogposting", "techarticle", "scholarlyarticle", "analysisnewsarticle",
    "opinionnewsarticle", "reviewnewsarticle", "report", "webpage", "videoobject", "product", "softwareapplication", "recipe"];

fn types_of(o: &serde_json::Map<String, Value>) -> Vec<String> {
    match o.get("@type") {
        Some(Value::String(s)) => vec![s.to_ascii_lowercase()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect(),
        _ => vec![],
    }
}

fn name_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => name_of(a.first()),
        Value::Object(o) => o.get("name").and_then(Value::as_str).map(str::to_owned),
        _ => None,
    }
}

fn image_of(v: Option<&Value>, base: &str) -> Option<PageImage> {
    match v? {
        Value::String(s) => abs_https(Some(s), base).map(|url| PageImage { url, ..Default::default() }),
        Value::Array(a) => a.iter().take(4).find_map(|x| image_of(Some(x), base)),
        Value::Object(o) => {
            let raw = o.get("url").and_then(Value::as_str).or_else(|| o.get("contentUrl").and_then(Value::as_str));
            abs_https(raw, base).map(|url| PageImage { url, width: o.get("width").and_then(dim), height: o.get("height").and_then(dim) })
        }
        _ => None,
    }
}

pub(crate) fn ld_blocks(html: &str) -> Vec<Value> {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r#"(?is)<script\b[^>]*type\s*=\s*["']?application/ld\+json["']?[^>]*>(.*?)</script>"#);
    r.captures_iter(html).take(16).filter(|m| m[1].len() <= 200_000).filter_map(|m| serde_json::from_str(&m[1]).ok()).collect()
}

/// Breadth-first, bounded walk over a JSON value's objects.
fn walk(root: Value, mut f: impl FnMut(&serde_json::Map<String, Value>)) {
    let mut queue: Vec<Value> = vec![root];
    let mut i = 0;
    while i < queue.len() && i < 500 {
        let node = std::mem::take(&mut queue[i]);
        i += 1;
        match node {
            Value::Array(a) => queue.extend(a.into_iter().take(50)),
            Value::Object(o) => { f(&o); queue.extend(o.into_iter().map(|(_, v)| v).filter(|v| v.is_object() || v.is_array())); }
            _ => {}
        }
    }
}

fn json_ld_facts(html: &str, base: &str) -> LdFacts {
    let mut facts = LdFacts::default();
    for data in ld_blocks(html) {
        walk(data, |o| {
            let types = types_of(o);
            if !types.iter().any(|t| ARTICLE_TYPES.contains(&t.as_str())) { return; }
            let is_video = types.iter().any(|t| t == "videoobject");
            // An article's own facts win; a VideoObject only fills gaps (and gives the duration).
            if facts.title.is_none() {
                facts.title = o.get("headline").and_then(Value::as_str).map(str::to_owned)
                    .or_else(|| if is_video { None } else { o.get("name").and_then(Value::as_str).map(str::to_owned) });
            }
            if facts.description.is_none() && !is_video { facts.description = o.get("description").and_then(Value::as_str).map(str::to_owned); }
            if facts.author.is_none() { facts.author = name_of(o.get("author")); }
            if facts.publisher.is_none() { facts.publisher = name_of(o.get("publisher")); }
            if facts.image.is_none() { facts.image = image_of(o.get("image"), base).or_else(|| image_of(o.get("thumbnailUrl"), base)); }
            if is_video && facts.duration_s.is_none() { facts.duration_s = o.get("duration").and_then(Value::as_str).and_then(iso_duration_seconds); }
        });
    }
    facts
}

/// `contentUrl` of every VideoObject in the page's JSON-LD blocks, in document order.
pub fn json_ld_video_urls(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for data in ld_blocks(html) {
        walk(data, |o| {
            if types_of(o).iter().any(|t| t == "videoobject") { if let Some(u) = o.get("contentUrl").and_then(Value::as_str) { out.push(u.to_owned()); } }
        });
    }
    out
}

fn looks_like_url(s: &str) -> bool { let l = s.trim().to_ascii_lowercase(); l.starts_with("http://") || l.starts_with("https://") }

/// Everything this page says about itself, for a preview.
pub fn parse_page_meta(html: &str, page_url: &str) -> PageMeta {
    let metas = meta_tags(html);
    let get = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|k| metas.iter().find(|(mk, c)| mk == k && !c.is_empty()).map(|(_, c)| c.clone()))
    };
    let ld = json_ld_facts(html, page_url);
    let links = link_tags(html);

    let mut image: Option<PageImage> = None;
    for key in ["og:image:secure_url", "og:image", "og:image:url", "twitter:image", "twitter:image:src"] {
        if let Some(url) = abs_https(get(&[key]).as_deref(), page_url) {
            image = Some(PageImage { url, width: dim_str(get(&["og:image:width"]).as_deref()), height: dim_str(get(&["og:image:height"]).as_deref()) });
            break;
        }
    }
    let image = image.or(ld.image.clone());

    let oembed = links.iter().find(|l| {
        l.get("rel").is_some_and(|r| r.to_ascii_lowercase().split_whitespace().any(|x| x == "alternate"))
            && l.get("type").is_some_and(|t| t.to_ascii_lowercase() == "application/json+oembed")
    });
    let raw_author = get(&["author", "article:author", "parsely-author", "sailthru.author", "cxenseparse:author"]);
    let author = match raw_author { Some(a) if !looks_like_url(&a) => Some(a), _ => ld.author.clone() };

    let t = |v: Option<String>, max: usize| v.map(|s| clean_text(&s, max)).filter(|s| !s.is_empty());
    PageMeta {
        title: t(get(&["og:title", "twitter:title"]).or(ld.title.clone()).or_else(|| html_title(html)), TITLE),
        description: t(get(&["og:description", "twitter:description", "description"]).or(ld.description.clone()), DESCRIPTION),
        site: t(get(&["og:site_name", "application-name"]).or(ld.publisher.clone()), SITE),
        author: t(author, AUTHOR),
        color: get(&["theme-color"]).and_then(|c| normalize_color(&c)),
        image,
        large_image: get(&["twitter:card"]).is_some_and(|c| c.eq_ignore_ascii_case("summary_large_image")),
        oembed_url: abs_https(oembed.and_then(|l| l.get("href")).map(String::as_str), page_url),
        duration_s: ld.duration_s,
        kind: get(&["og:type"]).map(|s| s.to_ascii_lowercase()),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OEmbedFacts { pub title: Option<String>, pub author: Option<String>, pub site: Option<String>, pub thumbnail: Option<PageImage> }

/// A provider's oEmbed JSON → the few fields a card uses. None when it is not oEmbed JSON.
pub fn parse_oembed_json(body: &str, base: &str) -> Option<OEmbedFacts> {
    let j: Value = serde_json::from_str(body).ok()?;
    let o = j.as_object()?;
    let s = |k: &str, max: usize| o.get(k).and_then(Value::as_str).map(|v| clean_text(v, max)).filter(|v| !v.is_empty());
    let thumb = abs_https(o.get("thumbnail_url").and_then(Value::as_str), base);
    Some(OEmbedFacts {
        title: s("title", TITLE), author: s("author_name", AUTHOR), site: s("provider_name", SITE),
        thumbnail: thumb.map(|url| PageImage { url, width: o.get("thumbnail_width").and_then(dim), height: o.get("thumbnail_height").and_then(dim) }),
    })
}

// ── Site icon (favicon) ────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct IconCandidate { pub url: String, pub size: Option<u32> }

/// The largest edge a `sizes` attribute names ("32x32 16x16" → 32; "any" → None).
fn sizes_edge(v: Option<&String>) -> Option<u32> {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"(?i)(\d{1,4})\s*[x×]\s*(\d{1,4})");
    r.captures_iter(v?).filter_map(|m| Some(m[1].parse::<u32>().ok()?.max(m[2].parse::<u32>().ok()?))).filter(|n| *n > 0).max()
}

/// What a card wants: about 64-96 px (drawn at 16-32 px, 2x for HiDPI). Lower = better.
fn icon_rank(c: &IconCandidate) -> f64 {
    match c.size {
        None => 3.0, // unknown: after every sensible known size
        Some(s) if (48..=256).contains(&s) => (s as f64 - 96.0).abs() / 1000.0, // the closest to ~96 px wins
        Some(s) if s > 256 => 2.0 + s as f64 / 100000.0,
        Some(s) => 1.0 + (64.0 - s.min(63) as f64) / 100.0, // smaller than 48: the larger the better
    }
}

/// `https://<host>/favicon.ico` for a page.
pub fn default_favicon_url(page_url: &str) -> Option<String> {
    let u = url::Url::parse(page_url).ok()?;
    (u.scheme() == "https" && u.port().is_none()).then(|| format!("https://{}/favicon.ico", u.host_str().unwrap_or_default()))
}

/// The page's own icons, best first, then `/favicon.ico` at the page's origin: `<link rel="icon" | "shortcut icon" | "alternate icon" |
/// "apple-touch-icon" | "apple-touch-icon-precomposed">`, https only (relative ones resolved). SVG icons are skipped (never decoded: the
/// re-encode needs pixels, and an SVG is a document). `mask-icon` is not an icon for this.
pub fn icon_candidates(html: &str, page_url: &str) -> Vec<IconCandidate> {
    let mut out: Vec<IconCandidate> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for l in link_tags(html) {
        let rel = l.get("rel").map(|r| r.to_ascii_lowercase()).unwrap_or_default();
        let rels: Vec<&str> = rel.split_whitespace().collect();
        let touch = rels.contains(&"apple-touch-icon") || rels.contains(&"apple-touch-icon-precomposed");
        if !touch && !rels.contains(&"icon") { continue; }
        if l.get("type").is_some_and(|t| t.to_ascii_lowercase().contains("svg")) { continue; }
        let Some(url) = abs_https(l.get("href").map(String::as_str), page_url) else { continue };
        if seen.contains(&url) { continue; }
        let Ok(u) = url::Url::parse(&url) else { continue };
        let p = u.path().to_ascii_lowercase();
        if p.ends_with(".svg") || p.ends_with(".svgz") { continue; }
        seen.push(url.clone());
        // An apple-touch-icon without sizes is 180 px by Apple's convention.
        out.push(IconCandidate { url, size: sizes_edge(l.get("sizes")).or(if touch { Some(180) } else { None }) });
        if out.len() >= 12 { break; }
    }
    out.sort_by(|a, b| icon_rank(a).partial_cmp(&icon_rank(b)).unwrap_or(std::cmp::Ordering::Equal));
    if let Some(f) = default_favicon_url(page_url) { if !seen.contains(&f) { out.push(IconCandidate { url: f, size: None }); } }
    out
}

// ── Bot walls ──────────────────────────────────────────────────────────────────────────────────────────────────────

pub fn challenge_title_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)^(?:just a moment\.*|attention required!?.*|access denied\.?|robot check|are you a (?:human|robot)\??|security check|verify(?:ing)? (?:you are|that you are) (?:a )?human.*|please wait\.*|one more step|captcha.*|error page.*|sorry! something went wrong!?|you've been blocked.*|blocked|request rejected)$")
}

/// A bot challenge / block page instead of the page itself (AWS WAF, Cloudflare, DataDome, PerimeterX, Amazon's captcha, Reddit's network
/// block). Its title ("Just a moment...") must never become a card's title.
pub fn is_bot_wall(html: &str, meta: &PageMeta) -> bool {
    static BODY: OnceLock<Regex> = OnceLock::new();
    if meta.title.as_deref().is_some_and(|t| challenge_title_re().is_match(t.trim())) { return true; }
    // A real page with real metadata is not a wall even if it loads a captcha script somewhere.
    if meta.image.is_some() || meta.description.is_some() { return false; }
    let head: String = html.chars().take(200_000).collect();
    re(&BODY, r"(?i)awsWafIntegration|challenge-platform|cf-chl-|_cf_chl_opt|captcha-delivery\.com|px-captcha|validateCaptcha|automated access to Amazon data|blocked by network security").is_match(&head)
}

// ── Pictures that live in the body ─────────────────────────────────────────────────────────────────────────────────

fn amazon_host(h: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)^(?:www\.|smile\.)?amazon\.(?:com|ca|co\.uk|de|fr|it|es|nl|se|pl|com\.be|com\.mx|com\.br|com\.au|co\.jp|in|sg|ae|sa|com\.tr|eg)$").is_match(h)
}

/// An Amazon product page (its head has no og:image; the product photo is in the body).
pub fn is_amazon_product_page(page_url: &str) -> bool {
    static P: OnceLock<Regex> = OnceLock::new();
    url::Url::parse(page_url).ok().is_some_and(|u| amazon_host(u.host_str().unwrap_or_default()) && re(&P, r"/(?:dp|gp/product|gp/aw/d)/[A-Z0-9]{10}(?:[/?]|$)").is_match(u.path()))
}

/// Where to stop reading a page whose picture lives in the body (None: stop at `</head>`).
pub fn body_picture_stop(page_url: &str) -> Option<&'static Regex> {
    static R: OnceLock<Regex> = OnceLock::new();
    is_amazon_product_page(page_url).then(|| re(&R, r#"data-old-hires="[^"]{8,}""#))
}

/// A Google Drive file viewer page (drive.google.com/file/d/<id>/…).
pub fn is_drive_file_page(page_url: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    url::Url::parse(page_url).ok().is_some_and(|u| u.host_str() == Some("drive.google.com") && re(&R, r"^/file/d/[\w-]{10,}(?:/|$)").is_match(u.path()))
}

/// Google Drive's own first-page picture of a file. A Drive file page publishes no og:image, but the viewer preloads its first-page image in
/// the head: `<link id="texmex-thumb" rel="preload" as="image" href="https://drive.google.com/drive-viewer/…">`. Only that exact tag, only on
/// Drive's own host and path. A file Drive cannot preview (a .zip) has none.
pub fn drive_picture(html: &str, page_url: &str) -> Option<PageImage> {
    if !is_drive_file_page(page_url) { return None; }
    let link = link_tags(html).into_iter().find(|l| l.get("id").map(String::as_str) == Some("texmex-thumb")
        && l.get("rel").is_some_and(|r| r.eq_ignore_ascii_case("preload")) && l.get("as").is_some_and(|a| a.eq_ignore_ascii_case("image")))?;
    let url = abs_https(link.get("href").map(String::as_str), page_url)?;
    let u = url::Url::parse(&url).ok()?;
    (u.host_str() == Some("drive.google.com") && u.path().starts_with("/drive-viewer/")).then(|| PageImage { url, ..Default::default() })
}

/// A page's picture from its body when its head names none: an Amazon product photo (`data-old-hires` / `"hiRes"` on Amazon's own image
/// hosts), Google Drive's first-page picture, else a `<link rel="image_src">` (an old, still common convention).
pub fn body_picture(html: &str, page_url: &str) -> Option<PageImage> {
    static HIRES: OnceLock<Regex> = OnceLock::new();
    static HIRES2: OnceLock<Regex> = OnceLock::new();
    static AMZ_IMG: OnceLock<Regex> = OnceLock::new();
    if let Some(d) = drive_picture(html, page_url) { return Some(d); }
    if is_amazon_product_page(page_url) {
        let raw = re(&HIRES, r#"data-old-hires="([^"]{8,2048})""#).captures(html).map(|m| m[1].to_owned())
            .or_else(|| re(&HIRES2, r#""hiRes":"(https:[^"]{8,2048})""#).captures(html).map(|m| m[1].to_owned()));
        if let Some(url) = abs_https(raw.map(|r| decode_entities(&r)).as_deref(), page_url) {
            if url::Url::parse(&url).ok().is_some_and(|u| re(&AMZ_IMG, r"(?i)^(?:m\.media-amazon\.com|images-na\.ssl-images-amazon\.com|images-eu\.ssl-images-amazon\.com|images-fe\.ssl-images-amazon\.com)$").is_match(u.host_str().unwrap_or_default())) {
                return Some(PageImage { url, ..Default::default() });
            }
        }
    }
    let link = link_tags(html).into_iter().find(|l| l.get("rel").is_some_and(|r| r.to_ascii_lowercase().split_whitespace().any(|x| x == "image_src")))?;
    abs_https(link.get("href").map(String::as_str), page_url).map(|url| PageImage { url, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opengraph_beats_the_title_tag_and_relative_images_resolve() {
        let html = r##"<html><head><title>Plain &amp; title</title>
            <meta property="og:title" content="OG title"><meta name="description" content="A page &#39;about&#39; things">
            <meta property="og:site_name" content="Example News"><meta property="og:image" content="/img/a.jpg">
            <meta property="og:image:width" content="1200"><meta property="og:image:height" content="630">
            <meta name="theme-color" content="#ABC"><meta name="twitter:card" content="summary_large_image"></head></html>"##;
        let p = parse_page_meta(html, "https://example.com/news/1");
        assert_eq!(p.title.as_deref(), Some("OG title"));
        assert_eq!(p.description.as_deref(), Some("A page 'about' things"));
        assert_eq!(p.site.as_deref(), Some("Example News"));
        assert_eq!(p.image, Some(PageImage { url: "https://example.com/img/a.jpg".into(), width: Some(1200), height: Some(630) }));
        assert_eq!(p.color.as_deref(), Some("#aabbcc"));
        assert!(p.large_image);
        let bare = parse_page_meta("<title>Only  a\n title</title>", "https://example.com/");
        assert_eq!(bare.title.as_deref(), Some("Only a title"));
        assert_eq!(bare.image, None);
    }

    #[test]
    fn images_must_be_plain_https_and_the_author_is_never_a_url() {
        let html = r#"<meta property="og:image" content="http://insecure.example/a.png"><meta property="og:image:secure_url" content="https://u:p@evil.example/a.png">
            <meta name="twitter:image" content="https://cdn.example:8443/a.png"><meta name="author" content="https://example.com/people/jo">"#;
        let p = parse_page_meta(html, "https://example.com/");
        assert_eq!(p.image, None);
        assert_eq!(p.author, None);
    }

    #[test]
    fn json_ld_fills_what_the_meta_tags_lack() {
        let html = r#"<script type="application/ld+json">{"@context":"https://schema.org","@type":"NewsArticle","headline":"Ld headline","description":"Ld desc",
            "author":[{"@type":"Person","name":"Pat Writer"}],"publisher":{"@type":"Organization","name":"The Paper"},"image":{"url":"https://img.example/p.jpg","width":800,"height":400}}</script>"#;
        let p = parse_page_meta(html, "https://paper.example/a");
        assert_eq!(p.title.as_deref(), Some("Ld headline"));
        assert_eq!(p.author.as_deref(), Some("Pat Writer"));
        assert_eq!(p.site.as_deref(), Some("The Paper"));
        assert_eq!(p.image.as_ref().map(|i| (i.width, i.height)), Some((Some(800), Some(400))));
    }

    #[test]
    fn video_objects_give_a_duration_but_not_the_description() {
        let html = r#"<script type="application/ld+json">[{"@type":"VideoObject","name":"Clip name","description":"video desc","duration":"PT1M5S","contentUrl":"https://cdn.medal.tv/x.mp4","thumbnailUrl":"https://cdn.medal.tv/t.jpg"}]</script>"#;
        let p = parse_page_meta(html, "https://medal.tv/clips/abc");
        assert_eq!(p.duration_s, Some(65.0));
        assert_eq!(p.description, None);
        assert_eq!(p.title, None, "a VideoObject's name is not a headline");
        assert_eq!(json_ld_video_urls(html), vec!["https://cdn.medal.tv/x.mp4".to_owned()]);
    }

    #[test]
    fn iso_durations() {
        assert_eq!(iso_duration_seconds("PT1H2M3.5S"), Some(3723.5));
        assert_eq!(iso_duration_seconds("PT45S"), Some(45.0));
        assert_eq!(iso_duration_seconds("P2D"), None, "over a day");
        assert_eq!(iso_duration_seconds("PT"), None);
        assert_eq!(iso_duration_seconds("nonsense"), None);
    }

    #[test]
    fn oembed_discovery_and_json() {
        let html = r#"<link rel="alternate" type="application/json+oembed" href="/oembed?u=1&amp;f=json" title="x"><link rel="stylesheet" href="/a.css">"#;
        let p = parse_page_meta(html, "https://site.example/p/1");
        assert_eq!(p.oembed_url.as_deref(), Some("https://site.example/oembed?u=1&f=json"));
        let o = parse_oembed_json(r#"{"title":"T\u0000 itle","author_name":"Au","provider_name":"Prov","thumbnail_url":"https://t.example/i.jpg","thumbnail_width":320,"thumbnail_height":180}"#, "https://site.example/").unwrap();
        assert_eq!((o.title.as_deref(), o.author.as_deref(), o.site.as_deref()), (Some("T itle"), Some("Au"), Some("Prov")));
        assert_eq!(o.thumbnail.unwrap().width, Some(320));
        assert!(parse_oembed_json("[1,2]", "https://x.example/").is_none());
        assert!(parse_oembed_json("not json", "https://x.example/").is_none());
    }

    #[test]
    fn attribute_scanning_is_bounded_and_entity_decoded() {
        let a = attrs_of(r#"<meta property=og:title content='He said &quot;hi&quot; &#x41;' CONTENT="second">"#);
        assert_eq!(a["content"], "He said \"hi\" A");
        assert_eq!(a["property"], "og:title");
        assert_eq!(decode_entities("&bogus; &#0; &amp;amp;"), "&bogus; &#0; &amp;");
    }
}
