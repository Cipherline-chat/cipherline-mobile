//! Phase-4 provider adapters: Twitch, X / Twitter, TikTok, Reddit (desktop `unfurl/{twitch,x,tiktok,reddit,social}.ts`).
//!
//! Each fills a draft embed from that provider's public, key-less endpoints and fetches its pictures, on the SENDER's
//! device, through the same guarded fetch as every unfurl, with a per-provider host allow-list on every hop.
//! Fail soft: a provider that refuses or changed shape gives the best card it can (Twitch / TikTok still get a player
//! built from the link alone), never an error the composer would show.
//!
//! Checked live by the desktop on 2026-11-23 (the fixtures in `fixtures/providers/` are those captures):
//!   - Twitch has no public oEmbed; its pages carry OpenGraph + JSON-LD. The FIRST request is often answered with the
//!     generic app shell (og:title "Twitch"), so it is retried once. A clip is always read from clips.twitch.tv.
//!   - X: `cdn.syndication.twimg.com/tweet-result` (the embed widget's endpoint; no key, no cookie) with the widget's
//!     derived `token`; `publish.x.com/oembed` is the words-only fallback. The x.com page itself returns nothing.
//!   - TikTok: oEmbed is bare today, so the video page's rehydration JSON fills the card.
//!   - Reddit: oEmbed gives title + author; the post's `.json` (often blocked) gives pictures, video and counts.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::fetch::{fetch_text, HostOk, Net, OpenOpts, TextOpts, HTML_MAX, OEMBED_MAX, PREVIEW_UA, TIMEOUT, UA};
use crate::html::{parse_page_meta, PageMeta};
use crate::links::*;
use crate::text::clean_text;

/// A fetched picture's bytes, before the sender re-encodes them.
#[derive(Clone, Debug, PartialEq)]
pub struct Fetched { pub bytes: Vec<u8>, pub mime: String }

/// What an adapter hands back: the draft (no pictures) + the pictures' bytes.
#[derive(Debug, Default)]
pub struct SocialResult {
    pub embed: Map<String, Value>, pub image: Option<Fetched>, pub icon: Option<Fetched>, pub images: Vec<Fetched>,
    /// For the shared page fallback (`unfurl::with_page_fallback`): whether a read of the link's page is the real page (Twitch's generic
    /// app shell is not: its picture is the Twitch logo, not the clip).
    pub page_usable: Option<fn(&PageMeta) -> bool>,
}

pub struct Ctx<'a, N: Net> {
    pub net: &'a N,
    /// Pause before Twitch's retry and before the one retry of a transient failure (zero in tests: both then retry at once).
    pub retry_pause: Duration,
    /// The TikTok video page's own deadline (it is ~400 KB with its data ~395 KB in; [`TIKTOK_PAGE_TIMEOUT`] in production).
    pub page_timeout: Duration,
    /// A request failed TRANSIENTLY on its retry too (a timeout, a reset, a 5xx / 429, a challenge page): what the adapter built may be a degraded
    /// card that is worth building again later (`unfurl_link` marks the result `transient`; desktop `onTransient`).
    transient: AtomicBool,
}

/// The TikTok video page's deadline (desktop `UNFURL_LIMITS.providerPageTimeoutMs`, 2026-11-28): the whole-request 4 s threw away a page whose data
/// script had arrived on a slow line.
pub const TIKTOK_PAGE_TIMEOUT: Duration = Duration::from_millis(6000);
/// The pause before the one retry of a transient failure (desktop `RETRY_DELAY_MS`): short, so the retry still lands inside the late-preview window.
pub const RETRY_DELAY: Duration = Duration::from_millis(350);

impl<'a, N: Net> Ctx<'a, N> {
    pub fn new(net: &'a N, retry_pause: Duration) -> Self { Self { net, retry_pause, page_timeout: TIKTOK_PAGE_TIMEOUT, transient: AtomicBool::new(false) } }
    /// Did a request fail transiently even on its retry?
    pub fn transient(&self) -> bool { self.transient.load(Ordering::SeqCst) }
    fn mark_transient(&self) { self.transient.store(true, Ordering::SeqCst); }
    /// The pause before a transient failure's one retry (none while `retry_pause` is zero, i.e. in tests).
    fn retry_delay(&self) -> Duration { if self.retry_pause.is_zero() { Duration::ZERO } else { RETRY_DELAY } }
}

fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex { cell.get_or_init(|| Regex::new(pat).unwrap()) }

async fn json_doc<N: Net>(c: &Ctx<'_, N>, url: &str, host_ok: HostOk<'_>) -> Option<String> { json_doc_ua(c, url, host_ok, UA).await }

/// A provider's JSON; a transient failure (retry.rs's classes: [`FetchError::is_transient`]) is tried once more after [`RETRY_DELAY`].
async fn json_doc_ua<N: Net>(c: &Ctx<'_, N>, url: &str, host_ok: HostOk<'_>, ua: &str) -> Option<String> {
    for attempt in 0..2 {
        let got = fetch_text(c.net, url, &TextOpts {
            max_redirects: 3, host_allowed: host_ok, user_agent: ua, timeout: TIMEOUT,
            ..TextOpts::new("application/json", &["application/json", "text/json", "text/javascript"], OEMBED_MAX)
        }).await;
        match got {
            Ok(r) => return Some(r.text),
            Err(e) if e.is_transient() => { if attempt == 0 { tokio::time::sleep(c.retry_delay()).await; } else { c.mark_transient(); } }
            Err(_) => return None,
        }
    }
    None
}

/// How a provider PAGE is read (desktop `html()` options).
#[derive(Default)]
struct PageOpts {
    /// A deadline of its own (default [`TIMEOUT`]).
    timeout: Option<Duration>,
    /// A page still arriving at the deadline is handed back as far as it got (the data may already be in it) instead of failing outright.
    partial: bool,
    /// Says when a 200 page is a bot / captcha challenge instead of the page: asked once more like a 503; the second one is returned as it is.
    challenge: Option<fn(&str) -> bool>,
}

fn never_stop() -> &'static Regex {
    // Matches nothing: with `html_head` the page is read to the cap / the end, and what has arrived is handed back when the deadline hits.
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"[^\s\S]").unwrap())
}

async fn html_doc<N: Net>(c: &Ctx<'_, N>, url: &str, host_ok: HostOk<'_>) -> Option<(String, String)> { html_page(c, url, host_ok, PageOpts::default()).await }

