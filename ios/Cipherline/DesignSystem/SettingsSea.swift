import SwiftUI

// Settings ambience — desktop's "Descent" water column (`SeaBackdrop.tsx`, `settings-descent.css`). Twin of
// android design/SettingsSea.kt (blind: the Mac was unavailable when this was written).
//
// A tall gradient that pans darker per depth zone (1100 ms), bioluminescent motes that thin out with depth
// (~30 fps via TimelineView(.periodic), only while ambient-active: app active, page not covered, Reduce Motion
// off, Low Power Mode off, the app's "Background motion" switch on) and a coral vignette at the abyss.

enum SeaZone: Int, CaseIterable {
    case surface, twilight, midnight, abyss
    var label: String { ["Surface", "Twilight", "Midnight", "The Abyss"][rawValue] }
    var depth: Int { [0, 200, 1000, 4000][rawValue] }
    var moteCount: Int { [22, 17, 10, 5][rawValue] }
    var speed: Double { [1, 0.8, 0.55, 0.35][rawValue] }
}

enum SeaMotion {
    /// Settings > Appearance > "Background motion" (default on).
    static let key = "appearance.ambient_motion"
}

private struct SeaMote { var x: Double; var y: Double; var r: Double; var a: Double; var p: Double; var v: Double; var warm: Bool }

private final class SeaMotes {
    var motes: [SeaMote] = []
    var size: CGSize = .zero
    var last: Date? = nil
    private func spawn(_ y: Double?) -> SeaMote {
        SeaMote(x: .random(in: 0...max(1, size.width)), y: y ?? .random(in: 0...max(1, size.height)), r: 0.8 + .random(in: 0...1.8),
                a: 0.05 + .random(in: 0...0.22), p: .random(in: 0...(2 * .pi)), v: 0.12 + .random(in: 0...0.3), warm: Double.random(in: 0...1) < 0.04)
    }
    func step(_ now: Date, in s: CGSize, target: Int, speed: Double) {
        if s != size { size = s; motes = [] }
        while motes.count < target { motes.append(spawn(nil)) }
        if motes.count > target { motes.removeLast(motes.count - target) }
        let steps = min(4, (last.map { now.timeIntervalSince($0) } ?? 1 / 60) * 60)
        last = now
        for i in motes.indices {
            motes[i].y -= motes[i].v * speed * steps
            motes[i].p += 0.012 * steps
            if motes[i].y < -10 { motes[i] = spawn(Double(size.height) + 8) }
        }
    }
}

struct SettingsSea: View {
    let zone: SeaZone
    @AmbientActive private var ambient
    @ClReduceMotion private var reduce
    @AppStorage("cl.settings.ambient") private var enabled = true
    @State private var lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
    @State private var motes = SeaMotes()
    /// Settings → Accessibility → Home ambience, only while Celebrations and effects is on (desktop).
    @ObservedObject private var a11y = A11yStore.shared
    private var active: Bool { ambient && enabled && a11y.prefs.effects && !lowPower && !reduce }

