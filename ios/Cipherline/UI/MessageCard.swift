import SwiftUI

/// Desktop `MessageCard` (packages/shared card-style.ts → messageCard/MessageCard.tsx), the twin of Android's
/// `ui/MessageCard.kt`: the box a styled message's BODY sits in, drawn ONLY from the core's resolved card (`CardFfi`:
/// validated, clamped and readability-checked, concrete colours). The same view draws the posted row's card and the
/// composer's live preview, so they cannot drift. Shadows paint inside a frame that reserves their reach and clips there.
/// Animations play a few cycles and rest; none with Reduce Motion or below `PerfTier.full` (old phone, Low Power Mode, hot), where
/// blurred card shadows are also drawn as a few stepped fills instead of a per-frame blur filter.

/// What the body text inside a card reads (desktop: the card element's colour / alignment, and the `data-card-fg` rules).
struct CardInk: Equatable {
    var color: Color?
    var align: TextAlignment
    var headingAlign: TextAlignment?
    var letterSpacing: CGFloat
    var glowColor: Color?
    var glowBlur: CGFloat
}

private struct CardInkKey: EnvironmentKey { static let defaultValue: CardInk? = nil }
extension EnvironmentValues {
    /// Set by `MessageCardView` for the text inside it; nil everywhere else (plain rows look exactly as before).
    var cardInk: CardInk? { get { self[CardInkKey.self] } set { self[CardInkKey.self] = newValue } }
}

func argbColor(_ v: UInt32) -> Color {
    Color(.sRGB, red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255, blue: Double(v & 0xff) / 255, opacity: Double((v >> 24) & 0xff) / 255)
}

private func textAlign(_ s: String?) -> TextAlignment? { s == "center" ? .center : s == "right" ? .trailing : s == "left" ? .leading : nil }

func cardInk(_ c: CardFfi) -> CardInk {
    CardInk(color: c.textColor.map(argbColor), align: textAlign(c.align) ?? .leading, headingAlign: textAlign(c.headingAlign),
            letterSpacing: CGFloat(c.letterSpacing), glowColor: c.glowColor.map(argbColor), glowBlur: CGFloat(c.glowBlur))
}

extension View {
    /// A card's text glow / spacing on body text (desktop text-shadow / letter-spacing on the card element).
    @ViewBuilder func cardTextEffects(_ ink: CardInk?) -> some View {
        if let ink {
            self.tracking(ink.letterSpacing).multilineTextAlignment(ink.align)
                .shadow(color: ink.glowColor ?? .clear, radius: ink.glowColor == nil ? 0 : ink.glowBlur / 2)
        } else { self }
    }
}

private let animCycles: Double = 2

struct MessageCardView<Content: View>: View {
    let card: CardFfi?
    var composer = false
    @ViewBuilder let content: () -> Content
    @ClReduceMotion private var reduce
    @ClPerfTier private var tier
    @State private var start = Date()
    /// ios-120-all: the card's animation has played its cycles; the art clock stops.
    @State private var ended = false

    var body: some View {
        if let card { styled(card) } else { content() }
    }

    private func styled(_ c: CardFfi) -> some View {
        let anim = (reduce || !tier.decorativeLoops) ? nil : c.animation
        let cheap = !tier.liveBlur
        let bw = c.borderWidths.count == 4 ? c.borderWidths.map { CGFloat($0) } : [0, 0, 0, 0]
        let reach = c.reach.count == 4 ? c.reach.map { CGFloat($0) } : [0, 0, 0, 0]
        // The frame borrows the row's gutters (12 left, 8 right) and the full reach above / below (desktop .cl-msg-card-frame).
        let fl = min(reach[3], 12), fr = min(reach[1], 8), ft = reach[0], fb = reach[2]
        let total = Double(c.animSeconds) * animCycles
        // ios-120-all: the animated card's art runs at the display rate (was 30 fps), and ONLY the two canvases are on the clock: the
        // TimelineView used to wrap the whole message (text, embeds, reactions), re-running all of it on every tick, and it kept ticking
        // after the animation's last cycle (`paused` only looked at "has an animation"). `ended` now pauses it after `total`.
        let running = anim != nil && !ended
        return content()
            .environment(\.cardInk, cardInk(c))
            .padding(EdgeInsets(top: bw[0] + CGFloat(c.padV), leading: bw[3] + CGFloat(c.padH) + CGFloat(c.stripeWidth), bottom: bw[2] + CGFloat(c.padV), trailing: bw[1] + CGFloat(c.padH)))
            .clipShape(CardShape(radii: radii(c), insets: bw))
            .background(CardClock(start: start, total: total, seconds: Double(c.animSeconds), running: running) { phase in
                TiledCanvas { ctx, size in
                    let card = CGRect(x: fl, y: ft, width: size.width - fl - fr, height: size.height - ft - fb)
                    drawBack(ctx, c, card, phase: phase, anim: anim, cheap: cheap)
                }
            }.padding(EdgeInsets(top: -ft, leading: -fl, bottom: -fb, trailing: -fr)))
            .overlay(CardClock(start: start, total: total, seconds: Double(c.animSeconds), running: running) { phase in
                TiledCanvas { ctx, size in drawFront(ctx, c, CGRect(origin: .zero, size: size), phase: phase, anim: anim) }
            })
            .padding(EdgeInsets(top: ft, leading: 0, bottom: fb, trailing: 0))
            .task(id: start) {
                ended = false
                guard total > 0 else { ended = true; return }
                try? await Task.sleep(nanoseconds: UInt64(total * 1_000_000_000))
                if !Task.isCancelled { ended = true }
            }
            .onAppear { start = Date() }
            // A tier change mid-row (Low Power Mode off again) does not start the cycles late; the row stays at rest.
            .onChange(of: tier) { _ in ended = true }
    }
}

