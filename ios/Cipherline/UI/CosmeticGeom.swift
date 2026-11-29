import SwiftUI
import UIKit

// Shared maths for the cosmetics art — a line-for-line port of desktop `components/cosmetics/geometry.ts` and
// `colour.ts` (twin of Android ui/CosmeticGeom.kt), so the decoration paths and the seeded art come out
// identical (same PRNG, same Bezier ribbons, same status-dot gap). Geometry is in desktop's 100-unit avatar box;
// numbers are Double where a seeded decision depends on them.
// iOS: written blind — it has not been built or run.

typealias Opts = [String: Any]
typealias Pt = (Double, Double)

// ── colour ───────────────────────────────────────────────────────────────────────────────────────
struct Hsl: CustomStringConvertible {
    var h: Double, s: Double, l: Double
    var description: String { "\(Int(h.rounded()))/\(Int(s.rounded()))/\(Int(l.rounded()))" }
}

/// `#rrggbb` / `#rgb` -> 0...255 components (a bad string reads as black).
func hexRGB(_ hex: String) -> (Int, Int, Int) {
    var h = hex.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "#", with: "")
    if h.count == 3 { h = h.map { "\($0)\($0)" }.joined() }
    let n = Int(h.prefix(6), radix: 16) ?? 0
    return ((n >> 16) & 255, (n >> 8) & 255, n & 255)
}
func hexToHsl(_ hex: String) -> Hsl { let c = hexRGB(hex); return rgbToHsl(c.0, c.1, c.2) }
func hexC(_ s: String) -> Color { let c = hexRGB(s); return Color(.sRGB, red: Double(c.0) / 255, green: Double(c.1) / 255, blue: Double(c.2) / 255, opacity: 1) }
func rgbToHsl(_ ri: Int, _ gi: Int, _ bi: Int) -> Hsl {
    let r = Double(ri) / 255, g = Double(gi) / 255, b = Double(bi) / 255
    let mx = max(r, max(g, b)), mn = min(r, min(g, b)), l = (mx + mn) / 2
    var h = 0.0, s = 0.0
    if mx != mn {
        let d = mx - mn
        s = l > 0.5 ? d / (2 - mx - mn) : d / (mx + mn)
        if mx == r { h = (g - b) / d + (g < b ? 6 : 0) } else if mx == g { h = (b - r) / d + 2 } else { h = (r - g) / d + 4 }
        h *= 60
    }
    return Hsl(h: h, s: s * 100, l: l * 100)
}
private func clampD(_ v: Double, _ lo: Double, _ hi: Double) -> Double { min(hi, max(lo, v)) }

/// HSL (degrees / percent) -> r,g,b 0...255 (desktop `hslToRgb`).
func hslToRgb(_ c: Hsl) -> [Double] {
    let h = (((c.h.truncatingRemainder(dividingBy: 360)) + 360).truncatingRemainder(dividingBy: 360)) / 360
    let s = clampD(c.s, 0, 100) / 100, l = clampD(c.l, 0, 100) / 100
    if s == 0 { return [l * 255, l * 255, l * 255] }
    let q = l < 0.5 ? l * (1 + s) : l + s - l * s, p = 2 * l - q
    func f(_ t0: Double) -> Double {
        var t = t0
        if t < 0 { t += 1 }
        if t > 1 { t -= 1 }
        if t < 1.0 / 6 { return p + (q - p) * 6 * t }
        if t < 0.5 { return q }
        if t < 2.0 / 3 { return p + (q - p) * (2.0 / 3 - t) * 6 }
        return p
    }
    return [f(h + 1.0 / 3) * 255, f(h) * 255, f(h - 1.0 / 3) * 255]
}

/// Desktop `shade(c, dl, a, ds, dh)`: the colour shifted in lightness / saturation / hue, at alpha `a`.
func shade(_ c: Hsl, _ dl: Double = 0, _ a: Double = 1, _ ds: Double = 0, _ dh: Double = 0) -> Color {
    let rgb = hslToRgb(Hsl(h: ((c.h + dh).truncatingRemainder(dividingBy: 360) + 360).truncatingRemainder(dividingBy: 360), s: clampD(c.s + ds, 0, 100), l: clampD(c.l + dl, 0, 100)))
    return Color(.sRGB, red: rgb[0] / 255, green: rgb[1] / 255, blue: rgb[2] / 255, opacity: clampD(a, 0, 1))
}
func hslCss(_ h: Double, _ s: Double, _ l: Double, _ a: Double = 1) -> Color { shade(Hsl(h: h, s: s, l: l), 0, a) }

