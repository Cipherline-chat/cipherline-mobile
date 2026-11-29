import Foundation

// App themes (docs/specs/app-themes.md §3): desktop colour tokens → the phone's design-token roles.
//
// Pure (Foundation only) so CipherlineLogicTests can pin it against the desktop fixtures without the app or the core.
// `ClTheme.resolve` (ClTheme.swift) is the ONE place the app turns a core theme into the palette on screen; it feeds the
// core's `ThemePaletteFfi` through `ClThemeMap.roles` / `ClThemeMap.ext` below. Twin of Android `ClTheme.resolve`
// (design/ClTheme.kt): every rule here is that function's, line for line.

/// One colour as 0…1 sRGB components.
struct ClRGBA: Equatable, Hashable {
    var r: Double, g: Double, b: Double, a: Double

    /// 0xAARRGGBB (the core's `ThemePaletteFfi` colours).
    init(argb v: UInt32) {
        a = Double((v >> 24) & 0xFF) / 255; r = Double((v >> 16) & 0xFF) / 255
        g = Double((v >> 8) & 0xFF) / 255; b = Double(v & 0xFF) / 255
    }
    init(r: Double, g: Double, b: Double, a: Double = 1) { self.r = r; self.g = g; self.b = b; self.a = a }

    /// `#rgb`, `#rrggbb` or `#rrggbbaa` (the core stores every theme colour as lower-case `#rrggbb`). nil for anything else.
    init?(hex: String) {
        var s = hex.trimmingCharacters(in: .whitespaces)
        guard s.hasPrefix("#") else { return nil }
        s.removeFirst()
        if s.count == 3 { s = s.map { "\($0)\($0)" }.joined() }
        guard s.count == 6 || s.count == 8, let v = UInt64(s, radix: 16) else { return nil }
        if s.count == 6 { self.init(argb: 0xFF00_0000 | UInt32(v)) } else { self.init(r: Double((v >> 24) & 0xFF) / 255, g: Double((v >> 16) & 0xFF) / 255, b: Double((v >> 8) & 0xFF) / 255, a: Double(v & 0xFF) / 255) }
    }

    /// The same colour at another opacity (clamped to 0…1).
    func alpha(_ x: Double) -> ClRGBA { ClRGBA(r: r, g: g, b: b, a: min(max(x, 0), 1)) }

    /// Linear sRGB mix (desktop `color-mix(in srgb, …)`).
    static func mix(_ x: ClRGBA, _ y: ClRGBA, _ t: Double) -> ClRGBA {
        ClRGBA(r: x.r + (y.r - x.r) * t, g: x.g + (y.g - x.g) * t, b: x.b + (y.b - x.b) * t, a: x.a + (y.a - x.a) * t)
    }

    /// WCAG relative luminance (alpha ignored).
    var luminance: Double {
        func lin(_ c: Double) -> Double { c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
        return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }
}

/// A theme as the core hands it over, by DESKTOP token name (`abyss`, `lume-text`, `glow-soft` …; 0xAARRGGBB).
struct ClThemeInput {
    var id: String
    var customId: String?
    var name: String
    var scheme: String
    var highContrast: Bool
    var nameMinContrast: Double
    var elevated: Bool
    var colors: [String: UInt32]
    var bootGradient: [UInt32]

    func c(_ token: String) -> ClRGBA { ClRGBA(argb: colors[token] ?? 0xFFFF_00FF) }
}

enum ClThemeMap {
    /// The call-stage green: constant in every theme (the call screen is a dark island).
    static let okGreen = ClRGBA(argb: 0xFF22_C55E)

    /// Glow strength relative to Dark's (`glow-lume` alpha .22): Midnight whispers, High contrast has none. 0…1.
    static func glowStrength(_ t: ClThemeInput) -> Double { min(max(t.c("glow-soft").a / 0.22, 0), 1) }

