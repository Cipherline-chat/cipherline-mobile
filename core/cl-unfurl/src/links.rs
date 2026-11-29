//! Which links belong to which provider (pure; never fetches). Ports of desktop `unfurl/provider-links.ts`,
//! `unfurl/providers.ts` (YouTube / Medal) and `media-embed/clip-links.ts`.
//!
//! A READER derives a player's id from the visible link itself and refuses an embed whose id does not match, so these
//! parsers are also the contract the receiving side checks against: they must accept exactly what desktop accepts.
use std::sync::OnceLock;

use regex::Regex;

use crate::text::clean_text;

fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex { cell.get_or_init(|| Regex::new(pat).unwrap()) }

/// An https URL without credentials or an explicit port, bounded.
pub fn parse_https(raw: &str) -> Option<url::Url> {
    if raw.is_empty() || raw.len() > 2048 { return None; }
    let u = url::Url::parse(raw).ok()?;
    (u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && u.port().is_none() && u.host_str().is_some()).then_some(u)
}

fn segs(u: &url::Url) -> Vec<&str> { u.path().split('/').filter(|s| !s.is_empty()).collect() }
fn host(u: &url::Url) -> String { u.host_str().unwrap_or_default().to_ascii_lowercase() }

// ── YouTube ────────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct YouTubeRef { pub id: String, pub start: u32, pub short: bool }

