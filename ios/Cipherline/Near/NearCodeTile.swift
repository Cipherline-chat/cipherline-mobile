import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI
import UIKit

// The rotating styled QR (UX spec component 1), drawn natively. `CIQRCodeGenerator` at error-correction level Q gives the module matrix; the dots,
// rounded finder eyes, redrawn alignment patterns and the centre mark are drawn here, with the geometry and timings of
// design `code-look/styled-qr.html` (dots r .43, ring + inner square finders, 9x9 / 13x13 centre cleared for the jellyfish mark, 3-module quiet
// zone, dark on a light tile always, lume halo, tide line). The payload (`CLN1:…`) comes from the core and changes every 30 s; when it changes the old
// modules sink out in a ripple from the centre and the new ones surface (1.58 s). Reduced motion: a 200 ms cross-fade, six dots instead of the
// tide line. Twin of android/.../near/CodeTile.kt.

/// Module matrix of a QR symbol at error-correction level Q (the centre mark covers modules, so M would not survive it).
struct QrModules {
    let n: Int
    let dark: [Bool]
    let fn: [Bool]
    let clear: Int
    func isDark(_ x: Int, _ y: Int) -> Bool { dark[y * n + x] }
    func isFn(_ x: Int, _ y: Int) -> Bool { fn[y * n + x] }
    var clearStart: Int { (n - clear) / 2 }
    func inClear(_ x: Int, _ y: Int) -> Bool { x >= clearStart && x < clearStart + clear && y >= clearStart && y < clearStart + clear }

    /// Alignment-pattern centres by symbol size (versions 2..14 cover every code this feature draws).
    static func alignCenters(_ n: Int) -> [Int] {
        let v = (n - 17) / 4
        let table: [Int: [Int]] = [2: [6, 18], 3: [6, 22], 4: [6, 26], 5: [6, 30], 6: [6, 34], 7: [6, 22, 38], 8: [6, 24, 42], 9: [6, 26, 46], 10: [6, 28, 50],
                                   11: [6, 30, 54], 12: [6, 32, 58], 13: [6, 34, 62], 14: [6, 26, 46, 66]]
        return table[v] ?? []
    }
    /// The alignment patterns that are drawn (all but the three that collide with a finder).
    static func alignPoints(_ n: Int) -> [(Int, Int)] {
        var out: [(Int, Int)] = []
        let c = alignCenters(n)
        for cy in c { for cx in c {
            if (cx <= 8 && cy <= 8) || (cx >= n - 9 && cy <= 8) || (cx <= 8 && cy >= n - 9) { continue }
            out.append((cx, cy))
        } }
        return out
    }

    static func encode(_ text: String) -> QrModules? {
        let f = CIFilter.qrCodeGenerator()
        f.message = Data(text.utf8)
        f.correctionLevel = "Q"
        guard let img = f.outputImage, let cg = CIContext().createCGImage(img, from: img.extent) else { return nil }
        // CIQRCodeGenerator pads the symbol with a one-module border (a v7 symbol comes out 47 pixels wide, not 45): crop it.
        let w = cg.width
        guard w == cg.height else { return nil }
        let border = (w - 17) % 4 == 0 ? 0 : 1
        let n = w - 2 * border
        guard n >= 21, (n - 17) % 4 == 0 else { return nil }
        var px = [UInt8](repeating: 255, count: w * w)
        let ok: Bool = px.withUnsafeMutableBytes { buf in
            guard let c = CGContext(data: buf.baseAddress, width: w, height: w, bitsPerComponent: 8, bytesPerRow: w, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue) else { return false }
            c.interpolationQuality = .none
            c.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: w))
            return true
        }
        guard ok else { return nil }
        var dark = [Bool](repeating: false, count: n * n)
        for y in 0..<n { for x in 0..<n { dark[y * n + x] = px[(y + border) * w + x + border] < 128 } }
        // A finder's corner module is always dark; anything else means the generator added a border we did not expect.
        guard dark[0], dark[n - 1], dark[(n - 1) * n] else { return nil }
        var fn = [Bool](repeating: false, count: n * n)
        func mark(_ x0: Int, _ y0: Int, _ x1: Int, _ y1: Int) {
            for y in y0...y1 { for x in x0...x1 where x >= 0 && x < n && y >= 0 && y < n { fn[y * n + x] = true } }
        }
        mark(0, 0, 8, 8); mark(n - 8, 0, n - 1, 8); mark(0, n - 8, 8, n - 1)           // finders, separators, format info
        for i in 0..<n { fn[6 * n + i] = true; fn[i * n + 6] = true }                  // timing
        for (cx, cy) in alignPoints(n) { mark(cx - 2, cy - 2, cx + 2, cy + 2) }
        if (n - 17) / 4 >= 7 { mark(n - 11, 0, n - 9, 5); mark(0, n - 11, 5, n - 9) }  // version info
        let k = n <= 45 ? 9 : (n <= 53 ? 13 : (Int(Double(n) * 0.22) | 1))
        return QrModules(n: n, dark: dark, fn: fn, clear: k)
    }
}