/// ios-120-all: the animated card's clock, around one canvas only. `phase` = cycles played (0 when still or done), every display frame
/// while `running` (30 fps in Low Power Mode / on a low-RAM phone, ClFrameRate.ambientInterval).
private struct CardClock<V: View>: View {
    let start: Date, total: Double, seconds: Double, running: Bool
    @ViewBuilder let draw: (Double) -> V
    var body: some View {
        TimelineView(.animation(minimumInterval: ClFrameRate.ambientInterval(legacy: 1.0 / 30), paused: !running)) { tl in
            let elapsed = tl.date.timeIntervalSince(start)
            draw(!running || elapsed >= total || seconds <= 0 ? 0 : elapsed / seconds)
        }
    }
}

/// A `Canvas` that stays one Canvas up to `CanvasTiling.maxTile` points tall (pixel-identical to a bare Canvas) and becomes a
/// vertical stack of tile Canvases beyond that. Every tile runs the same `draw` against the FULL size, translated by its
/// offset, so paths, gradients, radii and the stripe are continuous across seams; each tile only keeps its own band.
/// It takes the size it is offered (like Canvas) so it never changes the row's layout.
private struct TiledCanvas: View {
    let draw: (GraphicsContext, CGSize) -> Void
    var body: some View {
        GeometryReader { g in
            let tiles = CanvasTiling.tiles(height: g.size.height)
            if tiles.count <= 1 {
                Canvas { ctx, size in draw(ctx, size) }
            } else {
                let full = g.size
                VStack(spacing: 0) {
                    ForEach(Array(tiles.enumerated()), id: \.offset) { _, t in
                        Canvas { ctx, _ in
                            var c = ctx
                            c.translateBy(x: 0, y: -t.offset)
                            draw(c, full)
                        }
                        .frame(width: full.width, height: t.height)
                    }
                }
            }
        }
    }
}

private func radii(_ c: CardFfi) -> [CGFloat] { c.radius.count == 4 ? c.radius.map { CGFloat($0) } : [10, 10, 10, 10] }

/// A rounded rect with per-corner radii (tl, tr, br, bl), inset per side (top, right, bottom, left); radii shrink by the
/// larger adjacent inset.
struct CardShape: Shape {
    var radii: [CGFloat]
    var insets: [CGFloat] = [0, 0, 0, 0]
    func path(in rect: CGRect) -> Path { cardPath(rect, radii, insets) }
}

func cardPath(_ rect: CGRect, _ r: [CGFloat], _ ins: [CGFloat]) -> Path {
    let (t, rr, b, l) = (ins[0], ins[1], ins[2], ins[3])
    let x0 = rect.minX + l, y0 = rect.minY + t, x1 = rect.maxX - rr, y1 = rect.maxY - b
    guard x1 > x0, y1 > y0 else { return Path() }
    let maxR = min(x1 - x0, y1 - y0) / 2
    let tl = min(max(0, r[0] - max(l, t)), maxR), tr = min(max(0, r[1] - max(rr, t)), maxR)
    let br = min(max(0, r[2] - max(rr, b)), maxR), bl = min(max(0, r[3] - max(l, b)), maxR)
    var p = Path()
    p.move(to: CGPoint(x: x0 + tl, y: y0))
    p.addLine(to: CGPoint(x: x1 - tr, y: y0))
    p.addArc(center: CGPoint(x: x1 - tr, y: y0 + tr), radius: tr, startAngle: .degrees(-90), endAngle: .degrees(0), clockwise: false)
    p.addLine(to: CGPoint(x: x1, y: y1 - br))
    p.addArc(center: CGPoint(x: x1 - br, y: y1 - br), radius: br, startAngle: .degrees(0), endAngle: .degrees(90), clockwise: false)
    p.addLine(to: CGPoint(x: x0 + bl, y: y1))
    p.addArc(center: CGPoint(x: x0 + bl, y: y1 - bl), radius: bl, startAngle: .degrees(90), endAngle: .degrees(180), clockwise: false)
    p.addLine(to: CGPoint(x: x0, y: y0 + tl))
    p.addArc(center: CGPoint(x: x0 + tl, y: y0 + tl), radius: tl, startAngle: .degrees(180), endAngle: .degrees(270), clockwise: false)
    p.closeSubpath()
    return p
}

