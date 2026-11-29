//! The REST client. Mirrors the mobile app's `core/api/http.ts` rules:
//! - every request carries `X-Cipherline-Version` / `-Platform` and, when the build has a
//!   secret, `X-Cipherline-Attest`;
//! - a 401 triggers ONE token refresh (single-flight across concurrent requests) and one retry;
//! - a 429 with `Retry-After` ≤ 10 s is waited out once;
//! - a refresh REJECTED by the server (not a network failure) ends the session.
use std::sync::{Arc, RwLock};
use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use futures_util::StreamExt;
use serde::Serialize;
use tokio::sync::Mutex;

use crate::dto::*;

/// battery-3: a content-free tap on every API request (method + the path as called), so the app can count what it does in the background
/// (cl-sync `bg_activity`). Set once per process; the tap sees no body, no header and no response.
pub type RequestTap = Box<dyn Fn(&str, &str) + Send + Sync>;
static REQUEST_TAP: std::sync::OnceLock<RequestTap> = std::sync::OnceLock::new();
/// Install the tap (the first caller wins; false = one was already installed).
pub fn set_request_tap(tap: RequestTap) -> bool { REQUEST_TAP.set(tap).is_ok() }
fn tap_request(method: &str, path: &str) { if let Some(t) = REQUEST_TAP.get() { t(method, path); } }

/// offline-banner: whether an API request REACHED the server (`true`: any real reply below 500) or could not (`false`: no connection,
/// timeout). Content-free like the request tap. The connection judge uses it: a phone whose socket cannot connect but whose REST calls
/// work is not offline.
pub type ReachTap = Box<dyn Fn(bool) + Send + Sync>;
static REACH_TAP: std::sync::OnceLock<ReachTap> = std::sync::OnceLock::new();
/// Install the tap (the first caller wins; false = one was already installed).
pub fn set_reach_tap(tap: ReachTap) -> bool { REACH_TAP.set(tap).is_ok() }
fn tap_reach(reached: bool) { if let Some(t) = REACH_TAP.get() { t(reached); } }

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_429_WAIT: Duration = Duration::from_secs(10);
/// Hard limits on what one response may buffer, per endpoint class (a hostile or buggy server controls every length it sends).
/// JSON API replies.
pub const MAX_JSON_BODY: usize = 8 * 1024 * 1024;
/// Raw-byte API replies (own-device slots, covers).
pub const MAX_OCTET_BODY: usize = 64 * 1024 * 1024;
/// The history-transfer vault (base64 of at most 100 MB, plus the JSON envelope).
pub const MAX_VAULT_BODY: usize = 140 * 1024 * 1024;
/// A presigned attachment download when the caller does not know the size (the product cap is 2 GiB of ciphertext).
pub const MAX_BLOB_BODY: usize = 2 * 1024 * 1024 * 1024 + 64 * 1024 * 1024;
/// Never pre-allocate more than this from a length the server declared.
const PREALLOC_CAP: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ApiConfig {
    /// e.g. `https://api.cipherline.chat/v1` or `http://127.0.0.1:3005/v1`.
    pub base_url: String,
    /// e.g. `wss://api.cipherline.chat/v1/ws`.
    pub ws_url: String,
    pub app_version: String,
    pub platform: String,
    /// Empty / `None` = no attestation header (dev builds).
    pub attest_secret: Option<String>,
    /// Extra trusted roots, PEM (the dev stack's local CA).
    pub extra_roots_pem: Option<String>,
    /// DEV: `host` → `ip:port` resolution overrides (presigned media URLs name
    /// `media.cipherline.chat`, which on the dev stack is the dev box's Caddy).
    pub resolve_overrides: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenPair {
    pub access: String,
    pub refresh: String,
}

/// Where refreshed tokens go (the store), and who hears that the session ended.
pub trait TokenSink: Send + Sync {
    fn on_refreshed(&self, tokens: &TokenPair);
    fn on_session_ended(&self, reason: &str);
    /// ios-nse: the pair as PERSISTED, possibly by another process on the same database (the app and its Notification Service
    /// Extension). The refresh token is single-use and the server answers a reused one by revoking EVERY session of the user, so a
    /// process must never refresh with a token another process already rotated. `None` = this sink cannot say (refresh as before);
    /// `Some(None)` = no session is stored any more: do NOT refresh (signed out elsewhere).
    fn stored(&self) -> Option<Option<TokenPair>> { None }
    /// ios-nse: a cross-process refresh lease (a row in the shared database, never a file lock). `true` = this process may refresh now.
    fn try_lease(&self) -> bool { true }
    /// Gives the lease back (after the refreshed pair is persisted, or the refresh failed).
    fn release_lease(&self) {}
}

/// How long a refresh waits for another process's refresh lease before giving up for now (the request then fails as offline).
const LEASE_WAIT: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("{message} (HTTP {status})")]
    Api { status: u16, message: String, code: Option<String>, retry_after: Option<u64> },
    #[error("offline: {0}")]
    Offline(String),
    #[error("timed out")]
    Timeout,
    #[error("unexpected response: {0}")]
    Decode(String),
    #[error("not signed in")]
    NotSignedIn,
    #[error("configuration: {0}")]
    Config(String),
}

/// The `Decode` message a capped download/reply uses when the body outgrows its limit.
pub const TOO_LARGE_MSG: &str = "download is larger than allowed";

impl NetError {
    /// The reply was refused because it was (or grew) longer than the caller's byte cap.
    pub fn is_too_large(&self) -> bool {
        matches!(self, Self::Decode(m) if m == TOO_LARGE_MSG)
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Api { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// A transient failure worth retrying later (network, timeout, 5xx, 429).
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Offline(_) | Self::Timeout => true,
            Self::Api { status, .. } => *status >= 500 || *status == 429 || *status == 408,
            _ => false,
        }
    }
}

