//! Account recovery, phone side: signing in on a NEW device WITHOUT another device nearby, by a passkey or by the authenticator app,
//! and the alert an existing device gets when somebody does.
//!
//! Server: `docs/passkeys-and-recovery-server.md` section 3 (monorepo branch `near-api-v11`), `DEVICE_APPROVAL_REQUIRED=enforce`:
//!
//! | factor that signed the session in | server result |
//! |---|---|
//! | passkey | new device approved at once (`approval_method = passkey`); every other device is told |
//! | authenticator or backup code, an approved device was seen recently | the new device is PENDING as a recovery for `RECOVERY_WAIT_HOURS` (24); any approved device can Deny it |
//! | authenticator or backup code, no approved device seen for `RECOVERY_IDLE_DAYS` (14) | approved at once (`recovery_idle`) |
//! | emailed code / password only | an ordinary pending request (needs another device); `reset-request` is refused with `recovery_factor_required` |
//!
//! The waiting device holds a session and a registered-but-pending device row, both of which live in the encrypted store already, so a
//! recovery survives an app restart: [`Engine::recovery_state`] rebuilds `Waiting` from what is stored and [`Engine::recovery_refresh`] asks the
//! server. One observable [`RecoveryState`] drives the whole flow; the commands return an [`AuthError`] (stable `code`s in
//! [`crate::passkeys::codes`]) AND leave the same code in the state (`error_code`), so a state-driven screen needs no `catch`.
use std::sync::Mutex;

use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use cl_net::NetError;
use cl_store::repo;
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::engine::{Engine, EngineEvent, SignInStep};
use crate::passkeys::{classify, classify_login_failure, codes, AuthError};
use crate::SyncError;

const PERSIST_KEY: &str = "recovery_wait_v1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecoveryPhase {
    /// Nothing under way.
    #[default]
    Idle,
    /// A request is in flight (password check, passkey check, device registration).
    SigningIn,
    /// The password was right and a code is needed: `code_kind` says which (`totp` authenticator / `email`). Backup codes are accepted for `totp`.
    NeedsCode,
    /// The server's options are ready in `passkey_options_json`: run the platform ceremony, then `recovery_passkey_finish`.
    NeedsPasskey,
    /// Signed in; registering this device and asking the server how it was received.
    Registering,
    /// The request is pending. `is_recovery` = a real recovery wait (completes at `due_at_ms` unless a device Denies); otherwise an ordinary
    /// request that another device has to approve.
    Waiting,
    /// This device is approved (`completed_by` says how). The app can go on to its normal start.
    Completed,
    /// The request ended without approval: one of the person's devices refused it, or it was removed. `error_code` = `recovery_denied` | `request_denied`.
    Denied,
    /// The flow cannot go on as it is: `error_code` says why.
    Failed,
}

