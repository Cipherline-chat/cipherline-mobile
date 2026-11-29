//! Page snapshots for link previews (desktop `unfurl/{page-snapshot,snapshot-proxy,snapshot-verdict}.ts`, 2026-11-23).
//!
//! Owner: "I want all pages to have a preview": when a page publishes no preview picture, the SENDER's phone takes a picture of the page. This
//! module is everything about that which does not need a web view, in one implementation for both phones:
//!
//!   * [`request_decision`] / [`site_of`]: the per-request policy the web view applies to EVERY request the page makes (https / wss / data / blob /
//!     about only, no literal private address, no local name, port 443 only, a cap on requests);
//!   * [`SnapshotProxy`]: the page's only way out to the network. The web view is pointed at this loopback HTTP proxy, which accepts HTTPS tunnels
//!     (CONNECT) to port 443 only, resolves the host ITSELF, refuses unless EVERY address is public, and opens the tunnel to THAT vetted address,
//!     so a DNS rebind cannot slip a private address in between the check and the connection; a cap on the bytes and on the tunnels;
//!   * [`judge_page`]: a login page, a captcha / bot wall, an error page or a blank screen is NEVER used as a picture (the facts script
//!     [`PAGE_FACTS_SCRIPT`] is run in the page by the platform; the pixels are measured here);
//!   * [`finish_snapshot`]: the captured pixels → a fresh 1200x675 WebP (EXIF-free, <= 150 KB).
//!
//! The platform part (Android `WebView`, iOS `WKWebView`) owns the hidden web view and must set up the guards listed in `docs/handoff/embeds-send.md`.
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use regex::Regex;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use crate::fetch::{Resolver, SystemResolver};
use crate::guard::{is_public_ip, name_refused};
use crate::thumb::{reencode_rgba, Encoded, SNAPSHOT_MAX_EDGE};

pub const VIEWPORT: (u32, u32) = (1280, 720);
pub const OUTPUT: (u32, u32) = (1200, 675);
/// From load start to capture, whatever the page does.
pub const HARD_CAP: Duration = Duration::from_millis(4000);
/// After the page finished loading, for late layout / fonts / hero images.
pub const SETTLE: Duration = Duration::from_millis(700);
/// The whole job (capture + judging included) before the web view is killed.
pub const WATCHDOG: Duration = Duration::from_millis(7000);
pub const MAX_REQUESTS: usize = 300;
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_REDIRECTS: usize = 5;
/// Snapshots waiting behind the running one.
pub const MAX_QUEUED: usize = 6;

// ── The request policy ─────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision { Allow, Scheme, Private, Cap }

/// What the web view does with one request of the snapshot page (before the proxy's own checks).
pub fn request_decision(raw: &str, requests_so_far: usize) -> Decision {
    if requests_so_far >= MAX_REQUESTS { return Decision::Cap; }
    let Ok(u) = url::Url::parse(raw) else { return Decision::Scheme };
    match u.scheme() {
        "https" | "wss" => {
            let Some(host) = u.host() else { return Decision::Scheme };
            let private = match host {
                url::Host::Ipv4(v) => !is_public_ip(IpAddr::V4(v)),
                url::Host::Ipv6(v) => !is_public_ip(IpAddr::V6(v)),
                url::Host::Domain(d) => name_refused(d) || !d.contains('.'),
            };
            if private { return Decision::Private; }
            if u.port().is_some_and(|p| p != 443) { return Decision::Private; }
            Decision::Allow
        }
        "data" | "blob" | "about" => Decision::Allow,
        _ => Decision::Scheme,
    }
}

/// The registrable-ish site of a host (last two labels; three under a two-letter public suffix like co.uk).
pub fn site_of(raw: &str) -> String {
    let Some(host) = url::Url::parse(raw).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)) else { return String::new() };
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() <= 2 { return host; }
    let short = parts[parts.len() - 2].len() <= 3 && parts[parts.len() - 1].len() == 2; // co.uk, com.au, co.jp
    parts[parts.len() - if short { 3 } else { 2 }..].join(".")
}

// ── The verdict ────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict { Ok, Login, BotWall, Error, Blank }

impl Verdict {
    pub fn reason(self) -> &'static str { match self { Self::Ok => "ok", Self::Login => "login", Self::BotWall => "bot-wall", Self::Error => "error", Self::Blank => "blank" } }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageFacts {
    /// Where the web view ended up (after redirects).
    pub final_url: String,
    pub title: String,
    /// The first ~2000 characters of the page's visible text, whitespace collapsed.
    pub text: String,
    /// Length of all the visible text.
    pub text_length: u64,
    /// A visible `<input type=password>`.
    pub visible_password: bool,
    /// Visible iframes from captcha / challenge providers.
    pub captcha_frames: u64,
    /// Challenge markup in the document (Cloudflare, AWS WAF, DataDome, PerimeterX, Amazon).
    pub challenge_markers: bool,
    /// Visible pictures (img / svg / canvas / video / picture) of a real size.
    pub media: u64,
}

fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex { cell.get_or_init(|| Regex::new(pat).unwrap()) }

const LOGIN_HOSTS: [&str; 16] = ["accounts.google.com", "login.microsoftonline.com", "login.live.com", "login.microsoft.com", "appleid.apple.com", "idmsa.apple.com",
    "login.yahoo.com", "signin.aws.amazon.com", "auth.atlassian.com", "id.atlassian.com", "login.salesforce.com", "sso.godaddy.com",
    "accounts.spotify.com", "signin.ebay.com", "id.twitch.tv", "login.okta.com"];

