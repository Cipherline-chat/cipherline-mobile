import Combine
import SwiftUI
import UIKit

/// App themes on the phone (docs/specs/app-themes.md): which theme is on screen, the live preview, and the library as UI
/// state. Every rule (validation, links, library, sync) is in the core; this keeps the screens in step with it.
/// Twin of Android `ui/AppThemes.kt`. The device's choice is read synchronously before the first frame (`boot`).
@MainActor
final class AppThemes: ObservableObject {
    static let shared = AppThemes()

    /// What a preview shows: a built-in preference (incl. "system"), or a custom theme (saved in the library, or not).
    enum PreviewTarget: Equatable {
        case builtin(pref: String, name: String)
        case custom(def: ThemeDefFfi, libraryId: String?)
        var name: String { switch self { case let .builtin(_, n): return n; case let .custom(d, _): return d.name } }
    }

    /// A theme shown on the whole app for a while (desktop startThemePreview), with the safe-preview countdown
    /// (`ThemePreviewSession`): Keep makes it the device's theme, anything else goes back. Memory only: a restart is the real theme.
    struct Preview: Equatable {
        let target: PreviewTarget
        let palette: ThemePaletteFfi
        let seq: Int
        var def: ThemeDefFfi? { if case let .custom(d, _) = target { return d }; return nil }
        var libraryId: String? { if case let .custom(_, id) = target { return id }; return nil }
        var builtinPref: String? { if case let .builtin(p, _) = target { return p }; return nil }
        var name: String { target.name }
    }

    @Published private(set) var preview: Preview?
    @Published private(set) var choice: ThemeChoiceFfi?
    @Published private(set) var library: [StoredThemeFfi] = []
    /// False until the library has been read from the signed-in account (the picker says "Your themes are loading…").
    @Published private(set) var loaded = false
    /// The palette the device would show without a preview.
    @Published private(set) var real: ThemePaletteFfi?
    /// A status line for the preview bar (Keep's failure), tied to the preview it belongs to.
    @Published var previewNote: (seq: Int, text: String)?
    /// Whole seconds left on the preview's countdown, published on its own object (`ThemePreviewClock`) so the per-second
    /// update re-renders only the bar, never the app root that observes AppThemes.
    private var previewSecondsLeft: Int {
        get { ThemePreviewClock.shared.secondsLeft }
        set { if ThemePreviewClock.shared.secondsLeft != newValue { ThemePreviewClock.shared.secondsLeft = newValue } }
    }
    /// Bumped on every switch: iOS 16 (no Observation) rebuilds the root on it.
    @Published private(set) var generation = 0
    /// The theme on screen wants a light appearance (status bar, keyboard, system sheets).
    @Published private(set) var lightAppearance = false

    private var systemDark = true
    private var moreContrast = false
    private var seq = 0
    /// The countdown rules (pure, logic-tested).
    private var session = ThemePreviewSession<PreviewTarget>()
    private var clock: Timer?
    /// iOS 16 rebuilds the whole root on a theme switch; the Theme screen's onDisappear during that rebuild is not "leaving".
    private var rebuildGrace = false
    var previewDurationMs: Int64 { session.durationMs }
    private func nowMs() -> Int64 { Int64(ProcessInfo.processInfo.systemUptime * 1000) }
    private var cache: [ThemePaletteFfi: ClPalette] = [:]
    private var events: AnyCancellable?
    private var observers: [NSObjectProtocol] = []
    private var screenTraits: Any?

    private init() {}

    private func paletteOf(_ t: ThemePaletteFfi) -> ClPalette {
        if let p = cache[t] { return p }
        if cache.count > 16 { cache.removeAll() }
        // Total: a theme missing an essential colour (or with clear / unreadable ones) paints Dark, never a blank palette.
        let usable = ThemeApplyPlan.usable(colors: ClTheme.input(t).colors)
        if !usable { NSLog("[theme] resolve: \(t.id) is missing a colour, painting Dark instead") }
        let p = usable ? ClTheme.resolve(t) : ClTheme.dark
        cache[t] = p
        return p
    }