impl RecoveryPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle", Self::SigningIn => "signing_in", Self::NeedsCode => "needs_code", Self::NeedsPasskey => "needs_passkey",
            Self::Registering => "registering", Self::Waiting => "waiting", Self::Completed => "completed", Self::Denied => "denied", Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryState {
    pub phase: RecoveryPhase,
    /// Bumps on every change.
    pub rev: u64,
    /// How this recovery signs in so far: `passkey` | `password` | `authenticator` | `backup` | `email`.
    pub route: Option<String>,
    /// `NeedsCode`: `totp` | `email`.
    pub code_kind: Option<String>,
    /// `NeedsPasskey`: hand this to the platform unchanged.
    pub passkey_options_json: Option<String>,
    pub device_id: Option<String>,
    /// `Waiting`: a recovery wait (vs an ordinary approval request).
    pub is_recovery: bool,
    /// When this phone first saw the wait (local clock): "started 3 hours ago".
    pub started_ms: Option<i64>,
    /// When the recovery completes (the server's `reset_due_at`, ms since epoch). Count down to THIS locally; it is as accurate as the phone's clock.
    pub due_at_ms: Option<i64>,
    /// When the request lapses unclaimed (a recovery stays claimable 24 h after it is due).
    pub expires_at_ms: Option<i64>,
    /// Seconds to `due_at_ms` at the moment this snapshot was taken (0 once due). Not refreshed by itself: tick locally.
    pub remaining_s: Option<u64>,
    /// The wait is over: the next `recovery_refresh` completes it (the server executes a due recovery on the waiting device's poll).
    pub ready: bool,
    /// An ordinary request: the six digits to read out on the approving device.
    pub approval_code: Option<String>,
    /// `Completed`: the server's `approval_method` (`passkey`, `recovery_wait`, `recovery_idle`, `device`, `link_ble`, `link_lan`, `reset`, ...).
    pub completed_by: Option<String>,
    /// After a recovery the server leaves every other device signed in (so one of them can undo a malicious recovery): offer "Sign out other
    /// devices" (`revoke_other_devices`).
    pub offer_sign_out_others: bool,
    /// The email address when the account's email is not verified yet (`error_code = email_verification_required`).
    pub email: Option<String>,
    /// The last command's refusal (stable code), kept until the next command starts. The phase stays where the person can retry.
    pub error_code: Option<String>,
    /// The server's / core's sentence for `error_code`: display only, never match.
    pub error_message: Option<String>,
    pub retry_after_s: Option<u64>,
    /// `Waiting` on an ORDINARY request (server v12): why it is not (or no longer) a recovery. `stopped_device_active` = one of the person's devices
    /// was used during the wait, which stops it (offer "start again" = `recovery_open_wait`); `recovery_factor_required` / `recovery_denied` = what
    /// opening a recovery would be refused with (do not offer it; explain). `None` on an older server.
    pub notice: Option<String>,
    /// `recovery_denied` (as `notice`, `error_code` or a `Denied` phase): when a new authenticator recovery is allowed again (ms since epoch), if the
    /// server said.
    pub denied_until_ms: Option<i64>,
}

#[derive(Default)]
struct Inner {
    hydrated: bool,
    pending_token: Option<String>,
    started_ms: Option<i64>,
    /// The waiting request's nonce: the proof for the v12 outcome route once the session is gone.
    nonce: Option<String>,
}

pub struct RecoveryRt {
    state: watch::Sender<RecoveryState>,
    inner: Mutex<Inner>,
}

impl Default for RecoveryRt {
    fn default() -> Self { Self { state: watch::channel(RecoveryState::default()).0, inner: Mutex::new(Inner::default()) } }
}

/// An alert on an EXISTING device: somebody is recovering the account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryAlert {
    pub device_id: String,
    /// What the new device calls itself (self-asserted, sanitised by the server): show it as "reported as".
    pub device_name: String,
    pub platform: String,
    pub requested_at: Option<String>,
    pub requested_at_ms: Option<i64>,
    pub due_at_ms: Option<i64>,
    pub remaining_s: u64,
    /// Two hours or less to go: the server's SECOND wake push (it sends one 2 h before the recovery is due) means "this is about to complete": word the
    /// notification as such and re-post it (use `device_id` as the notification id so it replaces the first).
    pub due_soon: bool,
    pub expires_at_ms: Option<i64>,
}

/// The server wakes approved devices a second time this long before a recovery is due.
pub const DUE_SOON_S: u64 = 2 * 3600;

fn iso_ms(s: &Option<String>) -> Option<i64> { s.as_deref().and_then(cl_crypto::time::parse_iso_ms) }

fn persist_json(st: &RecoveryState, nonce: Option<&str>) -> String {
    json!({ "device_id": st.device_id, "is_recovery": st.is_recovery, "route": st.route, "started_ms": st.started_ms, "due_ms": st.due_at_ms, "expires_ms": st.expires_at_ms, "nonce": nonce }).to_string()
}

impl Engine {
    fn rec_publish(&self, f: impl FnOnce(&mut RecoveryState)) {
        self.recovery.state.send_modify(|s| { f(s); s.rev += 1; });
    }

