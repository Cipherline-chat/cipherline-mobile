//! Wire shapes of the endpoints the core uses (field names are the API's).
use serde::{Deserialize, Serialize};

#[derive(Serialize, Debug, Clone, Default)]
pub struct LoginRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    pub password: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LoginResponse {
    VerificationRequired { email: String },
    TwoFactorRequired { two_factor_method: String, pending_2fa_token: String },
    Ok { user_id: String, access_token: String, refresh_token: String },
}

#[derive(Serialize, Debug, Clone)]
pub struct Verify2faRequest {
    pub pending_2fa_token: String,
    pub code: String,
    pub is_backup_code: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct AuthSession {
    pub user_id: String,
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(Serialize, Debug, Clone)]
pub struct RegisterDeviceRequest {
    pub device_name: String,
    pub platform: String,
    pub identity_key_pub_b64: String,
    pub identity_proof_sig_b64: String,
    pub proof_ts: i64,
}

#[derive(Deserialize, Debug, Clone)]
pub struct RegisterDeviceResponse {
    pub device_id: String,
    #[serde(default)]
    pub requires_pairing: bool,
}

#[derive(Serialize, Debug, Clone)]
pub struct OneTimePrekeyDto {
    pub prekey_id: u32,
    pub prekey_pub_b64: String,
}

#[derive(Serialize, Debug, Clone)]
pub struct UploadBundleRequest {
    pub device_id: String,
    pub identity_key_pub_b64: String,
    pub signed_prekey_id: u32,
    pub signed_prekey_pub_b64: String,
    pub signed_prekey_sig_b64: String,
    pub registration_id: u32,
    pub one_time_prekeys: Vec<OneTimePrekeyDto>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct KeyStatus {
    pub otp_remaining: u32,
    #[serde(default)]
    pub spk_age_days: f64,
    #[serde(default)]
    pub needs_rotation: bool,
    /// Ids the server still offers (unclaimed). Absent from an older server = unknown: carry nothing.
    #[serde(default)]
    pub unclaimed_prekey_ids: Option<Vec<u32>>,
    /// Ids claimed longer ago than the server's unacked-envelope retention: safe to forget.
    #[serde(default)]
    pub retired_prekey_ids: Option<Vec<u32>>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ConversationSummary {
    pub conversation_id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: Option<String>,
    pub created_at: String,
    pub other_user_id: Option<String>,
}

/// One device of a conversation's roster — what a send wraps to, and what authorship is
/// checked against. The server leaves out the CALLER's own current device.
/// A server-supplied id that is not a u32 (negative, huge, a string) reads as ABSENT instead of failing the whole device list:
/// the device is then wrapped signed-prekey-only, like a device with no prekey left.
fn lenient_u32<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| v.as_u64()).and_then(|n| u32::try_from(n).ok()))
}

#[derive(Deserialize, Debug, Clone)]
pub struct ConversationDevice {
    pub device_id: String,
    pub user_id: String,
    pub username: Option<String>,
    /// The member's encrypted avatar attachment id (profile picture), when they have one.
    #[serde(default)]
    pub avatar_url: Option<String>,
    pub spk_pub_b64: Option<String>,
    pub spk_id: Option<u32>,
    pub sig_b64: Option<String>,
    pub identity_pub_b64: Option<String>,
    /// One one-time prekey the server CLAIMED for this device — present only on a `?claim_otp=1` read and only
    /// while the target's pool had one (and the claimer was within budget). Single-use: spent by the one send
    /// that asked for it; never cached or reused.
    #[serde(default, deserialize_with = "lenient_u32")]
    pub otp_id: Option<u32>,
    #[serde(default)]
    pub otp_pub_b64: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct SendMessageRequest {
    pub conversation_id: String,
    pub recipient_device_ids: Vec<String>,
    pub envelope_type: String,
    pub ciphertext_b64: String,
    pub sent_at_client: String,
}

#[derive(Deserialize, Debug, Clone)]
pub struct SendMessageResult {
    #[serde(default)]
    pub queued: u32,
    #[serde(default)]
    pub dropped: u32,
    pub received_at_server: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct PulledEnvelope {
    pub envelope_id: String,
    pub conversation_id: String,
    #[serde(default)]
    pub envelope_type: String,
    pub ciphertext_b64: String,
    pub sent_at_client: Option<String>,
    pub received_at_server: Option<String>,
    /// Message franking: the relay's `{c, t, kid, ts}` for this envelope (absent on an API or a
    /// message that predates franking).
    #[serde(default)]
    pub franking: Option<serde_json::Value>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct CreatedConversation {
    pub conversation_id: String,
}

#[derive(Deserialize, Debug, Clone)]
pub struct InitiatedAttachment {
    pub attachment_id: String,
    pub upload_url: String,
}