    /// The OS state "Sync with system" follows (spec §7): iOS dark appearance + Increase Contrast. The app's windows carry the
    /// theme's appearance (and Info.plist pins Dark for the launch screen), so neither a window's trait nor UIScreen's (which
    /// takes the app's pinned style once a window exists — measured on the simulator) is the device setting: the WINDOW SCENE's
    /// trait is. Before the first scene exists (App.init), UIScreen still reports the device setting.
    private func readSystem() {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let style = scene?.traitCollection.userInterfaceStyle ?? UIScreen.main.traitCollection.userInterfaceStyle
        let f = ClSystemAppearance.flags(style: style.rawValue, increaseContrast: UIAccessibility.isDarkerSystemColorsEnabled)
        systemDark = f.dark
        moreContrast = f.moreContrast
    }

    /// Before the first frame (CipherlineApp.init): the stored theme on the very first frame (no flash of Dark).
    func boot() {
        NSLog("[theme] boot")
        readSystem()
        refresh()
        watchSystem()
    }

    /// Once the engine is open (AppRoot): re-read on own-data changes (sync, restore) and on sign-in / sign-out.
    func attach() {
        readSystem()
        watchSystem()
        watchScenes()
        guard events == nil else { refresh(); return }
        events = Core.shared.events.receive(on: DispatchQueue.main).sink { e in
            MainActor.assumeIsolated {
                switch e {
                case let .ownDataChanged(slot) where slot == "themes": AppThemes.shared.refresh()
                case .sessionEnded: AppThemes.shared.endPreview(); AppThemes.shared.refresh()
                default: break
                }
            }
        }
        refresh()
    }