/// Desktop `itemTint`: the hue option, else the theme "match" colour (hex), else the item's stock colour.
func itemTint(_ o: Opts, _ themeHex: String?, _ stock: String) -> Hsl {
    if let h = o["h"] as? Int { return Hsl(h: Double(h), s: 78, l: 62) }
    if let t = themeHex, !t.isEmpty { return hexToHsl(t) }
    return hexToHsl(stock)
}

/// Option level 1...3 -> a multiplier (desktop `K` / `lvl`).
extension Dictionary where Key == String, Value == Any {
    func lvl(_ key: String, _ a: Double, _ b: Double, _ c: Double) -> Double {
        switch self[key] as? Int { case 1: return a; case 3: return c; default: return b }
    }
    func k(_ key: String) -> Double { lvl(key, 0.6, 1.0, 1.45) }
    func int(_ key: String, _ d: Int) -> Int { (self[key] as? Int) ?? d }
}
func pickAt<T>(_ list: [T], _ i: Int?) -> T { list[max(0, min(list.count - 1, i ?? 0))] }

// ── geometry.ts ──────────────────────────────────────────────────────────────────────────────────
enum SafeZone { static let cx = 85.5, cy = 85.5, r = 17.5 }
let DOT_DEG = 135.0
private let D0 = hypot(SafeZone.cx - 50, SafeZone.cy - 50)
func mod(_ a: Double, _ b: Double) -> Double { a.truncatingRemainder(dividingBy: b) }

/// A point `r` from (cx, cy) at `deg` degrees clockwise from twelve o'clock.
func polar(_ r: Double, _ deg: Double, _ cx: Double = 50, _ cy: Double = 50) -> Pt {
    let a = (deg - 90) * Double.pi / 180
    return (cx + r * cos(a), cy + r * sin(a))
}
func f1(_ n: Double) -> String {
    let v = (n * 100).rounded() / 100
    if v == v.rounded(.down) && abs(v) < 1e15 { return String(Int64(v)) }
    return String(v)
}
func pt(_ p: Pt) -> String { "\(f1(p.0)) \(f1(p.1))" }

func gapHalf(_ r: Double, _ pad: Double, _ capPad: Double = 0) -> Double {
    let rr = SafeZone.r + pad + 1
    let c = (r * r + D0 * D0 - rr * rr) / (2 * r * D0)
    let base = c >= 1 ? 0.0 : (c <= -1 ? 180.0 : acos(c) * 180 / Double.pi)
    return base + (capPad / r) * 180 / Double.pi
}
func arcPath(_ r: Double, _ a0: Double, _ a1: Double) -> String {
    let large = mod(a1 - a0, 360) > 180 ? 1 : 0
    return "M\(pt(polar(r, a0))) A\(f1(r)) \(f1(r)) 0 \(large) 1 \(pt(polar(r, a1)))"
}
struct Gapped { let d: String; let a0: Double; let a1: Double }
func gappedRing(_ r: Double, _ pad: Double, _ capPad: Double = 0) -> Gapped {
    let g = gapHalf(r, pad, capPad), a0 = DOT_DEG + g, a1 = DOT_DEG + 360 - g
    return Gapped(d: arcPath(r, a0, a1), a0: a0, a1: a1)
}
func inGap(_ deg: Double, _ r: Double, _ pad: Double) -> Bool {
    let g = gapHalf(r, pad)
    let d = abs(mod(mod(deg - DOT_DEG, 360) + 540, 360) - 180)
    return d < g
}
func bez(_ p0: Pt, _ p1: Pt, _ p2: Pt, _ p3: Pt, _ t: Double) -> Pt {
    let u = 1 - t
    return (u * u * u * p0.0 + 3 * u * u * t * p1.0 + 3 * u * t * t * p2.0 + t * t * t * p3.0,
            u * u * u * p0.1 + 3 * u * u * t * p1.1 + 3 * u * t * t * p2.1 + t * t * t * p3.1)
}
/// Desktop `rng` (mulberry32): same seed, same sequence as the JavaScript.
func rng(_ seed: Int) -> () -> Double {
    var a = Int32(truncatingIfNeeded: seed)
    return {
        a = a &+ 0x6D2B79F5
        var t = a
        t = (t ^ Int32(bitPattern: UInt32(bitPattern: t) >> 15)) &* (t | 1)
        t = t ^ (t &+ (t ^ Int32(bitPattern: UInt32(bitPattern: t) >> 7)) &* (t | 61))
        let u = UInt32(bitPattern: t ^ Int32(bitPattern: UInt32(bitPattern: t) >> 14))
        return Double(u) / 4294967296.0
    }
}
func ribbon(_ p0: Pt, _ p1: Pt, _ p2: Pt, _ p3: Pt, _ w0: Double, _ w1: Double, _ steps: Int = 18) -> String {
    var l: [String] = [], r: [String] = []
    for i in 0...steps {
        let t = Double(i) / Double(steps)
        let c = bez(p0, p1, p2, p3, t)
        let a = bez(p0, p1, p2, p3, min(1, t + 0.01)), b = bez(p0, p1, p2, p3, max(0, t - 0.01))
        var nx = -(a.1 - b.1), ny = a.0 - b.0
        let nl0 = hypot(nx, ny), nl = nl0 != 0 ? nl0 : 1
        nx /= nl; ny /= nl
        let w = (w0 + (w1 - w0) * t) / 2
        l.append("\(f1(c.0 + nx * w)) \(f1(c.1 + ny * w))"); r.append("\(f1(c.0 - nx * w)) \(f1(c.1 - ny * w))")
    }
    return "M" + l.joined(separator: " L") + " L" + r.reversed().joined(separator: " L") + " Z"
}