    var body: some View {
        GeometryReader { geo in
            let h = geo.size.height
            ZStack(alignment: .top) {
                // App themes: Dark keeps its sea; any other theme descends from its own panels to its ground.
                let theme = ClTheme.palette
                LinearGradient(stops: theme.id == "dark" && theme.customId == nil ? [
                    .init(color: Color(red: 0x10 / 255, green: 0x18 / 255, blue: 0x30 / 255), location: 0),
                    .init(color: Color(red: 0x0C / 255, green: 0x12 / 255, blue: 0x26 / 255), location: 0.22),
                    .init(color: Color(red: 0x0B / 255, green: 0x0F / 255, blue: 0x1E / 255), location: 0.45),
                    .init(color: Color(red: 0x08 / 255, green: 0x0B / 255, blue: 0x17 / 255), location: 0.72),
                    .init(color: Color(red: 0x05 / 255, green: 0x07 / 255, blue: 0x0F / 255), location: 1),
                ] : [.init(color: theme.tokens.colorsDeep, location: 0), .init(color: theme.tokens.colorsAbyss, location: 0.45), .init(color: theme.tokens.colorsSink, location: 1)],
                startPoint: .top, endPoint: .bottom)
                .frame(height: h * 2.6)
                .offset(y: -CGFloat(zone.rawValue) * h * 0.4)
                .animation(reduce ? nil : .timingCurve(0.45, 0.05, 0.2, 1, duration: 1.1), value: zone)
                RadialGradient(colors: [Color(red: 1, green: 107 / 255, blue: 94 / 255).opacity(0.10), .clear], center: UnitPoint(x: 0.5, y: 1.1), startRadius: 0, endRadius: geo.size.width * 0.66)
                    .opacity(zone == .abyss ? 1 : 0)
                    .animation(reduce ? nil : .easeInOut(duration: 0.9), value: zone)
                if active {
                    // ios-120-all: display rate (was 30 fps); 30 again in Low Power Mode / on a low-RAM phone.
                    TimelineView(.animation(minimumInterval: ClFrameRate.ambientInterval(legacy: 1.0 / 30))) { tl in
                        // nav-ios: drawn off the main thread (an ambient layer: one frame of latency is invisible; same pixels).
                        Canvas(rendersAsynchronously: true) { ctx, size in
                            motes.step(tl.date, in: size, target: zone.moteCount, speed: zone.speed)
                            for m in motes.motes {
                                let cx = m.x + sin(m.p) * 14
                                let c = m.warm ? Color(red: 1, green: 201 / 255, blue: 77 / 255) : Color(red: 37 / 255, green: 224 / 255, blue: 200 / 255)
                                ctx.fill(Path(ellipseIn: CGRect(x: cx - m.r, y: m.y - m.r, width: m.r * 2, height: m.r * 2)), with: .color(c.opacity(m.a)))
                            }
                        }
                    }
                    .transition(.opacity)
                }
            }
            .frame(width: geo.size.width, height: h, alignment: .top)
            .clipped()
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .onReceive(NotificationCenter.default.publisher(for: .NSProcessInfoPowerStateDidChange)) { _ in
            lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        }
    }
}

extension View {
    /// The settings water column (and the seasonal marine snow) behind a settings page.
    func settingsSea(_ zone: SeaZone) -> some View {
        background(ZStack { Cl.Colors.abyss; SettingsSea(zone: zone); SeasonalSnowLayer() }.ignoresSafeArea())
    }

    /// Desktop `.sd-cardin` / `.sd-listin`: rise 22 pt and fade in once, staggered by `index` (Reduce Motion: none).
    func sdEnter(_ index: Int, step: Double = 0.06) -> some View { modifier(SdEnter(index: index, step: step)) }
    /// The same, taking the next slot from the pane's `sdStagger` counter (cards in the order they appear).
    func sdEnterNext() -> some View { modifier(SdEnter(index: nil, step: 0.06)) }
}

/// Hands each card on a freshly opened pane the next stagger slot (60 ms apart, desktop nth-child delays).
final class SdStaggerCounter { private var n = 0; func next() -> Int { defer { n += 1 }; return n } }
private struct SdStaggerKey: EnvironmentKey { static let defaultValue: SdStaggerCounter? = nil }
extension EnvironmentValues {
    var sdStagger: SdStaggerCounter? { get { self[SdStaggerKey.self] } set { self[SdStaggerKey.self] = newValue } }
}

private struct SdEnter: ViewModifier {
    let index: Int?
    let step: Double
    @ClReduceMotion private var reduce
    @Environment(\.sdStagger) private var stagger
    @State private var shown = false
    func body(content: Content) -> some View {
        content
            .opacity(shown || reduce ? 1 : 0)
            .offset(y: shown || reduce ? 0 : 22)
            .onAppear {
                guard !reduce, !shown else { return }
                let i = index ?? stagger?.next() ?? 0
                withAnimation(.spring(response: 0.52, dampingFraction: 0.68).delay(Double(min(i, 6)) * step)) { shown = true }
            }
    }
}
