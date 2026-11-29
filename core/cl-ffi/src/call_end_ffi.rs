//! Local-only call teardown (docs/handoff/call-device-id.md). A LiveKit `DUPLICATE_IDENTITY` (another
//! device of the account joined) or a system call UI ending a call another device took over must tear
//! down THIS device's side without a leave request: the server reads `x-device-id` on a leave as this
//! device leaving, and a stale one would drop the device that took over. The decision itself is a pure
//! function on each platform (`CallEndPlan.kt` / `CallEndPlan.swift`), mirroring
//! `cl_sync::calls::takeover::decide_end`, which also gates the core's own leave requests.
use super::ClEngine;

#[uniffi::export]
impl ClEngine {
    /// Is this device in the call / voice channel `id` right now? (`id`: a DM / group call id, a Calls-channel
    /// call id, or a voice channel id.)
    pub fn call_in(&self, id: String) -> bool {
        self.engine.in_call(&id)
    }

    /// Forget the call / voice channel `id` locally and send NOTHING (another device holds it now).
    pub fn call_leave_locally(&self, id: String) {
        self.engine.leave_locally(&id);
    }
}