/// A provider's page; a transient failure or a challenge page is tried once more after [`RETRY_DELAY`] (the same request on a warm connection usually works).
async fn html_page<N: Net>(c: &Ctx<'_, N>, url: &str, host_ok: HostOk<'_>, o: PageOpts) -> Option<(String, String)> {
    let mut last: Option<(String, String)> = None;
    for attempt in 0..2 {
        let got = fetch_text(c.net, url, &TextOpts {
            truncate: true, host_allowed: host_ok, timeout: o.timeout.unwrap_or(TIMEOUT),
            html_head: o.partial, stop_at: o.partial.then(never_stop),
            ..TextOpts::new("text/html,application/xhtml+xml;q=0.9,*/*;q=0.1", &["text/html", "application/xhtml+xml"], HTML_MAX)
        }).await;
        match got {
            Ok(r) => {
                let page = (r.text, r.final_url);
                if o.challenge.is_some_and(|f| f(&page.0)) {
                    last = Some(page);
                    if attempt == 0 { tokio::time::sleep(c.retry_delay()).await; continue; }
                    c.mark_transient();
                    return last;
                }
                return Some(page);
            }
            Err(e) if e.is_transient() => { if attempt == 0 { tokio::time::sleep(c.retry_delay()).await; } else { c.mark_transient(); return last; } }
            Err(_) => return last,
        }
    }
    last
}

async fn pic<N: Net>(c: &Ctx<'_, N>, url: Option<&str>, host_ok: HostOk<'_>) -> Option<Fetched> {
    let (bytes, mime) = crate::fetch::fetch_image(c.net, url?, host_ok).await.ok()?;
    Some(Fetched { bytes, mime })
}

fn put(m: &mut Map<String, Value>, k: &str, v: impl Into<Value>) { m.insert(k.to_owned(), v.into()); }
fn put_opt(m: &mut Map<String, Value>, k: &str, v: Option<impl Into<Value>>) { if let Some(v) = v { m.insert(k.to_owned(), v.into()); } }

/// `Y-M-DTH:M:SZ` for a Unix time in seconds.
pub fn iso_from_epoch(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// An ISO-8601 UTC instant (`…Z`, optional millis), re-serialised as JS `toISOString().replace(/\.000Z$/,'Z')` would.
fn iso_normalize(v: &str) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let m = rx(&R, r"^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d{1,3}))?Z$").captures(v)?;
    let ms = m.get(2).map_or("000".to_owned(), |x| format!("{:0<3}", x.as_str()));
    Some(if ms == "000" { format!("{}Z", &m[1]) } else { format!("{}.{ms}Z", &m[1]) })
}

fn s(v: Option<&Value>) -> Option<&str> { v.and_then(Value::as_str) }
fn int(v: Option<&Value>) -> Option<i64> { v.and_then(Value::as_i64) }
fn pos_num(v: Option<&Value>) -> Option<f64> {
    match v? { Value::Number(n) => n.as_f64().filter(|x| x.is_finite() && *x > 0.0), Value::String(t) if !t.is_empty() && t.len() <= 12 && t.bytes().all(|b| b.is_ascii_digit()) => t.parse().ok().filter(|x: &f64| *x > 0.0), _ => None }
}

// ── Twitch ─────────────────────────────────────────────────────────────────────────────────────────────────────────

/// Twitch's generic shell instead of the page asked for (no metadata yet).
pub fn is_generic_twitch_shell(p: &PageMeta) -> bool {
    p.title.as_deref().unwrap_or("").trim().eq_ignore_ascii_case("twitch") && p.kind.as_deref().unwrap_or("website") == "website"
}

pub fn twitch_page_url(r: &TwitchRef) -> String {
    match r {
        TwitchRef::Clip { slug, .. } => format!("https://clips.twitch.tv/{slug}"),
        TwitchRef::Video { id } => format!("https://www.twitch.tv/videos/{id}"),
        TwitchRef::Channel { login } => format!("https://www.twitch.tv/{login}"),
    }
}
pub fn twitch_page_host_ok(h: &str) -> bool { matches!(h, "clips.twitch.tv" | "www.twitch.tv" | "twitch.tv" | "m.twitch.tv") }
pub fn twitch_image_host_ok(h: &str) -> bool { matches!(h, "static-cdn.jtvnw.net" | "clips-media-assets2.twitch.tv") }

#[derive(Debug, Default, PartialEq)]
pub struct TwitchFacts { pub title: Option<String>, pub author: Option<String>, pub tag: Option<String> }

/// "<title> - <channel> on Twitch" → title + channel; "<channel> - Twitch" (a channel page) → channel.
pub fn twitch_facts(page: &PageMeta, r: &TwitchRef) -> TwitchFacts {
    static ON: OnceLock<Regex> = OnceLock::new();
    static CH: OnceLock<Regex> = OnceLock::new();
    static GAME: OnceLock<Regex> = OnceLock::new();
    let raw = page.title.as_deref().unwrap_or("").trim().to_owned();
    let (mut title, mut author) = (None, None);
    if let Some(m) = rx(&ON, r"(?i)^(.*\S)\s+-\s+(.{1,40}?)\s+on Twitch$").captures(&raw) { title = Some(m[1].to_owned()); author = Some(m[2].to_owned()); }
    else if let Some(c) = rx(&CH, r"(?i)^(.{1,40}?)\s+-\s+Twitch$").captures(&raw) { author = Some(c[1].to_owned()); }
    else if !raw.is_empty() && !raw.eq_ignore_ascii_case("twitch") { title = Some(raw); }
    if author.is_none() { if let TwitchRef::Clip { channel: Some(c), .. } = r { author = Some(c.clone()); } }
    if author.is_none() { if let TwitchRef::Channel { login } = r { author = Some(login.clone()); } }
    // Game: the clip description reads "Watch <ch>'s <Game> clip titled …".
    let game = rx(&GAME, r"(?i)^Watch .{1,40}?'s (.{1,60}?) clip titled ").captures(page.description.as_deref().unwrap_or("")).map(|m| m[1].to_owned());
    let tag = game.or_else(|| Some(match r { TwitchRef::Channel { .. } => "Channel", TwitchRef::Video { .. } => "VOD", TwitchRef::Clip { .. } => "Clip" }.to_owned()));
    TwitchFacts { title, author, tag }
}

