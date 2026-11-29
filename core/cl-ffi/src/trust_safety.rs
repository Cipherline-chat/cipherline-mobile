//! FFI for the trust-and-safety lane (docs/handoff/trust-safety.md): safety-number verification,
//! the DM identity-change warning and the one-time verify hint. Logic lives in
//! `cl_sync::identity_watch`; a changed warning arrives as `OwnDataChanged { slot: "identity_warning" }`.
use cl_sync::identity_watch as iw;

use super::{join, ClEngine, ClError};

#[derive(uniffi::Record)]
pub struct DeviceNumberFfi {
    pub device_id: String,
    pub pub_b64: String,
    /// Twelve space-separated groups of five; None when the key is unusable.
    pub number: Option<String>,
    pub verified: bool,
    pub key_changed: bool,
}

#[derive(uniffi::Record)]
pub struct SafetyOverviewFfi {
    /// Your own contact code, grouped for reading aloud (None when your keys could not be read).
    pub my_code: Option<String>,
    pub my_device_count: u32,
    pub their_device_count: u32,
    pub devices: Vec<DeviceNumberFfi>,
}

#[derive(uniffi::Enum)]
pub enum CodeOutcomeFfi {
    Match,
    Mismatch,
    Malformed { reason: String },
}

#[derive(uniffi::Record)]
pub struct IdentityWarningFfi {
    /// `key_changed` | `unrecognized_verified`
    pub verdict: String,
    pub label: String,
    pub message: String,
    pub severe: bool,
    pub severe_note: String,
    pub device_id: String,
}

#[derive(uniffi::Record)]
pub struct SafetyHintFfi {
    pub title: String,
    pub body: String,
    pub primary: String,
    pub secondary: String,
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Everything the verification page shows: the contact's devices with this device's v2 safety
    /// number for each, and your own code.
    pub async fn safety_overview(&self, peer_user_id: String) -> Result<SafetyOverviewFfi, ClError> {
        let e = self.engine.clone();
        let o = self.rt.spawn(async move { e.safety_overview(&peer_user_id).await }).await.map_err(join)??;
        Ok(SafetyOverviewFfi {
            my_code: o.my_code.map(|c| cl_crypto::verification::format_contact_code(&c)),
            my_device_count: o.my_device_count,
            their_device_count: o.their_device_count,
            devices: o.devices.into_iter().map(|d| DeviceNumberFfi { device_id: d.device_id, pub_b64: d.pub_b64, number: d.number, verified: d.verified, key_changed: d.key_changed }).collect(),
        })
    }

    /// Quick verify: a typed / pasted contact code. A match verifies every device they have.
    pub async fn verify_typed_code(&self, peer_user_id: String, typed: String) -> Result<CodeOutcomeFfi, ClError> {
        let e = self.engine.clone();
        Ok(match self.rt.spawn(async move { e.verify_typed_code(&peer_user_id, &typed).await }).await.map_err(join)?? {
            iw::CodeOutcome::Match => CodeOutcomeFfi::Match,
            iw::CodeOutcome::Mismatch => CodeOutcomeFfi::Mismatch,
            iw::CodeOutcome::Malformed(reason) => CodeOutcomeFfi::Malformed { reason },
        })
    }

    /// "These numbers match — mark this device verified".
    pub async fn mark_device_verified(&self, peer_user_id: String, device_id: String, pub_b64: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.mark_device_verified(&peer_user_id, &device_id, &pub_b64).await }).await.map_err(join)??)
    }

    /// Re-read a DM's device roster and judge the peer's keys (DM only). True = a warning stands.
    pub async fn identity_watch(&self, conversation_id: String) -> bool {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.identity_watch(&conversation_id).await }).await.unwrap_or(false)
    }
}

#[uniffi::export]
impl ClEngine {
    /// The standing identity warning for a DM peer, if any (local state only).
    pub fn identity_warning(&self, user_id: String, display_name: String) -> Option<IdentityWarningFfi> {
        self.engine.identity_warning(&user_id, &display_name).map(|w| IdentityWarningFfi {
            verdict: w.verdict, label: w.label, message: w.message, severe: w.severe, severe_note: iw::SEVERE_NOTE.into(), device_id: w.device_id,
        })
    }

    /// Contacts with a standing warning (the chat list's marker).
    pub fn identity_warning_users(&self) -> Vec<String> { self.engine.identity_warning_users() }

    /// `acknowledge` (a changed key: accept it as that device's key, unverified) or `dismiss`.
    pub fn resolve_identity_warning(&self, user_id: String, action: String) -> Result<(), ClError> {
        Ok(self.engine.resolve_identity_warning(&user_id, &action)?)
    }

    /// The one-time "make sure it's really them" hint for this DM, when the rules allow it.
    pub fn safety_hint(&self, conversation_id: String, display_name: String, in_call_here: bool) -> Option<SafetyHintFfi> {
        if self.engine.safety_hint_blocker(&conversation_id, in_call_here).is_some() { return None; }
        Some(SafetyHintFfi { title: iw::HINT_TITLE.into(), body: iw::hint_body(&display_name), primary: iw::HINT_PRIMARY.into(), secondary: iw::HINT_SECONDARY.into() })
    }

    /// Finish with the hint for good (a button, or it having been on screen long enough).
    pub fn mark_safety_hint_done(&self) { self.engine.mark_safety_hint_done(); }
}

/// How the messages THIS device sent were protected, since install: device wraps that mixed a one-time prekey in vs wraps
/// that rested on the signed prekey alone (budget exhausted, pool empty, or a server withholding them). For a future indicator.
#[derive(uniffi::Record)]
pub struct ForwardSecrecyCountsFfi {
    pub with_one_time_prekey: u64,
    pub signed_prekey_only: u64,
}

#[uniffi::export]
impl ClEngine {
    pub fn forward_secrecy_counts(&self) -> ForwardSecrecyCountsFfi {
        let (a, b) = self.engine.forward_secrecy_counts();
        ForwardSecrecyCountsFfi { with_one_time_prekey: a, signed_prekey_only: b }
    }
}

#[uniffi::export]
impl ClEngine {
    /// Plain lines describing this device's key problems (Settings > Advanced > Key diagnostics).
    pub fn key_diagnostics(&self) -> Vec<String> { self.engine.key_diagnostics_lines() }
    /// The same lines with ids scrubbed, for the Copy button (the card shows raw ids; a copy never leaves the device with them).
    pub fn key_diagnostics_scrubbed(&self) -> Vec<String> { self.engine.key_diagnostics_scrubbed() }
}

#[uniffi::export]
impl ClEngine {
    /// Did a message in this chat recently go out protected by the signed prekey alone (no one-time prekey was available for a
    /// recipient device)? Content-free local state for a "not forward secret" marker.
    pub fn conversation_forward_secrecy_degraded(&self, conversation_id: String) -> bool { self.engine.conversation_forward_secrecy_degraded(&conversation_id) }
}
