//! The READER's own reading of a visible link, for link embeds (desktop ece717be4):
//!   - `utils/youtubeLink.ts`            parse_youtube_link (id, start, Shorts) and the youtube-nocookie player URL;
//!   - `utils/linkEmbeds/providerLinks.ts` Twitch / X / TikTok / Reddit link parsers (phase 4);
//!   - `utils/linkEmbeds/players.ts`     trusted_player (the id must be the one the link names) + player_frame_src;
//!   - `electron/media-embed/clip-links.ts` clip pages (Medal, Streamable, Imgur, Tenor, GIPHY) and the hosts their
//!     page / video file may be fetched from at PLAY time.
//! Pure; never fetches. A message never names a player URL: every frame URL is built here from a validated id.
use url::Url;

fn parse_https(raw: &str) -> Option<Url> {
    if raw.is_empty() || raw.encode_utf16().count() > 2048 { return None; }
    let u = Url::parse(raw).ok()?;
    (u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && u.port().is_none() && u.host_str().is_some()).then_some(u)
}
fn segs(u: &Url) -> Vec<String> { u.path().split('/').filter(|s| !s.is_empty()).map(str::to_owned).collect() }
fn host(u: &Url) -> String { u.host_str().unwrap_or_default().to_ascii_lowercase() }
fn chars_in(s: &str, lo: usize, hi: usize, f: impl Fn(char) -> bool) -> bool { (lo..=hi).contains(&s.chars().count()) && s.chars().all(f) }
fn alnum_(c: char) -> bool { c.is_ascii_alphanumeric() || c == '_' }
fn slug_c(c: char) -> bool { c.is_ascii_alphanumeric() || c == '_' || c == '-' }
fn digits(s: &str, lo: usize, hi: usize) -> bool { chars_in(s, lo, hi, |c| c.is_ascii_digit()) }

/// A link's host without `www.` (desktop `hostOf`), or "".
pub fn host_of(raw: &str) -> String {
    Url::parse(raw).ok().and_then(|u| u.host_str().map(|h| h.strip_prefix("www.").unwrap_or(h).to_ascii_lowercase())).unwrap_or_default()
}

// ── YouTube ─────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YouTubeLink { pub id: String, pub start: u32, pub short: bool }

/// Desktop `parseYouTubeTime`: `90`, `90s`, `1m30s`, `1h2m3s` → whole seconds; 0 when malformed or > 48 h.
pub fn parse_youtube_time(raw: Option<&str>) -> u32 {
    let Some(v) = raw.map(|r| r.trim().to_lowercase()).filter(|v| !v.is_empty()) else { return 0 };
    let s: u64 = if digits(&v, 1, 6) { v.parse().unwrap_or(0) } else {
        // ^(?:(\d{1,3})h)?(?:(\d{1,4})m)?(?:(\d{1,6})s)?$
        let mut rest = v.as_str();
        let mut take = |unit: char, max: usize| -> Option<Option<u64>> {
            let n = rest.chars().take_while(char::is_ascii_digit).count();
            if n > 0 && rest[n..].starts_with(unit) {
                if n > max { return None; }
                let x = rest[..n].parse().ok();
                rest = &rest[n + 1..];
                Some(x)
            } else { Some(None) }
        };
        let (Some(h), Some(m), Some(sec)) = (take('h', 3), take('m', 4), take('s', 6)) else { return 0 };
        if !rest.is_empty() || (h.is_none() && m.is_none() && sec.is_none()) { return 0; }
        h.unwrap_or(0) * 3600 + m.unwrap_or(0) * 60 + sec.unwrap_or(0)
    };
    if s > 0 && s <= 48 * 3600 { s as u32 } else { 0 }
}

