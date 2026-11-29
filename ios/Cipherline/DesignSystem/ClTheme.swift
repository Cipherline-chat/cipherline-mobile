import Observation
import SwiftUI
import UIKit

// ── App themes (docs/specs/app-themes.md) ───────────────────────────────────────────────────
//
// The whole app paints from `Cl.Colors` / `Cl.Semantic` / `Cl.Washes` / `Cl.Glow` / `Cl.Glass` / `Cl.Status` /
// `Cl.SeaGlass` (ClTokens.swift, generated). Those are GETTERS on `ClTheme.palette`, one observable value: a theme switch
// writes it once and every view whose body (or ViewModifier / ButtonStyle body) read a colour is invalidated by SwiftUI's
// Observation tracking — no screen is edited to follow a theme, and nothing runs per frame. iOS 16 has no Observation:
// there the app's root is rebuilt on a switch (AppThemeHost, `.id(generation)`), which drops navigation state; iOS 17+
// keeps everything in place.
//
// Dark islands (spec §4: call stage, profile cards, celebrations) read `ClDark.*` (static Dark tokens) and set
// `.clIsland()` so the design components (`ClText` tones) paint Dark inside them.

/// Desktop tokens the mobile token set lacks (accent-as-text, presence dots, code, overlays).
struct ClExtColors {
    let bright: Color, shade: Color, dotHole: Color, borderStrong: Color
    let lumeText: Color, flashText: Color, glowText: Color, okText: Color, dangerText: Color, infoText: Color
    let lumeUi: Color, okDot: Color, idleDot: Color, dndDot: Color, offlineDot: Color
    let codeText: Color, codeKw: Color, codeStr: Color, codeNum: Color, codeLit: Color, codeType: Color, codeAdd: Color, codeDel: Color
    let overlayHover: Color, overlayPress: Color, scrim: Color

    init(_ m: [String: ClRGBA]) {
        func c(_ k: String) -> Color { m[k].map(Color.init(clRGBA:)) ?? .clear }
        bright = c("bright"); shade = c("shade"); dotHole = c("dotHole"); borderStrong = c("borderStrong")
        lumeText = c("lumeText"); flashText = c("flashText"); glowText = c("glowText"); okText = c("okText"); dangerText = c("dangerText"); infoText = c("infoText")
        lumeUi = c("lumeUi"); okDot = c("okDot"); idleDot = c("idleDot"); dndDot = c("dndDot"); offlineDot = c("offlineDot")
        codeText = c("codeText"); codeKw = c("codeKw"); codeStr = c("codeStr"); codeNum = c("codeNum"); codeLit = c("codeLit")
        codeType = c("codeType"); codeAdd = c("codeAdd"); codeDel = c("codeDel")
        overlayHover = c("overlayHover"); overlayPress = c("overlayPress"); scrim = c("scrim")
    }
}

/// One resolved theme, as the app paints it.
final class ClPalette {
    let tokens: ClTokenColors
    let ext: ClExtColors
    /// Built-in id, or a custom theme's base id.
    let id: String
    /// A custom theme's library id.
    let customId: String?
    let name: String
    let isLight: Bool
    let highContrast: Bool
    /// Light's soft drop shadows instead of glows.
    let elevated: Bool
    let nameMinContrast: Double
    /// Status bar, keyboard, system sheets: light appearance (dark icons / keys).
    let lightAppearance: Bool
    /// The window background behind every page (UIKit): the theme's `abyss`.
    let abyssUI: UIColor
    /// The first-paint backdrop (desktop boot gradient; the window background is its last stop).
    let bootGradient: [Color]
    /// Page, panel and sunk well (role / username colours are made readable against the hardest of them).
    let grounds: [ClRGBA]

    init(tokens: ClTokenColors, ext: ClExtColors, input t: ClThemeInput) {
        self.tokens = tokens; self.ext = ext
        id = t.id; customId = t.customId; name = t.name; isLight = t.scheme == "light"; highContrast = t.highContrast
        elevated = t.elevated; nameMinContrast = t.nameMinContrast
        lightAppearance = ClThemeMap.wantsLightAppearance(t)
        let a = t.c("abyss")
        abyssUI = UIColor(red: a.r, green: a.g, blue: a.b, alpha: 1)
        bootGradient = t.bootGradient.map { Color(clRGBA: ClRGBA(argb: $0)) }
        grounds = [t.c("abyss"), t.c("deep"), t.c("sink")]
    }
}

