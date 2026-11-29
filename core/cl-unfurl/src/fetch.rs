//! Guarded outbound HTTPS for link previews (desktop `media-embed/pinned-fetch.ts` + `unfurl.ts` limits).
//!
//! Every request a preview makes leaves from here, so the rules live in one place:
//!   - https only, bounded URL length, no userinfo;
//!   - the host is resolved and EVERY address checked ([`crate::guard`]); the connection is then PINNED to the checked
//!     addresses (the HTTP client is told to use exactly those), so a DNS rebind between check and connect cannot swap in a
//!     private one;
//!   - the same check on every redirect hop, with a bounded number of hops (redirects are followed here, never by the client);
//!   - no cookies, no referrer, no auth headers, `Accept-Encoding: identity`, one stock desktop-Chrome user agent;
//!   - a deadline and a byte cap on everything (a server that dribbles bytes is cut off at the deadline).
//!
//! The policy (type check, byte caps, deadline) is written once over the [`Net`] trait, so it is tested with scripted
//! transports; [`PinnedNet`] is the real implementation and has its own socket-level tests.
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The one user agent previews send: a stock desktop Chrome, nothing app-identifying. Some hosts return no OpenGraph
/// tags to a non-browser UA.
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
/// The UA a sender's PAGE read tries first (desktop `EMBED_PREVIEW_UA`): the short link-preview UA Signal Desktop sends. Big sites serve their
/// OpenGraph head to link-preview crawlers but a JavaScript bot challenge to an unknown "browser" without JavaScript. Names nothing about
/// Cipherline. `unfurl` falls back to [`UA`] when this one gets nothing.
pub const PREVIEW_UA: &str = "WhatsApp/2";
pub const MAX_URL_LEN: usize = 2048;
/// A page read for its preview: up to `</head>`, at most this much (desktop `headMaxBytes`).
pub const HEAD_MAX: usize = 1024 * 1024;
/// A site icon (an .ico with a 256 px bitmap is ~270 KB).
pub const ICON_MAX: usize = 1024 * 1024;

/// The fetch limits (desktop `UNFURL_LIMITS`).
pub const TIMEOUT: Duration = Duration::from_millis(4000);
pub const MAX_REDIRECTS: usize = 5;
pub const HTML_MAX: usize = 512 * 1024;
pub const OEMBED_MAX: usize = 64 * 1024;
pub const IMAGE_MAX: usize = 5 * 1024 * 1024;

pub const IMAGE_TYPES: [&str; 5] = ["image/jpeg", "image/png", "image/webp", "image/gif", "image/avif"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// Not an acceptable URL (not https, userinfo, too long, unparsable).
    Invalid,
    /// The guard refused the host or an address it resolved to.
    Refused,
    /// A host outside the caller's allow-list (a provider's own hosts).
    HostNotAllowed,
    Timeout,
    TooManyRedirects,
    BadRedirect,
    TooLarge,
    /// Wrong or missing Content-Type.
    Type,
    /// An image / video (or a binary) where a page was expected (desktop `UnexpectedContentTypeError` with a media type): the link IS media.
    MediaType,
    Http(u16),
    /// The name does not exist / has no address (NXDOMAIN, "no address associated"): an answer, not worth asking again. A resolver that merely failed
    /// (a temporary failure, no network) is [`FetchError::Io`].
    Dns,
    Io,
}

impl FetchError {
    /// Would the same request probably work if it were made again in a moment (desktop `isTransientFetchError`)? A timeout, a reset / any other I/O failure,
    /// and 408 / 425 / 429 / 500 / 502 / 503 / 504. NOT transient (an answer): a 4xx wall (403), a 404, a name that does not exist, the guard's refusal, a host
    /// outside the allow-list, a wrong content type, too many redirects, a body over its cap.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Timeout | Self::Io | Self::Http(408 | 425 | 429 | 500 | 502 | 503 | 504))
    }
}

