import SwiftUI
import UIKit

// The nav pill — the mobile app's `src/shell/pill/NavPill.tsx`, built to the owner's spec
// (the nav-bubble design spec). A lume MEMBRANE sits behind four buttons: two edges each chase
// the same target on their own spring (nearer edge stiff, farther loose), and the gap between
// them is the bubble, so the stretch is emergent. Width and left animate — never a scale — and
// every corner pair sums to 100 %, so the caps stay round. It tracks the pager live: follows the
// thumb at 62 % up to halfway, then pops to the next slot.

struct NavGlyphCut { let d: String; let strokeWidth: CGFloat }
struct NavGlyphLayer { let d: String; let fill: Bool; let strokeWidth: CGFloat; let cutouts: [NavGlyphCut]; let occluder: NavGlyphCut? }
struct NavPage: Identifiable { let id: String; let label: String; let layers: [NavGlyphLayer] }

// Geometry (math/blob.ts).
enum NavMetrics {
    static let buttonW: CGFloat = 54, buttonH: CGFloat = 46, gap: CGFloat = 4, pad: CGFloat = 6, border: CGFloat = 1.5
    static let slot = buttonW + gap
    static let sz: CGFloat = 46, blobTop: CGFloat = 6
    /// Owner (2026-11-18): the blob's gap to the pill's rounded END equals its gap to the top / bottom (pad + border), so it is concentric
    /// with the end cap. The 54 pt button already leaves (54 - 46) / 2 each side of the blob, so the row's end padding is `pad` less that.
    static let padX: CGFloat = pad - (buttonW - sz) / 2
    static let blobLeft: CGFloat = padX + (buttonW - sz) / 2
    static var width: CGFloat { CGFloat(navPages.count) * buttonW + CGFloat(navPages.count - 1) * gap + 2 * padX + 2 * border }
    static let height = buttonH + 2 * pad + 2 * border
}

/// Follow, then pop (spec §4).
func navLanding(_ frac: CGFloat?, _ page: Int, _ count: Int) -> Int { min(max(Int(((frac ?? CGFloat(page))).rounded()), 0), count - 1) }
func navAim(_ frac: CGFloat?, _ page: Int, _ count: Int) -> CGFloat {
    let at = frac ?? CGFloat(page)
    let landing = navLanding(frac, page, count)
    let off = at - CGFloat(page)
    let aim = abs(off) <= 0.5 && landing == page ? CGFloat(page) + off * 0.62 : CGFloat(landing)
    return min(max(aim, 0), CGFloat(count - 1))
}

/// One haptic tick per page boundary actually crossed, however fast (gestures-perf; mirrors Android `PageTicker` in
/// design/AxisLock.kt, same test table). The page only changes once the position is 0.6 past the previous page (0.5 is the
/// rounding line, 0.1 hysteresis), so a finger wobbling on the boundary does not buzz repeatedly. A muted move (the pill's own
/// tap already buzzed) earns nothing but is remembered.
struct PageTicker {
    private var last: Int
    static let switchDistance: CGFloat = 0.6
    static let gap: TimeInterval = 0.045
    static let maxTicks = 4
    init(start: Int) { last = start }
    mutating func onPosition(_ pos: CGFloat, muted: Bool = false) -> Int {
        let page = Int(pos.rounded())
        if page == last || abs(pos - CGFloat(last)) < Self.switchDistance { return 0 }
        let n = abs(page - last)
        last = page
        return muted ? 0 : min(n, Self.maxTicks)
    }
}

/// The spring (math/membrane.ts — constants verbatim from the spec), stepped on a display link
/// only while something moves.
final class Membrane: ObservableObject {
    @Published private(set) var a: CGFloat
    @Published private(set) var b: CGFloat
    @Published private(set) var wob: CGFloat = 0
    @Published private(set) var landing: Int
    private var va: CGFloat = 0, vb: CGFloat = 0
    private var frac: CGFloat?
    private var page: Int
    private var reduce = false
    private var link: CADisplayLink?
    private var last: CFTimeInterval = 0
    private var ticker: PageTicker
    private let tick = UISelectionFeedbackGenerator()
    /// Set by a tab tap: its own haptic already fired, so the page ticks of that move stay quiet.
    var muteTicks = false

    init(page: Int) {
        self.page = page; landing = page; ticker = PageTicker(start: page)
        let start = CGFloat(page) * NavMetrics.slot
        a = start; b = start
    }

