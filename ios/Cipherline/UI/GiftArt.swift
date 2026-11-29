import SwiftUI

// The Gift Pro box, drawn natively: the same art and the same unwrap as desktop's GiftBox.tsx + styles/gifts.css, as a
// pure function of time (iOS twin of Android ui/GiftArt.kt). A TimelineView drives it ONLY while the unwrap plays; the
// view is swapped for a static one afterwards, so nothing is left running.
// Desktop beats (ms from Accept): squash 0-380; bow loops fall 120/140-720; knot 160-680; lid pops off 150-910; vertical
// ribbon drops 200-620; inside fades in 280-540; halo blooms 440-1300; crown rises 460-1280; sparks 800-1300.

enum GiftArtMode: Equatable {
    case wrapped, open, muted
    case unwrap(ms: Double)
    case wiggle(ms: Double)
}
let giftUnwrapMs = 1300.0
let giftWiggleMs = 700.0

private struct Bez {
    let x1, y1, x2, y2: Double
    func at(_ x: Double) -> Double {
        if x <= 0 { return 0 }; if x >= 1 { return 1 }
        var t = x
        for _ in 0..<8 {   // Newton on x(t)
            let cx = 3 * x1, bx = 3 * (x2 - x1) - cx, ax = 1 - cx - bx
            let xt = ((ax * t + bx) * t + cx) * t - x
            let d = (3 * ax * t + 2 * bx) * t + cx
            if abs(d) < 1e-6 { break }
            t -= xt / d
        }
        t = min(max(t, 0), 1)
        let cy = 3 * y1, by = 3 * (y2 - y1) - cy, ay = 1 - cy - by
        return ((ay * t + by) * t + cy) * t
    }
}
private let easeOut = Bez(x1: 0, y1: 0, x2: 0.58, y2: 1), easeIn = Bez(x1: 0.42, y1: 0, x2: 1, y2: 1), easeInOut = Bez(x1: 0.42, y1: 0, x2: 0.58, y2: 1)
private let fallE = Bez(x1: 0.45, y1: 0, x2: 0.8, y2: 0.5), lidE = Bez(x1: 0.3, y1: 0.7, x2: 0.4, y2: 1), crownE = Bez(x1: 0.3, y1: 1.4, x2: 0.5, y2: 1)

private func kf(_ p: Double, _ stops: [(Double, Double)], _ e: Bez) -> Double {
    if p <= stops[0].0 { return stops[0].1 }
    for i in 1..<stops.count {
        let (a, av) = stops[i - 1], (b, bv) = stops[i]
        if p <= b { let l = b == a ? 1 : (p - a) / (b - a); return av + (bv - av) * e.at(l) }
    }
    return stops[stops.count - 1].1
}
private func prog(_ t: Double, _ delay: Double, _ dur: Double) -> Double { min(max((t - delay) / dur, 0), 1) }

private struct Xf { var tx = 0.0, ty = 0.0, rot = 0.0, sx = 1.0, sy = 1.0, a = 1.0 }
private struct Pose { var rig = Xf(), loopL = Xf(), loopR = Xf(), knot = Xf(), lid = Xf(), ribV = Xf(), inside = 0.0, halo = Xf(), crown = Xf(), spark = -1.0 }

private let wrappedPose: Pose = { var p = Pose(); p.halo.a = 0; p.crown = Xf(tx: 0, ty: 30, rot: 0, sx: 0.55, sy: 0.55, a: 0); return p }()
private let openPose: Pose = {
    var p = Pose(); p.loopL.a = 0; p.loopR.a = 0; p.knot.a = 0; p.lid.a = 0; p.ribV.a = 0; p.inside = 1
    p.halo.a = 0.8; p.crown = Xf(tx: 0, ty: -6, rot: 0, sx: 1, sy: 1, a: 1); return p
}()

