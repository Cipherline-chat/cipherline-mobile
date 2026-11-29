//! TEST / DEV TOOL ONLY: the passkey, sign-in and recovery routes of the in-process fake server, derived from the monorepo branch `near-api-v11`
//! (`apps/api/src/passkeys`, `devices/devices.service.ts`, `auth/auth.service.ts`). Compiled only for `cargo test` and with `near-loopback`.
//!
//! MIRRORED: the routes, status codes and error codes of `/auth/passkeys/*`; challenge rules (single use, 120 s, bound to purpose; registration also to
//! session and device); a REAL WebAuthn verification (origin, rpIdHash, user-verified flag, EdDSA signature over `authData || SHA-256(clientDataJSON)`,
//! counter regression flags the credential, user handle must be the account's); the `/devices/register` decision table under
//! `DEVICE_APPROVAL_REQUIRED=enforce` (first device, passkey = approved at once, authenticator / backup code = recovery wait or the idle shortcut, anything
//! else = an ordinary pending request); the recovery wait executed lazily on the waiting device's poll, cancelled by a sign of life; Deny (`cancel-reset`,
//! signed by an approved device) with the cooldown; `reset-request` refusals; `GET /devices/pending` with the `recovery` flag; the `device:recovery_*` events
//! (recorded in [`AuthState::events`], not sent over a socket); the `/auth/me` recovery fields.
//!
//! FAKED / NOT MIRRORED: TOTP is not computed (the account has ONE accepted code, and one backup code); the emailed code is a fixed value; passwords are compared
//! as plain text; the registration proof signature is not verified; the step-up budget (5 per 15 min) is a counter without a clock; throttle buckets, attestation and
//! version guards, e-mails and push wakes; session lifetimes and refresh (`/auth/refresh` always says the session is over); only EdDSA credentials are accepted
//! (the server's library accepts more, real platforms use ES256).
use std::collections::HashMap;

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::soft::{b64u, unb64u, Cbor};
use super::{err, plain, verify_v2, DeviceRow, State};
use cl_crypto::time::to_iso;
use cl_net::api::now_ms;

#[derive(Clone, Debug)]
pub struct Account { pub user_id: String, pub username: String, pub email: String, pub password: String, pub totp_code: Option<String>, pub backup_code: Option<String>, pub email_verified: bool }

