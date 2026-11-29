import Combine
import CoreText
import SwiftUI
import UIKit

/// Settings → Accessibility, applied app-wide (desktop staging `components/a11y/A11yRuntime.tsx` + `utils/a11y`; spec
/// `docs/specs/accessibility.md`; Android twin `design/A11y.kt`). The RULES are the core's (`ClEngine.a11yPrefs()`,
/// `setA11ySetting`, `setA11yMotion` and the pure `a11y*` functions); this file only carries the stored choices to the screen:
///  - `A11yStore.shared`: the account's choices (reloaded on sign-in / sign-out / storage reopen / app foreground), the
///    device-level Interface size (`UserDefaults` `uiScale`, never backed up, like desktop) and what iOS says (Reduce Motion,
///    Differentiate Without Colour, the 12/24-hour clock).
///  - `@ClReduceMotion` (replaces `@Environment(\.accessibilityReduceMotion)` everywhere): iOS Reduce Motion always wins;
///    "Always reduce" adds it. `@ClCelebrationReduced`: also when Celebrations and effects is off.
///  - `A11yRoot` (on the root view): Interface size as a Dynamic Type step (iOS has no app-level point density; see
///    `A11yMath.typeIndex`), held to what the screen can lay out.
///  - Fonts: `A11yStore.face` swaps the app's Nunito / Fredoka for the chosen face (ClText, inputs, message text) and
///    applies iOS Bold Text (custom fonts do not follow `legibilityWeight` by themselves).
///  - `messageRole` (size × Dynamic Type within the core's cap, line + letter spacing), `clock(…)`, `noticeMs`, `imageMode`.
/// Colour is not touched here: desktop has no colour-changing accessibility setting (high contrast is a theme, owned by the
/// themes work).
final class A11yStore: ObservableObject {
    static let shared = A11yStore()

    /// Desktop's defaults (an unreadable or signed-out store reads as these).
    static let defaults = A11yPrefsFfi(msgTextPx: 15, density: "cozy", font: "default", leading: "normal", tracking: "normal",
                                       focusAlways: false, underlineLinks: false, timeFormat: "auto", toast: "normal", groupGap: nil,
                                       groupGapEffective: 12, reduceMotion: "system", animatedImages: nil, effects: true)

    @Published private(set) var prefs = A11yStore.defaults
    /// The phone's mirror of desktop's legacy "Automatically play GIFs" (`appearance.autoplay_gifs`).
    @Published private(set) var legacyAutoplayGifs = true
    /// iOS Reduce Motion, kept live.
    @Published private(set) var osReduced = UIAccessibility.isReduceMotionEnabled
    /// iOS Differentiate Without Colour, kept live (→ links underlined regardless of the in-app switch).
    @Published private(set) var osDifferentiate = UIAccessibility.shouldDifferentiateWithoutColor
    /// The phone's own 12/24-hour clock (Settings → General → Date & Time), refreshed on locale / time changes.
    @Published private(set) var system24h = A11yStore.readSystem24h()
    /// Interface size as stored on THIS device (desktop: device-level `uiScale`).
    @Published private(set) var uiScaleStored: Int
    /// Home ambience / Marine snow (moved here from Appearance). Stored under the core keys desktop's backup maps
    /// (`appearance.ambient_motion` / `appearance.seasonal_effects`); the `@AppStorage` copies the drawing code reads are kept in step.
    @Published private(set) var ambience = true
    @Published private(set) var snow = true
    /// Cached core answer for the current prefs + OS state.
    @Published private(set) var reduced = UIAccessibility.isReduceMotionEnabled

    static let uiScaleKey = "uiScale"
    static let ambienceDefaultsKey = "cl.settings.ambient"
    static let snowDefaultsKey = "cl.seasonal.enabled"

    private var bag = Set<AnyCancellable>()