enum Body<'a> {
    None,
    Json(&'a serde_json::Value),
    Octets(&'a [u8]),
}

/// Re-registers this device so the current session is bound to it (server v14 `device_session_required`). `true` = it worked.
pub type RebindFn = Arc<dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>> + Send + Sync>;

/// A refusal that means "this session is not that device's session" (server v14 under `DEVICE_APPROVAL_REQUIRED=enforce`): re-register, retry once.
pub fn is_device_session_error(e: &NetError) -> bool {
    matches!(e, NetError::Api { status: 403, code, message, .. }
        if code.as_deref() == Some("device_session_required") || message.contains("not an active, approved device"))
}

pub struct Api {
    http: reqwest::Client,
    rebind: RwLock<Option<RebindFn>>,
    rebind_gate: Mutex<Option<std::time::Instant>>,
    in_rebind: std::sync::atomic::AtomicBool,
    pub(crate) cfg: ApiConfig,
    tokens: RwLock<Option<TokenPair>>,
    device_id: RwLock<Option<String>>,
    refresh_gate: Mutex<()>,
    sink: RwLock<Option<Arc<dyn TokenSink>>>,
    /// item 7: the server's latest `X-Attentive-Elsewhere` answer (sent on a phone's `GET /messages/pull`): `+ms` = "another device of the user is
    /// attentive" seen at that time, `-ms` = "none" seen then, 0 = never answered (an older server). See [`Api::attentive_elsewhere_since`].
    attentive_elsewhere: std::sync::atomic::AtomicI64,
    /// Itself, so a refresh can run in its own task: once `POST /auth/refresh` is sent it must finish and persist the rotated pair even if
    /// the request that triggered it is dropped (a wake pass cut off by its budget). A rotated pair that is never stored makes the next
    /// refresh a REUSE, which the server answers by signing the user out everywhere.
    me: std::sync::Weak<Api>,
    /// Refreshes in flight (ios-nse: the extension waits for them before it closes the database).
    refreshing: std::sync::atomic::AtomicU32,
}

impl Api {
    pub fn new(cfg: ApiConfig) -> Result<Arc<Self>, NetError> {
        check_endpoint_policy(&cfg)?;
        let tls = crate::tls::client_config(cfg.extra_roots_pem.as_deref(), &["h2", "http/1.1"])?;
        let mut builder = reqwest::Client::builder()
            .tls_backend_preconfigured((*tls).clone())
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(60));
        for (host, addr) in &cfg.resolve_overrides {
            let sock: std::net::SocketAddr = addr.parse().map_err(|_| NetError::Config(format!("bad resolve override {addr}")))?;
            builder = builder.resolve(host, sock);
        }
        let http = builder.build().map_err(|e| NetError::Config(e.to_string()))?;
        Ok(Arc::new_cyclic(|me| Self {
            me: me.clone(),
            refreshing: std::sync::atomic::AtomicU32::new(0),
            http,
            cfg,
            tokens: RwLock::new(None),
            device_id: RwLock::new(None),
            rebind: RwLock::new(None),
            rebind_gate: Mutex::new(None),
            in_rebind: std::sync::atomic::AtomicBool::new(false),
            refresh_gate: Mutex::new(()),
            sink: RwLock::new(None),
            attentive_elsewhere: std::sync::atomic::AtomicI64::new(0),
        }))
    }

    pub fn config(&self) -> &ApiConfig {
        &self.cfg
    }

    pub fn set_tokens(&self, tokens: Option<TokenPair>) {
        *self.tokens.write().unwrap() = tokens;
    }

    pub fn tokens(&self) -> Option<TokenPair> {
        self.tokens.read().unwrap().clone()
    }

    pub fn set_device_id(&self, id: Option<String>) {
        *self.device_id.write().unwrap() = id;
    }

    /// Install (or clear) the device-session re-registration. Set only while proximity sign-in is on; without it nothing changes.
    pub fn set_device_rebind(&self, f: Option<RebindFn>) {
        *self.rebind.write().unwrap() = f;
    }

    /// After a `device_session_required`: run the re-registration once (single flight; at most one attempt per 20 s while it keeps failing) and say
    /// whether the caller should retry its request once. Never re-enters from inside the re-registration itself.
    async fn rebind_session(&self) -> bool {
        use std::sync::atomic::Ordering;
        let Some(f) = self.rebind.read().unwrap().clone() else { return false };
        if self.in_rebind.load(Ordering::Acquire) { return false }
        let mut gate = self.rebind_gate.lock().await;
        if gate.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) { return false }
        self.in_rebind.store(true, Ordering::Release);
        let ok = f().await;
        self.in_rebind.store(false, Ordering::Release);
        *gate = if ok { None } else { Some(std::time::Instant::now()) };
        ok
    }

    pub fn set_token_sink(&self, sink: Arc<dyn TokenSink>) {
        *self.sink.write().unwrap() = Some(sink);
    }

    pub(crate) fn attest_token(&self) -> Option<String> {
        let secret = self.cfg.attest_secret.as_deref().filter(|s| !s.is_empty())?;
        cl_crypto::attestation::attestation_token(secret, now_ms())
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.cfg.base_url.trim_end_matches('/'), path.trim_start_matches('/'))
    }

    async fn send_once(&self, method: &Method, path: &str, body: Option<&serde_json::Value>, auth: bool, access: Option<&str>, extra: &[(&str, &str)]) -> Result<reqwest::Response, NetError> {
        self.send_once_with(method, path, body.map_or(Body::None, Body::Json), DEFAULT_TIMEOUT, auth, access, extra).await
    }

    async fn send_once_with(&self, method: &Method, path: &str, body: Body<'_>, timeout: Duration, auth: bool, access: Option<&str>, extra: &[(&str, &str)]) -> Result<reqwest::Response, NetError> {
        tap_request(method.as_str(), path);
        let mut req = self
            .http
            .request(method.clone(), self.url(path))
            .timeout(timeout)
            .header("Accept", "application/json")
            .header("X-Cipherline-Version", &self.cfg.app_version)
            .header("X-Cipherline-Platform", &self.cfg.platform);
        for (k, v) in extra {
            req = req.header(*k, *v);
        }
        if let Some(t) = self.attest_token() {
            req = req.header("X-Cipherline-Attest", t);
        }
        if auth {
            if let Some(a) = access {
                req = req.bearer_auth(a);
            }
        }
        // The version check is readable logged out and is not a device action: it never names the per-device id (security-3 L-22).
        if !is_anonymous_probe(path) {
            if let Some(d) = self.device_id.read().unwrap().as_deref() {
                req = req.header("X-Device-Id", d);
            }
        }
        match body {
            Body::None => {}
            Body::Json(b) => req = req.json(b),
            Body::Octets(b) => req = req.header("Content-Type", "application/octet-stream").body(b.to_vec()),
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => { tap_reach(false); return Err(if e.is_timeout() { NetError::Timeout } else { NetError::Offline(e.to_string()) }); }
        };
        // A gateway error (502-504) is the edge answering for a dead origin: not proof that Cipherline is reachable.
        if resp.status().as_u16() < 500 { tap_reach(true); }
        self.note_attentive(&resp);
        Ok(resp)
    }

    fn note_attentive(&self, resp: &reqwest::Response) {
        let Some(v) = resp.headers().get("x-attentive-elsewhere").and_then(|v| v.to_str().ok()) else { return };
        let now = now_ms().max(1);
        match v.trim() {
            "1" => self.attentive_elsewhere.store(now, std::sync::atomic::Ordering::SeqCst),
            "0" => self.attentive_elsewhere.store(-now, std::sync::atomic::Ordering::SeqCst),
            _ => {}
        }
    }

    /// The time (ms) the server last said "another device of this user is attentive NOW", when that is its latest answer; `None` when its latest
    /// answer was "no", or it never answered (an older server, or the request failed): the phone then notifies as before (fail open).
    pub fn attentive_elsewhere_since(&self) -> Option<i64> {
        let v = self.attentive_elsewhere.load(std::sync::atomic::Ordering::SeqCst);
        (v > 0).then_some(v)
    }

    /// TEST SUPPORT: forget the answer (a new wake pass starts without one).
    pub fn clear_attentive_elsewhere(&self) { self.attentive_elsewhere.store(0, std::sync::atomic::Ordering::SeqCst); }

    /// One request with the 401-refresh and 429 rules. `auth = false` sends no bearer token
    /// and never refreshes.
    pub async fn request<T: DeserializeOwned>(&self, method: Method, path: &str, body: Option<&(impl Serialize + ?Sized)>, auth: bool) -> Result<T, NetError> {
        self.request_with_headers(method, path, body, auth, &[]).await
    }

    /// [`Api::request`] plus extra request headers (message franking's `x-franking-commitment`).
    pub async fn request_with_headers<T: DeserializeOwned>(&self, method: Method, path: &str, body: Option<&(impl Serialize + ?Sized)>, auth: bool, extra: &[(&str, &str)]) -> Result<T, NetError> {
        self.request_inner(method, path, body, auth, extra, true).await
    }

    /// [`Api::request`] that does NOT wait out a 429 itself: the caller owns the back-off (the attachment download queue, which must not sit on a
    /// concurrency slot while it waits, and which honours `Retry-After` beyond the 10 s this client's single in-line retry allows).
    pub async fn request_no_429_wait<T: DeserializeOwned>(&self, method: Method, path: &str, body: Option<&(impl Serialize + ?Sized)>, auth: bool) -> Result<T, NetError> {
        self.request_inner(method, path, body, auth, &[], false).await
    }

    async fn request_inner<T: DeserializeOwned>(&self, method: Method, path: &str, body: Option<&(impl Serialize + ?Sized)>, auth: bool, extra: &[(&str, &str)], wait_429: bool) -> Result<T, NetError> {
        let r = self.request_inner_raw(method.clone(), path, body, auth, extra, wait_429).await;
        match r {
            Err(e) if auth && is_device_session_error(&e) && self.rebind_session().await => self.request_inner_raw(method, path, body, auth, extra, wait_429).await,
            r => r,
        }
    }

    async fn request_inner_raw<T: DeserializeOwned>(&self, method: Method, path: &str, body: Option<&(impl Serialize + ?Sized)>, auth: bool, extra: &[(&str, &str)], wait_429: bool) -> Result<T, NetError> {
        let body = body.map(|b| serde_json::to_value(b).map_err(|e| NetError::Decode(e.to_string()))).transpose()?;
        let access = if auth { self.tokens().map(|t| t.access) } else { None };
        if auth && access.is_none() {
            return Err(NetError::NotSignedIn);
        }
        let mut resp = self.send_once(&method, path, body.as_ref(), auth, access.as_deref(), extra).await?;
        if auth && resp.status() == StatusCode::UNAUTHORIZED {
            if let Some(fresh) = self.refresh_after_401(access.as_deref().unwrap_or("")).await? {
                resp = self.send_once(&method, path, body.as_ref(), auth, Some(&fresh), extra).await?;
            }
        }
        if wait_429 && resp.status() == StatusCode::TOO_MANY_REQUESTS {
            let wait = retry_after(&resp).unwrap_or(1);
            if Duration::from_secs(wait) <= MAX_429_WAIT {
                tokio::time::sleep(Duration::from_secs(wait.max(1))).await;
                let access = if auth { self.tokens().map(|t| t.access) } else { None };
                resp = self.send_once(&method, path, body.as_ref(), auth, access.as_deref(), extra).await?;
            }
        }
        decode(resp).await
    }

    /// One authenticated request with NO 401-refresh and NO 429 wait. For a route whose own 401 means "that proof was wrong" (the
    /// passkey step-up: `register/options`, `DELETE :id`): the refresh-and-retry of [`Api::request`] would send the proof twice and
    /// spend two of the server's five attempts per 15 minutes on one wrong code. The caller decides what a 401 means
    /// (see [`Api::session_still_valid`]).
    pub async fn request_once<T: DeserializeOwned>(&self, method: Method, path: &str, body: Option<&(impl Serialize + ?Sized)>) -> Result<T, NetError> {
        let r = self.request_once_raw(method.clone(), path, body).await;
        match r {
            // A device-session refusal happened before the proof was looked at, so retrying it once does not spend an attempt.
            Err(e) if is_device_session_error(&e) && self.rebind_session().await => self.request_once_raw(method, path, body).await,
            r => r,
        }
    }

    async fn request_once_raw<T: DeserializeOwned>(&self, method: Method, path: &str, body: Option<&(impl Serialize + ?Sized)>) -> Result<T, NetError> {
        let body = body.map(|b| serde_json::to_value(b).map_err(|e| NetError::Decode(e.to_string()))).transpose()?;
        let access = self.tokens().map(|t| t.access).ok_or(NetError::NotSignedIn)?;
        let resp = self.send_once(&method, path, body.as_ref(), true, Some(&access), &[]).await?;
        decode(resp).await
    }

    /// After a bare 401 from [`Api::request_once`]: is the session itself still good? One cheap authenticated read through the normal
    /// path (which refreshes an expired access token). `true` = the 401 was the route's own refusal; `false` = the tokens were rotated
    /// or the session is gone, so the caller may retry once.
    pub async fn session_still_valid(&self, stale_access: &str) -> bool {
        let _ = self.request::<serde_json::Value>(Method::GET, "/auth/me", None::<&()>, true).await;
        self.tokens().is_some_and(|t| t.access == stale_access)
    }

    /// Like [`Api::request`] for the two history-transfer calls that move up to ~100 MB: a
    /// raw `application/octet-stream` body (`octets`) and/or a long timeout. Same 401-refresh
    /// and 429 rules.
    pub async fn request_large<T: DeserializeOwned>(&self, method: Method, path: &str, octets: Option<&[u8]>, timeout: Duration) -> Result<T, NetError> {
        let body = || octets.map_or(Body::None, Body::Octets);
        let access = self.tokens().map(|t| t.access).ok_or(NetError::NotSignedIn)?;
        let mut resp = self.send_once_with(&method, path, body(), timeout, true, Some(&access), &[]).await?;
        if resp.status() == StatusCode::UNAUTHORIZED {
            if let Some(fresh) = self.refresh_after_401(&access).await? {
                resp = self.send_once_with(&method, path, body(), timeout, true, Some(&fresh), &[]).await?;
            }
        }
        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            let wait = retry_after(&resp).unwrap_or(1);
            if Duration::from_secs(wait) <= MAX_429_WAIT {
                tokio::time::sleep(Duration::from_secs(wait.max(1))).await;
                let access = self.tokens().map(|t| t.access);
                resp = self.send_once_with(&method, path, body(), timeout, true, access.as_deref(), &[]).await?;
            }
        }
        decode_capped(resp, MAX_VAULT_BODY).await
    }

    /// `GET` a route that answers with raw bytes (a friend's listening cover). `Ok(None)` = 404;
    /// same headers, 401-refresh and error decoding as [`Api::request`].
    pub async fn get_octets(&self, path: &str) -> Result<Option<Vec<u8>>, NetError> {
        let access = self.tokens().map(|t| t.access).ok_or(NetError::NotSignedIn)?;
        let mut resp = self.send_once(&Method::GET, path, None, true, Some(&access), &[]).await?;
        if resp.status() == StatusCode::UNAUTHORIZED {
            if let Some(fresh) = self.refresh_after_401(&access).await? {
                resp = self.send_once(&Method::GET, path, None, true, Some(&fresh), &[]).await?;
            }
        }
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return decode::<serde_json::Value>(resp).await.map(|_| None);
        }
        read_capped(resp, MAX_OCTET_BODY).await.map(Some)
    }

    /// `POST` a raw `application/octet-stream` body (the own-device slot upload,
    /// `POST /history/upload/:id`). Same headers, 401-refresh and error decoding as [`Api::request`].
    pub async fn post_octets<T: DeserializeOwned>(&self, path: &str, bytes: Vec<u8>) -> Result<T, NetError> {
        self.post_bytes(path, "application/octet-stream", bytes).await
    }

    /// [`Api::post_octets`] with a chosen `Content-Type` (the report-evidence upload takes the
    /// image bytes as the body, typed `image/png` / `image/jpeg` / `image/webp`).
    pub async fn post_bytes<T: DeserializeOwned>(&self, path: &str, content_type: &str, bytes: Vec<u8>) -> Result<T, NetError> {
        let access = self.tokens().map(|t| t.access).ok_or(NetError::NotSignedIn)?;
        let mut resp = self.send_octets_once(path, content_type, &bytes, &access).await?;
        if resp.status() == StatusCode::UNAUTHORIZED {
            if let Some(fresh) = self.refresh_after_401(&access).await? {
                resp = self.send_octets_once(path, content_type, &bytes, &fresh).await?;
            }
        }
        decode(resp).await
    }

    /// `PUT` a raw body with its own content type (the public avatar, `PUT /users/me/public-avatar?source=…`).
    /// Same headers, 401-refresh and error decoding as [`Api::request`].
    pub async fn put_bytes<T: DeserializeOwned>(&self, path: &str, mime: &str, bytes: Vec<u8>) -> Result<T, NetError> {
        let access = self.tokens().map(|t| t.access).ok_or(NetError::NotSignedIn)?;
        let mut resp = self.send_put_bytes_once(path, mime, &bytes, &access).await?;
        if resp.status() == StatusCode::UNAUTHORIZED {
            if let Some(fresh) = self.refresh_after_401(&access).await? {
                resp = self.send_put_bytes_once(path, mime, &bytes, &fresh).await?;
            }
        }
        decode(resp).await
    }

    async fn send_put_bytes_once(&self, path: &str, mime: &str, bytes: &[u8], access: &str) -> Result<reqwest::Response, NetError> {
        let mut req = self
            .http
            .put(self.url(path))
            .timeout(Duration::from_secs(60))
            .header("Accept", "application/json")
            .header("Content-Type", mime)
            .header("X-Cipherline-Version", &self.cfg.app_version)
            .header("X-Cipherline-Platform", &self.cfg.platform)
            .bearer_auth(access);
        if let Some(t) = self.attest_token() {
            req = req.header("X-Cipherline-Attest", t);
        }
        if let Some(d) = self.device_id.read().unwrap().as_deref() {
            req = req.header("X-Device-Id", d);
        }
        req.body(bytes.to_vec()).send().await.map_err(|e| if e.is_timeout() { NetError::Timeout } else { NetError::Offline(e.to_string()) })
    }

    async fn send_octets_once(&self, path: &str, content_type: &str, bytes: &[u8], access: &str) -> Result<reqwest::Response, NetError> {
        let mut req = self
            .http
            .post(self.url(path))
            .timeout(Duration::from_secs(300))
            .header("Accept", "application/json")
            .header("Content-Type", content_type)
            .header("X-Cipherline-Version", &self.cfg.app_version)
            .header("X-Cipherline-Platform", &self.cfg.platform)
            .bearer_auth(access);
        if let Some(t) = self.attest_token() {
            req = req.header("X-Cipherline-Attest", t);
        }
        if let Some(d) = self.device_id.read().unwrap().as_deref() {
            req = req.header("X-Device-Id", d);
        }
        req.body(bytes.to_vec()).send().await.map_err(|e| if e.is_timeout() { NetError::Timeout } else { NetError::Offline(e.to_string()) })
    }

    /// Single-flight refresh. Returns the access token to retry with, or `None` when the
    /// session is over (the sink has been told).
    async fn refresh_after_401(&self, stale_access: &str) -> Result<Option<String>, NetError> {
        let _gate = self.refresh_gate.lock().await;
        let Some(current) = self.tokens() else { return Ok(None) };
        if current.access != stale_access {
            return Ok(Some(current.access)); // someone else refreshed while we waited
        }
        let sink = self.sink.read().unwrap().clone();
        // ios-nse: another PROCESS on the same database may already have rotated the pair (the app vs its Notification Service Extension).
        // Adopt what is stored when it differs; otherwise take the cross-process lease (waiting for a refresh in flight elsewhere) and look
        // once more before refreshing, so two processes never present the same single-use refresh token.
        let mut leased = false;
        if let Some(s) = &sink {
            let deadline = std::time::Instant::now() + LEASE_WAIT;
            loop {
                match s.stored() {
                    Some(None) => { self.set_tokens(None); return Ok(None); }
                    Some(Some(p)) if p.access != stale_access => { self.set_tokens(Some(p.clone())); return Ok(Some(p.access)); }
                    _ => {}
                }
                if leased {
                    break;
                }
                if s.try_lease() {
                    leased = true;
                    continue; // look once more WITH the lease: a refresh elsewhere may have finished just before
                }
                if std::time::Instant::now() >= deadline {
                    return Err(NetError::Timeout);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        let used = current.refresh.clone();
        let result = self.refresh_detached(used.clone(), leased).await;
        match result {
            Ok(pair) => Ok(Some(pair.access)),
            Err(e @ NetError::Api { status: 400 | 401 | 403, .. }) => {
                // Rejected: if another process stored a DIFFERENT refresh token meanwhile, that one is the live session.
                if let Some(Some(p)) = sink.as_ref().and_then(|s| s.stored()) {
                    if p.refresh != used {
                        self.set_tokens(Some(p.clone()));
                        return Ok(Some(p.access));
                    }
                }
                self.set_tokens(None);
                if let Some(s) = self.sink.read().unwrap().clone() {
                    s.on_session_ended(&e.to_string());
                }
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// [`Api::refresh_tokens`] in its own task (see `me`): dropping the caller does not drop the refresh. Releases the cross-process
    /// lease after the new pair was persisted (or the refresh failed).
    async fn refresh_detached(&self, refresh: String, leased: bool) -> Result<TokenPair, NetError> {
        use std::sync::atomic::Ordering;
        let Some(me) = self.me.upgrade() else { return self.refresh_tokens(&refresh).await };
        self.refreshing.fetch_add(1, Ordering::SeqCst);
        let task = async move {
            let r = me.refresh_tokens(&refresh).await;
            if leased {
                if let Some(s) = me.sink.read().unwrap().clone() { s.release_lease(); }
            }
            me.refreshing.fetch_sub(1, Ordering::SeqCst);
            r
        };
        match tokio::runtime::Handle::try_current() {
            Ok(h) => h.spawn(task).await.unwrap_or_else(|e| Err(NetError::Offline(e.to_string()))),
            Err(_) => task.await,
        }
    }

    /// A token refresh is in flight in this process (its result is not persisted yet).
    pub fn refresh_in_flight(&self) -> bool {
        self.refreshing.load(std::sync::atomic::Ordering::SeqCst) > 0
    }

    /// `POST /auth/refresh` — rotates BOTH tokens (the refresh token is single-use).
    pub async fn refresh_tokens(&self, refresh: &str) -> Result<TokenPair, NetError> {
        let body = serde_json::json!({ "refresh_token": refresh });
        let resp = self.send_once(&Method::POST, "/auth/refresh", Some(&body), false, None, &[]).await?;
        let s: AuthSession = decode(resp).await?;
        let pair = TokenPair { access: s.access_token, refresh: s.refresh_token };
        self.set_tokens(Some(pair.clone()));
        if let Some(sink) = self.sink.read().unwrap().clone() {
            sink.on_refreshed(&pair);
        }
        Ok(pair)
    }

    /// For the gateway's 1008 close: refresh unless another task already did.
    pub async fn refresh_for_socket(&self) -> bool {
        let stale = self.tokens().map(|t| t.access).unwrap_or_default();
        matches!(self.refresh_after_401(&stale).await, Ok(Some(_)))
    }

    // ── endpoints ─────────────────────────────────────────────────────────────────────

    pub async fn login(&self, req: &LoginRequest) -> Result<LoginResponse, NetError> {
        self.request(Method::POST, "/auth/login", Some(req), false).await
    }

    pub async fn send_2fa_email_code(&self, pending: &str) -> Result<serde_json::Value, NetError> {
        self.request(Method::POST, "/auth/2fa/send-email-code", Some(&serde_json::json!({ "pending_2fa_token": pending })), false).await
    }

    pub async fn verify_2fa(&self, req: &Verify2faRequest) -> Result<AuthSession, NetError> {
        self.request(Method::POST, "/auth/2fa/verify", Some(req), false).await
    }

    pub async fn logout(&self, refresh: &str) -> Result<serde_json::Value, NetError> {
        self.request(Method::POST, "/auth/logout", Some(&serde_json::json!({ "refresh_token": refresh })), false).await
    }

    pub async fn register_device(&self, req: &RegisterDeviceRequest) -> Result<RegisterDeviceResponse, NetError> {
        self.request(Method::POST, "/devices/register", Some(req), true).await
    }

    pub async fn upload_bundle(&self, req: &UploadBundleRequest) -> Result<serde_json::Value, NetError> {
        self.request(Method::POST, "/keys/upload_bundle", Some(req), true).await
    }

    /// `held_from`: the lowest one-time prekey id this device still holds (pages `retired_prekey_ids`).
    pub async fn key_status(&self, device_id: &str, held_from: Option<u32>) -> Result<KeyStatus, NetError> {
        let q = held_from.filter(|h| *h > 0).map(|h| format!("&held_from={h}")).unwrap_or_default();
        self.request(Method::GET, &format!("/keys/status?device_id={}{q}", enc(device_id)), None::<&()>, true).await
    }

    pub async fn conversations(&self) -> Result<Vec<ConversationSummary>, NetError> {
        self.request(Method::GET, "/conversations", None::<&()>, true).await
    }

    /// The user's own read cursor per conversation (`[{conversation_id, last_read_at}]`).
    pub async fn conversation_read_states(&self) -> Result<serde_json::Value, NetError> {
        self.request(Method::GET, "/conversations/read-states", None::<&()>, true).await
    }

    pub async fn conversation_devices(&self, conversation_id: &str) -> Result<Vec<ConversationDevice>, NetError> {
        self.request(Method::GET, &format!("/conversations/{}/devices", enc(conversation_id)), None::<&()>, true).await
    }

    /// The device list WITH one freshly claimed one-time prekey per device (`?claim_otp=1`): every device that
    /// still has one in its pool gets `otp_id`/`otp_pub_b64`. Each claim is single-use, so the result must serve
    /// exactly ONE message and never be cached.
    pub async fn conversation_devices_claiming(&self, conversation_id: &str) -> Result<Vec<ConversationDevice>, NetError> {
        self.request(Method::GET, &format!("/conversations/{}/devices?claim_otp=1", enc(conversation_id)), None::<&()>, true).await
    }

    pub async fn create_dm(&self, other_user_id: &str) -> Result<CreatedConversation, NetError> {
        self.request(Method::POST, "/conversations/dm", Some(&serde_json::json!({ "other_user_id": other_user_id })), true).await
    }

    pub async fn send_message(&self, req: &SendMessageRequest) -> Result<SendMessageResult, NetError> {
        self.send_message_with(req, None).await
    }

    /// `commitment_b64`: message franking's commitment, sent OUTSIDE the ciphertext as the
    /// `x-franking-commitment` header (an API that predates franking ignores it).
    pub async fn send_message_with(&self, req: &SendMessageRequest, commitment_b64: Option<&str>) -> Result<SendMessageResult, NetError> {
        let h: Vec<(&str, &str)> = commitment_b64.map(|c| ("x-franking-commitment", c)).into_iter().collect();
        self.request_with_headers(Method::POST, "/messages/send", Some(req), true, &h).await
    }

    pub async fn pull(&self, limit: u32) -> Result<Vec<PulledEnvelope>, NetError> {
        self.request(Method::GET, &format!("/messages/pull?limit={limit}"), None::<&()>, true).await
    }

    pub async fn ack(&self, envelope_ids: &[String]) -> Result<serde_json::Value, NetError> {
        self.request(Method::POST, "/messages/ack", Some(&serde_json::json!({ "envelope_ids": envelope_ids })), true).await
    }
}

impl Api {
    /// `POST /attachments/initiate` — size is the CIPHERTEXT length.
    pub async fn initiate_attachment(&self, size_bytes: u64, mime: &str, conversation_id: &str, is_channel: bool) -> Result<InitiatedAttachment, NetError> {
        // Desktop `buildAttachmentInitiateBody`: a server channel sends `channel_id` INSTEAD of
        // `conversation_id` (the API files it under channels/<id>/ and checks ATTACH_FILES).
        let scope = if is_channel { "channel_id" } else { "conversation_id" };
        let body = serde_json::json!({ "size_bytes": size_bytes, "mime_type": mime, scope: conversation_id });
        self.request(Method::POST, "/attachments/initiate", Some(&body), true).await
    }

    /// `POST /attachments/initiate` for a server emoji's image (stored under `server_emojis/<sid>/`).
    pub async fn initiate_server_emoji(&self, size_bytes: u64, mime: &str, server_id: &str) -> Result<InitiatedAttachment, NetError> {
        let body = serde_json::json!({ "size_bytes": size_bytes, "mime_type": mime, "server_id": server_id });
        self.request(Method::POST, "/attachments/initiate", Some(&body), true).await
    }

    /// `POST /attachments/initiate` for a role icon's image (stored under `role_icons/<sid>/`; needs MANAGE_ROLES).
    pub async fn initiate_role_icon(&self, size_bytes: u64, mime: &str, server_id: &str) -> Result<InitiatedAttachment, NetError> {
        let body = serde_json::json!({ "size_bytes": size_bytes, "mime_type": mime, "server_id": server_id, "purpose": "role_icon" });
        self.request(Method::POST, "/attachments/initiate", Some(&body), true).await
    }

    /// `GET /attachments/:id/download` → a short-lived presigned URL.
    pub async fn attachment_download_url(&self, attachment_id: &str) -> Result<String, NetError> {
        let v: serde_json::Value = self.request(Method::GET, &format!("/attachments/{}/download", enc(attachment_id)), None::<&()>, true).await?;
        v.get("download_url").and_then(|u| u.as_str()).map(str::to_owned).ok_or_else(|| NetError::Decode("no download_url".into()))
    }

    /// [`Api::attachment_download_url`] without the in-line 429 wait (see [`Api::request_no_429_wait`]); a throttle comes back as
    /// `NetError::Api { status: 429, retry_after, .. }` for the download queue to schedule.
    pub async fn attachment_download_url_no_wait(&self, attachment_id: &str) -> Result<String, NetError> {
        let v: serde_json::Value = self.request_no_429_wait(Method::GET, &format!("/attachments/{}/download", enc(attachment_id)), None::<&()>, true).await?;
        v.get("download_url").and_then(|u| u.as_str()).map(str::to_owned).ok_or_else(|| NetError::Decode("no download_url".into()))
    }

    /// PUT ciphertext to a presigned URL, reporting progress (0..=1) as it streams.
    pub async fn put_blob(&self, url: &str, mime: &str, bytes: Vec<u8>, progress: impl Fn(f32) + Send + Sync + 'static) -> Result<(), NetError> {
        self.check_media_url(url)?;
        let total = bytes.len();
        let chunks: Vec<Result<Vec<u8>, std::io::Error>> = bytes.chunks(64 * 1024).map(|c| Ok(c.to_vec())).collect();
        let sent = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = sent.clone();
        let progress = std::sync::Arc::new(progress);
        let p2 = progress.clone();
        let stream = futures_util::stream::iter(chunks).map(move |c| {
            if let Ok(b) = &c {
                let n = counter.fetch_add(b.len(), std::sync::atomic::Ordering::Relaxed) + b.len();
                p2(n as f32 / total.max(1) as f32);
            }
            c
        });
        let resp = self
            .http
            .put(url)
            .header("Content-Type", mime)
            .header("Content-Length", total)
            .timeout(Duration::from_secs(600))
            .body(reqwest::Body::wrap_stream(stream))
            .send()
            .await
            .map_err(|e| if e.is_timeout() { NetError::Timeout } else { NetError::Offline(e.to_string()) })?;
        if !resp.status().is_success() {
            return Err(NetError::Api { status: resp.status().as_u16(), message: format!("Upload failed (HTTP {})", resp.status().as_u16()), code: None, retry_after: None });
        }
        progress(1.0);
        Ok(())
    }

    /// GET a presigned URL into memory, reporting progress (0..=1). Capped at [`MAX_BLOB_BODY`]; prefer
    /// [`Api::get_blob_capped`] with the size the E2EE content declared.
    pub async fn get_blob(&self, url: &str, progress: impl Fn(f32)) -> Result<Vec<u8>, NetError> {
        self.get_blob_capped(url, MAX_BLOB_BODY, progress).await
    }

    /// GET a presigned URL into memory with a hard limit of `max_bytes`: a longer declared `Content-Length` is refused
    /// before anything is allocated, and a body that outgrows the limit mid-stream is cut off. The URL itself must pass
    /// [`Api::check_media_url`].
    pub async fn get_blob_capped(&self, url: &str, max_bytes: usize, progress: impl Fn(f32)) -> Result<Vec<u8>, NetError> {
        self.check_media_url(url)?;
        let resp = self.http.get(url).timeout(Duration::from_secs(600)).send().await
            .map_err(|e| if e.is_timeout() { NetError::Timeout } else { NetError::Offline(e.to_string()) })?;
        if !resp.status().is_success() {
            return Err(NetError::Api { status: resp.status().as_u16(), message: format!("Download failed (HTTP {})", resp.status().as_u16()), code: None, retry_after: None });
        }
        let total = resp.content_length().map(|n| n as usize);
        if total.is_some_and(|n| n > max_bytes) {
            return Err(NetError::Decode(TOO_LARGE_MSG.into()));
        }
        let mut out = Vec::with_capacity(total.unwrap_or(0).min(PREALLOC_CAP));
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| NetError::Offline(e.to_string()))?;
            if out.len() + chunk.len() > max_bytes {
                return Err(NetError::Decode(TOO_LARGE_MSG.into()));
            }
            out.extend_from_slice(&chunk);
            if let Some(t) = total.filter(|t| *t > 0) {
                progress(out.len() as f32 / t as f32);
            }
        }
        Ok(out)
    }

    /// A presigned upload/download URL comes out of an API reply, so it is not trusted: it must be `https` (plain `http`
    /// only when this client itself is configured for a plain-http dev API), carry no credentials, and name either the API's
    /// own host, a host under the API's registrable domain (`media.` next to `api.`), or a host this client was configured
    /// with a dev resolve override for.
    pub fn check_media_url(&self, url: &str) -> Result<(), NetError> {
        let bad = |why: &str| NetError::Config(format!("refusing media URL: {why}"));
        let u = url::Url::parse(url).map_err(|_| bad("not a URL"))?;
        let dev_http = self.cfg.base_url.starts_with("http://");
        match u.scheme() {
            "https" => {}
            "http" if dev_http => {}
            _ => return Err(bad("not https")),
        }
        if !u.username().is_empty() || u.password().is_some() { return Err(bad("credentials in URL")); }
        let host = u.host_str().ok_or_else(|| bad("no host"))?.to_ascii_lowercase();
        let api_host = url::Url::parse(&self.cfg.base_url).ok().and_then(|b| b.host_str().map(str::to_ascii_lowercase)).unwrap_or_default();
        if host == api_host || self.cfg.resolve_overrides.iter().any(|(h, _)| h.eq_ignore_ascii_case(&host)) {
            return Ok(());
        }
        // api.cipherline.chat -> cipherline.chat ; api-staging.cipherline.chat -> cipherline.chat
        let apex = api_host.splitn(2, '.').nth(1).unwrap_or("");
        if apex.contains('.') && (host == apex || host.ends_with(&format!(".{apex}"))) {
            return Ok(());
        }
        Err(bad("unexpected host"))
    }
}

/// A client pointed at a real Cipherline host (production or staging: anything under `cipherline.chat`) is only ever allowed
/// the default, strict transport: `https`/`wss`, the compiled-in public roots, no resolve overrides. Extra roots, DNS
/// overrides and plain http are dev-stack tools; the dev stack lives on loopback / LAN addresses, never on these names, so a
/// production or staging build cannot be configured (or tricked by a bad host config) into trusting anything else.
pub fn check_endpoint_policy(cfg: &ApiConfig) -> Result<(), NetError> {
    let host_of = |u: &str| url::Url::parse(u).ok().and_then(|x| x.host_str().map(str::to_ascii_lowercase)).unwrap_or_default();
    let real = |h: &str| h == "cipherline.chat" || h.ends_with(".cipherline.chat");
    if !(real(&host_of(&cfg.base_url)) || real(&host_of(&cfg.ws_url))) {
        return Ok(());
    }
    let bad = |why: &str| Err(NetError::Config(format!("refusing to connect to a Cipherline host: {why}")));
    if !cfg.base_url.starts_with("https://") || !cfg.ws_url.starts_with("wss://") { return bad("not https/wss"); }
    if cfg.extra_roots_pem.as_deref().is_some_and(|p| !p.trim().is_empty()) { return bad("extra trusted roots are a dev-only setting"); }
    if !cfg.resolve_overrides.is_empty() { return bad("DNS overrides are a dev-only setting"); }
    Ok(())
}

/// Read a whole response body, refusing one longer than `max` (by its declared length first, then while streaming).
async fn read_capped(resp: reqwest::Response, max: usize) -> Result<Vec<u8>, NetError> {
    if resp.content_length().is_some_and(|n| n as usize > max) {
        return Err(NetError::Decode("response is larger than allowed".into()));
    }
    let mut out = Vec::with_capacity((resp.content_length().unwrap_or(0) as usize).min(PREALLOC_CAP));
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| NetError::Offline(e.to_string()))?;
        if out.len() + chunk.len() > max {
            return Err(NetError::Decode("response is larger than allowed".into()));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// Routes any client may read without an account (`GET /client-status`): they carry no per-device id.
fn is_anonymous_probe(path: &str) -> bool {
    path.split('?').next() == Some("/client-status")
}

fn retry_after(resp: &reqwest::Response) -> Option<u64> {
    resp.headers().get("retry-after")?.to_str().ok()?.trim().parse().ok()
}

async fn decode<T: DeserializeOwned>(resp: reqwest::Response) -> Result<T, NetError> {
    decode_capped(resp, MAX_JSON_BODY).await
}

async fn decode_capped<T: DeserializeOwned>(resp: reqwest::Response, max: usize) -> Result<T, NetError> {
    let status = resp.status();
    let retry = retry_after(&resp);
    let bytes = read_capped(resp, max).await?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if !status.is_success() {
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
        let message = match &v["message"] {
            serde_json::Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("; "),
            serde_json::Value::String(s) => s.chars().take(300).collect(),
            _ => v["error"].as_str().map(str::to_owned).unwrap_or_else(|| format!("Request failed with status {}", status.as_u16())),
        };
        // A body `retry_after_ms` (slowmode's 429 `SLOWMODE_ACTIVE` carries one and no header) counts as the wait, rounded up.
        let retry = retry.or_else(|| v["retry_after_ms"].as_u64().filter(|ms| *ms > 0).map(|ms| ms.div_ceil(1000)));
        return Err(NetError::Api { status: status.as_u16(), message, code: v["code"].as_str().or_else(|| v["error"].as_str()).map(str::to_owned), retry_after: retry });
    }
    let text = if text.is_empty() { "null" } else { &text };
    // Only the parser's category and position: a reply body can carry tokens or personal data and must not reach an error string,
    // a log line or a report (and slicing it by byte count could split a character).
    serde_json::from_str(text).map_err(|e| NetError::Decode(format!("reply did not parse ({:?} at line {} column {})", e.classify(), e.line(), e.column())))
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn only_the_version_check_is_an_anonymous_probe() {
        assert!(is_anonymous_probe("/client-status"));
        assert!(is_anonymous_probe("/client-status?platform=android"));
        for p in ["/auth/login", "/auth/me", "/client-status/x", "/x/client-status", "", "/devices"] { assert!(!is_anonymous_probe(p), "{p}"); }
    }

    fn cfg(base: &str) -> ApiConfig {
        ApiConfig { base_url: base.into(), ws_url: base.replace("http", "ws"), app_version: "0".into(), platform: "t".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] }
    }

    /// A one-shot HTTP/1.1 server answering every connection with the raw bytes `reply` (sent as written).
    async fn serve(reply: Vec<u8>, then_stream: usize) -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let reply = reply.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    let _ = s.write_all(&reply).await;
                    let chunk = vec![b'x'; 64 * 1024];
                    for _ in 0..(then_stream / chunk.len()) { if s.write_all(&chunk).await.is_err() { break; } }
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn a_huge_declared_content_length_is_refused_before_anything_is_allocated() {
        // M2: this used to be `Vec::with_capacity(2^50)`, an allocation abort of the whole process.
        let port = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 1125899906842624\r\nConnection: close\r\n\r\n".to_vec(), 0).await;
        let api = Api::new(cfg(&format!("http://127.0.0.1:{port}/v1"))).unwrap();
        let err = api.get_blob_capped(&format!("http://127.0.0.1:{port}/blob"), 1024 * 1024, |_| {}).await.unwrap_err();
        assert!(matches!(err, NetError::Decode(_)), "{err:?}");
        assert!(err.is_too_large(), "{err:?}");
    }

    #[tokio::test]
    async fn a_body_without_a_length_is_cut_off_at_the_cap() {
        let port = serve(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec(), 4 * 1024 * 1024).await;
        let api = Api::new(cfg(&format!("http://127.0.0.1:{port}/v1"))).unwrap();
        let err = api.get_blob_capped(&format!("http://127.0.0.1:{port}/blob"), 1024 * 1024, |_| {}).await.unwrap_err();
        assert!(matches!(err, NetError::Decode(_)), "{err:?}");
        assert!(err.is_too_large(), "{err:?}");
        // and a body inside the cap still downloads
        let port = serve(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec(), 128 * 1024).await;
        let api = Api::new(cfg(&format!("http://127.0.0.1:{port}/v1"))).unwrap();
        assert_eq!(api.get_blob_capped(&format!("http://127.0.0.1:{port}/blob"), 1024 * 1024, |_| {}).await.unwrap().len(), 128 * 1024);
    }

    #[tokio::test]
    async fn an_oversized_json_reply_is_refused() {
        let port = serve(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", MAX_JSON_BODY + 1).into_bytes(), 0).await;
        let api = Api::new(cfg(&format!("http://127.0.0.1:{port}/v1"))).unwrap();
        let err = api.request::<serde_json::Value>(Method::GET, "/x", None::<&()>, false).await.unwrap_err();
        assert!(matches!(err, NetError::Decode(_)), "{err:?}");
    }

    /// A listener that answers any request with a valid JSON body `{"data_b64":"AAAA…"}` of `body_len` bytes.
    async fn serve_json_blob(body_len: usize) -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    let (head, tail) = ("{\"data_b64\":\"", "\"}");
                    let mut body = String::with_capacity(body_len);
                    body.push_str(head);
                    body.push_str(&"A".repeat(body_len - head.len() - tail.len()));
                    body.push_str(tail);
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).await;
                    let _ = s.write_all(body.as_bytes()).await;
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn the_own_slot_snapshot_route_reads_a_reply_past_the_json_cap_up_to_the_vault_cap() {
        // Report 9d57c1bb: `GET /history/backup?slot=` returns the whole blob as base64 in one JSON reply; a GIF library of a few
        // files is past the 8 MiB JSON cap. `request` still refuses it (the cap is per endpoint class, not raised globally) ...
        let port = serve_json_blob(MAX_JSON_BODY + 1024 * 1024).await;
        let api = Api::new(cfg(&format!("http://127.0.0.1:{port}/v1"))).unwrap();
        api.set_tokens(Some(TokenPair { access: "a".into(), refresh: "r".into() }));
        let err = api.request::<serde_json::Value>(Method::GET, "/history/backup?slot=gif_library", None::<&()>, false).await.unwrap_err();
        assert!(matches!(&err, NetError::Decode(m) if m == "response is larger than allowed"), "{err:?}");
        // ... and `request_large` (the history-transfer class) reads it.
        let v: serde_json::Value = api.request_large(Method::GET, "/history/backup?slot=gif_library", None, Duration::from_secs(30)).await.unwrap();
        assert_eq!(v["data_b64"].as_str().unwrap().len(), MAX_JSON_BODY + 1024 * 1024 - 15);
    }

    #[tokio::test]
    async fn a_decode_error_never_echoes_the_body_and_never_panics_on_a_multibyte_boundary() {
        // L3: 199 ASCII bytes then a 3-byte character straddling byte 200 (the old `&text[..200]` panicked), carrying a "token".
        let mut body = String::from("{\"access_token\":\"SECRET-TOKEN-VALUE\",\"pad\":\"");
        while body.len() < 199 { body.push('a'); }
        body.push('€');
        body.push_str("\" nope");
        let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
        let port = serve(reply.into_bytes(), 0).await;
        let api = Api::new(cfg(&format!("http://127.0.0.1:{port}/v1"))).unwrap();
        let err = api.request::<serde_json::Value>(Method::GET, "/x", None::<&()>, false).await.unwrap_err();
        let text = err.to_string();
        assert!(matches!(err, NetError::Decode(_)) && !text.contains("SECRET") && !text.contains("access_token"), "{text}");
    }

    #[test]
    fn presigned_urls_must_be_https_on_an_expected_host() {
        let api = Api::new(cfg("https://api.cipherline.chat/v1")).unwrap();
        assert!(api.check_media_url("https://media.cipherline.chat/bucket/x?sig=1").is_ok());
        assert!(api.check_media_url("https://api.cipherline.chat/x").is_ok());
        for bad in ["http://media.cipherline.chat/x", "https://evil.example/x", "https://media.cipherline.chat.evil.example/x", "https://u:p@media.cipherline.chat/x", "file:///etc/passwd", "https://cipherline.chat.evil.example/x", "nonsense"] {
            assert!(api.check_media_url(bad).is_err(), "{bad}");
        }
        let mut dev = cfg("http://10.0.2.2:3005/v1");
        dev.resolve_overrides = vec![("media.cipherline.chat".into(), "10.0.2.2:443".into())];
        let api = Api::new(dev).unwrap();
        assert!(api.check_media_url("https://media.cipherline.chat/x").is_ok());
        assert!(api.check_media_url("http://10.0.2.2:9000/x").is_ok(), "a plain-http dev API may hand out plain-http presigned URLs");
        assert!(api.check_media_url("https://evil.example/x").is_err());
    }

    #[test]
    fn a_real_cipherline_host_refuses_http_extra_roots_and_dns_overrides() {
        // L5: production and staging builds cannot be configured into a weaker transport.
        assert!(Api::new(cfg("https://api.cipherline.chat/v1")).is_ok());
        assert!(Api::new(cfg("https://api-staging.cipherline.chat/v1")).is_ok());
        assert!(Api::new(cfg("http://api.cipherline.chat/v1")).is_err());
        let mut c = cfg("https://api.cipherline.chat/v1"); c.extra_roots_pem = Some("-----BEGIN CERTIFICATE-----".into());
        assert!(Api::new(c).is_err());
        let mut c = cfg("https://api-staging.cipherline.chat/v1"); c.resolve_overrides = vec![("a".into(), "1.2.3.4:5".into())];
        assert!(Api::new(c).is_err());
        let mut c = cfg("https://api.cipherline.chat/v1"); c.ws_url = "ws://api.cipherline.chat/v1/ws".into();
        assert!(Api::new(c).is_err());
        // the dev stack (loopback / LAN, extra roots, overrides) is untouched
        let mut c = cfg("http://10.0.2.2:3005/v1"); c.resolve_overrides = vec![("media.cipherline.chat".into(), "10.0.2.2:443".into())];
        assert!(Api::new(c).is_ok());
    }
}

#[cfg(test)]
#[path = "xproc_refresh_tests.rs"]
mod xproc_refresh_tests;
