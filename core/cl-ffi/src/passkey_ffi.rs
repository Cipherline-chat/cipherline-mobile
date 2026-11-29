//! FFI for passkeys and account recovery (docs/handoff/near-core-3.md). The state machine and every rule live in `cl_sync::{passkeys, recovery}`;
//! this file carries them across the boundary.
//!
//! * The PLATFORM runs the WebAuthn ceremony (Credential Manager / AuthenticationServices): it is handed the options JSON and returns the credential
//!   JSON. The core never sees a key.
//! * Refusals are [`AuthErrorFfi::Refused`] with a stable machine `code` (see [`auth_error_codes`]); switch on `code`, show `text` only as a fallback.
//! * Recovery is ONE observable [`RecoveryStateFfi`] (poll `recovery_state()` or listen); each command also returns its error, and leaves the same code in the state.
use std::sync::Arc;

use cl_sync::passkeys as pk;
use cl_sync::recovery as rc;

use super::ClEngine;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum AuthErrorFfi {
    /// The server (or the core's own check) said no for a reason the person can act on. `code`: a stable machine code, see `auth_error_codes()`.
    /// `text`: the server's / core's sentence, for display only (NOT named `message`: that collides with Kotlin's `Throwable.message`). `retry_after_s`: set on `rate_limited` and the throttled sign-in codes.
    #[error("{text}")]
    Refused { code: String, text: String, retry_after_s: Option<u64> },
    /// Nothing reached a verdict (offline, timeout): offer "Try again".
    #[error("{text}")]
    Network { text: String },
    #[error("{text}")]
    Internal { text: String },
}

impl From<pk::AuthError> for AuthErrorFfi {
    fn from(e: pk::AuthError) -> Self {
        match e {
            pk::AuthError::Refused { code, message, retry_after_s } => AuthErrorFfi::Refused { code, text: message, retry_after_s },
            pk::AuthError::Network(_) => AuthErrorFfi::Network { text: pk::NETWORK_TEXT.into() },
            pk::AuthError::Internal(message) => AuthErrorFfi::Internal { text: message },
        }
    }
}

fn join(e: tokio::task::JoinError) -> AuthErrorFfi { AuthErrorFfi::Internal { text: e.to_string() } }

/// Every machine code a passkey / recovery call can refuse with, for exhaustive `when` / `switch` tests on the platform side.
#[uniffi::export]
pub fn auth_error_codes() -> Vec<String> { pk::codes::ALL.iter().map(|c| (*c).to_owned()).collect() }

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct PasskeyFfi {
    pub id: String,
    pub label: String,
    pub created_at: Option<String>,
    pub last_used_at: Option<String>,
    /// `singleDevice` | `multiDevice`.
    pub device_type: Option<String>,
    pub backed_up: bool,
    pub transports: Vec<String>,
    /// The server stopped accepting it (a cloned authenticator): say so and offer to remove it.
    pub flagged: bool,
}

fn pk_out(p: pk::PasskeyView) -> PasskeyFfi {
    PasskeyFfi { id: p.id, label: p.label, created_at: p.created_at, last_used_at: p.last_used_at, device_type: p.device_type, backed_up: p.backed_up, transports: p.transports, flagged: p.flagged }
}

/// What the platform runs. `options_json` goes to Credential Manager / `ASAuthorizationPlatformPublicKeyCredentialProvider` unchanged.
#[derive(uniffi::Record, Clone, Debug)]
pub struct PasskeyCeremonyFfi {
    pub options_json: String,
    pub expires_in_s: u32,
}

