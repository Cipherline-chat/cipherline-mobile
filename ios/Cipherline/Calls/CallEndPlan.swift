import Foundation

/// How THIS device's side of a call ends — one pure decision (Foundation only; mirror of core `calls/takeover.rs` `decide_end`
/// and of Android `calls/CallEndPlan.kt`; docs/handoff/call-device-id.md).
///
/// LiveKit identifies a participant by user id, so when another device of the account joins the same call it drops this one with
/// `DUPLICATE_IDENTITY`. This device must then close quietly and LOCALLY: a leave request carries `x-device-id` and the server
/// reads it as the account leaving, which would kick the device that just took over. A leave goes out only for a deliberate
/// hang-up of a call this device is in.
enum CallEndPlan {
    enum Cause: CaseIterable { case userLeave, duplicateIdentity, takenOverElsewhere, connectionLost }

    struct Plan: Equatable {
        /// Stop media, end the system call, clear the UI and the core's call state.
        var teardown: Bool
        /// Send the leave / end request. Only ever true for `.userLeave` of a call we are in.
        var sendLeave: Bool
        /// Keep the rejoin record and show the "You were disconnected" banner.
        var offerRejoin: Bool
        /// A neutral one-line notice ("Title: message"), or nil to close silently.
        var notice: String?
    }

    /// Desktop's wording (`callDisconnectReasons.ts`, DUPLICATE_IDENTITY) in the "Title: message" shape the notice line uses.
    static let continuedElsewhereNotice = "Answered on another device: This call was answered on one of your other devices."

    /// LiveKit's disconnect reason NAME (`DUPLICATE_IDENTITY`; nil = not known) → why the room ended.
    /// Everything but DUPLICATE_IDENTITY is a lost connection.
    static func cause(ofLiveKitReason name: String?) -> Cause {
        name?.trimmingCharacters(in: .whitespaces).uppercased() == "DUPLICATE_IDENTITY" ? .duplicateIdentity : .connectionLost
    }

    /// `inCall` = this device is in THAT call right now (joined, not already torn down).
    static func plan(_ cause: Cause, inCall: Bool) -> Plan {
        guard inCall else { return Plan(teardown: false, sendLeave: false, offerRejoin: false, notice: nil) }
        switch cause {
        case .userLeave: return Plan(teardown: true, sendLeave: true, offerRejoin: false, notice: nil)
        case .duplicateIdentity, .takenOverElsewhere: return Plan(teardown: true, sendLeave: false, offerRejoin: false, notice: continuedElsewhereNotice)
        case .connectionLost: return Plan(teardown: true, sendLeave: false, offerRejoin: true, notice: nil)
        }
    }

    /// What a CallKit End action means for the system call `callId`, given whether the app itself is in that call.
    /// - the system UI ended a call this device IS in → a deliberate hang-up (one leave);
    /// - an end for a call this device is NOT in (another device took it over, or it was already torn down) → local only.
    static func callKitEnd(appIsInThatCall: Bool) -> Plan {
        plan(appIsInThatCall ? .userLeave : .takenOverElsewhere, inCall: true)
    }

    // MARK: the system refusing to host OUR outgoing call (outgoing-call lane, 2026-11-27)

    /// How long after CallKit accepted our start action (we fulfilled `CXStartCallAction`) an unrequested End still reads as "the system
    /// could not host this call" instead of a person hanging up. Measured: the refusal arrives ~0.05-0.2 s after the start is performed.
    static let systemRefusalWindow: TimeInterval = 3

    /// callservicesd opens the system's in-call UI for every call an app places (`facetime://?showInCallUI=1`). A phone that cannot
    /// (no UI app to open: FaceTime / the phone UI missing or blocked, and the simulator) logs "Disconnecting call because there wont be
    /// a UI to host the call" and sends our provider a `CXEndCallAction` for it, a fraction of a second after the call started, before
    /// any media connected. Read as a hang-up that ended every call this person placed (the server's session ends ~1 s after it starts,
    /// the app shows "Couldn't join the call"), while answering a call, which the system hosts itself, kept working.
    ///
    /// True = an End nobody asked for (not our own `CXEndCallAction`), for a call WE placed, that arrives before it ever connected and
    /// within `systemRefusalWindow` of CallKit accepting it: keep the call going without CallKit. Anything later, a connected call, or
    /// an incoming call is a real hang-up. `sinceStart` nil = the start action was never performed (not a refusal, a person's End).
    static func isSystemRefusal(outgoing: Bool, connected: Bool, sinceStart: TimeInterval?) -> Bool {
        guard outgoing, !connected, let s = sinceStart else { return false }
        return s >= 0 && s < systemRefusalWindow
    }
}