    fn rec_set(&self, phase: RecoveryPhase, f: impl FnOnce(&mut RecoveryState)) {
        self.rec_publish(|s| {
            let (rev, route) = (s.rev, s.route.clone());
            *s = RecoveryState { phase, rev, route, ..Default::default() };
            f(s);
        });
    }

    /// A command refused: keep the phase the person can retry from and record the code.
    fn rec_error(&self, e: &AuthError) {
        let (code, message, retry) = match e {
            AuthError::Refused { code, message, retry_after_s } => (code.clone(), message.clone(), *retry_after_s),
            AuthError::Network(_) => ("network".into(), crate::passkeys::NETWORK_TEXT.to_owned(), None),
            AuthError::Internal(m) => ("internal".into(), m.clone(), None),
        };
        self.rec_publish(|s| { s.error_code = Some(code); s.error_message = Some(message); s.retry_after_s = retry; });
    }

    fn rec_clear_error(&self) { self.rec_publish(|s| { s.error_code = None; s.error_message = None; s.retry_after_s = None; }); }

    fn rec_forget(&self) {
        let _ = self.with_store(|s| repo::meta_delete(s.conn(), PERSIST_KEY));
        let mut g = self.recovery.inner.lock().unwrap();
        g.pending_token = None;
        g.started_ms = None;
        g.nonce = None;
    }

    /// Back in a phase the person can retry from, with the refusal recorded.
    fn rec_fail(&self, back_to: RecoveryPhase, e: AuthError) -> AuthError {
        self.rec_publish(|s| s.phase = back_to);
        self.rec_error(&e);
        e
    }

    /// Rebuild `Waiting` after a restart (or after a sign-in another path finished) from what is stored.
    fn rec_hydrate(&self) {
        {
            let mut g = self.recovery.inner.lock().unwrap();
            if g.hydrated { return; }
            g.hydrated = true;
        }
        if self.recovery.state.borrow().phase != RecoveryPhase::Idle { return; }
        let stored = self.meta(PERSIST_KEY).ok().flatten().and_then(|j| serde_json::from_str::<Value>(&j).ok());
        if self.device_id().is_none() || self.api.tokens().is_none() { if stored.is_some() { self.rec_forget(); } return; }
        // A device that is registered but not approved with nothing stored (the sign-in finished through another path, e.g. a confirmed account switch):
        // it IS waiting; what for is the server's to say (`recovery_refresh`).
        let Some(j) = stored.or_else(|| self.device_awaits_approval().then(|| json!({ "device_id": self.device_id() }))) else { return };
        let i = |k: &str| j.get(k).and_then(Value::as_i64);
        self.rec_set(RecoveryPhase::Waiting, |s| {
            s.device_id = j.get("device_id").and_then(Value::as_str).map(str::to_owned);
            s.is_recovery = j.get("is_recovery").and_then(Value::as_bool) == Some(true);
            s.route = j.get("route").and_then(Value::as_str).map(str::to_owned);
            (s.started_ms, s.due_at_ms, s.expires_at_ms) = (i("started_ms"), i("due_ms"), i("expires_ms"));
        });
        self.recovery.inner.lock().unwrap().nonce = j.get("nonce").and_then(Value::as_str).map(str::to_owned);
    }

    /// The current state. `remaining_s` / `ready` are recomputed for this instant.
    pub fn recovery_state(&self) -> RecoveryState {
        self.rec_hydrate();
        let mut s = self.recovery.state.borrow().clone();
        if s.phase == RecoveryPhase::Waiting {
            if let Some(d) = s.due_at_ms {
                let left = (d - now_ms()).max(0);
                s.remaining_s = Some((left as u64).div_ceil(1000));
                s.ready = left == 0;
            }
        }
        s
    }

    /// Be told about changes (a change of `rev`). Hydrates first.
    pub fn recovery_subscribe(&self) -> watch::Receiver<RecoveryState> { self.rec_hydrate(); self.recovery.state.subscribe() }

