import SwiftUI

// Avatar decoration ART — a faithful port of desktop `components/cosmetics/decorations.tsx` + `halos.tsx` +
// `svgParts.tsx` (twin of Android ui/CosmeticDecorations.kt). Every item is the same SVG geometry (the path strings
// are built by the same code and parsed), the same palette (derived from ONE tint with `shade`), the same gradients
// and masks, in desktop's 100-unit avatar box (the avatar is 0...100; art overflows it). Motion is the CSS loops of
// `profile-cosmetics.css` (CosmeticMotion.swift) applied as transforms / opacity / dash offsets on the same groups.
// Nothing draws in the status-dot SAFE_ZONE: `drawDecorationLayer` clips it out of both layers (desktop masks it).
// iOS: written blind — it has not been built or run.

struct DecoCtx { let o: Opts; let tintHex: String?; let compact: Bool; let mo: Mo }

private let RAD = Double.pi / 180
private let ROUND = CGLineCap.round

// ── drawing helpers (100-unit space) ─────────────────────────────────────────────────────────────
struct Dash { let arr: [CGFloat]; let phase: CGFloat }

private func strokeStyleFor(_ w: Double, _ cap: CGLineCap, _ join: CGLineJoin, _ dash: Dash?) -> StrokeStyle {
    if let d = dash, !d.arr.isEmpty {
        let period = d.arr.reduce(0, +)
        var ph = d.phase
        if period > 0 { ph = ph.truncatingRemainder(dividingBy: period); if ph < 0 { ph += period } }
        return StrokeStyle(lineWidth: CGFloat(w), lineCap: cap, lineJoin: join, dash: d.arr, dashPhase: ph)
    }
    return StrokeStyle(lineWidth: CGFloat(w), lineCap: cap, lineJoin: join)
}

private extension GraphicsContext {
    /// A copy to transform / clip without touching the caller's state.
    func sub(_ body: (inout GraphicsContext) -> Void) { var c = self; body(&c) }
    func fillD(_ p: String, _ col: Color) { fill(svgPath(p), with: .color(col)) }
    func fillD(_ p: String, _ s: Shade, alpha: Double = 1) { var c = self; c.opacity = opacity * alpha; c.fill(svgPath(p), with: s) }
    func strokeD(_ p: String, _ col: Color, _ w: Double, cap: CGLineCap = .butt, join: CGLineJoin = .miter, dash: Dash? = nil) {
        stroke(svgPath(p), with: .color(col), style: strokeStyleFor(w, cap, join, dash))
    }
    func strokeD(_ p: String, _ s: Shade, _ w: Double, cap: CGLineCap = .butt, alpha: Double = 1) {
        var c = self; c.opacity = opacity * alpha; c.stroke(svgPath(p), with: s, style: strokeStyleFor(w, cap, .miter, nil))
    }
    func circle(_ cx: Double, _ cy: Double, _ r: Double, _ col: Color) { fill(Path(ellipseIn: circleBox(cx, cy, r)), with: .color(col)) }
    func circle(_ cx: Double, _ cy: Double, _ r: Double, _ s: Shade, alpha: Double = 1) {
        var c = self; c.opacity = opacity * alpha; c.fill(Path(ellipseIn: circleBox(cx, cy, r)), with: s)
    }
    func line(_ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double, _ col: Color, _ w: Double, cap: CGLineCap = .butt) {
        var p = Path(); p.move(to: CGPoint(x: x1, y: y1)); p.addLine(to: CGPoint(x: x2, y: y2))
        stroke(p, with: .color(col), style: StrokeStyle(lineWidth: CGFloat(w), lineCap: cap))
    }
    /// SVG `<g transform-box: fill-box>` rotation / skew about a point: M = T(o) R SkX S T(-o).
    func about(_ ox: Double, _ oy: Double, _ rotDeg: Double, skewX: Double = 0, sx: Double = 1, sy: Double = 1, _ body: (inout GraphicsContext) -> Void) {
        var c = self
        if !(rotDeg == 0 && skewX == 0 && sx == 1 && sy == 1) {
            let cs = cos(rotDeg * RAD), sn = sin(rotDeg * RAD), k = tan(skewX * RAD)
            let a = cs * sx, b = sn * sx, cc = (cs * k - sn) * sy, dd = (sn * k + cs) * sy
            c.concatenate(CGAffineTransform(a: a, b: b, c: cc, d: dd, tx: ox - (a * ox + cc * oy), ty: oy - (b * ox + dd * oy)))
        }
        body(&c)
    }
    func scaleAbout(_ sx: Double, _ sy: Double, _ ox: Double, _ oy: Double, _ body: (inout GraphicsContext) -> Void) {
        var c = self; c.translateBy(x: ox, y: oy); c.scaleBy(x: sx, y: sy); c.translateBy(x: -ox, y: -oy); body(&c)
    }
    func rotateAbout(_ deg: Double, _ ox: Double, _ oy: Double, _ body: (inout GraphicsContext) -> Void) {
        var c = self; c.translateBy(x: ox, y: oy); c.rotate(by: .degrees(deg)); c.translateBy(x: -ox, y: -oy); body(&c)
    }
    /// SVG `<mask>`: `content` is kept only where `mask` draws (alpha = the mask's alpha).
    func masked(_ mask: (inout GraphicsContext) -> Void, _ content: (inout GraphicsContext) -> Void) {
        var c = self
        c.clipToLayer { m in mask(&m) }
        content(&c)
    }
}

private func ovalPath(_ cx: Double, _ cy: Double, _ rx: Double, _ ry: Double) -> String {
    "M\(f1(cx + rx)) \(f1(cy)) A\(f1(rx)) \(f1(ry)) 0 1 1 \(f1(cx - rx)) \(f1(cy)) A\(f1(rx)) \(f1(ry)) 0 1 1 \(f1(cx + rx)) \(f1(cy)) Z"
}
private func lenOf(_ p: String) -> Double { memo("len|\(p)") { pathLength(svgPath(p)) } }
/// A dash pattern on a path with SVG `pathLength` (intervals normalised to `pl`).
private func dashPL(_ p: String, _ pl: Double, _ arr: [Double], _ offset: Double) -> Dash {
    let k = lenOf(p) / pl
    return Dash(arr: arr.map { CGFloat($0 * k) }, phase: CGFloat(offset * k))
}
private func dashU(_ arr: [Double], _ offset: Double) -> Dash { Dash(arr: arr.map { CGFloat($0) }, phase: CGFloat(offset)) }
private func hsl(_ hex: String) -> Hsl { hexToHsl(hex) }
private func white(_ a: Double) -> Color { Color.white.opacity(a) }
private func black(_ a: Double) -> Color { Color.black.opacity(a) }

// ── Rings ────────────────────────────────────────────────────────────────────────────────────────

private func artLumeRing(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#25E0C8"), gl = x.o.k("i"), style = x.o.int("p", 0)
    let ring = gappedRing(53.6, 3.6, 1.2)
    if style == 2 {
        g.circle(50, 50, 66, radUser(50, 50, 66, [(0.74, shade(t, 0, 0)), (0.82, shade(t, 6, 0.42 * gl)), (0.9, shade(t, -6, 0.12 * gl)), (1.0, shade(t, 0, 0))]), alpha: x.mo.breathe())
    }
    g.strokeD(ring.d, shade(t, 0, 0.2 * gl), 7, cap: ROUND)
    g.strokeD(ring.d, shade(t, 4), style == 1 ? 1.8 : 2.4, cap: ROUND)
    if style == 1 { g.strokeD(gappedRing(58.6, 1.2, 0.6).d, shade(t, 12, 0.7), 0.9, cap: ROUND) }
    g.strokeD(ring.d, shade(t, 30, 0.95, -25), 1.5, cap: ROUND, dash: dashPL(ring.d, 100, [5, 95], x.mo.glint()))
}

private let MORSE: [Character: String] = ["C": "-.-.", "I": "..", "P": ".--.", "H": "....", "E": ".", "R": ".-.", "L": ".-..", "N": "-."]
private func morse(_ word: String) -> [Double] {
    var out: [Double] = []
    for ch in word {
        guard let code = MORSE[ch] else { continue }
        let cs = Array(code)
        for (i, s) in cs.enumerated() { out.append(s == "-" ? 3.6 : 0.01); out.append(i == cs.count - 1 ? 7 : 3) }
    }
    out[out.count - 1] = 12
    return out
}
private func artDeepDash(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#5E8EE0"), p = x.o.int("p", 0)
    let pattern: [Double] = p == 1 ? [0.01, 4.8] : (p == 2 ? morse("CIPHERLINE") : [6.4, 4.4])
    let period = pattern.reduce(0, +)
    let ring = gappedRing(54.6, 1.6, 1.5)
    g.strokeD(ring.d, shade(t, -8, 0.32), 0.7)
    g.strokeD(ring.d, shade(t, 6), p == 1 ? 3.1 : 2.5, cap: ROUND, dash: dashU(pattern, x.mo.dashflow(period)))
}