fn is_yt_id(s: &str) -> bool { s.len() == 11 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') }

fn yt_time(raw: Option<&str>) -> u32 {
    static R: OnceLock<Regex> = OnceLock::new();
    let Some(raw) = raw else { return 0 };
    let v = raw.trim().to_ascii_lowercase();
    let s: u64 = if !v.is_empty() && v.len() <= 6 && v.bytes().all(|b| b.is_ascii_digit()) { v.parse().unwrap_or(0) } else {
        let Some(m) = rx(&R, r"^(?:(\d{1,3})h)?(?:(\d{1,4})m)?(?:(\d{1,6})s)?$").captures(&v) else { return 0 };
        if (1..=3).all(|i| m.get(i).is_none()) { return 0; }
        let n = |i: usize| m.get(i).map_or(0u64, |x| x.as_str().parse().unwrap_or(0));
        n(1) * 3600 + n(2) * 60 + n(3)
    };
    if s > 0 && s <= 48 * 3600 { s as u32 } else { 0 }
}

/// The YouTube video a link names (http or https; same rules as the desktop's `parseYouTubeLink`).
pub fn youtube_ref_of(raw: &str) -> Option<YouTubeRef> {
    if raw.len() > 2048 { return None; }
    let u = url::Url::parse(raw).ok()?;
    if (u.scheme() != "https" && u.scheme() != "http") || !u.username().is_empty() || u.password().is_some() { return None; }
    let h = host(&u);
    let s = segs(&u);
    let mut id: Option<String> = None;
    let mut short = false;
    if h == "youtu.be" { id = s.first().map(|x| x.to_string()); }
    else if ["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com"].contains(&h.as_str()) {
        if s.first() == Some(&"watch") { id = u.query_pairs().find(|(k, _)| k == "v").map(|(_, v)| v.into_owned()); }
        else if matches!(s.first(), Some(&"embed" | &"shorts" | &"live")) && s.len() > 1 {
            id = Some(s[1].to_owned());
            short = s[0] == "shorts";
        }
    }
    let id = id.filter(|i| is_yt_id(i))?;
    let q = |k: &str| u.query_pairs().find(|(a, _)| a == k).map(|(_, v)| v.into_owned());
    let hash_t = u.fragment().and_then(|f| url::form_urlencoded::parse(f.as_bytes()).find(|(k, _)| k == "t").map(|(_, v)| v.into_owned()));
    let start = yt_time(q("t").or_else(|| q("start")).or(hash_t).as_deref());
    Some(YouTubeRef { id, start, short })
}

/// Thumbnails to try for a YouTube video, best first: 1280x720 (no letterbox), then 320x180.
pub fn youtube_thumb_candidates(id: &str) -> Vec<String> {
    if !is_yt_id(id) { return vec![]; }
    vec![format!("https://i.ytimg.com/vi/{id}/hq720.jpg"), format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")]
}

pub fn youtube_oembed_url(id: &str) -> Option<String> {
    is_yt_id(id).then(|| format!("https://www.youtube.com/oembed?url={}&format=json", url::form_urlencoded::byte_serialize(format!("https://www.youtube.com/watch?v={id}").as_bytes()).collect::<String>()))
}

// ── Medal ──────────────────────────────────────────────────────────────────────────────────────────────────────────

/// A game slug → display name: "valorant" → "Valorant", "rocket-league" → "Rocket League".
pub fn game_from_slug(slug: &str) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    if !rx(&R, r"^[A-Za-z0-9-]{2,64}$").is_match(slug) { return None; }
    let name = slug.split('-').filter(|w| !w.is_empty()).map(|w| {
        if w.len() <= 3 && w.bytes().any(|b| b.is_ascii_digit()) { w.to_ascii_uppercase() } else {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }).collect::<Vec<_>>().join(" ");
    Some(clean_text(&name, 40)).filter(|s| !s.is_empty())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MedalFacts { pub title: Option<String>, pub game: Option<String> }

/// Medal's og:title is "<title> - Clipped <Game> with Medal.tv".
pub fn medal_facts(og_title: Option<&str>, page_url: &str) -> MedalFacts {
    static R: OnceLock<Regex> = OnceLock::new();
    static SLUG: OnceLock<Regex> = OnceLock::new();
    let raw = clean_text(og_title.unwrap_or(""), 400);
    let (mut title, mut game) = (None, None);
    if let Some(m) = rx(&R, r"(?i)^(.*?)\s+-\s+Clipped\s+(?:(.{1,80}?)\s+)?with\s+Medal\.tv$").captures(&raw) {
        title = Some(m[1].to_owned());
        game = m.get(2).map(|g| clean_text(g.as_str(), 40)).filter(|s| !s.is_empty());
    } else if !raw.is_empty() { title = Some(raw); }
    if game.is_none() {
        if let Ok(u) = url::Url::parse(page_url) {
            if let Some(m) = rx(&SLUG, r"(?i)/games/([a-z0-9-]{2,64})/").captures(u.path()) { game = game_from_slug(&m[1]); }
        }
    }
    MedalFacts { title: title.map(|t| clean_text(&t, 256)).filter(|t| !t.is_empty()), game }
}

// ── Twitch ─────────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub enum TwitchRef { Clip { slug: String, channel: Option<String> }, Video { id: String }, Channel { login: String } }

const TWITCH_RESERVED: &[&str] = &["directory", "videos", "settings", "p", "downloads", "jobs", "search", "login", "signup", "subscriptions",
    "inventory", "wallet", "drops", "friends", "messages", "payments", "prime", "turbo", "store", "team", "u",
    "moderator", "popout", "embed", "broadcast", "user", "privacy", "legal", "clip", "clips", "creatorcamp",
    "following", "collections", "bits", "partner", "redeem", "activate", "products", "event", "events", "about",
    "security", "dashboard", "manager", "help", "logout", "passport-callback", "twitchcon"];

fn slug_ok(s: &str) -> bool { (3..=100).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') }
fn login_ok(s: &str) -> bool { (1..=25).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') }
fn digits(s: &str, max: usize) -> bool { !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit()) }
fn twitch_reserved(s: &str) -> bool { !s.is_empty() && TWITCH_RESERVED.contains(&s.to_ascii_lowercase().as_str()) }

/// A Twitch clip, VOD or channel link.
pub fn twitch_ref_of(raw: &str) -> Option<TwitchRef> {
    let u = parse_https(raw)?;
    let h = host(&u);
    let s = segs(&u);
    if h == "clips.twitch.tv" {
        return (s.len() == 1 && s[0] != "embed" && slug_ok(s[0])).then(|| TwitchRef::Clip { slug: s[0].to_owned(), channel: None });
    }
    if !["twitch.tv", "www.twitch.tv", "m.twitch.tv", "go.twitch.tv"].contains(&h.as_str()) { return None; }
    if s.first() == Some(&"videos") && s.len() == 2 && digits(s[1], 15) { return Some(TwitchRef::Video { id: s[1].to_owned() }); }
    if s.first() == Some(&"clip") && s.len() == 2 && slug_ok(s[1]) { return Some(TwitchRef::Clip { slug: s[1].to_owned(), channel: None }); }
    if s.len() == 3 && s[1] == "clip" && login_ok(s[0]) && slug_ok(s[2]) && !twitch_reserved(s[0]) {
        return Some(TwitchRef::Clip { slug: s[2].to_owned(), channel: Some(s[0].to_ascii_lowercase()) });
    }
    if s.len() == 3 && s[1] == "v" && digits(s[2], 15) { return Some(TwitchRef::Video { id: s[2].to_owned() }); }
    if s.len() == 1 && login_ok(s[0]) && !twitch_reserved(s[0]) { return Some(TwitchRef::Channel { login: s[0].to_ascii_lowercase() }); }
    None
}

/// The `player.id` a Twitch link gets.
pub fn twitch_player_id(r: &TwitchRef) -> String {
    match r { TwitchRef::Clip { slug, .. } => format!("clip:{slug}"), TwitchRef::Video { id } => format!("video:{id}"), TwitchRef::Channel { login } => format!("channel:{login}") }
}

// ── X / Twitter ────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct XStatusRef { pub id: String, pub handle: Option<String> }

/// An X / Twitter status link. Only X's own hosts: a mirror (fxtwitter, vxtwitter…) is a different site.
pub fn x_status_ref_of(raw: &str) -> Option<XStatusRef> {
    let u = parse_https(raw)?;
    if !["x.com", "www.x.com", "mobile.x.com", "twitter.com", "www.twitter.com", "mobile.twitter.com"].contains(&host(&u).as_str()) { return None; }
    let s = segs(&u);
    if s.first() == Some(&"i") && s.get(1).is_some_and(|x| *x == "status" || (*x == "web" && s.get(2) == Some(&"status"))) {
        let id = if s[1] == "status" { s.get(2) } else { s.get(3) };
        return id.filter(|i| digits(i, 20)).map(|i| XStatusRef { id: (*i).to_owned(), handle: None });
    }
    let handle_ok = |h: &str| (1..=15).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if s.len() >= 3 && (s[1] == "status" || s[1] == "statuses") && handle_ok(s[0]) && digits(s[2], 20) {
        let rest = &s[3..];
        if !rest.is_empty() && !(rest.len() == 2 && (rest[0] == "photo" || rest[0] == "video") && matches!(rest[1], "1" | "2" | "3" | "4")) { return None; }
        return Some(XStatusRef { id: s[2].to_owned(), handle: Some(s[0].to_owned()) });
    }
    None
}

// ── TikTok ─────────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct TikTokRef { pub id: Option<String>, pub handle: Option<String>, pub short: bool }

/// A TikTok video link (id known), or a short share link (id only after its redirect).
pub fn tiktok_ref_of(raw: &str) -> Option<TikTokRef> {
    let u = parse_https(raw)?;
    let h = host(&u);
    let s = segs(&u);
    let short_code = |x: &str| (5..=16).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_alphanumeric());
    let short = Some(TikTokRef { id: None, handle: None, short: true });
    if h == "vm.tiktok.com" || h == "vt.tiktok.com" { return if s.len() == 1 && short_code(s[0]) { short } else { None }; }
    if !["tiktok.com", "www.tiktok.com", "m.tiktok.com"].contains(&h.as_str()) { return None; }
    let vid = |x: &str| (10..=25).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_digit());
    if s.first() == Some(&"t") && s.len() == 2 && short_code(s[1]) { return short; }
    if s.len() == 3 && s[0].starts_with('@') && s[1] == "video" && vid(s[2]) {
        let hd = &s[0][1..];
        // A short share link redirects to `/@/video/<id>` (an EMPTY handle, seen live 2026-11-28); the id is all a player needs.
        if hd.is_empty() { return Some(TikTokRef { id: Some(s[2].to_owned()), handle: None, short: false }); }
        if (1..=30).contains(&hd.len()) && hd.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.') {
            return Some(TikTokRef { id: Some(s[2].to_owned()), handle: Some(hd.to_owned()), short: false });
        }
    }
    if s.len() == 3 && s[0] == "embed" && s[1] == "v2" && vid(s[2]) { return Some(TikTokRef { id: Some(s[2].to_owned()), handle: None, short: false }); }
    if s.len() == 2 && s[0] == "v" { if let Some(id) = s[1].strip_suffix(".html").filter(|x| vid(x)) { return Some(TikTokRef { id: Some(id.to_owned()), handle: None, short: false }); } }
    None
}

// ── Reddit ─────────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct RedditRef { pub id: Option<String>, pub sub: Option<String>, pub share: Option<String> }

fn post_id_ok(s: &str) -> bool { (4..=10).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric()) }
fn sub_ok(s: &str) -> bool { (2..=21).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') }

/// A Reddit post link (or a /s/ share link, whose post is known only after its redirect).
pub fn reddit_ref_of(raw: &str) -> Option<RedditRef> {
    let u = parse_https(raw)?;
    let h = host(&u);
    let s = segs(&u);
    if h == "redd.it" { return (s.len() == 1 && post_id_ok(s[0])).then(|| RedditRef { id: Some(s[0].to_ascii_lowercase()), sub: None, share: None }); }
    if !["reddit.com", "www.reddit.com", "old.reddit.com", "new.reddit.com", "np.reddit.com", "m.reddit.com", "sh.reddit.com"].contains(&h.as_str()) { return None; }
    if s.first() == Some(&"comments") && s.get(1).is_some_and(|x| post_id_ok(x)) && s.len() <= 3 {
        return Some(RedditRef { id: Some(s[1].to_ascii_lowercase()), sub: None, share: None });
    }
    if s.first() == Some(&"r") && s.get(1).is_some_and(|x| sub_ok(x)) {
        if s.get(2) == Some(&"comments") && s.get(3).is_some_and(|x| post_id_ok(x)) && s.len() <= 5 {
            return Some(RedditRef { id: Some(s[3].to_ascii_lowercase()), sub: Some(s[1].to_owned()), share: None });
        }
        if s.get(2) == Some(&"s") && s.len() == 4 && (6..=16).contains(&s[3].len()) && s[3].bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Some(RedditRef { id: None, sub: Some(s[1].to_owned()), share: Some(s[3].to_owned()) });
        }
    }
    None
}

