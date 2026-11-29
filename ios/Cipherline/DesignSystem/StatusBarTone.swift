import Combine
import ObjectiveC
import UIKit

/// The status bar's icon colour over a server banner — the iOS twin of Android `design/StatusBarTone.kt` (owner ui-3 #9,
/// 2026-11-17: NO scrim under the status bar; the clock and icons take the tone that reads on the banner's own top strip).
///
/// iOS kept a black gradient scrim over the top 76 pt of every LIGHT banner instead, because SwiftUI cannot set the status-bar
/// style per screen. That darkened half of the masthead, and on the owner's iPhone the banner's colours looked wrong next to
/// Android's (ios-chrome-pass B). The app's root is a UIHostingController whose `preferredStatusBarStyle` follows the app's dark
/// scheme (white icons); this replaces that getter on the root controller's own class with one that answers `.darkContent`
/// while a light banner is on screen and nothing covers it, and otherwise asks the original. If the hook cannot be installed,
/// `canTint` stays false and the banner keeps its scrim (MastheadBannerView), so white icons are never left on a white banner.
@MainActor
final class StatusBarTone {
    static let shared = StatusBarTone()

    /// The selected server's banner has a light top strip (BannerTone.topIsLight).
    var lightBanner = false { didSet { apply() } }
    /// The Servers page is the Home page on screen.
    var serversShown = false { didSet { apply() } }
    /// A pushed page fully covers Home.
    var covered = false { didSet { apply() } }
    /// The getter is hooked: dark icons are possible.
    private(set) var canTint = false
    private(set) var wantsDark = false
    private weak var root: UIViewController?
    /// The call overlay (ring, securing, the full call page) draws over every page in the app's own dark colours.
    private var callCovers = false { didSet { apply() } }
    private var callWatch: AnyCancellable?
    /// The PIN / Face ID lock screen draws over everything (dark).
    private var lockCovers = false { didSet { apply() } }
    private var lockWatch: AnyCancellable?

    /// Called once the app's window exists (SwipeCenterInstaller).
    func install(on window: UIWindow) {
        guard !canTint, let r = window.rootViewController else { return }
        root = r
        let cls: AnyClass = type(of: r)
        let sel = #selector(getter: UIViewController.preferredStatusBarStyle)
        guard let m = class_getInstanceMethod(cls, sel) else { return }
        typealias Getter = @convention(c) (AnyObject, Selector) -> UIStatusBarStyle
        let original = unsafeBitCast(method_getImplementation(m), to: Getter.self)
        let block: @convention(block) (AnyObject) -> UIStatusBarStyle = { obj in
            let dark = MainActor.assumeIsolated { StatusBarTone.shared.wantsDark }
            // A sheet / full-screen cover over the root draws its own dark top: keep white icons for it.
            if dark, (obj as? UIViewController)?.presentedViewController == nil { return .darkContent }
            return original(obj, sel)
        }
        class_replaceMethod(cls, sel, imp_implementationWithBlock(block), method_getTypeEncoding(m))
        canTint = true
        let calls = CallManager.shared
        callWatch = calls.$state.combineLatest(calls.$minimized).receive(on: DispatchQueue.main).sink { state, minimized in
            let covers: Bool
            switch state { case .idle: covers = false; case .inCall: covers = !minimized; default: covers = true }
            MainActor.assumeIsolated { StatusBarTone.shared.callCovers = covers }
        }
        lockWatch = ScreenLock.shared.$locked.receive(on: DispatchQueue.main).sink { locked in
            MainActor.assumeIsolated { StatusBarTone.shared.lockCovers = locked }
        }
    }

    private func apply() {
        let dark = canTint && lightBanner && serversShown && !covered && !callCovers && !lockCovers
        guard dark != wantsDark else { return }
        wantsDark = dark
        UIView.animate(withDuration: 0.2) { self.root?.setNeedsStatusBarAppearanceUpdate() }
    }
}