private enum Pal {
    static let tile = Color(red: 0xF4 / 255, green: 0xF7 / 255, blue: 0xFF / 255)
    static let ink = Color(red: 0x0B / 255, green: 0x0F / 255, blue: 0x1E / 255)
    static let accent = Color(red: 0x06 / 255, green: 0x25 / 255, blue: 0x1F / 255)
    static let lume = Color(red: 0x25 / 255, green: 0xE0 / 255, blue: 0xC8 / 255)
}
private let spreadMs = 420.0, fadeMs = 240.0, gapMs = 260.0
let nearRippleMs = spreadMs + fadeMs + gapMs + spreadMs + fadeMs

/// Draws one symbol (and, mid-ripple, the one it replaces) on the tile. `u` = one module in points, `q` = the quiet zone in modules.
private func drawSymbol(_ g: inout GraphicsContext, _ m: QrModules, _ old: QrModules?, t: Double, u: CGFloat, q: CGFloat, fade: Double) {
    let n = m.n
    let c = Double(n - 1) / 2
    let maxD = (c * c + c * c).squareRoot()
    func dot(_ x: Int, _ y: Int, _ a: Double) {
        guard a > 0.01 else { return }
        let r = 0.43 * u
        g.fill(Path(ellipseIn: CGRect(x: (q + CGFloat(x) + 0.5) * u - r, y: (q + CGFloat(y) + 0.5) * u - r, width: 2 * r, height: 2 * r)), with: .color(Pal.ink.opacity(a)))
    }
    let aligns = QrModules.alignPoints(n)
    func isAlign(_ x: Int, _ y: Int) -> Bool { aligns.contains { abs(x - $0.0) <= 2 && abs(y - $0.1) <= 2 } }
    // fixed modules (timing, format, version): always drawn from the current symbol
    for y in 0..<n { for x in 0..<n {
        guard m.isFn(x, y) else { continue }
        if (x < 8 && y < 8) || (x >= n - 8 && y < 8) || (x < 8 && y >= n - 8) { continue }   // finder blocks are drawn as eyes
        if isAlign(x, y) { continue }
        if m.isDark(x, y) { dot(x, y, 1) }
    } }
    // data modules: ripple from the old symbol to this one
    for y in 0..<n { for x in 0..<n {
        if m.isFn(x, y) || m.inClear(x, y) { continue }
        let dx = Double(x) - c, dy = Double(y) - c
        let d = (dx * dx + dy * dy).squareRoot() / maxD
        if let old, old.isDark(x, y) { dot(x, y, min(1, max(0, 1 - (t - d * spreadMs) / fadeMs))) }
        let t2 = t - (spreadMs + fadeMs + gapMs) * 0.62
        if m.isDark(x, y) { dot(x, y, old == nil ? fade : min(1, max(0, (t2 - d * spreadMs) / fadeMs)) * fade) }
    } }
    // finders: ring + inner square, rounded
    for (fx, fy) in [(0, 0), (n - 7, 0), (0, n - 7)] {
        let ring = CGRect(x: (q + CGFloat(fx) + 0.5) * u, y: (q + CGFloat(fy) + 0.5) * u, width: 6 * u, height: 6 * u)
        g.stroke(Path(roundedRect: ring, cornerRadius: 1.9 * u, style: .continuous), with: .color(Pal.accent), lineWidth: u)
        let inner = CGRect(x: (q + CGFloat(fx) + 2) * u, y: (q + CGFloat(fy) + 2) * u, width: 3 * u, height: 3 * u)
        g.fill(Path(roundedRect: inner, cornerRadius: 1.05 * u, style: .continuous), with: .color(Pal.ink))
    }
}