private func artDiveBezel(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#25E0C8"), r = 58.2, w = 9.4, lumeDots = x.o.int("p", 0) == 1
    let band = gappedRing(r, w / 2, w / 2)
    g.strokeD(band.d, linBox(svgBounds(band.d), [(0.0, hexC("#26345E")), (0.5, hexC("#121A35")), (1.0, hexC("#0A1024"))]), w, cap: ROUND)
    if !lumeDots { g.strokeD(arcPath(r, 0, 90), shade(t, 0, 0.2), w) }
    g.strokeD(gappedRing(r + w / 2 - 0.5, 0.6, 0.6).d, shade(t, 18, 0.32), 0.7, cap: ROUND)
    g.strokeD(arcPath(r + w / 2 - 0.9, -62, 62), white(0.2), 0.8, cap: ROUND)
    g.strokeD(gappedRing(r - w / 2 + 0.3, 0.5, 0.5).d, black(0.35), 0.7)
    for i in 1..<60 {
        let deg = Double(i) * 6
        if inGap(deg, r, w / 2 + 2) { continue }
        let major = i % 5 == 0
        if lumeDots && major { let p = polar(r, deg); g.circle(p.0, p.1, 1.45, shade(t, 14)); continue }
        let a = polar(major ? 54.8 : 56.6, deg), b = polar(major ? 61.4 : 59.8, deg)
        let al = major ? 0.95 : 0.5
        let col = (!lumeDots && deg <= 90) ? shade(t, 10, al) : hexC("#DCE4F7").opacity(al)
        g.line(a.0, a.1, b.0, b.1, col, major ? 1.6 : 0.75, cap: ROUND)
    }
    let tri = "M45.2 -11.6 L54.8 -11.6 L50 -3.8 Z"
    g.fillD(tri, shade(t, 10)); g.strokeD(tri, shade(t, 10), 1.1, join: .round)
    g.circle(50, -8.8, 1.2, hexC("#0B1226"))
}

private func artAuroraRing(_ g: GraphicsContext, _ x: DecoCtx) {
    let base = hsl(pickAt(auroraRing, x.o["c"] as? Int).1)
    let c0 = shade(base, 4), c1 = shade(base, 0, 1, 0, 55), c2 = shade(base, 6, 1, 0, -70)
    let core = gappedRing(54, 3, 1.6), wide = gappedRing(54, 6.5, 3)
    let box = circleBox(50, 50, 62)
    let a = linBox(box, [(0.0, c0), (0.5, c1), (1.0, c2)], x2: 1, y2: 1)
    let b = linBox(box, [(0.0, c2), (0.5, c0), (1.0, c1)], x1: 1, x2: 0, y2: 1)
    let spin = x.mo.spin(), rev = x.mo.spin(true)
    let passes: [(Gapped, Double, Double)] = [(wide, 11, 0.28), (core, 3.4, 1.0)]
    for (m, mw, ma) in passes {
        g.masked({ mc in mc.strokeD(m.d, white(ma), mw, cap: ROUND) }) { c in
            c.about(50, 50, spin) { cc in cc.circle(50, 50, 62, a) }
            c.about(50, 50, rev) { cc in cc.circle(50, 50, 62, b, alpha: 0.65) }
        }
    }
}

private func artAbyssHalo(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#25E0C8"), gold = hsl("#FFC94D"), gl = x.o.k("i")
    g.circle(50, 50, 70, radUser(50, 50, 70, [(0.7, shade(t, 0, 0)), (0.77, shade(t, 8, 0.5 * gl)), (0.84, shade(gold, 0, 0.2 * gl)), (1.0, shade(gold, 0, 0))]), alpha: x.mo.breathe())
    g.strokeD(gappedRing(53, 1.3, 1.2).d, shade(t, 10), 2.2, cap: ROUND)
    g.strokeD(gappedRing(57.6, 0.5, 0.5).d, shade(gold, 4, 0.75), 0.9, cap: ROUND)
}

private func artPearlString(_ g: GraphicsContext, _ x: DecoCtx) {
    let col = hsl(pickAt(pearl, x.o["c"] as? Int).1)
    let r = 55.2, pr = 3.25, gp = gapHalf(r, pr + 0.6)
    let a0 = 135 + gp + 4, a1 = 495 - gp - 2
    let step = (2 * pr + 0.55) / r * 180 / Double.pi
    let n = Int((a1 - a0) / step) + 1
    g.strokeD(arcPath(r, a0, a1), hexC("#E9EEF8").opacity(0.35), 0.45)
    for i in 0..<max(0, n) {
        let p = polar(r, a0 + Double(i) * step), bx = circleBox(p.0, p.1, pr)
        g.circle(p.0 + 0.55, p.1 + 0.85, pr, black(0.38))
        g.circle(p.0, p.1, pr, radBox(bx, [(0.0, Color.white), (0.3, shade(col, 10)), (0.75, shade(col, -4)), (1.0, shade(col, -26))], 0.36, 0.3, 0.78))
        g.circle(p.0, p.1, pr, radBox(bx, [(0.0, hslCss(320, 70, 80, 0.28)), (0.6, hslCss(160, 60, 75, 0.12)), (1.0, hslCss(0, 0, 100, 0))], 0.7, 0.75, 0.6))
        g.circle(p.0 - 1.1, p.1 - 1.2, 0.75, white(0.9))
    }
    let c = polar(r, a0 - 3.4)
    g.sub { cx in
        cx.translateBy(x: c.0, y: c.1); cx.rotate(by: .degrees(a0 - 3.4 + 90))
        let rr = CGRect(x: -2.6, y: -2, width: 5.2, height: 4)
        let rp = Path(roundedRect: rr, cornerRadius: 1.2)
        cx.fill(rp, with: linBox(rr, [(0.0, hexC("#FFE39A")), (0.5, hexC("#E2A93A")), (1.0, hexC("#9C6A12"))]))
        cx.stroke(rp, with: .color(hexC("#7A5208")), style: StrokeStyle(lineWidth: 0.4))
        cx.fill(Path(ellipseIn: circleBox(0, 0, 0.8)), with: .color(hexC("#FFF3CC")))
    }
}

// ── Keys (svgParts.tsx) ─────────────────────────────────────────────────────────────────────────

private func artKeysHead(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#25E0C8"), mood = x.o.int("p", 0)
    g.sub { c in
        c.translateBy(x: 0.5, y: -42); c.scaleBy(x: 0.9, y: 0.9)
        let head = "M21 48 A34 34 0 0 1 89 48 L89 53 L21 53 Z"
        c.fillD(head, linBox(svgBounds(head), [(0.0, shade(t, 12)), (0.55, shade(t, 0)), (1.0, shade(t, -12))]))
        c.strokeD("M30 24 A26 26 0 0 1 52 15.5", white(0.35), 3, cap: ROUND)
        let eye = hexC("#0B0F1E")
        func happy(_ px: Double) -> String { "M\(f1(px)) 41 l5 -5 l5 5 l5 -5 l5 5" }
        func s(_ cx: GraphicsContext, _ p: String) { cx.strokeD(p, eye, 3.5, cap: ROUND, join: .round) }
        switch mood {
        case 1: s(c, "M29.5 38 q6.5 5 13 0"); s(c, "M66.5 38 q6.5 5 13 0")
        case 2:
            c.sub { cc in cc.translateBy(x: 0, y: -3); s(cc, happy(28.5)) }
            s(c, "M58 37.5 q8 -5 16 0")
        default:
            c.sub { cc in cc.translateBy(x: 0, y: -3); s(cc, happy(28.5)); s(cc, happy(56.5)) }
        }
    }
}
private func artKeysPaws(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#25E0C8")
    let paws: [(Double, Double)] = [(26.6, -26), (73.3, 26)]
    for (px, rot) in paws {
        g.rotateAbout(rot, px, 6) { c in
            c.line(px + 0.9, 5.4, px + 0.9, 12.6, black(0.3), 8.6, cap: ROUND)
            c.line(px, 3.0, px, 10.6, shade(t, 0), 8.6, cap: ROUND)
            c.line(px - 2, 3.4, px - 2, 8.0, white(0.3), 1.5, cap: ROUND)
            c.strokeD("M\(f1(px - 2.2)) 11.6 L\(f1(px - 2.2)) 13.2 M\(f1(px + 2.2)) 11.6 L\(f1(px + 2.2)) 13.2", shade(t, -30), 1.1, cap: ROUND)
        }
    }
}

// ── Plants ───────────────────────────────────────────────────────────────────────────────────────

/// A drawable in absolute 100-unit coordinates (geometry memoised; shading already resolved).
private struct Op { let path: Path; let shading: Shade; var stroke: StrokeStyle? = nil }
private func drawOps(_ g: GraphicsContext, _ ops: [Op]) {
    for o in ops { if let st = o.stroke { g.stroke(o.path, with: o.shading, style: st) } else { g.fill(o.path, with: o.shading) } }
}
private func unionOf(_ ops: [Op]) -> CGRect { ops.map { pathBounds($0.path) }.reduce(CGRect.null) { $0.union($1) } }
private func moved(_ p: String, _ tx: Double, _ ty: Double, _ rot: Double) -> Path {
    svgPath(p).applying(CGAffineTransform(translationX: tx, y: ty).rotated(by: rot * RAD))
}