extension Color {
    init(clRGBA c: ClRGBA) { self = Color(.sRGB, red: c.r, green: c.g, blue: c.b, opacity: c.a) }
    /// A stored theme colour (`#rrggbb`); a value that is not one paints clear.
    init(themeHex: String) { self = ClRGBA(hex: themeHex).map(Color.init(clRGBA:)) ?? .clear }
}

/// iOS 17+: the observable holder SwiftUI tracks (reading `palette` in a body subscribes that view).
@available(iOS 17.0, *)
@Observable final class ClThemeStore {
    static let shared = ClThemeStore()
    var palette: ClPalette = ClTheme.dark
}

enum ClTheme {
    /// The core's theme by desktop token name (ClThemeMap's input).
    static func input(_ t: ThemePaletteFfi) -> ClThemeInput {
        let c: [String: UInt32] = [
            "abyss": t.abyss, "deep": t.deep, "surface": t.surface, "raise": t.raise, "border": t.border, "sink": t.sink,
            "lume": t.lume, "lume-hi": t.lumeHi, "lume-press": t.lumePress, "lume-deep": t.lumeDeep, "on-lume": t.onLume,
            "flash": t.flash, "flash-press": t.flashPress, "flash-deep": t.flashDeep, "on-flash": t.onFlash,
            "glow": t.glow, "on-glow": t.onGlow, "ok": t.ok, "danger": t.danger, "text": t.text, "muted": t.muted, "faint": t.faint,
            "border-strong": t.borderStrong, "bright": t.bright, "shade": t.shade, "dot-hole": t.dotHole,
            "lume-text": t.lumeText, "flash-text": t.flashText, "glow-text": t.glowText, "ok-text": t.okText, "danger-text": t.dangerText,
            "info-text": t.infoText, "lume-ui": t.lumeUi, "ok-dot": t.okDot, "idle-dot": t.idleDot, "dnd-dot": t.dndDot, "offline-dot": t.offlineDot,
            "pure-white": t.pureWhite, "pure-black": t.pureBlack,
            "code-text": t.codeText, "code-kw": t.codeKw, "code-str": t.codeStr, "code-num": t.codeNum, "code-lit": t.codeLit,
            "code-type": t.codeType, "code-add": t.codeAdd, "code-del": t.codeDel, "keys-alert": t.keysAlert, "keys-ink": t.keysInk,
            "lume-tint": t.lumeTint, "flash-tint": t.flashTint, "scrim-egg": t.scrimEgg, "scrim-egg-core": t.scrimEggCore,
            "overlay-hover": t.overlayHover, "overlay-press": t.overlayPress, "scrim": t.scrim,
            "glow-soft": t.glowSoft, "glow-hot": t.glowHot,
        ]
        return ClThemeInput(id: t.id, customId: t.customId, name: t.name, scheme: t.scheme, highContrast: t.highContrast,
                            nameMinContrast: t.nameMinContrast, elevated: t.elevated, colors: c, bootGradient: t.bootGradient)
    }

    /// THE single place the final palette is produced from a core theme (spec §3). A custom theme's colours arrive exactly as
    /// picked (no readability guard since 2026-11-26, desktop 7a3af7486) and nothing here corrects them; a colour-affecting
    /// accessibility transform (accessibility lane) goes on this function's result, in one hunk.
    static func resolve(_ t: ThemePaletteFfi) -> ClPalette {
        let i = input(t)
        let roles = ClThemeMap.roles(i)
        let tokens = ClTokenColors(roles: { roles[$0].map(Color.init(clRGBA:)) })
        return ClPalette(tokens: tokens, ext: ClExtColors(ClThemeMap.ext(i)), input: i)
    }

    /// Dark (desktop values), before the core has answered and for the dark islands.
    static let dark: ClPalette = resolve(themeBuiltin(id: "dark"))
    /// High contrast dark (call-popups-dark): the islands' palette while a high-contrast theme is active.
    static let hcDark: ClPalette = resolve(themeBuiltin(id: "hc-dark"))

    /// The dark islands' palette (call stage and everything that opens from it, profile cards, celebrations): Dark, or High
    /// contrast dark while a high-contrast theme (HC light, HC dark, Sync with system + Increase Contrast) is on. `ClDark.*`
    /// reads this; it reads `palette`, so an island view follows a switch between a normal and a high-contrast theme.
    static var island: ClPalette { palette.highContrast ? hcDark : dark }

    /// The palette a design component paints with (call-popups-dark): the island's inside a dark island, else the theme.
    static func here(island isIsland: Bool) -> ClPalette { isIsland ? island : palette }

