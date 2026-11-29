import Foundation

/// ios-home-async: the pure rules behind Home's chat-list loading (no UIKit/SwiftUI/FFI, so the logic tests compile it on its own).
///
/// The list is read off the main thread (`engine.conversations()` is ~8 statements per chat). This struct decides
///  - WHEN a read may start (one at a time; requests that arrive while one runs collapse into ONE follow-up read),
///  - whether a finished read may be shown (an older read never overwrites a newer one, nor one from another account),
///  - WHAT the screen shows meanwhile (the last list at once; on a cold start nothing for a grace period, then skeleton rows;
///    the "no chats" empty state ONLY after a read has completed with zero chats).
struct HomeListPlan<Item> {
    /// Cold-launch grace before skeleton rows appear (owner decision: ~150 ms).
    static var graceSeconds: Double { 0.15 }

    /// The list on screen. `nil` = no read has completed (and no earlier list is remembered) in this session.
    private(set) var items: [Item]?
    /// Whose list `items` is (account id). A different account never inherits it.
    private(set) var owner: String?
    private(set) var inFlight = false
    /// A request arrived while a read was running: one more read follows when it ends.
    private(set) var dirty = false
    private var issued = 0
    private var applied = 0
    private(set) var graceElapsed = false

    init(items: [Item]? = nil, owner: String? = nil) { self.items = items; self.owner = owner }

    /// An event or an appearance asks for a fresh list. `true` = the caller starts a read now (call `begin()`); `false` = a read is
    /// already running and will be followed by exactly one more.
    mutating func request() -> Bool {
        if inFlight { dirty = true; return false }
        return true
    }

    /// Starts a read; the token goes back to `finish`.
    mutating func begin() -> Int {
        inFlight = true; dirty = false; issued += 1
        return issued
    }

    struct Outcome { var shown: Bool; var readAgain: Bool }

    /// A read finished. Shown only when it is newer than what is on screen and was read for the account on screen.
    mutating func finish(token: Int, result: [Item], account: String?) -> Outcome {
        var shown = false
        if token > applied, owner == nil || owner == account || items == nil {
            applied = token; items = result; owner = account; shown = true
        }
        // `issued` can only equal `token` while a single read runs; a stale token never ends a newer read.
        if token == issued { inFlight = false }
        let again = dirty && !inFlight
        return Outcome(shown: shown, readAgain: again)
    }

    /// The account changed (sign-out / switch): forget the list; reads in flight can no longer land.
    mutating func reset() {
        items = nil; owner = nil; inFlight = false; dirty = false; graceElapsed = false
        applied = issued   // every outstanding token is now <= applied
    }

    /// Home appeared with no list at all: start the grace clock (the caller flips `graceDone()` after `graceSeconds`).
    mutating func graceDone() { graceElapsed = true }
    mutating func graceRestart() { graceElapsed = false }

    enum Display: Equatable {
        case blank      // cold start, inside the grace: nothing new yet
        case skeleton   // cold start, past the grace, still reading
        case rows       // at least one chat
        case empty      // a read completed with zero chats
    }

    var display: Display {
        guard let items else { return graceElapsed ? .skeleton : .blank }
        return items.isEmpty ? .empty : .rows
    }
}

/// perf-a F4 #10: when the first-run chain has to ask the server (`GET /auth/me`) before it may start. The server only matters for an
/// account with NO local setup marker whose username was never chosen (it signed up elsewhere); once a completed answer (or the setup's
/// own ending) proved the setup done, that fact is kept on this phone and the call is skipped on every later launch. Pure rules, no FFI.
enum SetupGatePlan {
    /// Device-local setting; per account, so another account on this phone is never skipped by mistake.
    static func verifiedKey(_ uid: String) -> String { "onboarding.setup_verified.\(uid)" }

    /// Ask the server before the chain starts: only with no marker and nothing proven yet.
    static func needsServerCheck(markerPresent: Bool, verified: Bool) -> Bool { !markerPresent && !verified }

    /// A server answer proves "setup done" only when it ARRIVED (an offline launch proves nothing), there is no marker, and the
    /// server does not say the username is still pending.
    static func provesDone(markerPresent: Bool, answered: Bool, usernamePending: Bool?) -> Bool {
        !markerPresent && answered && usernamePending != true
    }
}