// ── SVG path data -> SwiftUI Path (cached: decoration geometry is static, motion is a transform) ──
private struct PathScanner {
    let s: [UInt8]; var i = 0
    init(_ str: String) { s = Array(str.utf8) }
    mutating func skipSep() { while i < s.count, s[i] == 32 || s[i] == 44 || s[i] == 10 || s[i] == 9 || s[i] == 13 { i += 1 } }
    private func isDigit(_ j: Int) -> Bool { j < s.count && s[j] >= 48 && s[j] <= 57 }
    mutating func number() -> Double? {
        skipSep()
        guard i < s.count else { return nil }
        let start = i
        if s[i] == 43 || s[i] == 45 { i += 1 }
        var digits = false
        while isDigit(i) { i += 1; digits = true }
        if i < s.count, s[i] == 46 { i += 1; while isDigit(i) { i += 1; digits = true } }
        if !digits { i = start; return nil }
        if i < s.count, s[i] == 101 || s[i] == 69 {
            var j = i + 1
            if j < s.count, s[j] == 43 || s[j] == 45 { j += 1 }
            if isDigit(j) { while isDigit(j) { j += 1 }; i = j }
        }
        return Double(String(decoding: s[start..<i], as: UTF8.self))
    }
    mutating func flag() -> Bool? {
        skipSep()
        guard i < s.count, s[i] == 48 || s[i] == 49 else { return nil }
        let v = s[i] == 49; i += 1; return v
    }
}

private func appendArc(_ path: inout Path, _ p0: CGPoint, _ rx0: Double, _ ry0: Double, _ rotDeg: Double, _ large: Bool, _ sweep: Bool, _ p1: CGPoint) {
    var rx = abs(rx0), ry = abs(ry0)
    if p0 == p1 { return }
    if rx == 0 || ry == 0 { path.addLine(to: p1); return }
    let phi = rotDeg * Double.pi / 180, cp = cos(phi), sp = sin(phi)
    let x0 = Double(p0.x), y0 = Double(p0.y), x1 = Double(p1.x), y1 = Double(p1.y)
    let dx2 = (x0 - x1) / 2, dy2 = (y0 - y1) / 2
    let x1p = cp * dx2 + sp * dy2, y1p = -sp * dx2 + cp * dy2
    let lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
    if lam > 1 { let s = lam.squareRoot(); rx *= s; ry *= s }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p
    let sign: Double = large != sweep ? 1 : -1
    let coef = den == 0 ? 0 : sign * max(0, num / den).squareRoot()
    let cxp = coef * rx * y1p / ry, cyp = coef * -(ry * x1p / rx)
    let cx = cp * cxp - sp * cyp + (x0 + x1) / 2, cy = sp * cxp + cp * cyp + (y0 + y1) / 2
    let th1 = atan2((y1p - cyp) / ry, (x1p - cxp) / rx)
    let th2 = atan2((-y1p - cyp) / ry, (-x1p - cxp) / rx)
    var dth = th2 - th1
    if !sweep && dth > 0 { dth -= 2 * Double.pi }
    if sweep && dth < 0 { dth += 2 * Double.pi }
    let n = max(1, Int((abs(dth) / (Double.pi / 2) - 1e-9).rounded(.up)))
    let delta = dth / Double(n), t = 4.0 / 3.0 * tan(delta / 4)
    func point(_ a: Double) -> CGPoint { CGPoint(x: cx + rx * cos(a) * cp - ry * sin(a) * sp, y: cy + rx * cos(a) * sp + ry * sin(a) * cp) }
    func deriv(_ a: Double) -> CGPoint { CGPoint(x: -rx * sin(a) * cp - ry * cos(a) * sp, y: -rx * sin(a) * sp + ry * cos(a) * cp) }
    for k in 0..<n {
        let a1 = th1 + Double(k) * delta, a2 = a1 + delta
        let s = point(a1), e = k == n - 1 ? p1 : point(a2), d1 = deriv(a1), d2 = deriv(a2)
        path.addCurve(to: e, control1: CGPoint(x: s.x + t * d1.x, y: s.y + t * d1.y), control2: CGPoint(x: point(a2).x - t * d2.x, y: point(a2).y - t * d2.y))
    }
}