/// A sign-in URL (a login host, or a login path on any host).
pub fn is_login_url(raw: &str) -> bool {
    static HOST: OnceLock<Regex> = OnceLock::new();
    static PATH: OnceLock<Regex> = OnceLock::new();
    let Ok(u) = url::Url::parse(raw) else { return false };
    let host = u.host_str().unwrap_or_default().to_ascii_lowercase();
    if LOGIN_HOSTS.contains(&host.as_str()) || rx(&HOST, r"(?i)^(?:login|signin|sign-in|sso|auth|accounts|idp|secure-login)\.").is_match(&host) { return true; }
    rx(&PATH, r"(?i)(?:^|/)(?:login|log-in|signin|sign-in|sign_in|logon|ServiceLogin|InteractiveLogin|session/new|users/sign_in|account/login|ap/signin|auth/login|oauth2?/authorize|saml2?|sso)(?:[/.?#]|$)").is_match(u.path())
}

/// The verdict for one loaded page. `facts` None (the page could not be read: a hung or crashed renderer) is never shown.
/// `http_status` 0 = unknown; `login_seen`: the page (or a redirect) tried to go to a sign-in host / path; `uniformity` = [`pixel_uniformity`].
pub fn judge_page(facts: Option<&PageFacts>, http_status: u32, login_seen: bool, uniformity: f64) -> Verdict {
    static BOT: OnceLock<Regex> = OnceLock::new();
    static LTITLE: OnceLock<Regex> = OnceLock::new();
    static LTEXT: OnceLock<Regex> = OnceLock::new();
    static ETITLE: OnceLock<Regex> = OnceLock::new();
    let Some(f) = facts else { return Verdict::Blank };
    if login_seen || is_login_url(&f.final_url) { return Verdict::Login; }
    let title = f.title.trim();
    let text = &f.text;
    let bot = rx(&BOT, r"(?i)just a moment\.\.\.|checking (?:your|if the site connection is secure|the site connection)|verify(?:ing)? (?:that )?you are (?:a )?human|are you a robot|unusual traffic from your (?:computer|network)|press (?:&|and) hold|complete the security check|enable javascript and cookies to continue|you have been blocked|you've been blocked|access to this page has been denied|request unsuccessful\. incapsula|pardon our interruption|attention required!? \| cloudflare|performing security verification|ray id: [0-9a-f]{10,}|why have i been blocked|solve the (?:captcha|puzzle)|(?:you(?:'|’)re|you are|i(?:'|’)m|i am) not a robot");
    if f.challenge_markers || f.captcha_frames > 0 || crate::html::challenge_title_re().is_match(title) || bot.is_match(title) || (f.text_length < 4000 && bot.is_match(text)) { return Verdict::BotWall; }
    if http_status >= 400 { return Verdict::Error; }
    if rx(&LTITLE, r"(?i)^(?:sign[ -]?in|log[ -]?in|login|sign[ -]?on|log on)\b|\b(?:sign[ -]?in|log[ -]?in) (?:to|with|[-–|:])\b|^(?:google|microsoft|apple) accounts?$|\bsign in - google accounts\b").is_match(title) { return Verdict::Login; }
    // A visible password box on a page that is mostly that box is a login page; a long article with a sign-in widget in its header is not.
    if f.visible_password && f.text_length < 2500 { return Verdict::Login; }
    if f.text_length < 1500 && rx(&LTEXT, r"(?i)\b(?:sign in to continue|log in to continue|you need (?:to sign in|permission)|request access|sign in to (?:view|access|open)|you must (?:be )?(?:log(?:ged)? in|sign(?:ed)? in))\b").is_match(text) { return Verdict::Login; }
    if f.text_length < 1500 && rx(&ETITLE, r"(?i)^(?:4\d\d|5\d\d)\b|\b(?:404|403|410|500|502|503|504)\b.*(?:error|not found|forbidden|unavailable)|\b(?:page|file|site) (?:not found|unavailable|does(?:n't| not) exist)\b|^not found$|^(?:error|forbidden|service unavailable|bad gateway|gateway time-?out|internal server error)\b|^problem loading page$|this site can(?:'|’)t be reached").is_match(title) { return Verdict::Error; }
    // Blank: nothing to read and nothing drawn, or one flat colour.
    if f.text_length < 25 && f.media == 0 { return Verdict::Blank; }
    if uniformity >= 0.995 || (uniformity >= 0.97 && f.text_length < 25) { return Verdict::Blank; }
    Verdict::Ok
}

/// Share of pixels in the most common colour (each channel quantised to 4 bits), sampled on a grid. `bitmap` is 32-bit pixels (BGRA or RGBA: the
/// channel order does not change the answer). 1 = one flat colour.
pub fn pixel_uniformity(bitmap: &[u8], width: usize, height: usize, step: usize) -> f64 {
    if width == 0 || height == 0 || bitmap.len() < width * height * 4 { return 1.0; }
    let mut counts: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let mut n = 0u32;
    let mut y = 0;
    while y < height {
        let mut x = 0;
        while x < width {
            let i = (y * width + x) * 4;
            let key = (((bitmap[i] >> 4) as u32) << 8) | (((bitmap[i + 1] >> 4) as u32) << 4) | ((bitmap[i + 2] >> 4) as u32);
            *counts.entry(key).or_default() += 1;
            n += 1;
            x += step;
        }
        y += step;
    }
    if n == 0 { return 1.0; }
    f64::from(counts.values().copied().max().unwrap_or(0)) / f64::from(n)
}

