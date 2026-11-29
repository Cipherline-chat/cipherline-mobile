import Foundation

// ios-round-4: the camera no-frames watchdog decision (CameraWatch.swift), free of LiveKit so the logic tests compile it.

/// The watchdog's decision, separated from LiveKit so it can be tested (Android `CameraHealth`).
struct CameraHealth {
    enum Action: Equatable { case none, rebuild, fail }
    static let stallSeconds: TimeInterval = 3
    static let graceSeconds: TimeInterval = 5
    static let rearmSeconds: TimeInterval = 30

    /// ios-call-pass: silence from the camera counts against it only while the app is in front with the screen lit (iOS pauses the
    /// capturer otherwise; judging that silence switched the camera off after a trip to Control Center or the screen going dark).
    static func canJudge(appActive: Bool, screenDarkAtEar: Bool) -> Bool { appActive && !screenDarkAtEar }

    private(set) var armedAt: Date
    private(set) var lastFrameAt: Date?
    private(set) var rebuilt = false
    private var healthySince: Date?

    init(now: Date) { armedAt = now }

    /// A (re)start of the capturer: a new grace window; the rebuild budget is kept.
    mutating func restarted(now: Date) { armedAt = now; lastFrameAt = nil; healthySince = nil }

    mutating func frame(now: Date) {
        if lastFrameAt == nil { healthySince = now }
        lastFrameAt = now
        if rebuilt, let h = healthySince, now.timeIntervalSince(h) >= Self.rearmSeconds { rebuilt = false }
    }

    /// Called about once a second while the camera is published and enabled.
    mutating func check(now: Date) -> Action {
        let stalled: Bool
        if let last = lastFrameAt { stalled = now.timeIntervalSince(last) >= Self.stallSeconds }
        else { stalled = now.timeIntervalSince(armedAt) >= Self.graceSeconds }
        guard stalled else { return .none }
        if rebuilt { return .fail }
        rebuilt = true
        return .rebuild
    }
}