private func unwrapPose(_ t: Double) -> Pose {
    var p = Pose()
    let sq = prog(t, 0, 380)
    p.rig.sx = kf(sq, [(0, 1), (0.4, 1.07), (0.75, 0.98), (1, 1)], easeOut)
    p.rig.sy = kf(sq, [(0, 1), (0.4, 0.9), (0.75, 1.04), (1, 1)], easeOut)
    func loop(_ delay: Double, _ sg: Double) -> Xf {
        let q = prog(t, delay, 600)
        return Xf(tx: kf(q, [(0, 0), (0.25, 9 * sg), (1, 48 * sg)], fallE), ty: kf(q, [(0, 0), (0.25, -10), (1, 42)], fallE),
                  rot: kf(q, [(0, 0), (0.25, 16 * sg), (1, 100 * sg)], fallE), a: kf(q, [(0, 1), (0.55, 1), (1, 0)], fallE))
    }
    p.loopL = loop(120, -1); p.loopR = loop(140, 1)
    let kp = prog(t, 160, 520)
    p.knot = Xf(tx: kf(kp, [(0, 0), (1, 4)], fallE), ty: kf(kp, [(0, 0), (1, 30)], fallE), rot: kf(kp, [(0, 0), (1, 40)], fallE), a: kf(kp, [(0, 1), (0.4, 1), (1, 0)], fallE))
    let lp = prog(t, 150, 760)
    p.lid = Xf(tx: kf(lp, [(0, 0), (0.28, 0), (1, 56)], lidE), ty: kf(lp, [(0, 0), (0.28, -26), (1, -66)], lidE), rot: kf(lp, [(0, 0), (0.28, -8), (1, 34)], lidE), a: kf(lp, [(0, 1), (0.6, 1), (1, 0)], lidE))
    let rp = prog(t, 200, 420)
    p.ribV = Xf(sy: kf(rp, [(0, 1), (1, 0)], easeIn), a: kf(rp, [(0, 1), (1, 0)], easeIn))
    p.inside = kf(prog(t, 280, 260), [(0, 0), (1, 1)], easeOut)
    let hp = prog(t, 440, 860)
    let hs = kf(hp, [(0, 0.2), (0.55, 1.15), (1, 1)], easeOut)
    p.halo = Xf(sx: hs, sy: hs, a: kf(hp, [(0, 0), (0.55, 1), (1, 0.8)], easeOut))
    let cp = prog(t, 460, 820)
    let s = kf(cp, [(0, 0.55), (1, 1)], crownE)
    p.crown = Xf(ty: kf(cp, [(0, 30), (1, -6)], crownE), sx: s, sy: s, a: kf(cp, [(0, 0), (0.22, 1), (1, 1)], crownE))
    p.spark = prog(t, 800, 500)
    return p
}

private let SPARKS: [(Double, Double)] = [(0, -34), (24, -24), (34, 0), (24, 22), (-24, 22), (-34, 0), (-24, -24), (12, -36)]
func giftHex(_ v: UInt32, _ a: Double = 1) -> Color { Color(.sRGB, red: Double((v >> 16) & 255) / 255, green: Double((v >> 8) & 255) / 255, blue: Double(v & 255) / 255, opacity: a) }
private let gold = giftHex(0xC98A1E)

