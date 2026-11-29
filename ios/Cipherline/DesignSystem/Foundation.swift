import CoreText
import SwiftUI
import UIKit

// MARK: - Fonts

extension Cl {
    /// Register the bundled brand fonts once (no Info.plist list needed).
    static func registerFonts() {
        for name in fontFiles {
            guard let url = Bundle.main.url(forResource: name, withExtension: "ttf") else { continue }
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
        }
    }
}

// MARK: - Motion

extension Animation {
    /// Reanimated `withSpring({ stiffness, damping, mass })`, the house spring (`CL_SPRING`).
    static let clSpring = Animation.interpolatingSpring(mass: Double(Cl.Springs.Cl.mass), stiffness: Double(Cl.Springs.Cl.stiffness), damping: Double(Cl.Springs.Cl.damping))

    static func cl(_ curve: [CGFloat], _ ms: CGFloat) -> Animation {
        .timingCurve(Double(curve[0]), Double(curve[1]), Double(curve[2]), Double(curve[3]), duration: Double(ms) / 1000)
    }

    static var clPress: Animation { .cl(Cl.Easings.standard, Cl.Timings.press) }
}

extension Color {
    /// Linear sRGB mix (Reanimated `interpolateColor`).
    static func mix(_ a: Color, _ b: Color, _ t: CGFloat) -> Color {
        var (ar, ag, ab, aa): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
        var (br, bg, bb, ba): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
        UIColor(a).getRed(&ar, green: &ag, blue: &ab, alpha: &aa)
        UIColor(b).getRed(&br, green: &bg, blue: &bb, alpha: &ba)
        let t = min(max(t, 0), 1)
        return Color(.sRGB, red: ar + (br - ar) * t, green: ag + (bg - ag) * t, blue: ab + (bb - ab) * t, opacity: aa + (ba - aa) * t)
    }
}

// MARK: - Text

enum ClTone {
    case body, secondary, tertiary, accent, careful, warm, ok, onAccent, onCareful
    /// App themes: accent / status tones used as text are their readable `-text` shades (identical in Dark).
    var color: Color { ClTheme.tone(self, island: false) }
}

/// `ClText`: a typographic ROLE plus a TONE, with RN's line box (the role's lineHeight is the
/// row height, text centred in it). Sizes follow Dynamic Type relative to body, as RN text does.
struct ClText: View {
    let text: String
    var role: Cl.TypeRole = Cl.Roles.body
    var tone: ClTone = .body
    var color: Color? = nil
    var align: TextAlignment = .leading
    var lines: Int? = nil
    var uppercase = false
    @Environment(\.clIsland) private var island   // app themes: a dark island paints Dark

    init(_ text: String, _ role: Cl.TypeRole = Cl.Roles.body, tone: ClTone = .body, color: Color? = nil, align: TextAlignment = .leading, lines: Int? = nil, uppercase: Bool = false) {
        self.text = text; self.role = role; self.tone = tone; self.color = color; self.align = align; self.lines = lines; self.uppercase = uppercase
    }

    /// Settings → Accessibility → Font, and iOS Bold Text (custom faces ignore `legibilityWeight` unless the app swaps them).
    @ObservedObject private var a11y = A11yStore.shared
    @Environment(\.legibilityWeight) private var weight

    var body: some View {
        let f = a11y.face(role.postScriptName, bold: weight == .bold)
        let size = role.size * f.scale
        let ui = UIFont(name: f.name, size: size) ?? .systemFont(ofSize: size)
        let extra = max(0, role.lineHeight - ui.lineHeight)
        Text(uppercase ? text.uppercased() : text)
            .font(.custom(f.name, size: size, relativeTo: .body))
            .tracking(role.tracking)
            .lineSpacing(extra)
            .padding(.vertical, extra / 2)
            .foregroundStyle(color.map { ClTheme.readableText($0, island: island) } ?? ClTheme.tone(tone, island: island))
            .multilineTextAlignment(align)
            .lineLimit(lines)
    }
}

// MARK: - Icons

/// One icon of the generated set: absolute M/L/C/Q/Z paths on a 24-unit grid.
struct ClIcon {
    struct P {
        let d: String
        let fill: Bool
        let stroke: Bool
    }
    let paths: [P]
}

private var pathCache = [String: Path]()