/// The proof of presence for adding / removing a passkey: the authenticator (or backup) code when `FactorStatusFfi.step_up == "code"`, else the password.
#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct StepUpFfi {
    pub code: Option<String>,
    pub password: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct FactorStatusFfi {
    /// The server reported it. `false` on an older server: nothing else here means anything and no prompt is due.
    pub known: bool,
    pub has_factor: bool,
    /// `authenticator` and/or `passkey`.
    pub factors: Vec<String>,
    pub passkeys_enabled: bool,
    pub factor_required: bool,
    /// The account has neither an authenticator nor a passkey.
    pub needs_factor: bool,
    /// Drive the set-up prompt from THIS: `needs_factor` and not dismissed lately.
    pub prompt_due: bool,
    pub dismissible: bool,
    pub snoozed_until_ms: Option<i64>,
    /// `code` | `password`: which proof `passkey_register_begin` / `passkey_remove` want.
    pub step_up: String,
    /// Server v12: "Required from {date}" (ms since epoch). Once passed, `factor_required` is true and the prompt is not dismissible.
    #[uniffi(default = None)]
    pub required_from_ms: Option<i64>,
    #[uniffi(default = false)]
    pub has_passkey: bool,
    #[uniffi(default = false)]
    pub has_authenticator: bool,
}

fn factor_out(f: pk::FactorStatus) -> FactorStatusFfi {
    FactorStatusFfi { known: f.known, has_factor: f.has_factor, factors: f.factors, passkeys_enabled: f.passkeys_enabled, factor_required: f.factor_required, needs_factor: f.needs_factor,
        prompt_due: f.prompt_due, dismissible: f.dismissible, snoozed_until_ms: f.snoozed_until_ms, step_up: f.step_up,
        required_from_ms: f.required_from_ms, has_passkey: f.has_passkey, has_authenticator: f.has_authenticator }
}

/// The whole observable state of a recovery sign-in. `phase`: idle | signing_in | needs_code | needs_passkey | registering | waiting | completed | denied | failed.
#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct RecoveryStateFfi {
    pub phase: String,
    pub rev: u64,
    /// `passkey` | `password` | `authenticator` | `backup` | `email`.
    pub route: Option<String>,
    /// `needs_code`: `totp` (authenticator app; a backup code is also accepted) | `email`.
    pub code_kind: Option<String>,
    /// `needs_passkey`: the platform's get-ceremony options.
    pub passkey_options_json: Option<String>,
    pub device_id: Option<String>,
    /// `waiting`: a recovery wait (it completes at `due_at_ms` unless an existing device Denies it) rather than an ordinary approval request.
    pub is_recovery: bool,
    pub started_ms: Option<i64>,
    /// When the recovery completes (ms since epoch, the server's `reset_due_at`). Count down to this locally.
    pub due_at_ms: Option<i64>,
    pub expires_at_ms: Option<i64>,
    /// Seconds to `due_at_ms` at the moment of this snapshot.
    pub remaining_s: Option<u64>,
    /// The wait is over: call `recovery_refresh()` and it completes.
    pub ready: bool,
    /// An ordinary request: the six digits to read on the approving device.
    pub approval_code: Option<String>,
    /// `completed`: `passkey` | `recovery_wait` | `recovery_idle` | `device` | `link_ble` | `link_lan` | ...
    pub completed_by: Option<String>,
    /// After a recovery: offer "Sign out other devices" (`revoke_other_devices`).
    pub offer_sign_out_others: bool,
    /// `email_verification_required`: the address to verify.
    pub email: Option<String>,
    /// The last command's refusal code (cleared when the next command starts).
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub retry_after_s: Option<u64>,
    /// Server v12, `waiting` on an ordinary request: `stopped_device_active` (a device was used during the wait, which stopped the recovery; offer
    /// `recovery_open_wait` to start again) | `recovery_factor_required` | `recovery_denied` (opening a recovery would be refused: explain, don't offer).
    #[uniffi(default = None)]
    pub notice: Option<String>,
    /// `recovery_denied`: when a new authenticator recovery may start (ms since epoch), if known.
    #[uniffi(default = None)]
    pub denied_until_ms: Option<i64>,
}