#[derive(Clone, Debug)]
struct Sess { factor: &'static str }

#[derive(Clone, Debug)]
struct Chal { purpose: &'static str, challenge: String, user: Option<String>, unknown: bool, sid: Option<String>, dev: Option<String>, handle: Option<String>, exp_ms: i64 }

#[derive(Clone, Debug)]
struct Pk { id: String, user: String, cred_id: String, x: [u8; 32], counter: u32, handle: String, label: String, created_ms: i64, last_used_ms: Option<i64>, flagged: bool }

#[derive(Clone, Debug)]
struct Dx { user: String, name: String, platform: String, key: String, nonce: String, created_ms: i64, expires_ms: i64, due_ms: Option<i64>, method: String, recovery: bool, stopped: bool }

pub struct AuthState {
    /// `DEVICE_APPROVAL_REQUIRED=enforce` (default here). Otherwise every new device is approved as `legacy`.
    pub enforce: bool,
    /// `PASSKEYS_ENABLED`. Off: every `/auth/passkeys/*` route answers 404.
    pub passkeys_enabled: bool,
    /// `RECOVERY_FACTOR_REQUIRED`.
    pub factor_required: bool,
    /// `RECOVERY_WAIT_HOURS`, in ms (tests use seconds).
    pub recovery_wait_ms: i64,
    /// `RECOVERY_DENY_COOLDOWN_HOURS`, in ms.
    pub deny_cooldown_ms: i64,
    /// No approved device was seen for `RECOVERY_IDLE_DAYS`: an authenticator recovery completes at once.
    pub idle: bool,
    /// `RECOVERY_REVOKES_OTHERS`.
    pub revokes_others: bool,
    pub accounts: HashMap<String, Account>,
    sessions: HashMap<String, Sess>,
    pending2fa: HashMap<String, String>,
    challenges: HashMap<String, Chal>,
    passkeys: Vec<Pk>,
    devs: HashMap<String, Dx>,
    revoked: Vec<(String, String, i64)>,
    last_seen: HashMap<String, i64>,
    approved_methods: HashMap<String, String>,
    /// How long a passkey challenge lives (the real server: 120 s).
    pub passkey_ttl_ms: i64,
    /// Realtime events the real server would broadcast: `(name, data)`.
    pub events: Vec<(String, Value)>,
    pub step_up_failures: u32,
    n: u64,
    /// v12 `RECOVERY_FACTOR_REQUIRED_FROM` (ISO date) on `/auth/me`.
    pub required_from: Option<String>,
    /// v12: a revoked request's session dies with it (the real server's behaviour): its approval poll answers 401 and the device reads
    /// `POST /devices/:id/outcome`. Off by default so the older tests keep reading `status: revoked` from the poll.
    pub deny_kills_session: bool,
    /// v12 outcome records: device id -> (nonce, status, code, denied_until ms).
    outcomes: HashMap<String, (String, String, Option<String>, Option<i64>)>,
    /// v14 `RECOVERY_NEW_PASSKEY_HOURS` in ms (0 = off, the default here so older tests keep their meaning): a passkey younger than this that signs
    /// in on a NEW device opens a recovery wait (`approval_method recovery_passkey`) instead of approving at once.
    pub new_passkey_ms: i64,
    /// v14 `RECOVERY_MAX_OPENS_PER_DAY` (the server's default 3) and the opens so far (user, at ms).
    pub max_opens: u32,
    opens: Vec<(String, i64)>,
}

impl Default for AuthState {
    fn default() -> Self {
        Self { enforce: true, passkeys_enabled: true, factor_required: false, recovery_wait_ms: 24 * 3_600_000, deny_cooldown_ms: 24 * 3_600_000, idle: false, revokes_others: false,
            accounts: HashMap::new(), sessions: HashMap::new(), pending2fa: HashMap::new(), challenges: HashMap::new(), passkeys: vec![], devs: HashMap::new(), revoked: vec![],
            last_seen: HashMap::new(), approved_methods: HashMap::new(), passkey_ttl_ms: 120_000, events: vec![], step_up_failures: 0, n: 0,
            required_from: None, deny_kills_session: false, outcomes: HashMap::new(), new_passkey_ms: 0, max_opens: 3, opens: vec![] }
    }
}

pub const EMAIL_CODE: &str = "424242";

impl AuthState {
    fn next(&mut self) -> u64 { self.n += 1; self.n }
    /// A sign of life from an approved device (`last_seen_at`): cancels a due recovery.
    pub fn touch(&mut self, device_id: &str) { self.last_seen.insert(device_id.to_owned(), now_ms() + 1); }
    pub fn add_account(&mut self, a: Account) { self.accounts.insert(a.user_id.clone(), a); }
    pub fn passkey_count(&self, user: &str) -> usize { self.passkeys.iter().filter(|p| p.user == user).count() }
    pub fn flag_passkeys(&mut self, user: &str) { for p in self.passkeys.iter_mut().filter(|p| p.user == user) { p.flagged = true; } }
    /// How the server recorded each approved device's approval (`passkey`, `recovery_wait`, `recovery_idle`, `first`, ...).
    pub fn approval_method(&self, device_id: &str) -> Option<String> { self.approved_methods.get(device_id).cloned() }
    /// Forget every open passkey challenge (the server restarted, or 120 s passed).
    pub fn drop_challenges(&mut self) { self.challenges.clear(); }
    /// The login sessions of `/auth/login` lapse (the pending 2FA tokens are gone).
    pub fn forget_login_sessions(&mut self) { self.pending2fa.clear(); }
    /// Every pending request has passed its expiry.
    pub fn expire_pending(&mut self) { for d in self.devs.values_mut() { d.expires_ms = 1; } }
    pub fn pending_count(&self) -> usize { self.devs.len() }
    pub fn event_names(&self) -> Vec<String> { self.events.iter().map(|(n, _)| n.clone()).collect() }
}

fn bearer(st: &State, h: &HashMap<String, String>) -> Result<(String, String), (u16, Value)> {
    let tok = h.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).ok_or_else(|| plain(401, "Missing Authorization header"))?;
    let user = st.tokens.get(tok).cloned().ok_or_else(|| plain(401, "Unauthorized"))?;
    Ok((user, tok.to_owned()))
}

fn mint(st: &mut State, user: &str, factor: &'static str) -> (String, String) {
    let n = st.auth.next();
    let (a, r) = (format!("tok-login-{n}"), format!("ref-login-{n}"));
    st.tokens.insert(a.clone(), user.to_owned());
    st.auth.sessions.insert(a.clone(), Sess { factor });
    (a, r)
}

fn session_body(a: &Account, tok: &str, refresh: &str) -> Value {
    json!({ "status": "ok", "user_id": a.user_id, "access_token": tok, "refresh_token": refresh, "username": a.username })
}

fn approved_count(st: &State, user: &str) -> usize { st.devices.values().filter(|d| d.user_id == user && d.approved).count() }

fn has_authenticator(a: &Account) -> bool { a.totp_code.is_some() }

fn view(p: &Pk) -> Value {
    json!({ "id": p.id, "label": p.label, "created_at": to_iso(p.created_ms), "last_used_at": p.last_used_ms.map(to_iso), "device_type": "singleDevice", "backed_up": false, "transports": ["internal"], "flagged": p.flagged })
}

/// `/auth/me` additions (`recoveryFactorSummary`).
pub(super) fn me_extra(st: &State, user: &str, mut base: Value) -> Value {
    let Some(a) = st.auth.accounts.get(user) else { return base };
    let mut factors = vec![];
    if has_authenticator(a) { factors.push("authenticator"); }
    if st.auth.passkeys_enabled && st.auth.passkeys.iter().any(|p| p.user == user && !p.flagged) { factors.push("passkey"); }
    base["has_recovery_factor"] = json!(!factors.is_empty());
    base["recovery_factors"] = json!(factors);
    base["passkeys_enabled"] = json!(st.auth.passkeys_enabled);
    base["recovery_factor_required"] = json!(st.auth.factor_required);
    base["has_passkey"] = json!(factors.contains(&"passkey"));
    base["has_authenticator"] = json!(factors.contains(&"authenticator"));
    base["recovery_factor_required_from"] = json!(st.auth.required_from);
    base["username"] = json!(a.username);
    base
}

fn find_account<'a>(st: &'a State, body: &Value) -> Option<&'a Account> {
    let pw_user = body.get("username").and_then(Value::as_str).map(str::to_lowercase);
    let email = body.get("email").and_then(Value::as_str).map(str::to_lowercase);
    st.auth.accounts.values().find(|a| Some(a.username.to_lowercase()) == pw_user || Some(a.email.to_lowercase()) == email)
}

fn dev_view(id: &str, d: &Dx) -> Value {
    json!({ "device_id": id, "device_name": d.name, "platform": d.platform, "identity_key_pub_b64": d.key, "nonce_b64": d.nonce, "requested_at": to_iso(d.created_ms),
            "expires_at": to_iso(d.expires_ms), "reset_due_at": d.due_ms.map(to_iso), "recovery": d.recovery })
}

fn denied_recently(st: &State, user: &str) -> bool {
    st.auth.revoked.iter().any(|(u, m, at)| u == user && m == "denied_recovery" && *at >= now_ms() - st.auth.deny_cooldown_ms)
}

/// Revoke a pending device row (what `revokeRow` does).
fn revoke(st: &mut State, id: &str, how: &str) {
    if let Some(d) = st.auth.devs.remove(id) {
        st.auth.revoked.push((d.user.clone(), how.to_owned(), now_ms()));
        // v12 `approval_method` marker -> the outcome route's answer.
        let (status, code, until) = match how {
            "denied_recovery" => ("denied", Some("recovery_denied".to_owned()), Some(now_ms() + st.auth.deny_cooldown_ms)),
            "denied" => ("denied", None, None),
            "expired" => ("expired", None, None),
            "cancelled_by_self" => ("cancelled", None, None),
            _ => ("revoked", None, None),
        };
        st.auth.outcomes.insert(id.to_owned(), (d.nonce.clone(), status.to_owned(), code, until));
    }
    st.devices.remove(id);
}