/// The facts script, run in the page by the platform (an ISOLATED world where the platform has one). Returns a [`PageFacts`]-shaped object;
/// [`clean_facts`] validates every field before judging.
pub const PAGE_FACTS_SCRIPT: &str = r#"(() => {
  const vis = (el) => { const r = el.getBoundingClientRect(); if (r.width < 2 || r.height < 2) return false; const s = getComputedStyle(el); return s.visibility !== 'hidden' && s.display !== 'none' && Number(s.opacity) > 0.05; };
  const body = document.body;
  const raw = body ? (body.innerText || '') : '';
  const text = raw.replace(/\s+/g, ' ').trim();
  const frames = [...document.querySelectorAll('iframe')].filter((f) => /recaptcha|hcaptcha|challenges\.cloudflare\.com|turnstile|captcha-delivery|arkoselabs|funcaptcha|geo\.captcha|perimeterx|px-cdn|awswaf/i.test(f.src || '') && vis(f)).length;
  const html = document.documentElement ? document.documentElement.outerHTML.slice(0, 300000) : '';
  const markers = /cf-chl-|_cf_chl_opt|challenge-platform|id="challenge-form"|AwsWafIntegration|captcha-delivery\.com|px-captcha|validateCaptcha|cf-turnstile|g-recaptcha|h-captcha/i.test(html);
  const pw = [...document.querySelectorAll('input[type=password]')].some(vis);
  const media = [...document.querySelectorAll('img, svg, canvas, video, picture')].filter((e) => { const r = e.getBoundingClientRect(); return r.width * r.height >= 2500 && r.top < innerHeight && r.bottom > 0 && vis(e); }).length;
  return { finalUrl: location.href, title: document.title || '', text: text.slice(0, 2000), textLength: text.length, visiblePassword: pw, captchaFrames: frames, challengeMarkers: markers, media };
})()"#;

/// A [`PageFacts`] from whatever the script returned (anything malformed: None). Strings are capped, numbers clamped, booleans strict.
pub fn clean_facts(v: &Value) -> Option<PageFacts> {
    let o = v.as_object()?;
    let st = |k: &str, max: usize| o.get(k).and_then(Value::as_str).map(|s| s.chars().take(max).collect::<String>()).unwrap_or_default();
    let num = |k: &str| o.get(k).and_then(Value::as_f64).filter(|x| x.is_finite() && *x >= 0.0).map_or(0, |x| x.min(1e9) as u64);
    o.get("finalUrl")?.as_str()?;
    Some(PageFacts {
        final_url: st("finalUrl", 4096), title: st("title", 500), text: st("text", 2000), text_length: num("textLength"),
        visible_password: o.get("visiblePassword") == Some(&Value::Bool(true)), captcha_frames: num("captchaFrames"),
        challenge_markers: o.get("challengeMarkers") == Some(&Value::Bool(true)), media: num("media"),
    })
}

/// The captured pixels (the web view's viewport, RGBA or BGRA 32-bit) → a fresh 1200x675 WebP, or why not. `bgra` swaps the channel order.
/// Judged FIRST: a login page, captcha / bot wall, error page or blank screen is never turned into a picture.
pub fn finish_snapshot(mut pixels: Vec<u8>, width: u32, height: u32, bgra: bool, facts: Option<&PageFacts>, http_status: u32, login_seen: bool) -> Result<Encoded, &'static str> {
    if width == 0 || height == 0 || pixels.len() as u64 != u64::from(width) * u64::from(height) * 4 { return Err("failed"); }
    let uniformity = pixel_uniformity(&pixels, width as usize, height as usize, 6);
    let verdict = judge_page(facts, http_status, login_seen, uniformity);
    if verdict != Verdict::Ok { return Err(verdict.reason()); }
    if bgra { for px in pixels.chunks_exact_mut(4) { px.swap(0, 2); } }
    for px in pixels.chunks_exact_mut(4) { px[3] = 255; }
    reencode_rgba(pixels, width, height, SNAPSHOT_MAX_EDGE).ok_or("encode")
}

// ── The proxy ──────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProxyStats { pub tunnels: u64, pub refused: u64, pub bytes: u64, pub over_cap: bool }

pub struct ProxyOptions {
    pub resolver: Arc<dyn Resolver>,
    /// Which resolved addresses may be connected to ([`is_public_ip`] in production).
    pub is_public: fn(IpAddr) -> bool,
    /// Ports a tunnel may go to (443 only in production).
    pub ports: Vec<u16>,
    /// All tunnels together, both directions.
    pub max_bytes: u64,
    /// Tunnels opened in all (the closest a connection-level proxy gets to desktop's request cap).
    pub max_tunnels: u64,
    pub connect_timeout: Duration,
}

impl ProxyOptions {
    pub fn production() -> Self {
        Self { resolver: Arc::new(SystemResolver), is_public: is_public_ip, ports: vec![443], max_bytes: MAX_BYTES, max_tunnels: MAX_REQUESTS as u64, connect_timeout: Duration::from_secs(4) }
    }
}

struct Shared { opts: ProxyOptions, tunnels: AtomicU64, refused: AtomicU64, bytes: AtomicU64, over_cap: AtomicBool, cut: watch::Sender<bool> }