private func parseSvgPath(_ d: String) -> Path {
    var path = Path()
    var sc = PathScanner(d)
    var cur = CGPoint.zero, start = CGPoint.zero
    var lastCubic: CGPoint? = nil, lastQuad: CGPoint? = nil
    var cmd: UInt8 = 0
    func isLetter(_ c: UInt8) -> Bool { (c >= 65 && c <= 90) || (c >= 97 && c <= 122) }
    loop: while true {
        sc.skipSep()
        if sc.i >= sc.s.count { break }
        let ch = sc.s[sc.i]
        if isLetter(ch) {
            cmd = ch; sc.i += 1
            if cmd == 90 || cmd == 122 { path.closeSubpath(); cur = start; lastCubic = nil; lastQuad = nil; continue }
        } else if cmd == 0 { break }
        let rel = cmd >= 97
        let up = rel ? cmd - 32 : cmd
        let ox = rel ? cur.x : 0, oy = rel ? cur.y : 0
        switch up {
        case 77: // M
            guard let x = sc.number(), let y = sc.number() else { break loop }
            cur = CGPoint(x: ox + x, y: oy + y); start = cur; path.move(to: cur)
            cmd = rel ? 108 : 76; lastCubic = nil; lastQuad = nil
        case 76: // L
            guard let x = sc.number(), let y = sc.number() else { break loop }
            cur = CGPoint(x: ox + x, y: oy + y); path.addLine(to: cur); lastCubic = nil; lastQuad = nil
        case 72: // H
            guard let x = sc.number() else { break loop }
            cur = CGPoint(x: ox + x, y: cur.y); path.addLine(to: cur); lastCubic = nil; lastQuad = nil
        case 86: // V
            guard let y = sc.number() else { break loop }
            cur = CGPoint(x: cur.x, y: oy + y); path.addLine(to: cur); lastCubic = nil; lastQuad = nil
        case 67: // C
            guard let a = sc.number(), let b = sc.number(), let c = sc.number(), let d2 = sc.number(), let e = sc.number(), let f = sc.number() else { break loop }
            let c1 = CGPoint(x: ox + a, y: oy + b), c2 = CGPoint(x: ox + c, y: oy + d2), to = CGPoint(x: ox + e, y: oy + f)
            path.addCurve(to: to, control1: c1, control2: c2); cur = to; lastCubic = c2; lastQuad = nil
        case 83: // S
            guard let c = sc.number(), let d2 = sc.number(), let e = sc.number(), let f = sc.number() else { break loop }
            let c1 = lastCubic.map { CGPoint(x: 2 * cur.x - $0.x, y: 2 * cur.y - $0.y) } ?? cur
            let c2 = CGPoint(x: ox + c, y: oy + d2), to = CGPoint(x: ox + e, y: oy + f)
            path.addCurve(to: to, control1: c1, control2: c2); cur = to; lastCubic = c2; lastQuad = nil
        case 81: // Q
            guard let a = sc.number(), let b = sc.number(), let e = sc.number(), let f = sc.number() else { break loop }
            let c1 = CGPoint(x: ox + a, y: oy + b), to = CGPoint(x: ox + e, y: oy + f)
            path.addQuadCurve(to: to, control: c1); cur = to; lastQuad = c1; lastCubic = nil
        case 84: // T
            guard let e = sc.number(), let f = sc.number() else { break loop }
            let c1 = lastQuad.map { CGPoint(x: 2 * cur.x - $0.x, y: 2 * cur.y - $0.y) } ?? cur
            let to = CGPoint(x: ox + e, y: oy + f)
            path.addQuadCurve(to: to, control: c1); cur = to; lastQuad = c1; lastCubic = nil
        case 65: // A
            guard let rx = sc.number(), let ry = sc.number(), let rot = sc.number(), let large = sc.flag(), let sweep = sc.flag(), let e = sc.number(), let f = sc.number() else { break loop }
            let to = CGPoint(x: ox + e, y: oy + f)
            appendArc(&path, cur, rx, ry, rot, large, sweep, to); cur = to; lastCubic = nil; lastQuad = nil
        default: break loop
        }
    }
    return path
}