/// The resolver's failure as a [`FetchError`]: [`FetchError::Dns`] only when the message says the name is unknown / has no address, else [`FetchError::Io`]
/// (a temporary failure or no network is worth another try).
pub fn dns_error(e: &std::io::Error) -> FetchError {
    let m = e.to_string().to_ascii_lowercase();
    if ["not known", "nodename nor servname", "no address associated", "nxdomain", "no such host", "name not resolved", "no data"].iter().any(|k| m.contains(k)) { FetchError::Dns } else { FetchError::Io }
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for FetchError {}

pub type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A per-hop host policy (a provider's own page hosts).
pub type HostOk<'a> = Option<&'a (dyn Fn(&str) -> bool + Send + Sync)>;

/// A test of a whole URL (not a host).
pub type UrlTest<'a> = Option<&'a (dyn Fn(&str) -> bool + Send + Sync)>;

pub struct OpenOpts<'a> {
    pub accept: &'a str,
    pub max_redirects: usize,
    /// Time allowed until the response headers arrive (all hops together).
    pub headers_timeout: Duration,
    pub host_allowed: HostOk<'a>,
    /// [`UA`] or [`PREVIEW_UA`]; never anything app-identifying.
    pub user_agent: &'a str,
    /// `Range: bytes=0-N` (a media probe reads only the first bytes; a server may ignore it).
    pub range_to: Option<u64>,
    /// Stop BEFORE following a redirect to a URL this accepts: answer with that URL as `final_url` (and the redirect's own response, not read) without
    /// requesting it. A TikTok short link only needs to know where it leads, not what the page there says (desktop `stopBefore`, 2026-11-28).
    pub stop_before: UrlTest<'a>,
}

pub struct Opened<B> {
    pub status: u16,
    /// Lower-case media type, no parameters.
    pub content_type: String,
    pub content_length: Option<u64>,
    /// The whole file's length from `Content-Range: bytes a-b/TOTAL` (a 206 answer).
    pub range_total: Option<u64>,
    pub final_url: String,
    pub body: B,
}

pub trait Body: Send {
    fn next(&mut self) -> impl Future<Output = Result<Option<Vec<u8>>, FetchError>> + Send;
}

/// A transport: GET a URL, following (and judging) redirects itself.
pub trait Net: Send + Sync {
    type Body: Body;
    fn open(&self, url: &str, o: &OpenOpts<'_>) -> impl Future<Output = Result<Opened<Self::Body>, FetchError>> + Send;
}

/// Throws unless `raw` is a bounded https URL without credentials. Returns the parsed URL.
pub fn shape(raw: &str, allow_http: bool) -> Result<url::Url, FetchError> {
    if raw.is_empty() || raw.len() > MAX_URL_LEN { return Err(FetchError::Invalid); }
    let u = url::Url::parse(raw).map_err(|_| FetchError::Invalid)?;
    let scheme_ok = u.scheme() == "https" || (allow_http && u.scheme() == "http");
    if !scheme_ok || !u.username().is_empty() || u.password().is_some() || u.host_str().is_none() || u.as_str().len() > MAX_URL_LEN {
        return Err(FetchError::Invalid);
    }
    Ok(u)
}

// ── policy over any transport ──────────────────────────────────────────────────────────────────────────────────────

pub struct TextOpts<'a> {
    pub accept: &'a str,
    /// Allowed media types (lower-case, no parameters).
    pub allowed_types: &'a [&'a str],
    pub max_bytes: usize,
    /// Whole-request deadline (headers AND body).
    pub timeout: Duration,
    pub max_redirects: usize,
    /// When true a body over `max_bytes` is cut there; otherwise it is an error.
    pub truncate: bool,
    pub host_allowed: HostOk<'a>,
    pub user_agent: &'a str,
    /// An HTML page read for its metadata: stop as soon as `</head>` (or `stop_at`) has arrived, accept a response without a Content-Type when
    /// its first bytes are HTML (amazon.com sends none to the preview UA), and when the deadline hits mid-body return what has arrived.
    pub html_head: bool,
    pub stop_at: Option<&'a regex::Regex>,
}

