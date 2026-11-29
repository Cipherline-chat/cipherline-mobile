//! The server half of proximity sign-in as the phone calls it: the blind relay transport (`RelayTransport` over
//! `/v1/link/sessions/:id/relay`), and the approver's calls (scan, lookup, approve v2, grant, deny, invites).
//!
//! Shapes, status codes and error codes mirror the monorepo's `apps/api/src/link` (`link.dto.ts`, `link-public.controller.ts`,
//! `link.controller.ts`, `link.service.ts`). Polling respects the server buckets: relay GET 100 / 10 s, relay POST 20 / 10 s,
//! session poll 60 / 10 s, lookup 6 / 10 s, `linkClaim` (scan / approve / grant / deny / invites) 10 / 10 s.
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use cl_near::relay::{RelayBatch, RelayItem, RelayTransport, Side};
use cl_near::NearError;
use cl_net::reqwest::Method;
use cl_net::{Api, NetError};
use serde_json::{json, Value};
use tokio::time::Instant;

use super::NResult;

fn b64url(bytes: &[u8]) -> String {
    cl_crypto::encoding::b64_nopad(bytes).replace('+', "-").replace('/', "_")
}

/// The machine code the server put on a 4xx (`link_near_disabled`, `link_not_scanned`, ...).
pub(crate) fn api_code(e: &NetError) -> Option<&str> {
    match e { NetError::Api { code, .. } => code.as_deref(), _ => None }
}

/// `RelayTransport` over HTTP. `authed` = this is the approving device (bearer + `x-device-id`); the new device sends neither.
pub struct HttpRelay {
    api: Arc<Api>,
    link_id: String,
    authed: bool,
    gap: Duration,
    /// Production only (gap >= 250 ms): after 5 s without a message the GET spacing backs off to 1 s (server bucket: 100 GETs / 10 s).
    idle_gap: Option<Duration>,
    last_msg: std::sync::Mutex<Instant>,
    last: tokio::sync::Mutex<Option<Instant>>,
    last_post: tokio::sync::Mutex<Option<Instant>>,
    /// The last `expires_in_s` the server reported, returned in place of a transient failure so one dropped request does
    /// not look like an expired session.
    exp: AtomicU64,
    expiry: Expiry,
    transient: AtomicU32,
    /// F5: the new device's relay token. Every POST as side `n` carries it as `auth_b64`; the approver's posts (bearer + device id) do not.
    token: Option<zeroize::Zeroizing<[u8; 32]>>,
    /// Server v14: the approver's relay answered "not yours" (403 `link_wrong_account`) or "gone" (404) after its scan went through: another of the
    /// person's devices took the pin over (or the session ended). Read by the approver to say "another device took over" instead of "session gone".
    took_over: Arc<std::sync::atomic::AtomicBool>,
}

/// What the server last said about when this session ends (`expires_in_s` is authoritative and can grow while the session is
/// used: contract 11.7), readable from outside the relay. Clones share the value.
#[derive(Clone)]
pub struct Expiry(Arc<std::sync::Mutex<(Instant, u64)>>);

impl Expiry {
    fn new(secs: u64) -> Self { Self(Arc::new(std::sync::Mutex::new((Instant::now(), secs)))) }
    /// Seed it from an answer that carries `expires_in_s` (the scan), before the relay has been read.
    pub fn seed(&self, secs: u64) { if secs > 0 { self.set(secs); } }
    fn set(&self, secs: u64) { *self.0.lock().unwrap() = (Instant::now(), secs); }
    /// Time left as of now: the last report minus what has passed since it.
    pub fn left(&self) -> Duration {
        let (at, secs) = *self.0.lock().unwrap();
        Duration::from_secs(secs).saturating_sub(at.elapsed())
    }
}

const MAX_TRANSIENT_IN_A_ROW: u32 = 30;

impl HttpRelay {
    pub fn new(api: Arc<Api>, link_id: &str, authed: bool, gap: Duration) -> Self {
        Self { api, link_id: link_id.to_owned(), authed, gap, idle_gap: (gap >= Duration::from_millis(250)).then(|| gap.max(Duration::from_secs(1))), last_msg: std::sync::Mutex::new(Instant::now()), last: tokio::sync::Mutex::new(None), last_post: tokio::sync::Mutex::new(None), exp: AtomicU64::new(120), expiry: Expiry::new(120), transient: AtomicU32::new(0), token: None, took_over: Arc::new(std::sync::atomic::AtomicBool::new(false)) }
    }

