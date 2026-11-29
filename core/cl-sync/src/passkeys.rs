//! Passkeys (WebAuthn account credentials) and the "has this account a way to recover?" status, phone side.
//!
//! Server: the monorepo's `apps/api/src/passkeys` (branch `near-api-v11`), `docs/passkeys-and-recovery-server.md`. The core
//! never touches a credential: for a registration or a sign-in it fetches the server's WebAuthn options, hands the JSON to the
//! PLATFORM (Android Credential Manager, iOS AuthenticationServices), takes the platform's signed response back, checks that it
//! answers THIS challenge, and sends it on. Everything the person can be refused for has a stable machine code ([`codes`]); the
//! server's own sentence rides along as `message` for display only and is never matched, except where the server sends no code at all
//! (see [`classify_login_failure`]; listed in `docs/handoff/near-core-3.md`).
use std::sync::Mutex;
use std::time::{Duration, Instant};

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use cl_net::NetError;
use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::SyncError;

/// Every machine code this module (and `recovery`) can put in an [`AuthError::Refused`]. Stable: platforms switch on these, tests pin them.
pub mod codes {
    // ── passkeys ──
    /// The server has passkeys switched off (404), or this build predates them.
    pub const PASSKEYS_UNAVAILABLE: &str = "passkeys_unavailable";
    /// 503: the server's challenge store is down. Try again.
    pub const PASSKEYS_TEMPORARILY_UNAVAILABLE: &str = "passkeys_temporarily_unavailable";
    /// 403: only an approved device of the account can add a passkey.
    pub const DEVICE_NOT_APPROVED: &str = "device_not_approved";
    /// 409: ten passkeys per account.
    pub const PASSKEY_LIMIT: &str = "passkey_limit";
    /// 409: that credential is already registered (this or another account).
    pub const PASSKEY_EXISTS: &str = "passkey_exists";
    /// 400 from the server: the challenge expired, was replayed, or belongs to another session / device / purpose.
    pub const PASSKEY_CHALLENGE_INVALID: &str = "passkey_challenge_invalid";
    /// Local: this core's own ceremony ran out (the server keeps a challenge 120 s) or never began. Begin again.
    pub const PASSKEY_CHALLENGE_EXPIRED: &str = "passkey_challenge_expired";
    /// Local: the platform's response does not answer the challenge the core handed out. Nothing was sent.
    pub const PASSKEY_CHALLENGE_MISMATCH: &str = "passkey_challenge_mismatch";
    /// Local: the platform's response is not a WebAuthn credential JSON. Nothing was sent.
    pub const PASSKEY_RESPONSE_INVALID: &str = "passkey_response_invalid";
    /// 400 from the server: origin, relying-party id, user verification or the signature did not verify.
    pub const PASSKEY_VERIFICATION_FAILED: &str = "passkey_verification_failed";
    /// 401 from `login/verify`: every reason the server refuses a passkey sign-in looks the same on purpose.
    pub const PASSKEY_SIGN_IN_FAILED: &str = "passkey_sign_in_failed";
    /// 409: removing this would leave the account with no way to recover (`RECOVERY_FACTOR_REQUIRED`).
    pub const LAST_RECOVERY_FACTOR: &str = "last_recovery_factor";
    /// 404 on rename / remove: no such passkey on this account.
    pub const PASSKEY_NOT_FOUND: &str = "passkey_not_found";
    /// The authenticator code / password the person typed to authorise the change was wrong.
    pub const STEP_UP_FAILED: &str = "step_up_failed";
    // ── generic ──
    pub const RATE_LIMITED: &str = "rate_limited";
    pub const NOT_SIGNED_IN: &str = "not_signed_in";
    pub const INVALID_REQUEST: &str = "invalid_request";
    pub const FORBIDDEN: &str = "forbidden";
    pub const NOT_FOUND: &str = "not_found";
    pub const SERVER_ERROR: &str = "server_error";
    pub const REQUEST_FAILED: &str = "request_failed";
    pub const ACCOUNT_SWITCH_REQUIRED: &str = "account_switch_required";
    // ── sign-in steps of a recovery ──
    pub const INVALID_CREDENTIALS: &str = "invalid_credentials";
    pub const ACCOUNT_LOCKED: &str = "account_locked";
    pub const ACCOUNT_DISABLED: &str = "account_disabled";
    pub const TOO_MANY_ATTEMPTS: &str = "too_many_attempts";
    pub const CODE_INVALID: &str = "code_invalid";
    pub const LOGIN_SESSION_EXPIRED: &str = "login_session_expired";
    pub const EMAIL_VERIFICATION_REQUIRED: &str = "email_verification_required";
    // ── the recovery itself ──
    /// The account has neither an authenticator nor a passkey the server accepts for a recovery.
    pub const RECOVERY_FACTOR_REQUIRED: &str = "recovery_factor_required";
    /// A recovery was recently denied from one of the person's devices; no new authenticator recovery for a while.
    pub const RECOVERY_DENIED: &str = "recovery_denied";
    /// Server v14 (`RECOVERY_MAX_OPENS_PER_DAY`): too many recovery requests for this account today. Approve from a signed-in device, or try tomorrow.
    pub const RECOVERY_LIMIT: &str = "recovery_limit";
    pub const DEVICE_APPROVAL_EXPIRED: &str = "device_approval_expired";
    pub const DEVICE_APPROVAL_REQUIRED: &str = "device_approval_required";
    pub const DEVICE_APPROVAL_BAD_SIGNATURE: &str = "device_approval_bad_signature";
    /// 400 on `cancel-reset`: there is no recovery / reset scheduled for that device (already completed or ended).
    pub const NO_RECOVERY_SCHEDULED: &str = "no_recovery_scheduled";
    pub const REQUEST_NO_LONGER_PENDING: &str = "request_no_longer_pending";
    /// The waiting request ended without being approved: refused by one of the person's devices, or removed.
    pub const REQUEST_DENIED: &str = "request_denied";
    pub const REQUEST_EXPIRED: &str = "request_expired";
    /// The waiting request ended (withdrawn, removed, or the server keeps no outcome for it) and nothing more specific is known.
    pub const REQUEST_ENDED: &str = "request_ended";
    pub const WRONG_STATE: &str = "wrong_state";

