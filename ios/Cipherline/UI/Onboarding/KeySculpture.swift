import SwiftUI
import CoreMotion
import UIKit

// The iOS twin of Android onboarding/KeySculpture.kt + EndingFx.kt (written blind: this box cannot
// compile Swift). Same scene, same timings, same tilt maths (KeyTilt.swift).

// ── Motion ────────────────────────────────────────────────────────────────────────────────────

/// Calm = Reduce Motion OR Settings → Appearance → "Background motion" off: no tilt, no idle life,
/// a short fade instead of the assembly.
func keySculptureCalm(reduce: Bool) -> Bool {
    reduce || Core.shared.engine.setting(key: SeaMotion.key) == "false"
}

/// The raw device rotation since the step appeared (rad about the screen's axes, see KeyTilt).
/// CMMotionManager device motion (gyro + accelerometer fusion), else accelerometer tilt, else nothing.
/// No permission is needed. Started on appear, stopped on disappear and when the app leaves the foreground.
final class TiltMotion {
    private let manager = CMMotionManager()
    private var reference: CMAttitude?
    private var refX: Double = 0, refY: Double = 0, haveRef = false
    private(set) var rawX: Float = 0
    private(set) var rawY: Float = 0
    var state = TiltState.zero
    private var last: Date?

    func start() {
        guard !manager.isDeviceMotionActive, !manager.isAccelerometerActive else { return }
        if manager.isDeviceMotionAvailable {
            manager.deviceMotionUpdateInterval = 1.0 / 60
            manager.startDeviceMotionUpdates(using: .xArbitraryZVertical, to: .main) { [weak self] m, _ in
                guard let self, let m else { return }
                if self.reference == nil { self.reference = m.attitude.copy() as? CMAttitude }
                let a = m.attitude.copy() as! CMAttitude
                if let r = self.reference { a.multiply(byInverseOf: r) }
                self.rawX = Float(a.roll); self.rawY = Float(-a.pitch)
            }
        } else if manager.isAccelerometerAvailable {
            manager.accelerometerUpdateInterval = 1.0 / 60
            manager.startAccelerometerUpdates(to: .main) { [weak self] d, _ in
                guard let self, let g = d?.acceleration else { return }
                let ax = atan2(-g.x, (g.y * g.y + g.z * g.z).squareRoot()), ay = atan2(g.y, g.z)
                if !self.haveRef { self.refX = ax; self.refY = ay; self.haveRef = true }
                self.rawX = Float(-(ax - self.refX)); self.rawY = Float(-(ay - self.refY))
            }
        }
    }
    func stop() { manager.stopDeviceMotionUpdates(); manager.stopAccelerometerUpdates(); last = nil }

    /// One frame: steps the filter; returns the pose.
    func tick(_ now: Date, calm: Bool) -> TiltState {
        let dt = Float((last.map { now.timeIntervalSince($0) } ?? 1.0 / 60) * 1000)
        last = now
        state = KeyTilt.step(state, rawX: rawX, rawY: rawY, dtMs: dt, calm: calm)
        return state
    }
}

// ── The dot cloud (same build as Android KeyCloud) ───────────────────────────────────────────

private enum K: Int { case shell = 0, key, core, satA, satB, tetherA, tetherB, spark }
private let shellR: Float = 0.64, orbitR: Float = 1.10, satAAngle: Float = 2.3, satBAngle: Float = 0.75
/// The key's size inside the shell (desktop's key nearly fills it).
private let keyScale: Float = 1.22

/// A tiny deterministic generator (the picture is the same every time).
private struct Lcg { var s: UInt64; mutating func f() -> Float { s = s &* 6364136223846793005 &+ 1442695040888963407; return Float(s >> 40) / Float(1 << 24) }; mutating func i(_ n: Int) -> Int { min(n - 1, Int(f() * Float(n))) } }

final class KeyCloud {
    fileprivate var kind: [K] = []
    var x: [Float] = [], y: [Float] = [], z: [Float] = []
    var sx: [Float] = [], sy: [Float] = [], sz: [Float] = []
    var delay: [Float] = [], phase: [Float] = [], tone: [Float] = []
    var n: Int { kind.count }