private struct Frond { let ops: [Op]; let box: CGRect; let delay: Double }
private func frond(_ key: Character, _ c: [Pt], _ blades: Int, _ len0: Double, _ t: Hsl, side: String = "both", outSign: Int = 1) -> Frond {
    var ops: [Op] = []
    let p0 = c[0], p1 = c[1], p2 = c[2], p3 = c[3]
    ops.append(Op(path: svgPath("M\(pt(p0)) C \(pt(p1)), \(pt(p2)), \(pt(p3))"), shading: .color(shade(t, -18)), stroke: StrokeStyle(lineWidth: 2.4, lineCap: .round)))
    for i in 0..<blades {
        let tt = 0.14 + (Double(i) / Double(max(1, blades - 1))) * 0.82
        let q = bez(p0, p1, p2, p3, tt), qa = bez(p0, p1, p2, p3, min(1, tt + 0.02))
        let tan = atan2(qa.1 - q.1, qa.0 - q.0) * 180 / Double.pi
        let s = side == "out" ? Double(outSign) : (i % 2 == 1 ? 1.0 : -1.0)
        let rot = tan + s * 34, len = len0 * (1 - tt * 0.38), w = len * 0.25
        let blade = "M0 0 C \(f1(len * 0.12)) \(f1(-w * 0.9)), \(f1(len * 0.3)) \(f1(-w * 1.1)), \(f1(len * 0.45)) \(f1(-w * 0.86)) Q \(f1(len * 0.55)) \(f1(-w * 1.12)) \(f1(len * 0.66)) \(f1(-w * 0.72)) Q \(f1(len * 0.78)) \(f1(-w * 0.82)) \(f1(len * 0.86)) \(f1(-w * 0.36)) L \(f1(len)) \(f1(-w * 0.1)) C \(f1(len * 0.7)) \(f1(w * 0.9)), \(f1(len * 0.25)) \(f1(w * 0.95)), 0 0 Z"
        // The blade's fill runs along its own length (objectBoundingBox x2=1): map its local ends through the transform.
        let lb = svgBounds(blade)
        let m = CGAffineTransform(translationX: q.0, y: q.1).rotated(by: rot * RAD)
        let g0 = CGPoint(x: lb.minX, y: lb.midY).applying(m), g1 = CGPoint(x: lb.maxX, y: lb.midY).applying(m)
        ops.append(Op(path: moved(blade, q.0, q.1, rot), shading: .linearGradient(gradientOf([(0.0, shade(t, -18)), (0.55, shade(t, 0)), (1.0, shade(t, 14))]), startPoint: g0, endPoint: g1)))
        ops.append(Op(path: moved("M\(f1(len * 0.08)) 0 Q \(f1(len * 0.5)) \(f1(-w * 0.15)) \(f1(len * 0.86)) 0", q.0, q.1, rot), shading: .color(shade(t, -22, 0.55)), stroke: StrokeStyle(lineWidth: 0.35)))
        ops.append(Op(path: moved(ovalPath(-0.6, 0, 1.5, 1.15), q.0, q.1, rot), shading: .color(shade(t, 10))))
    }
    return Frond(ops: ops, box: unionOf(ops), delay: -Double((Int(key.asciiValue ?? 0)) % 7) * 0.9)
}
private func swayed(_ g: GraphicsContext, _ f: Frond, _ mo: Mo) {
    g.about(Double(f.box.midX), Double(f.box.maxY), mo.sway(f.delay)) { c in drawOps(c, f.ops) }
}

private func pts(_ v: Double...) -> [Pt] { stride(from: 0, to: v.count - 1, by: 2).map { (v[$0], v[$0 + 1]) } }
private func artKelpBack(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#3FD49A"), n = x.o.int("n", 2)
    let fronds: [Frond] = memo("kelp|\(t)|\(n)") { () -> [Frond] in
        var l: [Frond] = []
        if n >= 3 { l.append(frond("c", pts(-20, 114, -34, 84, -18, 58, -34, 24), 7, 20, t)) }
        l.append(frond("a", pts(-4, 118, -24, 80, -2, 42, -16, -6), 10, 26, t))
        if n >= 2 { l.append(frond("b", pts(12, 120, 0, 102, 16, 86, 2, 64), 5, 18, t)) }
        l.append(frond("r", pts(118, 100, 128, 80, 112, 60, 122, 28), n >= 3 ? 6 : 4, 19, t, side: "out", outSign: 1))
        return l
    }
    for f in fronds { swayed(g, f, x.mo) }
}
private func artKelpFront(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#3FD49A")
    let leaf = "M-6 76 C 0 70, 8 68.6, 18 70.4 Q 13 73.4 9 73.6 Q 4 76.4 -6 76 Z", rib = "M-4 75.4 Q 6 71.6 16 70.8"
    let b = svgBounds(leaf)
    g.about(Double(b.midX), Double(b.maxY), x.mo.sway(-2.4)) { c in
        c.fillD(leaf, linBox(b, [(0.0, shade(t, -14)), (1.0, shade(t, 12))], x2: 1, y2: 0))
        c.strokeD(rib, shade(t, -24, 0.5), 0.4)
    }
}

private func artSeagrass(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#7BD65A"), n = x.o.int("n", 2)
    let all: [([Pt], Double)] = [
        (pts(-10, 116, -22, 76, -18, 30, 12, -12), 4.6), (pts(-2, 118, -10, 80, -4, 36, 30, -20), 4.2),
        (pts(-18, 114, -30, 82, -34, 50, -24, 16), 4.0), (pts(8, 120, 4, 98, 10, 80, 30, 72), 3.4),
        (pts(-14, 116, -24, 94, -28, 72, -42, 54), 3.6), (pts(-6, 118, -16, 70, 6, 18, 48, -24), 3.8),
        (pts(14, 120, 14, 106, 24, 94, 40, 92), 3.0),
    ]
    let blades = all.prefix(n == 1 ? 3 : (n == 2 ? 5 : 7))
    for (i, item) in blades.enumerated() {
        let c = item.0, w = item.1
        let p0 = c[0], p1 = c[1], p2 = c[2], p3 = c[3]
        let rib = ribbon(p0, p1, p2, p3, w, 0.5)
        let mid = "M\(pt(bez(p0, p1, p2, p3, 0.15))) C \(pt(bez(p0, p1, p2, p3, 0.45))), \(pt(bez(p0, p1, p2, p3, 0.7))), \(pt(bez(p0, p1, p2, p3, 0.92)))"
        let b = svgBounds(rib).union(svgBounds(mid))
        let (rot, skew) = x.mo.swayLong(-Double(i) * 1.15)
        g.about(Double(b.midX), Double(b.maxY), rot, skewX: skew) { cc in
            cc.fillD(rib, linBox(svgBounds(rib), [(0.0, shade(t, -26)), (0.5, shade(t, -6)), (1.0, shade(t, 14))], y1: 1, y2: 0))
            cc.strokeD(mid, shade(t, 26, 0.45), 0.45, cap: ROUND)
        }
    }
}