    /// "Done" on a `Denied` / `Failed` screen, or leaving the recovery screens: back to `Idle`. Does not touch a pending server request.
    pub fn recovery_reset(&self) {
        if matches!(self.recovery.state.borrow().phase, RecoveryPhase::Waiting | RecoveryPhase::SigningIn | RecoveryPhase::Registering) { return; }
        self.passkey_ceremony_cancel();
        self.rec_forget();
        self.rec_set(RecoveryPhase::Idle, |_| {});
    }

    // ── signing in ──

    /// Recovery by passkey, step 1: the options for the platform's get ceremony. `identifier` (email or name) is optional (usernameless otherwise).
    pub async fn recovery_begin_passkey(&self, identifier: Option<&str>) -> Result<(), AuthError> {
        self.rec_hydrate();
        self.rec_clear_error();
        self.rec_set(RecoveryPhase::SigningIn, |s| s.route = Some("passkey".into()));
        match self.passkey_login_begin(identifier).await {
            Ok(c) => { self.rec_set(RecoveryPhase::NeedsPasskey, |s| s.passkey_options_json = Some(c.options_json)); Ok(()) }
            Err(e) => Err(self.rec_fail(RecoveryPhase::Idle, e)),
        }
    }

    /// Step 2: the platform's `AuthenticationResponseJSON`. On success the session is stored, this device registered, and the server asked how it
    /// was received: `Completed` (a passkey approves at once) or `Waiting`. Any refusal consumes the ceremony: begin again.
    pub async fn recovery_passkey_finish(&self, response_json: &str) -> Result<(), AuthError> {
        self.rec_clear_error();
        self.rec_set(RecoveryPhase::Registering, |s| s.route = Some("passkey".into()));
        let (user_id, tokens) = match self.passkey_login_verify(response_json).await {
            Ok(r) => r,
            Err(e) => return Err(self.rec_fail(RecoveryPhase::Idle, e)),
        };
        if let Err(e) = self.finish_sign_in(&user_id, tokens).await {
            return Err(self.rec_fail(RecoveryPhase::Idle, e.into()));
        }
        self.recovery_refresh().await.map(|_| ())
    }

    /// Recovery by authenticator, step 1: email or username and the password. Needs a code next (`NeedsCode`).
    pub async fn recovery_begin_password(&self, identifier: &str, password: &str) -> Result<(), AuthError> {
        self.rec_hydrate();
        self.rec_clear_error();
        self.rec_set(RecoveryPhase::SigningIn, |s| s.route = Some("password".into()));
        match self.sign_in(identifier, password).await {
            Ok(SignInStep::SignedIn) => self.recovery_refresh().await.map(|_| ()),
            Ok(SignInStep::TwoFactorRequired { method, pending_token }) => {
                self.recovery.inner.lock().unwrap().pending_token = Some(pending_token);
                self.rec_set(RecoveryPhase::NeedsCode, |s| s.code_kind = Some(method));
                Ok(())
            }
            Ok(SignInStep::VerificationRequired { email }) => {
                let e = AuthError::refused(codes::EMAIL_VERIFICATION_REQUIRED, "Verify your email address first.");
                self.rec_set(RecoveryPhase::Failed, |s| s.email = Some(email));
                self.rec_error(&e);
                Err(e)
            }
            Err(SyncError::Net(n)) => Err(self.rec_fail(RecoveryPhase::Idle, classify_login_failure(&n, false))),
            Err(other) => Err(self.rec_fail(RecoveryPhase::Idle, other.into())),
        }
    }