/// `outer` with `inner` as a hole, for an even-odd fill / clip (iOS 16 has no Path.subtracting).
private func ring(_ outer: Path, _ inner: Path) -> Path { var p = outer; p.addPath(inner); return p }

/// The CSS gradient line for `angle` across `box`.
private func cssLine(_ box: CGRect, _ angle: Float) -> (CGPoint, CGPoint) {
    let a = CGFloat(angle) * .pi / 180
    let dx = sin(a), dy = -cos(a)
    let len = abs(box.width * sin(a)) + abs(box.height * cos(a))
    let c = CGPoint(x: box.midX, y: box.midY)
    return (CGPoint(x: c.x - dx * len / 2, y: c.y - dy * len / 2), CGPoint(x: c.x + dx * len / 2, y: c.y + dy * len / 2))
}

private func gradient(_ stops: [CardStopFfi], period: Float) -> Gradient {
    Gradient(stops: stops.map { Gradient.Stop(color: argbColor($0.color), location: CGFloat(min(1, max(0, $0.at / period)))) })
}

/// A CSS linear / radial (repeating) gradient over `box`, filled into `path`.
private func fillGradient(_ ctx: GraphicsContext, _ path: Path, kind: String, repeating: Bool, angle: Float, circle: Bool, stops: [CardStopFfi], box: CGRect, eo: Bool = false) {
    let last = max(1, stops.last?.at ?? 100)
    let period: Float = repeating ? last : 100
    let g = gradient(stops, period: period)
    let opts: GraphicsContext.GradientOptions = repeating ? .repeat : []
    if kind == "linear" {
        let (s, e) = cssLine(box, angle)
        let k = CGFloat(period / 100)
        ctx.fill(path, with: .linearGradient(g, startPoint: s, endPoint: CGPoint(x: s.x + (e.x - s.x) * k, y: s.y + (e.y - s.y) * k), options: opts), style: FillStyle(eoFill: eo))
    } else {
        // CSS farthest-corner: an ellipse keeps the box's aspect.
        let c = CGPoint(x: box.midX, y: box.midY)
        let rx = circle ? hypot(box.width, box.height) / 2 : box.width / 2 * sqrt(2)
        let ry = circle ? rx : box.height / 2 * sqrt(2)
        var cx = ctx
        cx.clip(to: path, style: FillStyle(eoFill: eo))
        cx.translateBy(x: c.x, y: c.y)
        cx.scaleBy(x: 1, y: rx > 0 ? ry / rx : 1)
        cx.translateBy(x: -c.x, y: -c.y)
        let big = CGRect(x: c.x - rx * 2, y: c.y - rx * 2, width: rx * 4, height: rx * 4)
        cx.fill(Path(big), with: .radialGradient(g, center: c, startRadius: 0, endRadius: max(1, rx) * CGFloat(period / 100), options: opts))
    }
}