    /// Every theme-following role (`ClTokenColors` field names; `clThemeTokenKeys` lists them all), spec §3.
    static func roles(_ t: ClThemeInput) -> [String: ClRGBA] {
        let light = t.scheme == "light", hc = t.highContrast
        let abyss = t.c("abyss"), deep = t.c("deep"), surface = t.c("surface"), raise = t.c("raise"), border = t.c("border")
        let lume = t.c("lume"), flash = t.c("flash"), glow = t.c("glow"), ok = t.c("ok")
        let text = t.c("text"), muted = t.c("muted"), faint = t.c("faint"), onLume = t.c("on-lume"), onFlash = t.c("on-flash")
        let scrim = t.c("scrim"), borderStrong = t.c("border-strong")
        let k = glowStrength(t)
        let backdrop = light ? scrim : scrim.alpha(0.62)
        let g = okGreen
        return [
            "colorsAbyss": abyss, "colorsDeep": deep, "colorsSurface": surface, "colorsRaise": raise, "colorsBorder": border, "colorsSink": t.c("sink"),
            "colorsLume": lume, "colorsLumeHi": t.c("lume-hi"), "colorsLumePress": t.c("lume-press"), "colorsLumeDeep": t.c("lume-deep"),
            "colorsLumeTint": t.c("lume-tint"), "colorsOnLume": onLume,
            "colorsFlash": flash, "colorsFlashPress": t.c("flash-press"), "colorsFlashDeep": t.c("flash-deep"), "colorsFlashTint": t.c("flash-tint"), "colorsOnFlash": onFlash,
            "colorsGlow": glow, "colorsOnGlow": t.c("on-glow"), "colorsOk": ok, "colorsDanger": t.c("danger"),
            "colorsSpeakingRing": g,
            "colorsText": text, "colorsMuted": muted, "colorsFaint": faint,
            "semanticSurfacePage": abyss, "semanticSurfacePanel": deep, "semanticSurfaceCard": deep, "semanticSurfaceInput": surface,
            "semanticSurfaceHover": raise, "semanticBorderHairline": border, "semanticTextBody": text, "semanticTextSecondary": muted,
            "semanticTextTertiary": faint, "semanticAccent": lume, "semanticAccentOn": onLume, "semanticCareful": flash, "semanticCarefulOn": onFlash,
            "semanticWarm": glow, "semanticOnline": ok,
            "washesHover": t.c("overlay-hover"), "washesLumeHover": lume.alpha(0.10), "washesFlashHover": flash.alpha(0.13), "washesGlowHover": glow.alpha(0.12),
            "washesModalBackdrop": backdrop, "washesDeepShadow": t.c("shade").alpha(0.5),
            "glowLumeSoft": t.c("glow-soft"), "glowLumeHot": t.c("glow-hot"),
            "glowRailActivePill": lume.alpha(0.45 * k), "glowRailActiveHalo": lume.alpha(0.18 * k), "glowFocusPunchPeak": lume.alpha(0.3 * k),
            "glowLiveOnLow": lume.alpha(0.20), "glowLiveOnHigh": lume.alpha(0.48), "glowLiveOffLow": flash.alpha(0.22), "glowLiveOffHigh": flash.alpha(0.55),
            "glowIncomingCallRing": lume, "glowMascotDropShadow": lume.alpha(0.45 * k),
            "glassNavPill": light ? deep.alpha(0.82) : ClRGBA.mix(abyss, deep, 0.5).alpha(0.42),
            "glassNavPillRim": hc ? borderStrong : light ? borderStrong.alpha(0.45) : lume.alpha(0.22),
            "glassBar": deep.alpha(light ? 0.88 : 0.72),
            "glassSheetScrim": backdrop, "glassModalScrim": backdrop,
            "statusOnline": t.c("ok-dot"), "statusAway": t.c("idle-dot"), "statusDnd": t.c("dnd-dot"), "statusOffline": t.c("offline-dot"),
            "seaGlassLumeCap": lume.alpha(0.08), "seaGlassLumeRing": lume.alpha(0.22), "seaGlassLumeLabel": light ? t.c("lume-text").alpha(0.72) : lume.alpha(0.45),
            "seaGlassLumeL1": lume.alpha(0.06), "seaGlassLumeL2": lume.alpha(0.04),
            "seaGlassFlashCap": flash.alpha(0.08), "seaGlassFlashRing": flash.alpha(0.22), "seaGlassFlashLabel": light ? t.c("flash-text").alpha(0.72) : flash.alpha(0.45),
            "seaGlassFlashL1": flash.alpha(0.06), "seaGlassFlashL2": flash.alpha(0.04),
            "seaGlassOkCap": g.alpha(0.08), "seaGlassOkRing": g.alpha(0.22), "seaGlassOkLabel": g.alpha(0.45), "seaGlassOkL1": g.alpha(0.06), "seaGlassOkL2": g.alpha(0.04),
        ]
    }

    /// Desktop tokens the mobile set lacks (accent-as-text, presence dots, code, overlays), by their `ClExtColors` names.
    static let extKeys: [(String, String)] = [
        ("bright", "bright"), ("shade", "shade"), ("dotHole", "dot-hole"), ("borderStrong", "border-strong"),
        ("lumeText", "lume-text"), ("flashText", "flash-text"), ("glowText", "glow-text"), ("okText", "ok-text"), ("dangerText", "danger-text"),
        ("infoText", "info-text"), ("lumeUi", "lume-ui"), ("okDot", "ok-dot"), ("idleDot", "idle-dot"), ("dndDot", "dnd-dot"), ("offlineDot", "offline-dot"),
        ("codeText", "code-text"), ("codeKw", "code-kw"), ("codeStr", "code-str"), ("codeNum", "code-num"), ("codeLit", "code-lit"),
        ("codeType", "code-type"), ("codeAdd", "code-add"), ("codeDel", "code-del"),
        ("overlayHover", "overlay-hover"), ("overlayPress", "overlay-press"), ("scrim", "scrim"),
    ]