    /// Step 2: the 6-digit authenticator (or emailed) code, or a backup code (`is_backup`).
    pub async fn recovery_submit_code(&self, code: &str, is_backup: bool) -> Result<(), AuthError> {
        let Some(token) = self.recovery.inner.lock().unwrap().pending_token.clone() else {
            return Err(AuthError::refused(codes::WRONG_STATE, "Start the recovery again."));
        };
        self.rec_clear_error();
        let kind = self.recovery.state.borrow().code_kind.clone();
        let route = if is_backup { "backup" } else if kind.as_deref() == Some("totp") { "authenticator" } else { "email" };
        self.rec_publish(|s| { s.phase = RecoveryPhase::SigningIn; s.route = Some(route.into()); });
        match self.complete_two_factor(&token, code, is_backup).await {
            Ok(()) => { self.recovery.inner.lock().unwrap().pending_token = None; self.recovery_refresh().await.map(|_| ()) }
            Err(SyncError::Net(n)) => {
                let e = classify_login_failure(&n, true);
                // A lapsed login session cannot take another code: back to the password.
                let back = if e.code() == Some(codes::LOGIN_SESSION_EXPIRED) { self.recovery.inner.lock().unwrap().pending_token = None; RecoveryPhase::Idle } else { RecoveryPhase::NeedsCode };
                Err(self.rec_fail(back, e))
            }
            Err(other) => Err(self.rec_fail(RecoveryPhase::NeedsCode, other.into())),
        }
    }

    /// `NeedsCode` with `code_kind = email`: send the code again.
    pub async fn recovery_resend_email_code(&self) -> Result<(), AuthError> {
        let Some(token) = self.recovery.inner.lock().unwrap().pending_token.clone() else { return Err(AuthError::refused(codes::WRONG_STATE, "Start the recovery again.")) };
        self.resend_two_factor_email(&token).await.map_err(|e| match e { SyncError::Net(n) => classify(&n), o => o.into() })
    }

    // ── the wait ──

    /// Ask the server where this device's request stands and move the state accordingly. Poll it (the existing client polls every 3 s while a wait is on
    /// screen) and call it on app resume: a recovery that is due completes on THIS call (the server executes it on the waiting device's poll).
    pub async fn recovery_refresh(&self) -> Result<RecoveryState, AuthError> {
        self.rec_hydrate();
        if self.device_id().is_none() { return Ok(self.recovery_state()); }
        let was_recovery = self.recovery.state.borrow().is_recovery;
        let a = match self.own_approval_poll().await {
            Ok(a) => a,
            // Offline: the wait goes on; say so without changing the phase.
            Err(SyncError::Net(n)) if n.is_transient() => { let e = AuthError::Network(n.to_string()); self.rec_error(&e); return Err(e); }
            // v12: a Deny (or a self-cancel elsewhere, an expiry) revokes this device's session, so the poll answers 401. Ask how it ended.
            Err(SyncError::Net(cl_net::NetError::Api { status: 401, .. })) if self.recovery.inner.lock().unwrap().nonce.is_some() => return self.rec_outcome(was_recovery).await,
            Err(e) => return Err(self.rec_fail_keep(e.into())),
        };
        self.rec_clear_error();
        let route = self.recovery.state.borrow().route.clone();
        match a.status.as_str() {
            "approved" => {
                let by = a.approval_method.clone();
                let recovery_like = by.as_deref().is_some_and(|m| m == "passkey" || m.starts_with("recovery_"));
                self.rec_forget();
                self.rec_set(RecoveryPhase::Completed, |s| { s.completed_by = by; s.offer_sign_out_others = recovery_like; s.route = route; s.device_id = self.device_id(); });
            }
            "pending" => {
                let (due, exp) = (iso_ms(&a.reset_due_at), iso_ms(&a.expires_at));
                let started = { let mut g = self.recovery.inner.lock().unwrap(); if a.nonce_b64.is_some() { g.nonce = a.nonce_b64.clone(); } *g.started_ms.get_or_insert_with(now_ms) };
                // `recovery_limit` outranks `stopped_device_active`: a recovery that was stopped but cannot be opened again today is "too many requests",
                // not "start again" (found live on iOS: the refusal flashed and the next poll put "Start a new recovery" back).
                let notice = if a.recovery { None } else if a.refusal_code.as_deref() == Some(codes::RECOVERY_LIMIT) { a.refusal_code.clone() } else { a.flag_code.clone().or_else(|| a.refusal_code.clone()) };
                self.rec_set(RecoveryPhase::Waiting, |s| {
                    s.device_id = self.device_id();
                    s.is_recovery = a.recovery;
                    s.started_ms = Some(started);
                    s.due_at_ms = due;
                    s.expires_at_ms = exp;
                    s.approval_code = a.code.clone();
                    s.route = route;
                    s.notice = notice;
                    s.denied_until_ms = iso_ms(&a.denied_until);
                });
                let st = self.recovery.state.borrow().clone();
                let nonce = self.recovery.inner.lock().unwrap().nonce.clone();
                let _ = self.with_store(|s| repo::meta_set(s.conn(), PERSIST_KEY, &persist_json(&st, nonce.as_deref())));
            }
            "denied" | "revoked" => {
                self.rec_forget();
                let code = if was_recovery { codes::RECOVERY_DENIED } else { codes::REQUEST_DENIED };
                self.rec_set(RecoveryPhase::Denied, |s| { s.error_code = Some(code.into()); s.error_message = Some("This request was refused or removed from one of your devices.".into()); });
            }
            "expired" => {
                self.rec_forget();
                self.rec_set(RecoveryPhase::Failed, |s| { s.error_code = Some(codes::REQUEST_EXPIRED.into()); s.error_message = Some("This request ran out. Sign in again.".into()); });
            }
            _ => {}
        }
        Ok(self.recovery_state())
    }