impl<'a> TextOpts<'a> {
    /// The usual options (browser UA, no head mode); override fields with struct update syntax.
    pub fn new(accept: &'a str, allowed_types: &'a [&'a str], max_bytes: usize) -> Self {
        Self { accept, allowed_types, max_bytes, timeout: TIMEOUT, max_redirects: MAX_REDIRECTS, truncate: false, host_allowed: None, user_agent: UA, html_head: false, stop_at: None }
    }
}

pub struct TextResult { pub text: String, pub final_url: String, pub truncated: bool, pub status: u16 }

/// The first bytes of a response look like an HTML document.
pub fn looks_like_html(first: &str) -> bool {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let head: String = first.chars().take(2048).collect();
    R.get_or_init(|| regex::Regex::new(r"(?is)^\s*(?:<!--.*?-->\s*)*<(?:!doctype\s+html|html[\s>]|head[\s>])").unwrap()).is_match(&head)
}

fn remaining(started: Instant, total: Duration) -> Result<Duration, FetchError> {
    total.checked_sub(started.elapsed()).filter(|d| !d.is_zero()).ok_or(FetchError::Timeout)
}

/// A small text document (an HTML page head, an oEmbed JSON) under the rules above.
pub async fn fetch_text<N: Net>(net: &N, url: &str, o: &TextOpts<'_>) -> Result<TextResult, FetchError> {
    static HEAD_END: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let head_end = HEAD_END.get_or_init(|| regex::Regex::new(r"(?i)</head\s*>").unwrap());
    let started = Instant::now();
    let deadline = tokio::time::Instant::now() + remaining(started, o.timeout)?;
    let opened = tokio::time::timeout_at(deadline, net.open(url, &OpenOpts { accept: o.accept, max_redirects: o.max_redirects, headers_timeout: o.timeout, host_allowed: o.host_allowed, user_agent: o.user_agent, range_to: None, stop_before: None })).await.map_err(|_| FetchError::Timeout)??;
    let mut opened = opened;
    if !(200..300).contains(&opened.status) { return Err(FetchError::Http(opened.status)); }
    let untyped = o.html_head && opened.content_type.is_empty();
    if !o.allowed_types.contains(&opened.content_type.as_str()) && !untyped {
        let t = opened.content_type.as_str();
        // An image / video (or a binary) where a page was expected: the caller reads the link as media (desktop readPage `media: true`).
        if o.html_head && (t.starts_with("image/") || t.starts_with("video/") || t == "application/octet-stream" || t.starts_with("binary/")) { return Err(FetchError::MediaType); }
        return Err(FetchError::Type);
    }
    if !o.truncate && !o.html_head && opened.content_length.is_some_and(|n| n > o.max_bytes as u64) { return Err(FetchError::TooLarge); }
    let mut buf: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut scan_from = 0usize;
    loop {
        let next = match tokio::time::timeout_at(deadline, opened.body.next()).await {
            Ok(r) => r?,
            // A page head still arriving at the deadline: what is here may already hold the metadata.
            Err(_) if o.html_head && !buf.is_empty() => { truncated = true; break; }
            Err(_) => return Err(FetchError::Timeout),
        };
        let Some(chunk) = next else { break };
        let room = o.max_bytes - buf.len();
        if chunk.len() > room {
            if !o.truncate && !o.html_head { return Err(FetchError::TooLarge); }
            buf.extend_from_slice(&chunk[..room]);
            truncated = true;
            break; // dropping the body closes the connection
        }
        buf.extend_from_slice(&chunk);
        if o.html_head {
            let tail = String::from_utf8_lossy(&buf[scan_from.saturating_sub(256)..]).into_owned();
            scan_from = buf.len();
            if o.stop_at.unwrap_or(head_end).is_match(&tail) { truncated = true; break; }
        }
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    if untyped && !looks_like_html(&text) { return Err(FetchError::Type); }
    Ok(TextResult { text, final_url: opened.final_url, truncated, status: opened.status })
}

/// A preview image: only `image/{jpeg,png,webp,gif,avif}`, at most [`IMAGE_MAX`], refused outright when larger.
pub async fn fetch_image<N: Net>(net: &N, url: &str, host_allowed: HostOk<'_>) -> Result<(Vec<u8>, String), FetchError> { fetch_image_ua(net, url, host_allowed, UA).await }

/// [`fetch_image`] with an explicit user agent.
pub async fn fetch_image_ua<N: Net>(net: &N, url: &str, host_allowed: HostOk<'_>, ua: &str) -> Result<(Vec<u8>, String), FetchError> {
    let started = Instant::now();
    let work = async {
        let mut opened = net.open(url, &OpenOpts {
            accept: "image/avif,image/webp,image/png,image/jpeg,image/gif;q=0.9,*/*;q=0.1",
            max_redirects: MAX_REDIRECTS, headers_timeout: TIMEOUT, host_allowed, user_agent: ua, range_to: None, stop_before: None,
        }).await?;
        if !(200..300).contains(&opened.status) { return Err(FetchError::Http(opened.status)); }
        if !IMAGE_TYPES.contains(&opened.content_type.as_str()) { return Err(FetchError::Type); }
        if opened.content_length.is_some_and(|n| n > IMAGE_MAX as u64) { return Err(FetchError::TooLarge); }
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = opened.body.next().await? {
            if buf.len() + chunk.len() > IMAGE_MAX { return Err(FetchError::TooLarge); }
            buf.extend_from_slice(&chunk);
        }
        Ok((buf, opened.content_type))
    };
    match tokio::time::timeout(remaining(started, TIMEOUT)?, work).await {
        Ok(r) => r,
        Err(_) => Err(FetchError::Timeout),
    }
}

/// The real format of icon bytes (servers label .ico every which way, so the bytes decide). Never SVG / HTML.
pub fn sniff_icon_mime(b: &[u8]) -> Option<&'static str> {
    if b.len() >= 8 && b[..4] == [0x89, 0x50, 0x4e, 0x47] { return Some("image/png"); }
    if b.len() >= 3 && b[..3] == [0xff, 0xd8, 0xff] { return Some("image/jpeg"); }
    if b.len() >= 6 && &b[..4] == b"GIF8" { return Some("image/gif"); }
    if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" { return Some("image/webp"); }
    // ICO: reserved 0, type 1, 1..64 pictures.
    let count = if b.len() >= 6 { b[4] as usize | ((b[5] as usize) << 8) } else { 0 };
    if b.len() >= 22 && b[0] == 0 && b[1] == 0 && b[2] == 1 && b[3] == 0 && (1..=64).contains(&count) { return Some("image/x-icon"); }
    None
}

const ICON_TYPES: [&str; 11] = ["", "image/x-icon", "image/vnd.microsoft.icon", "image/ico", "image/icon", "image/png", "image/jpeg", "image/gif", "image/webp",
    "application/octet-stream", "binary/octet-stream"];

/// One site icon: <= 1 MB, its bytes sniffed (PNG / JPEG / GIF / WebP / ICO; SVG and HTML refused), within `timeout`.
pub async fn fetch_icon<N: Net>(net: &N, url: &str, ua: &str, timeout: Duration) -> Result<(Vec<u8>, String), FetchError> {
    let started = Instant::now();
    let work = async {
        let mut opened = net.open(url, &OpenOpts {
            accept: "image/avif,image/webp,image/png,image/x-icon,image/*;q=0.9,*/*;q=0.1", max_redirects: MAX_REDIRECTS, headers_timeout: timeout, host_allowed: None, user_agent: ua, range_to: None, stop_before: None,
        }).await?;
        if !(200..300).contains(&opened.status) { return Err(FetchError::Http(opened.status)); }
        if !ICON_TYPES.contains(&opened.content_type.as_str()) { return Err(FetchError::Type); }
        if opened.content_length.is_some_and(|n| n > ICON_MAX as u64) { return Err(FetchError::TooLarge); }
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = opened.body.next().await? {
            if buf.len() + chunk.len() > ICON_MAX { return Err(FetchError::TooLarge); }
            buf.extend_from_slice(&chunk);
        }
        let mime = sniff_icon_mime(&buf).ok_or(FetchError::Type)?;
        Ok((buf, mime.to_owned()))
    };
    match tokio::time::timeout(remaining(started, timeout)?, work).await { Ok(r) => r, Err(_) => Err(FetchError::Timeout) }
}

// ── the real transport ─────────────────────────────────────────────────────────────────────────────────────────────

/// Resolves a host to addresses (injectable so tests can script DNS answers).
pub trait Resolver: Send + Sync {
    fn resolve<'a>(&'a self, host: &'a str, port: u16) -> Boxed<'a, std::io::Result<Vec<IpAddr>>>;
}

/// The system resolver.
pub struct SystemResolver;
impl Resolver for SystemResolver {
    fn resolve<'a>(&'a self, host: &'a str, port: u16) -> Boxed<'a, std::io::Result<Vec<IpAddr>>> {
        Box::pin(async move { Ok(tokio::net::lookup_host((host, port)).await?.map(|a| a.ip()).collect()) })
    }
}

pub struct PinnedNet {
    resolver: Arc<dyn Resolver>,
    /// Which resolved addresses may be connected to ([`crate::guard::is_public_ip`] in production).
    is_public: fn(IpAddr) -> bool,
    /// Plain `http` allowed (tests with a local socket only).
    allow_http: bool,
    tls: Arc<rustls::ClientConfig>,
}

impl PinnedNet {
    /// The production transport: https only, public addresses only, the system resolver.
    pub fn new() -> Result<Self, String> { Self::build(Arc::new(SystemResolver), crate::guard::is_public_ip, false) }

    /// A transport with its own resolver and address policy. `allow_http` only for tests against a local socket.
    pub fn build(resolver: Arc<dyn Resolver>, is_public: fn(IpAddr) -> bool, allow_http: bool) -> Result<Self, String> {
        let cfg = cl_net::tls::client_config(None, &["h2", "http/1.1"]).map_err(|e| e.to_string())?;
        Ok(Self { resolver, is_public, allow_http, tls: cfg })
    }

    /// Resolve `u`'s host and vet EVERY address; the result is what the connection is pinned to.
    async fn vet(&self, u: &url::Url) -> Result<Vec<SocketAddr>, FetchError> {
        let port = u.port_or_known_default().unwrap_or(443);
        let addrs: Vec<IpAddr> = match u.host() {
            Some(url::Host::Ipv4(v)) => vec![IpAddr::V4(v)],
            Some(url::Host::Ipv6(v)) => vec![IpAddr::V6(v)],
            Some(url::Host::Domain(d)) => {
                if crate::guard::name_refused(d) { return Err(FetchError::Refused); }
                self.resolver.resolve(d, port).await.map_err(|e| dns_error(&e))?
            }
            None => return Err(FetchError::Invalid),
        };
        if addrs.is_empty() || !addrs.iter().all(|a| (self.is_public)(*a)) { return Err(FetchError::Refused); }
        Ok(addrs.into_iter().map(|a| SocketAddr::new(a, port)).collect())
    }
}

pub struct PinnedBody(cl_net::reqwest::Response);

impl Body for PinnedBody {
    async fn next(&mut self) -> Result<Option<Vec<u8>>, FetchError> {
        self.0.chunk().await.map(|c| c.map(|b| b.to_vec())).map_err(|_| FetchError::Io)
    }
}

impl Net for PinnedNet {
    type Body = PinnedBody;

    async fn open(&self, raw: &str, o: &OpenOpts<'_>) -> Result<Opened<PinnedBody>, FetchError> {
        let started = Instant::now();
        let mut url = shape(raw, self.allow_http)?;
        for hop in 0.. {
            let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
            if let Some(ok) = o.host_allowed { if !ok(&host) { return Err(FetchError::HostNotAllowed); } }
            let budget = remaining(started, o.headers_timeout)?;
            let addrs = tokio::time::timeout(budget, self.vet(&url)).await.map_err(|_| FetchError::Timeout)??;
            // One client per hop: pinned to the vetted addresses, never following redirects itself, no cookie jar, no referrer.
            let mut b = cl_net::reqwest::Client::builder()
                .tls_backend_preconfigured((*self.tls).clone())
                .redirect(cl_net::reqwest::redirect::Policy::none())
                .referer(false)
                .no_proxy()
                .pool_max_idle_per_host(0);
            if let Some(url::Host::Domain(d)) = url.host() { b = b.resolve_to_addrs(d, &addrs); }
            let client = b.build().map_err(|_| FetchError::Io)?;
            let budget = remaining(started, o.headers_timeout)?;
            let req = client.get(url.clone())
                .header("User-Agent", o.user_agent)
                .header("Accept", o.accept)
                .header("Accept-Encoding", "identity");
            let req = match o.range_to { Some(n) => req.header("Range", format!("bytes=0-{n}")), None => req };
            let resp = match tokio::time::timeout(budget, req.send()).await {
                Err(_) => return Err(FetchError::Timeout),
                Ok(Err(_)) => return Err(FetchError::Io),
                Ok(Ok(r)) => r,
            };
            let status = resp.status().as_u16();
            if (300..400).contains(&status) {
                if let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) {
                    if hop >= o.max_redirects { return Err(FetchError::TooManyRedirects); }
                    let next = url.join(loc).map_err(|_| FetchError::BadRedirect)?;
                    url = shape(next.as_str(), self.allow_http).map_err(|_| FetchError::BadRedirect)?;
                    // The caller only wants to know where this leads: hand back the redirect (unread; dropping it closes the connection).
                    if o.stop_before.is_some_and(|f| f(url.as_str())) {
                        return Ok(Opened { status, content_type: String::new(), content_length: None, range_total: None, final_url: url.to_string(), body: PinnedBody(resp) });
                    }
                    continue;
                }
            }
            let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default()
                .split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
            let content_length = resp.content_length();
            let range_total = resp.headers().get("content-range").and_then(|v| v.to_str().ok()).and_then(range_total_of);
            return Ok(Opened { status, content_type, content_length, range_total, final_url: url.to_string(), body: PinnedBody(resp) });
        }
        unreachable!()
    }
}

/// `Content-Range: bytes 0-1023/45678` -> 45678 (desktop `/\/(\d{1,15})\s*$/`).
pub fn range_total_of(v: &str) -> Option<u64> {
    let t = v.trim_end();
    let (_, n) = t.rsplit_once('/')?;
    ((1..=15).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())).then(|| n.parse().ok()).flatten()
}
