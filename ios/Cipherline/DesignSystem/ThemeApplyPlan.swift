import Foundation

/// App themes: the pure decisions behind putting a theme on screen (`AppThemes.apply` / `applyWindows`). Logic-tested
/// (`ThemeApplyPlanTests`); no UIKit here so the test bundle can compile it.
///
/// Item 3 (owner, real iPhone, TestFlight of int): "going into the themes view … or previewing a theme … caused a blank
/// screen". Cause: `applyWindows` painted the theme's page colour on EVERY window of the scene — including UIKit's own
/// `UITextEffectsWindow` / `UIRemoteKeyboardWindow`, which exist once the keyboard has been up in this run and float ABOVE
/// the app as transparent full-screen windows. Painted opaque, they cover the whole app with a plain page-coloured sheet
/// (the app is alive underneath). A relaunch "fixed" it because those windows do not exist until the keyboard shows again.
/// Opening Appearance always re-applies the theme, so the first keyboard use followed by Theme / Preview hit it every time.
enum ThemeApplyPlan {
    /// Whether a window of this class gets the theme's page colour behind it. Only the app's own windows do: the plain
    /// `UIWindow`s (main window, lock window, snapshot cover) and any non-UIKit subclass (SwiftUI's own window class).
    /// UIKit's private windows (`UITextEffectsWindow`, `UIRemoteKeyboardWindow`, `_UI…`) must stay transparent.
    /// The safe theme preview bar's own window (`ThemePreviewWindow`) is the other exception: it is a transparent full-screen
    /// overlay whose bar draws in fixed colours; painted with the page colour it would cover the whole app.
    static func paintsBackground(windowClass: String) -> Bool {
        if windowClass == "UIWindow" { return true }
        let bare = windowClass.split(separator: ".").last.map(String.init) ?? windowClass
        if bare == previewWindowClass { return false }
        return !(bare.hasPrefix("UI") || bare.hasPrefix("_UI"))
    }

    /// The class name of the preview bar's window (UI/AppThemes.swift).
    static let previewWindowClass = "ThemePreviewWindow"


    /// The tokens a palette cannot be painted without (page, panels, text, accent, hairline).
    static let essential = ["abyss", "deep", "surface", "raise", "text", "muted", "lume", "on-lume", "border"]

    /// A theme from the core is used only when every essential colour is present and opaque; anything else (a damaged
    /// palette) falls back to Dark, never to a blank one. Colours are 0xAARRGGBB.
    ///
    /// Readability is NOT checked here any more (owner 2026-11-26, desktop 7a3af7486: "Let the users choose whatever colours
    /// they want"): text the colour of the page used to fall back to Dark, silently replacing the user's theme. A theme
    /// nobody can read now shows exactly as picked, and the safe preview bar (fixed colours, its own window) is how the user
    /// gets out of it.
    static func usable(colors: [String: UInt32]) -> Bool {
        for k in essential {
            guard let v = colors[k], (v >> 24) & 0xFF == 0xFF else { return false }
        }
        return true
    }

    enum Step: Equatable { case keep, show(rebuildRoot: Bool) }

    /// What `apply` does: nothing when the palette on screen is already this one (no repaint, no window work, no root
    /// rebuild — opening the picker re-applies); otherwise show it, and on iOS 16 (no Observation) rebuild the root once.
    static func step(samePalette: Bool, observation: Bool) -> Step {
        samePalette ? .keep : .show(rebuildRoot: !observation)
    }
}
