import SwiftUI

/// SOC-097 (blind, no Mac): desktop's SeasonalLayer. Marine snow from 1 Dec to 6 Jan (local time), behind page content:
/// use `.abyssSnow()` where a page paints its abyss background. Off under Reduce Motion or when the Appearance switch is off.
/// Mirrors `android/.../ui/SeasonalLayer.kt` (same flake tables).
enum Seasonal {
    static let key = "appearance.seasonal_effects"
    static func active(_ d: Date = Date()) -> Bool { if devForce { return true }; let c = Calendar.current.dateComponents([.month, .day], from: d); let at = (c.month ?? 0) * 100 + (c.day ?? 0); return at >= 1201 || at <= 106 }
    static func flakeCount(_ width: CGFloat) -> Int { min(max(10, Int((width / 96).rounded())), 22) }
    static let sizes: [CGFloat] = [2, 3, 2, 4, 2, 3, 5, 2, 3, 2, 4, 3, 2, 3, 2, 4]
    static let durs: [Double] = [26, 34, 29, 41, 24, 37, 31, 45, 27, 39, 33, 23, 36, 30, 43, 28]
    static let delays: [Double] = [0, -12, -25, -7, -33, -18, -3, -28, -9, -21, -15, -37, -5, -30, -11, -23]
    static let drifts: [CGFloat] = [18, -14, 26, -22, 12, -28, 20, 30, -16, 24, -25, 15, 28, -12, 22, -20]
    /// DEV: SIMCTL_CHILD_CL_DEV_SEASON=1 shows the snow out of season (screenshots). Compiled out of Release.
    #if DEBUG
    static let devForce = ProcessInfo.processInfo.environment["CL_DEV_SEASON"] != nil
    #else
    static let devForce = false
    #endif
    /// The moment drawn when the snow does not fall (low PerfTier): any t spreads the flakes over the page the same way.
    static let stillT: Double = 1_000_000
    static let opacity: [Double] = [0.5, 0.32, 0.62, 0.28, 0.45, 0.55, 0.3, 0.48, 0.38, 0.6, 0.34, 0.52, 0.42, 0.29, 0.58, 0.36]
}

private struct SnowBackdrop: View {
    @ClReduceMotion private var reduce
    @AppStorage("cl.seasonal.enabled") private var enabled = true
    /// Settings → Accessibility → Marine snow, only while Celebrations and effects is on (desktop).
    @ObservedObject private var a11y = A11yStore.shared
    @AmbientActive private var ambient
    /// Old phone / Low Power Mode / hot: the same flakes as one still frame (perf lane E). `.full` is exactly the ios-120-all look.
    @ClPerfTier private var tier
    var body: some View {
        if Seasonal.active() && enabled && a11y.prefs.effects && !reduce {
            Group {
                if tier.decorativeLoops {
                    // ios-120-all: 60 fps (was 10: the flakes stepped visibly). Not 120: the flakes drift at 20 - 35 pt/s, which looks the same at 60 and
                    // 120, and this full-screen layer sits behind EVERY thread for all of December, so 120 would hold the panel at its top rate for as
                    // long as a chat is open. 10 fps again in Low Power Mode / on a low-RAM phone. Paused while covered or in the background (it ran
                    // under pushed pages before).
                    TimelineView(.animation(minimumInterval: ClFrameRate.ambientInterval(legacy: 0.1) ?? 1.0 / 60, paused: !ambient)) { tl in
                        // nav-ios: drawn off the main thread (full-screen ambient layer behind every chat in December; same pixels).
                        Canvas(rendersAsynchronously: true) { ctx, size in Self.draw(ctx, size, t: tl.date.timeIntervalSince1970) }
                    }
                } else {
                    Canvas { ctx, size in Self.draw(ctx, size, t: Seasonal.stillT) }
                }
            }
            .allowsHitTesting(false)
        }
    }

    static func draw(_ ctx: GraphicsContext, _ size: CGSize, t: Double) {
        let n = Seasonal.flakeCount(size.width)
        for i in 0..<n {
            let k = i % 16, dur = Seasonal.durs[k]
            let phase = CGFloat(((t + Seasonal.delays[k]).truncatingRemainder(dividingBy: dur) + dur).truncatingRemainder(dividingBy: dur) / dur)
            let x = size.width * (0.03 + CGFloat(i) / CGFloat(n) * 0.92 + (i % 3 == 1 ? 0.03 : i % 3 == 2 ? -0.03 : 0)) + sin(phase * 6.2832) * Seasonal.drifts[k] * 0.5
            let y = -10 + phase * (size.height + 20)
            let fade = min(1, min(phase, 1 - phase) * 8)
            ctx.fill(Path(ellipseIn: CGRect(x: x - Seasonal.sizes[k], y: y - Seasonal.sizes[k], width: Seasonal.sizes[k] * 2, height: Seasonal.sizes[k] * 2)), with: .color(.white.opacity(Seasonal.opacity[k] * 0.6 * Double(fade))))
        }
    }
}

extension View {
    /// The abyss background with marine snow behind the content.
    func abyssSnow() -> some View { background(ZStack { Cl.Colors.abyss; SnowBackdrop() }.ignoresSafeArea()) }

}

/// Only the flakes (no abyss fill), for a page that paints its own background (Settings' water column).
struct SeasonalSnowLayer: View { var body: some View { SnowBackdrop() } }
