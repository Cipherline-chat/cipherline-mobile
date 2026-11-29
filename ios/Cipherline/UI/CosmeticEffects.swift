import SwiftUI
import UIKit

// Profile effects — a port of desktop `components/cosmetics/effects/` (engine.ts + noise.ts + programs.ts), twin of
// Android ui/CosmeticEffects.kt: the same seeded simulations (same PRNG, same simplex noise, same particle counts /
// speeds / colours), drawn in card points (= desktop CSS px) into a SwiftUI Canvas. Desktop's single `frame()`
// (simulate AND draw) is split into `step()` (advance the simulation by dt) and `draw()` (pure: may run any number of
// times for one step). Glow sprites are radial-gradient circles drawn directly. Light is composited with `screen` by
// the host view unless the program is `normalBlend` (keepsake rain, confetti, first snow).
// iOS: written blind — it has not been built or run.

private let TAU = Double.pi * 2

final class FxEnv {
    let w: Double, h: Double
    var ax: Double, ay: Double, ar: Double, banner: Double
    let tint: Hsl, opts: Opts, image: UIImage?, imageRound: Bool
    /// PerfTier below `.full` (old phone, Low Power Mode, hot): no blur filters inside the canvas; soft edges from stepped fills.
    var cheap = false
    init(w: Double, h: Double, ax: Double, ay: Double, ar: Double, banner: Double, tint: Hsl, opts: Opts, image: UIImage?, imageRound: Bool) {
        self.w = w; self.h = h; self.ax = ax; self.ay = ay; self.ar = ar; self.banner = banner
        self.tint = tint; self.opts = opts; self.image = image; self.imageRound = imageRound
    }
}

class FxProgram {
    var stock: String { "#FFFFFF" }
    var fps: Int { 60 }
    var normalBlend: Bool { false }
    var preroll: Double { 0 }
    func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {}
    func step(_ t: Double, _ dt: Double, _ env: FxEnv) {}
    func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {}
}

private func fxArea(_ e: FxEnv) -> Double { max(0.35, min(1.6, (e.w * e.h) / (340.0 * 470.0))) }
private func fxCount(_ e: FxEnv, _ base: Double) -> Int { max(3, Int((base * fxArea(e)).rounded(.toNearestOrEven))) }
private func fxWrap(_ v: Double, _ lo: Double, _ hi: Double) -> Double { v < lo ? v + (hi - lo) : (v > hi ? v - (hi - lo) : v) }
private func fxRound(_ v: Double) -> Int { Int(v.rounded(.toNearestOrEven)) }

// ── noise.ts ─────────────────────────────────────────────────────────────────────────────────────
private let G3: [Int] = [1, 1, 0, -1, 1, 0, 1, -1, 0, -1, -1, 0, 1, 0, 1, -1, 0, 1, 1, 0, -1, -1, 0, -1, 0, 1, 1, 0, -1, 1, 0, 1, -1, 0, -1, -1]
final class Noise3 {
    private var perm = [Int](repeating: 0, count: 512), pm12 = [Int](repeating: 0, count: 512)
    init(_ seed: Int) {
        let rand = rng(seed)
        var p = Array(0..<256)
        for i in stride(from: 255, through: 1, by: -1) { let j = Int((rand() * Double(i + 1)).rounded(.down)); let t = p[i]; p[i] = p[j]; p[j] = t }
        for i in 0..<512 { perm[i] = p[i & 255]; pm12[i] = perm[i] % 12 }
    }
    func callAsFunction(_ x: Double, _ y: Double, _ z: Double) -> Double {
        let F3 = 1.0 / 3, G = 1.0 / 6
        let s = (x + y + z) * F3
        let i = Int((x + s).rounded(.down)), j = Int((y + s).rounded(.down)), k = Int((z + s).rounded(.down))
        let t = Double(i + j + k) * G
        let x0 = x - (Double(i) - t), y0 = y - (Double(j) - t), z0 = z - (Double(k) - t)
        var i1 = 0, j1 = 0, k1 = 0, i2 = 0, j2 = 0, k2 = 0
        if x0 >= y0 {
            if y0 >= z0 { i1 = 1; j1 = 0; k1 = 0; i2 = 1; j2 = 1; k2 = 0 }
            else if x0 >= z0 { i1 = 1; j1 = 0; k1 = 0; i2 = 1; j2 = 0; k2 = 1 }
            else { i1 = 0; j1 = 0; k1 = 1; i2 = 1; j2 = 0; k2 = 1 }
        } else if y0 < z0 { i1 = 0; j1 = 0; k1 = 1; i2 = 0; j2 = 1; k2 = 1 }
        else if x0 < z0 { i1 = 0; j1 = 1; k1 = 0; i2 = 0; j2 = 1; k2 = 1 }
        else { i1 = 0; j1 = 1; k1 = 0; i2 = 1; j2 = 1; k2 = 0 }
        let x1 = x0 - Double(i1) + G, y1 = y0 - Double(j1) + G, z1 = z0 - Double(k1) + G
        let x2 = x0 - Double(i2) + 2 * G, y2 = y0 - Double(j2) + 2 * G, z2 = z0 - Double(k2) + 2 * G
        let x3 = x0 - 1 + 3 * G, y3 = y0 - 1 + 3 * G, z3 = z0 - 1 + 3 * G
        let ii = i & 255, jj = j & 255, kk = k & 255
        var n = 0.0
        var t0 = 0.6 - x0 * x0 - y0 * y0 - z0 * z0
        if t0 > 0 { let g = pm12[ii + perm[jj + perm[kk]]] * 3; t0 *= t0; n += t0 * t0 * (Double(G3[g]) * x0 + Double(G3[g + 1]) * y0 + Double(G3[g + 2]) * z0) }
        var t1 = 0.6 - x1 * x1 - y1 * y1 - z1 * z1
        if t1 > 0 { let g = pm12[ii + i1 + perm[jj + j1 + perm[kk + k1]]] * 3; t1 *= t1; n += t1 * t1 * (Double(G3[g]) * x1 + Double(G3[g + 1]) * y1 + Double(G3[g + 2]) * z1) }
        var t2 = 0.6 - x2 * x2 - y2 * y2 - z2 * z2
        if t2 > 0 { let g = pm12[ii + i2 + perm[jj + j2 + perm[kk + k2]]] * 3; t2 *= t2; n += t2 * t2 * (Double(G3[g]) * x2 + Double(G3[g + 1]) * y2 + Double(G3[g + 2]) * z2) }
        var t3 = 0.6 - x3 * x3 - y3 * y3 - z3 * z3
        if t3 > 0 { let g = pm12[ii + 1 + perm[jj + 1 + perm[kk + 1]]] * 3; t3 *= t3; n += t3 * t3 * (Double(G3[g]) * x3 + Double(G3[g + 1]) * y3 + Double(G3[g + 2]) * z3) }
        return 32 * n
    }
}

// ── sprites (engine.ts): glows are drawn directly as radial-gradient circles ───────────────────────
/// A soft round glow (core + falloff), `size` points across, at `alpha` (desktop `glowSprite` + drawImage).
private func glow(_ g: GraphicsContext, _ c: Hsl, _ cx: Double, _ cy: Double, _ size: Double, _ alpha: Double, _ core: Double = 0.18, _ hot: Double = 30) {
    if alpha <= 0.002 || size <= 0 { return }
    let a = min(1.0, alpha)
    let grad = Gradient(stops: [
        Gradient.Stop(color: shade(c, hot, a, -20), location: 0),
        Gradient.Stop(color: shade(c, 8, 0.85 * a), location: CGFloat(core)),
        Gradient.Stop(color: shade(c, 0, 0.22 * a), location: CGFloat(min(0.95, core * 2.6))),
        Gradient.Stop(color: shade(c, 0, 0), location: 1),
    ])
    g.fill(Path(ellipseIn: CGRect(x: cx - size / 2, y: cy - size / 2, width: size, height: size)),
           with: .radialGradient(grad, center: CGPoint(x: cx, y: cy), startRadius: 0, endRadius: size / 2))
}
private func fxLine(_ g: GraphicsContext, _ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double, _ col: Color, _ w: Double, _ cap: CGLineCap = .butt) {
    var p = Path(); p.move(to: CGPoint(x: x1, y: y1)); p.addLine(to: CGPoint(x: x2, y: y2))
    g.stroke(p, with: .color(col), style: StrokeStyle(lineWidth: CGFloat(w), lineCap: cap, lineJoin: .round))
}
private func fxCircleStroke(_ g: GraphicsContext, _ cx: Double, _ cy: Double, _ r: Double, _ col: Color, _ w: Double) {
    g.stroke(Path(ellipseIn: CGRect(x: cx - r, y: cy - r, width: 2 * r, height: 2 * r)), with: .color(col), style: StrokeStyle(lineWidth: CGFloat(w)))
}
private func fxDisc(_ g: GraphicsContext, _ cx: Double, _ cy: Double, _ r: Double, _ col: Color) {
    g.fill(Path(ellipseIn: CGRect(x: cx - r, y: cy - r, width: 2 * r, height: 2 * r)), with: .color(col))
}
/// A polyline arc, degrees clockwise from 3 o'clock (Compose / Canvas `drawArc` orientation).
private func polyArc(_ cx: Double, _ cy: Double, _ r: Double, _ d0: Double, _ d1: Double) -> Path {
    var p = Path()
    let n = 12
    for i in 0...n { let a = (d0 + (d1 - d0) * Double(i) / Double(n)) * Double.pi / 180; let pt = CGPoint(x: cx + r * cos(a), y: cy + r * sin(a)); if i == 0 { p.move(to: pt) } else { p.addLine(to: pt) } }
    return p
}
private func whiteA(_ a: Double) -> Color { Color.white.opacity(a) }

