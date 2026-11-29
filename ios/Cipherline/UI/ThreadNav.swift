import SwiftUI
import UIKit

/// perf-f (owner 2026-11-26: "try to make stuff load instantly ... feel super light weight and quick even on an old phone"): the open chat, and
/// the chat being PRESSED.
///
/// - `open` used to be AppRoot's `@State`: setting it re-evaluated the whole root body, and with it `HomeView(...)` (fresh closures) and the
///   chat list, inside the tap's frame. Only `ThreadPushHost` observes it now.
/// - `prepared`: on touch-down of a chat row (`pressBegan`), once the chat's first-frame seed is read (ThreadPrefetch, a worker), its page is
///   BUILT off screen at progress 0 (PageStack `clPush(item:prepared:preparedKey:)`). The expensive first build (SwiftUI graph, layout, TextKit) then
///   happens while the finger is still down, and the tap only starts the slide of a finished page. The slide never waits for any of this: a tap
///   that beats the pre-build opens exactly as before. A press that ends without opening (a scroll took it, a cancel, a context menu) drops the
///   page (`pressEnded`); at most one page is pre-built at a time. A pre-built page does nothing for the user until it is opened
///   (`\.pagePrebuilt`: no mark-read, no network refresh, no typing, no draft write).
/// - `idleWarm`: once per launch, when Home has been idle a while, the same off-screen build of the top chat (then dropped at once), so the
///   first open of a launch does not pay Swift / SwiftUI's one-time type and graph setup inside its tap.
@MainActor
final class ThreadNav: ObservableObject {
    static let shared = ThreadNav()

    @Published var open: ConversationFfi? {
        didSet { if open != nil { pressing = nil; if prepared != nil { prepared = nil } } }
    }
    @Published private(set) var prepared: ConversationFfi?

    private var pressing: String?
    private var pressGen = 0
    private var idleWarmed = false

    /// Touch-down on a chat row.
    func pressBegan(_ c: ConversationFfi) {
        ThreadPrefetch.warm(conversationId: c.id)
        guard open == nil else { return }
        pressGen &+= 1
        let gen = pressGen
        pressing = c.id
        DevPerf.mark("press.began")
        let downAt = CACurrentMediaTime()
        Task { @MainActor in
            // The page is built WITH its rows (the seed), so its first body is the finished page. Waiting here only delays the pre-build,
            // never the slide: a tap in the meantime opens the normal way.
            await ThreadPrefetch.ready(c.id)
            // smooth-ios: only once the finger has rested a moment without moving (PressAhead.buildAfter / stillSlop): building on the touch-down
            // put a chat-page build into the first frames of every pager swipe and list scroll that began on a row.
            guard await PressAhead.holdBeforeBuild(since: downAt) else { return }
            guard gen == pressGen, pressing == c.id, open == nil else { return }
            DevPerf.mark("prebuild.mount")
            prepared = c
        }
    }

    /// The press ended. A tap sets `open` in the same touch-up (which clears `prepared` and keeps the page); anything else drops it.
    func pressEnded(_ id: String) {
        guard pressing == id else { return }
        pressing = nil
        let gen = pressGen
        // The button's action runs after its pressed state clears; give it this touch-up before deciding the press opened nothing.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) { [weak self] in
            guard let self, gen == self.pressGen, self.open?.id != id, self.prepared?.id == id else { return }
            DevPerf.mark("prebuild.drop")
            self.prepared = nil
        }
    }

    /// Once per launch, at idle: build `c`'s page off screen and drop it two frames later (pays the first open's one-time costs here).
    func idleWarm(_ c: ConversationFfi) {
        guard !idleWarmed, open == nil, prepared == nil, pressing == nil, UIApplication.shared.applicationState == .active else { return }
        idleWarmed = true
        Task { @MainActor in
            await ThreadPrefetch.ready(c.id)
            guard open == nil, prepared == nil, pressing == nil else { return }
            pressGen &+= 1
            let gen = pressGen
            DevPerf.mark("idlewarm.mount")
            prepared = c
            // Two display frames: one to build + lay out, one to commit. Then it goes (unless a press or an open took it over).
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
                guard let self, gen == self.pressGen, self.pressing == nil, self.prepared?.id == c.id else { return }
                DevPerf.mark("idlewarm.drop")
                self.prepared = nil
            }
        }
    }
}

/// The open chat's pushed page (was `.clPush(item: $open)` in AppRoot's body). Observing `ThreadNav` here, a modifier on Home, re-evaluates only
/// this small body when a chat opens or is pressed; the Home view it wraps is not rebuilt.
struct ThreadPushHost: ViewModifier {
    @ObservedObject private var nav = ThreadNav.shared
    func body(content: Content) -> some View {
        content.clPush(item: $nav.open, prepared: { ThreadNav.shared.prepared }, preparedKey: nav.prepared.map { AnyHashable($0.id) }) { c in
            ThreadView(conversation: c) { ThreadNav.shared.open = nil }.id(c.id)
        }
    }
}

