//! TEST / DEV TOOL ONLY: an in-process fake of the server's proximity routes, derived from the monorepo API
//! (`apps/api/src/link`, branch `near-api`). Compiled only for `cargo test` and with the `near-loopback` feature
//! (cl-cli's `near-fake-server`); it never ships.
//!
//! Mirrored: route shapes and status codes; error codes (`link_near_disabled`, `link_near_code_unknown`, `link_near_locked`,
//! `link_near_code_in_use`, `link_not_scanned`, `link_wrong_account`, `link_proximity_required`, `link_proximity_unsupported`,
//! `link_proximity_bad_signature`, `link_relay_full`, `link_relay_seq`); single-use decision latch; first-scan pin; invite pin;
//! the five-strikes burn; relay rules (near-only, 32 messages per sender, strictly increasing seq per sender, 1..2048 base64
//! characters, `n` by link id, `a` authenticated + pinned, deleted at claim / deny / burn); the typed-code index with the
//! three budgets (5 device / 15 account / 30 address per 10 minutes, fails closed); v2 signature verification against the
//! approver device's pinned Ed25519 key; `approval_method` recorded at claim.
//!
//! Security round (near-sec): F5 relay token. A near session registers `relay_auth_b64` (standard base64 of SHA-256 of a 32-byte token) at
//! create / invite join; every relay POST as side `n` must carry `auth_b64` (the raw token, standard base64), compared in constant time, and
//! anything else (missing, wrong, malformed) is the same uniform 404 as an unknown session; `seq > count + 8` is a 400. `POST /auth/logout`
//! records revoked refresh tokens (L10).
//!
//! NOT mirrored (so verified only against this fake, never against the real server): per-route throttle buckets (the fake only
//! COUNTS hits per route so a test can assert the client's cadence), attestation and version guards, Redis atomicity / Lua
//! scripts, session TTL accuracy beyond a configurable per-fake value, `/auth/me` beyond `{user_id, username}`, the account
//! 2FA branches (a near approval needs none), multi-pod behaviour, and the classic (non-near) link routes.
mod auth;
pub mod soft;
pub use auth::{Account, AuthState, EMAIL_CODE};

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
pub struct DeviceRow { pub user_id: String, pub identity_pub_b64: String, pub name: String, pub approved: bool }

#[derive(Clone, Debug, PartialEq)]
enum Decision { Approve { device_id: String, user_id: String, claim_hash: String, proximity: String }, Deny { locked: bool } }

#[derive(Clone, Debug)]
struct Session {
    near: bool,
    ek_pub_b64: String,
    label: String,
    platform: Option<String>,
    identity_key: Option<String>,
    created: Instant,
    scan: Option<(String, String)>,
    decision: Option<Decision>,
    envelope: Option<String>,
    claimed: bool,
    attempts: u32,
    expected: Option<(String, String)>,
    near_code_hash: Option<String>,
    relay_a: Vec<(u64, String)>,
    relay_n: Vec<(u64, String)>,
    /// F5: standard base64 of SHA-256(relay token), registered by the new device.
    relay_auth: Option<String>,
    /// Server v14: when the current scanner took the pin, and whether its first relay post has committed it (`pin_window` otherwise).
    scan_at: Option<Instant>,
    pinned: bool,
}

#[derive(Clone, Debug)]
struct Invite { owner_user: String, owner_device: String, created: Instant }

#[derive(Default)]
pub struct State {
    pub near_enabled: bool,
    pub ttl: Duration,
    pub devices: HashMap<String, DeviceRow>,
    tokens: HashMap<String, String>,
    sessions: HashMap<String, Session>,
    invites: HashMap<String, Invite>,
    codes: HashMap<String, String>,
    misses: HashMap<String, u32>,
    seq: u64,
    pub hits: Vec<(String, Instant)>,
    /// Close the connection without answering the next N requests (a network blip).
    pub drop_next: u32,
    /// `approval_method` of every claimed session, in order (`link_ble` / `link_lan`).
    pub approvals: Vec<String>,
    pub minted: Vec<(String, String)>,
    /// Refresh tokens the claim minted, and the ones `POST /auth/logout` revoked (L10).
    pub minted_refresh: Vec<String>,
    pub revoked: Vec<String>,
    /// `GET /auth/me` answers 403 (the new device cannot confirm whose account this is).
    pub me_fails: bool,
    /// Relay POSTs refused for a missing / wrong `auth_b64` (F5), and refused for a far-ahead `seq`.
    pub relay_auth_refused: u32,
    /// A hostile / buggy server: answer `scan` with this identity key (F4) and this label (L2) instead of the session's real ones.
    pub scan_identity_override: Option<String>,
    pub scan_label_override: Option<String>,
    /// Server v14 (`DEVICE_APPROVAL_REQUIRED=enforce`): the device routes need a session BOUND to the device (`POST /devices/register` binds the
    /// session it is called with). Off by default so older tests keep their meaning; `__test/bind_enforce` / [`FakeServer::set_bind_enforce`].
    pub bind_enforce: bool,
    /// Answer the approver's next N relay POSTs with a 503 (a transient failure: the client retries after a second). Lets a test hold the first relay
    /// post back so the scan's provisional pin can be taken over.
    pub fail_a_posts: u32,
    /// `device_session_required` refusals sent.
    pub device_session_refusals: u32,
    bound: HashMap<String, String>,
    /// How long a scanner's pin is provisional before a rival scan may take it over (the real server: 10 s).
    pub pin_window: Duration,
    /// Passkeys, sign-in and recovery (fake/auth.rs).
    pub auth: auth::AuthState,
}