    private func watchSystem() {
        guard observers.isEmpty else { return }
        let nc = NotificationCenter.default
        observers.append(nc.addObserver(forName: UIAccessibility.darkerSystemColorsStatusDidChangeNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { AppThemes.shared.systemChanged() }
        })
        // A window made later (lock screen, call / PiP helpers, alerts) takes the theme's appearance too.
        observers.append(nc.addObserver(forName: UIWindow.didBecomeVisibleNotification, object: nil, queue: .main) { n in
            MainActor.assumeIsolated {
                guard let w = n.object as? UIWindow else { return }
                let pal = ClTheme.palette
                if w.overrideUserInterfaceStyle != (pal.lightAppearance ? .light : .dark) { w.overrideUserInterfaceStyle = pal.lightAppearance ? .light : .dark }
            }
        })
        // iOS 16: appearance switched from Control Center / Settings shows up when the app becomes active again.
        observers.append(nc.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { AppThemes.shared.systemChanged() }
        })
        watchScenes()
    }

    /// iOS 17+: appearance switched while the app stays active (Control Center does not always deactivate it, scheduled
    /// Light/Dark never does) is the window scene's own trait change. Scenes exist only once the UI is up (attach()).
    private func watchScenes() {
        guard #available(iOS 17.0, *), screenTraits == nil else { return }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        guard !scenes.isEmpty else { return }
        screenTraits = scenes.map {
            $0.registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (_: UIWindowScene, _: UITraitCollection) in
                MainActor.assumeIsolated { AppThemes.shared.systemChanged() }
            }
        }
    }

    /// Re-read the device choice + library from the core and put the right theme on screen.
    func refresh() {
        guard !RnMigration.pending() else { return }
        let engine = Core.shared.engine
        choice = engine.themeChoice()
        let signedIn = engine.isSignedIn()
        library = signedIn ? engine.themeLibrary() : []
        loaded = signedIn
        real = engine.themeActivePalette(systemDark: systemDark, systemMoreContrast: moreContrast)
        // A previewed library theme follows a synced edit of itself; a deleted one keeps showing until it ends.
        if let p = preview, let lid = p.libraryId, let e = library.first(where: { $0.id == lid }), e.def != p.def {
            preview = Preview(target: .custom(def: e.def, libraryId: lid), palette: e.theme, seq: p.seq)
        }
        // A previewed built-in follows the OS for "Sync with system".
        if let p = preview, let pref = p.builtinPref {
            let pal = themeForPreference(pref: pref, systemDark: systemDark, systemMoreContrast: moreContrast)
            if pal != p.palette { preview = Preview(target: p.target, palette: pal, seq: p.seq) }
        }
        apply()
    }

    private func apply(_ why: String = "refresh") {
        guard let target = preview?.palette ?? real else { NSLog("[theme] apply(\(why)): nothing to show yet"); return }
        let pal = paletteOf(target)
        var observation = false
        if #available(iOS 17.0, *) { observation = true }
        // Item 3: opening the picker re-applies; the same palette does nothing at all (no repaint, no window work).
        guard case let .show(rebuildRoot) = ThemeApplyPlan.step(samePalette: ClTheme.palette === pal, observation: observation) else { return }
        NSLog("[theme] apply(\(why)): \(pal.customId ?? pal.id)\(preview != nil ? " (preview)" : "")")
        ClTheme.show(pal)
        if lightAppearance != pal.lightAppearance { lightAppearance = pal.lightAppearance }
        applyWindows()
        // iOS 16 rebuilds the root (`.id(generation)`): once per switch, on the next run-loop turn, so a switch made from inside
        // a sheet / page transition never swaps the root mid-transition; two switches in one turn rebuild once.
        if rebuildRoot && !rebuildQueued {
            rebuildQueued = true
            rebuildGrace = true
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    let t = AppThemes.shared
                    t.rebuildQueued = false
                    t.generation += 1
                    NSLog("[theme] root rebuild \(t.generation)")
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { MainActor.assumeIsolated { AppThemes.shared.rebuildGrace = false } }
                }
            }
        } else if !rebuildRoot { generation += 1 }
    }
    private var rebuildQueued = false

    /// UIKit behind every page (keyboard gaps, rotation, sheet edges): the theme's ground, and the app's appearance
    /// (status bar, keyboard, system sheets and alerts). The ground goes ONLY on the app's own windows: UIKit's keyboard /
    /// text-effects windows sit above the app and painting them opaque blanked the whole screen (item 3, ThemeApplyPlan).
    func applyWindows() {
        let pal = ClTheme.palette
        var left: [String] = []
        for scene in UIApplication.shared.connectedScenes {
            for w in (scene as? UIWindowScene)?.windows ?? [] {
                let cls = NSStringFromClass(type(of: w))
                if ThemeApplyPlan.paintsBackground(windowClass: cls) { w.backgroundColor = pal.abyssUI } else { left.append(cls) }
                w.overrideUserInterfaceStyle = pal.lightAppearance ? .light : .dark
            }
        }
        if !left.isEmpty { NSLog("[theme] windows: ground left off \(left.joined(separator: ", "))") }
    }

    func systemChanged() {
        let before = (systemDark, moreContrast)
        readSystem()
        if before != (systemDark, moreContrast), choice?.pref == "system" || preview?.builtinPref == "system" { refresh() }
    }

    // ── user actions (each ends a preview, like desktop's chooseBuiltinTheme / chooseCustomTheme) ──

    func chooseBuiltin(_ pref: String) {
        dropPreview()
        _ = Core.shared.engine.themeChooseBuiltin(pref: pref)
        refresh()
    }

    func chooseCustom(_ id: String) {
        dropPreview()
        _ = Core.shared.engine.themeChooseCustom(id: id)
        refresh()
    }

    // ── the safe preview (owner 2026-11-26): every pick is a preview with a Keep / Revert bar and a countdown ──

    /// A custom theme (theme card in chat, import, a tile's Preview / tap). Restarts the countdown when one runs.
    func startPreview(_ def: ThemeDefFfi, libraryId: String? = nil) {
        let palette = libraryId.flatMap { id in library.first { $0.id == id }?.theme } ?? themeCheck(def: def).theme
        guard let palette else { return }
        begin(.custom(def: def, libraryId: libraryId), palette)
    }

    /// A built-in tile on the Theme screen. Tapping the theme already in use ends any preview (back to it).
    func previewBuiltin(_ pref: String, label: String) {
        if choice?.kind == "builtin", choice?.pref == pref { revertPreview(); return }
        begin(.builtin(pref: pref, name: label), themeForPreference(pref: pref, systemDark: systemDark, systemMoreContrast: moreContrast))
    }

    /// A "Your themes" tile. Tapping the custom theme already in use ends any preview (back to it).
    func previewCustom(_ id: String) {
        if activeCustomId == id { revertPreview(); return }
        guard let e = library.first(where: { $0.id == id }) else { return }
        begin(.custom(def: e.def, libraryId: e.id), e.theme)
    }

    private func begin(_ target: PreviewTarget, _ palette: ThemePaletteFfi) {
        let r = session.start(target, nowMs: nowMs())
        seq = r.seq
        preview = Preview(target: target, palette: palette, seq: r.seq)
        previewNote = nil
        previewSecondsLeft = session.secondsLeft(nowMs: nowMs())
        NSLog("[theme] preview start")
        apply("preview")
        startClock()
        ThemePreviewOverlay.shared.sync(showing: true)
        UIAccessibility.post(notification: .announcement, argument: ThemePreviewCopy.announcement(name: target.name, secondsLeft: previewSecondsLeft, durationMs: session.durationMs))
    }

    /// Keep: the previewed theme becomes the device's theme the normal way. An unsaved custom theme is saved first.
    func keepPreview() {
        guard let p = preview else { return }
        switch p.target {
        case let .builtin(pref, _): _ = session.keep(); chooseBuiltin(pref)
        case let .custom(def, lid):
            if let lid, library.contains(where: { $0.id == lid }) { _ = session.keep(); chooseCustom(lid); return }
            // The countdown keeps running when the save fails (library full / loading): the note says why.
            if case let .failure(e) = saveAndUse(def) { previewNote = (p.seq, e.text) }
        }
    }

    /// Revert (the bar's button): back to the device's real theme.
    func revertPreview() { _ = session.revert(); endPreview() }

    /// Leaving the Theme screen while previewing goes back (not the iOS 16 root rebuild a switch itself causes).
    func leaveThemeScreen() {
        guard !rebuildGrace, session.leave() != nil else { return }
        endPreview()
    }

    /// Existing callers ("Stop previewing"): the same as Revert.
    func stopPreview() { revertPreview() }

    private func tickPreview() {
        if session.tick(nowMs: nowMs()) != nil { endPreview(); return }
        let left = session.secondsLeft(nowMs: nowMs())
        if left != previewSecondsLeft {
            previewSecondsLeft = left
            // VoiceOver: at 10 and 5 seconds left (the start was announced by begin), never every second.
            if left == 10 || left == 5, let p = preview {
                UIAccessibility.post(notification: .announcement, argument: ThemePreviewCopy.announcement(name: p.name, secondsLeft: left, durationMs: session.durationMs))
            }
        }
    }

    private func startClock() {
        stopClock()
        // Common run-loop mode: the countdown keeps going while a list is scrolled. In the background the timer pauses;
        // the first tick back reverts if the deadline passed.
        let t = Timer(timeInterval: 0.25, repeats: true) { _ in MainActor.assumeIsolated { AppThemes.shared.tickPreview() } }
        RunLoop.main.add(t, forMode: .common)
        clock = t
    }

    private func stopClock() { clock?.invalidate(); clock = nil }

    /// The preview is over (Revert / timeout / leave / sign-out): back to the device's real theme.
    fileprivate func endPreview() {
        let had = preview != nil
        dropPreview()
        guard had else { return }
        NSLog("[theme] preview end")
        apply("preview end")
    }

    /// Forget the preview without repainting (a real choice repaints itself through refresh()).
    private func dropPreview() {
        stopClock()
        session.clear()
        previewSecondsLeft = 0
        ThemePreviewOverlay.shared.sync(showing: false)
        preview = nil
        previewNote = nil
    }

    /// The library entry with this look (desktop sameThemeLook), if saved.
    func savedEntry(for def: ThemeDefFfi) -> StoredThemeFfi? { library.first { themeSameLook(a: $0.def, b: def) } }

    var activeCustomId: String? { choice?.kind == "custom" ? choice?.customId : nil }
    var full: Bool { library.count >= ThemeCopy.maxThemes }

    enum SaveError: Error { case loading, full, failed(String) }

    /// Save (desktop savePreviewedTheme / the card's Save): add once, keep everything else as it is.
    func save(_ def: ThemeDefFfi) -> Result<StoredThemeFfi, SaveError> {
        if let e = savedEntry(for: def) { return .success(e) }
        guard loaded else { return .failure(.loading) }
        guard !full else { return .failure(.full) }
        let w = Core.shared.engine.themeCreate(def: def)
        refresh()
        if w.ok, let t = w.theme { return .success(t) }
        return .failure(.failed(w.errorText.isEmpty ? "Could not save this theme." : w.errorText))
    }

    /// Save and use, no questions (Keep on an unsaved previewed theme).
    func saveAndUse(_ def: ThemeDefFfi) -> Result<StoredThemeFfi, SaveError> {
        let r = save(def)
        if case let .success(t) = r { chooseCustom(t.id) }
        return r
    }

    /// "Save and use" / "Use" buttons (import, theme card in chat): save, then put it on screen through the SAFE preview —
    /// Keep makes it the device's theme, otherwise it goes back. A theme the user cannot read can never stick.
    func saveAndTry(_ def: ThemeDefFfi) -> Result<StoredThemeFfi, SaveError> {
        let r = save(def)
        if case let .success(t) = r { startPreview(t.def, libraryId: t.id) }
        return r
    }

    /// What "Create theme" seeds from: the theme on screen (built-in colours, or a custom theme's base).
    func seed() -> ThemeDefFfi {
        if let r = real, r.customId != nil { return themeSeed(builtinId: nil, base: r.scheme) }
        return themeSeed(builtinId: real?.id ?? "dark", base: nil)
    }
}