    private var target: CGFloat { navAim(frac, page, navPages.count) * NavMetrics.slot }

    func update(frac: CGFloat?, page: Int, reduce: Bool) {
        self.frac = frac; self.page = page; self.reduce = reduce
        let l = navLanding(frac, page, navPages.count)
        if landing != l { landing = l }
        // The position follows the finger while dragging; after a release it is the page the pager is heading for, so a fling
        // across several pages still earns one tick per page crossed.
        let ticks = ticker.onPosition(frac ?? CGFloat(page), muted: muteTicks)
        for i in 0..<ticks {
            if i == 0 { tick.selectionChanged() }
            else { DispatchQueue.main.asyncAfter(deadline: .now() + PageTicker.gap * Double(i)) { [tick] in tick.selectionChanged() } }
        }
        if reduce { stop(); snap(); return }
        let t = target
        if frac == nil && a == t && b == t && va == 0 && vb == 0 { return }
        if link == nil {
            last = 0
            // ios-120-all: 80 - 120 Hz via ClFrameRate (weak trampoline: the membrane is not retained by its own link).
            link = ClFrameRate.link("pill-spring") { [weak self] l in self?.step(l) }
        }
    }

    private func step(_ l: CADisplayLink) {
        // smooth-ios: the first step is one frame of the rate the display granted (it assumed 1/60: at 120 Hz the blob jumped a double step
        // on the frame the spring started).
        let dt = CGFloat(last == 0 ? max(l.targetTimestamp - l.timestamp, 1.0 / 120) : min(l.timestamp - last, 1.0 / 30))
        last = l.timestamp
        let t = target
        let leadA = abs(t - a) <= abs(t - b)
        let (sa, da): (CGFloat, CGFloat) = leadA ? (360, 30) : (92, 16)
        let (sb, db): (CGFloat, CGFloat) = leadA ? (92, 16) : (360, 30)
        va += (-sa * (a - t) - da * va) * dt
        vb += (-sb * (b - t) - db * vb) * dt
        let na = a + va * dt, nb = b + vb * dt
        wob = wob * 0.9 + (va - vb) * dt * 0.5
        a = na; b = nb
        let settled = abs(a - t) < 0.4 && abs(b - t) < 0.4 && abs(va) < 10 && abs(vb) < 10 && abs(wob) < 0.15
        if frac == nil && settled { snap(); stop() }
    }

    private func snap() { let t = target; a = t; b = t; va = 0; vb = 0; wob = 0 }
    private func stop() { link?.invalidate(); link = nil }
    deinit { link?.invalidate() }
}

/// The blob's outline (spec §5): elliptical corners whose pairs always sum to 100 %.
private struct BlobShape: Shape {
    let a: CGFloat, b: CGFloat, wob: CGFloat, landing: Int
    func path(in rect: CGRect) -> Path {
        let sz = NavMetrics.sz
        let left = min(a, b), right = max(a, b)
        let w = sz + (right - left)
        let s = min((w - sz) / sz, 1.6)
        let jig = min(max(wob * 0.5, -1), 1)
        let h = sz * (1 - s * 0.22 + jig * 0.11)
        let round = s > 0.015 || abs(jig) > 0.02
        let taper = round ? min(50 + s * 24 + jig * 5, 80) : 50
        let head = 100 - taper
        let headRight = CGFloat(landing) * NavMetrics.slot >= right - 0.5
        let hx: [CGFloat] = headRight ? [taper, head, head, taper] : [head, taper, taper, head]
        let x = NavMetrics.border + NavMetrics.blobLeft + left
        let y = NavMetrics.border + NavMetrics.blobTop + (sz - h) / 2
        return ellipticalRoundRect(CGRect(x: x, y: y, width: w, height: h), rx: hx.map { $0 / 100 * w }, ry: h / 2)
    }
}