fn approve(st: &mut State, id: &str, method: &str) {
    if let Some(d) = st.auth.devs.remove(id) {
        st.devices.insert(id.to_owned(), DeviceRow { user_id: d.user.clone(), identity_pub_b64: d.key.clone(), name: d.name.clone(), approved: true });
        st.auth.approved_methods.insert(id.to_owned(), method.to_owned());
    }
}

fn announce_signin(st: &mut State, id: &str, user: &str, name: &str, platform: &str, method: &str) {
    let _ = user;
    st.auth.events.push(("device:recovery_signin".into(), json!({ "device_id": id, "device_name": name, "platform": platform, "method": method, "at": to_iso(now_ms()) })));
}

/// v14: this account already opened `max_opens` recoveries in the last 24 h.
fn limit_hit(st: &State, user: &str) -> bool {
    st.auth.opens.iter().filter(|(u, at)| u == user && *at >= now_ms() - 24 * 3_600_000).count() as u32 >= st.auth.max_opens
}

fn record_open(st: &mut State, user: &str) { st.auth.opens.push((user.to_owned(), now_ms())); }

fn bound_check(st: &mut State, h: &HashMap<String, String>, tok: &str) -> Result<(), (u16, Value)> {
    let dev = h.get("x-device-id").cloned().unwrap_or_default();
    st.require_bound(tok, &dev)
}

fn passkey_changed(st: &mut State, action: &str, label: &str, by: &str) {
    st.auth.events.push(("account:passkey_changed".into(), json!({ "action": action, "label": label, "by_device_id": by, "at": to_iso(now_ms()) })));
}

fn opened_recovery(d: &Dx) -> bool { d.recovery }


/// The step-up proof (`verifyStepUp`): the authenticator code (or backup code) on an account that has one, otherwise the password. Anything else: 401.
fn step_up(st: &mut State, user: &str, body: &Value) -> Result<(), (u16, Value)> {
    let Some(a) = st.auth.accounts.get(user).cloned() else { return Err(plain(401, "Verification failed.")) };
    let ok = if has_authenticator(&a) {
        let code = body.get("code").and_then(Value::as_str).unwrap_or("").trim();
        !code.is_empty() && (Some(code) == a.totp_code.as_deref() || Some(code) == a.backup_code.as_deref())
    } else {
        body.get("password").and_then(Value::as_str).is_some_and(|p| !p.is_empty() && p == a.password)
    };
    if !ok { st.auth.step_up_failures += 1; return Err(plain(401, "Verification failed.")); }
    Ok(())
}