/// The canonical post URL Reddit's endpoints are asked about.
pub fn reddit_canonical_url(r: &RedditRef) -> Option<String> {
    let id = r.id.as_ref()?;
    Some(match &r.sub { Some(s) => format!("https://www.reddit.com/r/{s}/comments/{id}/"), None => format!("https://www.reddit.com/comments/{id}/") })
}

// ── clip pages (Medal, Streamable, Imgur, Tenor, Giphy) ────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipProvider { Medal, Streamable, Imgur, Tenor, Giphy }

impl ClipProvider {
    pub fn site(self) -> &'static str {
        match self { Self::Medal => "Medal", Self::Streamable => "Streamable", Self::Imgur => "Imgur", Self::Tenor => "Tenor", Self::Giphy => "GIPHY" }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipLink { pub provider: ClipProvider, pub id: String, pub page_url: Option<String>, pub direct_url: Option<String> }

const STREAMABLE_RESERVED: &[&str] = &["login", "signup", "pricing", "about", "upload", "settings", "terms", "privacy", "documentation", "blog", "careers", "help",
    "contact", "videos", "clipper", "free", "static", "api"];
const IMGUR_RESERVED: &[&str] = &["upload", "about", "apps", "privacy", "tos", "rules", "signin", "register", "search", "hot", "new", "top", "random", "memegen",
    "vidgif", "emerald", "gallery", "user", "account", "download"];

/// The clip a page URL points at. Pure; never fetches.
pub fn clip_link_of(raw: &str) -> Option<ClipLink> {
    static MEDAL: OnceLock<Regex> = OnceLock::new();
    static STREAM: OnceLock<Regex> = OnceLock::new();
    static GIFV: OnceLock<Regex> = OnceLock::new();
    static IMGUR: OnceLock<Regex> = OnceLock::new();
    static TENOR: OnceLock<Regex> = OnceLock::new();
    static GIPHY: OnceLock<Regex> = OnceLock::new();
    let u = parse_https(raw)?;
    let h = host(&u);
    let h = h.strip_prefix("www.").unwrap_or(&h).to_owned();
    let path = u.path();
    match h.as_str() {
        "medal.tv" => {
            let m = rx(&MEDAL, r"(?i)^/(?:[a-z]{2}(?:-[a-z]{2})?/)?(?:games/[a-z0-9-]{1,64}/)?clips?/([A-Za-z0-9_-]{4,40})(?:/[^/]*)?/?$").captures(path)?;
            Some(ClipLink { provider: ClipProvider::Medal, id: m[1].to_owned(), page_url: Some(format!("https://medal.tv{path}")), direct_url: None })
        }
        "streamable.com" => {
            let m = rx(&STREAM, r"(?i)^/(?:e/)?([a-z0-9]{3,12})/?$").captures(path)?;
            if STREAMABLE_RESERVED.contains(&m[1].to_ascii_lowercase().as_str()) { return None; }
            Some(ClipLink { provider: ClipProvider::Streamable, id: m[1].to_owned(), page_url: Some(format!("https://streamable.com/{}", &m[1])), direct_url: None })
        }
        "i.imgur.com" => {
            let m = rx(&GIFV, r"^/([A-Za-z0-9]{5,10})\.gifv$").captures(path)?;
            Some(ClipLink { provider: ClipProvider::Imgur, id: m[1].to_owned(), page_url: None, direct_url: Some(format!("https://i.imgur.com/{}.mp4", &m[1])) })
        }
        "imgur.com" => {
            let m = rx(&IMGUR, r"^/([A-Za-z0-9]{5,10})/?$").captures(path)?;
            if IMGUR_RESERVED.contains(&m[1].to_ascii_lowercase().as_str()) { return None; }
            Some(ClipLink { provider: ClipProvider::Imgur, id: m[1].to_owned(), page_url: Some(format!("https://imgur.com/{}", &m[1])), direct_url: None })
        }
        "tenor.com" => {
            let m = rx(&TENOR, r"(?i)^/(?:[a-z]{2}(?:-[a-z]{2})?/)?view/[A-Za-z0-9%_-]*-(\d{5,25})/?$").captures(path)?;
            Some(ClipLink { provider: ClipProvider::Tenor, id: m[1].to_owned(), page_url: Some(format!("https://tenor.com{path}")), direct_url: None })
        }
        "giphy.com" => {
            let m = rx(&GIPHY, r"^/(?:gifs/(?:[A-Za-z0-9_-]*-)?|embed/)([A-Za-z0-9]{6,40})/?$").captures(path)?;
            Some(ClipLink { provider: ClipProvider::Giphy, id: m[1].to_owned(), page_url: None, direct_url: Some(format!("https://media.giphy.com/media/{}/giphy.mp4", &m[1])) })
        }
        _ => None,
    }
}

/// Hosts a provider's clip PAGE may be served from (every redirect hop is checked).
pub fn page_host_allowed(p: ClipProvider, h: &str) -> bool {
    let h = h.to_ascii_lowercase();
    match p {
        ClipProvider::Medal => h == "medal.tv" || h == "www.medal.tv",
        ClipProvider::Streamable => h == "streamable.com" || h == "www.streamable.com",
        ClipProvider::Imgur => h == "imgur.com" || h == "www.imgur.com",
        ClipProvider::Tenor => h == "tenor.com" || h == "www.tenor.com",
        ClipProvider::Giphy => false, // never fetched
    }
}

/// Hosts a provider's VIDEO FILE may start on (a page that names some other host is not used).
pub fn media_host_allowed(p: ClipProvider, h: &str) -> bool {
    static TENOR: OnceLock<Regex> = OnceLock::new();
    static GIPHY: OnceLock<Regex> = OnceLock::new();
    let h = h.to_ascii_lowercase();
    match p {
        ClipProvider::Medal => h == "cdn.medal.tv" || h == "medal.tv",
        ClipProvider::Streamable => h.ends_with(".streamable.com"),
        ClipProvider::Imgur => h == "i.imgur.com",
        ClipProvider::Tenor => h == "media.tenor.com" || rx(&TENOR, r"^media\d*\.tenor\.com$").is_match(&h) || h == "c.tenor.com",
        ClipProvider::Giphy => h == "media.giphy.com" || h == "i.giphy.com" || rx(&GIPHY, r"^media\d\.giphy\.com$").is_match(&h),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_links_and_start_offsets() {
        let r = youtube_ref_of("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1m30s").unwrap();
        assert_eq!((r.id.as_str(), r.start, r.short), ("dQw4w9WgXcQ", 90, false));
        assert_eq!(youtube_ref_of("https://youtu.be/dQw4w9WgXcQ?t=42").unwrap().start, 42);
        assert!(youtube_ref_of("https://www.youtube.com/shorts/dQw4w9WgXcQ").unwrap().short);
        assert_eq!(youtube_ref_of("https://www.youtube.com/watch?v=dQw4w9WgXcQ#t=7").unwrap().start, 7);
        assert_eq!(youtube_ref_of("http://m.youtube.com/live/dQw4w9WgXcQ").unwrap().id, "dQw4w9WgXcQ");
        for bad in ["https://www.youtube.com/watch?v=short", "https://evil.example/watch?v=dQw4w9WgXcQ", "https://youtube.com.evil.example/watch?v=dQw4w9WgXcQ",
            "https://user:pw@www.youtube.com/watch?v=dQw4w9WgXcQ", "https://www.youtube.com/channel/dQw4w9WgXcQ", "ftp://youtu.be/dQw4w9WgXcQ"] {
            assert!(youtube_ref_of(bad).is_none(), "{bad}");
        }
        assert_eq!(youtube_ref_of("https://youtu.be/dQw4w9WgXcQ?t=0").unwrap().start, 0);
        assert_eq!(youtube_ref_of("https://youtu.be/dQw4w9WgXcQ?t=999999999").unwrap().start, 0);
    }

    #[test]
    fn medal_titles_and_games() {
        let f = medal_facts(Some("Insane 1v4 clutch - Clipped Valorant with Medal.tv"), "https://medal.tv/clips/abcd1234");
        assert_eq!((f.title.as_deref(), f.game.as_deref()), (Some("Insane 1v4 clutch"), Some("Valorant")));
        let g = medal_facts(Some("Just a title"), "https://medal.tv/games/rocket-league/clips/abcd1234/xyz");
        assert_eq!((g.title.as_deref(), g.game.as_deref()), (Some("Just a title"), Some("Rocket League")));
        assert_eq!(game_from_slug("cs2-ranked").as_deref(), Some("CS2 Ranked"));
        assert_eq!(game_from_slug("a"), None);
    }

    #[test]
    fn twitch_links() {
        assert_eq!(twitch_ref_of("https://clips.twitch.tv/FunnySlug-abc123"), Some(TwitchRef::Clip { slug: "FunnySlug-abc123".into(), channel: None }));
        assert_eq!(twitch_ref_of("https://www.twitch.tv/Shroud/clip/Slug_1"), Some(TwitchRef::Clip { slug: "Slug_1".into(), channel: Some("shroud".into()) }));
        assert_eq!(twitch_ref_of("https://www.twitch.tv/videos/123456"), Some(TwitchRef::Video { id: "123456".into() }));
        assert_eq!(twitch_ref_of("https://twitch.tv/Shroud"), Some(TwitchRef::Channel { login: "shroud".into() }));
        assert_eq!(twitch_player_id(&TwitchRef::Channel { login: "shroud".into() }), "channel:shroud");
        for bad in ["https://www.twitch.tv/directory", "https://www.twitch.tv/settings", "https://clips.twitch.tv/embed", "https://twitch.tv.evil.example/x", "https://www.twitch.tv:8443/shroud"] {
            assert!(twitch_ref_of(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn x_tiktok_and_reddit_links() {
        assert_eq!(x_status_ref_of("https://x.com/jack/status/20"), Some(XStatusRef { id: "20".into(), handle: Some("jack".into()) }));
        assert_eq!(x_status_ref_of("https://twitter.com/i/status/1234567890").unwrap().handle, None);
        assert!(x_status_ref_of("https://x.com/jack/status/20/photo/2").is_some());
        assert!(x_status_ref_of("https://x.com/jack/status/20/likes").is_none());
        assert!(x_status_ref_of("https://fxtwitter.com/jack/status/20").is_none(), "a mirror is another site");
        assert_eq!(tiktok_ref_of("https://www.tiktok.com/@scout2015/video/6718335390845095173").unwrap().id.as_deref(), Some("6718335390845095173"));
        assert!(tiktok_ref_of("https://vm.tiktok.com/ZMabc123/").unwrap().short);
        assert!(tiktok_ref_of("https://www.tiktok.com/@scout2015").is_none());
        assert_eq!(reddit_ref_of("https://www.reddit.com/r/aww/comments/abc123/a_cat/").unwrap().id.as_deref(), Some("abc123"));
        assert_eq!(reddit_ref_of("https://redd.it/abc123").unwrap().id.as_deref(), Some("abc123"));
        assert_eq!(reddit_ref_of("https://www.reddit.com/r/aww/s/AbCdEf12").unwrap().share.as_deref(), Some("AbCdEf12"));
        assert_eq!(reddit_canonical_url(&reddit_ref_of("https://old.reddit.com/r/aww/comments/abc123/x").unwrap()).as_deref(), Some("https://www.reddit.com/r/aww/comments/abc123/"));
        assert!(reddit_ref_of("https://www.reddit.com/r/aww/").is_none());
    }

    #[test]
    fn clip_pages_and_their_host_policies() {
        let m = clip_link_of("https://medal.tv/games/valorant/clips/abcd1234/XyZ").unwrap();
        assert_eq!((m.provider, m.id.as_str()), (ClipProvider::Medal, "abcd1234"));
        assert_eq!(clip_link_of("https://streamable.com/moo12").unwrap().page_url.as_deref(), Some("https://streamable.com/moo12"));
        assert!(clip_link_of("https://streamable.com/login").is_none());
        assert_eq!(clip_link_of("https://i.imgur.com/AbCdE12.gifv").unwrap().direct_url.as_deref(), Some("https://i.imgur.com/AbCdE12.mp4"));
        assert!(clip_link_of("https://imgur.com/gallery").is_none());
        assert_eq!(clip_link_of("https://tenor.com/view/cat-dance-gif-12345678").unwrap().id, "12345678");
        assert!(clip_link_of("https://giphy.com/gifs/funny-cat-AbCdEf123").unwrap().page_url.is_none());
        assert!(page_host_allowed(ClipProvider::Medal, "MEDAL.tv") && !page_host_allowed(ClipProvider::Medal, "evil.example") && !page_host_allowed(ClipProvider::Giphy, "giphy.com"));
        assert!(media_host_allowed(ClipProvider::Tenor, "media1.tenor.com") && !media_host_allowed(ClipProvider::Tenor, "media.tenor.com.evil.example"));
        assert!(media_host_allowed(ClipProvider::Streamable, "cdn-cf-east.streamable.com") && !media_host_allowed(ClipProvider::Streamable, "streamable.com.evil.example"));
    }
}
