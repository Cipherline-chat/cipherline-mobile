import SwiftUI

// Drawing kit for the full-screen easter-egg moments (desktop `components/moments/views/*` + `styles/moment-*.css`).
// iOS twin of Android ui/MomentKit.kt — WRITTEN BLIND (never compiled). Scenes draw in DESIGN units (= desktop CSS px)
// around an anchor at the centre of the stage; the host scales the canvas. Time `t` is ms since the moment began.

let MC_LUME = hexC("#25E0C8"), MC_FLASH = hexC("#FF6B5E"), MC_GLOW = hexC("#FFC94D"), MC_PINK = hexC("#FF8FB1"), MC_BLUE = hexC("#5E8EE0")
let MC_TEXT = hexC("#F4F7FF"), MC_ABYSS = hexC("#0B0F1E"), MC_DEEP = hexC("#131A30"), MC_BORDER = hexC("#2A3558"), MC_MUTED = hexC("#9AA6C8")

/// What a scene needs besides the pen: the clock and the stage size in design units.
struct MStage {
    var t: Double, W: Double, H: Double, exitAt: Double, exitDur: Double
    var vw: Double { W / 100 }
    var vh: Double { H / 100 }
    var top: Double { -H * 0.47 }
    var bot: Double { H * 0.53 }
    func p(_ a: Double, _ b: Double, _ e: (Double) -> Double = eInOut) -> Double { e(seg(t, a, b)) }
    func alive() -> Double { 1 - eInOut(seg(t, exitAt, exitAt + exitDur)) }
    func exitDrop() -> Double { 12 * eInOut(seg(t, exitAt, exitAt + exitDur)) }
}

func seg(_ t: Double, _ a: Double, _ b: Double) -> Double { min(1, max(0, (t - a) / (b - a))) }
func lerp(_ a: Double, _ b: Double, _ f: Double) -> Double { a + (b - a) * f }
func clamp01(_ x: Double) -> Double { min(1, max(0, x)) }
func eInOut(_ x: Double) -> Double { Mo.cubic(0.45, 0, 0.55, 1, x) }
func eOut(_ x: Double) -> Double { Mo.cubic(0.2, 0.8, 0.3, 1, x) }
func eBack(_ x: Double) -> Double { Mo.cubic(0.2, 0.8, 0.3, 1.25, x) }
func eIn(_ x: Double) -> Double { Mo.cubic(0.42, 0, 1, 1, x) }
func frac(_ x: Double) -> Double { x - floor(x) }
func sinD(_ d: Double) -> Double { sin(d * .pi / 180) }
func cosD(_ d: Double) -> Double { cos(d * .pi / 180) }