private func drawAlign(_ g: inout GraphicsContext, _ m: QrModules, u: CGFloat, q: CGFloat) {
    for (cx, cy) in QrModules.alignPoints(m.n) {
        let r = CGRect(x: (q + CGFloat(cx) - 1.5) * u, y: (q + CGFloat(cy) - 1.5) * u, width: 4 * u, height: 4 * u)
        g.stroke(Path(roundedRect: r, cornerRadius: 1.25 * u, style: .continuous), with: .color(Pal.ink), lineWidth: u)
        let rr = 0.55 * u
        g.fill(Path(ellipseIn: CGRect(x: (q + CGFloat(cx) + 0.5) * u - rr, y: (q + CGFloat(cy) + 0.5) * u - rr, width: 2 * rr, height: 2 * rr)), with: .color(Pal.ink))
    }
}

/// The brand mark (jellyfish) in the 110x90 box of the prototype, drawn at scale `sc` with its origin at `o`.
private func drawMark(_ g: inout GraphicsContext, o: CGPoint, sc: CGFloat) {
    func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: o.x + x * sc, y: o.y + y * sc) }
    for x in [22.5, 39.8, 57.1, 74.4] as [CGFloat] {
        g.fill(Path(roundedRect: CGRect(x: o.x + x * sc, y: o.y + 44 * sc, width: 13 * sc, height: 34 * sc), cornerRadius: 6.5 * sc, style: .continuous), with: .color(Pal.lume))
    }
    var dome = Path()
    dome.move(to: p(21, 48))
    for i in 1...48 {   // the top half of the circle centred (55,48), r 34: over the top, left to right
        let th = Double.pi + Double.pi * Double(i) / 48
        dome.addLine(to: p(55 + 34 * CGFloat(cos(th)), 48 + 34 * CGFloat(sin(th))))
    }
    dome.addLine(to: p(89, 53)); dome.addLine(to: p(21, 53)); dome.closeSubpath()
    g.fill(dome, with: .color(Pal.lume))
    var eye = Path()
    for x0 in [33.5, 61.5] as [CGFloat] {
        eye.move(to: p(x0, 40))
        var x = x0, up = true
        for _ in 0..<4 { x += 3.75; eye.addLine(to: p(x, up ? 35 : 40)); up.toggle() }
    }
    g.stroke(eye, with: .color(Pal.ink), style: StrokeStyle(lineWidth: 3.5 * sc, lineCap: .round, lineJoin: .round))
}

/// The tile. `text` is the core's payload; it changes every 30 s. `invite` = an approver's "add a device" code (only the VoiceOver label differs).
struct NearCodeTile: View {
    let text: String
    var size: CGFloat = 270
    var invite = false
    var periodMs: Double = 30_000
    @Environment(\.accessibilityReduceMotion) private var reduce
    @State private var cur: QrModules?
    @State private var prev: QrModules?
    @State private var born = Date()
    @State private var rippleStart: Date?
    @State private var shown = ""

    var body: some View {
        VStack(spacing: 10) {
            // ios-120-all: the ripple runs at the display rate (was 30 fps); the idle shimmer keeps its 5 fps.
            TimelineView(.animation(minimumInterval: reduce ? 1 : (rippleStart != nil ? ClFrameRate.ambientInterval(legacy: 1.0 / 30) : 0.2), paused: ClStill.on)) { tl in
                Canvas { g, sz in draw(&g, sz, now: tl.date) }
                    .frame(width: size, height: size)
            }
            .accessibilityElement()
            .accessibilityLabel(invite ? NS.inviteA11y : NS.codeA11y)
            .accessibilityAddTraits(.isImage)
            caption
        }
        .onAppear { load(text) }
        .onChange(of: text) { load($0) }
    }