let SEA_FAN_REACH = 66.0
private struct Fan { let mesh: String; let byDepth: [String]; let polyps: String; let sector: String; let root: Pt; let r: Double }
private func seaFanGeometry(_ n: Int) -> Fan {
    memo("fan|\(n)") { () -> Fan in
        let depthMax = 5 + n
        let rand = rng(1907)
        var byDepth = [String](repeating: "", count: depthMax + 1)
        var tips: [Pt] = []
        var levels = [[Pt]](repeating: [], count: depthMax + 1)
        let r = SEA_FAN_REACH - 3.5, root = polar(52, 218), axis = -112.0, sector = 74.0
        func grow(_ x: Double, _ y: Double, _ ang: Double, _ len: Double, _ depth: Int) {
            var ad = max(axis - sector, min(axis + sector, ang))
            let side = ad >= axis ? 1.0 : -1.0
            func over(_ dg: Double) -> Bool { hypot(x + cos(dg * RAD) * len - 50, y + sin(dg * RAD) * len - 50) > r }
            var k2 = 0
            while k2 < 10 && over(ad) { ad += side * 8; k2 += 1 }
            let a = ad * RAD, dx = cos(a), dy = sin(a), px = x - 50, py = y - 50
            let bq = px * dx + py * dy, cq = px * px + py * py - r * r
            let sMax = -bq + max(0, bq * bq - cq).squareRoot()
            let clipped = len >= sMax
            let l = clipped ? max(0, sMax - 0.6) : len
            if l < 1 { tips.append((x, y)); return }
            let ex = x + dx * l, ey = y + dy * l
            let bend = (rand() - 0.5) * l * 0.3
            let mx = (x + ex) / 2 - dy * bend, my = (y + ey) / 2 + dx * bend
            byDepth[depth] += "M\(f1(x)) \(f1(y)) Q \(f1(mx)) \(f1(my)) \(f1(ex)) \(f1(ey)) "
            levels[depth].append((ex, ey))
            if clipped || depth >= depthMax { tips.append((ex, ey)); return }
            let spread = 13 + rand() * 9
            let kids = depth < 2 ? 2 : (rand() < 0.84 ? 2 : 1)
            for i in 0..<kids {
                let na = ad + (kids == 1 ? (rand() - 0.5) * 14 : (i != 0 ? spread : -spread)) + (rand() - 0.5) * 8
                grow(ex, ey, na, len * (0.85 + rand() * 0.07), depth + 1)
            }
        }
        grow(root.0, root.1, axis + 8, 11, 0)
        var mesh = ""
        if depthMax >= 2 {
            for dd in 2...depthMax {
                let lv = levels[dd].sorted { atan2($0.1 - root.1, $0.0 - root.0) < atan2($1.1 - root.1, $1.0 - root.0) }
                if lv.count > 1 {
                    for i in 1..<lv.count { let a = lv[i - 1], b = lv[i]; if hypot(a.0 - b.0, a.1 - b.1) < 8 { mesh += "M\(f1(a.0)) \(f1(a.1)) L\(f1(b.0)) \(f1(b.1)) " } }
                }
            }
        }
        let polyps = tips.map { "M\(f1($0.0 - 0.85)) \(f1($0.1)) a0.85 0.85 0 1 0 1.7 0 a0.85 0.85 0 1 0 -1.7 0" }.joined(separator: " ")
        let a0 = 170.0, a1 = 420.0
        let sectorPath = "M\(pt(polar(r + 4, a0))) A\(f1(r + 4)) \(f1(r + 4)) 0 1 1 \(pt(polar(r + 4, a1))) L\(pt(polar(30, a1))) A30 30 0 1 0 \(pt(polar(30, a0))) Z"
        return Fan(mesh: mesh, byDepth: byDepth, polyps: polyps, sector: sectorPath, root: root, r: r)
    }
}
private func artSeaFan(_ g: GraphicsContext, _ x: DecoCtx) {
    let col = hsl(pickAt(seaFan, x.o["c"] as? Int).1)
    let f = seaFanGeometry(x.o.int("n", 2))
    // Luminance mask (black -> white) as alpha: #000 = 0, #555 = .33, #fff = 1.
    g.masked({ m in m.fillD(f.sector, radUser(50, 50, f.r + 4, [(0.46, white(0)), (0.68, white(Double(0x55) / 255)), (0.78, Color.white)])) }) { c in
        c.about(f.root.0, f.root.1, x.mo.swayFan()) { cc in
            if !f.mesh.trimmingCharacters(in: .whitespaces).isEmpty { cc.strokeD(f.mesh, shade(col, -6, 0.55), 0.42, cap: ROUND) }
            for (dd, p) in f.byDepth.enumerated() where !p.trimmingCharacters(in: .whitespaces).isEmpty {
                cc.strokeD(p, shade(col, -22 + Double(dd) * 5, 1, -30 + Double(dd) * 5), max(0.5, 2.8 - Double(dd) * 0.36), cap: ROUND)
            }
            cc.fillD(f.polyps, shade(col, 26))
        }
    }
}

// ── Creatures ────────────────────────────────────────────────────────────────────────────────────

private let MANTA: String = {
    let start: Pt = (0, -25)
    let right: [[Pt]] = [
        pts(3, -25, 5, -25.4, 6.4, -25.8), pts(6, -30, 7.4, -34.6, 9.6, -33.2), pts(11.2, -31.6, 11, -27.4, 11.6, -24.6),
        pts(28, -24.4, 52, -16.6, 71, 4), pts(56, 4.4, 36, 11.6, 21, 27), pts(15, 33, 8, 34.6, 0, 34),
    ]
    func mx(_ p: Pt) -> String { "\(f1(-p.0)) \(f1(p.1))" }
    var sb = "M\(pt(start))"
    for c in right { sb += " C \(pt(c[0])), \(pt(c[1])), \(pt(c[2]))" }
    for i in stride(from: right.count - 1, through: 0, by: -1) {
        let s = i == 0 ? start : right[i - 1][2]
        sb += " C \(mx(right[i][1])), \(mx(right[i][0])), \(mx(s))"
    }
    return sb + " Z"
}()
private func artManta(_ g: GraphicsContext, _ x: DecoCtx) {
    let blackM = x.o.int("p", 0) == 1, rim = itemTint(x.o, x.tintHex, "#8EC5FF")
    let (ty, rot, sx) = x.mo.glide()
    g.sub { c in
        c.translateBy(x: 16, y: -9); c.rotate(by: .degrees(-27)); c.scaleBy(x: 0.84, y: 0.84)
        c.translateBy(x: 0, y: ty); c.rotate(by: .degrees(rot)); c.scaleBy(x: sx, y: 1)
        c.strokeD("M0 33 C 1 46, -1 58, -5 70", hexC("#141D42"), 1.8, cap: ROUND)
        c.sub { cc in cc.translateBy(x: 2, y: 4); cc.fillD(MANTA, black(0.32)) }
        let md: Stops = blackM ? [(0.0, hexC("#232C52")), (0.5, hexC("#121935")), (1.0, hexC("#070A18"))] : [(0.0, hexC("#33477E")), (0.45, hexC("#1B2754")), (1.0, hexC("#0B1230"))]
        c.fillD(MANTA, linBox(svgBounds(MANTA), md))
        c.fillD(MANTA, radUser(0, -8, 40, [(0.0, hslCss(220, 60, 80, 0.16)), (1.0, hslCss(220, 60, 80, 0))]))
        if !blackM {
            let w = hexC("#E8EFFF").opacity(0.7)
            c.fillD("M6 -15 C 15 -17, 27 -13, 36 -5 C 26 -7.6, 15 -6, 8 -2.4 C 9 -7, 8 -11, 6 -15 Z", w)
            c.fillD("M-6 -15 C -15 -17, -27 -13, -36 -5 C -26 -7.6, -15 -6, -8 -2.4 C -9 -7, -8 -11, -6 -15 Z", w)
        }
        c.strokeD("M0 -20 C 1 -4, 1 14, 0 28", white(0.1), 3, cap: ROUND)
        c.strokeD("M11.6 -24.6 C 28 -24.4, 52 -16.6, 71 4 M-11.6 -24.6 C -28 -24.4, -52 -16.6, -71 4", shade(rim, 12, 0.9), 1.3, cap: ROUND)
        c.strokeD("M9.6 -33.2 C 11.2 -31.6, 11 -27.4, 11.6 -24.6 M-9.6 -33.2 C -11.2 -31.6, -11 -27.4, -11.6 -24.6", shade(rim, 18, 0.7), 0.9, cap: ROUND)
        c.strokeD("M-6.4 -25.8 C -3 -24, 3 -24, 6.4 -25.8", (blackM ? hexC("#E8EFFF") : hexC("#070A18")).opacity(blackM ? 0.75 : 0.7), 1.0, cap: ROUND)
    }
}

// ── Seasonal ─────────────────────────────────────────────────────────────────────────────────────