pub(super) fn route(st: &mut State, method: &str, parts: &[&str], h: &HashMap<String, String>, body: &Value) -> Option<(u16, Value)> {
    let s = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(match (method, parts) {
        ("POST", ["auth", "login"]) => {
            st.count("login");
            let Some(a) = find_account(st, body).cloned() else { return Some(plain(401, "Invalid credentials")) };
            if s("password").as_deref() != Some(a.password.as_str()) { return Some(plain(401, "Invalid credentials")); }
            if !a.email_verified { return Some((200, json!({ "status": "verification_required", "email": a.email }))); }
            let n = st.auth.next();
            let token = format!("pending2fa-{n}");
            st.auth.pending2fa.insert(token.clone(), a.user_id.clone());
            (200, json!({ "status": "two_factor_required", "two_factor_method": if has_authenticator(&a) { "totp" } else { "email" }, "pending_2fa_token": token }))
        }
        ("POST", ["auth", "2fa", "send-email-code"]) => { st.count("send_email_code"); (200, json!({ "status": "ok" })) }
        ("POST", ["auth", "2fa", "verify"]) => {
            st.count("2fa_verify");
            let Some(user) = s("pending_2fa_token").and_then(|t| st.auth.pending2fa.get(&t).cloned()) else { return Some(plain(401, "Login session expired. Sign in again.")) };
            let a = st.auth.accounts.get(&user).cloned().unwrap();
            let code = s("code").unwrap_or_default();
            let backup = body.get("is_backup_code").and_then(Value::as_bool) == Some(true);
            let factor = if backup && Some(&code) == a.backup_code.as_ref() { "backup" }
                else if !backup && has_authenticator(&a) && Some(&code) == a.totp_code.as_ref() { "totp" }
                else if !backup && !has_authenticator(&a) && code == EMAIL_CODE { "email" }
                else { return Some(plain(401, "Invalid or expired code.")) };
            if let Some(t) = s("pending_2fa_token") { st.auth.pending2fa.remove(&t); }
            let (tok, r) = mint(st, &user, factor);
            (200, session_body(&a, &tok, &r))
        }
        ("POST", ["auth", "refresh"]) => plain(401, "Invalid or expired refresh token"),
        // Test / demo control of the fake from outside (cl-cli `near-fake-ctl`): the real server has no such route.
        ("POST", ["__test", "auth"]) => {
            if let Some(set) = body.get("set").and_then(Value::as_object) {
                let a = &mut st.auth;
                if let Some(v) = set.get("recovery_wait_ms").and_then(Value::as_i64) { a.recovery_wait_ms = v; }
                if let Some(v) = set.get("deny_cooldown_ms").and_then(Value::as_i64) { a.deny_cooldown_ms = v; }
                if let Some(v) = set.get("idle").and_then(Value::as_bool) { a.idle = v; }
                if let Some(v) = set.get("enforce").and_then(Value::as_bool) { a.enforce = v; }
                if let Some(v) = set.get("passkeys_enabled").and_then(Value::as_bool) { a.passkeys_enabled = v; }
                if let Some(v) = set.get("factor_required").and_then(Value::as_bool) { a.factor_required = v; }
                if let Some(v) = set.get("revokes_others").and_then(Value::as_bool) { a.revokes_others = v; }
                if let Some(v) = set.get("deny_kills_session").and_then(Value::as_bool) { a.deny_kills_session = v; }
                if let Some(v) = set.get("required_from") { a.required_from = v.as_str().map(str::to_owned); }
                // server v14
                if let Some(v) = set.get("new_passkey_ms").and_then(Value::as_i64) { a.new_passkey_ms = v; }
                if let Some(v) = set.get("max_opens").and_then(Value::as_u64) { a.max_opens = v as u32; }
            }
            if let Some(set) = body.get("set").and_then(Value::as_object) {
                if let Some(v) = set.get("bind_enforce").and_then(Value::as_bool) { st.bind_enforce = v; }
                if let Some(v) = set.get("pin_window_ms").and_then(Value::as_u64) { st.pin_window = std::time::Duration::from_millis(v); }
            }
            if body.get("unbind_sessions").and_then(Value::as_bool) == Some(true) { st.bound.clear(); }
            if let Some(d) = body.get("touch").and_then(Value::as_str) { st.auth.touch(d); }
            if body.get("expire_pending").and_then(Value::as_bool) == Some(true) { st.auth.expire_pending(); }
            if body.get("drop_challenges").and_then(Value::as_bool) == Some(true) { st.auth.drop_challenges(); }
            if body.get("forget_login_sessions").and_then(Value::as_bool) == Some(true) { st.auth.forget_login_sessions(); }
            let (refusals, registers) = (st.device_session_refusals, st.hits.iter().filter(|(n, _)| n == "register_device").count());
            let a = &st.auth;
            (200, json!({ "ok": true, "device_session_refusals": refusals, "register_device_calls": registers, "enforce": a.enforce, "passkeys_enabled": a.passkeys_enabled, "recovery_wait_ms": a.recovery_wait_ms, "idle": a.idle, "pending": a.pending_count(),
                "events": if body.get("events").and_then(Value::as_bool) == Some(true) { json!(a.events) } else { Value::Null } }))
        }
        ("GET", ["auth", "2fa", "totp", "status"]) => {
            let (user, _) = match bearer(st, h) { Ok(x) => x, Err(e) => return Some(e) };
            (200, json!({ "enabled": st.auth.accounts.get(&user).is_some_and(has_authenticator) }))
        }
        ("POST", ["keys", "upload_bundle"]) => { st.count("upload_bundle"); (200, json!({ "success": true })) }
        ("GET", ["devices"]) => {
            let (user, _) = match bearer(st, h) { Ok(x) => x, Err(e) => return Some(e) };
            let list: Vec<Value> = st.devices.iter().filter(|(_, d)| d.user_id == user).map(|(id, d)| json!({ "device_id": id, "device_name": d.name })).collect();
            (200, Value::Array(list))
        }
        ("POST", ["devices", "revoke-others"]) => {
            let (user, tok) = match bearer(st, h) { Ok(x) => x, Err(e) => return Some(e) };
            if let Err(e) = bound_check(st, h, &tok) { return Some(e); }
            let me = h.get("x-device-id").cloned().unwrap_or_default();
            let ids: Vec<String> = st.devices.iter().filter(|(id, d)| d.user_id == user && **id != me).map(|(id, _)| id.clone()).collect();
            for id in &ids { st.devices.remove(id); st.auth.devs.remove(id); }
            (200, json!({ "revoked": ids.len() }))
        }
        // `revokeDevice` as the account-portal form calls it (JWT only; sign-out of THIS device uses it): the row goes, with no denial marker.
        ("POST", ["devices", id, "revoke"]) => {
            let (user, tok) = match bearer(st, h) { Ok(x) => x, Err(e) => return Some(e) };
            if let Err(e) = bound_check(st, h, &tok) { return Some(e); }
            if !st.devices.get(*id).is_some_and(|d| d.user_id == user) && !st.auth.devs.get(*id).is_some_and(|d| d.user == user) { return Some(plain(404, "Device not found")); }
            revoke(st, id, "revoked");
            (200, json!({ "success": true }))
        }
        ("POST", ["devices", "register"]) => {
            let r = register(st, h, body);
            // v14: registering with a session binds that session to the device it answers with.
            if r.0 == 200 {
                if let (Some(tok), Some(id)) = (h.get("authorization").and_then(|v| v.strip_prefix("Bearer ")), r.1.get("device_id").and_then(Value::as_str)) { st.bound.insert(tok.to_owned(), id.to_owned()); }
            }
            return Some(r);
        }
        ("GET", ["devices", "pending"]) => {
            st.count("devices_pending");
            let (user, _) = match st.auth(h) { Ok(x) => x, Err(e) => return Some(e) };
            let now = now_ms();
            let rows: Vec<Value> = st.auth.devs.iter().filter(|(_, d)| d.user == user && d.expires_ms > now).map(|(id, d)| dev_view(id, d)).collect();
            (200, Value::Array(rows))
        }
        ("GET", ["devices", id, "approval"]) => {
            st.count("approval_poll");
            let (user, _) = match bearer(st, h) { Ok(x) => x, Err(e) => return Some(e) };
            let factor = h.get("authorization").and_then(|v| v.strip_prefix("Bearer ")).and_then(|t| st.auth.sessions.get(t)).map(|s| s.factor).unwrap_or("password");
            return Some(approval_status(st, &user, id, factor));
        }
        ("POST", ["devices", id, "cancel-reset"]) | ("POST", ["devices", id, "deny"]) => {
            st.count("cancel_reset");
            let (user, dev) = match st.auth(h) { Ok(x) => x, Err(e) => return Some(e) };
            let Some(d) = st.auth.devs.get(*id).cloned().filter(|d| d.user == user) else { return Some(plain(404, "Device not found or revoked")) };
            if d.expires_ms <= now_ms() { revoke(st, id, "expired"); return Some(err(404, "device_approval_expired", "This device request has expired. Ask the device to sign in again.")); }
            let (sig, ts) = (s("approver_sig_b64").unwrap_or_default(), body.get("approver_ts").and_then(Value::as_i64).unwrap_or(0));
            let approver_key = st.devices.get(&dev).map(|d| d.identity_pub_b64.clone()).unwrap_or_default();
            let msg = cl_crypto::link::approval_decision_message(&user, &dev, id, &d.key, false, ts);
            if !verify_v2(&approver_key, &msg, &sig, ts) { return Some(err(403, "device_approval_bad_signature", "This decision was not signed by an approved device on this account.")); }
            if parts[2] == "cancel-reset" && d.due_ms.is_none() { return Some(plain(400, "No device reset is scheduled for this device")); }
            let how = if opened_recovery(&d) { "denied_recovery" } else { "denied" };
            revoke(st, id, how);
            st.auth.events.push(("device:approval_resolved".into(), json!({ "device_id": id, "status": "denied", "by_device_id": dev })));
            (200, json!({ "success": true }))
        }
        // v12: the waiting device withdraws its own request (no cooldown).
        ("POST", ["devices", id, "cancel-pending"]) => {
            st.count("cancel_pending");
            let (user, _) = match bearer(st, h) { Ok(x) => x, Err(e) => return Some(e) };
            if st.auth.devs.get(*id).is_some_and(|d| d.user == user) {
                revoke(st, id, "cancelled_by_self");
                st.auth.events.push(("device:approval_resolved".into(), json!({ "device_id": id, "status": "expired", "reason": "cancelled" })));
                (200, json!({ "ok": true, "status": "cancelled" }))
            } else if st.devices.get(*id).is_some_and(|d| d.user_id == user && d.approved) {
                err(409, "device_already_approved", "This device is already approved.")
            } else { err(404, "device_not_found", "Device not found.") }
        }
        // v12: how a request ended, unauthenticated; proof = id + nonce. One uniform 404 otherwise.
        ("POST", ["devices", id, "outcome"]) => {
            st.count("outcome");
            let nonce = s("nonce_b64").unwrap_or_default();
            match st.auth.outcomes.get(*id).filter(|o| !nonce.is_empty() && o.0 == nonce) {
                Some((_, status, code, until)) => (200, json!({ "status": status, "code": code, "denied_until": until.map(to_iso) })),
                None => err(404, "outcome_unavailable", "Not found."),
            }
        }
        ("POST", ["devices", id, "reset-request"]) => {
            st.count("reset_request");
            let (user, tok) = match bearer(st, h) { Ok(x) => x, Err(e) => return Some(e) };
            let Some(mut d) = st.auth.devs.get(*id).cloned().filter(|d| d.user == user) else {
                return Some(if st.devices.get(*id).is_some_and(|d| d.user_id == user) { plain(400, "Device is already approved") } else { plain(404, "Device not found or revoked") });
            };
            if d.expires_ms <= now_ms() { revoke(st, id, "expired"); return Some(err(404, "device_approval_expired", "This device request has expired. Sign in again.")); }
            if let Some(due) = d.due_ms { return Some((200, json!({ "ok": true, "reset_due_at": to_iso(due) }))); }
            let factor = st.auth.sessions.get(&tok).map(|s| s.factor).unwrap_or("password");
            if st.auth.enforce {
                if factor == "passkey" {
                    announce_signin(st, id, &user, &d.name, &d.platform, "passkey");
                    approve(st, id, "passkey");
                    return Some((200, json!({ "ok": true, "reset_due_at": null, "status": "approved" })));
                }
                if factor != "totp" && factor != "backup" && factor != "passkey_wait" {
                    return Some(err(403, "recovery_factor_required", "Recovering this account needs your authenticator app or a passkey. Approve this device from one of your other devices instead."));
                }
                if factor != "passkey_wait" && denied_recently(st, &user) { return Some(err(403, "recovery_denied", "A recovery was recently denied from one of your devices.")); }
                if limit_hit(st, &user) { return Some(err(403, "recovery_limit", "Too many recovery requests today. Approve this device from one of your other devices, or try again tomorrow.")); }
                if factor != "passkey_wait" && st.auth.idle {
                    announce_signin(st, id, &user, &d.name, &d.platform, "authenticator_idle");
                    approve(st, id, "recovery_idle");
                    return Some((200, json!({ "ok": true, "reset_due_at": null, "status": "approved" })));
                }
                let due = now_ms() + st.auth.recovery_wait_ms;
                (d.due_ms, d.recovery, d.method, d.expires_ms) = (Some(due), true, if factor == "passkey_wait" { "recovery_passkey".to_owned() } else { format!("recovery_{factor}") }, due + st.auth.recovery_wait_ms);
                record_open(st, &user);
                d.stopped = false;
                st.auth.devs.insert(id.to_string(), d.clone());
                st.auth.events.push(("device:recovery_pending".into(), dev_view(id, &d)));
                return Some((200, json!({ "ok": true, "reset_due_at": to_iso(due) })));
            }
            let due = now_ms() + st.auth.recovery_wait_ms;
            d.due_ms = Some(due);
            d.expires_ms = due + 3_600_000;
            st.auth.devs.insert(id.to_string(), d);
            (200, json!({ "ok": true, "reset_due_at": to_iso(due) }))
        }
        // ── passkeys ──
        ("POST" | "GET" | "PATCH" | "DELETE", ["auth", "passkeys", ..]) => return Some(passkeys(st, method, parts, h, body)),
        _ => return None,
    })
}