// ── Bubbles ──────────────────────────────────────────────────────────────────────────────────────
private final class Bubbles: FxProgram {
    override var stock: String { "#7FE9DA" }
    final class B { var x: Double, y: Double; let r: Double, v: Double, ph: Double, wob: Double, f: Double
        init(_ x: Double, _ y: Double, _ r: Double, _ v: Double, _ ph: Double, _ wob: Double, _ f: Double) { self.x = x; self.y = y; self.r = r; self.v = v; self.ph = ph; self.wob = wob; self.f = f } }
    var bs: [B] = []
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = fxCount(env, env.opts.lvl("n", 8, 14, 22))
        bs = (0..<n).map { _ -> B in
            let r = 1.6 + rand() * rand() * 6
            return B(rand() * env.w, rand() * env.h, r, 14 + r * 6, rand() * TAU, 2 + r * 0.9, 1.2 + rand() * 1.4)
        }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        for b in bs { b.y -= b.v * dt; if b.y < -b.r * 2 { b.y = env.h + b.r * 2 + mod(b.ph, 1) * 30; b.x = mod(b.x + 97.3, env.w) } }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        for b in bs {
            let x = b.x + sin(t * b.f + b.ph) * b.wob, fade = min(1.0, (b.y + b.r) / 40)
            if fade <= 0 { continue }
            fxDisc(g, x, b.y, b.r, shade(env.tint, 10, 0.06 * fade))
            fxCircleStroke(g, x, b.y, b.r, shade(env.tint, 12, 0.6 * fade), max(0.7, b.r * 0.16))
            let rr = b.r * 0.62
            g.stroke(polyArc(x, b.y, rr, 180 * 1.1, 180 * 1.1 + 180 * 0.35), with: .color(whiteA(0.75 * fade)), style: StrokeStyle(lineWidth: CGFloat(max(0.6, b.r * 0.18)), lineCap: .butt))
        }
    }
}

// ── Glimmer ──────────────────────────────────────────────────────────────────────────────────────
private final class Glimmer: FxProgram {
    override var stock: String { "#DCEBFF" }
    final class G { var x: Double, y: Double; let period: Double, off: Double, size: Double; var cycle: Int
        init(_ x: Double, _ y: Double, _ period: Double, _ off: Double, _ size: Double) { self.x = x; self.y = y; self.period = period; self.off = off; self.size = size; cycle = -1 } }
    var gs: [G] = []; var rand: (() -> Double)?
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        self.rand = rand
        let n = fxCount(env, env.opts.lvl("n", 7, 12, 20))
        gs = (0..<n).map { _ in G(rand() * env.w, rand() * env.h, 2.6 + rand() * 2.4, rand() * 5, 5 + rand() * 7) }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        guard let rand = rand else { return }
        for p in gs {
            let c = Int(((t + p.off) / p.period).rounded(.down))
            if c != p.cycle { if p.cycle != -1 { p.x = rand() * env.w; p.y = rand() * env.h }; p.cycle = c }
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        for p in gs {
            let u = (t + p.off) / p.period, c = u.rounded(.down)
            let k = pow(sin(Double.pi * (u - c)), 3)
            if k < 0.01 { continue }
            let l = p.size * (0.4 + k)
            glow(g, env.tint, p.x, p.y, l * 2, k * 0.85, 0.12, 34)
            let col = Color(.sRGB, red: 1, green: 1, blue: 1, opacity: 230.0 / 255 * k * 0.85)
            fxLine(g, p.x - l, p.y, p.x + l, p.y, col, 0.9, .round); fxLine(g, p.x, p.y - l * 1.3, p.x, p.y + l * 1.3, col, 0.9, .round)
        }
    }
}

// ── Plankton ─────────────────────────────────────────────────────────────────────────────────────
private final class Plankton: FxProgram {
    override var stock: String { "#9FF3E6" }
    final class M { var x: Double, y: Double; let z: Double, ph: Double, f: Double
        init(_ x: Double, _ y: Double, _ z: Double, _ ph: Double, _ f: Double) { self.x = x; self.y = y; self.z = z; self.ph = ph; self.f = f } }
    var ms: [M] = []; let n3 = Noise3(11)
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = fxCount(env, env.opts.lvl("n", 30, 54, 90))
        ms = (0..<n).map { _ in M(rand() * env.w, rand() * env.h, 0.25 + rand() * 0.75, rand() * TAU, 0.6 + rand() * 1.8) }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        for m in ms {
            let a = n3(m.x * 0.006, m.y * 0.006, t * 0.04) * Double.pi
            m.x = fxWrap(m.x + cos(a) * 7 * m.z * dt, -6, env.w + 6)
            m.y = fxWrap(m.y + (sin(a) * 5 - 5 - 7 * m.z) * dt, -6, env.h + 6)
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        for m in ms {
            let tw = 0.45 + 0.55 * (0.5 + 0.5 * sin(t * m.f + m.ph)), sz = 2.5 + m.z * 6
            glow(g, env.tint, m.x, m.y, sz, tw * (0.25 + 0.75 * m.z), 0.16, 30)
        }
    }
}

// ── Sonar ────────────────────────────────────────────────────────────────────────────────────────
private final class Sonar: FxProgram {
    override var stock: String { "#25E0C8" }
    final class C { let x: Double, y: Double; var flare: Double; var last: Int
        init(_ x: Double, _ y: Double) { self.x = x; self.y = y; flare = 0; last = -1 } }
    var cs: [C] = []
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        for _ in 0..<7 {
            let a = rand() * TAU, d = env.ar + 40 + rand() * max(env.w, env.h) * 0.55
            let x = env.ax + cos(a) * d, y = env.ay + sin(a) * d
            if x > 8 && x < env.w - 8 && y > 8 && y < env.h - 8 { cs.append(C(x, y)) }
        }
    }
    private func periodOf(_ env: FxEnv) -> Double { env.opts.lvl("s", 4.2, 3.0, 2.1) }
    private func reachOf(_ env: FxEnv) -> Double { hypot(max(env.ax, env.w - env.ax), max(env.ay, env.h - env.ay)) }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        let p = periodOf(env), life = 2.4 * p, reach = reachOf(env)
        var k = Int(((t - life) / p).rounded(.down))
        let kEnd = Int((t / p).rounded(.down))
        while k <= kEnd {
            let age = t - Double(k) * p
            if age >= 0 && age <= life {
                let rad = env.ar + 4 + pow(age / life, 0.8) * reach
                for c in cs where c.last != k && abs(hypot(c.x - env.ax, c.y - env.ay) - rad) < 7 { c.flare = 1; c.last = k }
            }
            k += 1
        }
        for c in cs { c.flare *= exp(-dt * 1.4) }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        let p = periodOf(env), life = 2.4 * p, reach = reachOf(env)
        var k = Int(((t - life) / p).rounded(.down))
        let kEnd = Int((t / p).rounded(.down))
        while k <= kEnd {
            let age = t - Double(k) * p
            if age >= 0 && age <= life {
                let u = age / life, rad = env.ar + 4 + pow(u, 0.8) * reach, a = pow(1 - u, 1.7)
                fxCircleStroke(g, env.ax, env.ay, rad - 4, shade(env.tint, 6, 0.16 * a), 9)
                fxCircleStroke(g, env.ax, env.ay, rad, shade(env.tint, 14, 0.55 * a), 1.3)
            }
            k += 1
        }
        for c in cs where c.flare >= 0.02 { glow(g, env.tint, c.x, c.y, 18, c.flare, 0.14, 34) }
    }
}

