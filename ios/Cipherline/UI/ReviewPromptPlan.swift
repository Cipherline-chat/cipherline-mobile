import Foundation

/// The pure parts of the "rate the app" ask (Foundation only, so `ReviewPromptPlanTests` runs without the app). WHEN to ask is decided in the
/// Rust core (`cl_sync::review_prompt`: account age, open days, the 20th message / a 2-minute call, the 120-day cooldown, at most 3 requests);
/// the app only supplies where it is right now and shows Apple's own system prompt.
enum ReviewPromptPlan {
    /// Whole seconds a call lasted, from when its page opened to now. Never negative (a clock step back reads as 0); nil when it never connected.
    static func callSeconds(connectedAt: Date?, now: Date) -> UInt32? {
        guard let at = connectedAt else { return nil }
        let s = now.timeIntervalSince(at)
        guard s.isFinite else { return 0 }
        return UInt32(max(0, min(s, Double(UInt32.max))))
    }

    /// Pause between a good moment and the ask, so the system prompt never lands on top of the thing the person just did.
    static let settleSecondsAfterMessage: Double = 1.2
    static let settleSecondsAfterCall: Double = 1.5

    /// The phone's UTC offset in seconds right now (for "distinct local days").
    static func tzOffsetSeconds(_ zone: TimeZone = .current, at date: Date = Date()) -> Int32 { Int32(zone.secondsFromGMT(for: date)) }
}
