import Foundation

// ios-120-all: pure rules behind "everything runs at the display's full rate" (120 Hz on ProMotion iPhones).
// No SwiftUI / UIKit / QuartzCore here, so CipherlineLogicTests covers them; the display links that use them are in FrameRate.swift
// (the booster), PageStack.swift (page slides) and HomeView.swift / NavPill.swift (pager settle, pill spring).

/// The rates every interactive or animating display link asks for. ProMotion picks the display rate from the highest request, and a
/// link that asks for nothing (or only `preferredFramesPerSecond = 60`) holds the whole screen at 60. 80 is the floor: when a frame
/// budget is missed the system may step down, but never below the point where motion visibly judders.
enum FrameRateSpec {
    static let minimum: Float = 80
    static let maximum: Float = 120
    static let preferred: Float = 120
    /// After the last finger lifts, the booster keeps the screen at full rate this long: it covers the release animation that follows
    /// (page settle ≤ 0.42 s, pager glide 0.47 s, sheet / spring settles) and a deceleration's first, fastest part.
    static let touchTail: Double = 0.75
}

/// When the full-rate booster must run: while anything holds it (a finger down, a page being dragged) and until the latest deadline a
/// pulse or a release asked for. Pure bookkeeping; `FrameRateBoost` turns `wants(now:)` into a running / paused display link.
struct BoostClock {
    private(set) var holds: [String: Int] = [:]
    private(set) var until: Double = 0

    mutating func hold(_ reason: String) { holds[reason, default: 0] += 1 }
    /// Drops one hold of `reason` (an unmatched release is ignored) and keeps the boost `tail` seconds longer.
    mutating func release(_ reason: String, now: Double, tail: Double) {
        if let n = holds[reason] { holds[reason] = n > 1 ? n - 1 : nil }
        pulse(now: now, seconds: tail)
    }
    /// Full rate for at least `seconds` from `now` (an animation of known length that no finger started).
    mutating func pulse(now: Double, seconds: Double) {
        guard seconds.isFinite, seconds > 0 else { return }
        until = max(until, now + seconds)
    }
    /// Every hold of `reason` is gone (the touches were cancelled wholesale, the app left the foreground).
    mutating func clear(_ reason: String) { holds[reason] = nil }
    func wants(now: Double) -> Bool { !holds.isEmpty || now < until }
}

/// Decorative, indefinite motion (Settings sea motes, server glow, card art, snow, call ripples) used to be pinned at 10 - 30 fps on purpose,
/// which on a 120 Hz screen is the stutter people notice first. It now follows the display; only Low Power Mode (where iOS itself holds
/// the screen at 60) and a low-RAM phone keep the old cheap rate. `nil` = every display frame (TimelineView's `.animation` schedule).
enum AmbientRate {
    static let cheapInterval: Double = 1.0 / 30
    static func interval(lowPower: Bool, lowEnd: Bool) -> Double? { lowPower || lowEnd ? cheapInterval : nil }
    /// A schedule that USED to tick at `legacy` seconds: the display rate now, unless the phone is in the cheap mode, where it keeps the
    /// slower of its old rate and the cheap one (snow at 10 fps stays 10 there).
    static func interval(legacy: Double, lowPower: Bool, lowEnd: Bool) -> Double? {
        guard lowPower || lowEnd else { return nil }
        return max(legacy, cheapInterval)
    }
}

/// A CSS-style cubic bezier easing (x1, y1, x2, y2), the same solve `PagerEase` uses.
struct CubicEase: Equatable {
    let x1: Double, y1: Double, x2: Double, y2: Double
    init(_ c: [Double]) { x1 = c[0]; y1 = c[1]; x2 = c[2]; y2 = c[3] }
    init(x1: Double, y1: Double, x2: Double, y2: Double) { self.x1 = x1; self.y1 = y1; self.x2 = x2; self.y2 = y2 }

    /// Eased 0...1 for linear time 0...1 (exactly 0 at 0 and 1 at 1).
    func value(_ t: Double) -> Double {
        if !(t > 0) { return 0 }
        if t >= 1 { return 1 }
        func bx(_ u: Double) -> Double { let m = 1 - u; return 3 * m * m * u * x1 + 3 * m * u * u * x2 + u * u * u }
        func by(_ u: Double) -> Double { let m = 1 - u; return 3 * m * m * u * y1 + 3 * m * u * u * y2 + u * u * u }
        func dbx(_ u: Double) -> Double { let m = 1 - u; return 3 * m * m * x1 + 6 * m * u * (x2 - x1) + 3 * u * u * (1 - x2) }
        var u = t
        for _ in 0..<8 {
            let d = dbx(u)
            if abs(d) < 1e-6 { break }
            let next = u - (bx(u) - t) / d
            if next < 0 || next > 1 { break }
            u = next
        }
        if abs(bx(u) - t) > 1e-5 {
            var lo = 0.0, hi = 1.0
            for _ in 0..<40 { let mid = (lo + hi) / 2; if bx(mid) < t { lo = mid } else { hi = mid } }
            u = (lo + hi) / 2
        }
        return by(u)
    }
}

/// One page slide (push, pop, crossfade, or the settle after a finger lets go), as a pure function of time. `PageAnimator` evaluates it
/// once per display frame. Replaces SwiftUI's `withAnimation` for pages: the model value is the REAL on-screen value at every frame, so a
/// finger that catches a page mid-slide starts from where it is (with `withAnimation` the model already held the target and the page
/// jumped under the finger), and the frame rate is the display link's 80 - 120 request, not whatever SwiftUI picks.
enum PageTween: Equatable {
    /// A timed curve: `ease` over `seconds`.
    case curve(CubicEase, seconds: Double)
    /// A critically damped spring (no overshoot on a page) with stiffness `k` (mass 1) and the finger's speed at release, `velocity`,
    /// in "distances per second" toward the target (SwiftUI's `interpolatingSpring(initialVelocity:)` unit).
    case spring(stiffness: Double, velocity: Double)

    /// The remaining fraction of the distance at `elapsed` seconds (1 at the start, 0 at rest) and whether it is done.
    func remaining(at elapsed: Double) -> (u: Double, done: Bool) {
        let t = max(0, elapsed)
        switch self {
        case let .curve(ease, seconds):
            guard seconds > 0, t < seconds else { return (0, true) }
            return (1 - ease.value(t / seconds), false)
        case let .spring(k, v):
            let w = max(k, 1).squareRoot()
            // u(t) = (1 + (w - v) t) e^(-w t): u(0) = 1, u'(0) = -v. Critically damped: at most one zero crossing, and none for v <= w.
            let e = exp(-w * t)
            let u = (1 + (w - v) * t) * e
            let du = ((w - v) - w * (1 + (w - v) * t)) * e
            // At rest when under a thousandth of the distance (< 0.4 pt on a 400 pt screen) and nearly still, or after a hard cap.
            if (abs(u) < 0.001 && abs(du) < 0.05) || t >= PageTween.springCap { return (0, true) }
            return (u, false)
        }
    }

    /// No spring runs longer than this (a pathological velocity would otherwise creep).
    static let springCap: Double = 1.2

    /// The value at `elapsed` going `from` → `to`.
    func value(from: Double, to: Double, elapsed: Double) -> (value: Double, done: Bool) {
        let r = remaining(at: elapsed)
        return r.done ? (to, true) : (to + (from - to) * r.u, false)
    }
}