// ── Current ──────────────────────────────────────────────────────────────────────────────────────
private final class Current: FxProgram {
    override var stock: String { "#7FB8FF" }
    override var preroll: Double { 3.0 }
    static let TRAIL = 44
    final class Th { var x: Double, y: Double; let z: Double; var hx: [Double], hy: [Double]; var head = 0, len = 0
        init(_ x: Double, _ y: Double, _ z: Double) { self.x = x; self.y = y; self.z = z; hx = [Double](repeating: x, count: Current.TRAIL); hy = [Double](repeating: y, count: Current.TRAIL) } }
    var ts: [Th] = []; let n3 = Noise3(23); var acc = 0.0; var rand: (() -> Double)?
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        self.rand = rand
        let n = fxCount(env, env.opts.lvl("n", 18, 28, 42))
        ts = (0..<n).map { _ -> Th in let x = rand() * env.w; let y = rand() * env.h; return Th(x, y, 0.35 + rand() * 0.65) }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        guard let rand = rand else { return }
        let TRAIL = Current.TRAIL
        let spd = env.opts.lvl("s", 13, 19, 29)
        acc += dt
        let sample = acc >= 1.0 / 30
        if sample { acc = 0 }
        for p in ts {
            let a = n3(p.x * 0.0032, p.y * 0.0042, t * 0.03) * 1.7 + 0.25 * sin(p.y * 0.02 + t * 0.2)
            p.x += (cos(a) * 0.75 + 0.35) * spd * (0.5 + p.z) * dt
            p.y += sin(a) * spd * 0.8 * (0.5 + p.z) * dt
            if p.x > env.w + 20 || p.y < -20 || p.y > env.h + 20 {
                p.x = -10; p.y = rand() * env.h
                for i in 0..<TRAIL { p.hx[i] = p.x; p.hy[i] = p.y }
                p.len = 0
            }
            if sample { p.head = (p.head + 1) % TRAIL; p.hx[p.head] = p.x; p.hy[p.head] = p.y; p.len = min(TRAIL, p.len + 1) }
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        let TRAIL = Current.TRAIL
        for p in ts where p.len >= 3 { glow(g, env.tint, p.x, p.y, 5, 0.4 * p.z, 0.16, 30) }
        let SEG = 4
        for seg in 0..<SEG {
            var path = Path()
            for p in ts {
                if p.len < 3 { continue }
                let from = (p.len - 1) * seg / SEG, to = (p.len - 1) * (seg + 1) / SEG
                if from > to { continue }
                for i in from...to {
                    let idx = (p.head - (p.len - 1) + i + TRAIL * 2) % TRAIL
                    let pt = CGPoint(x: p.hx[idx], y: p.hy[idx])
                    if i == from { path.move(to: pt) } else { path.addLine(to: pt) }
                }
            }
            g.stroke(path, with: .color(shade(env.tint, 14, 0.05 + Double(seg) * 0.1)), style: StrokeStyle(lineWidth: CGFloat(0.7 + Double(seg) * 0.3), lineCap: .butt, lineJoin: .round))
        }
    }
}

// ── God rays (desktop lowRes .33 + blur 3 -> one blurred additive layer) ───────────────────────────
private final class GodRays: FxProgram {
    override var stock: String { "#CDEBFF" }
    override var fps: Int { 30 }
    final class Ray { let x0: Double, w0: Double, k: Double; var x: Double
        init(_ x0: Double, _ w0: Double, _ k: Double) { self.x0 = x0; self.w0 = w0; self.k = k; x = x0 } }
    final class Dust { var x: Double, y: Double; let z: Double
        init(_ x: Double, _ y: Double, _ z: Double) { self.x = x; self.y = y; self.z = z } }
    var rays: [Ray] = [], dust: [Dust] = []; let n3 = Noise3(5); var ang = 0.3; var I = [Double](repeating: 0, count: 9)
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = 9
        rays = (0..<n).map { i -> Ray in
            let x0 = -env.w * 0.3 + (Double(i) + 0.5 + (rand() - 0.5) * 0.7) * (env.w * 1.2 / Double(n))
            return Ray(x0, 6 + pow(rand(), 1.5) * 34, Double(i) * 13.7)
        }
        dust = (0..<fxCount(env, 70)).map { _ in Dust(rand() * env.w, rand() * env.h, 0.3 + rand() * 0.7) }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        let drift = env.opts.lvl("s", 0.5, 1.0, 1.7)
        ang = 0.3 + 0.045 * sin(t * 0.055 * drift) + 0.02 * n3(0, 0, t * 0.05 * drift)
        for (i, r) in rays.enumerated() { I[i] = max(0, 0.3 + 0.7 * n3(r.k, 0.5, t * 0.08 * drift)); r.x = r.x0 + 9 * sin(t * 0.045 * drift + r.k) }
        for d in dust {
            d.x = fxWrap(d.x + (n3(d.x * 0.01, d.y * 0.01, t * 0.1) * 6 + 2) * d.z * dt, -4, env.w + 4)
            d.y = fxWrap(d.y + (n3(d.y * 0.01, d.x * 0.01, 9 + t * 0.1) * 5 + 3) * d.z * dt, -4, env.h + 4)
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        let gain = env.opts.lvl("i", 0.65, 1.0, 1.4), tn = tan(ang), l = env.h * 1.1
        let I = self.I, rays = self.rays
        var gg = g
        // Soft by construction: desktop renders this at a third of the resolution and blurs it.
        gg.drawLayer { lc in
            if !env.cheap { lc.addFilter(.blur(radius: 9)) }
            lc.blendMode = .plusLighter
            lc.fill(Path(CGRect(x: 0, y: 0, width: env.w, height: env.h * 0.7)),
                    with: .radialGradient(Gradient(stops: [
                        Gradient.Stop(color: shade(env.tint, 26, 0.34 * gain), location: 0),
                        Gradient.Stop(color: shade(env.tint, 10, 0.08 * gain), location: 0.4),
                        Gradient.Stop(color: shade(env.tint, 0, 0), location: 1)]),
                        center: CGPoint(x: env.w * 0.12, y: -20), startRadius: 0, endRadius: env.w * 0.75))
            // Cheap: each shaft as three nested widths at a third of the light each, a soft edge without the blur pass.
            let widths: [Double] = env.cheap ? [1.35, 1.0, 0.65] : [1.0]
            var sl = lc
            if env.cheap { sl.opacity = 1.0 / 3 }
            for (i, r) in rays.enumerated() { for k in widths {
                let ii = I[i]
                let wt = r.w0 * k, wb = r.w0 * 2.4 * k
                var path = Path()
                path.move(to: CGPoint(x: r.x - wt / 2, y: -10)); path.addLine(to: CGPoint(x: r.x + wt / 2, y: -10))
                path.addLine(to: CGPoint(x: r.x + tn * l + wb / 2, y: l)); path.addLine(to: CGPoint(x: r.x + tn * l - wb / 2, y: l)); path.closeSubpath()
                sl.fill(path, with: .linearGradient(Gradient(stops: [
                    Gradient.Stop(color: shade(env.tint, 24, 0.7 * ii * gain), location: 0),
                    Gradient.Stop(color: shade(env.tint, 14, 0.36 * ii * gain), location: 0.25),
                    Gradient.Stop(color: shade(env.tint, 4, 0.1 * ii * gain), location: 0.6),
                    Gradient.Stop(color: shade(env.tint, 0, 0), location: 1)]),
                    startPoint: CGPoint(x: 0, y: 0), endPoint: CGPoint(x: 0, y: l)))
            } }
        }
        // Dust caught in the shafts (drawn sharp, after the blur).
        for d in dust {
            var lit = 0.0
            for (i, r) in rays.enumerated() {
                let cx = r.x + tn * (d.y + 10), half = (r.w0 + r.w0 * 1.4 * (d.y / env.h)) / 2 + 3, q = 1 - abs(d.x - cx) / half
                if q > 0 { lit += q * I[i] }
            }
            let a = min(1.0, lit * 1.4) * (1 - (d.y / env.h) * 0.6) * d.z
            if a < 0.03 { continue }
            glow(g, env.tint, d.x, d.y, 2 + d.z * 3.5, a, 0.2, 34)
        }
    }
}

// ── Keepsake rain ────────────────────────────────────────────────────────────────────────────────
private final class KeepsakeRain: FxProgram {
    override var stock: String { "#25E0C8" }
    override var normalBlend: Bool { true }
    final class D { var x: Double, y: Double; let z: Double; var rot: Double; let vr: Double, ph: Double
        init(_ x: Double, _ y: Double, _ z: Double, _ rot: Double, _ vr: Double, _ ph: Double) { self.x = x; self.y = y; self.z = z; self.rot = rot; self.vr = vr; self.ph = ph } }
    var ds: [D] = []; var spr: Image?
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = fxCount(env, env.opts.lvl("n", 6, 10, 16))
        if let im = env.image, im.size.width > 0, im.size.height > 0 {
            let s: CGFloat = 64, round = env.imageRound
            let ui = UIGraphicsImageRenderer(size: CGSize(width: s, height: s)).image { rc in
                let c = rc.cgContext
                if round { c.addEllipse(in: CGRect(x: 1, y: 1, width: s - 2, height: s - 2)); c.clip() }
                let iw = im.size.width, ih = im.size.height
                let sc = round ? max(s / iw, s / ih) : min(s / iw, s / ih)
                im.draw(in: CGRect(x: (s - iw * sc) / 2, y: (s - ih * sc) / 2, width: iw * sc, height: ih * sc))
                if round {
                    c.setStrokeColor(UIColor(white: 1, alpha: 140.0 / 255).cgColor); c.setLineWidth(2)
                    c.strokeEllipse(in: CGRect(x: 1, y: 1, width: s - 2, height: s - 2))
                }
            }
            spr = Image(uiImage: ui)
        }
        ds = (0..<n).map { _ in D(rand() * env.w, rand() * env.h, 0.45 + rand() * 0.55, (rand() - 0.5) * 0.8, (rand() - 0.5) * 0.6, rand() * TAU) }
    }
    private func sizeOf(_ d: D) -> Double { (spr != nil ? 14.0 : 8.0) + d.z * (spr != nil ? 14.0 : 8.0) }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        let v = env.opts.lvl("s", 12, 20, 32)
        for d in ds {
            d.y += v * (0.55 + d.z * 0.7) * dt; d.rot += d.vr * dt
            let size = sizeOf(d)
            if d.y > env.h + size { d.y = -size; d.x = mod(d.x + 131.7, env.w) }
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        for d in ds {
            let size = sizeOf(d), x = d.x + sin(t * 0.7 + d.ph) * 10 * d.z
            let below = d.y - (env.ay + env.ar), quiet = below <= 0 ? 1.0 : max(0.32, 1 - below / 70)
            let edge = min(1.0, min((env.h + size - d.y) / 40, (d.y + size) / 30)) * quiet
            glow(g, env.tint, x, d.y, size * 2, 0.35 * edge * d.z, 0.1, 20)
            let a = (0.55 + 0.4 * d.z) * edge
            if let s = spr {
                var c = g
                c.opacity = c.opacity * max(0, min(1, a))
                c.translateBy(x: x, y: d.y); c.rotate(by: .radians(d.rot + sin(t * 0.9 + d.ph) * 0.2))
                c.draw(s, in: CGRect(x: -size / 2, y: -size / 2, width: size, height: size))
            } else {
                glow(g, env.tint, x, d.y, size, a, 0.22, 36)
            }
        }
    }
}