    /// The new device's side: authenticate every relay POST with the token the server holds the hash of (F5).
    pub fn with_token(mut self, token: zeroize::Zeroizing<[u8; 32]>) -> Self { self.token = Some(token); self }

    /// Set once an authenticated (approver) relay call has been refused as "not yours" / "gone".
    pub fn took_over_flag(&self) -> Arc<std::sync::atomic::AtomicBool> { self.took_over.clone() }

    /// A handle on the server's latest `expires_in_s` for this session.
    pub fn expiry(&self) -> Expiry { self.expiry.clone() }

    async fn pace(&self) {
        let mut g = self.last.lock().await;
        let gap = match self.idle_gap { Some(idle) if self.last_msg.lock().unwrap().elapsed() >= Duration::from_secs(5) => idle, _ => self.gap };
        if let Some(t) = *g {
            let due = t + gap;
            if due > Instant::now() { tokio::time::sleep_until(due).await; }
        }
        *g = Some(Instant::now());
    }

    fn gone() -> NearError { NearError::Transport("session gone".into()) }

    fn map(&self, e: NetError) -> NearError {
        if self.authed && matches!(&e, NetError::Api { status: 404, .. } | NetError::Api { code: Some(_), status: 403, .. }) && (e.status() == Some(404) || api_code(&e) == Some("link_wrong_account")) {
            self.took_over.store(true, Ordering::Relaxed);
        }
        match &e {
            NetError::Api { status: 404, .. } => Self::gone(),
            NetError::Api { status: 409, code: Some(c), .. } if c == "link_relay_full" => NearError::RelayLimit("32 messages per session"),
            NetError::Api { code: Some(c), .. } => NearError::Transport(c.clone()),
            other => NearError::Transport(other.to_string()),
        }
    }

    fn note_transient(&self) -> NResult<()> {
        if self.transient.fetch_add(1, Ordering::Relaxed) + 1 > MAX_TRANSIENT_IN_A_ROW { Err(NearError::Transport("offline".into())) } else { Ok(()) }
    }
}

impl RelayTransport for HttpRelay {
    async fn post(&self, from: Side, seq: u64, body: Vec<u8>) -> NResult<()> {
        {
            // The POST bucket is 20 per 10 s: a sign-in sends well under 15, spaced by at least `gap`.
            let mut g = self.last_post.lock().await;
            if let Some(t) = *g { let due = t + self.gap; if due > Instant::now() { tokio::time::sleep_until(due).await; } }
            *g = Some(Instant::now());
        }
        let path = format!("/link/sessions/{}/relay", self.link_id);
        let mut payload = json!({ "from": from.relay_char().to_string(), "seq": seq, "body_b64": b64url(&body) });
        if from == Side::N { if let Some(t) = &self.token { payload["auth_b64"] = cl_crypto::encoding::b64(t.as_ref()).into(); } }
        let mut tries = 0;
        loop {
            
            let r = self.api.request_no_429_wait::<Value>(Method::POST, &path, Some(&payload), self.authed).await;
            match r {
                Ok(_) => { self.transient.store(0, Ordering::Relaxed); return Ok(()); }
                Err(e) if e.is_transient() && tries < 4 => {
                    tries += 1;
                    let wait = match &e { NetError::Api { retry_after: Some(s), .. } => (*s).clamp(1, 6), _ => 1 };
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
                Err(e) => return Err(self.map(e)),
            }
        }
    }

    async fn fetch(&self, as_side: Side, after: u64) -> NResult<RelayBatch> {
        self.pace().await;
        let path = format!("/link/sessions/{}/relay?as={}&after={}", self.link_id, as_side.relay_char(), after);
        
        let r = self.api.request_no_429_wait::<Value>(Method::GET, &path, None::<&()>, self.authed).await;
        match r {
            Ok(v) => {
                self.transient.store(0, Ordering::Relaxed);
                let exp = v.get("expires_in_s").and_then(Value::as_u64).unwrap_or(0);
                self.exp.store(exp.max(1), Ordering::Relaxed);
                self.expiry.set(exp);
                let mut messages = vec![];
                if v.get("messages").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) { *self.last_msg.lock().unwrap() = Instant::now(); }
                for m in v.get("messages").and_then(Value::as_array).into_iter().flatten() {
                    let (Some(seq), Some(b)) = (m.get("seq").and_then(Value::as_u64), m.get("body_b64").and_then(Value::as_str)) else { continue };
                    messages.push(RelayItem { seq, body: cl_crypto::encoding::from_b64_node(b) });
                }
                Ok(RelayBatch { messages, expires_in_s: exp })
            }
            // A 429 is the server's bucket speaking: tell the poller to back off (it waits `Retry-After`), never fail the session.
            Err(NetError::Api { status: 429, retry_after, .. }) => Err(NearError::Throttled { retry_after_ms: retry_after.unwrap_or(1).clamp(1, 10) * 1000 }),
            Err(e) if e.is_transient() => {
                self.note_transient()?;
                Ok(RelayBatch { messages: vec![], expires_in_s: self.exp.load(Ordering::Relaxed) })
            }
            Err(e) => Err(self.map(e)),
        }
    }
}