/// `cheap`: a blurred shadow is 4 stepped fills spread across the blur (a soft edge from plain fills) instead of a blur filter.
private func drawBack(_ ctx: GraphicsContext, _ c: CardFfi, _ rect: CGRect, phase: Double, anim: String?, cheap: Bool) {
    let r = radii(c)
    let zero: [CGFloat] = [0, 0, 0, 0]
    let outer = cardPath(rect, r, zero)
    let bw = c.borderWidths.count == 4 ? c.borderWidths.map { CGFloat($0) } : zero
    // Outer shadows (never inset), not under the card itself (CSS box-shadow).
    if !c.shadows.isEmpty {
        let pulse = anim == "pulse" ? (1 - cos(phase * 2 * .pi)) / 2 : 0
        var sc = ctx
        sc.clip(to: ring(Path(rect.insetBy(dx: -40, dy: -40)), outer), style: FillStyle(eoFill: true))
        for s in c.shadows.reversed() {
            let blur = CGFloat(Double(s.blur) + Double(s.dimBlur - s.blur) * pulse)
            let sp = CGFloat(s.spread)
            let col = pulse > 0 ? mix(s.color, s.dimColor, pulse) : argbColor(s.color)
            let srect = rect.offsetBy(dx: CGFloat(s.x), dy: CGFloat(s.y)).insetBy(dx: -sp, dy: -sp)
            if blur > 0 && cheap {
                let steps = 4
                for j in 0..<steps {
                    let d = blur * (CGFloat(j) + 0.5) / CGFloat(steps) - blur / 2   // -b/2 .. +b/2 around the edge
                    let e = sp + d
                    sc.fill(cardPath(rect.offsetBy(dx: CGFloat(s.x), dy: CGFloat(s.y)).insetBy(dx: -e, dy: -e), r.map { $0 > 0 ? max(0, $0 + e) : 0 }, zero),
                            with: .color(col.opacity(1 / Double(steps))))
                }
                continue
            }
            var layer = sc
            if blur > 0 { layer.addFilter(.blur(radius: blur / 2)) }
            layer.fill(cardPath(srect, r.map { $0 > 0 ? $0 + sp : 0 }, zero), with: .color(col))
        }
    }
    let gradientBorder = c.borderKind == "gradient"
    let bgPath = gradientBorder ? cardPath(rect, r, bw) : outer
    if gradientBorder { ctx.fill(bgPath, with: .color(argbColor(c.rowBase))) }
    switch c.bgKind {
    case "solid": ctx.fill(bgPath, with: .color(argbColor(c.bgColor)))
    case "linear", "radial":
        var box = rect
        if anim == "drift" {
            // background-size 220 %, position 0 % -> 100 % (alternating) horizontally, 50 % vertically.
            let p = phase.truncatingRemainder(dividingBy: 2), x = CGFloat(p <= 1 ? p : 2 - p)
            box = CGRect(x: rect.minX - 1.2 * rect.width * x, y: rect.minY - 0.6 * rect.height, width: 2.2 * rect.width, height: 2.2 * rect.height)
        }
        fillGradient(ctx, bgPath, kind: c.bgKind, repeating: c.bgRepeating, angle: c.bgAngle, circle: c.bgCircle, stops: c.bgStops, box: box)
    default: break
    }
    if gradientBorder {
        fillGradient(ctx, ring(outer, cardPath(rect, r, bw)), kind: "linear", repeating: false, angle: c.borderAngle, circle: false, stops: c.borderStops, box: rect, eo: true)
    } else if c.borderKind == "sides" {
        drawSides(ctx, c, rect, r, bw)
    }
}

private func mix(_ a: UInt32, _ b: UInt32, _ t: Double) -> Color {
    func ch(_ v: UInt32, _ s: UInt32) -> Double { Double((v >> s) & 0xff) / 255 }
    func l(_ s: UInt32) -> Double { ch(a, s) + (ch(b, s) - ch(a, s)) * t }
    return Color(.sRGB, red: l(16), green: l(8), blue: l(0), opacity: l(24))
}