fn register(st: &mut State, h: &HashMap<String, String>, body: &Value) -> (u16, Value) {
    st.count("register_device");
    let (user, tok) = match bearer(st, h) { Ok(x) => x, Err(e) => return e };
    let s = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_owned);
    let (name, platform) = (s("device_name").unwrap_or_default(), s("platform").unwrap_or_default());
    let key = s("identity_key_pub_b64");
    // (a) the same key again: reuse
    if let Some(k) = &key {
        if let Some((id, d)) = st.auth.devs.iter().find(|(_, d)| d.user == user && &d.key == k) { return (200, pending_body(id, d)); }
        if let Some((id, _)) = st.devices.iter().find(|(_, d)| d.user_id == user && &d.identity_pub_b64 == k) { return (200, json!({ "device_id": id, "requires_pairing": false })); }
    }
    let n = st.auth.next();
    let id = format!("dev-reg-{n}");
    let first = approved_count(st, &user) == 0;
    let factor = st.auth.sessions.get(&tok).map(|s| s.factor).unwrap_or("password");
    let key_s = key.clone().unwrap_or_default();
    let approved = |st: &mut State, method: &str, announce: Option<&str>| {
        st.devices.insert(id.clone(), DeviceRow { user_id: user.clone(), identity_pub_b64: key_s.clone(), name: name.clone(), approved: true });
        st.auth.approved_methods.insert(id.clone(), method.to_owned());
        if let Some(m) = announce { announce_signin(st, &id, &user, &name, &platform, m); }
        (200, json!({ "device_id": id, "requires_pairing": false }))
    };
    if !st.auth.enforce { return approved(st, "legacy", None); }
    if first { return approved(st, "first", None); }
    if key.is_none() { return plain(400, "Device identity proof is required to add a device to this account. Please update Cipherline."); }
    if factor == "passkey" { return approved(st, "passkey", Some("passkey")); }
    let strong = factor == "totp" || factor == "backup";
    let pk_wait = factor == "passkey_wait";
    let limited = limit_hit(st, &user);
    let open = ((strong && !denied_recently(st, &user)) || pk_wait) && !limited;
    if open && strong && st.auth.idle { return approved(st, "recovery_idle", Some("authenticator_idle")); }
    let now = now_ms();
    let mut d = Dx { user: user.clone(), name: name.clone(), platform: platform.clone(), key: key_s, nonce: b64u(&[n as u8; 16]), created_ms: now, expires_ms: now + 15 * 60_000, due_ms: None, method: "pending".into(), recovery: false, stopped: false };
    if open {
        let due = now + st.auth.recovery_wait_ms;
        (d.due_ms, d.recovery, d.method, d.expires_ms) = (Some(due), true, if pk_wait { "recovery_passkey".to_owned() } else { format!("recovery_{factor}") }, due + st.auth.recovery_wait_ms);
        record_open(st, &user);
    }
    st.auth.devs.insert(id.clone(), d.clone());
    st.devices.insert(id.clone(), DeviceRow { user_id: user.clone(), identity_pub_b64: d.key.clone(), name: d.name.clone(), approved: false });
    st.auth.events.push((if open { "device:recovery_pending" } else { "device:approval_pending" }.into(), dev_view(&id, &d)));
    (200, pending_body(&id, &d))
}