    static func ext(_ t: ClThemeInput) -> [String: ClRGBA] {
        var out: [String: ClRGBA] = [:]
        for (k, d) in extKeys { out[k] = t.c(d) }
        return out
    }

    /// Status bar / keyboard / `UIUserInterfaceStyle`: light content on a dark ground. Decided by the theme's `abyss`
    /// luminance (Android StatusBarTone), which agrees with `scheme` for every built-in and every guarded custom theme.
    static func wantsLightAppearance(_ t: ClThemeInput) -> Bool { t.scheme == "light" || t.c("abyss").luminance > 0.45 }
}

/// Which OS state "Sync with system" reads (spec §7): iOS dark appearance + Increase Contrast.
enum ClSystemAppearance {
    /// `(systemDark, systemMoreContrast)` for the core's `theme_for_preference` / `theme_active_palette`. An unspecified style
    /// (no trait yet) counts as dark: the app's default, so the first frame never flashes light.
    static func flags(style: Int, increaseContrast: Bool) -> (dark: Bool, moreContrast: Bool) {
        // UIUserInterfaceStyle raw values: 0 unspecified, 1 light, 2 dark.
        (style != 1, increaseContrast)
    }
}

/// Every user-visible sentence of the theme screens that is built from parts (spec §5), so the wording is pinned by tests.
enum ThemeCopy {
    static let maxThemes = 24
    static let noteMax = 300
    static let nameMax = 40

    static func baseLabel(_ base: String) -> String { base == "dark" ? "Dark" : "Light" }

    /// A library tile: "Dark base · glow" / "Light base" / "Previewing".
    static func tileDescription(base: String, glow: Bool, previewing: Bool) -> String {
        previewing ? "Previewing" : "\(baseLabel(base)) base\(glow ? " · glow" : "")"
    }

    /// The chat card's meta: "Dark · glow" / "Light".
    static func cardMeta(base: String, glow: Bool) -> String { "\(baseLabel(base))\(glow ? " · glow" : "")" }

    /// The import result's meta: "Dark base, glow" / "Light base".
    static func importMeta(base: String, glow: Bool) -> String { "\(baseLabel(base)) base\(glow ? ", glow" : "")" }

    static func createTile(full: Bool, loading: Bool) -> String {
        if loading { return "Your themes are loading…" }
        return full ? "You have 24 themes. Delete one to add another." : "Nine colours, a live preview, used exactly as you pick them."
    }

    /// The editor's bottom status line: only a real error (a save failure, an invalid colour); nil otherwise. There is no
    /// readability verdict any more (owner 2026-11-26, desktop 7a3af7486: colours are used exactly as picked).
    static func editorStatus(ok: Bool, errorText: String = "", saveError: String?) -> String? {
        if let saveError { return saveError }
        if !ok { return errorText.isEmpty ? "These colours cannot be used." : errorText }
        return nil
    }

    /// The editor's intro line (desktop CustomThemeEditor subtitle).
    static let editorIntro = "Pick a few colours. Cipherline works out the rest and uses yours exactly as picked."

    /// The editor's fine print about the colours that are not part of a theme (desktop wording since 7a3af7486).
    static let statusColoursNote = "Verified, warning and status colours are not part of a theme: they keep their meaning and stay visible on your backgrounds."

    /// Which colour a knob's contrast readout is measured against (indices into the 9 knobs): Text / Secondary text on Panels,
    /// Text on accent on Accent. nil = no readout. The readout is INFORMATION only: it never blocks Save or changes a colour.
    static let knobKeys = ["bg", "panel", "surface", "text", "muted", "accent", "onAccent", "danger", "border"]
    static func ratioAgainst(_ knob: String) -> Int? {
        switch knob { case "text", "muted": return 1; case "onAccent": return 5; default: return nil }
    }

    static func deleteBody(inUse: Bool) -> String {
        inUse ? "This is the theme you are using. Cipherline goes back to its base theme. It is also removed from your other devices."
            : "It is also removed from your other devices."
    }

    /// The Theme card's intro (safe preview, owner 2026-11-26).
    static let cardIntro = "How Cipherline looks on this device. Profile cards, celebrations and the call stage stay dark in every theme. Tap a theme to try it: press Keep to use it, or it goes back by itself."

