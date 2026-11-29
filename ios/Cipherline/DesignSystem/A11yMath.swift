import CoreGraphics

/// Pure glue between the core's accessibility answers (`cl_sync::a11y`, spec `docs/specs/accessibility.md`) and SwiftUI:
/// no core, no UIKit, so `CipherlineLogicTests` covers every mapping here (`A11yMathTests`). The RULES (validation, motion,
/// the message-text cap, the interface-size limit, pop-up timing, the 12/24-hour choice) stay in the core; this file only
/// translates them into what iOS draws with: Dynamic Type steps, PostScript font names, line and letter spacing.
enum A11yMath {
    // ── Interface size → Dynamic Type ──────────────────────────────────────────────────────────

    /// The body text size (pt) of each Dynamic Type step, in `DynamicTypeSize.allCases` order:
    /// xSmall … xxxLarge, then accessibility 1 … 5 (Apple HIG). `large` (17 pt) is the default.
    static let bodyPoints: [CGFloat] = [14, 15, 16, 17, 19, 21, 23, 28, 33, 40, 47, 53]
    static let defaultTypeIndex = 3

    /// How much bigger than the default the text at a step is (1.0 at `large`). This is the "OS font scale" the core's
    /// message-text cap is measured against.
    static func typeScale(_ index: Int) -> CGFloat { bodyPoints[clampIndex(index)] / bodyPoints[defaultTypeIndex] }

    /// iOS has no app-level point density (the Android twin multiplies `Density`): Interface size is carried by Dynamic Type
    /// instead. The step whose body size is nearest to the phone's own step × `percent` (ties go to the smaller one, so a
    /// step never lays out bigger than asked). 100 % is exactly the phone's own step.
    static func typeIndex(osIndex: Int, uiPercent: Int) -> Int {
        let os = clampIndex(osIndex)
        guard uiPercent != 100, uiPercent > 0 else { return os }
        let want = bodyPoints[os] * CGFloat(uiPercent) / 100
        var best = 0
        for i in bodyPoints.indices where abs(bodyPoints[i] - want) < abs(bodyPoints[best] - want) - 0.001 { best = i }
        return best
    }

    static func clampIndex(_ i: Int) -> Int { min(max(i, 0), bodyPoints.count - 1) }

    // ── Font (desktop `data-a11y-font`) and iOS Bold Text ───────────────────────────────────────

    /// Weight of each of the app's own faces (Nunito body, Fredoka display). Anything else (mono, per-message fonts, the
    /// accessibility faces themselves) is not the app's own and is never swapped.
    static let appFaceWeights: [String: Int] = [
        "Nunito-Regular": 400, "Nunito-Italic": 400, "Nunito-SemiBold": 600, "Nunito-Bold": 700, "Nunito-ExtraBold": 800,
        "Fredoka-Medium": 500, "Fredoka-SemiBold": 600,
    ]

    /// The bundled accessibility faces: regular + bold PostScript names, and desktop's `size-adjust`
    /// (OpenDyslexic is drawn very large for its size: 88 %, readability.css).
    static let faces: [String: (regular: String, bold: String, scale: CGFloat)] = [
        "atkinson": ("AtkinsonHyperlegible-Regular", "AtkinsonHyperlegible-Bold", 1),
        "lexend": ("Lexend-Regular", "Lexend-Bold", 1),
        "opendyslexic": ("OpenDyslexic-Regular", "OpenDyslexic-Bold", 0.88),
    ]

    /// Bold Text: one step heavier among the faces the app ships (Android adds 300 to the weight; this is the nearest real
    /// face). Faces with no heavier sibling stay as they are; unknown names are left alone.
    static let boldStep: [String: String] = [
        "Nunito-Regular": "Nunito-Bold", "Nunito-Italic": "Nunito-Bold", "Nunito-SemiBold": "Nunito-ExtraBold", "Nunito-Bold": "Nunito-ExtraBold",
        "Fredoka-Medium": "Fredoka-SemiBold",
        "AtkinsonHyperlegible-Regular": "AtkinsonHyperlegible-Bold", "Lexend-Regular": "Lexend-Bold", "OpenDyslexic-Regular": "OpenDyslexic-Bold",
        "JetBrainsMono-Regular": "JetBrainsMono-SemiBold",
    ]

    /// The face to draw `name` with, and the size multiplier that goes with it. `font` = the stored choice
    /// (`default` | `atkinson` | `lexend` | `opendyslexic`); `bold` = iOS Bold Text is on. Applying it to its own result
    /// changes nothing more for the face swap (an accessibility face is not the app's own); Bold Text is applied once by
    /// the caller (ClText / the message role), never to a name that already went through it.
    static func face(_ name: String, font: String, bold: Bool) -> (name: String, scale: CGFloat) {
        var out = name
        var scale: CGFloat = 1
        if let w = appFaceWeights[name], let f = faces[font] {
            out = w >= 600 ? f.bold : f.regular
            scale = f.scale
            if bold { out = f.bold }
            return (out, scale)
        }
        if bold { out = boldStep[name] ?? name }
        return (out, scale)
    }

    // ── Conversation text (desktop `--cl-msg-text-px`, readability.css) ─────────────────────────

    /// Line height for a conversation piece: size factor × (Relaxed = 1.25 × the line box).
    static func messageLineHeight(_ base: CGFloat, factor: CGFloat, relaxed: Bool) -> CGFloat { base * factor * (relaxed ? 1.25 : 1) }

    /// Letter spacing: Wide = .06 em (SwiftUI has no word spacing; desktop's .08em word spacing is left out, as on Android).
    static func tracking(size: CGFloat, wide: Bool, base: CGFloat) -> CGFloat { wide ? 0.06 * size : base }

    // ── Clock, pop-ups, sliders ─────────────────────────────────────────────────────────────────

    /// The `DateFormatter` template for a time of day ("9:41 PM" / "21:41"), localised by the formatter.
    static func clockTemplate(h24: Bool) -> String { h24 ? "Hm" : "hma" }

    /// Whether a localised short-time pattern (e.g. from `DateFormatter.dateFormat(fromTemplate: "j", …)`) is 24-hour.
    static func patternIs24h(_ pattern: String) -> Bool { !pattern.contains("a") && (pattern.contains("H") || pattern.contains("k")) }

    /// VoiceOver value of the Interface size slider (desktop `aria-valuetext`).
    static func uiScaleValueText(_ percent: Int, max: Int) -> String {
        percent > max ? "\(percent) percent, limited to \(max) percent by this screen" : "\(percent) percent"
    }

    static func textSizeValueText(_ px: Int) -> String { px == 15 ? "\(px) pixels, default" : "\(px) pixels" }

    static func gapValueText(_ px: Int, isDefault: Bool) -> String { "\(px) pixels" + (isDefault ? ", default" : "") }

    /// A slider index ↔ a step (desktop `uiScaleAt` / `uiScaleIndex`).
    static func stepAt(_ steps: [Int], _ index: Double) -> Int { steps[min(max(Int(index.rounded()), 0), steps.count - 1)] }
    static func indexOf(_ steps: [Int], _ value: Int, default d: Int) -> Int { steps.firstIndex(of: value) ?? steps.firstIndex(of: d) ?? 0 }
}