extension AppThemes.SaveError {
    /// Spec §5.2 / §5.4 wording.
    var text: String {
        switch self {
        case .loading: return "Your themes are still loading."
        case .full: return "You have 24 themes. Delete one to add another."
        case let .failed(t): return t
        }
    }
}

/// Wraps the whole app (CipherlineApp): the app's appearance follows the theme (status bar, keyboard, system sheets);
/// iOS 16 rebuilds the root on a switch (no Observation there).
struct AppThemeHost<Content: View>: View {
    @ObservedObject private var themes = AppThemes.shared
    @ViewBuilder var content: () -> Content
    var body: some View {
        // The appearance is set on the windows (AppThemes.apply), not with preferredColorScheme: SwiftUI applies that to the
        // window SCENE, which is where "Sync with system" reads the device's own appearance.
        if #available(iOS 17.0, *) {
            content().onAppear { themes.applyWindows() }
        } else {
            content().id(themes.generation).onAppear { themes.applyWindows() }
        }
    }
}

/// The safe preview bar's own window: above the app's sheets and alerts (`.alert + 0.5`), below the lock screen
/// (`.alert + 1`, UI/ScreenLock.swift) and the snapshot cover (`.alert + 2`), so a locked phone never shows it. Transparent and
/// full screen: touches outside the bar fall through to the app. Never key (the keyboard and focus stay with the app). Its
/// class name is excluded from `AppThemes.applyWindows` painting (ThemeApplyPlan.previewWindowClass).
final class ThemePreviewWindow: UIWindow {
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard let hit = super.hitTest(point, with: event) else { return nil }
        return hit === rootViewController?.view ? nil : hit
    }
}