    /// The session is gone while waiting: read the terminal outcome (v12 `POST /devices/:id/outcome`, unauthenticated, proof = the nonce) and end the
    /// flow on it. A 404 (no outcome on record, or an older server) still ends it: `request_ended`, nothing specific said.
    async fn rec_outcome(&self, was_recovery: bool) -> Result<RecoveryState, AuthError> {
        let (Some(me), Some(nonce)) = (self.device_id(), self.recovery.inner.lock().unwrap().nonce.clone()) else { return Ok(self.recovery_state()) };
        let v = match self.own_request_outcome(&me, &nonce).await {
            Ok(v) => v,
            Err(SyncError::Net(n)) if n.is_transient() => { let e = AuthError::Network(n.to_string()); self.rec_error(&e); return Err(e); }
            Err(e) => return Err(self.rec_fail_keep(e.into())),
        };
        self.rec_forget();
        let status = v.as_ref().and_then(|v| v.get("status")).and_then(Value::as_str).unwrap_or("");
        let until = iso_ms(&v.as_ref().and_then(|v| v.get("denied_until")).and_then(Value::as_str).map(str::to_owned));
        let recovery_code = v.as_ref().and_then(|v| v.get("code")).and_then(Value::as_str) == Some(codes::RECOVERY_DENIED);
        match status {
            "denied" => {
                let code = if recovery_code || was_recovery { codes::RECOVERY_DENIED } else { codes::REQUEST_DENIED };
                self.rec_set(RecoveryPhase::Denied, |s| { s.error_code = Some(code.into()); s.error_message = Some("One of your devices refused this request.".into()); s.denied_until_ms = until; });
            }
            "expired" => self.rec_set(RecoveryPhase::Failed, |s| { s.error_code = Some(codes::REQUEST_EXPIRED.into()); s.error_message = Some("This request ran out. Sign in again.".into()); }),
            // `cancelled` (withdrawn by this device elsewhere), `revoked` (removed), or no outcome on record.
            _ => self.rec_set(RecoveryPhase::Failed, |s| { s.error_code = Some(codes::REQUEST_ENDED.into()); s.error_message = Some("This request ended. Sign in again.".into()); }),
        }
        Ok(self.recovery_state())
    }

    /// A refresh failed in a way that is not "offline": record it, keep the phase.
    fn rec_fail_keep(&self, e: AuthError) -> AuthError { self.rec_error(&e); e }

    /// "I can't use another device" on an ordinary pending request: ask the server to open the recovery (needs the authenticator or a passkey on THIS
    /// session). Refusals: `recovery_factor_required` (this session signed in with a password and an emailed code only), `recovery_denied` (a
    /// recovery was recently denied), `device_approval_expired`.
    pub async fn recovery_open_wait(&self) -> Result<(), AuthError> {
        self.rec_clear_error();
        match self.request_device_reset().await {
            Ok(_) => self.recovery_refresh().await.map(|_| ()),
            Err(SyncError::Net(n)) => Err(self.rec_fail_keep(classify(&n))),
            Err(e) => Err(self.rec_fail_keep(e.into())),
        }
    }