// ── the approver's calls ────────────────────────────────────────────────────────────────────

/// What `POST /link/sessions/:id/scan` answers for a near session.
#[derive(Clone, Debug, Default)]
pub struct ScanInfo {
    pub device_label: String,
    pub platform: Option<String>,
    pub identity_key_pub_b64: Option<String>,
    pub near: bool,
    pub expires_in_s: u32,
}

pub(crate) async fn scan(api: &Api, link_id: &str) -> Result<ScanInfo, NetError> {
    let r: Value = api.request_no_429_wait(Method::POST, &format!("/link/sessions/{link_id}/scan"), Some(&json!({})), true).await?;
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_owned);
    Ok(ScanInfo {
        device_label: s("device_label").unwrap_or_else(|| "Unknown device".into()),
        platform: s("platform"),
        identity_key_pub_b64: s("identity_key_pub_b64"),
        near: r.get("near").and_then(Value::as_bool) == Some(true),
        expires_in_s: r.get("expires_in_s").and_then(Value::as_u64).unwrap_or(0) as u32,
    })
}

/// `POST /link/near/lookup { code_hash }`: the typed-code (no camera) way to find N's session. Returns `(link_id, ek_pub_b64)`.
pub(crate) async fn lookup(api: &Api, code_hash_hex: &str) -> Result<(String, String), NetError> {
    let r: Value = api.request_no_429_wait(Method::POST, "/link/near/lookup", Some(&json!({ "code_hash": code_hash_hex })), true).await?;
    let id = r.get("link_id").and_then(Value::as_str);
    let ek = r.get("ek_pub_b64").and_then(Value::as_str);
    match (id, ek) {
        (Some(i), Some(k)) => Ok((i.to_owned(), k.to_owned())),
        _ => Err(NetError::Decode("lookup answer incomplete".into())),
    }
}

pub(crate) struct Approved {
    pub claim_secret: String,
    pub user_id: String,
    pub approved_by_device_id: String,
    pub approved_by_device_name: String,
}

pub(crate) async fn approve_v2(api: &Api, link_id: &str, proximity: &str, sig_b64: &str, ts: i64) -> Result<Approved, NetError> {
    let body = json!({ "proximity": proximity, "approver_sig_b64": sig_b64, "approver_ts": ts });
    let r: Value = api.request_no_429_wait(Method::POST, &format!("/link/sessions/{link_id}/approve"), Some(&body), true).await?;
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_owned);
    match (s("claim_secret"), s("user_id")) {
        (Some(claim_secret), Some(user_id)) if r.get("v").and_then(Value::as_u64) == Some(2) => Ok(Approved {
            claim_secret, user_id,
            approved_by_device_id: s("approved_by_device_id").unwrap_or_default(),
            approved_by_device_name: s("approved_by_device_name").unwrap_or_default(),
        }),
        _ => Err(NetError::Decode("approve answer incomplete".into())),
    }
}