    /// iOS 16 (and reads off the main thread): the last palette shown.
    private static var current: ClPalette?

    /// The palette on screen. In a SwiftUI body this read subscribes the view (iOS 17+).
    static var palette: ClPalette {
        if #available(iOS 17.0, *) { return ClThemeStore.shared.palette }
        return current ?? dark
    }
    static var tokens: ClTokenColors { palette.tokens }
    static var ext: ClExtColors { palette.ext }

    /// Put a theme on screen (one observable write; no-op for the same palette object).
    @MainActor static func show(_ p: ClPalette) {
        guard current !== p else { return }
        current = p
        if #available(iOS 17.0, *) { ClThemeStore.shared.palette = p }
    }

    /// A colour used AS TEXT (spec §3 "Text tones"): accent / status fills become their readable `-text` tokens and white
    /// (the strongest text in Dark) becomes `bright`. Identity in Dark (built-in); in Light the darker shades read.
    static func readableText(_ c: Color, island: Bool = false) -> Color {
        let p = here(island: island)
        if !p.isLight && !p.highContrast && p.customId == nil { return c }
        let t = p.tokens
        if c == t.colorsOnLume || c == t.colorsOnFlash || c == t.colorsOnGlow { return c }
        switch c {
        case t.colorsLume, t.colorsLumeHi: return p.ext.lumeText
        case t.colorsFlash: return p.ext.flashText
        case t.colorsGlow: return p.ext.glowText
        case t.colorsOk, t.colorsSpeakingRing: return p.ext.okText
        case t.colorsDanger: return p.ext.dangerText
        case .white: return p.isLight ? p.ext.bright : c
        default: return c
        }
    }

    /// A colour used as an ICON / indicator: accent → `lume-ui` (3:1), status fills → their text shades. Identity in Dark.
    static func readableIcon(_ c: Color, island: Bool = false) -> Color {
        let p = here(island: island)
        if !p.isLight && !p.highContrast && p.customId == nil { return c }
        let t = p.tokens
        if c == t.colorsOnLume || c == t.colorsOnFlash || c == t.colorsOnGlow { return c }
        switch c {
        case t.colorsLume, t.colorsLumeHi: return p.ext.lumeUi
        case t.colorsFlash: return p.ext.flashText
        case t.colorsGlow: return p.ext.glowText
        case t.colorsOk: return p.ext.okText
        case t.colorsDanger: return p.ext.dangerText
        default: return c   // white stays white: icons on media / filled caps (Android maps it; iOS draws those over pictures)
        }
    }

    /// A role / username colour (`#rrggbb`) as text here (desktop readableNameColor): exact in Dark, darkened on a light theme
    /// (lightened on Midnight / HC) until it clears the theme's `nameMinContrast`. nil for none / not a colour.
    static func nameColor(_ hex: String?, island: Bool = false) -> Color? {
        guard let hex, let c = ClRGBA(hex: hex) else { return nil }
        let p = here(island: island)
        return Color(clRGBA: ClNameColor.readable(c, minRatio: p.nameMinContrast, grounds: p.grounds))
    }

    /// A tone's colour (`ClText`): accent / status tones read as their `-text` shades; inside a dark island, Dark's.
    static func tone(_ tone: ClTone, island: Bool) -> Color {
        let p = here(island: island)
        let t = p.tokens
        switch tone {
        case .body: return t.colorsText
        case .secondary: return t.colorsMuted
        case .tertiary: return t.colorsFaint
        case .accent: return p.ext.lumeText
        case .careful: return p.ext.flashText
        case .warm: return p.ext.glowText
        case .ok: return p.ext.okText
        case .onAccent: return t.colorsOnLume
        case .onCareful: return t.colorsOnFlash
        }
    }
}

// ── Desktop tokens the generated set lacks, on the same `Cl.Colors` namespace ────────────────
extension Cl.Colors {
    static var bright: Color { ClTheme.palette.ext.bright }
    static var shade: Color { ClTheme.palette.ext.shade }
    static var dotHole: Color { ClTheme.palette.ext.dotHole }
    static var borderStrong: Color { ClTheme.palette.ext.borderStrong }
    static var lumeText: Color { ClTheme.palette.ext.lumeText }
    static var flashText: Color { ClTheme.palette.ext.flashText }
    static var glowText: Color { ClTheme.palette.ext.glowText }
    static var okText: Color { ClTheme.palette.ext.okText }
    static var dangerText: Color { ClTheme.palette.ext.dangerText }
    static var infoText: Color { ClTheme.palette.ext.infoText }
    static var lumeUi: Color { ClTheme.palette.ext.lumeUi }
    static var overlayHover: Color { ClTheme.palette.ext.overlayHover }
    static var overlayPress: Color { ClTheme.palette.ext.overlayPress }
    static var scrim: Color { ClTheme.palette.ext.scrim }
    static var codeText: Color { ClTheme.palette.ext.codeText }
    static var codeKw: Color { ClTheme.palette.ext.codeKw }
    static var codeStr: Color { ClTheme.palette.ext.codeStr }
}