    /// Give the recovery up on this device: withdraw the request (v12 `cancel-pending`: not a Deny, so no cooldown; an older server answers 404 and the
    /// request lapses by itself), then sign out. If the request was approved meanwhile (409), nothing is given up: the state moves to `Completed`.
    pub async fn recovery_cancel(&self) {
        let phase = self.recovery.state.borrow().phase;
        // The request is dead on the server after a withdrawal, a Deny, an expiry or a removal. Its device row is gone, so sign-out's own revoke
        // cannot run and `device_pending` would keep the dead id: the next sign-in on this phone must register a fresh device (found live on the
        // emulator: the second recovery polled the withdrawn row forever).
        let mut dead = matches!(phase, RecoveryPhase::Denied | RecoveryPhase::Failed);
        if phase == RecoveryPhase::Waiting && self.device_id().is_some() && self.api.tokens().is_some() {
            match self.cancel_own_pending().await {
                Err(SyncError::Net(cl_net::NetError::Api { status: 409, .. })) => {
                    let _ = self.recovery_refresh().await;
                    if self.recovery.state.borrow().phase == RecoveryPhase::Completed { return; }
                }
                Ok(true) => dead = true,
                _ => {}
            }
        }
        self.passkey_ceremony_cancel();
        self.rec_forget();
        let _ = self.sign_out().await;
        if dead && self.device_awaits_approval() { let _ = self.forget_device_identity(); }
        self.rec_set(RecoveryPhase::Idle, |_| {});
    }

    // ── an existing device ──

    /// Recoveries in progress on this account, read from `GET /devices/pending` (the server's record). Call it on `OwnDataChanged("device_trust")`
    /// (the gateway's `device:recovery_pending` is only a trigger) and when a content-free wake push arrives. Nothing here is taken from a push.
    pub async fn recovery_alerts(&self) -> Result<Vec<RecoveryAlert>, AuthError> {
        let now = now_ms();
        let list = self.pending_devices().await.map_err(AuthError::from)?;
        Ok(list.into_iter().filter(|p| p.recovery).map(|p| {
            let due = iso_ms(&p.reset_due_at);
            let remaining = due.map(|d| ((d - now).max(0) as u64).div_ceil(1000)).unwrap_or(0);
            RecoveryAlert {
                device_id: p.device_id, device_name: p.device_name, platform: p.platform, requested_at_ms: iso_ms(&p.requested_at), requested_at: p.requested_at,
                due_at_ms: due, remaining_s: remaining, due_soon: due.is_some() && remaining <= DUE_SOON_S, expires_at_ms: iso_ms(&p.expires_at),
            }
        }).collect())
    }

    /// "Deny" / "This wasn't me": cancels the recovery and revokes the new device (a signed decision, like every approval). The server then refuses a
    /// new AUTHENTICATOR recovery on the account for `RECOVERY_DENY_COOLDOWN_HOURS` (24); a passkey sign-in or approval from a device still works.
    pub async fn recovery_deny(&self, device_id: &str) -> Result<(), AuthError> {
        let p = self.pending_devices().await.map_err(AuthError::from)?.into_iter().find(|p| p.device_id == device_id)
            .ok_or_else(|| AuthError::refused(codes::REQUEST_NO_LONGER_PENDING, "That recovery is no longer pending."))?;
        let (sig, ts) = self.sign_decision(&p, false).map_err(AuthError::from)?;
        let body = json!({ "approver_sig_b64": sig, "approver_ts": ts });
        match self.api.request::<Value>(Method::POST, &format!("/devices/{device_id}/cancel-reset"), Some(&body), true).await {
            Ok(_) => { self.emit(EngineEvent::OwnDataChanged(crate::device_trust::SLOT.into())); Ok(()) }
            // `BadRequestException('No device reset is scheduled ...')` and `('Device is already approved')`: no code on either.
            Err(NetError::Api { status: 400, message, .. }) => Err(AuthError::refused(codes::NO_RECOVERY_SCHEDULED, &message)),
            Err(NetError::Api { status: 404, code, message, .. }) if code.as_deref() != Some(codes::DEVICE_APPROVAL_EXPIRED) => Err(AuthError::refused(codes::REQUEST_NO_LONGER_PENDING, &message)),
            Err(e) => Err(classify(&e)),
        }
    }