/// Keeps the status bar as the app has it while the overlay window sits on top.
private final class ThemePreviewHost: UIHostingController<ThemePreviewBar> {
    override var preferredStatusBarStyle: UIStatusBarStyle { AppThemes.shared.lightAppearance ? .darkContent : .lightContent }
}

@MainActor
final class ThemePreviewOverlay {
    static let shared = ThemePreviewOverlay()
    private var window: ThemePreviewWindow?

    func sync(showing: Bool) {
        if showing, window == nil {
            let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            guard let scene = scenes.first(where: { $0.activationState == .foregroundActive }) ?? scenes.first else { return }
            let w = ThemePreviewWindow(windowScene: scene)
            w.windowLevel = UIWindow.Level(rawValue: UIWindow.Level.alert.rawValue + 0.5)
            w.backgroundColor = .clear
            let host = ThemePreviewHost(rootView: ThemePreviewBar())
            host.view.backgroundColor = .clear
            w.rootViewController = host
            w.isHidden = false
            window = w
        } else if !showing, let w = window {
            w.isHidden = true
            window = nil
        }
    }
}

/// The SAFE preview bar (owner 2026-11-26): "Previewing <Theme>", a countdown, Keep and Revert. It must stay readable and
/// tappable under ANY theme — black on black, zero contrast, a theme that hides every button — so it is drawn OUTSIDE the
/// theme system on purpose: fixed high-contrast colours (`PreviewBarInk`), the system font at its own size (the app's text
/// settings and theme never reach it; Dynamic Type is honoured up to xxxLarge so it cannot overflow), no opacity, in its own
/// window (`ThemePreviewOverlay`) above every page, sheet and alert. Buttons are ≥ 44 pt (48). VoiceOver: labelled buttons, and
/// announcements at the start and at 10 / 5 seconds left (AppThemes). No animation at all (Reduce Motion safe by construction).
struct ThemePreviewBar: View {
    @ObservedObject private var themes = AppThemes.shared
    @ObservedObject private var clock = ThemePreviewClock.shared