    /// Everything above, for tests and for the hand-off.
    pub const ALL: &[&str] = &[
        PASSKEYS_UNAVAILABLE, PASSKEYS_TEMPORARILY_UNAVAILABLE, DEVICE_NOT_APPROVED, PASSKEY_LIMIT, PASSKEY_EXISTS, PASSKEY_CHALLENGE_INVALID,
        PASSKEY_CHALLENGE_EXPIRED, PASSKEY_CHALLENGE_MISMATCH, PASSKEY_RESPONSE_INVALID, PASSKEY_VERIFICATION_FAILED, PASSKEY_SIGN_IN_FAILED,
        LAST_RECOVERY_FACTOR, PASSKEY_NOT_FOUND, STEP_UP_FAILED, RATE_LIMITED, NOT_SIGNED_IN, INVALID_REQUEST, FORBIDDEN, NOT_FOUND, SERVER_ERROR,
        REQUEST_FAILED, ACCOUNT_SWITCH_REQUIRED, INVALID_CREDENTIALS, ACCOUNT_LOCKED, ACCOUNT_DISABLED, TOO_MANY_ATTEMPTS, CODE_INVALID,
        LOGIN_SESSION_EXPIRED, EMAIL_VERIFICATION_REQUIRED, RECOVERY_FACTOR_REQUIRED, RECOVERY_DENIED, RECOVERY_LIMIT, DEVICE_APPROVAL_EXPIRED,
        DEVICE_APPROVAL_REQUIRED, DEVICE_APPROVAL_BAD_SIGNATURE, NO_RECOVERY_SCHEDULED, REQUEST_NO_LONGER_PENDING, REQUEST_DENIED,
        REQUEST_EXPIRED, REQUEST_ENDED, WRONG_STATE,
    ];
}

/// What a passkey / recovery call can end in. `Refused` = the server (or this core's own check) said no for a reason the person can act on;
/// switch on `code`. `Network` = nothing reached a verdict (offline, timeout): retry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthError {
    Refused { code: String, message: String, retry_after_s: Option<u64> },
    Network(String),
    Internal(String),
}

pub const NETWORK_TEXT: &str = "Can't reach Cipherline right now. Check your connection and try again.";

impl AuthError {
    pub fn refused(code: &str, message: &str) -> Self { AuthError::Refused { code: code.into(), message: message.into(), retry_after_s: None } }
    pub fn code(&self) -> Option<&str> { match self { AuthError::Refused { code, .. } => Some(code), _ => None } }
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { AuthError::Refused { message, .. } | AuthError::Internal(message) => f.write_str(message), AuthError::Network(_) => f.write_str(NETWORK_TEXT) }
    }
}