async fn twitch<N: Net>(c: &Ctx<'_, N>, url: &str) -> Option<SocialResult> {
    let r = twitch_ref_of(url)?;
    let mut e = Map::new();
    put(&mut e, "url", url);
    put(&mut e, "kind", "player");
    put(&mut e, "site", "Twitch");
    put(&mut e, "player", json!({ "provider": "twitch", "id": twitch_player_id(&r) }));
    let mut page: Option<PageMeta> = None;
    for attempt in 0..2 {
        if let Some((text, fin)) = html_doc(c, &twitch_page_url(&r), Some(&twitch_page_host_ok)).await {
            let p = parse_page_meta(&text, &fin);
            if !is_generic_twitch_shell(&p) { page = Some(p); break; }
        }
        if attempt == 0 { tokio::time::sleep(c.retry_pause).await; }
    }
    let facts = twitch_facts(&page.clone().unwrap_or_default(), &r);
    let fallback = match &r {
        TwitchRef::Channel { login } => format!("{} on Twitch", facts.author.clone().unwrap_or_else(|| login.clone())),
        TwitchRef::Video { .. } => "Twitch video".into(),
        TwitchRef::Clip { .. } => "Twitch clip".into(),
    };
    put(&mut e, "title", facts.title.unwrap_or(fallback));
    put_opt(&mut e, "author", facts.author);
    put_opt(&mut e, "tag", facts.tag);
    if matches!(r, TwitchRef::Channel { .. }) { if let Some(d) = page.as_ref().and_then(|p| p.description.clone()) { put(&mut e, "description", d); } }
    let usable: Option<fn(&PageMeta) -> bool> = Some(|p| !is_generic_twitch_shell(p));
    let Some(img) = page.as_ref().and_then(|p| p.image.clone()) else { return Some(SocialResult { embed: e, page_usable: usable, ..Default::default() }) };
    let got = pic(c, Some(&img.url), Some(&twitch_image_host_ok)).await;
    // A channel's picture is its profile picture (square): the author's icon, not a video frame.
    Some(if matches!(r, TwitchRef::Channel { .. }) { SocialResult { embed: e, icon: got, page_usable: usable, ..Default::default() } } else { SocialResult { embed: e, image: got, page_usable: usable, ..Default::default() } })
}

// ── X / Twitter ────────────────────────────────────────────────────────────────────────────────────────────────────

/// JS `Number#toString(36)` (V8's DoubleToRadixCString): the shortest digits that round-trip, integer and fraction part.
pub fn js_radix36(value: f64) -> String {
    const CH: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if value == 0.0 { return "0".into(); }
    let neg = value < 0.0;
    let value = value.abs();
    let mut integer = value.floor();
    let mut fraction = value - integer;
    let next = f64::from_bits(value.to_bits() + 1);
    let mut delta = (0.5 * (next - value)).max(f64::from_bits(1));
    let mut frac_digits: Vec<u8> = Vec::new();
    if fraction >= delta {
        loop {
            fraction *= 36.0;
            delta *= 36.0;
            let digit = fraction as usize;
            frac_digits.push(CH[digit]);
            fraction -= digit as f64;
            if fraction > 0.5 || (fraction == 0.5 && (digit & 1) == 1) {
                if fraction + delta > 1.0 {
                    // Round up, propagating the carry.
                    loop {
                        match frac_digits.pop() {
                            None => { integer += 1.0; break; }
                            Some(c) => {
                                let d = if c > b'9' { (c - b'a' + 10) as usize } else { (c - b'0') as usize };
                                if d + 1 < 36 { frac_digits.push(CH[d + 1]); break; }
                            }
                        }
                    }
                    break;
                }
            }
            if fraction < delta { break; }
        }
    }
    let mut int_digits: Vec<u8> = Vec::new();
    // Integers beyond 2^53 print with trailing zeros, as V8 does.
    while integer >= 9007199254740992.0 { integer /= 36.0; int_digits.push(b'0'); }
    loop {
        let rem = integer % 36.0;
        int_digits.push(CH[rem as usize]);
        integer = (integer - rem) / 36.0;
        if integer <= 0.0 { break; }
    }
    int_digits.reverse();
    let mut out = String::new();
    if neg { out.push('-'); }
    out.push_str(std::str::from_utf8(&int_digits).unwrap());
    if !frac_digits.is_empty() { out.push('.'); out.push_str(std::str::from_utf8(&frac_digits).unwrap()); }
    out
}

/// The `token` X's embed widget sends with tweet-result (derived from the id).
pub fn syndication_token(id: &str) -> String {
    let n: f64 = id.parse().unwrap_or(0.0);
    js_radix36((n / 1e15) * std::f64::consts::PI).chars().filter(|c| *c != '0' && *c != '.').collect()
}

pub fn syndication_url(id: &str) -> String { format!("https://cdn.syndication.twimg.com/tweet-result?id={id}&token={}&lang=en", syndication_token(id)) }

pub fn x_oembed_url(id: &str, handle: Option<&str>) -> String {
    let status = format!("https://x.com/{}/status/{id}", handle.unwrap_or("i"));
    format!("https://publish.x.com/oembed?url={}&omit_script=1&dnt=true", url::form_urlencoded::byte_serialize(status.as_bytes()).collect::<String>())
}

fn https_on(v: &Value, ok: fn(&str) -> bool) -> Option<url::Url> {
    let t = v.as_str().filter(|t| t.len() <= 2048)?;
    let u = url::Url::parse(t).ok()?;
    (u.scheme() == "https" && u.username().is_empty() && u.password().is_none() && u.port().is_none() && ok(&u.host_str()?.to_ascii_lowercase())).then_some(u)
}
fn is_pbs(h: &str) -> bool { h == "pbs.twimg.com" }
fn is_twvideo(h: &str) -> bool { h == "video.twimg.com" }

#[derive(Debug, PartialEq)]
pub struct TweetVideo { pub url: String, pub width: Option<u32>, pub height: Option<u32>, pub duration_s: Option<f64>, pub poster: Option<String>, pub looped: bool }
#[derive(Debug, PartialEq)]
pub struct TweetFacts {
    pub id: String, pub name: String, pub handle: String, pub avatar_url: Option<String>, pub text: String, pub created_at: Option<String>,
    pub photos: Vec<String>, pub video: Option<TweetVideo>, pub sensitive: bool,
}

fn avatar_of(v: Option<&Value>) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let u = https_on(v?, is_pbs)?;
    Some(rx(&R, r"(?i)_normal(\.[a-z]{3,4})$").replace(u.as_str(), "_200x200$1").into_owned())
}

/// A photo's URL at a card-sized rendition.
fn photo_url(v: Option<&Value>) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let mut u = https_on(v?, is_pbs)?;
    if let Some(m) = rx(&R, r"(?i)\.(jpg|jpeg|png|webp)$").captures(u.path().to_owned().as_str()) {
        let ext = m[1].to_ascii_lowercase();
        let path = u.path()[..u.path().len() - m[0].len()].to_owned();
        u.set_path(&path);
        u.set_query(Some(&format!("format={}&name=medium", if ext == "jpeg" { "jpg" } else { &ext })));
    }
    Some(u.to_string())
}

