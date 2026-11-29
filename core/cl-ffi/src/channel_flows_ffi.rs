//! FFI for the channel-flows lane (mobile channel create / edit redesign). Own file so it merges cleanly.
use super::ClEngine;

/// A Calls channel's limits + end-on-leave, as its settings rows show them.
#[derive(uniffi::Record, Clone)]
pub struct CallSettingsFfi {
    pub member_limit: Option<u32>,
    pub max_calls: Option<u32>,
    pub end_call_when_starter_leaves: bool,
}

#[uniffi::export]
impl ClEngine {
    /// The cached Calls-channel settings (no network; defaults when unknown).
    pub fn channel_call_settings(&self, server_id: String, channel_id: String) -> CallSettingsFfi {
        let s = self.engine.channel_call_settings(&server_id, &channel_id);
        CallSettingsFfi { member_limit: s.member_limit, max_calls: s.max_calls, end_call_when_starter_leaves: s.end_call_when_starter_leaves }
    }
}