fn pending_body(id: &str, d: &Dx) -> Value {
    json!({ "device_id": id, "requires_pairing": true, "approval": { "status": "pending", "nonce_b64": d.nonce, "expires_at": to_iso(d.expires_ms), "reset_due_at": d.due_ms.map(to_iso) } })
}

/// `getApprovalStatus`, including the lazy execution of a due recovery.
fn approval_status(st: &mut State, user: &str, id: &str, factor: &str) -> (u16, Value) {
    if let Some(m) = st.auth.approved_methods.get(id).cloned() {
        if st.devices.get(id).is_some_and(|d| d.user_id == user) { return (200, json!({ "status": "approved", "approved_by_device_id": null, "approval_method": m })); }
    }
    if st.auth.deny_kills_session && st.auth.outcomes.contains_key(id) { return plain(401, "Unauthorized"); }
    let Some(d) = st.auth.devs.get(id).cloned().filter(|d| d.user == user) else {
        return if st.auth.revoked.iter().any(|(u, _, _)| u == user) || st.devices.get(id).is_none() { (200, json!({ "status": "revoked" })) } else { plain(404, "Device not found") };
    };
    let now = now_ms();
    if d.due_ms.is_some_and(|due| due <= now) {
        // executeResetIfQuiet: a sign of life since the request cancels it into an ordinary request.
        let seen = st.devices.iter().any(|(did, dv)| dv.user_id == user && dv.approved && st.auth.last_seen.get(did).is_some_and(|t| *t >= d.created_ms));
        if seen {
            let dd = st.auth.devs.get_mut(id).unwrap();
            dd.due_ms = None;
            dd.expires_ms = now + 15 * 60_000;
            dd.recovery = false;
            dd.stopped = true;
        } else if d.recovery {
            if st.auth.revokes_others {
                let others: Vec<String> = st.devices.iter().filter(|(did, dv)| dv.user_id == user && did.as_str() != id).map(|(did, _)| did.clone()).collect();
                for o in others { st.devices.remove(&o); }
            }
            let by_passkey = d.method == "recovery_passkey";
            announce_signin(st, id, user, &d.name, &d.platform, if by_passkey { "passkey" } else { "authenticator" });
            let method = if by_passkey { "recovery_passkey" } else { "recovery_wait" };
            approve(st, id, method);
            return (200, json!({ "status": "approved", "approved_by_device_id": null, "approval_method": method }));
        }
    }
    let d = st.auth.devs.get(id).cloned().unwrap();
    if d.expires_ms <= now { revoke(st, id, "expired"); return (200, json!({ "status": "expired" })); }
    let mut body = json!({ "status": "pending", "nonce_b64": d.nonce, "expires_at": to_iso(d.expires_ms), "reset_due_at": d.due_ms.map(to_iso), "recovery": d.recovery });
    if d.stopped { body["code"] = json!("stopped_device_active"); }
    // v12 early refusal: what `reset-request` would answer for this session.
    if !d.recovery {
        if factor != "totp" && factor != "backup" && factor != "passkey" && factor != "passkey_wait" {
            body["recovery_refusal"] = json!({ "code": "recovery_factor_required", "message": "Recovering this account needs your authenticator app or a passkey." });
        } else if limit_hit(st, user) {
            body["recovery_refusal"] = json!({ "code": "recovery_limit", "message": "Too many recovery requests today." });
        } else if factor != "passkey_wait" && denied_recently(st, user) {
            let until = st.auth.revoked.iter().filter(|(u, m, _)| u == user && m == "denied_recovery").map(|(_, _, at)| at + st.auth.deny_cooldown_ms).max();
            body["recovery_refusal"] = json!({ "code": "recovery_denied", "message": "A recovery was recently denied from one of your devices.", "denied_until": until.map(to_iso) });
        }
    }
    (200, body)
}

fn flag_passkey_off(st: &State) -> Option<(u16, Value)> { (!st.auth.passkeys_enabled).then(|| plain(404, "Not Found")) }

fn new_challenge(st: &mut State, purpose: &'static str) -> (String, String) {
    let mut raw = [0u8; 32];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut raw);
    let challenge = b64u(&raw);
    let id = format!("pkch{:0>20}", st.auth.next());
    let _ = purpose;
    (id, challenge)
}

fn take_challenge(st: &mut State, id: &str, purpose: &str) -> Option<Chal> {
    let c = st.auth.challenges.remove(id)?;
    (c.purpose == purpose && c.exp_ms > now_ms()).then_some(c)
}

