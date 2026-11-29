import Foundation

/// The SAFE theme preview's state machine (owner 2026-11-26: "When previewing themes … have the little pop-out that says
/// you're previewing and [a way to] not take the theme — [with a] timer — so in case the theme makes text or buttons
/// unfindable you can still use that").
///
/// A theme picked on the Theme screen (or Preview on a theme card / import / a custom tile) is only PREVIEWED: it is on
/// screen, nothing is stored, and a countdown runs. The preview ends in exactly one of five ways:
///   - `keep()`    the user presses Keep: the host makes it the device's theme;
///   - `tick(_:)`  the countdown ran out: back to the previous theme;
///   - `revert()`  the user presses Revert: back to the previous theme;
///   - `leave()`   the user left the Theme screen: back to the previous theme;
///   - `back()`    a system "back" while previewing (Android's back; kept for parity, iOS has no global back).
/// Starting another preview while one runs REPLACES it and restarts the countdown from the full `durationMs`; the theme
/// to go back to stays the device's real one (the host never stores a preview, so "previous" is always the real theme).
///
/// Pure: no SwiftUI, no core, no clock (time is passed in, monotonic ms). Logic-tested in `ThemePreviewSessionTests`;
/// twin of Android `ui/ThemePreviewSession.kt`.
struct ThemePreviewSession<Target: Equatable> {
    enum End: Equatable { case kept, timeout, reverted, left, back }

    struct Running: Equatable {
        let target: Target
        let startedMs: Int64
        let deadlineMs: Int64
        let seq: Int
    }

    /// How a preview ended. Only `.kept` keeps `target`; every other end goes back to the previous theme.
    struct Ended: Equatable {
        let target: Target
        let how: End
        var keeps: Bool { how == .kept }
    }

    let durationMs: Int64
    private(set) var running: Running?
    private var seq = 0

    init(durationMs: Int64 = 15_000) { self.durationMs = durationMs }

    var isRunning: Bool { running != nil }

    /// Preview `target` (or switch to it while one runs): the countdown (re)starts from the full duration.
    @discardableResult
    mutating func start(_ target: Target, nowMs: Int64) -> Running {
        seq += 1
        let r = Running(target: target, startedMs: nowMs, deadlineMs: nowMs + durationMs, seq: seq)
        running = r
        return r
    }

    mutating func keep() -> Ended? { end(.kept) }
    mutating func revert() -> Ended? { end(.reverted) }
    mutating func leave() -> Ended? { end(.left) }
    mutating func back() -> Ended? { end(.back) }

    /// The clock moved: at or past the deadline the preview ends by itself (`.timeout`); before it, nothing.
    mutating func tick(nowMs: Int64) -> Ended? {
        guard let r = running, nowMs >= r.deadlineMs else { return nil }
        return end(.timeout)
    }

    /// A real choice made elsewhere ended the preview: forget it, nothing to undo.
    mutating func clear() { running = nil }

    /// Whole seconds left, rounded UP (15 … 1), 0 when nothing runs or the deadline passed.
    func secondsLeft(nowMs: Int64) -> Int {
        guard let r = running else { return 0 }
        let left = r.deadlineMs - nowMs
        guard left > 0 else { return 0 }
        return min(Int((Double(left) / 1000).rounded(.up)), Int((Double(durationMs) / 1000).rounded(.up)))
    }

    private mutating func end(_ how: End) -> Ended? {
        guard let r = running else { return nil }
        running = nil
        return Ended(target: r.target, how: how)
    }
}

/// The bar's words (same as Android).
enum ThemePreviewCopy {
    static func title(_ name: String) -> String { "Previewing \(name)" }

    /// The visible countdown line.
    static func countdown(_ secondsLeft: Int) -> String { "Going back in \(secondsLeft) s" }

    /// What VoiceOver hears: once when the preview starts, then at 10 and at 5 seconds left — never every second.
    static func announcement(name: String, secondsLeft: Int, durationMs: Int64 = 15_000) -> String {
        let total = Int((Double(durationMs) / 1000).rounded(.up))
        if secondsLeft > 10 { return "Previewing theme \(name). It goes back to your previous theme in \(total) seconds unless you press Keep." }
        if secondsLeft > 5 { return "10 seconds left to keep the theme \(name)." }
        if secondsLeft > 0 { return "5 seconds left to keep the theme \(name)." }
        return ""
    }

    static func keepLabel(_ name: String) -> String { "Keep the theme \(name)" }
    static let revertLabel = "Revert to your previous theme"
}