    static func inKey(_ px: Float, _ py: Float) -> Bool {
        let dx = px + 0.21, d = (dx * dx + py * py).squareRoot()
        if d >= 0.072 && d <= 0.155 { return true }
        if px >= -0.07 && px <= 0.36 && abs(py) < 0.036 { return true }
        if px >= 0.215 && px <= 0.255 && py >= -0.115 && py <= 0 { return true }
        if px >= 0.30 && px <= 0.34 && py >= -0.15 && py <= 0 { return true }
        return false
    }

    init(seed: UInt64 = 11) {
        var r = Lcg(s: seed)
        let pi = Float.pi
        func add(_ k: K, _ px: Float, _ py: Float, _ pz: Float, _ t: Float) { kind.append(k); x.append(px); y.append(py); z.append(pz); tone.append(t) }
        for _ in 0..<420 {
            if r.f() < 0.64 {
                let a = Float(r.i(12)) / 12 * 2 * pi, ph = r.f() * pi
                add(.shell, sin(ph) * cos(a) * shellR, cos(ph) * shellR, sin(ph) * sin(a) * shellR, 0.55 + r.f() * 0.45)
            } else {
                let ph = Float(r.i(5) + 1) / 6 * pi, a = r.f() * 2 * pi
                add(.shell, sin(ph) * cos(a) * shellR, cos(ph) * shellR, sin(ph) * sin(a) * shellR, 0.55 + r.f() * 0.45)
            }
        }
        var kept = 0
        while kept < 340 {
            let px = -0.40 + r.f() * 0.80, py = -0.20 + r.f() * 0.36
            if KeyCloud.inKey(px, py) { add(.key, px * keyScale, py * keyScale, (r.f() - 0.5) * 0.07, r.f()); kept += 1 }
        }
        for _ in 0..<70 {
            let u = r.f(), v = r.f(), w = cbrt(r.f()) * 0.40
            let th = 2 * pi * u, ph = acos(2 * v - 1)
            add(.core, w * sin(ph) * cos(th), w * cos(ph), w * sin(ph) * sin(th), 0.4 + r.f() * 0.6)
        }
        for k in [K.satA, .satB] { for i in 0..<34 {
            let a = r.f() * 2 * pi
            let rr: Float = i < 24 ? 0.085 + (r.f() - 0.5) * 0.01 : r.f().squareRoot() * 0.03
            add(k, cos(a) * rr, sin(a) * rr, (r.f() - 0.5) * 0.03, i < 24 ? 0.55 + r.f() * 0.3 : 1)
        } }
        for k in [K.tetherA, .tetherB] { for i in 0..<20 { add(k, Float(i) / 20 + r.f() * 0.02, 0, 0, 0.6 + r.f() * 0.4) } }
        for _ in 0..<46 { let a = r.f() * 2 * pi, rr = 0.85 + r.f() * 0.5; add(.spark, cos(a) * rr * 1.25, sin(a) * rr * 0.85, (r.f() - 0.5) * 1.6, 0.3 + r.f() * 0.7) }
        for i in 0..<n {
            let k = kind[i]
            phase.append(r.f() * 2 * pi)
            let a = r.f() * 2 * pi, b = acos(2 * r.f() - 1)
            let far: Float = (k == .key || k == .core) ? 0.55 + r.f() * 0.35 : 1.9 + r.f() * 0.8
            sx.append(far * sin(b) * cos(a)); sy.append(far * cos(b)); sz.append(far * sin(b) * sin(a) * 0.6)
            switch k {
            case .shell: delay.append(0.05 + (atan2(y[i], x[i]) / (2 * pi) + 0.5) * 0.35 + r.f() * 0.12)
            case .spark: delay.append(r.f() * 0.5)
            case .key: delay.append((x[i] / keyScale + 0.4) / 0.8 * 0.32 + r.f() * 0.08)
            case .core: delay.append(r.f() * 0.25)
            default: delay.append(0.3 + r.f() * 0.25)
            }
        }
    }
}