/// A rounded rect with per-corner horizontal radii (TL, TR, BR, BL) and one vertical radius.
private func ellipticalRoundRect(_ r: CGRect, rx: [CGFloat], ry: CGFloat) -> Path {
    let k: CGFloat = 0.5522847498307936
    var p = Path()
    p.move(to: CGPoint(x: r.minX + rx[0], y: r.minY))
    p.addLine(to: CGPoint(x: r.maxX - rx[1], y: r.minY))
    p.addCurve(to: CGPoint(x: r.maxX, y: r.minY + ry), control1: CGPoint(x: r.maxX - rx[1] * (1 - k), y: r.minY), control2: CGPoint(x: r.maxX, y: r.minY + ry * (1 - k)))
    p.addLine(to: CGPoint(x: r.maxX, y: r.maxY - ry))
    p.addCurve(to: CGPoint(x: r.maxX - rx[2], y: r.maxY), control1: CGPoint(x: r.maxX, y: r.maxY - ry * (1 - k)), control2: CGPoint(x: r.maxX - rx[2] * (1 - k), y: r.maxY))
    p.addLine(to: CGPoint(x: r.minX + rx[3], y: r.maxY))
    p.addCurve(to: CGPoint(x: r.minX, y: r.maxY - ry), control1: CGPoint(x: r.minX + rx[3] * (1 - k), y: r.maxY), control2: CGPoint(x: r.minX, y: r.maxY - ry * (1 - k)))
    p.addLine(to: CGPoint(x: r.minX, y: r.minY + ry))
    p.addCurve(to: CGPoint(x: r.minX + rx[0], y: r.minY), control1: CGPoint(x: r.minX, y: r.minY + ry * (1 - k)), control2: CGPoint(x: r.minX + rx[0] * (1 - k), y: r.minY))
    p.closeSubpath()
    return p
}