// ── Confetti ─────────────────────────────────────────────────────────────────────────────────────
private let CONFETTI = ["#25E0C8", "#5E8EE0", "#FFC94D", "#4ADE80", "#FF8FB1", "#FF6B5E", "#B7A4FF"]
private final class Confetti: FxProgram {
    override var stock: String { "#25E0C8" }
    override var normalBlend: Bool { true }
    final class P { var x: Double, y: Double; let w: Double, h: Double, c: Int, v: Double, ph: Double, f: Double; var rot: Double; let spin: Double
        init(_ x: Double, _ y: Double, _ w: Double, _ h: Double, _ c: Int, _ v: Double, _ ph: Double, _ f: Double, _ rot: Double, _ spin: Double) {
            self.x = x; self.y = y; self.w = w; self.h = h; self.c = c; self.v = v; self.ph = ph; self.f = f; self.rot = rot; self.spin = spin } }
    var ps: [P] = []
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = fxCount(env, env.opts.lvl("n", 16, 28, 44))
        ps = (0..<n).map { i in P(rand() * env.w, rand() * env.h, 4 + rand() * 3, 7 + rand() * 4, i % CONFETTI.count, 22 + rand() * 18, rand() * TAU, 2 + rand() * 3, rand() * TAU, (rand() - 0.5) * 3) }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        for p in ps {
            p.y += p.v * dt; p.x += sin(t * 1.3 + p.ph) * 18 * dt; p.rot += p.spin * dt
            if p.y > env.h + 12 { p.y = -12; p.x = mod(p.x + 89.1, env.w) }
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        for p in ps {
            let flip = cos(t * p.f + p.ph)
            var c = g
            c.translateBy(x: p.x, y: p.y); c.rotate(by: .radians(p.rot)); c.scaleBy(x: 1, y: max(0.08, abs(flip)))
            let col = flip > 0 ? hexC(CONFETTI[p.c]).opacity(0.85) : shade(hexToHsl(CONFETTI[p.c]), 18, 0.85, -25)
            c.fill(Path(CGRect(x: -p.w / 2, y: -p.h / 2, width: p.w, height: p.h)), with: .color(col))
        }
    }
}

// ── Bioluminescence ──────────────────────────────────────────────────────────────────────────────
private final class Bioluminescence: FxProgram {
    override var stock: String { "#5EF2FF" }
    final class L { var x: Double, y: Double; let s: Double; var e: Double; var wave: Int
        init(_ x: Double, _ y: Double, _ s: Double) { self.x = x; self.y = y; self.s = s; e = 0.1; wave = -1 } }
    var ls: [L] = []; let n3 = Noise3(77)
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = fxCount(env, env.opts.lvl("n", 22, 38, 60))
        ls = (0..<n).map { _ in L(rand() * env.w, rand() * env.h, 0.6 + rand() * 0.8) }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        let W = 4.6, k = Int((t / W).rounded(.down)), age = t - Double(k) * W
        let a = mod(sin(Double(k) * 12.9898) * 43758.5453, 1), ang = abs(a) * TAU
        let ox = env.w / 2 + cos(ang) * env.w * 0.75, oy = env.h / 2 + sin(ang) * env.h * 0.6, front = age * 150
        for l in ls {
            l.x = fxWrap(l.x + n3(l.x * 0.01, l.y * 0.01, t * 0.05) * 4 * dt, 0, env.w)
            l.y = fxWrap(l.y + n3(l.y * 0.01, 50 + l.x * 0.01, t * 0.05) * 4 * dt, 0, env.h)
            if l.wave != k && abs(hypot(l.x - ox, l.y - oy) - front) < 10 { l.e = 1; l.wave = k }
            l.e = max(0.14 + 0.06 * sin(t * 2 + l.x), l.e * exp(-dt * 0.75))
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        for l in ls { let sz = (7 + 16 * l.e) * l.s; glow(g, env.tint, l.x, l.y, sz, min(1.0, l.e * 1.1), 0.12, 34) }
    }
}

// ── Abyss snow ───────────────────────────────────────────────────────────────────────────────────
private final class AbyssSnow: FxProgram {
    override var stock: String { "#DCE8FF" }
    final class F { var x: Double, y: Double; let z: Double, ph: Double
        init(_ x: Double, _ y: Double, _ z: Double, _ ph: Double) { self.x = x; self.y = y; self.z = z; self.ph = ph } }
    var fs: [F] = []; let n3 = Noise3(31)
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = fxCount(env, env.opts.lvl("n", 30, 50, 80))
        fs = (0..<n).map { _ in F(rand() * env.w, rand() * env.h, 0.2 + rand() * 0.8, rand() * TAU) }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        let v = env.opts.lvl("s", 0.6, 1.0, 1.5)
        for fl in fs {
            fl.y += (5 + 15 * fl.z) * v * dt
            fl.x += n3(fl.x * 0.01, fl.y * 0.01, t * 0.06) * 6 * fl.z * dt
            if fl.y > env.h + 8 { fl.y = -8; fl.x = mod(fl.x + 71.3, env.w) }
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        // The 16x16 "fleck" sprite: a squashed, rotated soft ellipse, scaled to `sz`.
        let grad = Gradient(stops: [
            Gradient.Stop(color: Color(.sRGB, red: 232.0 / 255, green: 240.0 / 255, blue: 1, opacity: 242.0 / 255), location: 0),
            Gradient.Stop(color: Color(.sRGB, red: 220.0 / 255, green: 232.0 / 255, blue: 1, opacity: 128.0 / 255), location: 0.4),
            Gradient.Stop(color: Color(.sRGB, red: 220.0 / 255, green: 232.0 / 255, blue: 1, opacity: 0), location: 1)])
        let shading = GraphicsContext.Shading.radialGradient(grad, center: CGPoint(x: 8, y: 8), startRadius: 0, endRadius: 8)
        let oval = Path(ellipseIn: CGRect(x: 0, y: 2.5, width: 16, height: 11))
        for fl in fs {
            let sz = 2 + fl.z * 5
            var c = g
            c.opacity = c.opacity * (0.18 + 0.55 * fl.z)
            c.translateBy(x: fl.x, y: fl.y); c.rotate(by: .radians(t * 0.6 * (fl.z - 0.5) + fl.ph)); c.scaleBy(x: sz / 16, y: sz / 16)
            c.rotate(by: .radians(0.6))          // the sprite's own tilt, about its centre
            c.translateBy(x: -8, y: -8)          // sprite space (0...16) -> centred
            c.fill(oval, with: shading)
        }
    }
}