    /// Two tiles a row on a phone, three on a wide screen (≥ 520 pt of card width).
    static func columns(width: Double) -> Int { width >= 520 ? 3 : 2 }

    /// The theme link card's three buttons (spec §5.5).
    struct CardButtons: Equatable {
        var preview: String, previewEnabled: Bool
        var save: String, saveEnabled: Bool
        var use: String, useEnabled: Bool
    }
    static func cardButtons(saved: Bool, inUse: Bool, previewing: Bool, full: Bool) -> CardButtons {
        CardButtons(
            preview: previewing ? "Previewing" : "Preview", previewEnabled: !inUse,
            save: saved ? "Saved" : "Save", saveEnabled: !saved && !full,
            use: inUse ? "In use" : saved ? "Use" : "Save and use", useEnabled: !inUse && (saved || !full)
        )
    }
    /// The card's status after Save / Save and use.
    static func cardSaved(name: String) -> String { "Saved to your themes as \(name)." }
    /// "Use" / "Save and use" go through the safe preview: the bar asks to Keep it.
    static func cardUsing(name: String, wasSaved: Bool) -> String { wasSaved ? "Trying \(name). Press Keep to use it." : "Saved. Trying \(name): press Keep to use it." }
    static func cardError(full: Bool, loading: Bool) -> String {
        if loading { return "Your themes are still loading." }
        return full ? "You have 24 themes. Delete one to add another." : "Could not save this theme."
    }
    static func sentTo(_ name: String) -> String { "Sent to \(name). They can preview it and save it from your DM." }
}

// ── Role / username colours as text (desktop utils/roleColor.ts readableNameColor) ──────────────────────────────────
/// Dark shows a role colour exactly as picked (`nameMinContrast` 1); a light theme keeps the hue + saturation and darkens it
/// (a dark one lightens it) until it clears the theme's `nameMinContrast` against the hardest of page / panel / sunk well.
/// Pure (logic-tested in `NameColorTests`).
enum ClNameColor {
    static func luminance(_ c: ClRGBA) -> Double {
        func ch(_ v: Double) -> Double { v <= 0.03928 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4) }
        return 0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
    }
    static func contrast(_ a: ClRGBA, _ b: ClRGBA) -> Double {
        let x = luminance(a), y = luminance(b)
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }
    private static func hsl(_ c: ClRGBA) -> (Double, Double, Double) {
        let mx = max(c.r, c.g, c.b), mn = min(c.r, c.g, c.b), l = (mx + mn) / 2
        if mx == mn { return (0, 0, l) }
        let d = mx - mn, s = l > 0.5 ? d / (2 - mx - mn) : d / (mx + mn)
        var h: Double
        switch mx { case c.r: h = (c.g - c.b) / d + (c.g < c.b ? 6 : 0); case c.g: h = (c.b - c.r) / d + 2; default: h = (c.r - c.g) / d + 4 }
        h /= 6
        return (h, s, l)
    }
    private static func rgb(_ h: Double, _ s: Double, _ l: Double) -> ClRGBA {
        if s == 0 { return ClRGBA(r: l, g: l, b: l) }
        func hue(_ p: Double, _ q: Double, _ t0: Double) -> Double {
            var t = t0; if t < 0 { t += 1 }; if t > 1 { t -= 1 }
            if t < 1 / 6 { return p + (q - p) * 6 * t }; if t < 1 / 2 { return q }; if t < 2 / 3 { return p + (q - p) * (2 / 3 - t) * 6 }; return p
        }
        let q = l < 0.5 ? l * (1 + s) : l + s - l * s, p = 2 * l - q
        return ClRGBA(r: hue(p, q, h + 1 / 3), g: hue(p, q, h), b: hue(p, q, h - 1 / 3))
    }
    /// The readable shade of `color` for text on `grounds` (the theme's abyss / deep / sink), or `color` itself when it clears.
    static func readable(_ color: ClRGBA, minRatio: Double, grounds: [ClRGBA]) -> ClRGBA {
        guard minRatio > 1, let first = grounds.first else { return color }
        let light = luminance(grounds.count > 1 ? grounds[1] : first) > 0.4
        // The hardest ground: on a light theme the darkest, on a dark one the lightest.
        let bg = grounds.reduce(first) { (luminance($1) < luminance($0)) == light ? $1 : $0 }
        if contrast(color, bg) >= minRatio { return color }
        let (h, s, _) = hsl(color)
        var lo = 0.0, hi = 1.0
        for _ in 0..<24 {
            let mid = (lo + hi) / 2
            let ok = contrast(rgb(h, s, mid), bg) >= minRatio
            if light { if ok { lo = mid } else { hi = mid } } else { if ok { hi = mid } else { lo = mid } }
        }
        return rgb(h, s, light ? lo : hi)
    }
}