/// Desktop `parseYouTubeLink`: YouTube's own hosts only (youtube.com, www., m., music., youtu.be), http(s).
pub fn parse_youtube_link(raw: &str) -> Option<YouTubeLink> {
    if raw.encode_utf16().count() > 2048 { return None; }
    let u = Url::parse(raw).ok()?;
    if !matches!(u.scheme(), "https" | "http") || !u.username().is_empty() || u.password().is_some() { return None; }
    let h = host(&u);
    let s = segs(&u);
    let q = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    let (id, short) = if h == "youtu.be" {
        (s.first().cloned(), false)
    } else if ["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com"].contains(&h.as_str()) {
        match s.first().map(String::as_str) {
            Some("watch") => (q("v"), false),
            Some(k @ ("embed" | "shorts" | "live")) if s.len() > 1 => (s.get(1).cloned(), k == "shorts"),
            _ => (None, false),
        }
    } else { (None, false) };
    let id = id.filter(|i| i.len() == 11 && i.chars().all(slug_c))?;
    let hash_t = u.fragment().and_then(|f| url::form_urlencoded::parse(f.as_bytes()).find(|(n, _)| n == "t").map(|(_, v)| v.into_owned()));
    let start = parse_youtube_time(q("t").or_else(|| q("start")).or(hash_t).as_deref());
    Some(YouTubeLink { id, start, short })
}

/// The privacy-enhanced player URL, built from the parsed id only (desktop `youTubeEmbedSrc`; the phone has no
/// page origin, so `origin` is the app's own https origin). Mounted only after the user presses play.
pub fn youtube_player_url(link: &YouTubeLink, origin: &str) -> String {
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    q.append_pair("autoplay", "1");
    q.append_pair("playsinline", "1");
    q.append_pair("origin", origin);
    if link.start > 0 { q.append_pair("start", &link.start.to_string()); }
    format!("https://www.youtube-nocookie.com/embed/{}?{}", link.id, q.finish())
}

// ── phase-4 providers ──────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TwitchRef { Clip { slug: String, channel: Option<String> }, Video { id: String }, Channel { login: String } }

const TWITCH_RESERVED: &[&str] = &[
    "directory", "videos", "settings", "p", "downloads", "jobs", "search", "login", "signup", "subscriptions",
    "inventory", "wallet", "drops", "friends", "messages", "payments", "prime", "turbo", "store", "team", "u",
    "moderator", "popout", "embed", "broadcast", "user", "privacy", "legal", "clip", "clips", "creatorcamp",
    "following", "collections", "bits", "partner", "redeem", "activate", "products", "event", "events", "about",
    "security", "dashboard", "manager", "help", "logout", "passport-callback", "twitchcon",
];
fn slug(s: &str) -> bool { chars_in(s, 3, 100, slug_c) }
fn login(s: &str) -> bool { chars_in(s, 1, 25, alnum_) }
fn reserved(s: &str) -> bool { let l = s.to_lowercase(); TWITCH_RESERVED.contains(&l.as_str()) }

pub fn twitch_ref_of(raw: &str) -> Option<TwitchRef> {
    let u = parse_https(raw)?;
    let h = host(&u);
    let s = segs(&u);
    if h == "clips.twitch.tv" {
        if s.len() != 1 || s[0] == "embed" || !slug(&s[0]) { return None; }
        return Some(TwitchRef::Clip { slug: s[0].clone(), channel: None });
    }
    if !["twitch.tv", "www.twitch.tv", "m.twitch.tv", "go.twitch.tv"].contains(&h.as_str()) { return None; }
    let s0 = s.first().map(String::as_str);
    if s0 == Some("videos") && s.len() == 2 && digits(&s[1], 1, 15) { return Some(TwitchRef::Video { id: s[1].clone() }); }
    if s0 == Some("clip") && s.len() == 2 && slug(&s[1]) { return Some(TwitchRef::Clip { slug: s[1].clone(), channel: None }); }
    if s.len() == 3 && s[1] == "clip" && login(&s[0]) && slug(&s[2]) && !reserved(&s[0]) {
        return Some(TwitchRef::Clip { slug: s[2].clone(), channel: Some(s[0].to_lowercase()) });
    }
    if s.len() == 3 && s[1] == "v" && digits(&s[2], 1, 15) { return Some(TwitchRef::Video { id: s[2].clone() }); }
    if s.len() == 1 && login(&s[0]) && !reserved(&s[0]) { return Some(TwitchRef::Channel { login: s[0].to_lowercase() }); }
    None
}