private func artJackOLantern(_ g: GraphicsContext, _ x: DecoCtx) {
    let gl = x.o.k("i"), face = x.o.int("p", 0), cx = 12.0, cy = 86.0
    let faces: [Int: String] = [
        0: "M\(cx - 7) \(cy - 3) l3 -4 l3 4 Z M\(cx + 1) \(cy - 3) l3 -4 l3 4 Z M\(cx - 1) \(cy) l1 -2 l1 2 Z M\(cx - 8) \(cy + 2.4) q8 7.4 16 0 l-2.4 1.2 l-1.4 -1.6 l-1.8 1.8 l-1.6 -1.8 l-1.6 1.8 l-1.8 -1.8 l-1.4 1.6 Z",
        1: "M\(cx - 7.4) \(cy - 5.6) l5.4 2.4 l-4.4 2.6 Z M\(cx + 7.4) \(cy - 5.6) l-5.4 2.4 l4.4 2.6 Z M\(cx - 8) \(cy + 3.6) l2 -2.6 l2 2 l2 -2.6 l2 2.6 l2 -2.6 l2 2 l2 -2.6 l2 2.6 l-1.6 2.6 l-2 -2 l-2 2.2 l-2 -2.2 l-2 2.2 l-2 -2.2 l-2 2 Z",
        2: "M\(cx - 6.4) \(cy - 3.6) a2.3 2.6 0 1 0 4.6 0 a2.3 2.6 0 1 0 -4.6 0 Z M\(cx + 1.8) \(cy - 3.6) a2.3 2.6 0 1 0 4.6 0 a2.3 2.6 0 1 0 -4.6 0 Z M\(cx - 6.6) \(cy + 1.4) q6.6 6.4 13.2 0 q-6.6 3.4 -13.2 0 Z",
    ]
    let fp = faces[face] ?? faces[0]!
    let fl = x.mo.flicker()
    g.scaleAbout(1.38, 1.38, cx, cy) { c in
        // Candle glow: an objectBoundingBox radial on a 20x17 ellipse (squashed circle).
        c.scaleAbout(1, 17.0 / 20.0, cx + 9, cy - 7) { cc in
            cc.circle(cx + 9, cy - 7, 20, radBox(circleBox(cx + 9, cy - 7, 20), [(0.0, hslCss(32, 100, 60, 0.34 * gl)), (1.0, hslCss(32, 100, 60, 0))]), alpha: fl)
        }
        c.fillD(ovalPath(cx + 1, cy + 10.5, 12.5, 2.4), black(0.35))
        let pk = radUser(cx - 3, cy - 6, 17, [(0.0, hexC("#FFB25E")), (0.5, hexC("#F57A1F")), (1.0, hexC("#A93B0C"))])
        for e in [ovalPath(cx - 6.2, cy, 7.2, 10), ovalPath(cx + 6.2, cy, 7.2, 10), ovalPath(cx, cy - 0.4, 7.8, 10.4)] { c.fillD(e, pk); c.strokeD(e, hexC("#7A2A06"), 0.6) }
        let stem = "M\(cx - 2.2) \(cy - 13) C \(cx - 3) \(cy - 13), \(cx - 0.2) \(cy - 17.4), \(cx + 2.4) \(cy - 17) L \(cx + 2.2) \(cy - 15) C \(cx + 1) \(cy - 14.6), \(cx + 1) \(cy - 13), \(cx + 1.4) \(cy - 10.4) Z"
        c.fillD(stem, hexC("#4E6B2A")); c.strokeD(stem, hexC("#2C3F14"), 0.5)
        c.strokeD("M\(cx + 2) \(cy - 15) q 5 -3 7 1 q -3 -1 -5 1.4", hexC("#6E8F3A"), 0.8, cap: ROUND)
        c.fillD(fp, hexC("#3A1204"))
        c.fillD(fp, radUser(cx, cy, 9, [(0.0, hexC("#FFF6C8")), (0.45, hexC("#FFC94D")), (1.0, hexC("#FF7A1A"))]), alpha: fl)
        c.strokeD("M\(cx - 11) \(cy - 5) C \(cx - 10) \(cy - 9), \(cx - 7) \(cy - 10), \(cx - 5) \(cy - 10)", white(0.3), 0.9, cap: ROUND)
    }
}

private func flake(_ x: Double, _ y: Double, _ r: Double, _ rot: Double) -> String {
    var sb = ""
    for i in 0..<6 {
        let a = (rot + Double(i) * 60) * RAD, ex = x + cos(a) * r, ey = y + sin(a) * r
        sb += "M\(f1(x)) \(f1(y)) L\(f1(ex)) \(f1(ey)) "
        for s in [0.45, 0.72] {
            let px = x + cos(a) * r * s, py = y + sin(a) * r * s, bl = r * (s < 0.5 ? 0.36 : 0.24)
            for side in [-1.0, 1.0] { let b = a + side * Double.pi / 3; sb += "M\(f1(px)) \(f1(py)) L\(f1(px + cos(b) * bl)) \(f1(py + sin(b) * bl)) " }
        }
    }
    return sb
}
private func artFrostCrown(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#BFE6FF"), n = 7 + x.o.int("n", 2) * 4
    let icicles: String = memo("ice|\(n)") { () -> String in
        let rand = rng(1225); var sb = ""
        for i in 0..<n {
            let deg = -74 + (148.0 * Double(i)) / Double(n - 1) + (rand() - 0.5) * 5
            let l = 2.6 + rand() * (i % 3 == 1 ? 7 : 4), w = 0.9 + rand() * 0.7
            let bx = polar(52.6, deg).0, lp = polar(52.6, deg - w * 1.1), rp = polar(52.6, deg + w * 1.1), tp = polar(52.6 - l, deg + (rand() - 0.5) * 2)
            sb += "M\(f1(lp.0)) \(f1(lp.1)) Q \(f1((lp.0 + tp.0) / 2 + (bx - tp.0) * 0.1)) \(f1((lp.1 + tp.1) / 2)) \(f1(tp.0)) \(f1(tp.1)) Q \(f1((rp.0 + tp.0) / 2)) \(f1((rp.1 + tp.1) / 2)) \(f1(rp.0)) \(f1(rp.1)) Z "
        }
        return sb
    }
    let arc = arcPath(53, -80, 80)
    g.strokeD(arc, shade(t, 10, 0.3), 4.2, cap: ROUND)
    g.strokeD(arc, shade(t, 30, 0.95), 1.1, cap: ROUND, dash: dashU([5, 0.8, 2, 1.2, 7, 0.6], 0))
    g.fillD(icicles, radUser(50, 50, 54, [(0.82, shade(t, 0, 0.15)), (0.94, shade(t, 22, 0.85)), (1.0, Color.white)]))
    let stars: [(Double, Double, Double, Double)] = [(-50, 62.5, 7.4, 8), (6, 63.5, 5.4, 20), (46, 61.5, 6.2, 0)]
    for (i, s) in stars.enumerated() {
        let (deg, r, size, rot) = s
        let p = polar(r, deg)
        // `.pc-twinkle` with no transform-box: scales about the SVG origin (0,0), exactly as desktop does.
        let (op, sc) = x.mo.twinkle(-Double(i) * 1.2)
        g.sub { c in
            c.scaleBy(x: sc, y: sc)
            c.circle(p.0, p.1, size * 1.5, radBox(circleBox(p.0, p.1, size * 1.5), [(0.0, shade(t, 30, 0.85)), (0.4, shade(t, 10, 0.3)), (1.0, shade(t, 0, 0))]), alpha: op)
        }
        let fk = flake(p.0, p.1, size, rot)
        g.strokeD(fk, shade(t, 4, 0.5), 1.5, cap: ROUND); g.strokeD(fk, shade(t, 32), 0.6, cap: ROUND)
    }
}

// ── Halos (halos.tsx) ────────────────────────────────────────────────────────────────────────────

private struct Orbit { let cx: Double, cy: Double, tilt: Double, rx: Double, ry: Double }
/// One half of a tilted orbit frame (far = behind the avatar), clipped; `body` draws in the frame's own coordinates.
private func orbitHalf(_ g: GraphicsContext, _ f: Orbit, _ far: Bool, _ body: (GraphicsContext) -> Void) {
    var c = g
    c.translateBy(x: f.cx, y: f.cy); c.rotate(by: .degrees(f.tilt))
    let top = far ? -f.ry - 40 : 0.0
    c.clip(to: Path(CGRect(x: -f.rx - 20, y: top, width: 2 * f.rx + 40, height: f.ry + 40)))
    body(c)
}
/// Bodies riding the orbit, upright and round: position on the ellipse at phase + the shared spin.
private func riders(_ g: GraphicsContext, _ f: Orbit, _ phases: [Double], _ spin: Double, _ body: (GraphicsContext, Int) -> Void) {
    for (i, ph) in phases.enumerated() {
        let a = (ph + spin) * RAD
        var c = g; c.translateBy(x: f.rx * cos(a), y: f.ry * sin(a))
        body(c, i)
    }
}
private func ellipseStroke(_ g: GraphicsContext, _ rx: Double, _ ry: Double, _ c: Color, _ w: Double, cy: Double = 0, dash: Dash? = nil) {
    g.stroke(Path(ellipseIn: CGRect(x: -rx, y: cy - ry, width: 2 * rx, height: 2 * ry)), with: .color(c), style: strokeStyleFor(w, dash != nil ? .round : .butt, .miter, dash))
}
private func ellipseStrokeS(_ g: GraphicsContext, _ rx: Double, _ ry: Double, _ s: Shade, _ w: Double) {
    g.stroke(Path(ellipseIn: CGRect(x: -rx, y: -ry, width: 2 * rx, height: 2 * ry)), with: s, style: StrokeStyle(lineWidth: CGFloat(w)))
}