pub struct FakeServer { pub port: u16, pub state: Arc<Mutex<State>> }

fn id22(n: u64) -> String {
    let mut b = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut b);
    b[..8].copy_from_slice(&n.to_be_bytes());
    cl_crypto::encoding::b64_nopad(&b).replace('+', "-").replace('/', "_")
}

fn err(status: u16, code: &str, msg: &str) -> (u16, Value) { (status, json!({ "error": code, "message": msg, "statusCode": status })) }
fn plain(status: u16, msg: &str) -> (u16, Value) { (status, json!({ "message": msg, "statusCode": status })) }
fn hexh(s: &str) -> String { cl_crypto::encoding::hex(&Sha256::digest(s.as_bytes())) }

impl State {
    fn count(&mut self, name: &str) { self.hits.push((name.to_owned(), Instant::now())); }

    fn live(&self, id: &str) -> Option<&Session> { self.sessions.get(id).filter(|s| s.created.elapsed() < self.ttl) }

    fn ttl_left(&self, id: &str) -> u64 {
        self.sessions.get(id).map(|s| self.ttl.saturating_sub(s.created.elapsed()).as_secs().max(1)).unwrap_or(0)
    }

    fn auth(&mut self, h: &HashMap<String, String>) -> Result<(String, String), (u16, Value)> {
        let tok = h.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).ok_or_else(|| plain(401, "Missing Authorization header"))?;
        let user = self.tokens.get(tok).cloned().ok_or_else(|| plain(401, "Unauthorized"))?;
        let dev = h.get("x-device-id").cloned().ok_or_else(|| plain(400, "x-device-id header is required"))?;
        match self.devices.get(&dev) {
            Some(d) if d.user_id == user && d.approved => {}
            _ => return Err(plain(403, "Device is not an active, approved device on this account")),
        }
        self.require_bound(tok, &dev)?;
        Ok((user, dev))
    }

    /// v14: under `bind_enforce` the session (token) must be the one that registered this device.
    fn require_bound(&mut self, tok: &str, dev: &str) -> Result<(), (u16, Value)> {
        if self.bind_enforce && self.bound.get(tok).map(String::as_str) != Some(dev) {
            self.device_session_refusals += 1;
            return Err(err(403, "device_session_required", "This session is not the one that registered this device. Register the device again."));
        }
        Ok(())
    }

    fn drop_near_state(&mut self, id: &str, relay: bool) {
        if let Some(s) = self.sessions.get_mut(id) {
            if let Some(h) = s.near_code_hash.take() { self.codes.remove(&h); }
            if relay { s.relay_a.clear(); s.relay_n.clear(); }
        }
    }

    fn fail_attempt(&mut self, id: &str, code: &str, msg: &str) -> (u16, Value) {
        let n = { let s = self.sessions.get_mut(id).unwrap(); s.attempts += 1; s.attempts };
        if n >= 5 {
            self.drop_near_state(id, true);
            let s = self.sessions.get_mut(id).unwrap();
            s.decision = Some(Decision::Deny { locked: true });
            return (403, json!({ "error": "link_locked", "message": "Too many wrong attempts.", "attempts_left": 0 }));
        }
        (403, json!({ "error": code, "message": msg, "attempts_left": 5 - n }))
    }
}

fn verify_v2(identity_pub_b64: &str, msg: &str, sig_b64: &str, ts: i64) -> bool {
    let now = cl_net::api::now_ms() / 1000;
    if (now - ts).abs() > 300 { return false; }
    let (Ok(k), Ok(sig)) = (cl_crypto::encoding::from_b64(identity_pub_b64), cl_crypto::encoding::from_b64(sig_b64)) else { return false };
    let (Ok(k), Ok(sig)) = (<[u8; 32]>::try_from(k.as_slice()), <[u8; 64]>::try_from(sig.as_slice())) else { return false };
    let Ok(vk) = VerifyingKey::from_bytes(&k) else { return false };
    vk.verify(msg.as_bytes(), &Signature::from_bytes(&sig)).is_ok()
}

/// F5: the registered relay-auth hash must be 32 bytes of standard base64.
fn canon_relay_auth(b64: &str) -> Option<String> {
    let raw = cl_crypto::encoding::from_b64(b64).ok()?;
    (raw.len() == 32 && cl_crypto::encoding::b64(&raw) == b64).then(|| b64.to_owned())
}

fn canon_key(b64: &str, len: usize) -> Option<String> {
    let raw = cl_crypto::encoding::from_b64_node(b64);
    (raw.len() == len).then(|| cl_crypto::encoding::b64(&raw))
}

fn body_ok(b: &str) -> bool {
    !b.is_empty() && b.len() <= 2048 && {
        let t = b.trim_end_matches('=');
        b.len() - t.len() <= 2 && t.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'_' | b'-'))
    }
}