// ── Shooting stars ───────────────────────────────────────────────────────────────────────────────
private final class ShootingStars: FxProgram {
    override var stock: String { "#CFE3FF" }
    final class S { let x: Double, y: Double, m: Double, ph: Double, f: Double
        init(_ x: Double, _ y: Double, _ m: Double, _ ph: Double, _ f: Double) { self.x = x; self.y = y; self.m = m; self.ph = ph; self.f = f } }
    var ss: [S] = []
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = fxCount(env, env.opts.lvl("n", 24, 40, 64))
        ss = (0..<n).map { _ in S(rand() * env.w, pow(rand(), 1.6) * (env.banner + 70), rand(), rand() * TAU, 0.8 + rand() * 2) }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        let starC = hexToHsl("#E8F0FF")
        for st in ss {
            let fade = st.y < env.banner ? 1.0 : max(0, 1 - (st.y - env.banner) / 70)
            let tw = 0.45 + 0.55 * (0.5 + 0.5 * sin(t * st.f + st.ph)), sz = 2 + st.m * 3.5
            glow(g, starC, st.x, st.y, sz, tw * fade * (0.35 + 0.65 * st.m), 0.25, 30)
        }
        let P = 3.1, life = 0.95
        var k = Int(((t - life) / P).rounded(.down))
        let kEnd = Int((t / P).rounded(.down))
        while k <= kEnd {
            let kd = Double(k)
            let age = t - kd * P - mod(abs(sin(kd * 7.13)) * 1.4, 1.4)
            if age >= 0 && age <= life {
                let r1 = mod(abs(sin(kd * 3.7) * 1000), 1), r2 = mod(abs(sin(kd * 9.1) * 1000), 1)
                let ang = Double.pi * (0.8 + r2 * 0.12), x0 = env.w * (0.45 + r1 * 0.6), y0 = env.banner * (0.05 + r2 * 0.4)
                let u = age / life, dist = 420 * age
                let hx = x0 + cos(ang) * dist, hy = y0 + sin(ang) * dist
                let len = 80 * sin(Double.pi * min(1.0, u * 1.2)), tx = hx - cos(ang) * len, ty = hy - sin(ang) * len
                let a = sin(Double.pi * u)
                var p = Path(); p.move(to: CGPoint(x: tx, y: ty)); p.addLine(to: CGPoint(x: hx, y: hy))
                g.stroke(p, with: .linearGradient(Gradient(colors: [shade(env.tint, 10, 0), shade(env.tint, 26, 0.95 * a)]), startPoint: CGPoint(x: tx, y: ty), endPoint: CGPoint(x: hx, y: hy)),
                         style: StrokeStyle(lineWidth: 1.6, lineCap: .round, lineJoin: .round))
                glow(g, env.tint, hx, hy, 14, a, 0.16, 36)
            }
            k += 1
        }
    }
}

// ── Aurora (desktop lowRes .36 pixel buffer -> CGImage) ─────────────────────────────────────────
private final class Aurora: FxProgram {
    override var stock: String { "#5CFF9D" }
    override var fps: Int { 30 }
    let lowRes = 0.36, LUT = 64; let n3 = Noise3(99)
    var lut: [[Double]] = []; var base = Hsl(h: 0, s: 0, l: 0)
    var acc: [Double] = [], px: [UInt8] = []
    private func auroraLut(_ b: Hsl, _ layer: Int) -> [Double] {
        let stops: [(Double, Hsl, Double)] = [
            (0.0, b, 0.0),
            (0.06, Hsl(h: b.h, s: b.s, l: min(100, b.l + 18)), 0.95),
            (0.28, Hsl(h: b.h, s: b.s, l: min(100, b.l + 4)), 0.55),
            (0.65, Hsl(h: b.h + (layer == 0 ? 60 : -40), s: b.s, l: b.l), 0.22),
            (1.0, Hsl(h: b.h + (layer == 0 ? 110 : (layer == 1 ? -50 : 70)), s: b.s, l: b.l + 4), 0.0),
        ]
        var out = [Double](repeating: 0, count: LUT * 3)
        for i in 0..<LUT {
            let u = Double(i) / Double(LUT - 1)
            var k = 0
            while k < stops.count - 2 && u > stops[k + 1].0 { k += 1 }
            let (u0, c0, a0) = stops[k], (u1, c1, a1) = stops[k + 1]
            let fr = min(1.0, max(0.0, (u - u0) / (u1 - u0))), r0 = hslToRgb(c0), r1 = hslToRgb(c1), a = a0 + (a1 - a0) * fr
            for ch in 0..<3 { out[i * 3 + ch] = (r0[ch] + (r1[ch] - r0[ch]) * fr) * a }
        }
        return out
    }
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        base = hexToHsl(pickAt(auroraFx, env.opts.int("c", 0)).1)
        lut = (0..<3).map { auroraLut(base, $0) }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        if lut.count < 3 { return }
        let spd = env.opts.lvl("s", 0.55, 1.0, 1.6), gain = env.opts.lvl("i", 0.7, 1.0, 1.35)
        let cw = Int((env.w * lowRes).rounded(.up)), sc = Double(cw) / env.w
        let rows = min(Int((env.h * lowRes).rounded(.up)), Int(((env.banner + 40) * sc).rounded(.up)))
        if cw < 1 || rows < 1 { return }
        if acc.count != cw * rows * 3 { acc = [Double](repeating: 0, count: cw * rows * 3); px = [UInt8](repeating: 0, count: cw * rows * 4) }
        for i in 0..<acc.count { acc[i] = 0 }
        for layer in 0..<3 {
            let lt = lut[layer], ld = Double(layer)
            for p in 0..<cw {
                let x = Double(p) / sc
                let fold = n3(x * 0.005, ld * 7.1, t * 0.04 * spd)
                let yb = env.banner * (0.62 + 0.14 * ld) + 22 * fold + 6 * sin(x * 0.03 + t * 0.4 * spd + ld)
                let hh = (46 + 60 * (0.5 + 0.5 * n3(x * 0.008, ld * 3.3 + 1, t * 0.06 * spd))) * (1 - ld * 0.18)
                let ray = 0.5 + 0.5 * n3(x * 0.035 - t * 0.35 * spd, ld * 11.7, t * 0.12 * spd)
                let b = ray * ray * (1 - ld * 0.2) * gain
                if b < 0.02 { continue }
                let top = max(0, Int(((yb - hh) * sc).rounded(.down))), bot = min(rows - 1, Int(((yb + 2) * sc).rounded(.up)))
                if top > bot { continue }
                let inv = Double(LUT - 1) / (hh * sc), ybs = yb * sc
                for py in top...bot {
                    let li = fxRound((ybs - Double(py)) * inv)
                    if li < 0 || li >= LUT { continue }
                    let o = (py * cw + p) * 3, l3 = li * 3
                    acc[o] += lt[l3] * b; acc[o + 1] += lt[l3 + 1] * b; acc[o + 2] += lt[l3 + 2] * b
                }
            }
        }
        // Accumulated light is premultiplied; over-bright pixels keep their hue (scaled to 255).
        for i in 0..<(cw * rows) {
            let o = i * 3, r = acc[o], gg = acc[o + 1], bb = acc[o + 2]
            let m = max(r, max(gg, bb))
            let q = i * 4
            if m < 1 { px[q] = 0; px[q + 1] = 0; px[q + 2] = 0; px[q + 3] = 0; continue }
            let k = m > 255 ? 255 / m : 1
            px[q] = UInt8(min(255, r * k)); px[q + 1] = UInt8(min(255, gg * k)); px[q + 2] = UInt8(min(255, bb * k)); px[q + 3] = UInt8(min(255, m))
        }
        if let provider = CGDataProvider(data: Data(px) as CFData),
           let img = CGImage(width: cw, height: rows, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: cw * 4, space: CGColorSpaceCreateDeviceRGB(),
                             bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue), provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent) {
            g.draw(Image(decorative: img, scale: 1).interpolation(.high), in: CGRect(x: 0, y: 0, width: Double(cw) / sc, height: Double(rows) / sc))
        }
        var add = g
        add.blendMode = .plusLighter
        add.fill(Path(CGRect(x: 0, y: env.banner * 0.6, width: env.w, height: env.banner + 120 - env.banner * 0.6)),
                 with: .linearGradient(Gradient(colors: [shade(base, 0, 0.16 * gain), shade(base, 0, 0)]), startPoint: CGPoint(x: 0, y: env.banner * 0.6), endPoint: CGPoint(x: 0, y: env.banner + 120)))
    }
}

