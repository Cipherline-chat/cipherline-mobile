import SwiftUI

// Desktop `styles/profile-cosmetics.css` decoration loops, as functions of time (seconds) — twin of Android
// ui/CosmeticMotion.kt. Every value is what the CSS animation would show at time t; under Reduce Motion (`still`)
// each returns the element's BASE style (CSS `animation: none`), e.g. a facet sweep is invisible and a traced
// constellation is drawn. `speed` = desktop `--pc-speed` (the item's speed option: 1 -> 1.6, 2 -> 1, 3 -> 0.6).
// iOS: written blind — it has not been built or run.

struct Mo {
    let t: Double
    let still: Bool
    var speed: Double = 1.0

    /// CSS `ease-in-out` = cubic-bezier(.42, 0, .58, 1).
    private func ease(_ x: Double) -> Double { Mo.cubic(0.42, 0, 0.58, 1, x) }
    private func lerp(_ a: Double, _ b: Double, _ f: Double) -> Double { a + (b - a) * f }

    /// 0..1..0 alternate with ease-in-out (`infinite alternate`); `delay` is the CSS animation-delay.
    func alt(_ dur: Double, _ delay: Double = 0) -> Double {
        let x = (t - delay) / dur, c = x.rounded(.down)
        var f = x - c
        if ((Int64(c) % 2) + 2) % 2 == 1 { f = 1 - f }
        return ease(f)
    }
    /// 0..1 linear repeat (`linear infinite`).
    func lin(_ dur: Double, _ delay: Double = 0) -> Double { let x = (t - delay) / dur; return x - x.rounded(.down) }

    func breathe() -> Double { still ? 1.0 : lerp(0.55, 1.0, alt(5.2)) }
    /// pathLength-100 dash offset of `.pc-glint` (dasharray 5 95).
    func glint() -> Double { still ? 0.0 : 100 - 100 * lin(9.0) }
    /// `.pc-dashflow`: offset 0 -> -dash over dash * .42 s * speed.
    func dashflow(_ dash: Double) -> Double { still ? 0.0 : -dash * lin(dash * 0.42 * speed) }
    func flicker() -> Double { still ? 1.0 : Mo.steps(lin(2.3), Mo.FLICKER) }
    func neonFlicker() -> Double { still ? 1.0 : Mo.steps(lin(4.1), Mo.NEON_FLICKER) }
    /// `.pc-twinkle`: (opacity, scale).
    func twinkle(_ delay: Double = 0, _ dur: Double = 3.6) -> (Double, Double) {
        if still { return (1, 1) }
        let a = alt(dur, delay)
        return (lerp(0.25, 1.0, a), lerp(0.7, 1.05, a))
    }
    func sway(_ delay: Double = 0) -> Double { still ? 0.0 : lerp(-2.6, 2.6, alt(6.8 * speed, delay)) }
    /// `.pc-sway--long`: (rotate, skewX) degrees.
    func swayLong(_ delay: Double = 0) -> (Double, Double) {
        if still { return (0, 0) }
        let a = alt(7.6 * speed, delay)
        return (lerp(-3.4, 2.4, a), lerp(1.5, -1.5, a))
    }
    func swayFan() -> Double { still ? 0.0 : lerp(-2.0, 2.0, alt(9.0)) }
    func bob() -> Double { still ? 0.0 : lerp(1.5, -2.5, alt(4.6)) }
    /// `.pc-glide`: (translateY, rotate, scaleX).
    func glide() -> (Double, Double, Double) {
        if still { return (0, 0, 1) }
        let a = alt(8.0)
        return (lerp(1.0, -2.0, a), lerp(-2.2, 2.0, a), lerp(0.97, 1.0, a))
    }
    /// `.pc-spin` degrees (24 s; `--rev` 37 s reversed).
    func spin(_ rev: Bool = false) -> Double { still ? 0.0 : (rev ? -360 * lin(37 * speed) : 360 * lin(24 * speed)) }
    /// `.pc-orbit` degrees (30 s * speed); the counter-rotation is its negative.
    func orbit() -> Double { still ? 0.0 : 360 * lin(30 * speed) }
    /// `.pc-flap`: (scaleX, scaleY).
    func flap(_ delay: Double) -> (Double, Double) {
        if still { return (1, 1) }
        let a = alt(0.34, delay)
        return (lerp(1.0, 0.92, a), lerp(1.0, 0.3, a))
    }
    /// `.pc-facet` opacity (base 0).
    func facet(_ delay: Double) -> Double {
        if still { return 0 }
        let p = lin(7.2, delay)
        if p < 0.03 { return p / 0.03 }
        if p < 0.10 { return 1 - (p - 0.03) / 0.07 }
        return 0
    }
    /// `.pc-trace` dash offset (pathLength 100, dasharray 100 100).
    func trace(_ delay: Double) -> Double {
        if still { return 0 }
        let p = lin(9.3, delay)
        if p < 0.35 { return 100 * (1 - ease(p / 0.35)) }
        if p < 0.65 { return 0 }
        return -100 * ease((p - 0.65) / 0.35)
    }
    func corona(_ delay: Double, _ dur: Double) -> Double { still ? 1.0 : lerp(0.62, 1.0, alt(dur, delay)) }