/// A coloured border side by side (CSS splits corners on the diagonal from the outer to the inner corner).
private func drawSides(_ ctx: GraphicsContext, _ c: CardFfi, _ rect: CGRect, _ r: [CGFloat], _ bw: [CGFloat]) {
    let cols = c.borderColors.count == 4 ? c.borderColors : [0, 0, 0, 0]
    let (t, rt, b, l) = (bw[0], bw[1], bw[2], bw[3])
    let x0 = rect.minX, y0 = rect.minY, x1 = rect.maxX, y1 = rect.maxY
    let regions: [[CGPoint]] = [
        [CGPoint(x: x0, y: y0), CGPoint(x: x1, y: y0), CGPoint(x: x1 - rt, y: y0 + t), CGPoint(x: x0 + l, y: y0 + t)],
        [CGPoint(x: x1, y: y0), CGPoint(x: x1, y: y1), CGPoint(x: x1 - rt, y: y1 - b), CGPoint(x: x1 - rt, y: y0 + t)],
        [CGPoint(x: x1, y: y1), CGPoint(x: x0, y: y1), CGPoint(x: x0 + l, y: y1 - b), CGPoint(x: x1 - rt, y: y1 - b)],
        [CGPoint(x: x0, y: y1), CGPoint(x: x0, y: y0), CGPoint(x: x0 + l, y: y0 + t), CGPoint(x: x0 + l, y: y1 - b)],
    ]
    let zero: [CGFloat] = [0, 0, 0, 0]
    for i in 0..<4 where bw[i] > 0 && (cols[i] >> 24) != 0 {
        var sc = ctx
        var region = Path(); region.addLines(regions[i]); region.closeSubpath()
        sc.clip(to: region)
        let col = argbColor(cols[i])
        switch c.borderStyle {
        case "dashed", "dotted":
            let w = bw[i]
            let mid = cardPath(rect, r, [w / 2, w / 2, w / 2, w / 2])
            let dash: [CGFloat] = c.borderStyle == "dashed" ? [w * 3, w * 3] : [0.01, w * 2]
            sc.stroke(mid, with: .color(col), style: StrokeStyle(lineWidth: w, lineCap: c.borderStyle == "dotted" ? .round : .butt, dash: dash))
        case "double" where bw.contains { $0 >= 3 }:
            sc.fill(ring(cardPath(rect, r, zero), cardPath(rect, r, bw.map { $0 / 3 })), with: .color(col), style: FillStyle(eoFill: true))
            sc.fill(ring(cardPath(rect, r, bw.map { $0 * 2 / 3 }), cardPath(rect, r, bw)), with: .color(col), style: FillStyle(eoFill: true))
        default:
            sc.fill(ring(cardPath(rect, r, zero), cardPath(rect, r, bw)), with: .color(col), style: FillStyle(eoFill: true))
        }
    }
}

/// Over the content: the stripe, the shimmer sweep, the app's own hairline edge.
private func drawFront(_ ctx: GraphicsContext, _ c: CardFfi, _ rect: CGRect, phase: Double, anim: String?) {
    let r = radii(c)
    let bw = c.borderWidths.count == 4 ? c.borderWidths.map { CGFloat($0) } : [0, 0, 0, 0]
    let inner = cardPath(rect, r, bw)
    if c.stripeWidth > 0 {
        var sc = ctx; sc.clip(to: inner)
        sc.fill(Path(CGRect(x: rect.minX + bw[3], y: rect.minY + bw[0], width: CGFloat(c.stripeWidth), height: rect.height - bw[0] - bw[2])), with: .color(argbColor(c.stripeColor)))
    }
    if anim == "shimmer", phase < animCycles {
        let p = phase.truncatingRemainder(dividingBy: 1)
        if p < 0.45 {
            var sc = ctx; sc.clip(to: inner)
            let x = rect.minX + CGFloat(-1 + 2 * (p / 0.45)) * rect.width
            let box = CGRect(x: x, y: rect.minY, width: rect.width, height: rect.height)
            let (s, e) = cssLine(box, 105)
            let g = Gradient(stops: [.init(color: .clear, location: 0.38), .init(color: Color.white.opacity(0.07), location: 0.5), .init(color: .clear, location: 0.62)])
            sc.fill(Path(box), with: .linearGradient(g, startPoint: s, endPoint: e))
        }
    }
    if c.edge {
        ctx.stroke(cardPath(rect, r, [0.5, 0.5, 0.5, 0.5]), with: .color(Color(.sRGB, red: 244 / 255, green: 247 / 255, blue: 1, opacity: 0.10)), lineWidth: 1)
    }
}

/// A styled card (rounded box with a stripe and two text lines): the composer's Styles key and the menu glyph.
struct CardStyleGlyph: View {
    var size: CGFloat = 18
    var color: Color = Cl.Colors.text
    var body: some View {
        Canvas { ctx, s in
            let k = s.width / 24
            var p = Path(roundedRect: CGRect(x: 3 * k, y: 5 * k, width: 18 * k, height: 14 * k), cornerRadius: 2 * k)
            p.move(to: CGPoint(x: 7 * k, y: 9 * k)); p.addLine(to: CGPoint(x: 7 * k, y: 15 * k))
            p.move(to: CGPoint(x: 10.5 * k, y: 10 * k)); p.addLine(to: CGPoint(x: 17 * k, y: 10 * k))
            p.move(to: CGPoint(x: 10.5 * k, y: 14 * k)); p.addLine(to: CGPoint(x: 15 * k, y: 14 * k))
            ctx.stroke(p, with: .color(color), style: StrokeStyle(lineWidth: 2 * k, lineCap: .round, lineJoin: .round))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// Desktop "Show plain" for single messages: remembered for this session only, never persisted.
final class ShownPlain: ObservableObject {
    static let shared = ShownPlain()
    @Published private(set) var ids: Set<String> = []
    func set(_ id: String, _ plain: Bool) { if plain { ids.insert(id) } else { ids.remove(id) } }
}