func easeOutBack(_ t: Float, _ s: Float = 1.25) -> Float { let p = min(max(t, 0), 1) - 1; return 1 + p * p * ((s + 1) * p + s) }
func smooth01(_ t: Float) -> Float { let c = min(max(t, 0), 1); return c * c * (3 - 2 * c) }
private func decel(_ t: Float) -> Float { 1 - pow(1 - min(max(t, 0), 1), 3) }

struct KeyFrame {
    var tSec: Float = 0, keyStart: Float = 0, keyReady = false, sealAge: Float = -1, calm = false, fade: Float = 1
    var satA: Float = 1, satB: Float = 1, pose = TiltState.zero, keyOnly = false
}

/// Projects and draws the cloud (Android KeyRenderer): buckets by depth / brightness, one Path per bucket.
func drawKeyCloud(_ cloud: KeyCloud, _ f: KeyFrame, in ctx: inout GraphicsContext, size: CGSize) {
    let buckets = 6
    var paths = Array(repeating: Path(), count: 8 * buckets)
    let w = Float(size.width), h = Float(size.height), cx = w / 2, cy = h / 2
    let scale = min(w, h * 1.05) / 2 / (f.keyOnly ? 0.58 * keyScale : 1.2)
    let spin: Float = f.calm ? 0.35 : f.tSec * 0.16
    let sway: Float = f.calm ? 0 : sin(f.tSec * 0.7) * 0.10
    let yaw = KeyTilt.sceneYaw(f.pose), pitch = KeyTilt.scenePitch(f.pose) + 0.18
    let cyw = cos(yaw), syw = sin(yaw), cp = cos(pitch), sp = sin(pitch)
    let cs = cos(spin), ss = sin(spin), ck = cos(sway + yaw * 0.6), sk = sin(sway + yaw * 0.6)
    let lx = KeyTilt.lightX(f.pose) + (f.calm ? -0.1 : sin(f.tSec * 0.45) * 0.16)
    let ly = KeyTilt.lightY(f.pose) + 0.06
    let seal: Float = f.sealAge >= 0 ? exp(-f.sealAge * 2.6) : 0
    let breath = 1 + seal * 0.06
    // Per-group dot radius ranges (pt), matching the Android passes.
    func radius(_ g: K, _ lv: Int) -> Float {
        let q = Float(lv) / Float(buckets - 1)
        switch g {
        case .spark: return 0.7 + 0.7 * q
        case .shell: return lv < buckets / 2 ? 0.75 + 0.35 * q : 1.1 + 0.6 * q
        case .core: return 0.7 + 0.5 * q
        case .key: return 0.95 + 0.40 * q
        case .tetherA: return 0.8 + 0.3 * q
        default: return 1.1 + 0.7 * q
        }
    }
    for i in 0..<cloud.n {
        let k = cloud.kind[i]
        if f.keyOnly && k != .key && k != .core { continue }
        var px = cloud.x[i], py = cloud.y[i], pz = cloud.z[i]
        var alpha: Float = 1
        switch k {
        case .shell: let rx = px * cs + pz * ss, rz = -px * ss + pz * cs; px = rx * breath; pz = rz * breath; py *= breath
        case .key, .core: let rx = px * ck + pz * sk, rz = -px * sk + pz * ck; px = rx; pz = rz
        case .satA, .satB:
            let t = k == .satA ? f.satA : f.satB, ang = k == .satA ? satAAngle : satBAngle
            let out = 0.34 + (orbitR - 0.34) * t, bob: Float = f.calm ? 0 : sin(f.tSec * 1.3 + cos(ang) * 3) * 0.025
            px = cos(ang) * out + px * (0.55 + 0.45 * t); py = sin(ang) * out * 0.92 + py * (0.55 + 0.45 * t) + bob; pz += 0.12
            alpha = 0.35 + 0.65 * t
        case .tetherA, .tetherB:
            let t = k == .tetherA ? f.satA : f.satB, ang = k == .tetherA ? satAAngle : satBAngle
            if t < 0.02 { continue }
            let r0 = shellR + 0.06, r1 = orbitR - 0.12, rr = r0 + (r1 - r0) * cloud.x[i] * t
            px = cos(ang) * rr; py = sin(ang) * rr * 0.92; pz = 0.08; alpha = t * 0.7
        case .spark:
            let a = f.tSec * 0.05, rx = px * cos(a) - pz * sin(a); pz = px * sin(a) + pz * cos(a); px = rx
            py += f.calm ? 0 : sin(f.tSec * 0.5 + cloud.phase[i]) * 0.03
        }
        var p: Float
        if f.calm { p = 1 }
        else if k == .key || k == .core {
            if !f.keyReady {
                let a = f.tSec * 1.6 + cloud.phase[i], r0 = 0.25 + 0.25 * cloud.tone[i]
                px = cos(a) * r0; py = sin(a * 1.3) * r0 * 0.6; pz = sin(a) * r0 * 0.5; p = 2
            } else { p = min(max((f.tSec - f.keyStart - cloud.delay[i]) / 0.75, 0), 1) }
        } else { p = min(max((f.tSec - cloud.delay[i]) / 1.05, 0), 1) }
        if p < 1 {
            let e = easeOutBack(p)
            var bx = cloud.sx[i], by = cloud.sy[i], bz = cloud.sz[i]
            if k == .key || k == .core { let a = f.keyStart * 1.6 + cloud.phase[i], r0 = 0.25 + 0.25 * cloud.tone[i]; bx = cos(a) * r0; by = sin(a * 1.3) * r0 * 0.6; bz = sin(a) * r0 * 0.5 }
            let arc = sin(p * .pi) * 0.35
            px = bx + (px - bx) * e - by * arc * 0.5; py = by + (py - by) * e + bx * arc * 0.5; pz = bz + (pz - bz) * e
            alpha *= smooth01(p * 2.5)
        }
        if p > 1.5 { alpha *= 0.55 }
        if f.calm && !f.keyReady && (k == .key || k == .core) { alpha *= 0.4 }
        let x1 = px * cyw + pz * syw, z1 = -px * syw + pz * cyw
        let y2 = py * cp - z1 * sp, z2 = py * sp + z1 * cp
        let persp = 3.4 / (3.4 - z2)
        let sxp = cx + x1 * scale * persp, syp = cy - y2 * scale * persp
        let depth = (z2 / 1.3 + 1) / 2
        var g = k, level: Int
        if k == .key {
            let dx = px - lx, dy = py - ly, spec = exp(-(dx * dx * 14 + dy * dy * 26))
            let bright = (0.32 + 0.38 * cloud.tone[i] + spec * 0.62 + seal * 0.6) * alpha
            level = min(max(Int(bright * Float(buckets) / 1.3), 0), buckets - 1)
        } else {
            if k == .tetherB { g = .tetherA }; if k == .satB { g = .satA }
            if alpha < 0.05 { continue }
            let tw: Float = (f.calm || (k != .shell && k != .spark)) ? 1 : 0.75 + 0.25 * sin(f.tSec * 2.1 + cloud.phase[i] * 3)
            let v = depth * 0.8 + 0.2 * alpha * tw * cloud.tone[i]
            level = min(max(Int(v * alpha * tw * Float(buckets)), 0), buckets - 1)
        }
        let r = CGFloat(radius(g, level))
        paths[g.rawValue * buckets + level].addEllipse(in: CGRect(x: CGFloat(sxp) - r, y: CGFloat(syp) - r, width: r * 2, height: r * 2))
    }
    let fade = Double(f.fade), center = CGPoint(x: CGFloat(cx), y: CGFloat(cy)), sc = CGFloat(scale)
    let formed = f.calm ? 1 : smooth01((f.tSec - 0.2) / 1.2)
    if !f.keyOnly {
        ctx.fill(Path(ellipseIn: CGRect(x: center.x - sc * 1.05, y: center.y - sc * 1.05, width: sc * 2.1, height: sc * 2.1)),
                 with: .radialGradient(Gradient(colors: [Cl.Colors.lume.opacity(0.13 * fade * Double(formed)), Cl.Colors.lume.opacity(0.04 * fade * Double(formed)), .clear]), center: center, startRadius: 0, endRadius: sc * 1.05))
    }
    let keyFormed: Float = f.calm ? (f.keyReady ? 1 : 0.4) : (!f.keyReady ? 0.25 : smooth01((f.tSec - f.keyStart - 0.2) / 0.8))
    let gold = min(1, Double((0.35 + 0.65 * keyFormed) * (1 + seal * 0.8))) * fade
    let gc = CGPoint(x: CGFloat(cx + lx * scale * 0.5), y: CGFloat(cy - ly * scale * 0.5))
    ctx.fill(Path(ellipseIn: CGRect(x: gc.x - sc * 0.55, y: gc.y - sc * 0.55, width: sc * 1.1, height: sc * 1.1)),
             with: .radialGradient(Gradient(colors: [Cl.Colors.glow.opacity(0.30 * gold), Cl.Colors.glow.opacity(0.07 * gold), .clear]), center: gc, startRadius: 0, endRadius: sc * 0.55))
    func pass(_ g: K, _ color: Color, _ from: Int, _ to: Int, _ minA: Double, _ maxA: Double, bloom: Bool = false) {
        guard from <= to else { return }
        for lv in from...to {
            let path = paths[g.rawValue * buckets + lv]; if path.isEmpty { continue }
            let q = Double(lv) / Double(buckets - 1), a = (minA + (maxA - minA) * q) * fade
            if bloom { var c2 = ctx; c2.addFilter(.blur(radius: 3)); c2.fill(path, with: .color(color.opacity(min(1, a * 0.35)))) }
            ctx.fill(path, with: .color(color.opacity(min(1, a))))
        }
    }
    let half = buckets / 2
    if !f.keyOnly { pass(.spark, Cl.Colors.lume, 0, buckets - 1, 0.10, 0.45); pass(.shell, Cl.Colors.lume, 0, half - 1, 0.16, 0.42) }
    pass(.core, Color(red: 1, green: 0.93, blue: 0.8), 0, buckets - 1, 0.10, 0.35)
    pass(.key, Cl.Colors.glow, 0, buckets - 2, 0.45, 0.95, bloom: true)
    pass(.key, Color(red: 1, green: 0.957, blue: 0.84), buckets - 1, buckets - 1, 1, 1, bloom: true)
    if !f.keyOnly {
        pass(.shell, Cl.Colors.lumeHi, half, buckets - 1, 0.45, 0.95)
        pass(.tetherA, Cl.Colors.lume, 0, buckets - 1, 0.25, 0.7)
        pass(.satA, Cl.Colors.lumeHi, 0, buckets - 1, 0.4, 1, bloom: true)
    }
    if !f.calm && f.sealAge >= 0 && f.sealAge <= 0.9 {
        let q = f.sealAge / 0.9, rr = sc * CGFloat(0.25 + 1.0 * decel(q))
        ctx.stroke(Path(ellipseIn: CGRect(x: center.x - rr, y: center.y - rr, width: rr * 2, height: rr * 2)),
                   with: .color(Cl.Colors.lumeHi.opacity(Double(1 - q) * 0.55 * fade)), lineWidth: CGFloat(2.2 - 1.4 * q))
    }
}