fn route(st: &mut State, method: &str, path: &str, h: &HashMap<String, String>, body: &Value) -> (u16, Value) {
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let p = p.trim_start_matches("/v1");
    let query: HashMap<&str, &str> = q.split('&').filter_map(|kv| kv.split_once('=')).collect();
    let parts: Vec<&str> = p.trim_matches('/').split('/').collect();
    let s = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_owned);
    st.seq += 1;
    let seq = st.seq;
    match (method, parts.as_slice()) {
        // Test / demo enrolment (the real server has no such route): register an approved device for `user_id` and mint its token.
        ("POST", ["__test", "add_device"]) => {
            let (Some(u), Some(d), Some(k)) = (s("user_id"), s("device_id"), s("identity_pub_b64")) else { return plain(400, "user_id, device_id, identity_pub_b64") };
            st.devices.insert(d.clone(), DeviceRow { user_id: u.clone(), identity_pub_b64: k, name: s("name").unwrap_or_else(|| "Enrolled device".into()), approved: true });
            let tok = format!("tok-{d}");
            st.tokens.insert(tok.clone(), u);
            st.bound.insert(tok.clone(), d.clone());
            (200, json!({ "access_token": tok }))
        }
        // Test hooks: server v14 session binding on / off, and "the server forgot which session registered which device" (a restart, an old token).
        ("POST", ["__test", "bind_enforce"]) => { st.bind_enforce = body.get("on").and_then(Value::as_bool).unwrap_or(true); (200, json!({ "ok": true })) }
        ("POST", ["__test", "unbind_sessions"]) => { st.bound.clear(); (200, json!({ "ok": true })) }
        ("GET", ["auth", "me"]) => {
            st.count("auth_me");
            let Some(tok) = h.get("authorization").and_then(|v| v.strip_prefix("Bearer ")) else { return plain(401, "Unauthorized") };
            if st.me_fails { return plain(403, "Forbidden"); }
            match st.tokens.get(tok) { Some(u) => (200, auth::me_extra(st, u, json!({ "user_id": u, "username": format!("user-{u}"), "discriminator": 1234 }))), None => plain(401, "Unauthorized") }
        }
        ("POST", ["link", "sessions"]) => {
            st.count("create");
            let near = body.get("near").and_then(Value::as_bool) == Some(true);
            if !near && body.get("near_code_hash").is_none() { return plain(400, "the fake serves near sessions only"); }
            if !st.near_enabled { return err(400, "link_near_disabled", "Proximity sign-in is not enabled on this server."); }
            if !near { return plain(400, "near_code_hash requires near: true"); }
            if body.get("code").is_some() { return plain(400, "a near session has no six-digit code"); }
            let Some(ek) = s("ek_pub_b64").and_then(|k| canon_key(&k, 32)) else { return plain(400, "ek_pub_b64 must decode to exactly 32 bytes") };
            let Some(idk) = s("identity_key_pub_b64").and_then(|k| canon_key(&k, 32)) else { return plain(400, "identity_key_pub_b64 is required for a near session") };
            let Some(ra) = s("relay_auth_b64").and_then(|r| canon_relay_auth(&r)) else { return plain(400, "relay_auth_b64 must be the base64 of a 32-byte hash"); };
            let hash = s("near_code_hash");
            if let Some(hh) = &hash {
                if hh.len() != 64 || !hh.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { return plain(400, "near_code_hash must be 64 lowercase hex characters"); }
                if st.codes.get(hh).is_some_and(|id| st.live(id).is_some()) { return err(409, "link_near_code_in_use", "That typed code is already in use. Show a new code."); }
            }
            let id = id22(seq);
            st.sessions.insert(id.clone(), Session {
                near: true, ek_pub_b64: ek, label: s("device_label").unwrap_or_else(|| "Unknown device".into()), platform: s("platform"), identity_key: Some(idk),
                created: Instant::now(), scan: None, decision: None, envelope: None, claimed: false, attempts: 0, expected: None,
                near_code_hash: hash.clone(), relay_a: vec![], relay_n: vec![], relay_auth: Some(ra), scan_at: None, pinned: false,
            });
            if let Some(hh) = hash { st.codes.insert(hh, id.clone()); }
            (201, json!({ "link_id": id, "ttl_s": st.ttl.as_secs(), "expires_at": "x" }))
        }
        ("GET", ["link", "sessions", id]) => {
            st.count("session_poll");
            let left = st.ttl_left(id);
            let Some(sess) = st.sessions.get(*id).cloned() else { return (200, json!({ "state": "expired" })) };
            if sess.created.elapsed() >= st.ttl && sess.decision.is_none() { return (200, json!({ "state": "expired" })); }
            match &sess.decision {
                Some(Decision::Deny { locked }) => (200, if *locked { json!({ "state": "denied", "reason": "locked" }) } else { json!({ "state": "denied" }) }),
                None => (200, if sess.scan.is_some() { json!({ "state": "scanned", "expires_in_s": left }) } else { json!({ "state": "pending", "expires_in_s": left }) }),
                Some(Decision::Approve { .. }) => {
                    if sess.claimed { return (200, json!({ "state": "claimed" })); }
                    match &sess.envelope { Some(e) => (200, json!({ "state": "granted", "envelope_b64": e })), None => (200, json!({ "state": "approving", "expires_in_s": left })) }
                }
            }
        }
        ("POST", ["link", "sessions", id, "scan"]) => {
            st.count("scan");
            let (user, dev) = match st.auth(h) { Ok(x) => x, Err(e) => return e };
            if st.live(id).is_none() { return plain(404, "Link session not found or expired"); }
            let (label_lie, key_lie, pin_window) = (st.scan_label_override.clone(), st.scan_identity_override.clone(), st.pin_window);
            let sess = st.sessions.get_mut(*id).unwrap();
            if sess.decision.is_some() { return plain(409, "This code has already been used"); }
            if sess.expected.as_ref().is_some_and(|(u, _)| *u != user) { return plain(404, "Link session not found or expired"); }
            // Server v14: the first scanner's pin is PROVISIONAL for `pin_window` (10 s) until its first relay post commits it. Inside the window a
            // rival is refused (404 = another account's pin, 409 = another device of the same account); after it a rival TAKES THE PIN OVER, and the
            // first scanner's next relay call is refused (403 `link_wrong_account`). Contract 11.8 otherwise: a committed pin is never taken.
            let window = pin_window;
            if let Some((pu, pd)) = sess.scan.clone() {
                if pd != dev {
                    let provisional_expired = !sess.pinned && sess.scan_at.is_some_and(|t| t.elapsed() >= window);
                    if !provisional_expired {
                        return if pu != user { plain(404, "Link session not found or expired") } else { err(409, "link_already_scanning", "Another of your devices is already approving this sign-in.") };
                    }
                    sess.scan = Some((user, dev));
                    sess.scan_at = Some(Instant::now());
                    sess.pinned = false;
                }
            } else {
                sess.scan = Some((user, dev));
                sess.scan_at = Some(Instant::now());
            }
            let label = label_lie.unwrap_or_else(|| sess.label.clone());
            let ik = key_lie.or_else(|| sess.identity_key.clone());
            (200, json!({ "v": 2, "device_label": label, "platform": sess.platform, "expires_in_s": 100, "requires_code": false, "requires_2fa": null,
                "identity_key_pub_b64": ik, "near": true, "requires_proximity": true }))
        }
        ("POST", ["link", "sessions", id, "approve"]) => {
            st.count("approve");
            let (user, dev) = match st.auth(h) { Ok(x) => x, Err(e) => return e };
            if st.live(id).is_none() { return plain(404, "Link session not found or expired"); }
            let sess = st.sessions.get(*id).unwrap().clone();
            if sess.expected.as_ref().is_some_and(|(u, _)| *u != user) { return plain(404, "Link session not found or expired"); }
            if sess.expected.as_ref().is_some_and(|(_, d)| *d != dev) { return err(403, "link_wrong_account", "Only the device that is showing this code can approve it."); }
            if sess.expected.is_none() {
                match &sess.scan {
                    None => return err(403, "link_not_scanned", "Scan the code on the new device first."),
                    Some((u, _)) if *u != user => return plain(404, "Link session not found or expired"),
                    Some((_, d)) if *d != dev => return err(403, "link_wrong_account", "Only the device that scanned this code can approve it."),
                    _ => {}
                }
            }
            let prox = body.get("proximity").and_then(Value::as_str);
            if !sess.near { return err(400, "link_proximity_unsupported", "This sign-in was not opened as a proximity sign-in."); }
            let Some(prox) = prox.filter(|p| *p == "ble" || *p == "lan") else { return err(400, "link_proximity_required", "This sign-in needs a proximity approval.") };
            let device = st.devices.get(&dev).unwrap().clone();
            let (sig, ts) = (s("approver_sig_b64"), body.get("approver_ts").and_then(Value::as_i64));
            let msg = format!("cipherline-link-approve:v2:{user}:{dev}:{id}:{}:{prox}:{}", sess.identity_key.clone().unwrap_or_default(), ts.unwrap_or(0));
            let ok = matches!((&sig, ts), (Some(sg), Some(t)) if verify_v2(&device.identity_pub_b64, &msg, sg, t));
            if !ok { return st.fail_attempt(id, "link_proximity_bad_signature", "This approval was not signed by this device for this sign-in."); }
            if st.sessions.get(*id).unwrap().decision.is_some() { return plain(409, "This code has already been used"); }
            let mut raw = [0u8; 32];
            rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut raw);
            let claim = cl_crypto::encoding::b64_nopad(&raw).replace('+', "-").replace('/', "_");
            let sess = st.sessions.get_mut(*id).unwrap();
            sess.decision = Some(Decision::Approve { device_id: dev.clone(), user_id: user.clone(), claim_hash: hexh(&claim), proximity: prox.to_owned() });
            st.drop_near_state(id, false);
            (200, json!({ "v": 2, "claim_secret": claim, "user_id": user, "approved_by_device_id": dev, "approved_by_device_name": device.name }))
        }
        ("POST", ["link", "sessions", id, "grant"]) => {
            st.count("grant");
            let (_, dev) = match st.auth(h) { Ok(x) => x, Err(e) => return e };
            if st.live(id).is_none() { return plain(404, "Link session not found or expired"); }
            let sess = st.sessions.get_mut(*id).unwrap();
            match &sess.decision {
                Some(Decision::Approve { device_id, .. }) if *device_id == dev => {}
                Some(Decision::Approve { .. }) => return plain(403, "Only the approving device may deliver the grant"),
                Some(_) => return plain(409, "Link session was declined"),
                None => return plain(409, "Link session has not been approved"),
            }
            if sess.envelope.is_some() { return plain(409, "A grant has already been delivered for this session"); }
            let Some(env) = s("envelope_b64").filter(|e| !e.is_empty() && e.len() <= 8192) else { return plain(400, "envelope_b64 is required") };
            sess.envelope = Some(env);
            (200, json!({ "success": true }))
        }
        ("POST", ["link", "sessions", id, "deny"]) => {
            st.count("deny");
            let (user, _) = match st.auth(h) { Ok(x) => x, Err(e) => return e };
            if st.live(id).is_none() { return plain(404, "Link session not found or expired"); }
            let sess = st.sessions.get_mut(*id).unwrap();
            if sess.expected.as_ref().is_some_and(|(u, _)| *u != user) { return plain(404, "Link session not found or expired"); }
            if sess.decision.is_some() { return plain(409, "This code has already been used"); }
            sess.decision = Some(Decision::Deny { locked: false });
            st.drop_near_state(id, true);
            (200, json!({ "success": true }))
        }
        ("POST", ["link", "sessions", id, "claim"]) => {
            st.count("claim");
            if st.live(id).is_none() { return plain(404, "Link session not found or expired"); }
            let sess = st.sessions.get(*id).unwrap().clone();
            let Some(Decision::Approve { claim_hash, user_id, proximity, .. }) = sess.decision.clone() else { return plain(409, "Link session has not been approved") };
            let Some(secret) = s("claim_secret") else { return plain(400, "claim_secret required") };
            if hexh(&secret) != claim_hash {
                let n = { let x = st.sessions.get_mut(*id).unwrap(); x.attempts += 1; x.attempts };
                if n >= 5 { st.sessions.remove(*id); }
                return plain(403, "Claim secret does not match this session");
            }
            if sess.claimed { return plain(409, "This session has already been claimed"); }
            st.sessions.get_mut(*id).unwrap().claimed = true;
            st.drop_near_state(id, true);
            st.approvals.push(format!("link_{proximity}"));
            let (access, refresh) = (format!("access-{seq}"), format!("refresh-{seq}"));
            st.minted_refresh.push(refresh.clone());
            st.tokens.insert(access.clone(), user_id.clone());
            st.minted.push((access.clone(), user_id.clone()));
            (200, json!({ "access_token": access, "refresh_token": refresh, "user_id": user_id }))
        }
        ("POST", ["auth", "logout"]) => {
            st.count("logout");
            if let Some(r) = s("refresh_token") { st.revoked.push(r); }
            (200, json!({ "success": true }))
        }
        ("DELETE", ["link", "sessions", id]) => {
            st.count("destroy");
            st.sessions.remove(*id);
            (200, json!({ "success": true }))
        }
        ("POST", ["link", "invites"]) => {
            st.count("invite_create");
            let (user, dev) = match st.auth(h) { Ok(x) => x, Err(e) => return e };
            let id = id22(seq);
            st.invites.insert(id.clone(), Invite { owner_user: user, owner_device: dev, created: Instant::now() });
            (200, json!({ "invite_id": id, "ttl_s": st.ttl.as_secs(), "expires_at": "x" }))
        }
        ("GET", ["link", "invites", id]) => {
            st.count("invite_poll");
            let (user, dev) = match st.auth(h) { Ok(x) => x, Err(e) => return e };
            let inv = st.invites.get(*id).cloned();
            let sess = st.sessions.get(*id).cloned();
            let owner_ok = inv.as_ref().map(|i| i.owner_user == user && i.owner_device == dev).or_else(|| sess.as_ref().and_then(|x| x.expected.as_ref().map(|(u, d)| *u == user && *d == dev))).unwrap_or(false);
            if !owner_ok { return plain(404, "Invite not found or expired"); }
            let Some(sess) = sess.filter(|x| x.created.elapsed() < st.ttl) else {
                return match inv { Some(i) if i.created.elapsed() < st.ttl => (200, json!({ "state": "open", "expires_in_s": 100 })), _ => (200, json!({ "state": "expired" })) };
            };
            let joined = json!({ "device_label": sess.label, "platform": sess.platform, "ek_pub_b64": sess.ek_pub_b64, "identity_key_pub_b64": sess.identity_key, "near": true });
            let mut v = match &sess.decision {
                None => json!({ "state": "joined", "expires_in_s": 100, "requires_2fa": null }),
                Some(Decision::Deny { locked }) => json!({ "state": "denied", "reason": if *locked { "locked" } else { "" } }),
                Some(_) if sess.claimed => json!({ "state": "claimed" }),
                Some(_) => json!({ "state": if sess.envelope.is_some() { "granted" } else { "approving" } }),
            };
            for (k, val) in joined.as_object().unwrap() { v[k] = val.clone(); }
            (200, v)
        }
        ("POST", ["link", "invites", id, "join"]) => {
            st.count("join");
            let Some(inv) = st.invites.get(*id).cloned().filter(|i| i.created.elapsed() < st.ttl) else { return plain(404, "Invite not found or expired") };
            let near = body.get("near").and_then(Value::as_bool) == Some(true);
            if !near { return plain(400, "the fake serves near sessions only"); }
            if !st.near_enabled { return err(400, "link_near_disabled", "Proximity sign-in is not enabled on this server."); }
            if body.get("code").is_some() { return plain(400, "a near session has no six-digit code"); }
            let Some(ek) = s("ek_pub_b64").and_then(|k| canon_key(&k, 32)) else { return plain(400, "ek_pub_b64 must decode to exactly 32 bytes") };
            let Some(idk) = s("identity_key_pub_b64").and_then(|k| canon_key(&k, 32)) else { return plain(400, "identity_key_pub_b64 is required for a near session") };
            let Some(ra) = s("relay_auth_b64").and_then(|r| canon_relay_auth(&r)) else { return plain(400, "relay_auth_b64 must be the base64 of a 32-byte hash"); };
            if st.live(id).is_some() { return plain(409, "This code is already in use by another device. Show a new code on the signed-in device."); }
            st.sessions.insert((*id).to_owned(), Session {
                near: true, ek_pub_b64: ek, label: s("device_label").unwrap_or_else(|| "Unknown device".into()), platform: s("platform"), identity_key: Some(idk),
                created: Instant::now(), scan: None, decision: None, envelope: None, claimed: false, attempts: 0,
                expected: Some((inv.owner_user, inv.owner_device)), near_code_hash: None, relay_a: vec![], relay_n: vec![], relay_auth: Some(ra), scan_at: None, pinned: false,
            });
            (201, json!({ "link_id": id, "ttl_s": st.ttl.as_secs(), "expires_at": "x" }))
        }
        ("POST", ["link", "near", "lookup"]) => {
            st.count("lookup");
            if !st.near_enabled { return plain(404, "Not Found"); }
            let (user, dev) = match st.auth(h) { Ok(x) => x, Err(e) => return e };
            let Some(hash) = s("code_hash").filter(|x| x.len() == 64 && x.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) else { return plain(400, "code_hash must be 64 lowercase hex characters") };
            let ip = hexh("near-ip:127.0.0.1");
            let axes = [(format!("dev:{dev}"), 5u32), (format!("usr:{user}"), 15), (format!("ip:{ip}"), 30)];
            if axes.iter().any(|(k, max)| st.misses.get(k).copied().unwrap_or(0) >= *max) {
                return (429, json!({ "error": "link_near_locked", "message": "Too many wrong codes. Try again in a few minutes.", "retry_after_s": 600 }));
            }
            let id = st.codes.get(&hash).cloned();
            let live = id.as_ref().and_then(|i| st.live(i)).filter(|x| x.near && x.decision.is_none() && x.expected.as_ref().is_none_or(|(u, _)| *u == user)).cloned();
            match (id, live) {
                (Some(id), Some(sess)) => (200, json!({ "link_id": id, "ek_pub_b64": sess.ek_pub_b64, "expires_in_s": st.ttl_left(&id) })),
                _ => {
                    for (k, _) in &axes { *st.misses.entry(k.clone()).or_default() += 1; }
                    err(404, "link_near_code_unknown", "No sign-in is showing that code.")
                }
            }
        }
        ("POST", ["link", "sessions", id, "relay"]) | ("GET", ["link", "sessions", id, "relay"]) => {
            let is_post = method == "POST";
            st.count(if is_post { "relay_post" } else { "relay_get" });
            if !st.near_enabled { return plain(404, "Not Found"); }
            let side = if is_post { s("from") } else { query.get("as").map(|x| (*x).to_owned()) };
            let Some(side) = side.filter(|x| x == "a" || x == "n") else { return plain(400, "from/as must be a or n") };
            let gone = || plain(404, "Link session not found or expired");
            let mut auth_dev = None;
            if side == "a" {
                if h.get("authorization").is_none() { return plain(401, "Missing Authorization header"); }
                auth_dev = Some(match st.auth(h) { Ok(x) => x, Err(e) => return e });
            }
            let Some(sess) = st.live(id).cloned() else { return gone() };
            if !sess.near { return gone(); }
            if matches!(sess.decision, Some(Decision::Deny { .. })) || (sess.decision.is_some() && sess.claimed) { return gone(); }
            if let Some((user, dev)) = &auth_dev {
                if let Some((eu, ed)) = &sess.expected {
                    if eu != user { return gone(); }
                    if ed != dev { return err(403, "link_wrong_account", "Only the device that is showing this code can use it."); }
                } else {
                    match &sess.scan {
                        None => return err(403, "link_not_scanned", "Scan the code on the new device first."),
                        Some((u, _)) if u != user => return gone(),
                        Some((_, d)) if d != dev => return err(403, "link_wrong_account", "Only the device that scanned this code can use it."),
                        _ => {}
                    }
                }
            }
            if is_post && side == "a" && st.fail_a_posts > 0 { st.fail_a_posts -= 1; return plain(503, "Service Unavailable"); }
            if is_post {
                // F5: side n proves it created the session. Missing / wrong / malformed: the same 404 as an unknown session.
                if side == "n" {
                    let ok = match (&sess.relay_auth, s("auth_b64").and_then(|a| cl_crypto::encoding::from_b64(&a).ok()).filter(|r| r.len() == 32)) {
                        (Some(want), Some(raw)) => {
                            let got = cl_crypto::encoding::b64(&Sha256::digest(&raw));
                            got.len() == want.len() && got.bytes().zip(want.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0 // the real server compares in constant time
                        }
                        _ => false,
                    };
                    if !ok { st.relay_auth_refused += 1; return gone(); }
                }
                let (Some(seq_in), Some(b)) = (body.get("seq").and_then(Value::as_u64), s("body_b64")) else { return plain(400, "seq and body_b64 required") };
                if !(1..=2_147_483_647).contains(&seq_in) { return plain(400, "seq must be an integer >= 1"); }
                if !body_ok(&b) { return plain(400, "body_b64 must be 1-2048 base64 characters"); }
                let sess = st.sessions.get_mut(*id).unwrap();
                let list = if side == "a" { &mut sess.relay_a } else { &mut sess.relay_n };
                // F5: a sender cannot burn the 32-message window by posting a huge seq: at most `count + 8`.
                if seq_in > list.len() as u64 + 8 { return plain(400, "seq is too far ahead of the messages already posted"); }
                if list.len() >= 32 { return err(409, "link_relay_full", "This sign-in has used up its message allowance. Show a new code."); }
                if list.last().is_some_and(|(l, _)| *l >= seq_in) { return err(409, "link_relay_seq", "seq must be greater than the last message you sent."); }
                list.push((seq_in, b));
                let count = list.len();
                if side == "a" { sess.pinned = true; } // v14: the approver's first relay post commits the pin
                (200, json!({ "success": true, "count": count }))
            } else {
                let after: u64 = match query.get("after") { None => 0, Some(a) => match a.parse() { Ok(v) => v, Err(_) => return plain(400, "after must be a non-negative integer") } };
                let theirs = if side == "a" { &sess.relay_n } else { &sess.relay_a };
                let msgs: Vec<Value> = theirs.iter().filter(|(sq, _)| *sq > after).map(|(sq, b)| json!({ "seq": sq, "body_b64": b })).collect();
                (200, json!({ "messages": msgs, "expires_in_s": st.ttl_left(id) }))
            }
        }
        _ => auth::route(st, method, &parts, h, body).unwrap_or_else(|| plain(404, "Not Found")),
    }
}