/// A drawing pen: a graphics context plus a global alpha multiplier.
struct Pen {
    var ctx: GraphicsContext
    var a: Double = 1
    func fade(_ k: Double, _ body: (Pen) -> Void) { var p = self; p.a = a * min(1, max(0, k)); body(p) }
    func at(_ x: Double, _ y: Double, rot: Double = 0, sx: Double = 1, sy: Double? = nil, _ body: (Pen) -> Void) {
        var p = self
        p.ctx.translateBy(x: x, y: y)
        if rot != 0 { p.ctx.rotate(by: .degrees(rot)) }
        let ssy = sy ?? sx
        if sx != 1 || ssy != 1 { p.ctx.scaleBy(x: sx, y: ssy) }
        body(p)
    }
    private func col(_ c: Color) -> GraphicsContext.Shading { .color(c.opacity(a)) }
    func circ(_ x: Double, _ y: Double, _ r: Double, _ c: Color) { if r > 0 { ctx.fill(Path(ellipseIn: CGRect(x: x - r, y: y - r, width: 2 * r, height: 2 * r)), with: col(c)) } }
    func ring(_ x: Double, _ y: Double, _ r: Double, _ c: Color, _ sw: Double) { if r > 0 { ctx.stroke(Path(ellipseIn: CGRect(x: x - r, y: y - r, width: 2 * r, height: 2 * r)), with: col(c), lineWidth: sw) } }
    func ov(_ x: Double, _ y: Double, _ w: Double, _ h: Double, _ c: Color) { ctx.fill(Path(ellipseIn: CGRect(x: x, y: y, width: w, height: h)), with: col(c)) }
    func rr(_ x: Double, _ y: Double, _ w: Double, _ h: Double, _ r: Double, _ c: Color) { ctx.fill(Path(roundedRect: CGRect(x: x, y: y, width: w, height: h), cornerRadius: r), with: col(c)) }
    func rrs(_ x: Double, _ y: Double, _ w: Double, _ h: Double, _ r: Double, _ c: Color, _ sw: Double) { ctx.stroke(Path(roundedRect: CGRect(x: x, y: y, width: w, height: h), cornerRadius: r), with: col(c), lineWidth: sw) }
    func ln(_ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double, _ c: Color, _ sw: Double, round: Bool = true) {
        var p = Path(); p.move(to: CGPoint(x: x1, y: y1)); p.addLine(to: CGPoint(x: x2, y: y2))
        ctx.stroke(p, with: col(c), style: StrokeStyle(lineWidth: sw, lineCap: round ? .round : .butt))
    }
    func fillD(_ d: String, _ c: Color) { ctx.fill(svgPath(d), with: col(c)) }
    func strokeD(_ d: String, _ c: Color, _ sw: Double, round: Bool = true) {
        ctx.stroke(svgPath(d), with: col(c), style: StrokeStyle(lineWidth: sw, lineCap: round ? .round : .butt, lineJoin: round ? .round : .miter))
    }
    func dashD(_ d: String, _ c: Color, _ sw: Double, _ on: Double, _ off: Double) {
        ctx.stroke(svgPath(d), with: col(c), style: StrokeStyle(lineWidth: sw, lineCap: .butt, dash: [on, off]))
    }
    func star4(_ x: Double, _ y: Double, _ r: Double, _ c: Color) {
        at(x, y) { $0.fillD("M0 \(-r) L\(r * 0.2) \(-r * 0.2) L\(r) 0 L\(r * 0.2) \(r * 0.2) L0 \(r) L\(-r * 0.2) \(r * 0.2) L\(-r) 0 L\(-r * 0.2) \(-r * 0.2) Z", c) }
    }
    /// Text centred (align 0), left (1) or right (2) on a point; shrinks to fit `maxW`.
    func txt(_ s: String, _ x: Double, _ y: Double, _ size: Double, _ c: Color = MC_TEXT, weight: Int = 600, align: Int = 0, maxW: Double = .infinity) {
        func resolved(_ sz: Double) -> GraphicsContext.ResolvedText { ctx.resolve(Text(s).font(.custom(weight >= 600 ? "Fredoka-SemiBold" : "Fredoka-Medium", fixedSize: sz)).foregroundColor(c.opacity(a))) }
        var sz = size
        var r = resolved(sz)
        let w0 = r.measure(in: CGSize(width: 10_000, height: 10_000)).width
        if w0 > maxW { sz = size * maxW / w0; r = resolved(sz) }
        let anchor: UnitPoint = align == 1 ? .leading : align == 2 ? .trailing : .center
        ctx.draw(r, at: CGPoint(x: x, y: y), anchor: anchor)
    }
    /// The read pill: arrives at `inAt` (rises 10 px + fades in over 500 ms), centred at (0, y). `parts` = (text, bold-accent).
    func pill(_ m: MStage, _ parts: [(String, Bool)], _ y: Double, _ inAt: Double, size: Double = 22, accent: Color = MC_GLOW) {
        let k = eOut(seg(m.t, inAt, inAt + 500)); if k <= 0 { return }
        var sz = size
        func text(_ s: Double) -> Text { parts.reduce(Text("")) { acc, part in acc + Text(part.0).font(.custom(part.1 ? "Fredoka-SemiBold" : "Fredoka-Medium", fixedSize: s)).foregroundColor((part.1 ? accent : MC_TEXT).opacity(a)) } }
        var r = ctx.resolve(text(sz))
        var w = r.measure(in: CGSize(width: 10_000, height: 10_000)).width
        let padX = size * 1.1, padY = size * 0.45
        if w + 2 * padX > m.W - 28 { sz = size * (m.W - 28 - 2 * padX) / w; r = ctx.resolve(text(sz)); w = r.measure(in: CGSize(width: 10_000, height: 10_000)).width }
        let h = sz * 1.25 + 2 * padY
        fade(k) { p in
            p.at(0, y + 10 * (1 - k)) { q in
                q.rr(-(w + 2 * padX) / 2, -h / 2, w + 2 * padX, h, h / 2, MC_DEEP)
                q.rrs(-(w + 2 * padX) / 2, -h / 2, w + 2 * padX, h, h / 2, MC_BORDER, 1.2)
                q.ctx.draw(r, at: .zero, anchor: .center)
            }
        }
    }
    func punch(_ m: MStage, _ s: String, _ x: Double, _ y: Double, _ inAt: Double, _ size: Double, _ c: Color = MC_TEXT, maxW: Double = .infinity) {
        let k = eOut(seg(m.t, inAt, inAt + 500)); if k <= 0 { return }
        fade(k) { $0.txt(s, x, y + 10 * (1 - k), size, c, weight: 600, align: 0, maxW: maxW) }
    }
    /// The notice beat's default cue: a soft Lume ripple where the action is about to happen.
    func notice(_ m: MStage, _ x: Double, _ y: Double, dur: Double = 750) {
        let k = seg(m.t, 0, dur); if k <= 0 || k >= 1 { return }
        let s = lerp(0.3, 1.7, k)
        let al = k < 0.3 ? k / 0.3 * 0.85 : 0.85 * (1 - (k - 0.3) / 0.7)
        fade(al) { $0.ring(x, y, 32 * s, MC_LUME, 2) }
    }
    /// Keys (desktop `Keys.tsx`, simplified to the same silhouette: four limbs, dome, W-brows). face: happy|awake|closed|wide|blank.
    func keys(_ m: MStage, _ cx: Double, _ cy: Double, _ size: Double, face: String = "awake", sway: Bool = true, party: Bool = false, waveArm: Double = 0, rot: Double = 0, color: Color = MC_LUME) {
        let s = size / 110
        at(cx, cy, rot: rot) { p in
            p.at(0, 0, sx: s) { q in
                q.at(-55, -46) { k in
                    let legX = [29.0, 46.3, 63.6, 80.9]
                    for (i, x) in legX.enumerated() {
                        let ph = Double(i) * 1.3
                        let a = sway ? sin(m.t / 1000 * 2 * .pi / 3.1 + ph) * 5 : 0
                        var extra = 0.0
                        if i == 3 && waveArm > 0 { extra = -70 * waveArm + sin(m.t / 140) * 14 * waveArm } else if i == 0 && waveArm > 0 { extra = 8 * waveArm }
                        k.at(x, 54, rot: a + extra) { l in l.ln(0, 0, 0, 20, color, 13) }
                    }
                    k.fillD("M21 48 A34 34 0 0 1 89 48 L89 53 L21 53 Z", color)
                    if face != "blank" {
                        func brow(_ x: Double, _ y: Double, _ amp: Double) -> String { "M\(x) \(y) l3.75 \(-amp) l3.75 \(amp) l3.75 \(-amp) l3.75 \(amp)" }
                        let (l, r): (String, String)
                        switch face {
                        case "happy": (l, r) = (brow(33.5, 37, 6), brow(61.5, 37, 6))
                        case "closed": (l, r) = ("M33.5 39 q7.5 4 15 0", "M61.5 39 q7.5 4 15 0")
                        case "wide": (l, r) = (brow(33.5, 39, 8), brow(61.5, 39, 8))
                        default: (l, r) = (brow(33.5, 40, 5), brow(61.5, 40, 5))
                        }
                        k.strokeD(l, MC_ABYSS, 3.5); k.strokeD(r, MC_ABYSS, 3.5)
                    }
                    if party {
                        k.at(55, 16, rot: -9) { h in
                            h.at(-55, -16) { z in
                                z.fillD("M43 17 L58 -15 L71 17 Z", MC_GLOW); z.fillD("M47.5 8 L65.4 8 L67 12 L46 12 Z", MC_FLASH)
                                z.fillD("M53 -4.5 L62.5 -4.5 L64.5 0 L51 0 Z", MC_FLASH); z.circ(58, -16, 4.6, .white)
                            }
                        }
                    }
                }
            }
        }
    }
}
