//! Account creation and password reset (desktop `AuthScreen.tsx`, server `auth.controller.ts`).
//!
//! Flow: `register-challenge` → solve PoW (server contract, `cl_crypto::pow`) → `register`
//! (emails a 6-digit code) → `verify-email` → `finalize` (creates the account, returns tokens)
//! → the ordinary device registration + key upload (`finish_sign_in`).
use cl_crypto::pow;
use cl_net::auth_ext::RegisterRequest;
use cl_net::{NetError, TokenPair};

use crate::engine::Engine;
use crate::{Result, SyncError};

/// zxcvbn result in the shape the UI needs (score 0–4, the warning, and suggestions).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordStrength {
    pub score: u8,
    pub warning: String,
    pub suggestions: Vec<String>,
}

/// The server rejects registration / reset below this.
pub const MIN_PASSWORD_SCORE: u8 = 3;

pub fn password_strength(password: &str, user_inputs: &[&str]) -> PasswordStrength {
    let e = zxcvbn::zxcvbn(password, user_inputs);
    let (warning, suggestions) = match e.feedback() {
        Some(f) => (f.warning().map(|w| w.to_string()).unwrap_or_default(), f.suggestions().iter().map(|s| s.to_string()).collect()),
        None => (String::new(), Vec::new()),
    };
    PasswordStrength { score: u8::from(e.score()), warning, suggestions }
}

/// Desktop's copy when the password is too weak.
pub fn weak_password_message(s: &PasswordStrength) -> String {
    let fb = if s.warning.is_empty() { "Use a stronger password." } else { s.warning.as_str() };
    format!("Password too weak. {fb}")
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `YYYY-MM-DD` → milliseconds at UTC midnight (what the server's `Date.parse` reads), or None
/// for a malformed or impossible date.
pub fn parse_dob_ms(dob: &str) -> Option<i64> {
    let mut it = dob.split('-');
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, m, d): (i64, i64, i64) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    if !(1..=12).contains(&m) || d < 1 {
        return None;
    }
    let dim = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
    };
    if d > dim {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86_400_000)
}

/// What the age gate says about a date of birth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgeCheck {
    Ok,
    Invalid,
    /// Under 13: registration is hard-blocked (COPPA).
    Under13,
}

/// The server's rule: `(now - dob) / 86 400 000 days < 13 × 365.25` → blocked.
pub fn check_dob(dob: &str, now_ms: i64) -> AgeCheck {
    match parse_dob_ms(dob) {
        None => AgeCheck::Invalid,
        Some(ms) if ms > now_ms => AgeCheck::Invalid,
        Some(ms) if ((now_ms - ms) as f64) / 86_400_000.0 < 13.0 * 365.25 => AgeCheck::Under13,
        Some(_) => AgeCheck::Ok,
    }
}