    @ViewBuilder private var caption: some View {
        TimelineView(.periodic(from: .now, by: 1)) { tl in
            let left = max(0, min(1, 1 - tl.date.timeIntervalSince(born) * 1000 / periodMs))
            HStack(spacing: 10) {
                if reduce {
                    let on = Int((left * 6).rounded(.up))
                    HStack(spacing: 5) { ForEach(0..<6, id: \.self) { i in Circle().fill(i < on ? Cl.Colors.lume : Cl.Colors.faint.opacity(0.45)).frame(width: 6, height: 6) } }
                } else { Circle().fill(Cl.Colors.lume).frame(width: 7, height: 7) }
                ClText(NS.newCode, Cl.Roles.caption, tone: .tertiary)
            }
        }
    }

    private func load(_ t: String) {
        guard t != shown, let m = QrModules.encode(t) else { return }
        let first = cur == nil
        prev = first ? nil : cur
        cur = m; shown = t; born = Date()
        if first { rippleStart = nil; return }
        rippleStart = Date()
        let hold = reduce ? 0.25 : nearRippleMs / 1000 + 0.05
        let started = rippleStart
        DispatchQueue.main.asyncAfter(deadline: .now() + hold) { if rippleStart == started { prev = nil; rippleStart = nil } }
    }

    private func draw(_ g: inout GraphicsContext, _ sz: CGSize, now: Date) {
        guard let m = cur else { return }
        let pad: CGFloat = 3.2, qz: CGFloat = 3
        let n = CGFloat(m.n)
        let total = n + 2 * qz + 2 * pad
        let u = sz.width / total
        let s = n + 2 * qz
        let r = s * 0.09 * u
        // halo (static glow) and the tile
        for (grow, a) in [(1.9, 0.07), (1.3, 0.10), (0.7, 0.14)] as [(CGFloat, Double)] {
            let rect = CGRect(x: (pad - grow) * u, y: (pad - grow) * u, width: (s + 2 * grow) * u, height: (s + 2 * grow) * u)
            g.fill(Path(roundedRect: rect, cornerRadius: r + grow * u, style: .continuous), with: .color(Pal.lume.opacity(a)))
        }
        g.fill(Path(roundedRect: CGRect(x: pad * u, y: pad * u, width: s * u, height: s * u), cornerRadius: r, style: .continuous), with: .color(Pal.tile))
        // time since the swap
        var t = nearRippleMs, fade = 1.0
        if let rs = rippleStart {
            let el = now.timeIntervalSince(rs) * 1000
            if reduce { fade = min(1, el / 200); t = nearRippleMs } else { t = min(nearRippleMs, el) }
        }
        let old = reduce ? nil : prev
        var inner = g
        inner.translateBy(x: pad * u, y: pad * u)
        drawSymbol(&inner, m, old, t: t, u: u, q: qz, fade: old == nil ? fade : 1)
        drawAlign(&inner, m, u: u, q: qz)
        // the centre mark on a cleared square
        let k = CGFloat(m.clear), a = CGFloat(m.clearStart)
        inner.fill(Path(roundedRect: CGRect(x: (qz + a + 0.15) * u, y: (qz + a + 0.15) * u, width: (k - 0.3) * u, height: (k - 0.3) * u), cornerRadius: 1.6 * u, style: .continuous), with: .color(Pal.tile))
        let sc = (k - 1.5) / 68 * u
        drawMark(&inner, o: CGPoint(x: (qz + a + k / 2) * u - 55 * sc, y: (qz + a + k / 2) * u - 46 * sc), sc: sc)
        // tide line: the membrane as a stroke whose length is the time left on this code (none with reduced motion: the dots say it)
        if !reduce {
            let o: CGFloat = 1.25
            let rect = CGRect(x: (pad - o) * u, y: (pad - o) * u, width: (s + 2 * o) * u, height: (s + 2 * o) * u)
            let path = Path(roundedRect: rect, cornerRadius: r + o * u, style: .continuous)
            g.stroke(path, with: .color(Pal.lume.opacity(0.16)), lineWidth: 0.32 * u)
            let left = max(0, min(1, 1 - now.timeIntervalSince(born) * 1000 / periodMs))
            g.stroke(path.trimmedPath(from: 0, to: CGFloat(left)), with: .color(Pal.lume), style: StrokeStyle(lineWidth: 0.42 * u, lineCap: .round))
        }
    }
}