impl std::error::Error for AuthError {}

/// Codes the server sends in `error` (see `apps/api/src/passkeys`, `devices.service.ts`) and that pass through unchanged. Anything else the
/// server puts in `error` is Nest's HTTP reason phrase ("Unauthorized", "Not Found"), which is NOT a code.
const SERVER_CODES: &[&str] = &[
    codes::DEVICE_NOT_APPROVED, codes::PASSKEY_LIMIT, codes::PASSKEY_EXISTS, codes::PASSKEY_CHALLENGE_INVALID, codes::PASSKEY_VERIFICATION_FAILED,
    codes::LAST_RECOVERY_FACTOR, codes::RECOVERY_FACTOR_REQUIRED, codes::RECOVERY_DENIED, codes::RECOVERY_LIMIT, codes::DEVICE_APPROVAL_EXPIRED, codes::DEVICE_APPROVAL_REQUIRED,
    codes::DEVICE_APPROVAL_BAD_SIGNATURE,
];

fn generic_code(status: u16) -> &'static str {
    match status {
        400 => codes::INVALID_REQUEST, 401 => codes::NOT_SIGNED_IN, 403 => codes::FORBIDDEN, 404 => codes::NOT_FOUND, 429 => codes::RATE_LIMITED,
        500..=599 => codes::SERVER_ERROR, _ => codes::REQUEST_FAILED,
    }
}

/// The route-independent part: a server code that is on the list, else the status class.
pub fn classify(e: &NetError) -> AuthError {
    match e {
        // Server v14: the session is not bound to an approved device even after the re-registration retry (the core did that already): the
        // person-facing meaning is the same as `device_not_approved` ("do this from a signed-in, approved device").
        NetError::Api { status: 403, code: Some(c), message, retry_after } if c == "device_session_required" => {
            AuthError::Refused { code: codes::DEVICE_NOT_APPROVED.into(), message: message.clone(), retry_after_s: *retry_after }
        }
        NetError::Api { status, code, message, retry_after } => {
            let code = code.as_deref().filter(|c| SERVER_CODES.contains(c)).unwrap_or_else(|| generic_code(*status));
            AuthError::Refused { code: code.into(), message: message.clone(), retry_after_s: *retry_after }
        }
        NetError::NotSignedIn => AuthError::refused(codes::NOT_SIGNED_IN, "You are signed out."),
        other => AuthError::Network(other.to_string()),
    }
}

impl From<SyncError> for AuthError {
    fn from(e: SyncError) -> Self {
        match e {
            SyncError::Net(n) => classify(&n),
            SyncError::AccountSwitchRequired => AuthError::refused(codes::ACCOUNT_SWITCH_REQUIRED, &SyncError::AccountSwitchRequired.to_string()),
            other => AuthError::Internal(other.to_string()),
        }
    }
}

impl From<NetError> for AuthError { fn from(e: NetError) -> Self { classify(&e) } }

/// Passkey routes: 404 = the flag is off (rename / remove: unless the server named the passkey), 503 = challenge store down.
fn classify_passkey(e: &NetError, named_passkey_route: bool) -> AuthError {
    if let NetError::Api { status, message, retry_after, .. } = e {
        match *status {
            // The ONE place a server sentence is compared: `NotFoundException('Passkey not found')` carries no code, and the flag-off guard's
            // 404 ("Not Found") is the other 404 on the same routes.
            404 if named_passkey_route && message == "Passkey not found" => return AuthError::refused(codes::PASSKEY_NOT_FOUND, message),
            404 => return AuthError::refused(codes::PASSKEYS_UNAVAILABLE, "Passkeys are not available yet."),
            503 => return AuthError::Refused { code: codes::PASSKEYS_TEMPORARILY_UNAVAILABLE.into(), message: message.clone(), retry_after_s: *retry_after },
            _ => {}
        }
    }
    classify(e)
}