    // ── gateway events ──

    /// `device:approval_resolved` for THIS device (a Deny / expiry / approval reaching the waiting device before its next poll).
    pub(crate) fn recovery_on_resolved(&self, data: &Value) {
        let Some(me) = self.device_id() else { return };
        if data.get("device_id").and_then(Value::as_str) != Some(me.as_str()) { return; }
        let (phase, was_recovery) = { let s = self.recovery.state.borrow(); (s.phase, s.is_recovery) };
        if phase != RecoveryPhase::Waiting { return; }
        match data.get("status").and_then(Value::as_str) {
            Some("denied") => {
                self.rec_forget();
                let code = if was_recovery { codes::RECOVERY_DENIED } else { codes::REQUEST_DENIED };
                self.rec_set(RecoveryPhase::Denied, |s| { s.error_code = Some(code.into()); s.error_message = Some("One of your devices refused this request.".into()); });
            }
            Some("expired") => {
                self.rec_forget();
                self.rec_set(RecoveryPhase::Failed, |s| { s.error_code = Some(codes::REQUEST_EXPIRED.into()); s.error_message = Some("This request ran out. Sign in again.".into()); });
            }
            Some("approved") => { if let Ok(h) = tokio::runtime::Handle::try_current() { let e = self.arc(); h.spawn(async move { let _ = e.recovery_refresh().await; }); } }
            _ => {}
        }
    }
}

/// Server v14 `account:passkey_changed { action, label, by_device_id, at }` ("a passkey was added to / removed from your account"), re-serialised with
/// only what the notice shows: the label is the person's own text for the passkey, so it is length-capped and stripped of control and bidi
/// characters. `None` for a malformed event. Not announced to the device that made the change (`by_device_id == own`): the platform compares.
pub fn passkey_changed_json(d: &Value) -> Option<String> {
    let action = d.get("action")?.as_str()?;
    if action != "added" && action != "removed" { return None; }
    let at: String = d.get("at")?.as_str()?.chars().filter(|c| !c.is_control()).take(40).collect();
    if at.is_empty() { return None; }
    let label: String = d.get("label").and_then(Value::as_str).unwrap_or("").chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).take(64).collect();
    let label = label.trim();
    let by: Option<String> = d.get("by_device_id").and_then(Value::as_str).filter(|b| !b.is_empty() && b.len() <= 128).map(str::to_owned);
    Some(json!({ "action": action, "label": if label.is_empty() { "Passkey" } else { label }, "by_device_id": by, "at": at }).to_string())
}

/// `device:recovery_signin` ("a new device was added by recovery") re-serialised with only the fields the notice shows, length-capped and stripped of
/// control characters (the labels are what the NEW device claimed about itself). `None` for a malformed event. The `Live` event carries it; the notice
/// offers "Sign it out" (`revoke_device(device_id)`) and, after an authenticator recovery, "Sign out all other devices".
pub fn recovery_signin_json(d: &Value) -> Option<String> {
    let f = |k: &str, max: usize| -> Option<String> { Some(d.get(k)?.as_str()?.chars().filter(|c| !c.is_control()).take(max).collect()) };
    let method = f("method", 32)?;
    if !matches!(method.as_str(), "passkey" | "authenticator" | "authenticator_idle") { return None; }
    Some(json!({ "device_id": f("device_id", 64)?, "device_name": f("device_name", 80)?, "platform": f("platform", 40).unwrap_or_default(), "method": method, "at": f("at", 40)? }).to_string())
}