// ── Shoal ────────────────────────────────────────────────────────────────────────────────────────
private final class Shoal: FxProgram {
    override var stock: String { "#BFE9FF" }
    override var preroll: Double { 3.0 }
    final class Fi { var x: Double, y: Double, vx: Double, vy: Double; let ph: Double
        init(_ x: Double, _ y: Double, _ vx: Double, _ vy: Double, _ ph: Double) { self.x = x; self.y = y; self.vx = vx; self.vy = vy; self.ph = ph } }
    var fs: [Fi] = []; let n3 = Noise3(42)
    private func target(_ env: FxEnv, _ t: Double) -> (Double, Double) {
        let a = t * 0.26 + 0.5 * sin(t * 0.07), k = 1 + 0.12 * sin(t * 0.13)
        let rx = min(max(env.ar + 40, env.w * 0.36), env.w * 0.42) * k
        let ry = min(max(env.ar + 40, min(env.h * 0.28, 130.0)), env.h * 0.4) * k
        return (env.ax + rx * cos(a), env.ay + min(30.0, env.h * 0.1) + ry * sin(a))
    }
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = fxCount(env, env.opts.lvl("n", 26, 42, 64))
        let (tx, ty) = target(env, 0)
        fs = (0..<n).map { _ -> Fi in let a = rand() * TAU; let d = rand() * 34; return Fi(tx + cos(a) * d, ty + sin(a) * d * 0.6, 60, 0, rand() * TAU) }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        let (tx, ty) = target(env, t)
        for fi in fs {
            var cx = 0.0, cy = 0.0, avx = 0.0, avy = 0.0, sx = 0.0, sy = 0.0, nb = 0
            for o in fs {
                if o === fi { continue }
                let dx = o.x - fi.x, dy = o.y - fi.y, d2 = dx * dx + dy * dy
                if d2 < 2500 {
                    cx += o.x; cy += o.y; avx += o.vx; avy += o.vy; nb += 1
                    if d2 < 196 { sx -= dx / (d2 + 1); sy -= dy / (d2 + 1) }
                }
            }
            var fx = 0.0, fy = 0.0
            if nb > 0 {
                let nbd = Double(nb)
                fx += (cx / nbd - fi.x) * 0.9 + (avx / nbd - fi.vx) * 1.4
                fy += (cy / nbd - fi.y) * 0.9 + (avy / nbd - fi.vy) * 1.4
            }
            fx += sx * 1300; fy += sy * 1300
            let dx = tx - fi.x, dy = ty - fi.y, d0 = hypot(dx, dy), d = d0 != 0 ? d0 : 1
            let want = min(80.0, 18 + d * 1.6)
            fx += ((dx / d) * want - fi.vx) * 2.2; fy += ((dy / d) * want - fi.vy) * 2.2
            let ax = fi.x - env.ax, ay = fi.y - env.ay, da0 = hypot(ax, ay), da = da0 != 0 ? da0 : 1
            if env.h >= 200 && da < env.ar + 16 { fx += (ax / da) * 260; fy += (ay / da) * 260 }
            let w = n3(fi.x * 0.012, fi.y * 0.012, t * 0.25) * 30
            fx += cos(fi.ph) * w; fy += sin(fi.ph) * w
            fi.vx += fx * dt; fi.vy += fy * dt
            let sp0 = hypot(fi.vx, fi.vy), sp = sp0 != 0 ? sp0 : 1, cl = max(26.0, min(80.0, sp))
            fi.vx = (fi.vx / sp) * cl; fi.vy = (fi.vy / sp) * cl
            fi.x += fi.vx * dt; fi.y += fi.vy * dt
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        // The 18x8 fish sprite, drawn into (-10, -3.6, 15, 6.6) of each fish's frame.
        var fish = Path()
        fish.move(to: CGPoint(x: 17, y: 4)); fish.addQuadCurve(to: CGPoint(x: 5, y: 2.6), control: CGPoint(x: 12, y: 0.6))
        fish.addLine(to: CGPoint(x: 0.5, y: 0.5)); fish.addLine(to: CGPoint(x: 2.4, y: 4)); fish.addLine(to: CGPoint(x: 0.5, y: 7.5))
        fish.addLine(to: CGPoint(x: 5, y: 5.4)); fish.addQuadCurve(to: CGPoint(x: 17, y: 4), control: CGPoint(x: 12, y: 7.4))
        let stripe = Path(CGRect(x: 8, y: 3.4, width: 7, height: 1.0))
        let body = shade(env.tint, 14), band = Color(.sRGB, red: 1, green: 1, blue: 1, opacity: 179.0 / 255)
        for fi in fs {
            let a = atan2(fi.vy, fi.vx), flash = pow(abs(cos(a - t * 0.15 - 0.6)), 8)
            var c = g
            c.opacity = c.opacity * min(1, 0.46 + 0.54 * flash)
            c.translateBy(x: fi.x, y: fi.y); c.rotate(by: .radians(a))
            c.translateBy(x: -10, y: -3.6); c.scaleBy(x: 15.0 / 18.0, y: 6.6 / 8.0)
            c.fill(fish, with: .color(body)); c.fill(stripe, with: .color(band))
        }
    }
}

// ── Harmonograph ─────────────────────────────────────────────────────────────────────────────────
private final class Harmonograph: FxProgram {
    override var stock: String { "#B9A6FF" }
    override var fps: Int { 30 }
    let N = 540; var pts: [CGPoint] = []; var ph: [Double] = []
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        ph = (0..<4).map { _ in rand() * TAU }
        pts = [CGPoint](repeating: .zero, count: N + 1)
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        if ph.count < 4 { return }
        let intervals: [(Double, Double)] = [(3, 2), (4, 3), (2, 1)]
        let iv = intervals[max(0, min(2, env.opts.int("p", 0)))], a = iv.0, b = iv.1
        let drift = env.opts.lvl("s", 0.55, 1.0, 1.7), tiny = env.h < 200
        let cx = tiny ? env.w / 2 : env.w * 0.56, cy = tiny ? env.h / 2 : env.banner * 0.52
        let ax = tiny ? env.w * 0.42 : min(150.0, env.w * 0.36), ay = tiny ? env.h * 0.4 : min(70.0, env.banner * 0.42)
        let grad = Shade.linearGradient(Gradient(stops: [
            Gradient.Stop(color: shade(env.tint, 12, 1, 6), location: 0),
            Gradient.Stop(color: shade(env.tint, 4, 0.8, 6), location: 0.55),
            Gradient.Stop(color: shade(env.tint, 0, 0.18), location: 1)]),
            startPoint: CGPoint(x: 0, y: cy - ay), endPoint: CGPoint(x: 0, y: cy + ay * 1.6))
        func trace(_ tt: Double) -> Path {
            for i in 0...N {
                let s = Double(i) / Double(N) * TAU
                pts[i] = CGPoint(x: cx + ax * (0.72 * sin(a * s + ph[0] + tt * 0.11) + 0.28 * sin(b * s + ph[1] - tt * 0.053)),
                                 y: cy + ay * (0.72 * sin(b * s + ph[2] + tt * 0.071) + 0.28 * sin(a * s + ph[3] + tt * 0.037)))
            }
            var p = Path(); p.move(to: pts[0]); for i in 1...N { p.addLine(to: pts[i]) }
            return p
        }
        func stroke(_ p: Path, _ alpha: Double, _ w: Double) {
            var c = g; c.opacity = c.opacity * alpha
            c.stroke(p, with: grad, style: StrokeStyle(lineWidth: CGFloat(w), lineCap: .round, lineJoin: .round))
        }
        let lags: [(Double, Double)] = [(3.2, 0.16), (1.6, 0.3)]
        for (lag, alpha) in lags { stroke(trace(t * drift - lag * drift), alpha, 0.8) }
        let main = trace(t * drift)
        stroke(main, 0.14, 4.0); stroke(main, 0.62, 1.0)
        let head = mod(t * 0.07, 1) * Double(N), TR = 48, RUNS = 8, per = TR / RUNS
        let pc = shade(env.tint, 30, 1, -30)
        for r in 0..<RUNS {
            var p = Path()
            for k in 0...per {
                let i = Int((head - Double(TR) + Double(r * per + k)).rounded(.down)), j = ((i % N) + N) % N
                if k == 0 { p.move(to: pts[j]) } else { p.addLine(to: pts[j]) }
            }
            let f = (Double(r) + 1) / Double(RUNS)
            var c = g; c.opacity = c.opacity * f * 0.9
            c.stroke(p, with: .color(pc), style: StrokeStyle(lineWidth: CGFloat(0.6 + f * 1.6), lineCap: .round, lineJoin: .round))
        }
        let j = ((Int(head.rounded(.down)) % N) + N) % N
        glow(g, env.tint, Double(pts[j].x), Double(pts[j].y), 18, 0.95, 0.12, 36)
    }
}