pub const UNDER_13_MESSAGE: &str = "You must be at least 13 years old to register.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignUpDone {
    pub trial_granted: bool,
    pub referral_applied: bool,
    pub bonus_days: u32,
    pub username_pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferralInfo {
    pub valid: bool,
    /// `Name#1234` when valid.
    pub referrer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetStart {
    pub reset_token: String,
    pub requires_2fa: bool,
}

/// The server's own words, except where they are an engineering phrase a person cannot act on. Only sign-up
/// screens use this (other flows match on the raw text, e.g. the profile editor's "Too Many").
pub fn signup_error(e: NetError) -> SyncError {
    match &e {
        // @nestjs/throttler's body is literally "ThrottlerException: Too Many Requests".
        NetError::Api { status: 429, message, .. } if message.starts_with("ThrottlerException") => {
            SyncError::State("Too many attempts. Wait a minute, then try again.".into())
        }
        // The version gate: body is `{"message":"Upgrade Required"}`.
        NetError::Api { status: 426, .. } => SyncError::State("This version of Cipherline is out of date. Update the app, then try again.".into()),
        NetError::Api { status: 401, code, message, .. } if code.as_deref() == Some("attestation_required") || message.starts_with("Client attestation") => {
            SyncError::State("This copy of Cipherline couldn't be verified. Install it from the App Store or Google Play, then try again.".into())
        }
        _ => SyncError::Net(e),
    }
}

/// `register` answers 200 `{"status":"verification_required"}` once the code email is on its way. Anything else
/// must not open the "enter the code we emailed you" screen: the person would wait for a message that was never sent.
pub fn verification_was_sent(reply: &serde_json::Value) -> bool {
    reply.get("status").and_then(|s| s.as_str()) == Some("verification_required")
}

pub const NOT_SENT_MESSAGE: &str = "Cipherline couldn't confirm that the verification email was sent. Try again in a moment.";

fn norm_email(e: &str) -> String {
    e.trim().to_lowercase()
}

impl Engine {
    /// Step 1: validate locally, solve the proof-of-work the server asks for, and `register`
    /// (the server emails a 6-digit code). `dob` is `YYYY-MM-DD` and goes to the server only.
    pub async fn sign_up_start(&self, email: &str, password: &str, dob: &str, turnstile_token: Option<&str>) -> Result<String> {
        match check_dob(dob, cl_net::api::now_ms()) {
            AgeCheck::Ok => {}
            AgeCheck::Under13 => return Err(SyncError::State(UNDER_13_MESSAGE.into())),
            AgeCheck::Invalid => return Err(SyncError::State("Enter a valid date of birth.".into())),
        }
        let email = norm_email(email);
        let strength = password_strength(password, &[email.split('@').next().unwrap_or("")]);
        if strength.score < MIN_PASSWORD_SCORE {
            return Err(SyncError::State(weak_password_message(&strength)));
        }
        // Challenge unavailable → register without one; the server is the authority.
        let (mut challenge_token, mut pow_solution) = (None, None);
        if let Ok(ch) = self.api.register_challenge().await {
            if ch.difficulty > 0 {
                let token = ch.challenge_token.clone();
                let diff = ch.difficulty.min(pow::POW_MAX_DIFFICULTY);
                let nonce = tokio::task::spawn_blocking(move || pow::solve(&token, diff, |_| true))
                    .await
                    .map_err(|e| SyncError::State(e.to_string()))?
                    .map_err(|e| SyncError::State(format!("Couldn't prepare registration: {e}")))?;
                challenge_token = Some(ch.challenge_token);
                pow_solution = Some(nonce);
            }
        }
        let reply = self
            .api
            .register(&RegisterRequest {
                email: email.clone(),
                password: password.into(),
                dob: dob.into(),
                challenge_token,
                pow_solution,
                turnstile_token: turnstile_token.map(str::to_owned),
            })
            .await
            .map_err(signup_error)?;
        if !verification_was_sent(&reply) {
            return Err(SyncError::State(NOT_SENT_MESSAGE.into()));
        }
        Ok(email)
    }

    pub async fn resend_verification(&self, email: &str) -> Result<()> {
        self.api.resend_verification_email(&norm_email(email)).await.map_err(signup_error)?;
        Ok(())
    }

    /// Step 2: the emailed code → `verify-email` → `finalize` (Terms were accepted on the form)
    /// → tokens → device registration and key upload. Leaves the engine signed in.
    pub async fn sign_up_finish(&self, email: &str, code: &str, referral_code: Option<&str>) -> Result<SignUpDone> {
        let v = self.api.verify_email(&norm_email(email), code.trim()).await.map_err(signup_error)?;
        let referral = referral_code.map(|c| c.trim().to_uppercase()).filter(|c| !c.is_empty());
        // Who the code belongs to, for the post-signup "add them as a friend?" offer (best effort).
        let referrer = match referral.as_deref() {
            Some(c) => self.api.resolve_referral(c).await.ok().filter(|r| r.valid).and_then(|r| r.referrer).map(|t| (t.username, t.discriminator)),
            None => None,
        };
        let f = self.api.finalize(&v.finalize_token, referral.as_deref()).await?;
        let done = SignUpDone { trial_granted: f.trial_granted, referral_applied: f.referral_applied, bonus_days: f.bonus_days, username_pending: f.username_pending };
        // A sign-in that landed on "verify your email" for a different account than this phone holds
        // is held for the switch confirmation; the first-run setup then resumes after the wipe.
        let resume = crate::account_switch::Resume::SignUp { done: done.clone(), referral: referral.clone(), referrer: referrer.clone() };
        self.finish_sign_in_with(&f.user_id, TokenPair { access: f.access_token, refresh: f.refresh_token }, Some(resume)).await?;
        // Open the first-run setup for this account on this device (resumes from this marker).
        let referrer_ref = referrer.as_ref().map(|(n, d)| (n.as_str(), d.map(|d| d.clamp(0, 9999) as u32)));
        self.begin_onboarding(&f.user_id, &done, referral.as_deref(), referrer_ref, cl_net::api::now_ms());
        Ok(done)
    }

    /// Live check of a referral code (`resolve-referral`).
    pub async fn resolve_referral(&self, code: &str) -> Result<ReferralInfo> {
        let r = self.api.resolve_referral(code.trim()).await?;
        let referrer = r.referrer.filter(|_| r.valid).map(|t| match t.discriminator {
            Some(d) => format!("{}#{:04}", t.username, d),
            None => t.username,
        });
        Ok(ReferralInfo { valid: r.valid, referrer })
    }

    // ── forgot / reset password ──
    pub async fn forgot_password(&self, email: &str, turnstile_token: Option<&str>) -> Result<()> {
        self.api.forgot_password(&norm_email(email), turnstile_token).await?;
        Ok(())
    }

    pub async fn verify_reset_code(&self, email: &str, code: &str) -> Result<ResetStart> {
        let r = self.api.verify_reset_code(&norm_email(email), code.trim()).await?;
        Ok(ResetStart { reset_token: r.reset_token, requires_2fa: r.requires_2fa })
    }

    /// TOTP accounts: authenticator code (`backup = false`) or a backup code → upgraded token.
    pub async fn verify_reset_2fa(&self, reset_token: &str, code: &str, backup: bool) -> Result<String> {
        let code = code.trim();
        let r = if backup { self.api.verify_reset_2fa(reset_token, None, Some(code)).await? } else { self.api.verify_reset_2fa(reset_token, Some(code), None).await? };
        Ok(r.reset_token)
    }

    pub async fn reset_password(&self, reset_token: &str, new_password: &str, logout_other_devices: bool) -> Result<()> {
        if new_password.chars().count() < 8 {
            return Err(SyncError::State("New password is too short.".into()));
        }
        let s = password_strength(new_password, &[]);
        if s.score < MIN_PASSWORD_SCORE {
            return Err(SyncError::State("New password is too weak.".into()));
        }
        self.api.reset_password(reset_token, new_password, logout_other_devices).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-11-14T00:00:00Z
    fn now() -> i64 { days_from_civil(2026, 11, 14) * 86_400_000 }

    #[test]
    fn dob_parses_and_rejects_impossible_dates() {
        assert_eq!(parse_dob_ms("1970-01-02"), Some(86_400_000));
        assert!(parse_dob_ms("2000-02-30").is_none());
        assert!(parse_dob_ms("2001-02-29").is_none());
        assert!(parse_dob_ms("2000-02-29").is_some());
        assert!(parse_dob_ms("2000-13-01").is_none());
        assert!(parse_dob_ms("00-01-01").is_none());
        assert!(parse_dob_ms("2000-1-1").is_none());
        assert!(parse_dob_ms("").is_none());
    }

    #[test]
    fn age_gate_blocks_under_13_at_the_servers_boundary() {
        let now = now();
        assert_eq!(check_dob("2000-01-01", now), AgeCheck::Ok);
        assert_eq!(check_dob("2020-01-01", now), AgeCheck::Under13);
        assert_eq!(check_dob("2013-11-15", now), AgeCheck::Under13); // 12y 364d
        assert_eq!(check_dob("2013-11-14", now), AgeCheck::Under13); // 13y exactly = 4748 d < 4748.25 d
        assert_eq!(check_dob("2013-11-13", now), AgeCheck::Ok); // 4749 d
        assert_eq!(check_dob("2099-01-01", now), AgeCheck::Invalid);
        assert_eq!(check_dob("nonsense", now), AgeCheck::Invalid);
    }

    fn api_err(status: u16, message: &str, code: Option<&str>) -> NetError {
        NetError::Api { status, message: message.into(), code: code.map(str::to_owned), retry_after: None }
    }

    #[test]
    fn signup_errors_are_words_a_person_can_act_on() {
        let msg = |e: NetError| signup_error(e).to_string();
        assert_eq!(msg(api_err(429, "ThrottlerException: Too Many Requests", None)), "Too many attempts. Wait a minute, then try again.");
        assert!(msg(api_err(426, "Upgrade Required", None)).contains("out of date"));
        assert!(msg(api_err(401, "Client attestation failed.", Some("attestation_required"))).contains("couldn't be verified"));
        // The server's own sentences pass through untouched (weak password, under 13, email taken, the new per-address cap).
        for (st, m) in [(400, "Password is too weak. Use a longer, more varied passphrase."), (403, "You must be at least 13 years old to register."),
                        (409, "An account with this email already exists."), (429, "Too many verification emails were requested for this address. Please wait an hour and try again."),
                        (503, "We couldn't send the verification email right now. Please try again in a moment.")] {
            assert!(matches!(signup_error(api_err(st, m, None)), SyncError::Net(NetError::Api { message, .. }) if message == m), "{st}");
        }
        // Transport failures stay transport failures (the FFI layer words them).
        assert!(matches!(signup_error(NetError::Timeout), SyncError::Net(NetError::Timeout)));
    }

    #[test]
    fn only_the_servers_verification_required_status_opens_the_code_screen() {
        use serde_json::json;
        assert!(verification_was_sent(&json!({"status":"verification_required","email":"a@b.co"})));
        for bad in [json!({"status":"ok"}), json!({}), json!(null), json!("verification_required"), json!({"status":null})] {
            assert!(!verification_was_sent(&bad), "{bad}");
        }
    }

    #[test]
    fn strength_gate_matches_the_servers_floor() {
        assert!(password_strength("password", &[]).score < MIN_PASSWORD_SCORE);
        assert!(password_strength("12345678", &[]).score < MIN_PASSWORD_SCORE);
        assert!(password_strength("correct horse battery staple wobble", &[]).score >= MIN_PASSWORD_SCORE);
        let weak = password_strength("password", &[]);
        assert!(weak_password_message(&weak).starts_with("Password too weak. "));
    }
}