/// `POST /auth/login`, `/auth/2fa/verify` and friends send no machine code on a refusal (`Invalid credentials`, `Account locked. Try again in 5
/// minutes.`, `Too many attempts. ...`, `Invalid or expired code.`, `Login session expired. Sign in again.`, `Account disabled`: all 401). The core maps
/// them to codes by these fixed prefixes. A server that adds real codes makes this function dead code: `classify` already passes them through.
pub(crate) fn classify_login_failure(e: &NetError, second_step: bool) -> AuthError {
    if let NetError::Api { status: 401, message, retry_after, .. } = e {
        let code = if message.starts_with("Account locked") { codes::ACCOUNT_LOCKED }
            else if message.starts_with("Too many attempts") { codes::TOO_MANY_ATTEMPTS }
            else if message.starts_with("Account disabled") { codes::ACCOUNT_DISABLED }
            else if message.starts_with("Login session expired") { codes::LOGIN_SESSION_EXPIRED }
            else if second_step { codes::CODE_INVALID } else { codes::INVALID_CREDENTIALS };
        return AuthError::Refused { code: code.into(), message: message.clone(), retry_after_s: *retry_after };
    }
    classify(e)
}

// ── what the platform and the UI see ────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PasskeyView {
    pub id: String,
    pub label: String,
    pub created_at: Option<String>,
    pub last_used_at: Option<String>,
    /// `singleDevice` | `multiDevice` (a synced passkey), as the server reads it from the authenticator.
    pub device_type: Option<String>,
    pub backed_up: bool,
    pub transports: Vec<String>,
    /// The server stopped accepting this credential (its counter went backwards: a clone). The person should remove it; it is no recovery factor.
    pub flagged: bool,
}

/// A ceremony the platform has to run: the WebAuthn options JSON (`PublicKeyCredentialCreationOptionsJSON` for a registration,
/// `PublicKeyCredentialRequestOptionsJSON` for a sign-in), as the server produced them. Feed it to Credential Manager /
/// `ASAuthorizationPlatformPublicKeyCredentialProvider` unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ceremony {
    pub options_json: String,
    /// How long the server keeps the challenge (120 s). After that `*_finish` says `passkey_challenge_expired` without sending.
    pub expires_in_s: u32,
}

/// The proof of presence the sensitive passkey routes ask for: a current authenticator / backup code on an account that has an
/// authenticator, otherwise the account password. Send whichever the person typed (see [`FactorStatus::step_up`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepUp { pub code: Option<String>, pub password: Option<String> }

impl StepUp {
    fn body(&self) -> Value {
        let mut b = json!({});
        if let Some(c) = self.code.as_deref().map(str::trim).filter(|c| !c.is_empty()) { b["code"] = c.into(); }
        if let Some(p) = self.password.as_deref().filter(|p| !p.is_empty()) { b["password"] = p.into(); }
        b
    }
}

/// How the account can be recovered, from `GET /auth/me`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactorStatus {
    /// The server told us (it sends `has_recovery_factor`). An older server does not: then nothing below means anything and no prompt is due.
    pub known: bool,
    pub has_factor: bool,
    /// `authenticator` and/or `passkey`.
    pub factors: Vec<String>,
    pub passkeys_enabled: bool,
    /// The server refuses to let the last factor go (`RECOVERY_FACTOR_REQUIRED`). Then the prompt is not dismissible.
    pub factor_required: bool,
    /// The account has no way to recover: show the set-up prompt (dismissibly unless `factor_required`).
    pub needs_factor: bool,
    /// `needs_factor` and the person has not dismissed the prompt recently. This is the one to drive the prompt from.
    pub prompt_due: bool,
    pub dismissible: bool,
    /// When a dismissed prompt comes back (ms since epoch), if dismissed.
    pub snoozed_until_ms: Option<i64>,
    /// Which proof the sensitive passkey routes want: `code` (an authenticator app is set up) or `password`.
    pub step_up: String,
    /// v12 `recovery_factor_required_from` (ms since epoch): the date from which a factor is required ("Required from {date}"). Once it has passed the
    /// prompt is treated as required (not dismissible).
    pub required_from_ms: Option<i64>,
    /// v12 `has_passkey` / `has_authenticator` (fall back to `factors` on an older server).
    pub has_passkey: bool,
    pub has_authenticator: bool,
}

/// A dismissed set-up prompt returns after this long.
pub const PROMPT_SNOOZE_MS: i64 = 7 * 24 * 3600 * 1000;
const SNOOZE_KEY: &str = "recovery_factor_prompt_snooze_ms";

pub(crate) struct Pending { challenge: String, begun: Instant }