// ── The privacy step's sculpture ─────────────────────────────────────────────────────────────

/// Android KeySculpture: the shell gathers, the key condenses once this phone's keys are confirmed
/// (its registered device), one lume ring seals it; tilt turns the scene and slides the highlight.
struct KeySculptureView: View {
    let receipts: Bool
    let mobile: Bool
    @ClReduceMotion private var reduce
    @Environment(\.scenePhase) private var phase
    @State private var cloud = KeyCloud()
    @State private var motion = TiltMotion()
    @State private var start = Date()
    @State private var keyReadyAt: Float = -1
    @State private var calm = false
    @State private var satA: Float = 1
    @State private var satB: Float = 1
    var body: some View {
        let settled = calm && keyReadyAt >= 0 && Date().timeIntervalSince(start) > 0.6
        TimelineView(.animation(paused: settled)) { tl in
            Canvas { ctx, size in
                let t = Float(tl.date.timeIntervalSince(start))
                var f = KeyFrame()
                f.tSec = t; f.calm = calm; f.fade = calm ? smooth01(t / 0.25) : 1
                f.keyReady = keyReadyAt >= 0; f.keyStart = max(keyReadyAt, 0.35)
                f.sealAge = keyReadyAt >= 0 ? t - (f.keyStart + 1.15) : -1
                f.satA = satA; f.satB = satB
                f.pose = motion.tick(tl.date, calm: calm)
                drawKeyCloud(cloud, f, in: &ctx, size: size)
            }
        }
        .frame(height: 200).frame(maxWidth: .infinity)
        .accessibilityHidden(true)
        .onAppear {
            calm = keySculptureCalm(reduce: reduce)
            satA = receipts ? 1 : 0; satB = mobile ? 1 : 0
            if !calm { motion.start() }
        }
        .onDisappear { motion.stop() }
        .onChange(of: phase) { p in if p == .active && !calm { motion.start() } else { motion.stop() } }
        .onChange(of: receipts) { v in withAnimation(calm ? nil : .easeOut(duration: 0.9)) { satA = v ? 1 : 0 } }
        .onChange(of: mobile) { v in withAnimation(calm ? nil : .easeOut(duration: 0.9)) { satB = v ? 1 : 0 } }
        .task {
            // The keys exist once this device is registered (sign-up made and uploaded them).
            while keyReadyAt < 0 {
                if Core.shared.engine.deviceId() != nil { keyReadyAt = max(Float(Date().timeIntervalSince(start)), 0.25); break }
                try? await Task.sleep(nanoseconds: 250_000_000)
            }
        }
    }
}