pub(crate) fn rc_out(s: rc::RecoveryState) -> RecoveryStateFfi {
    RecoveryStateFfi {
        phase: s.phase.as_str().into(), rev: s.rev, route: s.route, code_kind: s.code_kind, passkey_options_json: s.passkey_options_json, device_id: s.device_id, is_recovery: s.is_recovery,
        started_ms: s.started_ms, due_at_ms: s.due_at_ms, expires_at_ms: s.expires_at_ms, remaining_s: s.remaining_s, ready: s.ready, approval_code: s.approval_code, completed_by: s.completed_by,
        offer_sign_out_others: s.offer_sign_out_others, email: s.email, error_code: s.error_code, error_message: s.error_message, retry_after_s: s.retry_after_s,
        notice: s.notice, denied_until_ms: s.denied_until_ms,
    }
}

#[uniffi::export(with_foreign)]
pub trait RecoveryListener: Send + Sync {
    fn on_state(&self, state: RecoveryStateFfi);
}

/// An alert on an EXISTING device: somebody is recovering the account.
#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct RecoveryAlertFfi {
    pub device_id: String,
    /// What the new device calls itself: show it as "reported as".
    pub device_name: String,
    pub platform: String,
    pub requested_at: Option<String>,
    pub requested_at_ms: Option<i64>,
    pub due_at_ms: Option<i64>,
    pub remaining_s: u64,
    /// 2 h or less to go (the server's second wake): re-post the notification with `device_id` as its id.
    pub due_soon: bool,
    pub expires_at_ms: Option<i64>,
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    // ── passkeys: management (signed in, on an approved device) ──
    pub async fn passkeys_list(&self) -> Result<Vec<PasskeyFfi>, AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.passkeys_list().await }).await.map_err(join)??.into_iter().map(pk_out).collect())
    }

    /// Step 1 of adding a passkey: the proof of presence, then the options for the platform's create ceremony.
    pub async fn passkey_register_begin(&self, proof: StepUpFfi) -> Result<PasskeyCeremonyFfi, AuthErrorFfi> {
        let e = self.engine.clone();
        let c = self.rt.spawn(async move { e.passkey_register_begin(&pk::StepUp { code: proof.code, password: proof.password }).await }).await.map_err(join)??;
        Ok(PasskeyCeremonyFfi { options_json: c.options_json, expires_in_s: c.expires_in_s })
    }

    /// Step 2: the platform's registration response JSON.
    pub async fn passkey_register_finish(&self, response_json: String, label: Option<String>) -> Result<PasskeyFfi, AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(pk_out(self.rt.spawn(async move { e.passkey_register_finish(&response_json, label.as_deref()).await }).await.map_err(join)??))
    }

    pub async fn passkey_rename(&self, id: String, label: String) -> Result<PasskeyFfi, AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(pk_out(self.rt.spawn(async move { e.passkey_rename(&id, &label).await }).await.map_err(join)??))
    }

    pub async fn passkey_remove(&self, id: String, proof: StepUpFfi) -> Result<(), AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.passkey_remove(&id, &pk::StepUp { code: proof.code, password: proof.password }).await }).await.map_err(join)??)
    }

    /// The platform sheet was dismissed or failed: forget the open ceremony (nothing is sent).
    pub fn passkey_ceremony_cancel(&self) { self.engine.passkey_ceremony_cancel() }

    // ── how the account can be recovered, and the set-up prompt ──
    pub async fn recovery_factor_status(&self) -> Result<FactorStatusFfi, AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(factor_out(self.rt.spawn(async move { e.recovery_factor_status().await }).await.map_err(join)??))
    }

    /// "Not now" on the set-up prompt: it returns in a week. Refused (`forbidden`) while the server requires a factor.
    pub async fn recovery_factor_prompt_dismiss(&self) -> Result<FactorStatusFfi, AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(factor_out(self.rt.spawn(async move { e.recovery_factor_prompt_dismiss().await }).await.map_err(join)??))
    }

    // ── recovery: the new device ──
    pub fn recovery_state(&self) -> RecoveryStateFfi { rc_out(self.engine.recovery_state()) }

    /// Be told about every state change (called on a core thread; hop to the UI thread). Replaces a previous listener.
    pub fn recovery_set_listener(&self, listener: Arc<dyn RecoveryListener>) {
        let mut rx = self.engine.recovery_subscribe();
        let e = self.engine.clone();
        self.rt.spawn(async move {
            let _keep = &e;
            listener.on_state(rc_out(e.recovery_state()));
            while rx.changed().await.is_ok() { let _ = rx.borrow_and_update(); listener.on_state(rc_out(e.recovery_state())); }
        });
    }

    /// Recovery by passkey, step 1 -> `needs_passkey` with `passkey_options_json`.
    pub async fn recovery_begin_passkey(&self, identifier: Option<String>) -> Result<(), AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.recovery_begin_passkey(identifier.as_deref()).await }).await.map_err(join)??)
    }

    /// Step 2: the platform's authentication response JSON -> `completed` (a passkey approves at once) or `waiting`.
    pub async fn recovery_passkey_finish(&self, response_json: String) -> Result<(), AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.recovery_passkey_finish(&response_json).await }).await.map_err(join)??)
    }

    /// Recovery by authenticator, step 1: email or username and the password -> `needs_code`.
    pub async fn recovery_begin_password(&self, identifier: String, password: String) -> Result<(), AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.recovery_begin_password(&identifier, &password).await }).await.map_err(join)??)
    }

    /// Step 2: the authenticator / emailed code, or a backup code (`is_backup`) -> `waiting` (or `completed` on an idle account).
    pub async fn recovery_submit_code(&self, code: String, is_backup: bool) -> Result<(), AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.recovery_submit_code(&code, is_backup).await }).await.map_err(join)??)
    }

    pub async fn recovery_resend_email_code(&self) -> Result<(), AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.recovery_resend_email_code().await }).await.map_err(join)??)
    }

    /// Ask the server where this device's request stands (poll while the wait is on screen; call on app resume). A due recovery completes on this call.
    pub async fn recovery_refresh(&self) -> Result<RecoveryStateFfi, AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(rc_out(self.rt.spawn(async move { e.recovery_refresh().await }).await.map_err(join)??))
    }

    /// "I can't use another device" on an ordinary waiting request: ask the server to open the recovery (needs the authenticator or a passkey on this
    /// session). Refusals: `recovery_factor_required`, `recovery_denied`, `device_approval_expired`.
    pub async fn recovery_open_wait(&self) -> Result<(), AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.recovery_open_wait().await }).await.map_err(join)??)
    }

    /// Give the recovery up on this device: withdraws the request (server v12 `cancel-pending`, no cooldown), signs out and forgets the wait. If it
    /// was approved meanwhile the state moves to `completed` instead.
    pub async fn recovery_cancel(&self) -> Result<(), AuthErrorFfi> {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.recovery_cancel().await }).await.map_err(join)?;
        Ok(())
    }

    /// Leave a `denied` / `failed` / `completed` screen: back to `idle`.
    pub fn recovery_reset(&self) { self.engine.recovery_reset() }

    // ── recovery: an existing device ──
    /// Recoveries in progress on the account (read on `OwnDataChanged("device_trust")` and when a wake push arrives).
    pub async fn recovery_alerts(&self) -> Result<Vec<RecoveryAlertFfi>, AuthErrorFfi> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.recovery_alerts().await }).await.map_err(join)??;
        Ok(v.into_iter().map(|a| RecoveryAlertFfi { device_id: a.device_id, device_name: a.device_name, platform: a.platform, requested_at: a.requested_at, requested_at_ms: a.requested_at_ms,
            due_at_ms: a.due_at_ms, remaining_s: a.remaining_s, due_soon: a.due_soon, expires_at_ms: a.expires_at_ms }).collect())
    }

    /// "Deny": cancels the recovery and removes the new device (a signed decision). Refusals: `request_no_longer_pending`, `no_recovery_scheduled`,
    /// `device_approval_expired`, `device_approval_bad_signature`.
    pub async fn recovery_deny(&self, device_id: String) -> Result<(), AuthErrorFfi> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.recovery_deny(&device_id).await }).await.map_err(join)??)
    }
}
