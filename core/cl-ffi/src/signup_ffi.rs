//! FFI for account creation and password reset (core/cl-sync/src/signup.rs). Its own file so it
//! merges cleanly with the other lanes.
use super::{join, ClEngine, ClError};

#[derive(uniffi::Record)]
pub struct PasswordStrengthFfi {
    /// 0–4; registration and reset need 3.
    pub score: u8,
    pub warning: String,
    pub suggestions: Vec<String>,
    /// score ≥ 3.
    pub acceptable: bool,
    /// Desktop's "Password too weak. …" line, empty when acceptable.
    pub message: String,
}

/// Live strength of a password (zxcvbn, the server's own gate). `hint` = the email's local part.
#[uniffi::export]
pub fn password_strength(password: String, hint: String) -> PasswordStrengthFfi {
    let hints: Vec<&str> = if hint.is_empty() { vec![] } else { vec![hint.as_str()] };
    let s = cl_sync::signup::password_strength(&password, &hints);
    let acceptable = s.score >= cl_sync::signup::MIN_PASSWORD_SCORE;
    let message = if acceptable { String::new() } else { cl_sync::signup::weak_password_message(&s) };
    PasswordStrengthFfi { score: s.score, warning: s.warning, suggestions: s.suggestions, acceptable, message }
}

#[derive(uniffi::Enum)]
pub enum AgeCheckFfi {
    Ok,
    Invalid,
    Under13,
}

/// The date-of-birth gate for `YYYY-MM-DD` (hard block under 13; the date is never stored).
#[uniffi::export]
pub fn check_date_of_birth(dob: String) -> AgeCheckFfi {
    match cl_sync::signup::check_dob(&dob, cl_net::api::now_ms()) {
        cl_sync::signup::AgeCheck::Ok => AgeCheckFfi::Ok,
        cl_sync::signup::AgeCheck::Invalid => AgeCheckFfi::Invalid,
        cl_sync::signup::AgeCheck::Under13 => AgeCheckFfi::Under13,
    }
}

#[uniffi::export]
pub fn under_13_message() -> String {
    cl_sync::signup::UNDER_13_MESSAGE.into()
}

#[derive(uniffi::Record)]
pub struct SignUpDoneFfi {
    pub trial_granted: bool,
    pub referral_applied: bool,
    pub bonus_days: u32,
    /// The account has a temporary `user_<hex>` name until the person picks one.
    pub username_pending: bool,
}

#[derive(uniffi::Record)]
pub struct ReferralInfoFfi {
    pub valid: bool,
    /// `Name#1234`.
    pub referrer: Option<String>,
}

#[derive(uniffi::Record)]
pub struct ResetStartFfi {
    pub reset_token: String,
    /// The account has an authenticator: ask for its code (or a backup code) next.
    pub requires_two_factor: bool,
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Register (solves the server's proof-of-work off the UI thread). Returns the normalised
    /// email the 6-digit code was sent to.
    pub async fn sign_up_start(&self, email: String, password: String, date_of_birth: String, turnstile_token: Option<String>) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.sign_up_start(&email, &password, &date_of_birth, turnstile_token.as_deref()).await }).await.map_err(join)??)
    }

    pub async fn resend_verification_email(&self, email: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.resend_verification(&email).await }).await.map_err(join)??)
    }

    /// Verify the emailed code, create the account and register this device. Signed in afterwards.
    pub async fn sign_up_finish(&self, email: String, code: String, referral_code: Option<String>) -> Result<SignUpDoneFfi, ClError> {
        let e = self.engine.clone();
        let d = self.rt.spawn(async move { e.sign_up_finish(&email, &code, referral_code.as_deref()).await }).await.map_err(join)??;
        Ok(SignUpDoneFfi { trial_granted: d.trial_granted, referral_applied: d.referral_applied, bonus_days: d.bonus_days, username_pending: d.username_pending })
    }

    pub async fn resolve_referral(&self, code: String) -> Result<ReferralInfoFfi, ClError> {
        let e = self.engine.clone();
        let r = self.rt.spawn(async move { e.resolve_referral(&code).await }).await.map_err(join)??;
        Ok(ReferralInfoFfi { valid: r.valid, referrer: r.referrer })
    }

    pub async fn forgot_password(&self, email: String, turnstile_token: Option<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.forgot_password(&email, turnstile_token.as_deref()).await }).await.map_err(join)??)
    }

    pub async fn verify_reset_code(&self, email: String, code: String) -> Result<ResetStartFfi, ClError> {
        let e = self.engine.clone();
        let r = self.rt.spawn(async move { e.verify_reset_code(&email, &code).await }).await.map_err(join)??;
        Ok(ResetStartFfi { reset_token: r.reset_token, requires_two_factor: r.requires_2fa })
    }

    /// Returns the upgraded reset token.
    pub async fn verify_reset_two_factor(&self, reset_token: String, code: String, is_backup_code: bool) -> Result<String, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.verify_reset_2fa(&reset_token, &code, is_backup_code).await }).await.map_err(join)??)
    }

    pub async fn reset_password(&self, reset_token: String, new_password: String, sign_out_other_devices: bool) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.reset_password(&reset_token, &new_password, sign_out_other_devices).await }).await.map_err(join)??)
    }
}