pub fn twitch_player_id(r: &TwitchRef) -> String {
    match r { TwitchRef::Clip { slug, .. } => format!("clip:{slug}"), TwitchRef::Video { id } => format!("video:{id}"), TwitchRef::Channel { login } => format!("channel:{login}") }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XStatusRef { pub id: String, pub handle: Option<String> }

/// Only X's own hosts: a mirror (fxtwitter, vxtwitter…) is a different site the reader would open.
pub fn x_status_ref_of(raw: &str) -> Option<XStatusRef> {
    let u = parse_https(raw)?;
    if !["x.com", "www.x.com", "mobile.x.com", "twitter.com", "www.twitter.com", "mobile.twitter.com"].contains(&host(&u).as_str()) { return None; }
    let s = segs(&u);
    let g = |i: usize| s.get(i).map(String::as_str);
    if g(0) == Some("i") && (g(1) == Some("status") || (g(1) == Some("web") && g(2) == Some("status"))) {
        let id = if g(1) == Some("status") { g(2) } else { g(3) };
        return id.filter(|i| digits(i, 1, 20)).map(|i| XStatusRef { id: i.to_owned(), handle: None });
    }
    if s.len() >= 3 && (s[1] == "status" || s[1] == "statuses") && chars_in(&s[0], 1, 15, alnum_) && digits(&s[2], 1, 20) {
        let rest = &s[3..];
        if !rest.is_empty() && !(rest.len() == 2 && (rest[0] == "photo" || rest[0] == "video") && matches!(rest[1].as_str(), "1" | "2" | "3" | "4")) { return None; }
        return Some(XStatusRef { id: s[2].clone(), handle: Some(s[0].clone()) });
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TikTokRef { pub id: Option<String>, pub handle: Option<String>, pub short: bool }

pub fn tiktok_ref_of(raw: &str) -> Option<TikTokRef> {
    let u = parse_https(raw)?;
    let h = host(&u);
    let s = segs(&u);
    let short = |x: &str| chars_in(x, 5, 16, |c| c.is_ascii_alphanumeric());
    if h == "vm.tiktok.com" || h == "vt.tiktok.com" {
        return (s.len() == 1 && short(&s[0])).then_some(TikTokRef { id: None, handle: None, short: true });
    }
    if !["tiktok.com", "www.tiktok.com", "m.tiktok.com"].contains(&h.as_str()) { return None; }
    if s.len() == 2 && s[0] == "t" && short(&s[1]) { return Some(TikTokRef { id: None, handle: None, short: true }); }
    // `/@/video/<id>` (empty handle) is where a short share link redirects to (seen live 2026-11-28).
    if s.len() == 3 && s[0] == "@" && s[1] == "video" && digits(&s[2], 10, 25) { return Some(TikTokRef { id: Some(s[2].clone()), handle: None, short: false }); }
    if s.len() == 3 && s[0].starts_with('@') && chars_in(&s[0][1..], 1, 30, |c| c.is_ascii_alphanumeric() || c == '_' || c == '.') && s[1] == "video" && digits(&s[2], 10, 25) {
        return Some(TikTokRef { id: Some(s[2].clone()), handle: Some(s[0][1..].to_owned()), short: false });
    }
    if s.len() == 3 && s[0] == "embed" && s[1] == "v2" && digits(&s[2], 10, 25) { return Some(TikTokRef { id: Some(s[2].clone()), handle: None, short: false }); }
    if s.len() == 2 && s[0] == "v" {
        if let Some(id) = s[1].strip_suffix(".html").filter(|i| digits(i, 10, 25)) { return Some(TikTokRef { id: Some(id.to_owned()), handle: None, short: false }); }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedditRef { pub id: Option<String>, pub sub: Option<String>, pub share: Option<String> }

pub fn reddit_ref_of(raw: &str) -> Option<RedditRef> {
    let u = parse_https(raw)?;
    let h = host(&u);
    let s = segs(&u);
    let post_id = |x: &str| chars_in(x, 4, 10, |c| c.is_ascii_alphanumeric());
    if h == "redd.it" { return (s.len() == 1 && post_id(&s[0])).then(|| RedditRef { id: Some(s[0].to_lowercase()), sub: None, share: None }); }
    if !["reddit.com", "www.reddit.com", "old.reddit.com", "new.reddit.com", "np.reddit.com", "m.reddit.com", "sh.reddit.com"].contains(&h.as_str()) { return None; }
    let g = |i: usize| s.get(i).map(String::as_str);
    if g(0) == Some("comments") && g(1).is_some_and(post_id) && s.len() <= 3 { return Some(RedditRef { id: Some(s[1].to_lowercase()), sub: None, share: None }); }
    if g(0) == Some("r") && g(1).is_some_and(|x| chars_in(x, 2, 21, alnum_)) {
        if g(2) == Some("comments") && g(3).is_some_and(post_id) && s.len() <= 5 { return Some(RedditRef { id: Some(s[3].to_lowercase()), sub: Some(s[1].clone()), share: None }); }
        if g(2) == Some("s") && s.len() == 4 && chars_in(&s[3], 6, 16, |c| c.is_ascii_alphanumeric()) { return Some(RedditRef { id: None, sub: Some(s[1].clone()), share: Some(s[3].clone()) }); }
    }
    None
}

pub fn reddit_canonical_url(r: &RedditRef) -> Option<String> {
    let id = r.id.as_ref()?;
    Some(match &r.sub { Some(s) => format!("https://www.reddit.com/r/{s}/comments/{id}/"), None => format!("https://www.reddit.com/comments/{id}/") })
}

/// Which post card a `post` embed is: from the reader's own parse of the link, never a field in the message.
pub fn post_provider(url: &str) -> Option<&'static str> {
    if x_status_ref_of(url).is_some() { Some("x") } else if reddit_ref_of(url).is_some() { Some("reddit") } else { None }
}

// ── players (Twitch, TikTok) ───────────────────────────────────────────────

/// The player id the visible link names: `Some(Some(id))`, `Some(None)` for a short share link whose target the
/// reader cannot know, `None` when the link is not that provider's.
pub fn player_id_for_link(provider: &str, url: &str) -> Option<Option<String>> {
    match provider {
        "twitch" => twitch_ref_of(url).map(|r| Some(twitch_player_id(&r))),
        "tiktok" => tiktok_ref_of(url).map(|r| r.id),
        _ => None,
    }
}

/// Desktop `trustedPlayer`: the embed's Twitch / TikTok player when the reader trusts it for this link.
pub fn trusted_frame_player(url: &str, provider: &str, id: &str) -> bool {
    if !matches!(provider, "twitch" | "tiktok") || !crate::link_embeds::is_player_id(provider, id) { return false; }
    match player_id_for_link(provider, url) {
        None => false,
        Some(None) => true,
        Some(Some(from_link)) => from_link == id,
    }
}

/// Desktop `PLAYER_FRAME_ORIGINS`: the only origins a player frame may have.
pub fn player_origin_allowed(provider: &str, origin: &str) -> bool {
    match provider {
        "twitch" => origin == "https://clips.twitch.tv" || origin == "https://player.twitch.tv",
        "tiktok" => origin == "https://www.tiktok.com",
        _ => false,
    }
}

/// Desktop `playerFrameSrc`: the frame URL for a trusted player, built here from `{ provider, id }`. Twitch needs
/// `parent` = the embedding page's host (the phone's player page is served on the app's own origin).
pub fn player_frame_src(provider: &str, id: &str, parent_host: &str) -> Option<String> {
    if !crate::link_embeds::is_player_id(provider, id) { return None; }
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    let src = match provider {
        "twitch" => {
            if parent_host.is_empty() || parent_host.len() > 253 || !parent_host.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-') { return None; }
            let (kind, value) = id.split_once(':')?;
            let q = format!("parent={}&autoplay=true", enc(parent_host));
            match kind {
                "clip" => format!("https://clips.twitch.tv/embed?clip={}&{q}", enc(value)),
                "video" => format!("https://player.twitch.tv/?video=v{value}&{q}"),
                _ => format!("https://player.twitch.tv/?channel={}&{q}", enc(value)),
            }
        }
        "tiktok" => format!("https://www.tiktok.com/player/v1/{id}?autoplay=1&music_info=1&description=1&rel=0"),
        _ => return None,
    };
    let origin = Url::parse(&src).ok()?.origin().ascii_serialization();
    player_origin_allowed(provider, &origin).then_some(src)
}

/// The player's natural shape (width / height): TikTok and YouTube Shorts are vertical 9:16.
pub fn player_aspect(provider: &str) -> f32 { if provider == "tiktok" { 9.0 / 16.0 } else { 16.0 / 9.0 } }

// ── clip pages (play-time fetch rules) ─────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipLink { pub provider: &'static str, pub id: String, pub page_url: Option<String>, pub direct_url: Option<String> }

pub fn clip_provider_label(p: &str) -> &'static str {
    match p { "medal" => "Medal", "streamable" => "Streamable", "imgur" => "Imgur", "tenor" => "Tenor", "giphy" => "GIPHY", _ => "" }
}

const STREAMABLE_RESERVED: &[&str] = & ["login", "signup", "pricing", "about", "upload", "settings", "terms", "privacy", "documentation", "blog", "careers", "help", "contact", "videos", "clipper", "free", "static", "api"];
const IMGUR_RESERVED: &[&str] = & ["upload", "about", "apps", "privacy", "tos", "rules", "signin", "register", "search", "hot", "new", "top", "random", "memegen", "vidgif", "emerald", "gallery", "user", "account", "download"];

fn re(cell: &'static std::sync::OnceLock<regex::Regex>, pat: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(pat).expect("clip regex"))
}

/// Desktop `clipLinkOf` (main-process authority copy; its regexes, the `i` flag spelled out as ASCII classes). Pure; never fetches.
pub fn clip_link_of(raw: &str) -> Option<ClipLink> {
    use std::sync::OnceLock;
    static MEDAL: OnceLock<regex::Regex> = OnceLock::new();
    static STREAMABLE: OnceLock<regex::Regex> = OnceLock::new();
    static IMGUR_GIFV: OnceLock<regex::Regex> = OnceLock::new();
    static IMGUR: OnceLock<regex::Regex> = OnceLock::new();
    static TENOR: OnceLock<regex::Regex> = OnceLock::new();
    static GIPHY: OnceLock<regex::Regex> = OnceLock::new();
    let u = parse_https(raw)?;
    let h = host(&u);
    let h = h.strip_prefix("www.").unwrap_or(&h).to_owned();
    let path = u.path().to_owned();
    let cap = |r: &regex::Regex| r.captures(&path).and_then(|c| c.get(1)).map(|m| m.as_str().to_owned());
    match h.as_str() {
        "medal.tv" => {
            let id = cap(re(&MEDAL, r"^/(?:[a-zA-Z]{2}(?:-[a-zA-Z]{2})?/)?(?:[gG][aA][mM][eE][sS]/[a-zA-Z0-9-]{1,64}/)?[cC][lL][iI][pP][sS]?/([A-Za-z0-9_-]{4,40})(?:/[^/]*)?/?$"))?;
            Some(ClipLink { provider: "medal", id, page_url: Some(format!("https://medal.tv{path}")), direct_url: None })
        }
        "streamable.com" => {
            let id = cap(re(&STREAMABLE, r"^/(?:[eE]/)?([a-zA-Z0-9]{3,12})/?$"))?;
            if STREAMABLE_RESERVED.contains(&id.to_lowercase().as_str()) { return None; }
            Some(ClipLink { provider: "streamable", page_url: Some(format!("https://streamable.com/{id}")), id, direct_url: None })
        }
        "i.imgur.com" => {
            let id = cap(re(&IMGUR_GIFV, r"^/([A-Za-z0-9]{5,10})\.gifv$"))?;
            Some(ClipLink { provider: "imgur", direct_url: Some(format!("https://i.imgur.com/{id}.mp4")), id, page_url: None })
        }
        "imgur.com" => {
            let id = cap(re(&IMGUR, r"^/([A-Za-z0-9]{5,10})/?$"))?;
            if IMGUR_RESERVED.contains(&id.to_lowercase().as_str()) { return None; }
            Some(ClipLink { provider: "imgur", page_url: Some(format!("https://imgur.com/{id}")), id, direct_url: None })
        }
        "tenor.com" => {
            let id = cap(re(&TENOR, r"^/(?:[a-zA-Z]{2}(?:-[a-zA-Z]{2})?/)?[vV][iI][eE][wW]/[A-Za-z0-9%_-]*-([0-9]{5,25})/?$"))?;
            Some(ClipLink { provider: "tenor", id, page_url: Some(format!("https://tenor.com{path}")), direct_url: None })
        }
        "giphy.com" => {
            let id = cap(re(&GIPHY, r"^/(?:gifs/(?:[A-Za-z0-9_-]*-)?|embed/)([A-Za-z0-9]{6,40})/?$"))?;
            Some(ClipLink { provider: "giphy", direct_url: Some(format!("https://media.giphy.com/media/{id}/giphy.mp4")), id, page_url: None })
        }
        _ => None,
    }
}

/// Hosts a provider's clip PAGE may be served from (every redirect hop is checked).
pub fn page_host_allowed(provider: &str, hostname: &str) -> bool {
    let h = hostname.to_ascii_lowercase();
    match provider {
        "medal" => h == "medal.tv" || h == "www.medal.tv",
        "streamable" => h == "streamable.com" || h == "www.streamable.com",
        "imgur" => h == "imgur.com" || h == "www.imgur.com",
        "tenor" => h == "tenor.com" || h == "www.tenor.com",
        _ => false, // giphy: never fetched
    }
}

/// Hosts a provider's VIDEO FILE may start on (desktop `mediaHostAllowed`).
pub fn media_host_allowed(provider: &str, hostname: &str) -> bool {
    let h = hostname.to_ascii_lowercase();
    let numbered = |prefix: &str, suffix: &str, any_digits: bool| h.strip_prefix(prefix).and_then(|r| r.strip_suffix(suffix)).is_some_and(|d| if any_digits { d.chars().all(|c| c.is_ascii_digit()) } else { d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) });
    match provider {
        "medal" => h == "cdn.medal.tv" || h == "medal.tv",
        "streamable" => h.ends_with(".streamable.com"),
        "imgur" => h == "i.imgur.com",
        "tenor" => h == "media.tenor.com" || numbered("media", ".tenor.com", true) || h == "c.tenor.com",
        "giphy" => h == "media.giphy.com" || h == "i.giphy.com" || numbered("media", ".giphy.com", false),
        _ => false,
    }
}

/// GIF-like loops (Tenor / GIPHY pages, Imgur .gifv): drawn and played under the GIF rules.
pub fn gif_loop_media_host(c: &ClipLink) -> Option<&'static str> {
    match c.provider { "tenor" => Some("media.tenor.com"), "giphy" => Some("media.giphy.com"), "imgur" if c.direct_url.is_some() => Some("i.imgur.com"), _ => None }
}

/// An https link straight to a video file (.mp4 / .m4v / .webm / .mov).
pub fn is_direct_video_url(raw: &str) -> bool {
    parse_https(raw).is_some_and(|u| { let p = u.path().to_ascii_lowercase(); [".mp4", ".m4v", ".webm", ".mov"].iter().any(|e| p.ends_with(e)) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn vectors() -> Value { serde_json::from_str(include_str!("../../../test-vectors/link-embeds.json")).unwrap() }

    #[test]
    fn tiktok_empty_handle_video_link_is_a_player_link() {
        let u = "https://www.tiktok.com/@/video/7431693183202888993?_r=1&_d=x";
        let r = tiktok_ref_of(u).unwrap();
        assert_eq!((r.id.as_deref(), r.handle, r.short), (Some("7431693183202888993"), None, false));
        assert!(trusted_frame_player(u, "tiktok", "7431693183202888993") && !trusted_frame_player(u, "tiktok", "7431693183202888994"));
        assert_eq!(player_frame_src("tiktok", "7431693183202888993", "cipherline.chat").as_deref(), Some("https://www.tiktok.com/player/v1/7431693183202888993?autoplay=1&music_info=1&description=1&rel=0"));
        assert!(tiktok_ref_of("https://www.tiktok.com/@/video/12").is_none() && tiktok_ref_of("https://www.tiktok.com/@/photo/7431693183202888993").is_none());
    }

    #[test]
    fn provider_links_match_desktop() {
        let v = vectors();
        let rows = v["providers"].as_array().unwrap();
        for r in rows {
            let u = r["url"].as_str().unwrap();
            let tw = twitch_ref_of(u).map(|t| match t {
                TwitchRef::Clip { slug, channel } => json!({ "kind": "clip", "slug": slug, "channel": channel }),
                TwitchRef::Video { id } => json!({ "kind": "video", "id": id }),
                TwitchRef::Channel { login } => json!({ "kind": "channel", "login": login }),
            }).unwrap_or(Value::Null);
            assert_eq!(tw, r["twitch"], "twitch {u}");
            assert_eq!(x_status_ref_of(u).map(|x| json!({ "id": x.id, "handle": x.handle })).unwrap_or(Value::Null), r["x"], "x {u}");
            assert_eq!(tiktok_ref_of(u).map(|x| json!({ "id": x.id, "handle": x.handle, "short": x.short })).unwrap_or(Value::Null), r["tiktok"], "tiktok {u}");
            let rd = reddit_ref_of(u);
            assert_eq!(rd.clone().map(|x| json!({ "id": x.id, "sub": x.sub, "share": x.share })).unwrap_or(Value::Null), r["reddit"], "reddit {u}");
            assert_eq!(rd.and_then(|x| reddit_canonical_url(&x)).map(Value::from).unwrap_or(Value::Null), r["reddit_canonical"], "canon {u}");
        }
        assert!(rows.iter().filter(|r| !r["twitch"].is_null() || !r["x"].is_null() || !r["tiktok"].is_null() || !r["reddit"].is_null()).count() > 15, "positive control");
    }

    #[test]
    fn youtube_links_match_desktop() {
        for r in vectors()["youtube"].as_array().unwrap() {
            let u = r["url"].as_str().unwrap();
            let got = parse_youtube_link(u).map(|y| json!({ "id": y.id, "start": y.start, "short": y.short })).unwrap_or(Value::Null);
            assert_eq!(got, r["output"], "{u}");
        }
        let l = parse_youtube_link("https://youtu.be/dQw4w9WgXcQ?t=90").unwrap();
        assert_eq!(youtube_player_url(&l, "https://cipherline.chat"), "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?autoplay=1&playsinline=1&origin=https%3A%2F%2Fcipherline.chat&start=90");
    }

    #[test]
    fn clip_links_and_hosts_match_desktop() {
        let v = vectors();
        for r in v["clips"].as_array().unwrap() {
            let u = r["url"].as_str().unwrap();
            let got = clip_link_of(u).map(|c| json!({ "provider": c.provider, "id": c.id, "pageUrl": c.page_url, "directUrl": c.direct_url })).unwrap_or(Value::Null);
            assert_eq!(got, r["clip"], "clip {u}");
            assert_eq!(is_direct_video_url(u), r["direct_video"].as_bool().unwrap(), "direct {u}");
        }
        for r in v["media_hosts"].as_array().unwrap() {
            let (p, h) = (r["provider"].as_str().unwrap(), r["host"].as_str().unwrap());
            assert_eq!(media_host_allowed(p, h), r["media"].as_bool().unwrap(), "media {p} {h}");
            assert_eq!(page_host_allowed(p, h), r["page"].as_bool().unwrap(), "page {p} {h}");
        }
    }

    #[test]
    fn players_are_built_by_the_reader_and_match_desktop() {
        for r in vectors()["players"].as_array().unwrap() {
            let u = r["url"].as_str().unwrap();
            let (p, id) = (r["player"]["provider"].as_str().unwrap(), r["player"]["id"].as_str().unwrap());
            let trusted = trusted_frame_player(u, p, id);
            assert_eq!(trusted, r["trusted"].as_bool().unwrap(), "trusted {u} {p} {id}");
            let frame = if trusted { player_frame_src(p, id, "localhost") } else { None };
            assert_eq!(frame.map(Value::from).unwrap_or(Value::Null), r["frame"], "frame {u}");
        }
        // Defence in depth: a parent host that is not a host builds nothing.
        assert_eq!(player_frame_src("twitch", "channel:shroud", "evil.example/x?"), None);
        assert_eq!(player_frame_src("twitch", "clip:../x", "localhost"), None);
    }
}