/// Text as shown: within display_text_range, t.co links expanded, &amp; etc. decoded.
fn tweet_text(j: &Map<String, Value>) -> String {
    static TCO: OnceLock<Regex> = OnceLock::new();
    let mut text = s(j.get("text")).unwrap_or("").to_owned();
    if let Some(Value::Array(r)) = j.get("display_text_range") {
        let chars: Vec<char> = text.chars().collect();
        if let Some(end) = r.get(1).and_then(Value::as_i64).filter(|e| *e >= 0 && (*e as usize) <= chars.len()) {
            let start = r.first().and_then(Value::as_i64).filter(|b| *b > 0).unwrap_or(0) as usize;
            text = chars[start.min(end as usize)..end as usize].iter().collect();
        }
    }
    if let Some(Value::Object(ents)) = j.get("entities") {
        for e in ents.get("urls").and_then(Value::as_array).into_iter().flatten() {
            if let (Some(short), Some(full)) = (s(e.get("url")), s(e.get("expanded_url"))) {
                if full.starts_with("http://") || full.starts_with("https://") { text = text.replace(short, full); }
            }
        }
    }
    // Any remaining t.co link is the media link (or a quoted tweet's): it says nothing a reader can use.
    let text = rx(&TCO, r"https?://t\.co/[A-Za-z0-9]+").replace_all(&text, "").into_owned();
    text.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").trim().to_owned()
}

/// The best mp4 for an inline player: the highest bitrate up to ~2.5 Mb/s (720p), else the smallest.
fn pick_mp4(variants: Option<&Value>) -> Option<String> {
    let mut mp4s: Vec<(String, i64)> = variants.and_then(Value::as_array).into_iter().flatten().filter_map(|v| {
        let o = v.as_object()?;
        let url = https_on(o.get("url").or(o.get("src"))?, is_twvideo)?;
        let ty = s(o.get("content_type").or(o.get("type")))?;
        (ty == "video/mp4").then(|| (url.to_string(), o.get("bitrate").and_then(Value::as_f64).unwrap_or(0.0) as i64))
    }).collect();
    if mp4s.is_empty() { return None; }
    let mut ok: Vec<&(String, i64)> = mp4s.iter().filter(|v| v.1 <= 2_600_000).collect();
    ok.sort_by(|a, b| b.1.cmp(&a.1));
    if let Some(best) = ok.first() { return Some(best.0.clone()); }
    mp4s.sort_by_key(|v| v.1);
    Some(mp4s[0].0.clone())
}

/// tweet-result JSON → facts; None for a tombstone, an error page, or anything unexpected.
pub fn parse_tweet_result(body: &str) -> Option<TweetFacts> {
    let j: Value = serde_json::from_str(body).ok()?;
    let j = j.as_object()?;
    if s(j.get("__typename")) != Some("Tweet") { return None; }
    let user = j.get("user").and_then(Value::as_object);
    let id = s(j.get("id_str"))?;
    let handle = s(user.and_then(|u| u.get("screen_name")))?;
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) || handle.is_empty() || handle.len() > 15 || !handle.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { return None; }
    let mut photos = Vec::new();
    let mut video: Option<TweetVideo> = None;
    for m in j.get("mediaDetails").and_then(Value::as_array).into_iter().flatten().take(4) {
        let Some(m) = m.as_object() else { continue };
        let info = m.get("original_info").and_then(Value::as_object);
        let dimv = |k: &str| info.and_then(|i| i.get(k)).and_then(Value::as_f64).filter(|n| *n > 0.0 && *n < 65536.0).map(|n| n as u32);
        let ty = s(m.get("type"));
        if ty == Some("photo") {
            if let Some(u) = photo_url(m.get("media_url_https")) { photos.push(u); }
        } else if matches!(ty, Some("video" | "animated_gif")) && video.is_none() {
            let vi = m.get("video_info").and_then(Value::as_object);
            let Some(url) = pick_mp4(vi.and_then(|v| v.get("variants"))) else { continue };
            let ms = vi.and_then(|v| v.get("duration_millis")).and_then(Value::as_f64).unwrap_or(0.0);
            video = Some(TweetVideo {
                url, width: dimv("width"), height: dimv("height"), looped: ty == Some("animated_gif"),
                duration_s: (ms > 0.0).then(|| (ms / 10.0).round() / 100.0),
                poster: m.get("media_url_https").and_then(|v| https_on(v, is_pbs)).map(|u| u.to_string()),
            });
        }
    }
    Some(TweetFacts {
        id: id.to_owned(),
        name: Some(clean_text(s(user.and_then(|u| u.get("name"))).unwrap_or(handle), 120)).filter(|n| !n.is_empty()).unwrap_or_else(|| handle.to_owned()),
        handle: handle.to_owned(),
        avatar_url: avatar_of(user.and_then(|u| u.get("profile_image_url_https"))),
        text: tweet_text(j),
        created_at: s(j.get("created_at")).and_then(iso_normalize),
        photos, video,
        sensitive: j.get("possibly_sensitive") == Some(&Value::Bool(true)),
    })
}

fn decode_basic_entities(t: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    let t = t.replace("&mdash;", "—").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    rx(&R, r"&#(\d{1,6});").replace_all(&t, |c: &regex::Captures| c[1].parse::<u32>().ok().filter(|n| *n > 0).and_then(char::from_u32).map(String::from).unwrap_or_default()).into_owned()
}

/// publish.x.com oEmbed → name, handle and text (the first `<p>` of the blockquote, tags dropped). Plain text only.
pub fn parse_x_oembed(body: &str) -> Option<(String, String, String)> {
    static P: OnceLock<Regex> = OnceLock::new();
    static BR: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    static TCO: OnceLock<Regex> = OnceLock::new();
    let j: Value = serde_json::from_str(body).ok()?;
    let j = j.as_object()?;
    let name = clean_text(s(j.get("author_name")).unwrap_or(""), 120);
    let handle = url::Url::parse(s(j.get("author_url")).unwrap_or("")).ok().and_then(|u| u.path().split('/').find(|x| !x.is_empty()).map(str::to_owned));
    let handle = handle.filter(|h| (1..=15).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))?;
    if name.is_empty() { return None; }
    let p = rx(&P, r"(?is)<p\b[^>]*>(.*?)</p>").captures(s(j.get("html")).unwrap_or("")).map(|m| m[1].to_owned()).unwrap_or_default();
    let p = rx(&BR, r"(?i)<br\s*/?>").replace_all(&p, "\n");
    let p = rx(&TAG, r"<[^>]*>").replace_all(&p, "");
    let text = rx(&TCO, r"https?://t\.co/[A-Za-z0-9]+").replace_all(&decode_basic_entities(&p), "").trim().to_owned();
    Some((name, handle, text))
}