fn passkeys(st: &mut State, method: &str, parts: &[&str], h: &HashMap<String, String>, body: &Value) -> (u16, Value) {
    if let Some(r) = flag_passkey_off(st) { return r; }
    st.count("passkeys");
    let s = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_owned);
    let rp_id = "cipherline.chat";
    let ttl_ms = st.auth.passkey_ttl_ms;
    match (method, &parts[2..]) {
        ("POST", ["login", "options"]) => {
            let (mut user, mut unknown) = (None, false);
            if let Some(i) = s("identifier").filter(|i| !i.trim().is_empty()) {
                match st.auth.accounts.values().find(|a| a.email == i || a.username.to_lowercase() == i.to_lowercase()) { Some(a) => user = Some(a.user_id.clone()), None => unknown = true }
            }
            let (id, challenge) = new_challenge(st, "login");
            st.auth.challenges.insert(id.clone(), Chal { purpose: "login", challenge: challenge.clone(), user, unknown, sid: None, dev: None, handle: None, exp_ms: now_ms() + ttl_ms });
            (200, json!({ "challenge_id": id, "options": { "challenge": challenge, "timeout": 60000, "rpId": rp_id, "userVerification": "required" } }))
        }
        ("POST", ["login", "verify"]) => {
            let fail = || plain(401, "Passkey sign-in failed.");
            let Some(rec) = s("challenge_id").and_then(|c| take_challenge(st, &c, "login")) else { return fail() };
            let resp = body.get("response").cloned().unwrap_or(Value::Null);
            let Some(cred_id) = resp.get("id").and_then(Value::as_str) else { return fail() };
            let Some(idx) = st.auth.passkeys.iter().position(|p| p.cred_id == cred_id && !p.flagged) else { return fail() };
            let pk = st.auth.passkeys[idx].clone();
            match verify_assertion(&resp, &rec.challenge, &pk) {
                Ok(counter) => {
                    if counter != 0 && counter <= pk.counter { st.auth.passkeys[idx].flagged = true; return fail(); }
                    let handle = resp.pointer("/response/userHandle").and_then(Value::as_str);
                    if handle.is_some_and(|hh| hh != pk.handle) || (handle.is_none() && rec.user.is_none()) { return fail(); }
                    if rec.unknown || rec.user.as_ref().is_some_and(|u| *u != pk.user) { return fail(); }
                    let Some(a) = st.auth.accounts.get(&pk.user).cloned() else { return fail() };
                    st.auth.passkeys[idx].counter = counter;
                    st.auth.passkeys[idx].last_used_ms = Some(now_ms());
                    // v14: a passkey younger than RECOVERY_NEW_PASSKEY_HOURS signs a session in, but a NEW device it signs in must wait.
                    let factor = if now_ms() - pk.created_ms < st.auth.new_passkey_ms { "passkey_wait" } else { "passkey" };
                    let (tok, r) = mint(st, &pk.user, factor);
                    (200, session_body(&a, &tok, &r))
                }
                Err(_) => fail(),
            }
        }
        _ => {
            let (user, tok) = match bearer(st, h) { Ok(x) => x, Err(e) => return e };
            match (method, &parts[2..]) {
                ("GET", []) => {
                    let list: Vec<Value> = st.auth.passkeys.iter().filter(|p| p.user == user).map(view).collect();
                    (200, json!({ "passkeys": list }))
                }
                ("POST", ["register", "options"]) => {
                    if let Err(e) = bound_check(st, h, &tok) { return e; }
                    let dev = h.get("x-device-id").cloned();
                    let Some(dev) = dev else { return plain(400, "x-device-id header is required") };
                    if !st.devices.get(&dev).is_some_and(|d| d.user_id == user && d.approved) { return err(403, "device_not_approved", "Add a passkey from a device that is signed in and approved."); }
                    if let Err(e) = step_up(st, &user, body) { return e; }
                    if st.auth.passkeys.iter().filter(|p| p.user == user).count() >= 10 { return err(409, "passkey_limit", "An account can hold 10 passkeys."); }
                    let handle = st.auth.passkeys.iter().find(|p| p.user == user).map(|p| p.handle.clone()).unwrap_or_else(|| b64u(&Sha256::digest(user.as_bytes())));
                    let a = st.auth.accounts.get(&user).cloned().unwrap();
                    let (id, challenge) = new_challenge(st, "register");
                    let exclude: Vec<Value> = st.auth.passkeys.iter().filter(|p| p.user == user).map(|p| json!({ "id": p.cred_id, "type": "public-key" })).collect();
                    st.auth.challenges.insert(id.clone(), Chal { purpose: "register", challenge: challenge.clone(), user: Some(user.clone()), unknown: false, sid: Some(tok), dev: Some(dev), handle: Some(handle.clone()), exp_ms: now_ms() + ttl_ms });
                    (200, json!({ "challenge_id": id, "options": {
                        "rp": { "name": "Cipherline", "id": rp_id }, "user": { "id": handle, "name": a.email, "displayName": a.username }, "challenge": challenge,
                        "pubKeyCredParams": [{ "alg": -8, "type": "public-key" }, { "alg": -7, "type": "public-key" }, { "alg": -257, "type": "public-key" }], "timeout": 60000,
                        "attestation": "none", "excludeCredentials": exclude, "authenticatorSelection": { "residentKey": "required", "userVerification": "required" } } }))
                }
                ("POST", ["register", "verify"]) => {
                    if let Err(e) = bound_check(st, h, &tok) { return e; }
                    let Some(dev) = h.get("x-device-id").cloned() else { return plain(400, "x-device-id header is required") };
                    if !st.devices.get(&dev).is_some_and(|d| d.user_id == user && d.approved) { return err(403, "device_not_approved", "Add a passkey from a device that is signed in and approved."); }
                    let invalid = || err(400, "passkey_challenge_invalid", "This passkey request expired. Start again.");
                    let Some(rec) = s("challenge_id").and_then(|c| take_challenge(st, &c, "register")) else { return invalid() };
                    if rec.user.as_deref() != Some(user.as_str()) || rec.sid.as_deref() != Some(tok.as_str()) || rec.dev.as_deref() != Some(dev.as_str()) { return invalid(); }
                    let resp = body.get("response").cloned().unwrap_or(Value::Null);
                    let (cred_id, x) = match verify_registration(&resp, &rec.challenge) { Ok(v) => v, Err(_) => return err(400, "passkey_verification_failed", "That passkey could not be verified.") };
                    if st.auth.passkeys.iter().filter(|p| p.user == user).count() >= 10 { return err(409, "passkey_limit", "An account can hold 10 passkeys."); }
                    if st.auth.passkeys.iter().any(|p| p.cred_id == cred_id) { return err(409, "passkey_exists", "That passkey is already registered."); }
                    let n = st.auth.next();
                    let pk = Pk { id: format!("00000000-0000-4000-8000-{n:012}"), user, cred_id, x, counter: 0, handle: rec.handle.unwrap(), label: s("label").filter(|l| !l.trim().is_empty()).unwrap_or_else(|| "Passkey".into()), created_ms: now_ms(), last_used_ms: None, flagged: false };
                    let v = view(&pk);
                    passkey_changed(st, "added", &pk.label, &dev);
                    st.auth.passkeys.push(pk);
                    (200, v)
                }
                ("PATCH", [id]) => {
                    let Some(label) = s("label").filter(|l| !l.trim().is_empty() && l.chars().count() <= 64) else { return plain(400, "label must be 1 to 64 characters") };
                    match st.auth.passkeys.iter_mut().find(|p| p.id == *id && p.user == user) { Some(p) => { p.label = label.trim().into(); (200, view(p)) } None => plain(404, "Passkey not found") }
                }
                ("DELETE", [id]) => {
                    // v14 (F1): removing a passkey needs the approved, session-bound device (`x-device-id`), like adding one.
                    let Some(dev) = h.get("x-device-id").cloned() else { return plain(400, "x-device-id header is required") };
                    if !st.devices.get(&dev).is_some_and(|d| d.user_id == user && d.approved) { return err(403, "device_not_approved", "Remove a passkey from a device that is signed in and approved."); }
                    if let Err(e) = bound_check(st, h, &tok) { return e; }
                    if let Err(e) = step_up(st, &user, body) { return e; }
                    let Some(i) = st.auth.passkeys.iter().position(|p| p.id == *id && p.user == user) else { return plain(404, "Passkey not found") };
                    if st.auth.factor_required && !st.auth.passkeys[i].flagged {
                        let has_auth = st.auth.accounts.get(&user).is_some_and(has_authenticator);
                        let usable = st.auth.passkeys.iter().filter(|p| p.user == user && !p.flagged).count();
                        if !has_auth && usable <= 1 { return err(409, "last_recovery_factor", "This is your only way to recover your account. Add an authenticator app or another passkey first."); }
                    }
                    let removed = st.auth.passkeys.remove(i);
                    passkey_changed(st, "removed", &removed.label, &dev);
                    (200, json!({ "ok": true }))
                }
                _ => plain(404, "Not Found"),
            }
        }
    }
}