    private init() {
        uiScaleStored = Int(a11yUiScaleEffective(stored: UserDefaults.standard.string(forKey: A11yStore.uiScaleKey), max: 200))
        A11yStore.registerFonts()
        let nc = NotificationCenter.default
        nc.publisher(for: UIAccessibility.reduceMotionStatusDidChangeNotification).sink { [weak self] _ in
            self?.osReduced = UIAccessibility.isReduceMotionEnabled; self?.recompute()
        }.store(in: &bag)
        nc.publisher(for: UIAccessibility.differentiateWithoutColorDidChangeNotification).sink { [weak self] _ in
            self?.osDifferentiate = UIAccessibility.shouldDifferentiateWithoutColor
        }.store(in: &bag)
        for n in [NSLocale.currentLocaleDidChangeNotification, UIApplication.significantTimeChangeNotification] {
            nc.publisher(for: n).receive(on: DispatchQueue.main).sink { [weak self] _ in self?.system24h = A11yStore.readSystem24h(); A11yClock.reset() }.store(in: &bag)
        }
        // A backup restore or a settings change from elsewhere lands while the app is in the background more often than not.
        nc.publisher(for: UIApplication.willEnterForegroundNotification).sink { [weak self] _ in self?.reload() }.store(in: &bag)
        recompute()
    }

    // ── reading / writing ────────────────────────────────────────────────────────────────────

    /// Re-reads the account's choices (after sign-in, sign-out, a restore). Main thread (the store is read from views).
    func reload() {
        let e = Core.shared.engine
        let p = e.a11yPrefs()
        let g = e.setting(key: "appearance.autoplay_gifs").flatMap { Bool($0) } ?? true
        let amb = e.setting(key: SeaMotion.key).flatMap { Bool($0) } ?? UserDefaults.standard.object(forKey: A11yStore.ambienceDefaultsKey) as? Bool ?? true
        let sn = e.setting(key: Seasonal.key).flatMap { Bool($0) } ?? UserDefaults.standard.object(forKey: A11yStore.snowDefaultsKey) as? Bool ?? true
        if p != prefs { prefs = p }
        if g != legacyAutoplayGifs { legacyAutoplayGifs = g }
        if amb != ambience { ambience = amb }
        if sn != snow { snow = sn }
        UserDefaults.standard.set(amb, forKey: A11yStore.ambienceDefaultsKey)
        UserDefaults.standard.set(sn, forKey: A11yStore.snowDefaultsKey)
        A11yClock.reset()
        recompute()
    }

    /// One readability value under desktop's key (e.g. `cipherline_a11y_font`); applied at once, stored validated by the core.
    func set(_ key: String, _ value: String?) {
        guard Core.shared.engine.setA11ySetting(key: key, value: value) else { return }
        prefs = Core.shared.engine.a11yPrefs()
        A11yClock.reset()
        recompute()
    }

    /// A Motion & effects field (`reduce` | `images` | `effects`). Animated images also mirror the legacy GIF switch
    /// (desktop `setImageMode`: `always` → true).
    func setMotion(_ field: String, _ value: String) {
        guard Core.shared.engine.setA11yMotion(field: field, value: value) else { return }
        if field == "images" {
            try? Core.shared.engine.setSetting(key: "appearance.autoplay_gifs", value: String(value == "always"))
            legacyAutoplayGifs = value == "always"
        }
        prefs = Core.shared.engine.a11yPrefs()
        recompute()
    }

    func setUiScale(_ percent: Int) {
        guard a11yUiScaleSteps().contains(UInt32(percent)) else { return }
        UserDefaults.standard.set(String(percent), forKey: A11yStore.uiScaleKey)
        uiScaleStored = percent
    }

    func setAmbience(_ on: Bool) {
        try? Core.shared.engine.setSetting(key: SeaMotion.key, value: String(on))
        UserDefaults.standard.set(on, forKey: A11yStore.ambienceDefaultsKey)
        ambience = on
    }

    func setSnow(_ on: Bool) {
        try? Core.shared.engine.setSetting(key: Seasonal.key, value: String(on))
        UserDefaults.standard.set(on, forKey: A11yStore.snowDefaultsKey)
        snow = on
    }

    private func recompute() {
        let r = a11yEffectiveReducedMotion(mode: prefs.reduceMotion, osReduced: osReduced)
        if r != reduced { reduced = r }
    }

    // ── derived ──────────────────────────────────────────────────────────────────────────────

    var celebrationReduced: Bool { reduced || !prefs.effects }
    var compact: Bool { prefs.density == "compact" }
    var groupGap: CGFloat { CGFloat(prefs.groupGapEffective) }
    var relaxed: Bool { prefs.leading == "relaxed" }
    var wide: Bool { prefs.tracking == "wide" }
    /// Underline links: the in-app switch, or iOS Differentiate Without Colour (a colour-only link is invisible to some).
    var underlineLinks: Bool { prefs.underlineLinks || osDifferentiate }
    /// Ambience / snow only while Celebrations and effects is on (desktop disables both switches then).
    var ambienceOn: Bool { ambience && prefs.effects }
    var snowOn: Bool { snow && prefs.effects }