pub(crate) async fn grant(api: &Api, link_id: &str, envelope_b64: &str) -> Result<(), NetError> {
    let _: Value = api.request_no_429_wait(Method::POST, &format!("/link/sessions/{link_id}/grant"), Some(&json!({ "envelope_b64": envelope_b64 })), true).await?;
    Ok(())
}

pub(crate) async fn deny(api: &Api, link_id: &str) -> Result<(), NetError> {
    let _: Value = api.request_no_429_wait(Method::POST, &format!("/link/sessions/{link_id}/deny"), Some(&json!({})), true).await?;
    Ok(())
}

pub(crate) async fn invite_create(api: &Api) -> Result<(String, u32), NetError> {
    let r: Value = api.request_no_429_wait(Method::POST, "/link/invites", Some(&json!({})), true).await?;
    match r.get("invite_id").and_then(Value::as_str) {
        Some(id) => Ok((id.to_owned(), r.get("ttl_s").and_then(Value::as_u64).unwrap_or(120) as u32)),
        None => Err(NetError::Decode("invite answer incomplete".into())),
    }
}

/// The owner's invite poll. `ek_pub_b64` / `identity_key_pub_b64` appear once a device has joined.
#[derive(Clone, Debug, Default)]
pub(crate) struct InviteView {
    pub state: String,
    pub device_label: Option<String>,
    pub platform: Option<String>,
    pub ek_pub_b64: Option<String>,
    pub identity_key_pub_b64: Option<String>,
    pub near: bool,
    pub locked: bool,
}

pub(crate) async fn invite_poll(api: &Api, invite_id: &str) -> Result<InviteView, NetError> {
    let r: Value = api.request_no_429_wait(Method::GET, &format!("/link/invites/{invite_id}"), None::<&()>, true).await?;
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_owned);
    Ok(InviteView {
        state: s("state").unwrap_or_default(), device_label: s("device_label"), platform: s("platform"),
        ek_pub_b64: s("ek_pub_b64"), identity_key_pub_b64: s("identity_key_pub_b64"),
        near: r.get("near").and_then(Value::as_bool) == Some(true), locked: s("reason").as_deref() == Some("locked"),
    })
}

/// The reverse flow's new device: `POST /link/invites/:id/join { near: true, ... }` (unauthenticated).
pub(crate) async fn join_near(api: &Api, invite_id: &str, ek_pub_b64: &str, identity_pub_b64: &str, label: &str, platform: &str, relay_auth_b64: &str) -> Result<u32, NetError> {
    let body = json!({ "ek_pub_b64": ek_pub_b64, "device_label": label, "platform": platform, "identity_key_pub_b64": identity_pub_b64, "near": true, "relay_auth_b64": relay_auth_b64 });
    let r: Value = api.request_no_429_wait(Method::POST, &format!("/link/invites/{invite_id}/join"), Some(&body), false).await?;
    Ok(r.get("ttl_s").and_then(Value::as_u64).unwrap_or(120) as u32)
}

/// A plain sentence for a refusal code the person can act on (never a status line or a code).
pub(crate) fn explain(e: &NetError) -> (String, String) {
    if super::debug_on() { eprintln!("near http error: {e:?}"); }
    let code = api_code(e).unwrap_or("").to_owned();
    let text = match code.as_str() {
        "link_near_disabled" => "This kind of sign-in is not available yet. Use the other sign-in method.",
        "link_not_scanned" => "Scan the code on the new device first.",
        "link_wrong_account" | "link_already_scanning" => "Another of your devices is already approving this sign-in.",
        "link_proximity_bad_signature" => "This approval could not be verified. Try again.",
        "link_proximity_required" | "link_proximity_unsupported" => "Update Cipherline on both devices to sign in this way.",
        "link_near_code_unknown" => "No sign-in is showing that code. Check it and try again.",
        "link_near_locked" => "Too many wrong codes. Try again in a few minutes.",
        "link_relay_full" => "This sign-in ran out of messages. Show a new code.",
        _ => match e.status() {
            Some(404) => "That code has expired. Show a new one.",
            Some(409) => "This sign-in was already used. Show a new code.",
            Some(429) => "Too many tries. Wait a moment and try again.",
            _ => match e { NetError::Api { message, .. } if !message.is_empty() => return (code, message.clone()), _ => "Can't reach Cipherline right now. Check your connection and try again." },
        },
    };
    (code, text.to_owned())
}