private let ORRERY = Orbit(cx: 50, cy: 50, tilt: -22, rx: 66, ry: 17)
private let MOONS: [(Double, Double)] = [(205, 4.4), (52, 2.9), (318, 1.9)]
private func artOrrery(_ g: GraphicsContext, _ x: DecoCtx, _ far: Bool) {
    let t = itemTint(x.o, x.tintHex, "#9FB8FF"), n = x.o.int("p", 1) + 1, f = ORRERY, cp = x.compact
    let dim = far ? (cp ? 0.7 : 0.55) : 1.0
    orbitHalf(g, f, far) { c in
        if cp { ellipseStroke(c, f.rx, f.ry, shade(t, 16, 0.85 * dim, -10), 2.2) }
        else {
            ellipseStroke(c, f.rx, f.ry, shade(t, 6, 0.42 * dim), 0.7)
            ellipseStroke(c, f.rx + 2.4, f.ry + 0.62, shade(t, 0, 0.16 * dim), 0.45)
            let ov = ovalPath(0, 0, f.rx, f.ry)
            c.strokeD(ov, shade(t, 24, 0.85 * dim, -20), 1.05, cap: ROUND, dash: dashPL(ov, 100, [0.01, 1.99, 0.01, 3.49, 0.01, 2.49], x.mo.dashflow(10)))
        }
        riders(c, f, MOONS.prefix(n).map { $0.0 }, x.mo.orbit()) { rc, i in
            let r = MOONS[i].1 * (cp ? 1.8 : 1.0)
            let gr = r * (cp ? 2.2 : 2.6)
            rc.circle(0, 0, gr, radBox(circleBox(0, 0, gr), [(0.0, shade(t, 20, (cp ? 0.8 : 0.5) * dim)), (1.0, shade(t, 0, 0))]))
            rc.circle(0, 0, r, radBox(circleBox(0, 0, r), [(0.0, shade(t, 34, 1, -30)), (0.45, shade(t, 8)), (0.85, shade(t, -26)), (1.0, shade(t, -40))], 0.34, 0.3, 0.8))
            let glintA = far ? (cp ? 0.45 : 0.25) : (cp ? 0.85 : 0.55)
            rc.strokeD("M\(f1(-r * 0.15)) \(f1(-r)) A \(f1(r)) \(f1(r)) 0 0 1 \(f1(r * 0.98)) \(f1(r * 0.2))", white(glintA), cp ? 1.1 : 0.45, cap: ROUND)
        }
    }
}

private struct Corona { let groups: [String]; let limb: String }
private func artEclipseBack(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#FFE3A6"), gl = x.o.k("i"), cp = x.compact
    let geo: Corona = memo("eclipse|\(cp)") { () -> Corona in
        let rand = rng(1999 + 8 * 11)
        let helmets: [(Double, Double)] = [(28, 15), (196, 13), (292, 10)]
        var groups = ["", "", ""]
        let count = cp ? 40 : 96, pad = cp ? 2.4 : 1.6
        for i in 0..<count {
            let deg = (Double(i) / Double(count)) * 360 + (rand() - 0.5) * (cp ? 5.0 : 3.2)
            var l = 3 + rand() * rand() * 9
            for (hd, hl) in helmets {
                let dd = abs(mod(mod(deg - hd, 360) + 540, 360) - 180)
                l += hl * (cp ? 1.25 : 1.0) * exp(-(dd * dd) / (2 * 11 * 11)) * (0.75 + rand() * 0.25)
            }
            let r1 = 50.5 + l, bend = (rand() - 0.5) * 3.5
            if inGap(deg, 50.5, pad) || inGap(deg, r1, pad) || inGap(deg + bend, r1, pad) { continue }
            let p0 = polar(50.5, deg), pm = polar(50.5 + l * 0.55, deg + bend * 0.5), p1 = polar(r1, deg + bend)
            groups[i % 3] += "M\(f1(p0.0)) \(f1(p0.1)) Q \(f1(pm.0)) \(f1(pm.1)) \(f1(p1.0)) \(f1(p1.1)) "
        }
        return Corona(groups: groups, limb: gappedRing(51.2, cp ? 2.0 : 1.2, 1.2).d)
    }
    let glow: Stops = cp ? [(0.66, shade(t, 14, 0.8 * gl)), (0.74, shade(t, 6, 0.38 * gl)), (0.86, shade(t, 0, 0.1 * gl)), (1.0, shade(t, 0, 0))]
        : [(0.66, shade(t, 10, 0.55 * gl)), (0.72, shade(t, 4, 0.24 * gl)), (0.82, shade(t, 0, 0.07 * gl)), (1.0, shade(t, 0, 0))]
    let fade: Stops = cp ? [(0.68, shade(t, 30, 1, -20)), (0.82, shade(t, 18, 0.8)), (0.94, shade(t, 8, 0.32)), (1.0, shade(t, 0, 0.05))]
        : [(0.68, shade(t, 30, 0.95, -20)), (0.78, shade(t, 16, 0.5)), (0.9, shade(t, 6, 0.12)), (1.0, shade(t, 0, 0))]
    g.circle(50, 50, 74, radUser(50, 50, 74, glow), alpha: x.mo.breathe())
    let st = radUser(50, 50, 74, fade)
    for (i, p) in geo.groups.enumerated() {
        let fi = Double(i)
        let so = min(1.0, (cp ? 0.8 + fi * 0.1 : 0.45 + fi * 0.12) * gl)
        g.strokeD(p, st, cp ? 1.5 + fi * 0.35 : 0.32 + fi * 0.1, cap: ROUND, alpha: so * x.mo.corona(-fi * 1.9, 5.4 + fi * 0.9))
    }
    g.strokeD(geo.limb, shade(t, 10, (cp ? 0.6 : 0.4) * gl), cp ? 4.0 : 3.2, cap: ROUND)
    g.strokeD(geo.limb, shade(t, 34, 0.95, -30), cp ? 1.8 : 0.9, cap: ROUND)
}
private func artEclipseFront(_ g: GraphicsContext, _ x: DecoCtx) {
    if x.o.int("p", 0) != 1 { return }
    let t = itemTint(x.o, x.tintHex, "#FFE3A6"), pp = polar(51.4, 312)
    let px = pp.0, py = pp.1
    g.circle(px, py, 11, radBox(circleBox(px, py, 11), [(0.0, hslCss(48, 100, 98)), (0.18, shade(t, 30, 0.9, -20)), (0.5, shade(t, 10, 0.25)), (1.0, shade(t, 0, 0))]), alpha: x.mo.breathe())
    let (op, sc) = x.mo.twinkle()
    g.about(px, py, 0, sx: sc, sy: sc) { c in c.strokeD("M\(f1(px - 12)) \(f1(py)) L\(f1(px + 12)) \(f1(py)) M\(f1(px)) \(f1(py - 9)) L\(f1(px)) \(f1(py + 9))", hexC("#FFFBEF").opacity(0.85 * op), 0.55, cap: ROUND) }
    g.circle(px, py, 1.5, hexC("#FFFDF6"))
    for (deg, r) in [(300.0, 0.7), (323.0, 0.55), (292.0, 0.45)] { let b = polar(51.2, deg); g.circle(b.0, b.1, r, hexC("#FFF6DC").opacity(0.9)) }
}

private struct Crystal { let facets: [(String, String?)]; let lit: [(Double, Double)]; let edges: String; let outs: [String]; let outer: String; let inner: String; let fringe: [String]; let count: Int }
private func artCrystalRing(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#C9D8FF"), gl = x.o.k("i"), prism = x.o.int("p", 0) == 1
    let r0 = 53.6, r1 = 60.0, n = 40, step = 360.0 / Double(n)
    let geo: Crystal = memo("crystal") { () -> Crystal in
        let gh = gapHalf((r0 + r1) / 2, (r1 - r0) / 2 + 0.8), end = 495 - gh - 0.5
        let rand = rng(4111)
        func p(_ r: Double, _ dg: Double) -> String { pt(polar(r, dg)) }
        let first = 135 + gh + 0.5, count = Int(((end - first) / step).rounded(.down)), last = first + Double(count) * step
        var facets: [(String, String?)] = [], lits: [(Double, Double)] = [], edges = "", fringe: [String] = []
        for i in 0..<count {
            let a0 = first + Double(i) * step, a1 = a0 + step, am = a0 + step / 2
            let lit = min(1.0, (0.5 + 0.5 * cos(((am - 315) * Double.pi) / 180)) * 0.6 + pow(rand(), 1.6) * 0.6)
            let lit2 = min(1.0, lit * 0.45 + rand() * 0.4)
            facets.append(("M\(p(r1, a0)) L\(p(r1, a1)) L\(p(r0, am)) Z", i < count - 1 ? "M\(p(r0, am)) L\(p(r1, a1)) L\(p(r0, am + step)) Z" : nil))
            lits.append((lit, lit2))
            edges += "M\(p(r0, am)) L\(p(r1, a0)) M\(p(r0, am)) L\(p(r1, a1)) "
            fringe.append(arcPath(r1 + 0.9, a0 + 0.4, a1 - 0.4))
        }
        return Crystal(facets: facets, lit: lits, edges: edges, outs: facets.map { $0.0 }, outer: arcPath(r1, first, last), inner: arcPath(r0, first + step / 2, last - step / 2), fringe: fringe, count: count)
    }
    for (i, f) in geo.facets.enumerated() {
        let (lit, lit2) = geo.lit[i]
        g.fillD(f.0, shade(t, -16 + 46 * lit, 0.32 + 0.6 * lit, -22 - 14 * lit))
        if let inn = f.1 { g.fillD(inn, shade(t, -18 + 38 * lit2, 0.24 + 0.4 * lit2, -30)) }
    }
    g.strokeD(geo.edges, shade(t, 40, 0.42, -50), 0.22)
    let sweepA = min(1.0, 0.6 * gl)
    for (i, out) in geo.outs.enumerated() {
        let a = x.mo.facet(-(Double(i) / Double(geo.count)) * 7.2)
        if a > 0 { g.fillD(out, shade(t, 40, 0.95 * a * sweepA, -50)) }
    }
    g.strokeD(geo.outer, shade(t, 40, 0.85, -50), 0.4)
    g.strokeD(geo.inner, shade(t, 30, 0.4, -40), 0.3)
    if prism {
        for (i, f) in geo.fringe.enumerated() {
            let hue = mod((Double(i) * 360.0) / Double(geo.count) * 1.4 + 200, 360)
            g.strokeD(f, hslCss(hue, 95, 70, 0.6 * min(1.2, gl)), 0.8)
        }
    }
    let sparkles: [(Double, Double, Double)] = [(312, r1 - 0.3, 6.5), (30, r1 - 0.4, 4.4), (238, r1 - 0.4, 3.6)]
    for (i, s) in sparkles.enumerated() {
        let (deg, r, sz) = s
        let pp = polar(r, deg), px = pp.0, py = pp.1
        let (op, sc) = x.mo.twinkle(-Double(i) * 1.3)
        g.about(px, py, 0, sx: sc, sy: sc) { c in
            c.circle(px, py, sz * 0.55, radBox(circleBox(px, py, sz * 0.55), [(0.0, hslCss(0, 0, 100, 0.95)), (0.25, shade(t, 30, 0.45)), (1.0, shade(t, 0, 0))]), alpha: op)
            c.strokeD("M\(f1(px - sz)) \(f1(py)) L\(f1(px + sz)) \(f1(py)) M\(f1(px)) \(f1(py - sz * 0.8)) L\(f1(px)) \(f1(py + sz * 0.8))", white(0.9 * op), 0.45, cap: ROUND)
        }
    }
}

