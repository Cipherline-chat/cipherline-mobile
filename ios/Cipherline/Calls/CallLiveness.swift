import Foundation

/// Is the call this phone thinks it is in REALLY live? (ghost-call-confirm; Foundation only; Android twin `CallLiveness.kt`.)
///
/// "Leave Current Call?" used to fire whenever the state enum said in-call / securing. The enum can outlive the call: a `call:ended`
/// / `huddle:call_destroyed` event missed while the app slept, a securing attempt whose task died, a LiveKit room that already
/// ended. Asking someone to leave a call they are not in is the bug; the question may be asked only when something real backs the
/// state AND the server has not said the call is over.
enum CallLiveness {
    /// Longest the "is it still running?" server look may delay the prompt; no answer in time = unknown = ask.
    static let serverCheckSeconds: Double = 2.5
    /// A room stuck in "reconnecting" this long is a lost connection (LiveKit normally says so itself; this is the backstop).
    static let reconnectGraceSeconds: Double = 90
    /// A call joined this recently may not be in the server's list yet: an absent entry proves nothing.
    static let freshJoinSeconds: Double = 10

    /// Local backing. `securing`: a join attempt is meant to be running, so a dead one leaves a securing that can never finish.
    /// In a call: the room must not already be over.
    static func backed(securing: Bool, attemptRunning: Bool, roomEnded: Bool) -> Bool {
        securing ? attemptRunning : !roomEnded
    }

    /// DM / group: the server's active call of the conversation (`activeCallId`, nil = none is running) is the one we are in.
    static func dmAlive(activeCallId: String?, myCallId: String) -> Bool {
        guard let a = activeCallId else { return false }
        return a.caseInsensitiveCompare(myCallId) == .orderedSame
    }

    /// Calls channel: nil = unknown. A list we could not refresh, or a call we joined moments ago, proves nothing; only a FRESH list
    /// that lacks the call says it is over.
    static func huddleAlive(refreshed: Bool, listed: Bool, connectedAgo: TimeInterval) -> Bool? {
        if !refreshed { return nil }
        if listed { return true }
        if connectedAgo < freshJoinSeconds { return nil }
        return false
    }

    /// Ask "Leave Current Call?" only when the state is backed and the server has not said the call is over (unknown = ask).
    static func mustAsk(backed: Bool, serverAlive: Bool?) -> Bool { backed && serverAlive != false }
}