// ── Dark islands ─────────────────────────────────────────────────────────────────────────────
private struct ClIslandKey: EnvironmentKey { static let defaultValue = false }
extension EnvironmentValues {
    /// True inside a dark island (call stage, profile cards, celebrations): design components paint Dark.
    var clIsland: Bool { get { self[ClIslandKey.self] } set { self[ClIslandKey.self] = newValue } }
}
extension View {
    /// Leaves a dark island: for a sheet presented FROM one (Report / Add to group / Invite from a profile card), which is an
    /// ordinary themed sheet. Without it the island's environment leaks into the sheet and its text paints Dark's white on
    /// the theme's light sheet.
    func clThemed() -> some View { environment(\.clIsland, false).environment(\.colorScheme, ClTheme.palette.lightAppearance ? .light : .dark) }
    /// Marks a dark island (spec §4): text tones inside paint Dark, and system controls see a dark appearance.
    func clIsland() -> some View { environment(\.clIsland, true).environment(\.colorScheme, .dark) }

    /// call-popups-dark: a sheet / full-screen cover opened FROM a dark island (a call). Put it OUTSIDE `ClPopupHost` (so the popup
    /// surface reads the island too): island environment, and the presentation itself dark — its UIKit appearance (grabber, keyboard,
    /// system lists / buttons / alerts inside it), which a SwiftUI environment value cannot reach. `.preferredColorScheme` is not
    /// used: SwiftUI applies it to the window scene (the whole app behind the call would turn dark — see AppThemeHost).
    func clIslandPresentation() -> some View {
        clIsland().background(ClDarkPresentation().frame(width: 0, height: 0).accessibilityHidden(true))
    }

    /// The opposite, for a themed page / sheet that a call opens but that is not part of the call (Report a problem, a server's
    /// Calls-channel sheet drawn by the call overlay): leaves the island, takes the theme's appearance.
    func clLeaveIsland() -> some View {
        environment(\.clIsland, false).environment(\.colorScheme, ClTheme.palette.isLight ? .light : .dark)
    }
}

/// Sets `overrideUserInterfaceStyle = .dark` on the presented view controller (sheet / cover) this view lives in.
private struct ClDarkPresentation: UIViewRepresentable {
    final class Anchor: UIView {
        override func didMoveToWindow() { super.didMoveToWindow(); apply() }
        func apply() {
            var r: UIResponder? = self
            while let n = r {
                if var vc = n as? UIViewController, vc.presentingViewController != nil {
                    while let p = vc.parent { vc = p }   // the presented controller itself, not a child inside it
                    if vc.overrideUserInterfaceStyle != .dark { vc.overrideUserInterfaceStyle = .dark }
                    return
                }
                r = n.next
            }
        }
    }
    func makeUIView(context: Context) -> Anchor { let v = Anchor(); v.isUserInteractionEnabled = false; return v }
    func updateUIView(_ v: Anchor, context: Context) { v.apply() }
}

// ── Lazy rows follow a theme switch ──────────────────────────────────────────────────────────
/// A lazy container (`LazyVStack`, `LazyVGrid`, `List`) runs a `ForEach` row closure LATER, outside the enclosing view's body,
/// so the colours that closure reads (`Cl.Colors.surface` as a background, a colour passed to `ClIconView`) are not tracked by
/// Observation: after a theme switch the rows already built keep the OLD theme while new ones get the new one (owner: "some of
/// the buttons to message or call a friend are dark and some are light"). Wrapping the row in `ClTracked` evaluates it inside
/// a view body of its own, which Observation tracks, so the row repaints in place (state and scroll kept). iOS 16 rebuilds the
/// root on a switch anyway.
struct ClTracked<Content: View>: View {
    @ViewBuilder let content: () -> Content
    init(@ViewBuilder _ content: @escaping () -> Content) { self.content = content }
    var body: some View { content() }
}