// ── The ending ───────────────────────────────────────────────────────────────────────────────

/// Android BeatEmblem: a ring of dots gathers round the disc, the icon pops on a bouncy spring, and
/// the disc + ring part in parallax with the tilt. The keys beat shows the dot key.
struct BeatEmblem: View {
    let icon: ClIcon
    let color: Color
    let isKey: Bool
    let motion: TiltMotion
    let calm: Bool
    @State private var start = Date()
    @State private var pop: CGFloat = 0.45
    @State private var keyCloud = KeyCloud(seed: 23)
    var body: some View {
        TimelineView(.animation(paused: calm)) { tl in
            let pose = motion.state
            let t = Float(tl.date.timeIntervalSince(start))
            ZStack {
                Canvas { ctx, size in drawRing(&ctx, size: size, t: t, ring: calm ? 1 : min(1, t / 0.9)) }
                    .frame(width: 172, height: 172)
                    .offset(x: CGFloat(KeyTilt.layerShiftX(pose, depth: 1, maxPx: 14)), y: CGFloat(KeyTilt.layerShiftY(pose, depth: 1, maxPx: 14)))
                ZStack {
                    Circle().fill(color.opacity(0.08)).overlay(Circle().stroke(color.opacity(0.35), lineWidth: 1)).shadow(color: color.opacity(0.35), radius: 20)
                    if isKey {
                        Canvas { ctx, size in
                            var f = KeyFrame(); f.keyOnly = true; f.keyReady = true; f.tSec = t + 2; f.calm = calm; f.pose = pose
                            drawKeyCloud(keyCloud, f, in: &ctx, size: size)
                        }.frame(width: 104, height: 104)
                    } else { ClIconView(icon: icon, size: 58, color: color, strokeWidth: 1.7) }
                }
                .frame(width: 132, height: 132)
                .scaleEffect(pop).opacity(Double(min(max((pop - 0.45) / 0.3, 0), 1)))
                .rotation3DEffect(.degrees(Double(pose.x) * 9), axis: (x: 0, y: 1, z: 0))
                .rotation3DEffect(.degrees(Double(-pose.y) * 9), axis: (x: 1, y: 0, z: 0))
                .offset(x: CGFloat(KeyTilt.layerShiftX(pose, depth: 0.45, maxPx: 14)), y: CGFloat(KeyTilt.layerShiftY(pose, depth: 0.45, maxPx: 14)))
            }
            .onChange(of: tl.date) { d in _ = motion.tick(d, calm: calm) }
        }
        .frame(width: 172, height: 172)
        .onAppear { if calm { pop = 1 } else { withAnimation(.interpolatingSpring(stiffness: 320, damping: 15)) { pop = 1 } } }
    }
    private func drawRing(_ ctx: inout GraphicsContext, size: CGSize, t: Float, ring: Float) {
        var r = Lcg(s: 5)
        let c = CGPoint(x: size.width / 2, y: size.height / 2), R = Float(min(size.width, size.height)) * 0.46
        let spin: Float = calm ? 0 : t * 0.25
        for i in 0..<40 {
            let ang = Float(i) * 2 * .pi / 40 + r.f() * 0.06, sr = 1.6 + r.f() * 0.9, sa = r.f() * 2 * .pi, d = r.f() * 0.35, ph = r.f() * 6.28
            let p = min(max((ring - d) / 0.6, 0), 1), e = easeOutBack(p, 1.6), a = ang + spin
            let tx = cos(a) * R, ty = sin(a) * R, fx = cos(sa) * R * sr, fy = sin(sa) * R * sr
            let x = fx + (tx - fx) * e, y = fy + (ty - fy) * e
            let tw: Float = calm ? 1 : 0.6 + 0.4 * sin(t * 2.4 + ph)
            let rad: CGFloat = i % 5 == 0 ? 2.4 : 1.6
            ctx.fill(Path(ellipseIn: CGRect(x: c.x + CGFloat(x) - rad, y: c.y + CGFloat(y) - rad, width: rad * 2, height: rad * 2)),
                     with: .color(color.opacity(Double(min(1, 0.75 * tw * smooth01(p * 3))))))
        }
    }
}