    /// `always` | `hover` | `never` for `gif` | `emoji` | `avatar` (desktop `useImageMode`; core `effective_image_mode`).
    func imageMode(_ category: String) -> String {
        a11yImageMode(stored: prefs.animatedImages, category: category, legacyAutoplayGifs: legacyAutoplayGifs, reduced: reduced)
    }
    /// Profile pictures, banners and server icons only stop for "Never" (they keep their own rules otherwise).
    var avatarsMayAnimate: Bool { imageMode("avatar") != "never" }

    /// The largest Interface size this screen can lay out (points, after Display Zoom), and the one in effect.
    var uiScaleMax: Int {
        let b = UIScreen.main.bounds
        return Int(a11yUiScaleMax(widthDp: Float(b.width), heightDp: Float(b.height)))
    }
    var uiScaleEffective: Int { Int(a11yUiScaleEffective(stored: String(uiScaleStored), max: UInt32(uiScaleMax))) }

    /// The Dynamic Type step the app draws at: the phone's own, moved by Interface size.
    func typeSize(os: DynamicTypeSize) -> DynamicTypeSize {
        let all = DynamicTypeSize.allCases
        let i = A11yMath.typeIndex(osIndex: all.firstIndex(of: os) ?? A11yMath.defaultTypeIndex, uiPercent: uiScaleEffective)
        return all[A11yMath.clampIndex(i)]
    }

    /// The face for one of the app's PostScript names (Font + Bold Text). See `A11yMath.face`.
    func face(_ name: String, bold: Bool) -> (name: String, scale: CGFloat) { A11yMath.face(name, font: prefs.font, bold: bold) }

    /// Conversation text (desktop `--cl-msg-text-px` + readability.css): the chosen face, size × the core's factor on top of
    /// Dynamic Type (≤ 2.6× combined), Relaxed line spacing and Wide letter spacing. `sizeOnly` for pieces with their own
    /// base size (reply quote, system rows).
    func messageRole(_ base: Cl.TypeRole, dts: DynamicTypeSize, bold: Bool, sizeOnly: Bool = false) -> Cl.TypeRole {
        let i = DynamicTypeSize.allCases.firstIndex(of: dts) ?? A11yMath.defaultTypeIndex
        let factor = CGFloat(a11yMessageTextFactor(px: prefs.msgTextPx, osFontScale: Float(A11yMath.typeScale(i))))
        let f = face(base.postScriptName, bold: bold)
        let size = base.size * factor * f.scale
        let lh = A11yMath.messageLineHeight(base.lineHeight * f.scale, factor: factor, relaxed: !sizeOnly && relaxed)
        return Cl.TypeRole(postScriptName: f.name, size: size, lineHeight: lh, tracking: sizeOnly ? base.tracking : A11yMath.tracking(size: size, wide: wide, base: base.tracking))
    }

    /// How long an in-app notice stays (0 = until closed): Normal = `baseMs`, Long = twice, sticky = forever.
    func noticeMs(_ baseMs: UInt64) -> UInt64 { a11yToastDurationMs(baseMs: baseMs, pref: prefs.toast) }

    var uses24h: Bool { a11yUses24Hour(pref: prefs.timeFormat, system24h: system24h) }

    private static func readSystem24h() -> Bool {
        A11yMath.patternIs24h(DateFormatter.dateFormat(fromTemplate: "j", options: 0, locale: .current) ?? "h a")
    }

    // ── fonts (desktop readability.css: OFL faces bundled, nothing downloaded) ──
    private static func registerFonts() {
        let files: [(String, String)] = [
            ("a11y_lexend_400_normal", "ttf"), ("a11y_lexend_700_normal", "ttf"),
            ("a11y_opendyslexic_400_normal", "otf"), ("a11y_opendyslexic_700_normal", "otf"),
            ("msg_atkinson_hyperlegible_400_normal", "ttf"), ("msg_atkinson_hyperlegible_700_normal", "ttf"),
        ]
        for (n, ext) in files {
            guard let url = Bundle.main.url(forResource: n, withExtension: ext) else { continue }
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)   // already registered (message fonts) = harmless error
        }
    }
}