/// The two ceremonies a phone can have open (a registration and a sign-in), held in memory only.
pub struct PasskeyRt {
    pub(crate) reg: Mutex<Option<(String, Pending)>>,
    pub(crate) login: Mutex<Option<(String, Pending)>>,
    /// The server keeps a challenge 120 s; tests shorten this.
    pub(crate) ttl: Mutex<Duration>,
}

impl Default for PasskeyRt {
    fn default() -> Self { Self { reg: Mutex::new(None), login: Mutex::new(None), ttl: Mutex::new(Duration::from_secs(120)) } }
}

fn b64url_norm(s: &str) -> String { s.trim_end_matches('=').replace('+', "-").replace('/', "_") }

/// The checks the core can make on a platform response without any key: it is a credential JSON, and its `clientDataJSON` is for THIS
/// ceremony (right `type`, right challenge). The server does the cryptography; this catches a platform that answered the wrong ceremony.
pub fn check_response(response: &str, challenge: &str, login: bool) -> Result<Value, AuthError> {
    let bad = |m: &str| AuthError::refused(codes::PASSKEY_RESPONSE_INVALID, m);
    let v: Value = serde_json::from_str(response).map_err(|_| bad("The passkey response is not valid."))?;
    let id_ok = v.get("id").and_then(Value::as_str).is_some_and(|s| !s.is_empty() && s.len() <= 1024);
    let type_ok = v.get("type").and_then(Value::as_str) == Some("public-key");
    let cd = v.pointer("/response/clientDataJSON").and_then(Value::as_str);
    let (true, true, Some(cd)) = (id_ok, type_ok, cd) else { return Err(bad("The passkey response is not valid.")) };
    let raw = cl_crypto::encoding::from_b64_node(&b64url_norm(cd).replace('-', "+").replace('_', "/"));
    let client: Value = serde_json::from_slice(&raw).map_err(|_| bad("The passkey response is not valid."))?;
    let want = if login { "webauthn.get" } else { "webauthn.create" };
    if client.get("type").and_then(Value::as_str) != Some(want) { return Err(bad("The passkey response is for another request.")); }
    if client.get("challenge").and_then(Value::as_str).map(b64url_norm).as_deref() != Some(b64url_norm(challenge).as_str()) {
        return Err(AuthError::refused(codes::PASSKEY_CHALLENGE_MISMATCH, "That passkey answers a different request. Try again."));
    }
    Ok(v)
}

fn view_of(p: &Value) -> Option<PasskeyView> {
    let s = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(PasskeyView {
        id: s("id")?, label: s("label").unwrap_or_default(), created_at: s("created_at"), last_used_at: s("last_used_at"), device_type: s("device_type"),
        backed_up: p.get("backed_up").and_then(Value::as_bool) == Some(true),
        transports: p.get("transports").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
        flagged: p.get("flagged").and_then(Value::as_bool) == Some(true),
    })
}

impl Engine {
    /// A step-up call: authenticated, but a 401 here is the route's own "that proof was wrong", so it is never refreshed-and-resent (that would
    /// spend two of the server's five attempts per 15 minutes on one wrong code).
    async fn step_up_call(&self, method: Method, path: &str, body: &Value) -> Result<Value, AuthError> {
        for attempt in 0..2 {
            let stale = self.api.tokens().map(|t| t.access).unwrap_or_default();
            match self.api.request_once::<Value>(method.clone(), path, Some(body)).await {
                Ok(v) => return Ok(v),
                Err(NetError::Api { status: 401, message, .. }) => {
                    // Is the session itself still good? If its tokens had to be rotated the 401 was not the proof: send it once more.
                    if self.api.session_still_valid(&stale).await || attempt == 1 {
                        return Err(AuthError::Refused { code: codes::STEP_UP_FAILED.into(), message, retry_after_s: None });
                    }
                }
                Err(e) => return Err(classify_passkey(&e, true)),
            }
        }
        Err(AuthError::refused(codes::STEP_UP_FAILED, "Verification failed."))
    }

    fn open_ceremony(&self, slot: &Mutex<Option<(String, Pending)>>, resp: &Value) -> Result<Ceremony, AuthError> {
        let (id, options) = (resp.get("challenge_id").and_then(Value::as_str), resp.get("options"));
        let challenge = options.and_then(|o| o.get("challenge")).and_then(Value::as_str);
        let (Some(id), Some(options), Some(challenge)) = (id, options, challenge) else { return Err(AuthError::Internal("The passkey options were incomplete.".into())) };
        *slot.lock().unwrap() = Some((id.to_owned(), Pending { challenge: challenge.to_owned(), begun: Instant::now() }));
        Ok(Ceremony { options_json: options.to_string(), expires_in_s: self.passkeys.ttl.lock().unwrap().as_secs() as u32 })
    }