/// perf-f: the REAL touch-down. Measured on the simulator with real (XCUITest) touches: a `Button` in Home's `ScrollView` does not begin its press
/// until the scroll view has ruled out a scroll (~150 ms held), so for an ordinary tap (finger down 50-250 ms) `isPressed` only flips at touch-up,
/// in the same instant as the tap: `PressWarmStyle`'s "touch-down" never ran ahead of a normal tap. This observer sees the finger land on the
/// window at once (it never recognises, cancels or delays anything), finds the chat row under it from the frames the visible rows report
/// (`ChatRowFrames`), and starts `ThreadNav.pressBegan`. A move past the scroll slop, a second finger, or lifting ends the press
/// (`pressEnded`; a tap's own action sets `open` in that touch-up and keeps the page).
final class PressAhead: UIGestureRecognizer, UIGestureRecognizerDelegate {
    @MainActor static let shared = PressAhead()
    private weak var installedOn: UIWindow?
    private var start: CGPoint = .zero
    private var pressed: String?
    /// The scroll view's own slop: a finger that moves further is scrolling.
    private static let slop: CGFloat = 10
    /// smooth-ios: a pressed row's page is pre-built only once the finger has rested `buildAfter` and moved less than `stillSlop`. Building on
    /// the touch-down itself (perf-f) put a whole chat-page build into the first frames of EVERY drag that began on a row (a Home pager
    /// swipe, a list scroll). A swipe or scroll has usually moved several points within the first frame or two; a tap has not.
    /// Measured on the sim (scripted press timeline, `press` command): a 12 ms rest keeps 100 and 150 ms taps exactly as int/perf (page
    /// built before the lift, tap frame 17-18 ms); 24 / 50 ms made the build straddle 80-100 ms taps (a ~100 ms tap frame).
    static let buildAfter: Double = {
        #if DEBUG
        if let v = DevHooks.env["CL_DEV_BUILD_AFTER_MS"], let ms = Double(v) { return ms / 1000 }   // DEV only: measurement sweeps
        #endif
        return 0.012
    }()
    static let stillSlop: CGFloat = 4
    /// How far the current finger has moved since it landed (pt).
    private var moved: CGFloat = 0
    /// Waits out `buildAfter`; true when the finger is still resting (or there is no tracked finger: a scripted press).
    @MainActor static func holdBeforeBuild(since downAt: CFTimeInterval) async -> Bool {
        let left = buildAfter - (CACurrentMediaTime() - downAt)
        if left > 0 { try? await Task.sleep(nanoseconds: UInt64(left * 1_000_000_000)) }
        return shared.moved < stillSlop
    }

    init() {
        super.init(target: nil, action: nil)
        cancelsTouchesInView = false; delaysTouchesBegan = false; delaysTouchesEnded = false
        delegate = self
    }

    @MainActor func install(on w: UIWindow) {
        guard installedOn !== w else { return }
        installedOn?.removeGestureRecognizer(self)
        w.addGestureRecognizer(self)
        installedOn = w
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith o: UIGestureRecognizer) -> Bool { true }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        guard let w = view as? UIWindow, (event.allTouches?.count ?? touches.count) == 1, let t = touches.first else { end(); return }
        start = t.location(in: w)
        moved = 0
        // smooth-ios: not on a control that sits over the list (the nav pill: rows scroll on under it, and a pill tap pre-built the chat behind
        // it). The pill already reports its frame to SwipeCenter (`clNoPageSwipe`), so this adds no geometry tracking of its own.
        guard pressed == nil, SwipeCenter.shared.homeTouchable(w), !SwipeCenter.shared.isControl(at: start) else { return }
        guard let c = MainActor.assumeIsolated({ ChatRowFrames.row(at: start) }) else { return }
        pressed = c.id
        MainActor.assumeIsolated { ThreadNav.shared.pressBegan(c) }
    }
    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        guard pressed != nil, let w = view, let t = touches.first else { return }
        let p = t.location(in: w)
        let d = hypot(p.x - start.x, p.y - start.y)
        moved = max(moved, d)
        if d > Self.slop { end() }
    }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) { end(); state = .failed }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) { end(); state = .failed }
    override func reset() { super.reset(); pressed = nil }

    private func end() {
        guard let id = pressed else { return }
        pressed = nil
        MainActor.assumeIsolated { ThreadNav.shared.pressEnded(id) }
    }
}

/// perf-f: where Home's chat rows are on screen (window coordinates), for `PressAhead`. Each visible row reports its frame when it changes (a plain
/// dictionary write, no view update); a row that leaves the screen removes itself.
/// smooth-ios: measured, this per-row geometry is evaluated on EVERY frame the list moves (scroll, pager, the parallax under a pushed page):
/// tracking the server's channel rows the same way (a channel pre-build) put 50 % more frames over 8.33 ms during swipe-backs, so channels
/// are not tracked (they keep the touch-down seed warm only), and a named per-list coordinate space did not make the chat rows cheaper.
@MainActor
enum ChatRowFrames {
    private static var rows: [String: (CGRect, ConversationFfi)] = [:]
    static func set(_ c: ConversationFfi, _ r: CGRect) { rows[c.id] = (r, c) }
    static func remove(_ id: String) { rows.removeValue(forKey: id) }
    static func row(at p: CGPoint) -> ConversationFfi? {
        guard let w = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first?.windows.first?.bounds else { return nil }
        // Only rows actually on screen (the pager keeps the other list's rows laid out beside it).
        return rows.values.first { $0.0.contains(p) && w.contains(p) && $0.0.intersects(w) }?.1
    }
}

/// Reports a chat row's frame to `ChatRowFrames` while it is on screen.
struct ChatRowFrame: ViewModifier {
    let c: ConversationFfi
    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGRect.self, of: { $0.frame(in: .global) }) { r in ChatRowFrames.set(c, r) }
            .onDisappear { ChatRowFrames.remove(c.id) }
    }
}