struct GiftArt: View {
    let mode: GiftArtMode
    var size: CGFloat = 112
    var body: some View {
        Canvas { ctx, sz in
            let k = sz.width / 120
            let muted = mode == .muted
            let pose: Pose = { switch mode { case let .unwrap(ms): return unwrapPose(min(max(ms, 0), giftUnwrapMs)); case .open: return openPose; default: return wrappedPose } }()
            var wig = 0.0
            if case let .wiggle(ms) = mode { wig = kf(min(max(ms / giftWiggleMs, 0), 1), [(0, 0), (0.2, -5), (0.45, 4), (0.7, -2.5), (0.9, 1), (1, 0)], easeInOut) }
            let dim = muted ? 0.42 : 1.0
            func c(_ col: UInt32, _ a: Double = 1) -> Color { if muted { let l = (Double((col >> 16) & 255) * 0.3 + Double((col >> 8) & 255) * 0.59 + Double(col & 255) * 0.11) / 255; return Color(white: l, opacity: a) }; return giftHex(col, a) }
            func vg(_ cols: [UInt32], _ y0: CGFloat, _ y1: CGFloat) -> GraphicsContext.Shading { .linearGradient(Gradient(colors: cols.map { c($0) }), startPoint: CGPoint(x: 0, y: y0), endPoint: CGPoint(x: 0, y: y1)) }
            func hg(_ cols: [UInt32], _ x0: CGFloat, _ x1: CGFloat) -> GraphicsContext.Shading { .linearGradient(Gradient(colors: cols.map { c($0) }), startPoint: CGPoint(x: x0, y: 0), endPoint: CGPoint(x: x1, y: 0)) }
            var base = ctx
            base.scaleBy(x: k, y: k)
            func about(_ g: inout GraphicsContext, _ ox: Double, _ oy: Double, _ x: Xf) {
                g.translateBy(x: x.tx, y: x.ty); g.translateBy(x: ox, y: oy); g.rotate(by: .degrees(x.rot)); g.scaleBy(x: x.sx, y: x.sy); g.translateBy(x: -ox, y: -oy)
            }
            func part(_ ox: Double, _ oy: Double, _ x: Xf, _ body: (inout GraphicsContext, Double) -> Void) {
                if x.a <= 0.002 || x.sx == 0 || x.sy == 0 { return }
                var g = base; g.opacity = x.a * dim; about(&g, ox, oy, x); body(&g, 1)
            }
            var rigC = base
            rigC.translateBy(x: 60, y: 110); rigC.rotate(by: .degrees(wig)); rigC.scaleBy(x: pose.rig.sx, y: pose.rig.sy); rigC.translateBy(x: -60, y: -110)
            base = rigC   // everything below lives in the rig
            var g0 = base; g0.opacity = dim
            g0.fill(Path(ellipseIn: CGRect(x: 24, y: 106.5, width: 72, height: 9)), with: .color(.black.opacity(0.38)))
            part(60, 44, pose.halo) { g, _ in
                g.fill(Path(ellipseIn: CGRect(x: 14, y: -2, width: 92, height: 92)), with: .radialGradient(Gradient(colors: [c(0x25E0C8, 0.7), c(0x25E0C8, 0.22), c(0x25E0C8, 0)]), center: CGPoint(x: 60, y: 44), startRadius: 0, endRadius: 46))
            }
            part(60, 58, pose.crown) { g, _ in
                var p = Path(); p.move(to: CGPoint(x: 38, y: 57)); for pt in [(34.5, 32.5), (48.5, 44), (60, 26.5), (71.5, 44), (85.5, 32.5), (82, 57)] { p.addLine(to: CGPoint(x: pt.0, y: pt.1)) }; p.closeSubpath()
                g.fill(p, with: vg([0xFFEBB0, 0xFFC94D, 0xE09A2B], 26, 57)); g.stroke(p, with: .color(c(0xC98A1E)), lineWidth: 1.2)
                var hl = Path(); hl.move(to: CGPoint(x: 41.5, y: 50)); hl.addLine(to: CGPoint(x: 39.6, y: 37.5)); hl.addLine(to: CGPoint(x: 46.5, y: 43.2)); hl.closeSubpath(); g.fill(hl, with: .color(.white.opacity(0.45)))
                let band = Path(roundedRect: CGRect(x: 36.5, y: 51.5, width: 47, height: 7.5), cornerRadius: 2.6)
                g.fill(band, with: .color(c(0xE8A93A))); g.stroke(band, with: .color(c(0xC98A1E)), lineWidth: 1)
                for (cx, cy, r, col) in [(60.0, 55.25, 2.7, 0x25E0C8), (47, 55.25, 1.7, 0xFFF6DA), (73, 55.25, 1.7, 0xFFF6DA), (34.5, 32.5, 2.7, 0xFFEBB0), (60, 26.5, 3.1, 0xFFEBB0), (85.5, 32.5, 2.7, 0xFFEBB0)] as [(Double, Double, Double, UInt32)] {
                    g.fill(Path(ellipseIn: CGRect(x: cx - r, y: cy - r, width: 2 * r, height: 2 * r)), with: .color(c(col)))
                }
            }
            var gb = base; gb.opacity = dim
            gb.fill(Path(roundedRect: CGRect(x: 24, y: 62, width: 72, height: 46), cornerRadius: 7), with: vg([0x3BEAD6, 0x0E8F7C], 62, 108))
            gb.fill(Path(roundedRect: CGRect(x: 28, y: 66, width: 3, height: 34), cornerRadius: 1.5), with: .color(.white.opacity(0.22)))
            if pose.inside > 0 { var gi = base; gi.opacity = pose.inside * dim; gi.fill(Path(roundedRect: CGRect(x: 24, y: 62, width: 72, height: 9), cornerRadius: 4), with: .color(c(0x073F37))) }
            part(60, 108, pose.ribV) { g, _ in g.fill(Path(CGRect(x: 54, y: 62, width: 12, height: 46)), with: hg([0xE8A93A, 0xFFD978, 0xF0B444], 54, 66)) }
            part(60, 56, pose.lid) { g, _ in
                g.fill(Path(roundedRect: CGRect(x: 18, y: 48, width: 84, height: 16), cornerRadius: 5), with: vg([0x6AF5E5, 0x19C3AB], 48, 64))
                g.fill(Path(roundedRect: CGRect(x: 18, y: 60, width: 84, height: 4), cornerRadius: 2), with: .color(.black.opacity(0.14)))
                g.fill(Path(roundedRect: CGRect(x: 23, y: 50.5, width: 28, height: 2.4), cornerRadius: 1.2), with: .color(.white.opacity(0.45)))
                g.fill(Path(CGRect(x: 54, y: 48, width: 12, height: 16)), with: hg([0xE8A93A, 0xFFD978, 0xF0B444], 54, 66))
            }
            for (xf, sg) in [(pose.loopL, -1.0), (pose.loopR, 1.0)] {
                part(60, 46, xf) { g, _ in
                    var p = Path(); p.move(to: CGPoint(x: 60, y: 46))
                    p.addCurve(to: CGPoint(x: 60 + 24.5 * sg, y: 40), control1: CGPoint(x: 60 + 8 * sg, y: 29), control2: CGPoint(x: 60 + 26.5 * sg, y: 27.5))
                    p.addCurve(to: CGPoint(x: 60, y: 46), control1: CGPoint(x: 60 + 23.2 * sg, y: 47.5), control2: CGPoint(x: 60 + 10 * sg, y: 48.5)); p.closeSubpath()
                    g.fill(p, with: hg([0xE8A93A, 0xFFD978, 0xF0B444], 34, 86)); g.stroke(p, with: .color(c(0xC98A1E)), lineWidth: 1)
                }
            }
            part(60, 46, pose.knot) { g, _ in
                let r = Path(roundedRect: CGRect(x: 54, y: 40.5, width: 12, height: 10), cornerRadius: 3.8)
                g.fill(r, with: hg([0xE8A93A, 0xFFD978, 0xF0B444], 54, 66)); g.stroke(r, with: .color(c(0xC98A1E)), lineWidth: 1)
            }
            if pose.spark > 0 && pose.spark <= 1 {
                let e = easeOut.at(pose.spark)
                let a = pose.spark < 0.12 ? pose.spark / 0.12 : 1 - (pose.spark - 0.12) / 0.88
                for (i, s) in SPARKS.enumerated() {
                    let r = (i % 2 == 1 ? 1.6 : 2.2) * (1 - 0.7 * e)
                    var gs = base; gs.opacity = min(max(a, 0), 1)
                    gs.fill(Path(ellipseIn: CGRect(x: 60 + s.0 * e - r, y: 42 + s.1 * e - r, width: 2 * r, height: 2 * r)), with: .color(i % 3 == 0 ? giftHex(0xFFEBB0) : giftHex(0x25E0C8)))
                }
            }
        }
        .frame(width: size, height: size)
    }
}