pub struct SnapshotProxy { pub port: u16, shared: Arc<Shared>, accept: tokio::task::JoinHandle<()> }

/// `host:port` of a CONNECT line (IPv6 in brackets).
pub fn parse_connect_target(raw: &str) -> Option<(String, u16)> {
    static V6: OnceLock<Regex> = OnceLock::new();
    static V4: OnceLock<Regex> = OnceLock::new();
    if raw.is_empty() || raw.len() > 300 { return None; }
    let (h, p) = if let Some(m) = rx(&V6, r"^\[([0-9a-fA-F:.%]+)\]:(\d{1,5})$").captures(raw) { (m[1].to_owned(), m[2].to_owned()) }
        else { let m = rx(&V4, r"^([A-Za-z0-9.-]{1,253}):(\d{1,5})$").captures(raw)?; (m[1].to_owned(), m[2].to_owned()) };
    let port: u32 = p.parse().ok()?;
    (1..=65535).contains(&port).then(|| (h.to_ascii_lowercase(), port as u16))
}

impl Shared {
    fn count(&self, n: u64) {
        let total = self.bytes.fetch_add(n, Ordering::SeqCst) + n;
        if total > self.opts.max_bytes && !self.over_cap.swap(true, Ordering::SeqCst) { let _ = self.cut.send(true); }
    }
    fn cut_now(&self) -> bool { *self.cut.borrow() }

    /// Resolve + vet: EVERY address must be public. The result is what the tunnel is opened to.
    async fn vet(&self, host: &str, port: u16) -> Option<Vec<SocketAddr>> {
        let addrs: Vec<IpAddr> = match host.parse::<IpAddr>() {
            Ok(ip) => vec![ip],
            Err(_) => {
                if name_refused(host) || !host.contains('.') { return None; }
                self.opts.resolver.resolve(host, port).await.ok()?
            }
        };
        (!addrs.is_empty() && addrs.iter().all(|a| (self.opts.is_public)(*a))).then(|| addrs.into_iter().map(|a| SocketAddr::new(a, port)).collect())
    }
}

