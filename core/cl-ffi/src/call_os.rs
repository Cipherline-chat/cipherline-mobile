//! FFI for the calls-os lane: the crash-recovery rejoin descriptor (desktop `callRejoinStore.ts` /
//! `callRejoinPolicy.ts`). A separate file so it merges cleanly. Android + iOS read it on launch,
//! confirm the call is still live (`call_status`, retrying per `decide_rejoin_offer`), and show a
//! "Rejoin" banner — never an automatic re-entry.
use cl_sync::calls::rejoin;

use super::ClEngine;

#[derive(uniffi::Record, Clone)]
pub struct CallRejoinFfi {
    /// `dm` | `voice` | `huddle`
    pub kind: String,
    pub session_id: String,
    pub conversation_id: Option<String>,
    pub channel_id: Option<String>,
    pub title: String,
    /// DM / group only; channel calls never carry one.
    pub call_key_b64: Option<String>,
    pub started_at_ms: i64,
    pub last_seen_ms: i64,
}

fn to_ffi(d: rejoin::RejoinDescriptor) -> CallRejoinFfi {
    CallRejoinFfi { kind: d.kind, session_id: d.session_id, conversation_id: d.conversation_id, channel_id: d.channel_id, title: d.title, call_key_b64: d.call_key_b64, started_at_ms: d.started_at_ms, last_seen_ms: d.last_seen_ms }
}

#[uniffi::export]
impl ClEngine {
    /// Persist the live call. Call on connect and every `rejoin_heartbeat_ms()`. False = refused
    /// (malformed, a DM without its key, a channel call carrying one).
    pub fn rejoin_save(&self, d: CallRejoinFfi) -> bool {
        self.engine.rejoin_save(
            rejoin::RejoinDescriptor { v: rejoin::DESCRIPTOR_VERSION, kind: d.kind, session_id: d.session_id, conversation_id: d.conversation_id, channel_id: d.channel_id, title: d.title, call_key_b64: d.call_key_b64, started_at_ms: d.started_at_ms, last_seen_ms: d.last_seen_ms },
            cl_net::api::now_ms(),
        )
    }

    /// The stored descriptor if it is fresh (<= 150 s old); stale / corrupt ones are deleted.
    pub fn rejoin_load(&self) -> Option<CallRejoinFfi> {
        self.engine.rejoin_load(cl_net::api::now_ms()).map(to_ffi)
    }

    /// Delete it: the call ended by any path, or the person dismissed the banner.
    pub fn rejoin_clear(&self) {
        self.engine.rejoin_clear();
    }

    /// DM / group: put the persisted key back in the key store so `call_key_gate` lets the rejoin
    /// connect. Call before `call_join`.
    pub fn rejoin_adopt_key(&self, conversation_id: String, call_id: String, key_b64: String) -> bool {
        self.engine.rejoin_adopt_key(&conversation_id, &call_id, &key_b64)
    }

    pub fn rejoin_heartbeat_ms(&self) -> i64 {
        rejoin::HEARTBEAT_MS
    }

    pub fn rejoin_status_retry_ms(&self) -> i64 {
        rejoin::STATUS_RETRY_MS
    }

    /// `active`: Some(answer of the status check) or None when it failed. Returns `offer` | `discard` | `retry`.
    pub fn decide_rejoin_offer(&self, active: Option<bool>, elapsed_ms: i64) -> String {
        match rejoin::decide_offer(active, elapsed_ms) {
            rejoin::RejoinDecision::Offer => "offer",
            rejoin::RejoinDecision::Discard => "discard",
            rejoin::RejoinDecision::Retry => "retry",
        }
        .into()
    }

    /// "a call with Alice" / "the voice channel Lounge" / "the call in Standup" / "a call".
    pub fn describe_rejoin_target(&self, kind: String, title: String) -> String {
        rejoin::describe_target(&kind, &title)
    }
}