private struct Sky { let stars: [[Double]]; let chains: [String] }
private func artStarChart(_ g: GraphicsContext, _ x: DecoCtx) {
    let t = itemTint(x.o, x.tintHex, "#CFE0FF")
    let counts = [0, 16, 24, 34], ni = x.o.int("n", 2)
    let count = (ni >= 0 && ni < counts.count) ? counts[ni] : 24
    let sky: Sky = memo("sky|\(count)") { () -> Sky in
        let rand = rng(1987)
        var stars: [[Double]] = []   // x, y, deg, m
        var tries = 0
        while stars.count < count && tries < 600 {
            tries += 1
            let deg = rand() * 360, r = 53.5 + rand() * 12.5
            if inGap(deg, r, 3.2) { continue }
            if r > 62 && (deg < 0 || deg > 360) { continue }
            let s = polar(r, deg)
            if stars.contains(where: { hypot($0[0] - s.0, $0[1] - s.1) < 4.2 }) { continue }
            stars.append([s.0, s.1, deg, pow(rand(), 2.6)])
        }
        let byAngle = stars.sorted { $0[2] < $1[2] }
        var chains: [String] = []
        var cur: [[Double]] = []
        func chain() -> String { cur.enumerated().map { "\($0.offset > 0 ? "L" : "M")\(f1($0.element[0])) \(f1($0.element[1]))" }.joined(separator: " ") }
        for s in byAngle {
            if let prev = cur.last, s[2] - prev[2] > 24 || hypot(s[0] - prev[0], s[1] - prev[1]) > 14 || cur.count >= 5 {
                if cur.count >= 3 { chains.append(chain()) }
                cur = []
            }
            cur.append(s)
        }
        if cur.count >= 3 { chains.append(chain()) }
        return Sky(stars: stars, chains: chains)
    }
    let linked = x.o.int("p", 0) == 0
    g.strokeD(gappedRing(59.5, 0.6, 0.3).d, shade(t, 6, 0.3), 0.35, dash: dashU([0.5, 1.8], 0))
    if linked {
        for (i, c) in sky.chains.prefix(4).enumerated() {
            g.stroke(svgPath(c), with: .color(shade(t, 18, 0.55, -10)), style: strokeStyleFor(0.42, .round, .round, dashPL(c, 100, [100, 100], x.mo.trace(-Double(i) * 3.1))))
        }
    }
    for (i, s) in sky.stars.enumerated() {
        let size = 0.45 + s[3] * 1.5, bright = s[3] > 0.42
        let (op, sc) = i % 2 == 1 ? x.mo.twinkle(-Double(i % 7) * 0.7, 2.6 + Double(i % 5) * 0.5) : (1.0, 1.0)
        g.about(s[0], s[1], 0, sx: sc, sy: sc) { c in
            if bright {
                c.circle(s[0], s[1], size * 3, radBox(circleBox(s[0], s[1], size * 3), [(0.0, hslCss(0, 0, 100)), (0.3, shade(t, 22, 0.55, -20)), (1.0, shade(t, 0, 0))]), alpha: op)
                c.strokeD("M\(f1(s[0] - size * 3.2)) \(f1(s[1])) L\(f1(s[0] + size * 3.2)) \(f1(s[1])) M\(f1(s[0])) \(f1(s[1] - size * 3.2)) L\(f1(s[0])) \(f1(s[1] + size * 3.2))", shade(t, 30, 0.7 * op, -30), 0.3, cap: ROUND)
            }
            c.circle(s[0], s[1], size * 0.55, shade(t, 32, op, -45))
        }
    }
}

private func artNeonRing(_ g: GraphicsContext, _ x: DecoCtx) {
    let ci = max(0, min(neon.count - 1, x.o.int("c", 0)))
    let a = hsl(neon[ci].1), b = hsl(neonOuter[ci])
    let inner = gappedRing(54.2, 2.4, 2.0), g2 = gapHalf(60.0, 2.4, 2.0)
    let runs: [(Double, Double)] = [(135 + g2, 252.0), (262.0, 495 - g2)]
    let br = x.mo.breathe()
    func tube(_ p: String, _ c: Hsl, _ op: Double = 1.0) {
        g.strokeD(p, shade(c, 0, 0.26 * br * op), 6.5, cap: ROUND)
        g.strokeD(p, shade(c, 2, op), 2.1, cap: ROUND)
        g.strokeD(p, shade(c, 36, 0.95 * op, -40), 0.7, cap: ROUND)
    }
    tube(inner.d, a); tube(arcPath(60, runs[0].0, runs[0].1), b)
    tube(arcPath(60, runs[1].0, runs[1].1), b, x.o.int("p", 0) == 1 ? x.mo.neonFlicker() : 1.0)
    for deg in [200.0, 300.0, 20.0, 80.0] { let p1 = polar(52.4, deg), p2 = polar(61.8, deg); g.line(p1.0, p1.1, p2.0, p2.1, hexC("#0F1322").opacity(0.85), 1.1, cap: ROUND) }
    func cap(_ r: Double, _ deg: Double) {
        let c = polar(r, deg)
        g.rotateAbout(deg, c.0, c.1) { cc in
            let rp = Path(roundedRect: CGRect(x: c.0 - 1.6, y: c.1 - 1.6, width: 3.2, height: 3.2), cornerRadius: 0.9)
            cc.fill(rp, with: .color(hexC("#14182A"))); cc.stroke(rp, with: .color(hexC("#3A4266")), style: StrokeStyle(lineWidth: 0.4))
        }
    }
    cap(54.2, inner.a0 - 1.2); cap(54.2, inner.a1 + 1.2)
    cap(60, runs[0].0 - 1); cap(60, runs[0].1 + 1); cap(60, runs[1].0 - 1); cap(60, runs[1].1 + 1)
}

private let CIRCLET_F = Orbit(cx: 50, cy: 5, tilt: -5, rx: 33, ry: 8.4)
private func artCirclet(_ g: GraphicsContext, _ x: DecoCtx, _ far: Bool) {
    let metal = hsl(pickAt(circlet, x.o["c"] as? Int).1), gem = itemTint(x.o, x.tintHex, "#6FB7FF"), f = CIRCLET_F
    let phases = (0..<9).map { Double($0) / 9.0 * 360 + 12 }
    var bobbed = g; bobbed.translateBy(x: 0, y: x.mo.bob())
    if far {
        bobbed.scaleAbout(1, (f.ry + 9) / (f.rx + 10), f.cx, f.cy - 4) { c in
            c.circle(f.cx, f.cy - 4, f.rx + 10, radBox(circleBox(f.cx, f.cy - 4, f.rx + 10), [(0.0, shade(metal, 20, 0.36)), (0.6, shade(metal, 10, 0.12)), (1.0, shade(metal, 0, 0))]), alpha: x.mo.breathe())
        }
    }
    orbitHalf(bobbed, f, far) { c in
        ellipseStroke(c, f.rx, f.ry, shade(metal, far ? -34 : -26), 3.4)
        if far { ellipseStroke(c, f.rx, f.ry, shade(metal, -10), 2.4) }
        else { ellipseStrokeS(c, f.rx, f.ry, linBox(CGRect(x: -f.rx, y: -f.ry, width: 2 * f.rx, height: 2 * f.ry), [(0.0, shade(metal, 26)), (0.5, shade(metal, 0)), (1.0, shade(metal, -34))]), 2.4) }
        ellipseStroke(c, f.rx, f.ry, shade(metal, 34, far ? 0.35 : 0.85, -30), 0.45, cy: -0.75)
        riders(c, f, phases, x.mo.orbit()) { rc, i in
            if i % 3 == 0 {
                let sp = "M0 -6.2 L2 -1.4 L0 -0.4 L-2 -1.4 Z"
                rc.fillD(sp, shade(metal, far ? -12 : 14)); rc.strokeD(sp, shade(metal, -36), 0.3, join: .round)
                let op = far ? 0.75 : 1.0
                rc.circle(0, 0, 2.1, radBox(circleBox(0, 0, 2.1), [(0.0, hslCss(0, 0, 100, 0.95)), (0.3, shade(gem, 14)), (1.0, shade(gem, -30))], 0.35, 0.3, 0.8), alpha: op)
                rc.stroke(Path(ellipseIn: circleBox(0, 0, 2.1)), with: .color(shade(metal, -30, op)), style: StrokeStyle(lineWidth: 0.35))
            } else { rc.circle(0, 0, 0.85, shade(metal, far ? 6 : 30, far ? 0.7 : 1.0, -20)) }
        }
    }
}