async fn x<N: Net>(c: &Ctx<'_, N>, url: &str) -> Option<SocialResult> {
    let r = x_status_ref_of(url)?;
    let t = match json_doc(c, &syndication_url(&r.id), Some(&|h: &str| h == "cdn.syndication.twimg.com")).await.and_then(|b| parse_tweet_result(&b)) {
        Some(t) => t,
        None => {
            // The oEmbed fallback: words only (no media, no avatar). A deleted tweet has neither.
            let o = json_doc(c, &x_oembed_url(&r.id, r.handle.as_deref()), Some(&|h: &str| h == "publish.x.com" || h == "publish.twitter.com")).await;
            let (name, handle, text) = o.and_then(|b| parse_x_oembed(&b)).filter(|(_, _, t)| !t.is_empty())?;
            let mut e = Map::new();
            for (k, v) in [("url", url.to_owned()), ("kind", "post".into()), ("site", "X".into()), ("author", name), ("author_handle", format!("@{handle}")), ("description", text)] { put(&mut e, k, v); }
            return Some(SocialResult { embed: e, ..Default::default() });
        }
    };
    if t.text.is_empty() && t.video.is_none() && t.photos.is_empty() { return None; }
    let mut e = Map::new();
    put(&mut e, "url", url);
    put(&mut e, "kind", "post");
    put(&mut e, "site", "X");
    put(&mut e, "author", t.name.clone());
    put(&mut e, "author_handle", format!("@{}", t.handle));
    if !t.text.is_empty() { put(&mut e, "description", t.text.clone()); }
    put_opt(&mut e, "published_at", t.created_at.clone());
    if t.sensitive { put(&mut e, "nsfw", true); }
    if let Some(v) = &t.video {
        let mut m = Map::new();
        put(&mut m, "url", v.url.clone());
        put(&mut m, "mime", "video/mp4");
        if let (Some(w), Some(h)) = (v.width, v.height) { put(&mut m, "width", w); put(&mut m, "height", h); }
        put_opt(&mut m, "duration_s", v.duration_s);
        if v.looped { put(&mut m, "loop", true); }
        put(&mut e, "media", Value::Object(m));
    }
    let pbs: HostOk = Some(&|h: &str| h == "pbs.twimg.com");
    let icon = pic(c, t.avatar_url.as_deref(), pbs).await;
    let image = pic(c, t.video.as_ref().and_then(|v| v.poster.as_deref()), pbs).await;
    let mut images = Vec::new();
    for p in t.photos.iter().take(4) { if let Some(f) = pic(c, Some(p), pbs).await { images.push(f); } }
    Some(SocialResult { embed: e, image, icon, images, ..Default::default() })
}

// ── TikTok ─────────────────────────────────────────────────────────────────────────────────────────────────────────

pub fn tiktok_oembed_url(page: &str) -> String { format!("https://www.tiktok.com/oembed?url={}", url::form_urlencoded::byte_serialize(page.as_bytes()).collect::<String>()) }
pub fn tiktok_page_host_ok(h: &str) -> bool { matches!(h, "www.tiktok.com" | "tiktok.com" | "m.tiktok.com" | "vm.tiktok.com" | "vt.tiktok.com") }
/// TikTok's image CDNs (covers, avatars).
pub fn tiktok_image_host_ok(h: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r"^[a-z0-9-]+\.tiktokcdn(?:-us|-eu)?\.com$").is_match(h)
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct TikTokFacts {
    pub id: Option<String>, pub caption: Option<String>, pub author: Option<String>, pub handle: Option<String>,
    pub cover_url: Option<String>, pub avatar_url: Option<String>, pub created_at: Option<String>,
}

fn tt_img(v: Option<&Value>) -> Option<String> {
    let u = https_on(v?, |h| tiktok_image_host_ok(h))?;
    Some(u.to_string())
}

fn id_ok(t: &str) -> bool { (10..=25).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit()) }
fn handle_ok(t: &str) -> bool { (1..=30).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.') }

/// oEmbed JSON → whatever it still says (title, author, thumbnail, the video id).
pub fn parse_tiktok_oembed(body: &str) -> Option<TikTokFacts> {
    static H: OnceLock<Regex> = OnceLock::new();
    let j: Value = serde_json::from_str(body).ok()?;
    let j = j.as_object()?;
    let handle = rx(&H, r"^https://www\.tiktok\.com/@([A-Za-z0-9_.]{1,30})$").captures(s(j.get("author_url")).unwrap_or("")).map(|m| m[1].to_owned());
    Some(TikTokFacts {
        id: s(j.get("embed_product_id")).filter(|i| id_ok(i)).map(str::to_owned),
        caption: s(j.get("title")).map(|t| clean_text(t, 700)).filter(|t| !t.is_empty()),
        author: s(j.get("author_name")).map(|t| clean_text(t, 120)).filter(|t| !t.is_empty()),
        handle,
        cover_url: tt_img(j.get("thumbnail_url")),
        ..Default::default()
    })
}

/// The video page's rehydration JSON → the card's facts; None when it is not there (or not a video).
pub fn parse_tiktok_page(html: &str) -> Option<TikTokFacts> {
    static R: OnceLock<Regex> = OnceLock::new();
    let m = rx(&R, r#"(?is)<script\b[^>]*id=["']__UNIVERSAL_DATA_FOR_REHYDRATION__["'][^>]*>(.*?)</script>"#).captures(html)?;
    if m[1].len() > 1_000_000 { return None; }
    let j: Value = serde_json::from_str(&m[1]).ok()?;
    let item = j.get("__DEFAULT_SCOPE__")?.get("webapp.video-detail")?.get("itemInfo")?.get("itemStruct")?.as_object()?;
    let video = item.get("video").and_then(Value::as_object);
    let author = item.get("author").and_then(Value::as_object);
    let created = pos_num(item.get("createTime"));
    fn g<'a>(o: Option<&'a Map<String, Value>>, k: &str) -> Option<&'a Value> { o.and_then(|o| o.get(k)) }
    Some(TikTokFacts {
        id: s(item.get("id")).filter(|i| id_ok(i)).map(str::to_owned),
        caption: s(item.get("desc")).map(|t| clean_text(t, 700)).filter(|t| !t.is_empty()),
        author: s(g(author, "nickname")).map(|t| clean_text(t, 120)).filter(|t| !t.is_empty()),
        handle: s(g(author, "uniqueId")).filter(|h| handle_ok(h)).map(str::to_owned),
        cover_url: tt_img(g(video, "cover")).or_else(|| tt_img(g(video, "originCover"))),
        avatar_url: tt_img(g(author, "avatarMedium")).or_else(|| tt_img(g(author, "avatarThumb"))),
        created_at: created.filter(|c| *c > 1.1e9 && *c < 4e9).map(|c| iso_from_epoch(c as i64)),
    })
}

/// "Scramble up ur name & I'll try… #foryoupage #aesthetic" → a title without the trailing hashtag run.
pub fn tiktok_title(caption: Option<&str>) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let c = caption?;
    let t = rx(&R, r"(?:\s*#[\p{L}\p{N}_]+)+\s*$").replace(c, "").trim().to_owned();
    Some(if t.is_empty() { c } else { &t }.chars().take(256).collect())
}