/// A nav glyph on its 24-unit grid; cutouts and occluders are erased in an offscreen layer
/// (equal to the mobile app's Skia path ops).
struct NavGlyph: View {
    let page: NavPage
    let color: Color
    var size: CGFloat = 21
    var body: some View {
        Canvas { ctx, sz in
            let u = sz.width / 24
            ctx.scaleBy(x: u, y: u)
            for layer in page.layers {
                ctx.drawLayer { l in
                    let path = parseIconPath(layer.d)
                    if layer.fill { l.fill(path, with: .color(color)) }
                    else { l.stroke(path, with: .color(color), style: StrokeStyle(lineWidth: layer.strokeWidth, lineCap: .round, lineJoin: .round)) }
                    l.blendMode = .clear
                    for c in layer.cutouts { l.stroke(parseIconPath(c.d), with: .color(.black), style: StrokeStyle(lineWidth: c.strokeWidth, lineCap: .round, lineJoin: .round)) }
                    if let o = layer.occluder {
                        let op = parseIconPath(o.d)
                        l.fill(op, with: .color(.black))
                        l.stroke(op, with: .color(.black), style: StrokeStyle(lineWidth: o.strokeWidth, lineCap: .round, lineJoin: .round))
                    }
                }
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

struct NavPill: View {
    @ObservedObject var membrane: Membrane
    /// The page lit right now: during a drag the rounded position, otherwise the committed page.
    let lit: Int
    let selected: Int
    let badges: [String: Int]
    let onPick: (Int) -> Void
    /// gestures #166 (twin of Android `NavPill` onScrub): press and slide along the pill, the page under the finger is picked
    /// live with a selection tick per change; lift to stay. A plain tap still goes to the button (`onPick`).
    var onScrub: ((Int) -> Void)? = nil
    @ClReduceMotion private var reduce
    /// iOS Reduce Transparency: a solid pill instead of the backdrop blur; Increase Contrast: a stronger rim.
    @Environment(\.accessibilityReduceTransparency) private var solid
    @Environment(\.colorSchemeContrast) private var contrast
    /// Old phone / Low Power Mode / hot (PerfTier): a solid tinted pill and a pre-rendered shadow instead of the live blur and two
    /// per-frame shadow passes, and no float. A capable phone draws exactly what it drew before.
    @ClPerfTier private var tier
    @State private var floatUp = false
    @State private var scrubAt: Int? = nil
    @State private var scrubbing = false
    private let scrubTick = UISelectionFeedbackGenerator()

    /// The slot whose button is nearest to `x` (pt from the pill's left edge) — Android `NavScrub.slotAt`.
    static func slotAt(_ x: CGFloat, count: Int) -> Int {
        let i = Int(((x - NavMetrics.padX - NavMetrics.border - NavMetrics.buttonW / 2) / NavMetrics.slot).rounded())
        return min(max(i, 0), count - 1)
    }

    private var scrub: some Gesture {
        DragGesture(minimumDistance: 10, coordinateSpace: .local)
            .onChanged { v in
                guard let onScrub else { return }
                if !scrubbing {
                    // Sideways only: a vertical wander is nobody's (the system's home gesture lives below the pill).
                    guard abs(v.translation.width) >= abs(v.translation.height) else { return }
                    scrubbing = true
                    scrubTick.prepare()
                }
                let i = NavPill.slotAt(v.location.x, count: navPages.count)
                if i != (scrubAt ?? selected) { scrubTick.selectionChanged(); onScrub(i) }
                scrubAt = i
            }
            .onEnded { _ in scrubbing = false; scrubAt = nil }
    }

    var body: some View {
        let shape = Capsule()
        ZStack(alignment: .topLeading) {
            BlobShape(a: membrane.a, b: membrane.b, wob: membrane.wob, landing: membrane.landing)
                .fill(Cl.Colors.lumeTint)
                .overlay(BlobShape(a: membrane.a, b: membrane.b, wob: membrane.wob, landing: membrane.landing).stroke(Cl.Colors.lume, lineWidth: 3)
                    .clipShape(BlobShape(a: membrane.a, b: membrane.b, wob: membrane.wob, landing: membrane.landing)))
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            HStack(spacing: NavMetrics.gap) {
                ForEach(Array(navPages.enumerated()), id: \.element.id) { i, page in
                    NavButton(page: page, lit: lit == i, selected: selected == i, badge: badges[page.id] ?? 0) { onPick(i) }
                }
            }
            .padding(.horizontal, NavMetrics.padX + NavMetrics.border)
            .padding(.vertical, NavMetrics.pad + NavMetrics.border)
        }
        .frame(width: NavMetrics.width, height: NavMetrics.height)
        .contentShape(Capsule())
        .simultaneousGesture(scrub)
        .background { PillGlass(solid: solid, light: ClTheme.palette.isLight, cheap: !tier.liveBlur) }
        .clipShape(shape)
        .overlay { if !PillGlass.systemGlass(solid: solid || !tier.liveBlur) { shape.strokeBorder(ClTheme.palette.isLight ? Cl.Colors.border.opacity(contrast == .increased ? 1 : 0.7) : Color.white.opacity(contrast == .increased ? 0.4 : 0.10), lineWidth: 1) } }
        .modifier(PillShadows(live: tier.liveShadows))
        // cl-float: 7 s, ±2.5 pt, ease-in-out; none under reduced motion.
        .offset(y: floatUp && !reduce ? -2.5 : 0)
        // Bounded (3 half-cycles ≈ 10 s, ends on its target) and only while Home is visible — see Ambient.swift. It used to loop
        // forever under every pushed page, re-blurring the backdrop behind the pill each frame. Decorative: rests on a low PerfTier.
        .clAmbientLoop($floatUp, .easeInOut(duration: 3.5).repeatCount(3, autoreverses: true), decorative: true)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Navigation")
    }
}

/// The pill's drop shadow and lume glow: SwiftUI shadows on `.full` (unchanged), the same two from one pre-rendered bitmap below it.
private struct PillShadows: ViewModifier {
    let live: Bool
    static func specs() -> [ClShadowSpec] { [ClShadowSpec(.black.opacity(0.35), radius: 12, y: 8), ClShadowSpec(Cl.Colors.lume.opacity(0.10), radius: 10)] }
    func body(content: Content) -> some View {
        if live {
            content
                .shadow(color: .black.opacity(0.35), radius: 12, y: 8)
                .shadow(color: Cl.Colors.lume.opacity(0.10), radius: 10)
        } else {
            content.prerenderedShadows(Self.specs(), corner: NavMetrics.height / 2, size: CGSize(width: NavMetrics.width, height: NavMetrics.height))
        }
    }
}

private struct NavButton: View {
    let page: NavPage
    let lit: Bool
    let selected: Bool
    let badge: Int
    let onTap: () -> Void
    @ClReduceMotion private var reduce
    @State private var pop: CGFloat = 1

    var body: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            onTap()
        } label: {
            ZStack {
                // Muted ↔ lume over 250 ms: a cross-fade of the two tints (Canvas colours don't interpolate).
                NavGlyph(page: page, color: Cl.Colors.muted).opacity(lit ? 0 : 1)
                NavGlyph(page: page, color: Cl.Colors.lume).opacity(lit ? 1 : 0)
            }
            .animation(reduce ? nil : .linear(duration: 0.25), value: lit)
            .scaleEffect(pop)
            .frame(width: NavMetrics.buttonW, height: NavMetrics.buttonH)
            .overlay(alignment: .topTrailing) { if badge > 0 { FlashBadge(count: badge).offset(x: -8, y: 4) } }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(badge > 0 ? "\(page.label), \(badge) unread" : page.label)
        .accessibilityAddTraits(selected ? [.isSelected, .isButton] : .isButton)
        .onChange(of: lit) { on in
            // cl-pop: 1 → 1.22 → 1 over 420 ms on the drift curve.
            guard on, !reduce else { return }
            withAnimation(.timingCurve(0.2, 0.7, 0.25, 1, duration: 0.168)) { pop = 1.22 }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.168) { withAnimation(.timingCurve(0.2, 0.7, 0.25, 1, duration: 0.252)) { pop = 1 } }
        }
    }
}

private struct FlashBadge: View {
    let count: Int
    @ClReduceMotion private var reduce
    @State private var scale: CGFloat = 1
    var body: some View {
        Text(count > 99 ? "99+" : "\(count)")
            .font(.custom("Nunito-ExtraBold", fixedSize: 9.5))
            .foregroundStyle(Cl.Colors.onFlash)
            .padding(.horizontal, 4)
            .frame(minWidth: 17, minHeight: 17)
            .background(Cl.Colors.flash, in: Capsule())
            .scaleEffect(scale)
            .onChange(of: count) { _ in
                guard !reduce else { return }
                scale = 0.72
                withAnimation(.interpolatingSpring(stiffness: 250, damping: 13)) { scale = 1 }
            }
    }
}

/// expo-blur's `tint="dark" intensity={70}`, exactly as it builds it: a `.dark` blur effect
/// driven 70 % of the way through a paused animator (SwiftUI materials add a light wash).
/// ios-swipe-hitch (owner 2026-11-25: "not glassy like Android's"): the pill's glass. iOS 26+: the system Liquid Glass (content scrolling
/// behind the pill is visibly blurred and refracted, the rim and highlight are the system's). Older iOS: `.ultraThinMaterial` in the same
/// capsule with the Android pill's rim (1 pt, white 10 % / theme border) and drop shadow. Reduce Transparency: the solid fill, as before.
/// Android twin (design/NavPill.kt): haze blur 14 dp + abyss tint at 10 %, 1 dp rim, CircleShape.
/// `cheap` (PerfTier below `.full`): no backdrop blur and no Liquid Glass. A solid fill tinted to what the glass shows over the
/// abyss (sampled from the `.full` pill over Home), with the Android-style rim drawn by NavPill, so it reads the same at a glance.
struct PillGlass: View {
    let solid: Bool
    let light: Bool
    var cheap = false
    /// Sampled: iOS 27 sim, dark theme, the `.full` Liquid Glass pill over Home reads #272C3E on the #0B0F1E abyss = abyss + white 12 %.
    /// Before iOS 26 (`.ultraThinMaterial` dark + abyss 10 %, which every A11 / A12 phone runs) the glass is darker: 4.5 % (estimate,
    /// no pre-26 simulator runtime on the Mac to sample; check on the owner's old phone).
    static var cheapDarkWash: Double { if #available(iOS 26, *) { return 0.12 } else { return 0.045 } }
    static let cheapLightWash = 0.30
    static func systemGlass(solid: Bool) -> Bool {
        if solid { return false }
        if #available(iOS 26, *) { return true }
        return false
    }
    var body: some View {
        if solid { Cl.Colors.deep }
        else if cheap {
            ZStack { Cl.Colors.abyss; Color.white.opacity(light ? Self.cheapLightWash : Self.cheapDarkWash) }
        }
        else if #available(iOS 26, *) {
            // The wash is the pill's own tint (Android: abyss at 10 %); the glass stays the system's.
            Color.clear.glassEffect(.regular.tint(Cl.Colors.abyss.opacity(0.10)), in: Capsule())
        } else {
            ZStack {
                Rectangle().fill(.ultraThinMaterial).environment(\.colorScheme, light ? .light : .dark)
                Cl.Colors.abyss.opacity(light ? 0.35 : 0.10)
            }
        }
    }
}