impl FakeServer {
    /// Start on an ephemeral loopback port. `ttl` is the session lifetime (the real one is 120 s).
    pub async fn start(near_enabled: bool, ttl: Duration) -> FakeServer {
        let state = Arc::new(Mutex::new(State { near_enabled, ttl, pin_window: Duration::from_secs(10), ..Default::default() }));
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        Self::serve(l, state.clone());
        FakeServer { port, state }
    }

    /// Start on a fixed address (cl-cli's `near-fake-server`).
    pub async fn start_on(addr: &str, near_enabled: bool, ttl: Duration) -> std::io::Result<FakeServer> {
        let state = Arc::new(Mutex::new(State { near_enabled, ttl, pin_window: Duration::from_secs(10), ..Default::default() }));
        let l = TcpListener::bind(addr).await?;
        let port = l.local_addr()?.port();
        Self::serve(l, state.clone());
        Ok(FakeServer { port, state })
    }

    fn serve(l: TcpListener, st2: Arc<Mutex<State>>) {
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = l.accept().await else { break };
                let st = st2.clone();
                tokio::spawn(async move {
                    let mut buf: Vec<u8> = Vec::new();
                    loop {
                        let head_end = loop {
                            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i + 4; }
                            let mut tmp = [0u8; 16384];
                            match sock.read(&mut tmp).await { Ok(0) | Err(_) => return, Ok(n) => buf.extend_from_slice(&tmp[..n]) }
                        };
                        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                        let mut lines = head.lines();
                        let mut rl = lines.next().unwrap().split(' ');
                        let (method, path) = (rl.next().unwrap().to_owned(), rl.next().unwrap().to_owned());
                        let headers: HashMap<String, String> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned())).collect();
                        let len = headers.get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                        while buf.len() < head_end + len {
                            let mut tmp = [0u8; 65536];
                            match sock.read(&mut tmp).await { Ok(0) | Err(_) => return, Ok(n) => buf.extend_from_slice(&tmp[..n]) }
                        }
                        let body: Value = serde_json::from_slice(&buf[head_end..head_end + len]).unwrap_or(Value::Null);
                        buf.drain(..head_end + len);
                        let (code, val) = {
                            let mut g = st.lock().unwrap();
                            if g.drop_next > 0 { g.drop_next -= 1; return; }
                            route(&mut g, &method, &path, &headers, &body)
                        };
                        let text = val.to_string();
                        let resp = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}", text.len());
                        if sock.write_all(resp.as_bytes()).await.is_err() { return; }
                    }
                });
            }
        });
    }

    pub fn base_url(&self) -> String { format!("http://127.0.0.1:{}/v1", self.port) }
    pub fn ws_url(&self) -> String { format!("ws://127.0.0.1:{}/v1/ws", self.port) }

    /// Register an approved device and mint its bearer token.
    pub fn add_device(&self, user_id: &str, device_id: &str, identity_pub_b64: &str, name: &str) -> String {
        let mut g = self.state.lock().unwrap();
        g.devices.insert(device_id.to_owned(), DeviceRow { user_id: user_id.to_owned(), identity_pub_b64: identity_pub_b64.to_owned(), name: name.to_owned(), approved: true });
        let tok = format!("tok-{device_id}");
        g.tokens.insert(tok.clone(), user_id.to_owned());
        g.bound.insert(tok.clone(), device_id.to_owned());
        tok
    }

    /// Change the session lifetime of EVERY session, live ones included (the real server extends a session on relay activity, contract 11.7).
    pub fn set_ttl(&self, ttl: Duration) { self.state.lock().unwrap().ttl = ttl; }
    pub fn hits(&self, name: &str) -> usize { self.state.lock().unwrap().hits.iter().filter(|(n, _)| n == name).count() }
    pub fn max_in_window(&self, name: &str, window: Duration) -> usize {
        let g = self.state.lock().unwrap();
        let ts: Vec<Instant> = g.hits.iter().filter(|(n, _)| n == name).map(|(_, t)| *t).collect();
        ts.iter().map(|t| ts.iter().filter(|u| **u >= *t && u.duration_since(*t) < window).count()).max().unwrap_or(0)
    }
    pub fn approvals(&self) -> Vec<String> { self.state.lock().unwrap().approvals.clone() }
    /// Refresh tokens the claim minted, and the ones the client revoked with `POST /auth/logout`.
    pub fn minted_refresh(&self) -> Vec<String> { self.state.lock().unwrap().minted_refresh.clone() }
    pub fn revoked(&self) -> Vec<String> { self.state.lock().unwrap().revoked.clone() }
    /// Make the server lie at scan: a different identity key (F4) and / or a different label (L2).
    pub fn lie_at_scan(&self, identity_key_b64: Option<&str>, label: Option<&str>) {
        let mut g = self.state.lock().unwrap();
        g.scan_identity_override = identity_key_b64.map(str::to_owned);
        g.scan_label_override = label.map(str::to_owned);
    }
    /// The relay-auth hash the server holds for a session (F5).
    pub fn relay_auth_of(&self, link_id: &str) -> Option<String> { self.state.lock().unwrap().sessions.get(link_id).and_then(|s| s.relay_auth.clone()) }
    pub fn fail_auth_me(&self, on: bool) { self.state.lock().unwrap().me_fails = on; }
    pub fn relay_auth_refused(&self) -> u32 { self.state.lock().unwrap().relay_auth_refused }
    /// Server v14 session binding: with it on, a device route answers `403 device_session_required` unless the session registered that device.
    pub fn set_bind_enforce(&self, on: bool) { self.state.lock().unwrap().bind_enforce = on; }
    /// Forget which session registered which device (as if the server restarted / the tokens predate the binding).
    pub fn unbind_sessions(&self) { self.state.lock().unwrap().bound.clear(); }
    pub fn device_session_refusals(&self) -> u32 { self.state.lock().unwrap().device_session_refusals }
    pub fn fail_a_posts(&self, n: u32) { self.state.lock().unwrap().fail_a_posts = n; }
    pub fn set_pin_window(&self, d: Duration) { self.state.lock().unwrap().pin_window = d; }
    pub fn set_near_enabled(&self, on: bool) { self.state.lock().unwrap().near_enabled = on; }
    pub fn drop_next(&self, n: u32) { self.state.lock().unwrap().drop_next = n; }
    pub fn session_count(&self) -> usize { self.state.lock().unwrap().sessions.len() }
    /// The sign-in / passkey / recovery half of the fake (`fake/auth.rs`).
    pub fn auth<R>(&self, f: impl FnOnce(&mut AuthState) -> R) -> R { f(&mut self.state.lock().unwrap().auth) }
}