private let pathLock = NSLock()
private var pathCache: [String: Path] = [:]
func svgPath(_ d: String) -> Path {
    pathLock.lock(); defer { pathLock.unlock() }
    if let p = pathCache[d] { return p }
    let p = parseSvgPath(d)
    if pathCache.count > 900 { pathCache.removeAll() }
    pathCache[d] = p
    return p
}
private let memoLock = NSLock()
private var memoCache: [String: Any] = [:]
/// Memoise built geometry under a key (id + options). The build runs outside the lock (it may parse paths).
func memo<T>(_ key: String, _ build: () -> T) -> T {
    memoLock.lock()
    if let v = memoCache[key] as? T { memoLock.unlock(); return v }
    memoLock.unlock()
    let v = build()
    memoLock.lock(); defer { memoLock.unlock() }
    if memoCache.count > 200 { memoCache.removeAll() }
    memoCache[key] = v
    return v
}
func pathBounds(_ p: Path) -> CGRect { p.cgPath.boundingBoxOfPath }
func svgBounds(_ d: String) -> CGRect { pathBounds(svgPath(d)) }
/// Arc length of a path (flattened), for SVG `pathLength` dash normalisation.
func pathLength(_ p: Path) -> Double {
    var len = 0.0; var cur = CGPoint.zero; var st = CGPoint.zero
    func dist(_ a: CGPoint, _ b: CGPoint) -> Double { Double(hypot(b.x - a.x, b.y - a.y)) }
    p.forEach { el in
        switch el {
        case .move(let to): cur = to; st = to
        case .line(let to): len += dist(cur, to); cur = to
        case .quadCurve(let to, let c):
            var prev = cur
            for i in 1...16 { let t = CGFloat(i) / 16, u = 1 - t
                let q = CGPoint(x: u * u * cur.x + 2 * u * t * c.x + t * t * to.x, y: u * u * cur.y + 2 * u * t * c.y + t * t * to.y)
                len += dist(prev, q); prev = q }
            cur = to
        case .curve(let to, let c1, let c2):
            var prev = cur
            for i in 1...24 { let t = CGFloat(i) / 24, u = 1 - t
                let q = CGPoint(x: u * u * u * cur.x + 3 * u * u * t * c1.x + 3 * u * t * t * c2.x + t * t * t * to.x,
                                y: u * u * u * cur.y + 3 * u * u * t * c1.y + 3 * u * t * t * c2.y + t * t * t * to.y)
                len += dist(prev, q); prev = q }
            cur = to
        case .closeSubpath: len += dist(cur, st); cur = st
        }
    }
    return len
}

// ── SVG gradients ────────────────────────────────────────────────────────────────────────────────
typealias Stops = [(Double, Color)]
typealias Shade = GraphicsContext.Shading
func gradientOf(_ s: Stops) -> Gradient { Gradient(stops: s.map { Gradient.Stop(color: $0.1, location: CGFloat($0.0)) }) }
/// `<linearGradient>` in objectBoundingBox units over `b` (default top -> bottom).
func linBox(_ b: CGRect, _ stops: Stops, x1: Double = 0, y1: Double = 0, x2: Double = 0, y2: Double = 1) -> Shade {
    .linearGradient(gradientOf(stops),
                    startPoint: CGPoint(x: b.minX + b.width * x1, y: b.minY + b.height * y1),
                    endPoint: CGPoint(x: b.minX + b.width * x2, y: b.minY + b.height * y2))
}
/// `<radialGradient>` in objectBoundingBox units over a (near-square) box `b`.
func radBox(_ b: CGRect, _ stops: Stops, _ cx: Double = 0.5, _ cy: Double = 0.5, _ r: Double = 0.5) -> Shade {
    .radialGradient(gradientOf(stops), center: CGPoint(x: b.minX + b.width * cx, y: b.minY + b.height * cy), startRadius: 0, endRadius: max(0.01, max(b.width, b.height) * r))
}
/// `<radialGradient gradientUnits="userSpaceOnUse">`.
func radUser(_ cx: Double, _ cy: Double, _ r: Double, _ stops: Stops) -> Shade {
    .radialGradient(gradientOf(stops), center: CGPoint(x: cx, y: cy), startRadius: 0, endRadius: r)
}
func circleBox(_ cx: Double, _ cy: Double, _ r: Double) -> CGRect { CGRect(x: cx - r, y: cy - r, width: 2 * r, height: 2 * r) }