/// Where a short share link leads, WITHOUT reading its page: the redirect chain's last URL, whatever the page there answers (a consent / bot wall
/// is a 403 or a page with no data, but the video's id is already in the URL the chain ended on).
/// The chain stops at the first redirect that names the video (desktop `stopBefore`, 2026-11-28): the landing page itself is never requested here
/// (its first byte takes 0.6-1.5 s, and the page is read again right after anyway). Tried once more on a transient failure.
async fn resolve_final<N: Net>(c: &Ctx<'_, N>, url: &str) -> Option<String> {
    let names_video = |next: &str| tiktok_ref_of(next).is_some_and(|r| r.id.is_some());
    for attempt in 0..2 {
        let opened = c.net.open(url, &OpenOpts {
            accept: "text/html,application/xhtml+xml;q=0.9,*/*;q=0.1", max_redirects: 5, headers_timeout: TIMEOUT,
            host_allowed: Some(&tiktok_page_host_ok), user_agent: UA, range_to: None, stop_before: Some(&names_video),
        }).await;
        match opened {
            Ok(o) => return Some(o.final_url), // the body is dropped: the connection closes
            Err(e) if e.is_transient() => { if attempt == 0 { tokio::time::sleep(c.retry_delay()).await; } else { c.mark_transient(); } }
            Err(_) => return None,
        }
    }
    None
}

/// What a 200 video page is (desktop `tikTokPageVerdict`): `Ok` (its data names the video), `Gone` (the data is there but says no video: deleted,
/// private, a region block, a /photo/ post; an answer, not worth asking again) or `Challenge` (no data script at all: TikTok's verify / captcha page,
/// an interstitial or a page cut short; asked once more).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageVerdict { Ok, Gone, Challenge }