// ── Web of trust ─────────────────────────────────────────────────────────────────────────────────
private final class WebOfTrust: FxProgram {
    override var stock: String { "#25E0C8" }
    final class Nd { let hx: Double, hy: Double; var x: Double, y: Double, flare: Double
        init(_ x: Double, _ y: Double) { hx = x; hy = y; self.x = x; self.y = y; flare = 0 } }
    final class Pu { let a: Int, b: Int; var u: Double
        init(_ a: Int, _ b: Int) { self.a = a; self.b = b; u = 0 } }
    var ns: [Nd] = [], ps: [Pu] = []; let n3 = Noise3(3); var next = 0.4; var rand: (() -> Double)?
    var edges: [[Double]] = []
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        self.rand = rand
        let n = fxCount(env, env.opts.lvl("n", 13, 20, 30))
        var i = 0
        while i < n * 4 && ns.count < n {
            i += 1
            let x = 10 + rand() * (env.w - 20), y = 10 + rand() * (env.h - 20)
            if hypot(x - env.ax, y - env.ay) < env.ar + 18 { continue }
            if ns.contains(where: { hypot($0.hx - x, $0.hy - y) < 34 }) { continue }
            ns.append(Nd(x, y))
        }
        moveNodes(0, 0)
    }
    private func moveNodes(_ t: Double, _ dt: Double) {
        for (i, nd) in ns.enumerated() {
            nd.x = nd.hx + 9 * n3(Double(i) * 3.1, 0, t * 0.08); nd.y = nd.hy + 9 * n3(Double(i) * 3.1, 5, t * 0.08); nd.flare *= exp(-dt * 2)
        }
    }
    private func computeEdges(_ env: FxEnv) {
        edges.removeAll()
        for i in 0..<ns.count {
            let a = ns[i], da = hypot(a.x - env.ax, a.y - env.ay)
            if da < env.ar + 80 { edges.append([-1, Double(i), 1 - (da - env.ar) / 80]) }
            if i + 1 < ns.count {
                for j in (i + 1)..<ns.count {
                    let b = ns[j], d = hypot(a.x - b.x, a.y - b.y)
                    if d > 104 { continue }
                    edges.append([Double(i), Double(j), pow(1 - d / 104, 1.4)])
                }
            }
        }
    }
    private func pos(_ i: Int, _ toward: Nd, _ env: FxEnv) -> (Double, Double) {
        if i >= 0 { return (ns[i].x, ns[i].y) }
        let d0 = hypot(toward.x - env.ax, toward.y - env.ay), d = d0 != 0 ? d0 : 1
        return (env.ax + ((toward.x - env.ax) / d) * (env.ar + 6), env.ay + ((toward.y - env.ay) / d) * (env.ar + 6))
    }
    private func ends(_ p: Pu, _ env: FxEnv) -> ((Double, Double), (Double, Double)) {
        let bN = ns[p.b < 0 ? p.a : p.b]
        return (pos(p.a, bN, env), pos(p.b, ns[p.a < 0 ? p.b : p.a], env))
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        guard let rand = rand else { return }
        moveNodes(t, dt); computeEdges(env)
        next -= dt
        if next <= 0 && !edges.isEmpty {
            let own = edges.filter { $0[0] == -1 }
            let pool = (!own.isEmpty && rand() < 0.55) ? own : edges
            let e = pool[Int((rand() * Double(pool.count)).rounded(.down))]
            ps.append((rand() < 0.5 || e[0] == -1) ? Pu(Int(e[0]), Int(e[1])) : Pu(Int(e[1]), Int(e[0])))
            next = 0.35 + rand() * 0.6
        }
        ps = ps.filter { p in
            let (p1, p2) = ends(p, env), len0 = hypot(p2.0 - p1.0, p2.1 - p1.1), len = len0 != 0 ? len0 : 1
            p.u += (110 / len) * dt
            if p.u >= 1 { if p.b >= 0 { ns[p.b].flare = 1 }; return false }
            return true
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        for e in edges {
            let a = Int(e[0]), b = Int(e[1]), q = e[2]
            if a == -1 {
                let nd = ns[b], da = hypot(nd.x - env.ax, nd.y - env.ay)
                let ex = env.ax + ((nd.x - env.ax) / da) * (env.ar + 6), ey = env.ay + ((nd.y - env.ay) / da) * (env.ar + 6)
                fxLine(g, ex, ey, nd.x, nd.y, shade(env.tint, 10, 0.6 * q), 0.8)
            } else {
                fxLine(g, ns[a].x, ns[a].y, ns[b].x, ns[b].y, shade(env.tint, 6, 0.52 * q), 0.8)
            }
        }
        for p in ps { let (p1, p2) = ends(p, env); glow(g, env.tint, p1.0 + (p2.0 - p1.0) * p.u, p1.1 + (p2.1 - p1.1) * p.u, 12, 0.9, 0.14, 36) }
        for nd in ns { let sz = 9 + 12 * nd.flare; glow(g, env.tint, nd.x, nd.y, sz, 0.55 + 0.45 * nd.flare, 0.14, 36) }
    }
}

// ── Ghost lights ─────────────────────────────────────────────────────────────────────────────────
private final class GhostLights: FxProgram {
    override var stock: String { "#9DFFCF" }
    override var preroll: Double { 1.5 }
    static let WT = 22
    final class W { let k: Int; var hx: [Double], hy: [Double]; var head = 0
        init(_ k: Int, _ w: Double, _ h: Double) { self.k = k; hx = [Double](repeating: w / 2, count: GhostLights.WT); hy = [Double](repeating: h / 2, count: GhostLights.WT) } }
    var ws: [W] = []; let n3 = Noise3(13); var acc = 0.0; var col = Hsl(h: 0, s: 0, l: 0)
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = Int(env.opts.lvl("n", 4, 6, 9)); col = hexToHsl(pickAt(ghost, env.opts.int("c", 0)).1)
        ws = (0..<n).map { W($0, env.w, env.h) }
    }
    private func at(_ w: W, _ t: Double, _ env: FxEnv) -> (Double, Double) {
        (env.w * (0.5 + 0.46 * n3(Double(w.k) * 13.3, 0, t * 0.055)), env.h * (0.55 + 0.42 * n3(Double(w.k) * 7.7, 100, t * 0.045)))
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        let WT = GhostLights.WT
        acc += dt
        let sample = acc >= 1.0 / 30
        if sample { acc = 0 }
        if sample { for w in ws { let (x, y) = at(w, t, env); w.head = (w.head + 1) % WT; w.hx[w.head] = x; w.hy[w.head] = y } }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        let WT = GhostLights.WT
        // Ground mist: the 256x64 tile (8 soft blobs, wrapped) drawn twice so it scrolls seamlessly.
        let blob = Gradient(stops: [Gradient.Stop(color: shade(col, 10, 0.13), location: 0), Gradient.Stop(color: shade(col, 0, 0), location: 1)])
        let off = mod(t * 9, env.w)
        for (dx0, alpha) in [(-off, 0.9), (env.w - off, 0.9)] {
            var c = g
            c.opacity = c.opacity * alpha
            c.translateBy(x: dx0, y: env.h - 70); c.scaleBy(x: env.w / 256, y: 80.0 / 64)
            for i in 0..<8 {
                let x = Double(i) / 8 * 256 + 9, y = 42 + sin(Double(i) * 2.3) * 6, r = 18.0 + Double(i % 3) * 3
                for dx in [-256.0, 0.0, 256.0] {
                    var b = c
                    b.translateBy(x: x + dx, y: y); b.scaleBy(x: 2.6, y: 1)
                    b.fill(Path(ellipseIn: CGRect(x: -r, y: -r, width: 2 * r, height: 2 * r)), with: .radialGradient(blob, center: .zero, startRadius: 0, endRadius: r))
                }
            }
        }
        for w in ws {
            let (x, y) = at(w, t, env), flick = 0.65 + 0.35 * n3(Double(w.k), 9, t * 2.2)
            var i = WT - 1
            while i >= 1 {
                let idx = (w.head - i + WT) % WT, q = 1 - Double(i) / Double(WT), sz = 6 + 10 * q
                glow(g, col, w.hx[idx], w.hy[idx], sz, 0.18 * q * flick, 0.12, 34)
                i -= 2
            }
            glow(g, col, x, y, 30, flick, 0.12, 34)
        }
    }
}

// ── First snow ───────────────────────────────────────────────────────────────────────────────────
/// The 48x48 flake sprite drawn at `size` points about the origin (kind 0-3; close flakes are out of focus).
private func drawFlake(_ g: GraphicsContext, kind: Int, blur: Bool, size: Double, alpha: Double) {
    var c = g
    c.scaleBy(x: size / 48, y: size / 48)
    c.translateBy(x: 24, y: 24)
    let arm = Color(.sRGB, red: 240.0 / 255, green: 248.0 / 255, blue: 1, opacity: 242.0 / 255 * alpha)
    let dot = Color(.sRGB, red: 240.0 / 255, green: 248.0 / 255, blue: 1, opacity: 230.0 / 255 * alpha)
    func body(_ b: GraphicsContext) {
        let r = 19.0
        let bs: [Double]
        switch kind { case 0: bs = [0.4, 0.7]; case 1: bs = [0.55]; case 2: bs = [0.3, 0.55, 0.8]; default: bs = [0.62] }
        var main = Path(), branches = Path()
        for i in 0..<6 {
            let ca = cos(Double(i) * 60 * Double.pi / 180), sa = sin(Double(i) * 60 * Double.pi / 180)
            // local (lx, ly) in the arm frame (arm points to -y) rotated by i*60 deg
            func rot(_ lx: Double, _ ly: Double) -> CGPoint { CGPoint(x: lx * ca - ly * sa, y: lx * sa + ly * ca) }
            main.move(to: rot(0, 0)); main.addLine(to: rot(0, -r))
            for bb in bs {
                let l = r * (kind == 3 ? 0.38 : (1 - bb) * 0.55)
                branches.move(to: rot(0, -r * bb)); branches.addLine(to: rot(-l, -r * bb - l * 0.8))
                branches.move(to: rot(0, -r * bb)); branches.addLine(to: rot(l, -r * bb - l * 0.8))
            }
            if kind == 1 { branches.addEllipse(in: CGRect(x: rot(0, -r * 0.25).x - 2.2, y: rot(0, -r * 0.25).y - 2.2, width: 4.4, height: 4.4)) }
        }
        b.stroke(main, with: .color(arm), style: StrokeStyle(lineWidth: 1.8, lineCap: .round))
        b.stroke(branches, with: .color(arm), style: StrokeStyle(lineWidth: 1.3, lineCap: .round))
        b.fill(Path(ellipseIn: CGRect(x: -2.4, y: -2.4, width: 4.8, height: 4.8)), with: .color(dot))
    }
    if blur {
        c.drawLayer { l in l.addFilter(.blur(radius: max(0.8, size * 0.05))); body(l) }
    } else {
        body(c)
    }
}
private final class FirstSnow: FxProgram {
    override var stock: String { "#E8F4FF" }
    override var normalBlend: Bool { true }
    final class Fl { var x: Double, y: Double; let z: Double; var rot: Double; let vr: Double, v: Double; let kind: Int; let ph: Double
        init(_ x: Double, _ y: Double, _ z: Double, _ rot: Double, _ vr: Double, _ v: Double, _ kind: Int, _ ph: Double) { self.x = x; self.y = y; self.z = z; self.rot = rot; self.vr = vr; self.v = v; self.kind = kind; self.ph = ph } }
    var fs: [Fl] = []
    override func initialize(_ env: FxEnv, _ rand: @escaping () -> Double) {
        let n = fxCount(env, env.opts.lvl("n", 12, 20, 32))
        fs = (0..<n).map { _ -> Fl in
            let z = 0.25 + rand() * 0.75
            return Fl(rand() * env.w, rand() * env.h, z, rand() * TAU, (rand() - 0.5) * 0.8, 8 + 20 * z, Int((rand() * 4).rounded(.down)), rand() * TAU)
        }
    }
    override func step(_ t: Double, _ dt: Double, _ env: FxEnv) {
        let sp = env.opts.lvl("s", 0.6, 1.0, 1.5)
        for fl in fs {
            fl.y += fl.v * sp * dt; fl.rot += fl.vr * dt
            let size = 7 + fl.z * 15
            if fl.y > env.h + size { fl.y = -size; fl.x = mod(fl.x + 113.3, env.w) }
        }
    }
    override func draw(_ g: GraphicsContext, _ t: Double, _ env: FxEnv) {
        for fl in fs {
            let size = 7 + fl.z * 15, x = fl.x + sin(t * 0.6 + fl.ph) * 12 * fl.z
            var c = g
            c.translateBy(x: x, y: fl.y); c.rotate(by: .radians(fl.rot))
            drawFlake(c, kind: fl.kind, blur: fl.z > 0.82 && !env.cheap, size: size, alpha: 0.3 + 0.55 * fl.z)
        }
    }
}