    /// Take the open ceremony out of its slot. `passkey_challenge_expired` when there is none or it ran out (nothing is sent).
    fn take_ceremony(&self, slot: &Mutex<Option<(String, Pending)>>) -> Result<(String, Pending), AuthError> {
        let ttl = *self.passkeys.ttl.lock().unwrap();
        match slot.lock().unwrap().take() {
            Some((id, p)) if p.begun.elapsed() < ttl => Ok((id, p)),
            _ => Err(AuthError::refused(codes::PASSKEY_CHALLENGE_EXPIRED, "That passkey request ran out. Start again.")),
        }
    }

    /// Forget any open passkey ceremony (the platform sheet was dismissed or failed). Nothing is sent to the server.
    pub fn passkey_ceremony_cancel(&self) {
        *self.passkeys.reg.lock().unwrap() = None;
        *self.passkeys.login.lock().unwrap() = None;
    }

    // ── management (signed in, on an approved device) ──

    pub async fn passkeys_list(&self) -> Result<Vec<PasskeyView>, AuthError> {
        let v: Value = self.api.request(Method::GET, "/auth/passkeys", None::<&()>, true).await.map_err(|e| classify_passkey(&e, false))?;
        Ok(v.get("passkeys").and_then(Value::as_array).into_iter().flatten().filter_map(view_of).collect())
    }

    /// Step 1 of adding a passkey: the proof of presence, then the options for the platform's create ceremony.
    pub async fn passkey_register_begin(&self, proof: &StepUp) -> Result<Ceremony, AuthError> {
        let r = self.step_up_call(Method::POST, "/auth/passkeys/register/options", &proof.body()).await?;
        self.open_ceremony(&self.passkeys.reg, &r)
    }

    /// Step 2: the platform's `RegistrationResponseJSON`. Returns the new passkey as the server lists it.
    pub async fn passkey_register_finish(&self, response_json: &str, label: Option<&str>) -> Result<PasskeyView, AuthError> {
        let (challenge_id, p) = self.take_ceremony(&self.passkeys.reg)?;
        let response = check_response(response_json, &p.challenge, false)?;
        let mut body = json!({ "challenge_id": challenge_id, "response": response });
        if let Some(l) = label.map(str::trim).filter(|l| !l.is_empty()) { body["label"] = l.chars().take(64).collect::<String>().into(); }
        let v: Value = self.api.request(Method::POST, "/auth/passkeys/register/verify", Some(&body), true).await.map_err(|e| classify_passkey(&e, false))?;
        view_of(&v).ok_or_else(|| AuthError::Internal("The passkey answer was incomplete.".into()))
    }

    pub async fn passkey_rename(&self, id: &str, label: &str) -> Result<PasskeyView, AuthError> {
        let label: String = label.trim().chars().take(64).collect();
        if label.is_empty() { return Err(AuthError::refused(codes::INVALID_REQUEST, "Give the passkey a name.")); }
        let v: Value = self.api.request(Method::PATCH, &format!("/auth/passkeys/{id}"), Some(&json!({ "label": label })), true).await.map_err(|e| classify_passkey(&e, true))?;
        view_of(&v).ok_or_else(|| AuthError::Internal("The passkey answer was incomplete.".into()))
    }

    pub async fn passkey_remove(&self, id: &str, proof: &StepUp) -> Result<(), AuthError> {
        self.step_up_call(Method::DELETE, &format!("/auth/passkeys/{id}"), &proof.body()).await?;
        Ok(())
    }

    // ── sign-in with a passkey (signed out) ──

    /// Options for a passkey sign-in. `identifier` (email or name) only binds the ceremony to that account; without it the sign-in is usernameless.
    pub async fn passkey_login_begin(&self, identifier: Option<&str>) -> Result<Ceremony, AuthError> {
        let body = match identifier.map(str::trim).filter(|i| !i.is_empty()) { Some(i) => json!({ "identifier": i }), None => json!({}) };
        let r: Value = self.api.request(Method::POST, "/auth/passkeys/login/options", Some(&body), false).await.map_err(|e| classify_passkey(&e, false))?;
        self.open_ceremony(&self.passkeys.login, &r)
    }