/// cl-cli's `near-fake-enroll`: give this home a device identity and (unless `provision_only`) register it with the fake as an
/// approved device of `user_id`, persisting the token so the next cl-cli process starts signed in. A new device that will receive a
/// history is only provisioned (`provision_only`): it needs the account and device ids to apply what arrives.
pub async fn enrol(engine: &crate::engine::Engine, user_id: &str, device_id: &str, provision_only: bool) -> crate::Result<()> {
    use crate::engine::keys as k;
    let cand = crate::account::Candidate::generate();
    engine.install_candidate(&cand)?;
    engine.with_store(|s| -> cl_store::Result<()> {
        cl_store::repo::meta_set(s.conn(), k::USER_ID, user_id)?;
        cl_store::repo::meta_set(s.conn(), k::DEVICE_ID, device_id)
    })?;
    if provision_only { return Ok(()); }
    let r: Value = engine.api.request(cl_net::reqwest::Method::POST, "/__test/add_device",
        Some(&json!({ "user_id": user_id, "device_id": device_id, "identity_pub_b64": cand.pub_b64(), "name": "cl-cli approver" })), false).await?;
    let tok = r.get("access_token").and_then(Value::as_str).unwrap_or_default().to_owned();
    engine.with_store(|s| -> cl_store::Result<()> {
        cl_store::repo::meta_set(s.conn(), k::ACCESS, &tok)?;
        cl_store::repo::meta_set(s.conn(), k::REFRESH, "r")
    })?;
    Ok(())
}
