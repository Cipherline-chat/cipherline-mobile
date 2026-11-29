//! Registration + password-reset endpoints (all public; no bearer). Server contract:
//! `apps/api/src/auth/auth.controller.ts`.
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{Api, NetError};

#[derive(Deserialize, Debug, Clone)]
pub struct RegisterChallenge {
    pub challenge_token: String,
    #[serde(default)]
    pub difficulty: u32,
}

#[derive(Serialize, Debug, Clone, Default)]
pub struct RegisterRequest {
    pub email: String,
    pub password: String,
    /// `YYYY-MM-DD`. Sent to the server for the age check, never stored here.
    pub dob: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenge_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pow_solution: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turnstile_token: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct VerifyEmailResponse {
    pub finalize_token: String,
}

#[derive(Deserialize, Debug, Clone)]
pub struct FinalizeResponse {
    pub user_id: String,
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default)]
    pub referral_applied: bool,
    #[serde(default)]
    pub bonus_days: u32,
    #[serde(default)]
    pub trial_granted: bool,
    #[serde(default)]
    pub username_pending: bool,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ReferralResolved {
    #[serde(default)]
    pub valid: bool,
    pub referrer: Option<ReferrerTag>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ReferrerTag {
    pub username: String,
    pub discriminator: Option<i64>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ResetCodeResponse {
    pub reset_token: String,
    #[serde(default)]
    pub requires_2fa: bool,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ResetTokenResponse {
    pub reset_token: String,
}

impl Api {
    pub async fn register_challenge(&self) -> Result<RegisterChallenge, NetError> {
        self.request(Method::GET, "/auth/register-challenge", None::<&()>, false).await
    }

    pub async fn register(&self, req: &RegisterRequest) -> Result<serde_json::Value, NetError> {
        self.request(Method::POST, "/auth/register", Some(req), false).await
    }

    pub async fn verify_email(&self, email: &str, code: &str) -> Result<VerifyEmailResponse, NetError> {
        self.request(Method::POST, "/auth/verify-email", Some(&json!({ "email": email, "code": code })), false).await
    }

    pub async fn resend_verification_email(&self, email: &str) -> Result<serde_json::Value, NetError> {
        self.request(Method::POST, "/auth/resend-verification-email", Some(&json!({ "email": email })), false).await
    }

    pub async fn finalize(&self, finalize_token: &str, referral_code: Option<&str>) -> Result<FinalizeResponse, NetError> {
        let mut body = json!({ "finalize_token": finalize_token, "tos_accepted": true });
        if let Some(c) = referral_code {
            body["referral_code"] = json!(c);
        }
        self.request(Method::POST, "/auth/finalize", Some(&body), false).await
    }

    pub async fn resolve_referral(&self, code: &str) -> Result<ReferralResolved, NetError> {
        self.request(Method::GET, &format!("/auth/resolve-referral?code={}", urlenc(code)), None::<&()>, false).await
    }

    pub async fn forgot_password(&self, email: &str, turnstile_token: Option<&str>) -> Result<serde_json::Value, NetError> {
        let mut body = json!({ "email": email });
        if let Some(t) = turnstile_token {
            body["turnstile_token"] = json!(t);
        }
        self.request(Method::POST, "/auth/forgot-password", Some(&body), false).await
    }

    pub async fn verify_reset_code(&self, email: &str, code: &str) -> Result<ResetCodeResponse, NetError> {
        self.request(Method::POST, "/auth/verify-reset-code", Some(&json!({ "email": email, "code": code })), false).await
    }

    pub async fn verify_reset_2fa(&self, reset_token: &str, totp_code: Option<&str>, backup_code: Option<&str>) -> Result<ResetTokenResponse, NetError> {
        let mut body = json!({ "reset_token": reset_token });
        if let Some(c) = totp_code {
            body["totp_code"] = json!(c);
        }
        if let Some(c) = backup_code {
            body["backup_code"] = json!(c);
        }
        self.request(Method::POST, "/auth/verify-reset-2fa", Some(&body), false).await
    }

    pub async fn reset_password(&self, reset_token: &str, new_password: &str, logout_other_devices: bool) -> Result<serde_json::Value, NetError> {
        let body = json!({ "reset_token": reset_token, "new_password": new_password, "logout_other_devices": logout_other_devices });
        self.request(Method::POST, "/auth/reset-password", Some(&body), false).await
    }
}

fn urlenc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