private let BAT_WING = "M0 -0.6 C -1.6 -2.6, -4.2 -3.6, -7.6 -2.4 C -6.6 -1.6, -6.4 -0.6, -6.8 0.6 C -5.6 -0.2, -4.6 0, -4 0.9 C -3.2 0.1, -2.2 0.2, -1.4 1.2 Z"
private func drawBat(_ g: GraphicsContext, _ s: Double, _ delay: Double, _ rim: Color, _ rimW: Double, _ mo: Mo) {
    let ink = hexC("#120B1F")
    g.sub { c in
        c.scaleBy(x: s, y: s)
        let (fx, fy) = mo.flap(delay)
        c.sub { w in
            w.scaleBy(x: fx, y: fy)
            w.fillD(BAT_WING, ink); w.strokeD(BAT_WING, rim, rimW, join: .round)
            w.sub { m in m.scaleBy(x: -1, y: 1); m.fillD(BAT_WING, ink); m.strokeD(BAT_WING, rim, rimW, join: .round) }
        }
        let body = ovalPath(0, 0.3, 1.25, 1.9)
        c.fillD(body, ink); c.strokeD(body, rim, rimW * 0.86)
        c.fillD("M-1 -1.2 L-1.1 -2.9 L-0.35 -1.7 L0.35 -1.7 L1.1 -2.9 L1 -1.2 Z", ink)
        c.circle(-0.45, -0.9, 0.22, hexC("#FFB34D")); c.circle(0.45, -0.9, 0.22, hexC("#FFB34D"))
    }
}
private let BATS = Orbit(cx: 50, cy: 47, tilt: -10, rx: 61, ry: 15)
private func artBatHalo(_ g: GraphicsContext, _ x: DecoCtx, _ far: Bool) {
    let moon = itemTint(x.o, x.tintHex, "#F4E9C8"), five = x.o.int("p", 0) == 1, cp = x.compact
    let phases: [Double] = five ? [8, 80, 150, 226, 300] : [20, 140, 262]
    let sizes: [Double] = [2.1, 1.6, 1.85, 1.45, 1.75]
    let rim = cp ? shade(moon, 8, far ? 0.6 : 0.85) : shade(moon, 10, far ? 0.35 : 0.6)
    let mx = cp ? 12.0 : 13.0, my = cp ? 5.0 : 6.0, mr = cp ? 13.5 : 11.0
    func m(_ v: Double) -> Double { v * (mr / 11) }
    if far {
        g.circle(mx, my, mr * (24.0 / 11), radUser(mx, my, mr * (24.0 / 11), [(0.45, shade(moon, 0, cp ? 0.5 : 0.32)), (1.0, shade(moon, 0, 0))]), alpha: x.mo.breathe())
        g.circle(mx, my, mr, radBox(circleBox(mx, my, mr), [(0.0, shade(moon, 16, 1, -10)), (0.7, shade(moon, cp ? 4 : 0)), (1.0, shade(moon, -18))], 0.38, 0.34, 0.75))
        let cr = shade(moon, -16, 0.55)
        g.circle(mx + m(-3.5), my + m(-2.4), m(2.1), cr); g.circle(mx + m(2.6), my + m(3.6), m(1.4), cr)
        g.circle(mx + m(3.4), my + m(-3.8), m(0.9), cr); g.circle(mx + m(-4.4), my + m(3.2), m(0.8), cr)
    }
    orbitHalf(g, BATS, far) { c in
        ellipseStroke(c, BATS.rx, BATS.ry, shade(moon, 0, far ? 0.07 : 0.12), 0.5, dash: dashU([0.6, 2.4], 0))
        riders(c, BATS, phases, x.mo.orbit()) { rc, i in
            drawBat(rc, sizes[i] * (far ? 0.9 : 1.0) * (cp ? 1.5 : 1.0), -Double(i) * 0.13, rim, cp ? 0.62 : 0.35, x.mo)
        }
    }
}

// ── the table ────────────────────────────────────────────────────────────────────────────────────

private typealias ArtFn = (GraphicsContext, DecoCtx) -> Void
private struct Art { var back: ArtFn? = nil; var front: ArtFn? = nil }
private let ART: [String: Art] = [
    "lume-ring": Art(front: { artLumeRing($0, $1) }),
    "deep-dash": Art(front: { artDeepDash($0, $1) }),
    "keys-peek": Art(back: { artKeysHead($0, $1) }, front: { artKeysPaws($0, $1) }),
    "dive-bezel": Art(front: { artDiveBezel($0, $1) }),
    "kelp": Art(back: { artKelpBack($0, $1) }, front: { artKelpFront($0, $1) }),
    "seagrass": Art(back: { artSeagrass($0, $1) }),
    "sea-fan": Art(front: { artSeaFan($0, $1) }),
    "aurora-ring": Art(front: { artAuroraRing($0, $1) }),
    "abyss-halo": Art(front: { artAbyssHalo($0, $1) }),
    "manta": Art(back: { artManta($0, $1) }),
    "pearl-string": Art(front: { artPearlString($0, $1) }),
    "jack-o-lantern": Art(front: { artJackOLantern($0, $1) }),
    "frost-crown": Art(front: { artFrostCrown($0, $1) }),
    "orrery": Art(back: { artOrrery($0, $1, true) }, front: { artOrrery($0, $1, false) }),
    "eclipse": Art(back: { artEclipseBack($0, $1) }, front: { artEclipseFront($0, $1) }),
    "crystal-ring": Art(front: { artCrystalRing($0, $1) }),
    "star-chart": Art(front: { artStarChart($0, $1) }),
    "neon-ring": Art(front: { artNeonRing($0, $1) }),
    "circlet": Art(back: { artCirclet($0, $1, true) }, front: { artCirclet($0, $1, false) }),
    "bat-halo": Art(back: { artBatHalo($0, $1, true) }, front: { artBatHalo($0, $1, false) }),
]

/// Desktop `resolveDecoration`: the id, or a legacy `<base>-ember|violet` variant (the base art at a fixed hue).
func resolveDecoration(_ id: String?) -> (String, Int?)? {
    guard let id else { return nil }
    if ART[id] != nil { return (id, nil) }
    for base in ["lume-ring", "deep-dash", "keys-peek"] {
        if id == base + "-ember" { return (base, 22) }
        if id == base + "-violet" { return (base, 272) }
    }
    return nil
}
func hasDecorationArt(_ id: String?) -> Bool { resolveDecoration(id) != nil }
func hasBackLayer(_ id: String?) -> Bool { resolveDecoration(id).flatMap { ART[$0.0]?.back } != nil }

private let SPEED_K: [Int: Double] = [1: 1.6, 2: 1.0, 3: 0.6]
/// Draw one layer of a decoration over an avatar `size` points across (the context origin = the avatar's top-left).
/// Art is in desktop's 100-unit box, scaled to the avatar, with the status-dot SAFE_ZONE cut out.
func drawDecorationLayer(_ ctx: GraphicsContext, id: String, opts: Opts, tintHex: String?, size: CGFloat, back: Bool, compact: Bool, t: Double, still: Bool) {
    guard let (base, legacyHue) = resolveDecoration(id), let art = ART[base], let layer = back ? art.back : art.front else { return }
    var o = opts
    if let h = legacyHue { o["h"] = h }
    let spd = (o["s"] as? Int).flatMap { SPEED_K[$0] } ?? 1.0
    let dctx = DecoCtx(o: o, tintHex: tintHex, compact: compact, mo: Mo(t: t, still: still, speed: spd))
    var c = ctx
    let u = Double(size) / 100
    c.scaleBy(x: u, y: u)
    var hole = Path(CGRect(x: -400, y: -400, width: 900, height: 900))
    hole.addEllipse(in: circleBox(SafeZone.cx, SafeZone.cy, SafeZone.r))
    c.clip(to: hole, style: FillStyle(eoFill: true))
    layer(c, dctx)
}