let effectPrograms: [String: () -> FxProgram] = [
    "bubbles": { Bubbles() }, "glimmer": { Glimmer() }, "plankton": { Plankton() }, "sonar": { Sonar() }, "current": { Current() },
    "god-rays": { GodRays() }, "keepsake-rain": { KeepsakeRain() }, "confetti": { Confetti() }, "bioluminescence": { Bioluminescence() },
    "abyss-snow": { AbyssSnow() }, "shooting-stars": { ShootingStars() }, "aurora": { Aurora() }, "shoal": { Shoal() },
    "harmonograph": { Harmonograph() }, "web-of-trust": { WebOfTrust() }, "ghost-lights": { GhostLights() }, "first-snow": { FirstSnow() },
]
func effectStock(_ id: String) -> String? { effectPrograms[id]?().stock }

/// Desktop `seedOf` (FNV-1a over the id's UTF-16 units).
func effectSeed(_ id: String) -> Int {
    var h: Int32 = -2128831035
    for u in id.utf16 { h = (h ^ Int32(u)) &* 16777619 }
    return Int(h)
}

// ── hosts ────────────────────────────────────────────────────────────────────────────────────────

/// Where the avatar sits in the effect's area (points, from its top-left), and where the banner ends.
struct FxAnchor: Equatable { var x: CGFloat; var y: CGFloat; var r: CGFloat; var banner: CGFloat }

/// One running simulation (desktop EffectCanvas): seeded, preroll, fixed program; advanced by the host's clock.
final class FxRun {
    let program: FxProgram, env: FxEnv
    private var t = 0.0, lastClock = 0.0
    init(id: String, program: FxProgram, env: FxEnv) {
        self.program = program; self.env = env
        program.initialize(env, rng(effectSeed(id)))
        var s = 0.0
        while s < program.preroll { t += 1.0 / 30; program.step(t, 1.0 / 30, env); s += 1.0 / 30 }
        program.step(t, 0, env)
    }
    /// Advance to the host clock (seconds of motion); dt is clamped like the desktop frame loop. Idempotent per clock value.
    func sync(_ clock: Double) {
        let dt = min(0.05, max(0, clock - lastClock))
        lastClock = clock
        if dt > 0 { t += dt; program.step(t, dt, env) }
    }
    func draw(_ g: GraphicsContext) { program.draw(g, t, env) }
}

func fxEnv(_ effect: String, _ o: Opts, _ tintHex: String?, _ w: Double, _ h: Double, _ anchor: FxAnchor?, _ image: UIImage?, _ stock: String) -> FxEnv {
    // Desktop measureAvatar fallback when the host has no card around it (a picker tile): centre on the host.
    let a = anchor ?? (h < 200 ? FxAnchor(x: CGFloat(w / 2), y: CGFloat(h / 2), r: CGFloat(min(w, h) * 0.3), banner: CGFloat(h * 0.4)) : FxAnchor(x: CGFloat(w / 2), y: 110, r: 46, banner: 112))
    let imageRound = !((o["m"] as? String)?.hasPrefix("p_") ?? false)
    return FxEnv(w: w, h: h, ax: Double(a.x), ay: Double(a.y), ar: Double(a.r), banner: Double(a.banner), tint: itemTint(o, tintHex, stock), opts: o, image: image, imageRound: imageRound)
}

private func optsKey(_ o: Opts) -> String { o.keys.sorted().map { "\($0)=\(o[$0] ?? "")" }.joined(separator: ",") }

/// Keeps the running simulation across redraws; rebuilt when the size / look / anchor changes.
final class FxHolder {
    private var key = ""
    private var cached: FxRun?
    func current(id: String, factory: () -> FxProgram, size: CGSize, opts: Opts, tintHex: String?, anchor: FxAnchor?, keepsake: UIImage?, cheap: Bool = false) -> FxRun? {
        let anchorKey = anchor.map { "\($0.x),\($0.y),\($0.r),\($0.banner)" } ?? ""
        let imageKey = keepsake.map { "\(ObjectIdentifier($0).hashValue)" } ?? ""
        let k = "\(id)|\(Int(size.width))x\(Int(size.height))|\(tintHex ?? "")|\(optsKey(opts))|\(anchorKey)|\(imageKey)"
        if k != key || cached == nil {
            let p = factory()
            cached = FxRun(id: id, program: p, env: fxEnv(id, opts, tintHex, Double(size.width), Double(size.height), anchor, keepsake, p.stock))
            key = k
        }
        // The tier only changes how it is drawn, never the simulation: flip it in place (no restart, no preroll).
        cached?.env.cheap = cheap
        return cached
    }
}

/// A profile effect filling its parent (the card), over the banner and the text and composited with `screen`
/// (desktop `.pc-fx`). `anchor` = where the card's avatar is; without it the effect centres on its own box.
/// `keepsake` = keepsake-rain's picture (the owner's avatar as this card shows it).
struct ProfileEffectLayer: View {
    let effect: String?
    var opts: Opts = [:]
    var tintHex: String? = nil
    var anchor: FxAnchor? = nil
    var keepsake: UIImage? = nil
    var motion: ArtMotion = .card
    @State private var holder = FxHolder()
    /// Old phone / Low Power Mode / hot: no blur filters in the canvas; the clock's rate / still frame is ArtTimeline's (PerfTier).
    @ClPerfTier private var tier

    var body: some View {
        if let id = effect, let factory = effectPrograms[id] {
            let probe = factory()
            ArtTimeline(motion: motion, fps: probe.fps) { clock, still in
                Canvas { ctx, size in
                    guard size.width >= 2, size.height >= 2,
                          let run = holder.current(id: id, factory: factory, size: size, opts: opts, tintHex: tintHex, anchor: anchor, keepsake: keepsake, cheap: !tier.liveBlur) else { return }
                    if !still { run.sync(clock) }
                    run.draw(ctx)
                }
            }
            .blendMode(probe.normalBlend ? .normal : .screen)
            .clipped()
            .allowsHitTesting(false)
        }
    }
}


/// keepsake-rain's picture (desktop `useRainImage`): `m` = `avatar` (default) is the avatar this card shows; `m` = `p_<id>` is one of the owner's
/// My Emojis, resolved ON THIS DEVICE ONLY (own library, or the received cache). Not held = nil, and the effect falls back to plain droplets.
@MainActor
func keepsakeImage(effect: String?, opts: Opts, fallback: UIImage?) -> UIImage? {
    guard effect == "keepsake-rain" else { return fallback }
    if let m = opts["m"] as? String, m.hasPrefix("p_") {
        guard let img = Core.shared.engine.personalEmojiImage(id: m) else { return nil }
        return ImageGuard.image(img.bytes, maxSide: 512)   // security-3: a peer's emoji can declare any size
    }
    return fallback
}