    private static let FLICKER: [(Double, Double)] = [(0.0, 0.92), (0.09, 0.74), (0.17, 1.0), (0.31, 0.86), (0.44, 0.97), (0.58, 0.78), (0.66, 0.95), (0.83, 0.84)]
    private static let NEON_FLICKER: [(Double, Double)] = [(0.0, 1.0), (0.71, 0.35), (0.72, 1.0), (0.74, 0.2), (0.755, 0.95), (0.88, 0.55), (0.89, 1.0)]
    private static func steps(_ p: Double, _ k: [(Double, Double)]) -> Double {
        var v = k[0].1
        for (at, x) in k where p >= at { v = x }
        return v
    }
    /// Solve a CSS cubic-bezier timing function for progress x.
    static func cubic(_ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double, _ x: Double) -> Double {
        if x <= 0 { return 0 }
        if x >= 1 { return 1 }
        func bx(_ s: Double) -> Double { 3 * (1 - s) * (1 - s) * s * x1 + 3 * (1 - s) * s * s * x2 + s * s * s }
        func by(_ s: Double) -> Double { 3 * (1 - s) * (1 - s) * s * y1 + 3 * (1 - s) * s * s * y2 + s * s * s }
        var lo = 0.0, hi = 1.0, s = x
        for _ in 0..<24 {
            let v = bx(s)
            if abs(v - x) < 1e-5 { return by(s) }
            if v < x { lo = s } else { hi = s }
            s = (lo + hi) / 2
        }
        return by(s)
    }
}

// ── motion policy (twin of Android CosmeticArt.kt ArtMotion / rememberArtClock) ───────────────────
// Desktop loops a profile's art while its window is in front. Here every clock runs only while `@AmbientActive`
// (app active, page not covered, Reduce Motion off), and every loop is BOUNDED: it rests after `seconds` of motion
// and is re-armed when the page comes back. Under Reduce Motion the art is desktop's still (each loop's base style).

/// How long art may move before it rests.
enum ArtMotion {
    /// Profile card / editor preview / the selected picker tile: desktop plays these continuously; we rest after a minute.
    case card
    /// Avatars in lists, rows, calls (a list of moving rings is a battery drain).
    case row
    /// A still frame at t = 0 (picker tiles at rest).
    case rest
    var seconds: Double { switch self { case .card: return 60; case .row: return 12; case .rest: return 0 } }
    var fps: Int { switch self { case .card: return 30; case .row: return 15; case .rest: return 1 } }
}

/// Desktop passes `compact` for the picker's / lists' small avatars: fine-detailed items draw a bolder version.
func compactAt(_ size: CGFloat) -> Bool { size <= 48 }

/// Gives `content` the art clock: `t` = seconds of motion so far (bounded by `motion.seconds`), `still` = Reduce Motion.
struct ArtTimeline<Content: View>: View {
    let motion: ArtMotion
    let fps: Int
    let content: (_ t: Double, _ still: Bool) -> Content
    @AmbientActive private var active
    @ClReduceMotion private var reduce
    /// perf lane E: below `.full` the clock runs at <= 15 fps, and list-row art (and everything when hot) is a still frame.
    @ClPerfTier private var tier
    @State private var runStart = Date()
    @State private var base = 0.0
    /// ios-120-all: the bounded run is over (the timeline pauses on its last frame).
    @State private var ended = false

    init(motion: ArtMotion, fps: Int? = nil, @ViewBuilder content: @escaping (_ t: Double, _ still: Bool) -> Content) {
        self.motion = motion; self.fps = max(1, min(60, fps ?? motion.fps)); self.content = content
    }

    var body: some View {
        Group {
            let cap = tier.artFps(min(fps, motion == .card ? 30 : 15), small: motion == .row)
            if reduce || motion.seconds <= 0 || cap <= 0 {
                content(0, reduce)
            } else if active {
                let left = max(0, motion.seconds - base)
                // ios-120-all: every display frame (120 Hz on ProMotion) for the bounded run; it was 30 fps on cards and 15 on rows, the
                // stutter people saw first. Low Power Mode / a low-RAM phone keep the old cheap rate (ClFrameRate.ambientInterval).
                // perf lane E: only below `.full` the clock is capped (<= 15 fps); `.full` is exactly the line above.
                TimelineView(.animation(minimumInterval: tier == .full ? ClFrameRate.ambientInterval(legacy: 1.0 / Double(min(fps, motion == .card ? 30 : 15))) : 1.0 / Double(cap), paused: ended)) { tl in
                    content(base + min(left, max(0, tl.date.timeIntervalSince(runStart))), false)
                }
                .task(id: runStart) {
                    ended = false
                    try? await Task.sleep(nanoseconds: UInt64(left * 1_000_000_000))
                    if !Task.isCancelled { ended = true }
                }
            } else {
                content(base, false)
            }
        }
        .onChange(of: active) { on in
            if on { runStart = Date() } else { base = min(motion.seconds, base + Date().timeIntervalSince(runStart)) }
        }
    }
}
