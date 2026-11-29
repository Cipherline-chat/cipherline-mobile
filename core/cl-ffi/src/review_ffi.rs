//! "Rate the app" (cl_sync `review_prompt`): when to ask. Local counters only; the apps show the ask themselves.
use cl_sync::review_prompt::{Gates, Platform, Trigger};

use super::ClEngine;

/// Where the app is right now. Any `true` blocks the ask.
#[derive(uniffi::Record, Clone, Default)]
pub struct ReviewGatesFfi {
    /// Sign-up / onboarding / first-run screens are up.
    pub onboarding: bool,
    /// The app lock is showing.
    pub locked: bool,
    /// The user is in a call.
    pub in_call: bool,
    /// A crash-recovery or error dialog was shown in this session.
    pub error_this_session: bool,
}

impl From<ReviewGatesFfi> for Gates {
    fn from(g: ReviewGatesFfi) -> Self { Gates { onboarding: g.onboarding, locked: g.locked, in_call: g.in_call, error_this_session: g.error_this_session } }
}

fn platform(is_ios: bool) -> Platform { if is_ios { Platform::Ios } else { Platform::Android } }

#[uniffi::export]
impl ClEngine {
    /// The app came to the foreground: counts today as an open day. `tz_offset_secs` = the phone's UTC offset right now.
    pub fn review_note_open(&self, tz_offset_secs: i32) {
        self.engine.review_note_open(tz_offset_secs);
    }

    /// A call just ended: ask for a rating now? `true` means the ask is recorded and the caller MUST show it.
    pub fn review_check_after_call(&self, is_ios: bool, duration_secs: u32, ended_normally: bool, gates: ReviewGatesFfi) -> bool {
        self.engine.review_check(platform(is_ios), Trigger::CallEnded { secs: duration_secs, normal: ended_normally }, gates.into())
    }

    /// A message was just sent: ask for a rating now? `true` means the ask is recorded and the caller MUST show it.
    pub fn review_check_after_message(&self, is_ios: bool, gates: ReviewGatesFfi) -> bool {
        self.engine.review_check(platform(is_ios), Trigger::MessageSent, gates.into())
    }

    /// Android: "Rate it" was tapped. Never ask again.
    pub fn review_mark_rated(&self) {
        self.engine.review_mark_rated();
    }
}