func parseIconPath(_ d: String) -> Path {
    if let p = pathCache[d] { return p }
    var path = Path()
    var nums: [CGFloat] = []
    var cmd: Character = " "
    func flush() {
        switch cmd {
        case "M": path.move(to: CGPoint(x: nums[0], y: nums[1]))
        case "L": path.addLine(to: CGPoint(x: nums[0], y: nums[1]))
        case "C": path.addCurve(to: CGPoint(x: nums[4], y: nums[5]), control1: CGPoint(x: nums[0], y: nums[1]), control2: CGPoint(x: nums[2], y: nums[3]))
        case "Q": path.addQuadCurve(to: CGPoint(x: nums[2], y: nums[3]), control: CGPoint(x: nums[0], y: nums[1]))
        case "Z": path.closeSubpath()
        default: break
        }
        nums.removeAll(keepingCapacity: true)
    }
    var token = ""
    for ch in d {
        if ch.isLetter && ch != "e" {
            if !token.isEmpty { nums.append(CGFloat(Double(token) ?? 0)); token = "" }
            if cmd != " " { flush() }
            cmd = ch
        } else if ch == " " || ch == "," {
            if !token.isEmpty { nums.append(CGFloat(Double(token) ?? 0)); token = "" }
        } else {
            token.append(ch)
        }
    }
    if !token.isEmpty { nums.append(CGFloat(Double(token) ?? 0)) }
    if cmd != " " { flush() }
    pathCache[d] = path
    return path
}

struct ClIconView: View {
    let icon: ClIcon
    var size: CGFloat = 20
    var color: Color = Cl.Colors.text
    var strokeWidth: CGFloat = 2.2
    @Environment(\.clIsland) private var island   // app themes: accent / status icons read on light grounds

    var body: some View {
        let color = ClTheme.readableIcon(color, island: island)
        Canvas { ctx, sz in
            let s = sz.width / 24
            ctx.scaleBy(x: s, y: s)
            for p in icon.paths {
                let path = parseIconPath(p.d)
                if p.fill { ctx.fill(path, with: .color(color)) }
                if p.stroke { ctx.stroke(path, with: .color(color), style: StrokeStyle(lineWidth: strokeWidth, lineCap: .round, lineJoin: .round)) }
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

// MARK: - Typing dots

/// Three dots hopping 4 pt in turn (1.1 s loop, 150 ms stagger) — RN `ClTypingDots`.
struct ClTypingDots: View {
    var color: Color = Cl.Colors.onLume
    var dot: CGFloat = 7
    var gap: CGFloat = 5
    @ClReduceMotion private var reduceMotion
    @AmbientActive private var ambient

    var body: some View {
        if reduceMotion || ClStill.on {
            HStack(spacing: gap) { ForEach(0..<3, id: \.self) { _ in Circle().fill(color).frame(width: dot, height: dot) } }
        } else {
            loop
        }
    }

    private var loop: some View {
        TimelineView(.animation(paused: !ambient)) { tl in   // only while visible (Ambient.swift)
            let clock = tl.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: Double(Cl.Timings.typingDots) / 1000) / (Double(Cl.Timings.typingDots) / 1000)
            HStack(spacing: gap) {
                ForEach(0..<3, id: \.self) { i in
                    Circle().fill(color).frame(width: dot, height: dot).offset(y: Self.hop((clock - Double(i) * Double(Cl.Timings.typingDotsStagger / Cl.Timings.typingDots) + 1).truncatingRemainder(dividingBy: 1)))
                }
            }
        }
    }

    static func hop(_ phase: Double) -> CGFloat {
        let s = { (t: Double) in t * t * (3 - 2 * t) }
        if phase < 0.3 { return CGFloat(-4 * s(phase / 0.3)) }
        if phase < 0.6 { return CGFloat(-4 * (1 - s((phase - 0.3) / 0.3))) }
        return 0
    }
}

/// DEV/UI-test only: `CL_DEV_STILL=1` pauses the ambient loops (brand sway, nav float, typing
/// dots, pings…). XCUITest waits for the app to go idle before every tap and the loops never let
/// it; with this set the driver can tap. Never set in a shipping build.
enum ClStill { static let on = DevHooks.env["CL_DEV_STILL"] != nil }