/// Every time of day the app writes ("9:41 PM" / "21:41") in the user's Time format (desktop: one formatter for all).
enum A11yClock {
    private static var cache: [String: DateFormatter] = [:]
    static func reset() { cache.removeAll() }
    static func time(_ d: Date, zone: TimeZone? = nil) -> String {
        let h24 = A11yStore.shared.uses24h
        let key = "\(h24)|\(zone?.identifier ?? "")"
        let f = cache[key] ?? {
            let f = DateFormatter()
            f.locale = .current
            if let zone { f.timeZone = zone }
            f.setLocalizedDateFormatFromTemplate(A11yMath.clockTemplate(h24: h24))
            cache[key] = f
            return f
        }()
        return f.string(from: d)
    }
}

/// Reduced motion as the app applies it: iOS Reduce Motion always wins on a phone; "Always reduce" adds it (owner decision O1).
/// Use instead of `@Environment(\.accessibilityReduceMotion)`.
@propertyWrapper
struct ClReduceMotion: DynamicProperty {
    @ObservedObject private var store = A11yStore.shared
    @Environment(\.accessibilityReduceMotion) private var os
    var wrappedValue: Bool { os || store.reduced }
}

/// Celebrations and effects: drawn as their still end state (reduced motion OR the effects switch off).
@propertyWrapper
struct ClCelebrationReduced: DynamicProperty {
    @ObservedObject private var store = A11yStore.shared
    @Environment(\.accessibilityReduceMotion) private var os
    var wrappedValue: Bool { os || store.celebrationReduced }
}

/// The root of every screen: Interface size (as a Dynamic Type step, held to what the screen lays out) and the account's
/// choices reloaded when the session changes.
struct A11yRoot: ViewModifier {
    @ObservedObject private var store = A11yStore.shared
    @Environment(\.dynamicTypeSize) private var os
    func body(content: Content) -> some View {
        content
            .dynamicTypeSize(store.typeSize(os: os))
            .onAppear { store.reload() }
            .onReceive(Core.shared.events) { e in if case .sessionEnded = e { store.reload() } }
            .onReceive(NotificationCenter.default.publisher(for: .clStorageReopened)) { _ in store.reload() }
    }
}

/// "Always show focus outline" (desktop `data-a11y-focus="on"`): a strong 2 pt lume ring 3 pt outside whatever has keyboard /
/// Switch Control focus. Off leaves the system's own focus indication alone.
struct ClFocusRing: ViewModifier {
    var radius: CGFloat = 12
    @ObservedObject private var store = A11yStore.shared
    @Environment(\.isFocused) private var focused
    func body(content: Content) -> some View {
        // No overlay at all unless the setting is on: an always-present overlay inside every control's label crashed SwiftUI's
        // layout (EXC_BREAKPOINT in explicitAlignment / SecondaryLayerGeometryQuery) on the settings panes.
        if store.prefs.focusAlways {
            content.overlay {
                if focused {
                    RoundedRectangle(cornerRadius: radius + 3, style: .continuous).strokeBorder(Cl.Colors.lume, lineWidth: 2).padding(-3)
                        .allowsHitTesting(false)
                }
            }
        } else {
            content
        }
    }
}

/// A role's font with the chosen Font and Bold Text applied, for text that is not a `ClText` (text fields, composers).
struct ClRoleFont: ViewModifier {
    let role: Cl.TypeRole
    var fixed = false
    @ObservedObject private var store = A11yStore.shared
    @Environment(\.legibilityWeight) private var weight
    func body(content: Content) -> some View {
        let f = store.face(role.postScriptName, bold: weight == .bold)
        content.font(fixed ? .custom(f.name, fixedSize: role.size * f.scale) : .custom(f.name, size: role.size * f.scale, relativeTo: .body))
    }
}

enum ClA11yTraits {
    /// VoiceOver "switch button" on iOS 17+ (it reads the on / off value as a switch); a plain button before.
    static var toggle: AccessibilityTraits { if #available(iOS 17.0, *) { return .isToggle } else { return .isButton } }
}

extension View {
    func clFocusRing(_ radius: CGFloat = 12) -> some View { modifier(ClFocusRing(radius: radius)) }
    func clFont(_ role: Cl.TypeRole, fixed: Bool = false) -> some View { modifier(ClRoleFont(role: role, fixed: fixed)) }
    /// A PostScript name + size (sites that build their font by hand).
    func clFont(_ name: String, size: CGFloat, fixed: Bool = false) -> some View {
        modifier(ClRoleFont(role: Cl.TypeRole(postScriptName: name, size: size, lineHeight: size, tracking: 0), fixed: fixed))
    }
}