    /// The platform's `AuthenticationResponseJSON` -> the server's session. Returns `(user_id, tokens)`; `recovery` finishes the sign-in
    /// (device registration) with it. Not public API surface for the UI: use `recovery_passkey_finish`.
    pub(crate) async fn passkey_login_verify(&self, response_json: &str) -> Result<(String, cl_net::TokenPair), AuthError> {
        let (challenge_id, p) = self.take_ceremony(&self.passkeys.login)?;
        let response = check_response(response_json, &p.challenge, true)?;
        let body = json!({ "challenge_id": challenge_id, "response": response, "device_name": self.cfg.device_name });
        match self.api.request::<cl_net::dto::AuthSession>(Method::POST, "/auth/passkeys/login/verify", Some(&body), false).await {
            Ok(s) => Ok((s.user_id, cl_net::TokenPair { access: s.access_token, refresh: s.refresh_token })),
            Err(NetError::Api { status: 401, message, retry_after, .. }) => Err(AuthError::Refused { code: codes::PASSKEY_SIGN_IN_FAILED.into(), message, retry_after_s: retry_after }),
            Err(e) => Err(classify_passkey(&e, false)),
        }
    }

    // ── the recovery-factor status and its prompt ──

    /// Read `GET /auth/me` for `has_recovery_factor` and friends. An older server without the fields gives `known: false` and never a prompt.
    pub async fn recovery_factor_status(&self) -> Result<FactorStatus, AuthError> {
        let me: Value = self.api.request(Method::GET, "/auth/me", None::<&()>, true).await?;
        let snoozed = self.meta(SNOOZE_KEY).ok().flatten().and_then(|s| s.parse::<i64>().ok());
        Ok(factor_status_of(&me, snoozed, now_ms()))
    }

    /// "Not now" on the set-up prompt. It returns after [`PROMPT_SNOOZE_MS`]. Refused while the server requires a factor.
    pub async fn recovery_factor_prompt_dismiss(&self) -> Result<FactorStatus, AuthError> {
        let st = self.recovery_factor_status().await?;
        if st.known && !st.dismissible { return Err(AuthError::refused(codes::FORBIDDEN, "This account has to set up a recovery method.")); }
        let until = now_ms() + PROMPT_SNOOZE_MS;
        self.with_store(|s| repo::meta_set(s.conn(), SNOOZE_KEY, &until.to_string())).map_err(|e| AuthError::Internal(e.to_string()))?;
        self.recovery_factor_status().await
    }
}

/// Pure: the status from an `/auth/me` body (tested).
pub fn factor_status_of(me: &Value, snoozed_until_ms: Option<i64>, now: i64) -> FactorStatus {
    let known = me.get("has_recovery_factor").and_then(Value::as_bool).is_some();
    let factors: Vec<String> = me.get("recovery_factors").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    let has_factor = me.get("has_recovery_factor").and_then(Value::as_bool) == Some(true);
    let required_from_ms = me.get("recovery_factor_required_from").and_then(Value::as_str).and_then(cl_crypto::time::parse_iso_ms);
    let factor_required = me.get("recovery_factor_required").and_then(Value::as_bool) == Some(true) || required_from_ms.is_some_and(|d| d <= now);
    let has_passkey = me.get("has_passkey").and_then(Value::as_bool).unwrap_or_else(|| factors.iter().any(|f| f == "passkey"));
    let has_authenticator = me.get("has_authenticator").and_then(Value::as_bool).unwrap_or_else(|| factors.iter().any(|f| f == "authenticator"));
    let needs_factor = known && !has_factor;
    let snoozed = snoozed_until_ms.filter(|u| *u > now);
    FactorStatus {
        known, has_factor, step_up: if factors.iter().any(|f| f == "authenticator") { "code" } else { "password" }.into(), factors,
        passkeys_enabled: me.get("passkeys_enabled").and_then(Value::as_bool) == Some(true), factor_required, needs_factor,
        // A required factor is always asked for; otherwise a dismissal holds for a week.
        prompt_due: needs_factor && (factor_required || snoozed.is_none()),
        dismissible: !factor_required, snoozed_until_ms: snoozed, required_from_ms, has_passkey, has_authenticator,
    }
}