pub fn tiktok_page_verdict(html: &str) -> PageVerdict {
    static R: OnceLock<Regex> = OnceLock::new();
    if !rx(&R, r#"(?is)<script\b[^>]*id=["']__UNIVERSAL_DATA_FOR_REHYDRATION__["'][^>]*>.*?</script>"#).is_match(html) { return PageVerdict::Challenge; }
    if parse_tiktok_page(html).is_some() { PageVerdict::Ok } else { PageVerdict::Gone }
}

async fn tiktok<N: Net>(c: &Ctx<'_, N>, url: &str) -> Option<SocialResult> {
    let r = tiktok_ref_of(url)?;
    // A short link names no video until it is followed: take the id from where it lands, so a walled page cannot lose it.
    let landed = if r.short { match resolve_final(c, url).await.and_then(|f| tiktok_ref_of(&f)) { Some(l) if l.id.is_some() => Some(l), _ => None } } else { None };
    let known_id = r.id.clone().or_else(|| landed.as_ref().and_then(|l| l.id.clone()));
    // TikTok's oEmbed refuses a short link (400) but answers for the video's own address; so does its page.
    let doc_url = match &known_id {
        Some(id) if r.short => format!("https://www.tiktok.com/@{}/video/{id}", landed.as_ref().and_then(|l| l.handle.clone()).unwrap_or_default()),
        _ => url.to_owned(),
    };
    let mut facts = json_doc(c, &tiktok_oembed_url(&doc_url), Some(&|h: &str| h == "www.tiktok.com")).await.and_then(|b| parse_tiktok_oembed(&b)).unwrap_or_default();
    let mut id = known_id.or(facts.id.clone());
    if facts.caption.is_none() || facts.author.is_none() || facts.cover_url.is_none() || id.is_none() {
        // The data script ends ~395 KB into the ~408 KB page: its own, longer deadline, and what arrived by then is used (measured live 2026-11-28
        // on a 100 KB/s line: the whole script was in at 4 s, but the 4 s whole-request deadline threw the page away). A 200 page with no complete
        // data script (TikTok's verify / challenge page, or one cut short) is asked once more; a page whose data says the video is gone is an answer.
        let page = html_page(c, &doc_url, Some(&tiktok_page_host_ok), PageOpts { timeout: Some(c.page_timeout), partial: true, challenge: Some(|t| tiktok_page_verdict(t) == PageVerdict::Challenge) }).await;
        if let Some((text, fin)) = page {
            let from_page = parse_tiktok_page(&text).unwrap_or_default();
            // oEmbed's own fields win over the page's.
            let merged = TikTokFacts {
                id: facts.id.clone().or(from_page.id.clone()), caption: facts.caption.clone().or(from_page.caption.clone()), author: facts.author.clone().or(from_page.author.clone()),
                handle: facts.handle.clone().or(from_page.handle.clone()), cover_url: facts.cover_url.clone().or(from_page.cover_url.clone()),
                avatar_url: facts.avatar_url.clone().or(from_page.avatar_url.clone()), created_at: facts.created_at.clone().or(from_page.created_at.clone()),
            };
            // The visible link's own id wins; a short link's comes from where it redirected.
            if id.is_none() { id = tiktok_ref_of(&fin).and_then(|x| x.id).or(from_page.id.clone()); }
            facts = merged;
        }
    }
    // A short link whose video could not be found cannot get a player: no embed.
    let id = id?;
    let handle = facts.handle.clone().or(r.handle.clone()).or_else(|| landed.as_ref().and_then(|l| l.handle.clone()));
    let mut e = Map::new();
    put(&mut e, "url", url);
    put(&mut e, "kind", "player");
    put(&mut e, "site", "TikTok");
    put(&mut e, "player", json!({ "provider": "tiktok", "id": id }));
    put(&mut e, "title", tiktok_title(facts.caption.as_deref()).unwrap_or_else(|| "TikTok video".into()));
    put_opt(&mut e, "author", facts.author.clone().or(handle.clone()));
    put_opt(&mut e, "author_handle", handle.map(|h| format!("@{h}")));
    put_opt(&mut e, "published_at", facts.created_at.clone());
    let ok: HostOk = Some(&|h: &str| tiktok_image_host_ok(h));
    let image = pic(c, facts.cover_url.as_deref(), ok).await;
    let icon = pic(c, facts.avatar_url.as_deref(), ok).await;
    Some(SocialResult { embed: e, image, icon, images: vec![], ..Default::default() })
}

// ── Reddit ─────────────────────────────────────────────────────────────────────────────────────────────────────────

pub fn reddit_oembed_url(post: &str) -> String { format!("https://www.reddit.com/oembed?url={}", url::form_urlencoded::byte_serialize(post.as_bytes()).collect::<String>()) }
pub fn reddit_json_url(id: &str) -> String { format!("https://www.reddit.com/comments/{id}/.json?raw_json=1&limit=1") }
pub fn reddit_old_json_url(id: &str) -> String { format!("https://old.reddit.com/comments/{id}/.json?raw_json=1&limit=1") }
pub fn reddit_api_host_ok(h: &str) -> bool { h == "www.reddit.com" || h == "reddit.com" || h == "old.reddit.com" }
pub fn reddit_image_host_ok(h: &str) -> bool { matches!(h, "i.redd.it" | "preview.redd.it" | "external-preview.redd.it" | "b.thumbs.redditmedia.com" | "a.thumbs.redditmedia.com" | "share.redd.it") }

#[derive(Debug, Default, Clone, PartialEq)]
pub struct RedditVideo { pub url: String, pub width: Option<u32>, pub height: Option<u32>, pub duration_s: Option<i64>, pub has_audio: bool }

#[derive(Debug, Default, Clone, PartialEq)]
pub struct RedditFacts {
    pub title: Option<String>, pub author: Option<String>, pub sub: Option<String>, pub selftext: Option<String>,
    pub score: Option<i64>, pub comments: Option<i64>, pub nsfw: bool, pub spoiler: bool, pub created_at: Option<String>,
    pub images: Vec<String>, pub video: Option<RedditVideo>, pub link_url: Option<String>,
}

fn host_url(v: Option<&Value>, ok: fn(&str) -> bool) -> Option<String> {
    let t = v?.as_str().filter(|t| t.len() <= 2048)?.replace("&amp;", "&");
    let u = url::Url::parse(&t).ok()?;
    (u.scheme() == "https" && u.username().is_empty() && u.port().is_none() && ok(&u.host_str()?.to_ascii_lowercase())).then(|| u.to_string())
}
fn r_user(v: Option<&Value>) -> Option<String> { s(v).filter(|t| (3..=20).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') && *t != "[deleted]").map(str::to_owned) }
fn r_sub(v: Option<&Value>) -> Option<String> { s(v).filter(|t| sub_ok_str(t)).map(str::to_owned) }
fn sub_ok_str(t: &str) -> bool { (2..=21).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') }

/// oEmbed → title, author, subreddit.
pub fn parse_reddit_oembed(body: &str) -> Option<RedditFacts> {
    static H: OnceLock<Regex> = OnceLock::new();
    let j: Value = serde_json::from_str(body).ok()?;
    let j = j.as_object()?;
    let title = s(j.get("title")).map(|t| clean_text(t, 300)).filter(|t| !t.is_empty());
    let author = r_user(j.get("author_name"));
    let sub = rx(&H, r#"href="https://www\.reddit\.com/r/([A-Za-z0-9_]{2,21})/""#).captures(s(j.get("html")).unwrap_or("")).map(|m| m[1].to_owned()).filter(|t| sub_ok_str(t));
    if title.is_none() && author.is_none() { return None; }
    Some(RedditFacts { title, author, sub, ..Default::default() })
}

fn gallery_images(post: &Map<String, Value>) -> Vec<String> {
    let Some(meta) = post.get("media_metadata").and_then(Value::as_object) else { return vec![] };
    let order = post.get("gallery_data").and_then(|g| g.get("items")).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for it in order.iter().take(20) {
        let Some(m) = s(it.get("media_id")).and_then(|id| meta.get(id)).and_then(Value::as_object) else { continue };
        if s(m.get("status")) != Some("valid") || !matches!(s(m.get("e")), Some("Image" | "AnimatedImage")) { continue; }
        let previews: Vec<&Value> = m.get("p").and_then(Value::as_array).into_iter().flatten().filter(|p| p.is_object()).collect();
        // A ~640 px rendition is plenty for a card (the sender re-encodes to 920 px at most).
        let pick = previews.iter().find(|p| int(p.get("x")).unwrap_or(0) >= 640).or(previews.last()).copied().or(m.get("s"));
        if let Some(url) = pick.and_then(|p| host_url(p.get("u").or(p.get("gif")), reddit_image_host_ok)) { out.push(url); }
        if out.len() >= 4 { break; }
    }
    out
}

/// The post object out of `/comments/<id>/.json` (a two-listing array).
fn post_of(j: &Value) -> Option<&Map<String, Value>> {
    let first = if j.is_array() { j.get(0)? } else { j };
    first.get("data")?.get("children")?.as_array()?.iter().find(|c| s(c.get("kind")) == Some("t3"))?.get("data")?.as_object()
}

pub fn parse_reddit_post_json(body: &str) -> Option<RedditFacts> {
    static IMG: OnceLock<Regex> = OnceLock::new();
    let j: Value = serde_json::from_str(body).ok()?;
    let p = post_of(&j)?;
    let mut images: Vec<String> = Vec::new();
    let mut video: Option<RedditVideo> = None;
    let rv = p.get("secure_media").and_then(|m| m.get("reddit_video")).filter(|v| v.is_object()).or_else(|| p.get("media").and_then(|m| m.get("reddit_video")).filter(|v| v.is_object()));
    if p.get("is_video") == Some(&Value::Bool(true)) {
        if let Some(rv) = rv {
            if let Some(url) = host_url(rv.get("fallback_url"), |h| h == "v.redd.it") {
                let d = int(rv.get("duration")).filter(|d| *d > 0);
                video = Some(RedditVideo { url, width: int(rv.get("width")).map(|n| n as u32), height: int(rv.get("height")).map(|n| n as u32), duration_s: d, has_audio: rv.get("has_audio") == Some(&Value::Bool(true)) });
            }
        }
    }
    if p.get("is_gallery") == Some(&Value::Bool(true)) { images.extend(gallery_images(p)); }
    if images.is_empty() {
        let preview = p.get("preview").and_then(|v| v.get("images")).and_then(|v| v.get(0)).filter(|v| v.is_object());
        let direct = host_url(p.get("url_overridden_by_dest").or(p.get("url")), |h| h == "i.redd.it");
        let src = preview.and_then(|v| v.get("source"));
        let res: Vec<&Value> = preview.and_then(|v| v.get("resolutions")).and_then(Value::as_array).into_iter().flatten().filter(|r| r.is_object()).collect();
        let mid = res.iter().find(|r| int(r.get("width")).unwrap_or(0) >= 640).copied().or(src);
        if let Some(d) = direct.filter(|d| video.is_none() && rx(&IMG, r"(?i)\.(jpe?g|png|webp|gif)$").is_match(url::Url::parse(d).map(|u| u.path().to_owned()).unwrap_or_default().as_str())) {
            images.push(d);
        } else if let Some(u) = mid.and_then(|m| host_url(m.get("url"), reddit_image_host_ok)) { images.push(u); }
    }
    let created = p.get("created_utc").and_then(Value::as_f64).filter(|c| c.is_finite() && *c > 1.1e9);
    let is_self = p.get("is_self") == Some(&Value::Bool(true));
    let link_url = (!is_self && video.is_none() && images.is_empty()).then(|| host_url(p.get("url_overridden_by_dest").or(p.get("url")), |_| true)).flatten();
    Some(RedditFacts {
        title: s(p.get("title")).map(|t| clean_text(t, 300)).filter(|t| !t.is_empty()),
        author: r_user(p.get("author")),
        sub: r_sub(p.get("subreddit")),
        selftext: s(p.get("selftext")).filter(|_| is_self).map(|t| clean_text(t, 700)).filter(|t| !t.is_empty()),
        score: int(p.get("score")), comments: int(p.get("num_comments")),
        nsfw: p.get("over_18") == Some(&Value::Bool(true)), spoiler: p.get("spoiler") == Some(&Value::Bool(true)),
        created_at: created.map(|c| iso_from_epoch(c.floor() as i64)),
        images, video, link_url,
    })
}

async fn reddit<N: Net>(c: &Ctx<'_, N>, url: &str) -> Option<SocialResult> {
    let r = reddit_ref_of(url)?;
    let canonical = reddit_canonical_url(&r).unwrap_or_else(|| url.to_owned());
    let api: HostOk = Some(&reddit_api_host_ok);
    let oembed_url = reddit_oembed_url(&canonical);
    let json_url = r.id.as_deref().map(reddit_json_url);
    let (o, j) = tokio::join!(json_doc(c, &oembed_url, api), async {
        match &json_url { Some(u) => json_doc(c, u, api).await, None => None }
    });
    let base = o.and_then(|b| parse_reddit_oembed(&b));
    let mut full = j.and_then(|b| parse_reddit_post_json(&b));
    if full.is_none() {
        // www.reddit.com refuses the post .json to many networks (403 "blocked by network security"); old.reddit.com answers it to the link-preview UA.
        if let Some(id) = &r.id { full = json_doc_ua(c, &reddit_old_json_url(id), api, PREVIEW_UA).await.and_then(|b| parse_reddit_post_json(&b)); }
    }
    // The full post's fields win; the oEmbed's fill what it lacks.
    let mut f = base.unwrap_or_default();
    if let Some(full) = &full {
        f.title = full.title.clone().or(f.title); f.author = full.author.clone().or(f.author); f.sub = full.sub.clone().or(f.sub);
        f.selftext = full.selftext.clone(); f.score = full.score; f.comments = full.comments; f.nsfw = full.nsfw; f.spoiler = full.spoiler; f.created_at = full.created_at.clone();
    }
    if f.title.is_none() && f.author.is_none() { return None; }
    let sub = f.sub.clone().or(r.sub.clone());
    let video = full.as_ref().and_then(|f| f.video.clone());
    let mut e = Map::new();
    put(&mut e, "url", url);
    put(&mut e, "kind", "post");
    put(&mut e, "site", "Reddit");
    put_opt(&mut e, "title", f.title.clone());
    put_opt(&mut e, "author", sub.map(|s| format!("r/{s}")));
    put_opt(&mut e, "author_handle", f.author.clone().map(|a| format!("u/{a}")));
    put_opt(&mut e, "description", f.selftext.clone());
    put_opt(&mut e, "published_at", f.created_at.clone());
    put_opt(&mut e, "score", f.score);
    put_opt(&mut e, "comments", f.comments);
    if f.nsfw { put(&mut e, "nsfw", true); }
    if f.spoiler { put(&mut e, "spoiler", true); }
    if let Some(v) = &video {
        let mut m = Map::new();
        put(&mut m, "url", v.url.clone());
        put(&mut m, "mime", "video/mp4");
        if let (Some(w), Some(h)) = (v.width, v.height) { put(&mut m, "width", w); put(&mut m, "height", h); }
        put_opt(&mut m, "duration_s", v.duration_s);
        // fallback_url is Reddit's video-only rendition, whatever has_audio says.
        put(&mut m, "no_audio", true);
        put(&mut e, "media", Value::Object(m));
    }
    let ok: HostOk = Some(&reddit_image_host_ok);
    let mut got = Vec::new();
    for u in full.as_ref().map(|f| f.images.clone()).unwrap_or_default().iter().take(4) { if let Some(x) = pic(c, Some(u), ok).await { got.push(x); } }
    // A video's preview picture is its poster, not a gallery picture.
    if video.is_some() { return Some(SocialResult { embed: e, image: got.into_iter().next(), ..Default::default() }); }
    Some(SocialResult { embed: e, images: got, ..Default::default() })
}

/// The provider adapter for `url`: `Some(Some(r))` a result, `Some(None)` a provider link with nothing usable (send no
/// embed), `None` not a phase-4 provider link.
pub async fn unfurl_social<N: Net>(c: &Ctx<'_, N>, url: &str) -> Option<Option<SocialResult>> {
    if twitch_ref_of(url).is_some() { return Some(twitch(c, url).await); }
    if x_status_ref_of(url).is_some() { return Some(x(c, url).await); }
    if tiktok_ref_of(url).is_some() { return Some(tiktok(c, url).await); }
    if reddit_ref_of(url).is_some() { return Some(reddit(c, url).await); }
    None
}