async fn serve_one(sh: Arc<Shared>, mut client: TcpStream) {
    let refuse = |sh: &Shared| sh.refused.fetch_add(1, Ordering::SeqCst);
    // The request head (<= 8 KB).
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 2048];
    let end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break p; }
        if buf.len() > 8192 { refuse(&sh); let _ = client.write_all(b"HTTP/1.1 431 Too Large\r\nConnection: close\r\n\r\n").await; return; }
        match tokio::time::timeout(Duration::from_secs(5), client.read(&mut tmp)).await { Ok(Ok(n)) if n > 0 => buf.extend_from_slice(&tmp[..n]), _ => return }
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let rest = buf[end + 4..].to_vec();
    let first = head.lines().next().unwrap_or("");
    let mut parts = first.split(' ');
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let forbid = |sh: &Shared| { refuse(sh); };
    // Plain-http requests (absolute URI to the proxy), websocket upgrades and anything that is not CONNECT are never forwarded.
    if !method.eq_ignore_ascii_case("CONNECT") { forbid(&sh); let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n").await; return; }
    let deny = async |client: &mut TcpStream, sh: &Shared| { forbid(sh); let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n").await; };
    let Some((host, port)) = parse_connect_target(target) else { deny(&mut client, &sh).await; return };
    if sh.cut_now() || !sh.opts.ports.contains(&port) || sh.tunnels.load(Ordering::SeqCst) >= sh.opts.max_tunnels { deny(&mut client, &sh).await; return; }
    let Some(addrs) = sh.vet(&host, port).await else { deny(&mut client, &sh).await; return };
    let upstream = match tokio::time::timeout(sh.opts.connect_timeout, TcpStream::connect(&addrs[..])).await { Ok(Ok(s)) => s, _ => { deny(&mut client, &sh).await; return } };
    if sh.cut_now() { return; }
    sh.tunnels.fetch_add(1, Ordering::SeqCst);
    if client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.is_err() { return; }
    let (mut cr, mut cw) = client.into_split();
    let (mut ur, mut uw) = upstream.into_split();
    if !rest.is_empty() { sh.count(rest.len() as u64); if uw.write_all(&rest).await.is_err() { return; } }
    let (s1, s2) = (sh.clone(), sh.clone());
    let mut cut1 = sh.cut.subscribe();
    let mut cut2 = sh.cut.subscribe();
    let up = async move {
        let mut b = vec![0u8; 16 * 1024];
        loop {
            tokio::select! { _ = cut1.changed() => break, n = cr.read(&mut b) => match n { Ok(n) if n > 0 => { s1.count(n as u64); if uw.write_all(&b[..n]).await.is_err() { break; } } _ => break } }
        }
        let _ = uw.shutdown().await;
    };
    let down = async move {
        let mut b = vec![0u8; 16 * 1024];
        loop {
            tokio::select! { _ = cut2.changed() => break, n = ur.read(&mut b) => match n { Ok(n) if n > 0 => { s2.count(n as u64); if cw.write_all(&b[..n]).await.is_err() { break; } } _ => break } }
        }
        let _ = cw.shutdown().await;
    };
    let _ = tokio::join!(up, down);
}

/// Start the proxy on 127.0.0.1 and an OS-chosen port. It lives for one snapshot (a few seconds) and is closed with all its sockets afterwards.
pub async fn start_proxy(opts: ProxyOptions) -> std::io::Result<SnapshotProxy> {
    let l = TcpListener::bind("127.0.0.1:0").await?;
    let port = l.local_addr()?.port();
    let (cut, _) = watch::channel(false);
    let shared = Arc::new(Shared { opts, tunnels: 0.into(), refused: 0.into(), bytes: 0.into(), over_cap: false.into(), cut });
    let sh = shared.clone();
    let accept = tokio::spawn(async move {
        let mut cut = sh.cut.subscribe();
        loop {
            tokio::select! {
                _ = cut.changed() => break,
                r = l.accept() => match r { Ok((s, _)) => { let sh = sh.clone(); tokio::spawn(serve_one(sh, s)); } Err(_) => break },
            }
        }
    });
    Ok(SnapshotProxy { port, shared, accept })
}

impl SnapshotProxy {
    pub fn stats(&self) -> ProxyStats {
        let s = &self.shared;
        ProxyStats { tunnels: s.tunnels.load(Ordering::SeqCst), refused: s.refused.load(Ordering::SeqCst), bytes: s.bytes.load(Ordering::SeqCst), over_cap: s.over_cap.load(Ordering::SeqCst) }
    }
    /// Cut every tunnel, stop accepting, free the port.
    pub async fn close(self) {
        let _ = self.shared.cut.send(true);
        let _ = tokio::time::timeout(Duration::from_millis(500), self.accept).await;
    }
}

/// Which hosts a snapshot may have sent requests to (for dev logs / tests only).
pub fn distinct_hosts(urls: &[&str]) -> HashSet<String> { urls.iter().filter_map(|u| url::Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_owned))).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn page(over: impl FnOnce(&mut PageFacts)) -> PageFacts {
        let mut f = PageFacts { final_url: "https://news.example/story".into(), title: "A real story".into(), text: "Lorem ipsum ".repeat(300), text_length: 3600, media: 4, ..Default::default() };
        over(&mut f);
        f
    }
    fn judge(f: Option<&PageFacts>) -> Verdict { judge_page(f, 200, false, 0.4) }

    #[test]
    fn sign_in_urls() {
        for u in ["https://accounts.google.com/ServiceLogin?continue=https://docs.google.com/document/d/x/edit", "https://accounts.google.com/v3/signin/identifier?dsh=1",
            "https://login.microsoftonline.com/common/oauth2/authorize", "https://www.example.com/login", "https://www.example.com/users/sign_in", "https://example.com/account/login?next=/",
            "https://www.amazon.com/ap/signin?openid=1", "https://login.example.org/", "https://sso.corp.example/"] { assert!(is_login_url(u), "{u}"); }
        for u in ["https://docs.google.com/document/d/1MPjVwL-oB8RT476yEPP47JEVqk6iVty5WpylrqsGESg/edit", "https://www.bbc.com/news", "https://id.wikipedia.org/wiki/Kucing",
            "https://blog.example/how-to-fix-login-issues", "https://example.com/", "not a url"] { assert!(!is_login_url(u), "{u}"); }
    }

    #[test]
    fn every_wall_kind_is_refused_and_real_pages_are_shown() {
        assert_eq!(judge(Some(&page(|_| {}))), Verdict::Ok);
        // login
        assert_eq!(judge_page(Some(&page(|_| {})), 200, true, 0.4), Verdict::Login);
        assert_eq!(judge(Some(&page(|f| f.final_url = "https://accounts.google.com/v3/signin/identifier".into()))), Verdict::Login);
        assert_eq!(judge(Some(&page(|f| f.title = "Sign in - Google Accounts".into()))), Verdict::Login);
        assert_eq!(judge(Some(&page(|f| f.title = "Log in to Example".into()))), Verdict::Login);
        assert_eq!(judge(Some(&page(|f| { f.title = "Example".into(); f.visible_password = true; f.text_length = 400; f.text = "Email Password Forgot?".into(); }))), Verdict::Login);
        assert_eq!(judge(Some(&page(|f| { f.title = "Example Docs".into(); f.text_length = 300; f.text = "You need permission. Request access, or switch to an account with access.".into(); }))), Verdict::Login);
        // bot walls and captchas
        assert_eq!(judge(Some(&page(|f| { f.title = "Just a moment...".into(); f.text_length = 120; f.text = "Verifying you are human. This may take a few seconds.".into(); }))), Verdict::BotWall);
        assert_eq!(judge(Some(&page(|f| { f.title = "stackoverflow.com".into(); f.text_length = 200; f.text = "Performing security verification. This website uses a security service to protect against malicious bots.".into(); }))), Verdict::BotWall);
        assert_eq!(judge(Some(&page(|f| f.challenge_markers = true))), Verdict::BotWall);
        assert_eq!(judge(Some(&page(|f| f.captcha_frames = 1))), Verdict::BotWall);
        assert_eq!(judge(Some(&page(|f| { f.title = "Amazon.com".into(); f.text_length = 300; f.text = "Click the button below to continue shopping. Sorry, we just need to make sure you're not a robot.".into(); }))), Verdict::BotWall);
        assert_eq!(judge(Some(&page(|f| f.title = "Robot Check".into()))), Verdict::BotWall);
        assert_eq!(judge(Some(&page(|f| { f.title = "Access to this page has been denied".into(); f.text_length = 200; f.text = "Press & Hold to confirm you are a human (and not a bot).".into(); }))), Verdict::BotWall);
        // errors
        assert_eq!(judge_page(Some(&page(|_| {})), 404, false, 0.4), Verdict::Error);
        assert_eq!(judge_page(Some(&page(|_| {})), 503, false, 0.4), Verdict::Error);
        assert_eq!(judge(Some(&page(|f| { f.title = "404 Not Found".into(); f.text_length = 60; f.text = "Not Found. The requested URL was not found on this server.".into(); }))), Verdict::Error);
        assert_eq!(judge(Some(&page(|f| { f.title = "Page not found | Example".into(); f.text_length = 300; f.text = "Sorry".into(); }))), Verdict::Error);
        // blank
        assert_eq!(judge(Some(&page(|f| { f.text_length = 0; f.text.clear(); f.media = 0; }))), Verdict::Blank);
        assert_eq!(judge_page(Some(&page(|_| {})), 200, false, 0.999), Verdict::Blank);
        assert_eq!(judge_page(Some(&page(|f| { f.text_length = 10; f.text = "Loading…".into(); f.media = 1; })), 200, false, 0.98), Verdict::Blank);
        assert_eq!(judge(None), Verdict::Blank, "a page that could not be read is never shown");
    }

    #[test]
    fn positive_controls_real_pages_that_look_a_little_like_walls_are_still_shown() {
        assert_eq!(judge(Some(&page(|f| { f.visible_password = true; f.text_length = 9000; }))), Verdict::Ok, "a long article with a header sign-in box");
        assert_eq!(judge(Some(&page(|f| { f.title = "How to fix a 500 Internal Server Error in Nginx".into(); f.text_length = 8000; }))), Verdict::Ok, "an article ABOUT errors");
        assert_eq!(judge_page(Some(&page(|f| { f.title = "Example Domain".into(); f.text_length = 160; f.text = "Example Domain This domain is for use in documentation examples without needing permission.".into(); f.media = 0; })), 200, false, 0.96), Verdict::Ok);
        assert_eq!(judge_page(Some(&page(|f| { f.text_length = 12; f.text = "Photos".into(); f.media = 6; })), 200, false, 0.6), Verdict::Ok, "a gallery that drew");
    }

    #[test]
    fn uniformity_and_clean_facts() {
        let solid = |w: usize, h: usize, px: [u8; 4]| { let mut b = Vec::new(); for _ in 0..w * h { b.extend_from_slice(&px); } b };
        assert_eq!(pixel_uniformity(&solid(120, 60, [255, 255, 255, 255]), 120, 60, 6), 1.0);
        let mut b = solid(120, 60, [255, 255, 255, 255]);
        for y in 0..60 { for x in 60..120 { let i = (y * 120 + x) * 4; b[i..i + 4].copy_from_slice(&[10, 20, 30, 255]); } }
        let u = pixel_uniformity(&b, 120, 60, 6);
        assert!(u > 0.4 && u < 0.6, "{u}");
        assert_eq!(pixel_uniformity(&[0u8; 10], 120, 60, 6), 1.0, "a too-short buffer counts as flat");
        let f = clean_facts(&serde_json::json!({ "finalUrl": "https://a.example/", "title": "x".repeat(900), "text": "y", "textLength": 5, "visiblePassword": "yes", "captchaFrames": -3, "challengeMarkers": 1, "media": 1e30 })).unwrap();
        assert_eq!((f.title.len(), f.text_length, f.visible_password, f.captcha_frames, f.challenge_markers, f.media), (500, 5, false, 0, false, 1_000_000_000));
        assert!(clean_facts(&Value::Null).is_none() && clean_facts(&serde_json::json!({ "title": "no url" })).is_none());
    }

    #[test]
    fn the_request_policy_allows_https_and_refuses_everything_else() {
        let d = |u: &str| request_decision(u, 0);
        for ok in ["https://cdn.example.com/a.js", "wss://live.example.com/socket", "data:image/png;base64,AAAA", "blob:https://a.example/uuid", "about:blank", "https://cdn.example.com:443/x"] { assert_eq!(d(ok), Decision::Allow, "{ok}"); }
        for bad in ["http://example.com/", "ftp://example.com/", "file:///etc/passwd", "javascript:alert(1)", "ws://example.com/", "content://x", "intent://x", ""] { assert_eq!(d(bad), Decision::Scheme, "{bad}"); }
        for bad in ["https://127.0.0.1/", "https://10.0.0.5/x", "https://192.168.1.1/", "https://169.254.169.254/latest/meta-data/", "https://[::1]/", "https://[fd00::1]/", "https://[::ffff:10.0.0.1]/",
            "https://localhost/", "https://printer.local/", "https://intranet/", "https://a.internal/", "https://example.com:8443/", "wss://example.com:80/"] { assert_eq!(d(bad), Decision::Private, "{bad}"); }
        assert_eq!(request_decision("https://cdn.example.com/a.js", MAX_REQUESTS), Decision::Cap);
        assert_eq!(request_decision("https://cdn.example.com/a.js", MAX_REQUESTS - 1), Decision::Allow);
    }

    #[test]
    fn site_of_keeps_the_registrable_part() {
        for (u, s) in [("https://www.bbc.co.uk/news", "bbc.co.uk"), ("https://news.example.com/a", "example.com"), ("https://example.com/", "example.com"), ("https://a.b.c.d.example.org/", "example.org"), ("nope", "")] {
            assert_eq!(site_of(u), s, "{u}");
        }
    }

    // ── the proxy, over real sockets ───────────────────────────────────────────────────────────────────────────────

    struct Dns(Mutex<HashMap<&'static str, Vec<IpAddr>>>);
    impl Resolver for Dns {
        fn resolve<'a>(&'a self, host: &'a str, _: u16) -> crate::fetch::Boxed<'a, std::io::Result<Vec<IpAddr>>> {
            let r = self.0.lock().unwrap().get(host).cloned().ok_or_else(|| std::io::Error::other("nxdomain"));
            Box::pin(async move { r })
        }
    }
    fn lo(ip: IpAddr) -> bool { ip == "127.0.0.1".parse::<IpAddr>().unwrap() || is_public_ip(ip) }

    async fn echo_server() -> (u16, tokio::task::JoinHandle<()>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        (port, tokio::spawn(async move { while let Ok((mut s, _)) = l.accept().await { tokio::spawn(async move { let mut b = [0u8; 4096]; while let Ok(n) = s.read(&mut b).await { if n == 0 || s.write_all(&b[..n]).await.is_err() { break; } } }); } }))
    }

    async fn connect(proxy: u16, target: &str) -> (String, TcpStream) {
        let mut s = TcpStream::connect(("127.0.0.1", proxy)).await.unwrap();
        s.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        let mut b = [0u8; 512];
        loop {
            match tokio::time::timeout(Duration::from_secs(3), s.read(&mut b)).await { Ok(Ok(n)) if n > 0 => buf.extend_from_slice(&b[..n]), _ => break }
            if buf.windows(4).any(|w| w == b"\r\n\r\n") { break; }
        }
        (String::from_utf8_lossy(&buf).lines().next().unwrap_or("(closed)").to_owned(), s)
    }

    fn opts(ports: Vec<u16>, dns: Vec<(&'static str, &str)>, max_bytes: u64) -> ProxyOptions {
        ProxyOptions {
            resolver: Arc::new(Dns(Mutex::new(dns.into_iter().map(|(h, a)| (h, vec![a.parse().unwrap()])).collect()))), is_public: lo, ports, max_bytes, max_tunnels: 300, connect_timeout: Duration::from_secs(2),
        }
    }

    #[tokio::test]
    async fn the_proxy_carries_an_approved_tunnel_and_refuses_every_private_target_with_the_real_guard() {
        let (port, _srv) = echo_server().await;
        let p = start_proxy(opts(vec![port], vec![("public.test", "127.0.0.1")], 1_000_000)).await.unwrap();
        // POSITIVE CONTROL: the same upstream IS reachable through a resolver that allows it, so the refusals below are the guard's doing.
        let (status, mut s) = connect(p.port, &format!("public.test:{port}")).await;
        assert_eq!(status, "HTTP/1.1 200 Connection Established");
        s.write_all(b"hello").await.unwrap();
        let mut got = [0u8; 5];
        s.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"hello");
        drop(s);
        // The real production policy refuses loopback, private, link-local, CGNAT, ULA and local names, even on an allowed port.
        let strict = start_proxy(ProxyOptions { ports: vec![port], ..ProxyOptions::production() }).await.unwrap();
        for t in [format!("127.0.0.1:{port}"), format!("localhost:{port}"), format!("192.168.1.10:{port}"), format!("10.0.0.5:{port}"), format!("169.254.169.254:{port}"),
            format!("100.64.0.1:{port}"), format!("[::1]:{port}"), format!("printer.local:{port}"), format!("[::ffff:127.0.0.1]:{port}"), format!("intranet:{port}")] {
            let (status, _) = connect(strict.port, &t).await;
            assert_eq!(status, "HTTP/1.1 403 Forbidden", "{t}");
        }
        assert_eq!((strict.stats().tunnels, strict.stats().refused), (0, 10));
        // A name that resolves to a private address (a DNS rebind, or a mixed answer) is refused too.
        let rebind = start_proxy(opts(vec![port], vec![("rebind.test", "10.0.0.5"), ("lo.test", "127.0.0.2")], 1_000_000)).await.unwrap();
        for t in ["rebind.test", "lo.test", "nxdomain.test"] { assert_eq!(connect(rebind.port, &format!("{t}:{port}")).await.0, "HTTP/1.1 403 Forbidden", "{t}"); }
        assert_eq!(p.stats().tunnels, 1);
        p.close().await; strict.close().await; rebind.close().await;
    }

    #[tokio::test]
    async fn only_port_443_plain_http_and_malformed_targets_are_refused() {
        let p = start_proxy(ProxyOptions { resolver: Arc::new(Dns(Mutex::new([("public.test", vec!["127.0.0.1".parse().unwrap()])].into_iter().collect()))), is_public: lo, ..ProxyOptions::production() }).await.unwrap();
        for t in ["public.test:22", "public.test:80", "public.test:8443", "public.test", "exa mple.com:443", "public.test:99999", ""] {
            assert_eq!(connect(p.port, t).await.0, "HTTP/1.1 403 Forbidden", "{t:?}");
        }
        // A plain-http request to the proxy (absolute URI) and a websocket upgrade are never forwarded.
        for req in ["GET http://public.test/ HTTP/1.1\r\nHost: public.test\r\n\r\n", "GET /ws HTTP/1.1\r\nHost: public.test\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n", "POST http://public.test/ HTTP/1.1\r\nContent-Length: 0\r\n\r\n"] {
            let mut s = TcpStream::connect(("127.0.0.1", p.port)).await.unwrap();
            s.write_all(req.as_bytes()).await.unwrap();
            let mut b = [0u8; 64];
            let n = tokio::time::timeout(Duration::from_secs(2), s.read(&mut b)).await.unwrap().unwrap();
            assert!(String::from_utf8_lossy(&b[..n]).starts_with("HTTP/1.1 403"), "{req}");
        }
        assert_eq!(p.stats().tunnels, 0);
        p.close().await;
    }

    #[tokio::test]
    async fn the_byte_cap_cuts_every_tunnel_and_refuses_new_ones_and_close_ends_open_ones() {
        let (port, _srv) = echo_server().await;
        let p = start_proxy(opts(vec![port], vec![("public.test", "127.0.0.1")], 64)).await.unwrap();
        let (_, mut s) = connect(p.port, &format!("public.test:{port}")).await;
        s.write_all(&[b'x'; 200]).await.unwrap();
        let mut sink = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(3), s.read_to_end(&mut sink)).await.expect("the tunnel is cut at the cap");
        assert!(p.stats().over_cap);
        // New tunnels are refused past the cap: the listener is gone (connection refused) or answers 403.
        match TcpStream::connect(("127.0.0.1", p.port)).await {
            Err(_) => {}
            Ok(mut c) => { c.write_all(format!("CONNECT public.test:{port} HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap(); let mut b = [0u8; 64]; let n = c.read(&mut b).await.unwrap_or(0); assert!(n == 0 || String::from_utf8_lossy(&b[..n]).starts_with("HTTP/1.1 403")); }
        }
        p.close().await;
        let p2 = start_proxy(opts(vec![port], vec![("public.test", "127.0.0.1")], 1_000_000)).await.unwrap();
        let (_, mut s2) = connect(p2.port, &format!("public.test:{port}")).await;
        let closing = tokio::spawn(async move { let mut v = Vec::new(); let _ = s2.read_to_end(&mut v).await; });
        p2.close().await;
        tokio::time::timeout(Duration::from_secs(3), closing).await.expect("close() ends open tunnels").unwrap();
        // The tunnel cap: past it, new tunnels are refused.
        let p3 = start_proxy(ProxyOptions { max_tunnels: 2, ..opts(vec![port], vec![("public.test", "127.0.0.1")], 1_000_000) }).await.unwrap();
        let mut held = Vec::new();
        for _ in 0..2 { held.push(connect(p3.port, &format!("public.test:{port}")).await); }
        assert_eq!(connect(p3.port, &format!("public.test:{port}")).await.0, "HTTP/1.1 403 Forbidden");
        p3.close().await;
    }

    #[test]
    fn connect_targets() {
        assert_eq!(parse_connect_target("example.com:443"), Some(("example.com".into(), 443)));
        assert_eq!(parse_connect_target("[2001:db8::1]:443"), Some(("2001:db8::1".into(), 443)));
        for bad in ["example.com", "exa mple.com:443", "example.com:99999", "example.com:0", ""] { assert_eq!(parse_connect_target(bad), None, "{bad:?}"); }
    }

    #[test]
    fn a_wall_is_never_turned_into_a_picture_and_a_real_page_becomes_a_1200_wide_webp() {
        // 1280x720 of a gradient (not flat).
        let (w, h) = (1280u32, 720u32);
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h { for x in 0..w { px.extend_from_slice(&[(x / 6) as u8, (y / 3) as u8, ((x ^ y) / 5) as u8, 255]); } }
        let good = page(|_| {});
        let e = finish_snapshot(px.clone(), w, h, false, Some(&good), 200, false).unwrap();
        assert_eq!((e.width, e.height, e.mime), (1200, 675, "image/webp"));
        assert!(e.bytes.len() <= crate::thumb::THUMB_MAX_BYTES);
        let bgra = finish_snapshot(px.clone(), w, h, true, Some(&good), 200, false).unwrap();
        assert_ne!(bgra.bytes, e.bytes, "channel order is honoured");
        // Each wall, with the SAME pixels: refused with its reason, no picture at all.
        assert_eq!(finish_snapshot(px.clone(), w, h, false, Some(&page(|f| { f.visible_password = true; f.text_length = 100; })), 200, false).unwrap_err(), "login");
        assert_eq!(finish_snapshot(px.clone(), w, h, false, Some(&page(|f| f.captcha_frames = 1)), 200, false).unwrap_err(), "bot-wall");
        assert_eq!(finish_snapshot(px.clone(), w, h, false, Some(&good), 404, false).unwrap_err(), "error");
        assert_eq!(finish_snapshot(px.clone(), w, h, false, Some(&good), 200, true).unwrap_err(), "login");
        assert_eq!(finish_snapshot(px.clone(), w, h, false, None, 200, false).unwrap_err(), "blank");
        assert_eq!(finish_snapshot(vec![255u8; (w * h * 4) as usize], w, h, false, Some(&good), 200, false).unwrap_err(), "blank", "one flat colour");
        // Malformed pixel buffers fail closed.
        assert_eq!(finish_snapshot(vec![0u8; 10], w, h, false, Some(&good), 200, false).unwrap_err(), "failed");
        assert_eq!(finish_snapshot(vec![], 0, 0, false, Some(&good), 200, false).unwrap_err(), "failed");
    }
}