/// Android FinaleBurst: two lume ripples and ~70 dots burst from the emblem; one light haptic at the peak.
struct FinaleBurst: View, Animatable {
    var p: Double
    let origin: CGPoint?
    /// Animatable, so `withAnimation { finale = 1 }` redraws the Canvas every frame.
    var animatableData: Double { get { p } set { p = newValue } }
    var body: some View {
        Canvas { ctx, size in
            guard p > 0 else { return }
            let o = origin ?? CGPoint(x: size.width / 2, y: size.height * 0.42), far = max(size.width, size.height)
            let fl = min(max(1 - p / 0.3, 0), 1) * Double(smooth01(Float(p / 0.06)))
            if fl > 0 { ctx.fill(Path(ellipseIn: CGRect(x: o.x - 140, y: o.y - 140, width: 280, height: 280)), with: .radialGradient(Gradient(colors: [Cl.Colors.lumeHi.opacity(0.45 * fl), .clear]), center: o, startRadius: 0, endRadius: 140)) }
            for k in 0...1 {
                let q = min(max((p - Double(k) * 0.14) / 0.86, 0), 1); if q <= 0 || q >= 1 { continue }
                let r = far * 0.9 * CGFloat(decel(Float(q)))
                let rect = CGRect(x: o.x - r, y: o.y - r, width: r * 2, height: r * 2)
                ctx.stroke(Path(ellipseIn: rect), with: .color(Cl.Colors.lumeHi.opacity((1 - q) * (k == 0 ? 0.55 : 0.3))), lineWidth: CGFloat(3 - 2 * q))
                ctx.fill(Path(ellipseIn: rect), with: .color(Cl.Colors.lume.opacity((1 - q) * 0.07)))
            }
            var rnd = Lcg(s: 9)
            for _ in 0..<96 {
                let a = rnd.f() * 2 * .pi, v = 0.35 + rnd.f() * 0.75, d = rnd.f() * 0.12, rr = 2.2 + rnd.f() * 3.4, curl = (rnd.f() - 0.5) * 1.4, gold = rnd.f() < 0.2
                let q = min(max((Float(p) - d) / (1 - d), 0), 1); if q <= 0 { continue }
                let dist = Float(far) * 0.55 * v * (1 - exp(-q * 4)), ang = a + curl * q
                let x = o.x + CGFloat(cos(ang) * dist), y = o.y + CGFloat(sin(ang) * dist + q * q * 40)
                let rad = CGFloat(rr * (1 - 0.45 * q))
                ctx.fill(Path(ellipseIn: CGRect(x: x - rad, y: y - rad, width: rad * 2, height: rad * 2)), with: .color((gold ? Cl.Colors.glow : Cl.Colors.lumeHi).opacity(Double(1 - q * q))))
            }
        }
        .allowsHitTesting(false)
    }
}
