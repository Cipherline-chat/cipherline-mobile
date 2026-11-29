import Foundation

/// ios-calls-3 #7 — the idle decision as a pure type (logic-tested). Owner: "people show up idle on their phone very often".
/// Cause: touches were learned only from a root SwiftUI gesture, which never sees sheets, full-screen covers, the call page, UIKit
/// views or the keyboard; the real input now comes from `UIApplication.sendEvent` (every window), and a call or foreground
/// media can never be idle.
struct PresenceIdlePlan {
    private(set) var lastInput: TimeInterval
    private(set) var idle = false
    init(now: TimeInterval) { lastInput = now }

    enum Action: Equatable { case none, reportIdle, reportActive }

    /// Any touch / key press / text input anywhere in the app.
    mutating func input(now: TimeInterval) -> Action { lastInput = now; return clear() }
    /// The app became active again.
    mutating func resume(now: TimeInterval) -> Action { lastInput = now; return clear() }
    /// Periodic check. `appActive`: the app is on screen (never idle from the background: nothing is sent there).
    mutating func tick(now: TimeInterval, limit: TimeInterval, appActive: Bool, inCall: Bool, mediaPlaying: Bool) -> Action {
        guard appActive else { return .none }
        if inCall || mediaPlaying { lastInput = now; return clear() }
        if !idle, now - lastInput >= limit { idle = true; return .reportIdle }
        return .none
    }
    /// A reconnect: the server forgot; say idle again only if truly idle.
    func resend() -> Action { idle ? .reportIdle : .none }
    private mutating func clear() -> Action { if idle { idle = false; return .reportActive }; return .none }
}
