//! How THIS device's side of a call ends, decided in one pure place — and the rule behind it.
//!
//! A user can be signed in on several devices, and the server tracks which DEVICE holds a call
//! (`x-device-id`, which every request of this client already carries — `cl_net::Api`). LiveKit
//! identifies a participant by user id, not device: when a second device of the same account joins
//! a room, LiveKit drops the first with reason `DUPLICATE_IDENTITY`. The first device must then go
//! away QUIETLY and LOCALLY. If it sent a leave (or an end) the server would take that as the
//! account leaving, and the device that just took the call over would be kicked out of it.
//!
//! So: a leave goes out only for a deliberate hang-up of a call this device is in; every other way
//! out (taken over, dropped, ended by someone else, a system UI ending a call another device now
//! holds) tears down locally and sends nothing. The platforms map their LiveKit / CallKit / telecom
//! event to an [`EndCause`] and ask [`decide_end`]; the core's own leave paths
//! (`leave_huddle_call`, `leave_voice`, `hang_up`) independently refuse a call this device is not
//! in, so a UI bug cannot send a stale leave either.
use crate::engine::Engine;

/// Why this device's side of a call is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndCause {
    /// The person pressed Leave / End, or the system call UI's End for a call this device is in.
    UserLeave,
    /// LiveKit dropped this connection with `DUPLICATE_IDENTITY`: another device of the account joined.
    DuplicateIdentity,
    /// A system call UI (CallKit, telecom) ended a call that another device of the account answered / took over.
    TakenOverElsewhere,
    /// The media connection was lost (any other LiveKit disconnect reason).
    ConnectionLost,
}

/// What the platform must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndDecision {
    /// Stop media, end the system call, clear the UI and the core's call state.
    pub teardown: bool,
    /// Send the leave / end request (`huddle_leave`, `voice_leave`, `call_hang_up`). Only ever true for a deliberate hang-up.
    pub send_leave: bool,
    /// Keep the rejoin record and offer the "You were disconnected" banner.
    pub offer_rejoin: bool,
    /// A neutral one-line notice to show, or `None` to close silently.
    pub notice: Option<&'static str>,
}

/// Desktop's wording for a call that continued on another device of the same account
/// (`callDisconnectReasons.ts`, `DUPLICATE_IDENTITY`), in the "Title: message" shape the notice line uses.
pub const CONTINUED_ELSEWHERE_NOTICE: &str = "Answered on another device: This call was answered on one of your other devices.";

/// `in_call` = this device is in THAT call right now (joined, not already torn down).
pub fn decide_end(cause: EndCause, in_call: bool) -> EndDecision {
    let none = EndDecision { teardown: false, send_leave: false, offer_rejoin: false, notice: None };
    if !in_call {
        // Nothing of ours to tear down; and never a leave for a call this device is not in.
        return none;
    }
    match cause {
        EndCause::UserLeave => EndDecision { teardown: true, send_leave: true, ..none },
        EndCause::DuplicateIdentity | EndCause::TakenOverElsewhere => EndDecision { teardown: true, notice: Some(CONTINUED_ELSEWHERE_NOTICE), ..none },
        EndCause::ConnectionLost => EndDecision { teardown: true, offer_rejoin: true, ..none },
    }
}

/// A LiveKit disconnect reason (the SDK enum's NAME: `DUPLICATE_IDENTITY`, `SIGNAL_CLOSE`, …) → why we ended.
/// Android's `DisconnectReason.name` and iOS's mapped name both come through here, so the rule lives once.
pub fn cause_for_livekit_reason(reason: &str) -> EndCause {
    match reason.trim().to_ascii_uppercase().as_str() {
        "DUPLICATE_IDENTITY" | "DUPLICATEIDENTITY" => EndCause::DuplicateIdentity,
        _ => EndCause::ConnectionLost,
    }
}

impl Engine {
    /// Is this device in the call / voice channel `id` right now? `id` is a DM / group call id, a Calls-channel call id,
    /// or a voice channel id.
    pub fn in_call(&self, id: &str) -> bool {
        let st = self.calls_lock();
        st.active.as_ref().is_some_and(|a| a.call_id == id)
            || st.huddle.joined.as_ref().is_some_and(|(_, c)| c == id)
            || st.voice.joined.as_deref() == Some(id)
    }

    /// [`decide_end`] with `in_call` read from this engine's own state.
    pub fn end_decision(&self, cause: EndCause, id: &str) -> EndDecision {
        decide_end(cause, self.in_call(id))
    }

    /// Forget `id` locally and send NOTHING: another device of the account holds the call now (or it ended
    /// some other way that needs no request). Clears the joined / active state so no later path can leave it.
    /// The roster is left alone — the account is still in the call, on the other device.
    pub fn leave_locally(&self, id: &str) {
        let mut st = self.calls_lock();
        if st.active.as_ref().is_some_and(|a| a.call_id == id) {
            st.active = None;
            st.keys.forget(id);
        }
        if st.huddle.joined.as_ref().is_some_and(|(_, c)| c == id) {
            st.huddle.joined = None;
        }
        st.huddle.guest.forget_call(id);
        if st.voice.joined.as_deref() == Some(id) {
            st.voice.joined = None;
            st.voice.last_good.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_deliberate_leave_of_a_call_we_are_in_sends_a_leave() {
        for cause in [EndCause::UserLeave, EndCause::DuplicateIdentity, EndCause::TakenOverElsewhere, EndCause::ConnectionLost] {
            for in_call in [true, false] {
                let d = decide_end(cause, in_call);
                assert_eq!(d.send_leave, in_call && cause == EndCause::UserLeave, "{cause:?} in_call={in_call}");
                assert_eq!(d.teardown, in_call, "{cause:?} in_call={in_call}");
            }
        }
    }

    #[test]
    fn taken_over_is_quiet_neutral_and_offers_no_rejoin() {
        for cause in [EndCause::DuplicateIdentity, EndCause::TakenOverElsewhere] {
            let d = decide_end(cause, true);
            assert!(d.teardown && !d.send_leave && !d.offer_rejoin, "{cause:?}");
            assert_eq!(d.notice, Some(CONTINUED_ELSEWHERE_NOTICE));
        }
        // A rejoin offer would put the user one tap from kicking the device that took over.
        let lost = decide_end(EndCause::ConnectionLost, true);
        assert!(lost.offer_rejoin && lost.notice.is_none() && !lost.send_leave);
        assert_eq!(decide_end(EndCause::UserLeave, true).notice, None);
    }

    #[test]
    fn livekit_reasons_map_once() {
        assert_eq!(cause_for_livekit_reason("DUPLICATE_IDENTITY"), EndCause::DuplicateIdentity);
        assert_eq!(cause_for_livekit_reason("duplicate_identity"), EndCause::DuplicateIdentity);
        for r in ["SIGNAL_CLOSE", "SERVER_SHUTDOWN", "UNKNOWN_REASON", "CLIENT_INITIATED", "STATE_MISMATCH", ""] {
            assert_eq!(cause_for_livekit_reason(r), EndCause::ConnectionLost, "{r}");
        }
    }
}