    var body: some View {
        VStack(spacing: 0) {
            Spacer(minLength: 0)
            if let cur = themes.preview { bar(cur) }
        }
        .dynamicTypeSize(.medium ... .xxxLarge)
        .environment(\.colorScheme, .dark)
    }

    private func bar(_ cur: AppThemes.Preview) -> some View {
        let note = themes.previewNote.flatMap { $0.seq == cur.seq ? $0.text : nil }
        let shape = RoundedRectangle(cornerRadius: 18, style: .continuous)
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(ThemePreviewCopy.title(cur.name))
                    .font(.system(.body).weight(.bold)).foregroundColor(PreviewBarInk.ink).lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityAddTraits(.isHeader)
                Text(ThemePreviewCopy.countdown(clock.secondsLeft))
                    .font(.system(.subheadline).weight(.medium).monospacedDigit()).foregroundColor(PreviewBarInk.ink).lineLimit(1)
                    .accessibilityLabel("\(clock.secondsLeft) seconds left")
            }
            if let note { Text(note).font(.system(.subheadline)).foregroundColor(PreviewBarInk.ink).fixedSize(horizontal: false, vertical: true) }
            HStack(spacing: 10) {
                barButton("Revert", label: ThemePreviewCopy.revertLabel, filled: false) { themes.revertPreview() }
                barButton("Keep", label: ThemePreviewCopy.keepLabel(cur.name), filled: true) { themes.keepPreview() }
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 12)
        .background(PreviewBarInk.ground, in: shape)
        .overlay(shape.strokeBorder(PreviewBarInk.frame, lineWidth: 2))
        // White inner frame + black outer ring: the bar's edge shows on a white, a black or any coloured page.
        .padding(2)
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).strokeBorder(PreviewBarInk.halo, lineWidth: 2))
        .frame(maxWidth: 520)
        .padding(.horizontal, 12).padding(.bottom, 12)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Theme preview: \(cur.name)")
    }

    private func barButton(_ text: String, label: String, filled: Bool, action: @escaping () -> Void) -> some View {
        let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        return Button(action: action) {
            Text(text)
                .font(.system(.body).weight(.bold)).foregroundColor(filled ? PreviewBarInk.keepInk : PreviewBarInk.ink).lineLimit(1)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(filled ? PreviewBarInk.keepFill : PreviewBarInk.ground, in: shape)
                .overlay(shape.strokeBorder(PreviewBarInk.frame, lineWidth: 2))
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

/// The preview countdown, seconds left (0 = none). Its own object: only the bar re-renders every second.
@MainActor
final class ThemePreviewClock: ObservableObject {
    static let shared = ThemePreviewClock()
    @Published var secondsLeft = 0
}

/// Fixed colours, NOT theme tokens (see ThemePreviewBar).
private enum PreviewBarInk {
    static let ground = Color(.sRGB, red: 0x10 / 255, green: 0x10 / 255, blue: 0x10 / 255, opacity: 1)
    static let ink = Color(.sRGB, red: 1, green: 1, blue: 1, opacity: 1)
    static let frame = Color(.sRGB, red: 1, green: 1, blue: 1, opacity: 1)
    static let halo = Color(.sRGB, red: 0, green: 0, blue: 0, opacity: 1)
    static let keepFill = Color(.sRGB, red: 1, green: 1, blue: 1, opacity: 1)
    static let keepInk = Color(.sRGB, red: 0, green: 0, blue: 0, opacity: 1)
}