fn client_data_ok(resp: &Value, kind: &str, challenge: &str) -> Result<Vec<u8>, String> {
    let raw = unb64u(resp.pointer("/response/clientDataJSON").and_then(Value::as_str).ok_or("no clientDataJSON")?);
    let cd: Value = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    if cd.get("type").and_then(Value::as_str) != Some(kind) { return Err("type".into()); }
    if cd.get("challenge").and_then(Value::as_str) != Some(challenge) { return Err("challenge".into()); }
    if cd.get("origin").and_then(Value::as_str) != Some("https://cipherline.chat") { return Err("origin".into()); }
    Ok(raw)
}

fn rp_hash_ok(auth: &[u8]) -> bool { auth.len() >= 37 && auth[..32] == Sha256::digest(b"cipherline.chat")[..] }

fn verify_registration(resp: &Value, challenge: &str) -> Result<(String, [u8; 32]), String> {
    client_data_ok(resp, "webauthn.create", challenge)?;
    let att = Cbor::decode(&unb64u(resp.pointer("/response/attestationObject").and_then(Value::as_str).ok_or("no attestationObject")?)).ok_or("cbor")?;
    let Some(Cbor::Bytes(auth)) = att.get("authData") else { return Err("authData".into()) };
    if !rp_hash_ok(auth) || auth[32] & 0x04 == 0 || auth[32] & 0x40 == 0 { return Err("flags / rpIdHash".into()); }
    let idlen = u16::from_be_bytes([auth[53], auth[54]]) as usize;
    let cred_id = auth.get(55..55 + idlen).ok_or("credId")?;
    let cose = Cbor::decode(auth.get(55 + idlen..).ok_or("cose")?).ok_or("cose cbor")?;
    let (Some(Cbor::Int(-8)), Some(Cbor::Bytes(x))) = (cose.int_key(3), cose.int_key(-2)) else { return Err("only EdDSA".into()) };
    let x: [u8; 32] = x.as_slice().try_into().map_err(|_| "key length")?;
    if resp.get("id").and_then(Value::as_str) != Some(b64u(cred_id).as_str()) { return Err("id".into()); }
    Ok((b64u(cred_id), x))
}

/// Returns the counter the authenticator reported.
fn verify_assertion(resp: &Value, challenge: &str, pk: &Pk) -> Result<u32, String> {
    let client = client_data_ok(resp, "webauthn.get", challenge)?;
    let auth = unb64u(resp.pointer("/response/authenticatorData").and_then(Value::as_str).ok_or("no authenticatorData")?);
    if !rp_hash_ok(&auth) || auth.len() < 37 || auth[32] & 0x04 == 0 { return Err("flags / rpIdHash".into()); }
    let sig: [u8; 64] = unb64u(resp.pointer("/response/signature").and_then(Value::as_str).ok_or("no signature")?).try_into().map_err(|_| "sig length")?;
    let mut msg = auth.clone();
    msg.extend_from_slice(&Sha256::digest(&client));
    VerifyingKey::from_bytes(&pk.x).map_err(|e| e.to_string())?.verify(&msg, &Signature::from_bytes(&sig)).map_err(|_| "signature")?;
    Ok(u32::from_be_bytes([auth[33], auth[34], auth[35], auth[36]]))
}
