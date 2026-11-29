import SwiftUI
import UIKit
#if DEBUG
import UIKit.UIGestureRecognizerSubclass
#endif

// MARK: - Pushed pages (slide in, swipe back anywhere)
//
// Every full-screen page (thread, channel, settings and its panes, profile, chat / channel info,
// member lists, server management…) is presented with `.clPush(…)` on the view it covers:
//
//   push  the page slides in from the right; the view below shifts left (parallax) and dims.
//   pop   the reverse.
//   swipe left → right ANYWHERE on the top page drags it back 1:1 (the page below follows with
//         the parallax and the dim), commits past `commitFraction` or on a fling, else springs
//         back. `opener: true` also lets a right → left swipe on the covered view pull the page
//         in from the right (the chat → its info page, owner rule O2).
//   Reduce Motion: pushes and pops crossfade; a swipe still tracks the finger, without parallax.
//
// One UIKit pan recogniser on the window drives the gestures (`SwipeCenter`), so it can stand
// aside for horizontal scroll views, sliders and text selection, and make vertical scroll views
// wait until it has decided. Per frame only offsets, opacity and a scrim change, observed by
// small leaf modifiers — the pages' own bodies are not re-evaluated during a transition.

enum ClPageMotion {
    /// How far the covered view moves left, as a fraction of the width (UIKit's own pop ≈ 0.3).
    static let parallax: CGFloat = 0.28
    static let dim: Double = 0.45
    /// gestures #158: was 0.35 / 650 — a short, slow, clearly sideways drag sprang back ("I have to swipe harder than I want").
    /// Same rule as Android `SwipeCommit` (design/AxisLock.kt).
    static let commitFraction: CGFloat = 0.22
    /// pt/s — a fling faster than this commits (once the finger moved `flingMinDistance`); the same speed the other way cancels.
    static let fling: CGFloat = 400
    static let flingMinDistance: CGFloat = 16
    /// [travel]: how far this gesture moved the page toward committing (fraction of the width); [shown]: how far it is now;
    /// [velocity]: pt/s, positive = toward committing.
    static func commits(travel: CGFloat, shown: CGFloat, velocity: CGFloat, width: CGFloat) -> Bool {
        if velocity >= fling && travel * width >= flingMinDistance { return true }
        if velocity <= -fling { return false }
        return shown >= commitFraction
    }
    static var push: Animation { .cl(Cl.Easings.glide, Cl.Timings.drift) }
    static var pop: Animation { .cl(Cl.Easings.glide, Cl.Timings.drift * 0.85) }
    static var pushSeconds: Double { Double(Cl.Timings.drift) / 1000 }
    /// After a finger lets go: the snappy spring's stiffness, critically damped (no bounce on a page).
    static func settle(velocity: CGFloat) -> Animation {
        let k = Double(Cl.Springs.Snappy.stiffness)
        return .interpolatingSpring(mass: 1, stiffness: k, damping: 2 * k.squareRoot(), initialVelocity: Double(velocity))
    }
    static let settleSeconds: Double = 0.42
    /// ios-120-all: the same motions as `PageTween`s for `PageAnimator` (a 120 Hz display link) — identical curves and spring, no SwiftUI animation.
    static var pushTween: PageTween { .curve(CubicEase(Cl.Easings.glide.map(Double.init)), seconds: pushSeconds) }
    static var popTween: PageTween { .curve(CubicEase(Cl.Easings.glide.map(Double.init)), seconds: pushSeconds * 0.85) }
    static var fadeTween: PageTween { .curve(CubicEase(Cl.Easings.standard.map(Double.init)), seconds: fadeSeconds) }
    static func settleTween(velocity: CGFloat) -> PageTween { .spring(stiffness: Double(Cl.Springs.Snappy.stiffness), velocity: Double(velocity)) }
    /// Reduce Motion: a short crossfade. RootView's Reduce Motion transaction lets exactly this
    /// animation through (it strips every other one), so compare by value.
    static var fade: Animation { .cl(Cl.Easings.standard, Cl.Timings.viewEnter) }
    static var fadeSeconds: Double { Double(Cl.Timings.viewEnter) / 1000 }
}

/// One presenter's motion state. Only the leaf effects observe it.
final class PageMotion: ObservableObject {
    /// 0 = page gone, 1 = page in place.
    @Published var progress: CGFloat = 0 {
        // ios-swipe-hitch: the covered Home view slides left with the page on top (UnderEffect), and so did the bottom nav pill, which lives in
        // Home. The pill counter-offsets by the same amount (PageShift), inside the same animation transaction, so it stays put.
        didSet { if enclosing == nil, progress != oldValue { PageShift.shared.update(self) } }
    }
    /// Reduce Motion: no parallax (UnderEffect), so nothing for the pill to cancel.
    var reduceParallax = false
    @Published var tracking = false
    @Published var fade = false
    /// gestures #159: popped and sliding away. A leaving page is no longer the top: the next back swipe goes to the page
    /// below AT ONCE (it used to stay "top" until its ~0.42 s exit finished, and a swipe in that window grabbed the dying page).
    @Published var leaving = false
    var mounted = false
    var swipeBack = true
    /// A swipe-back that would close the page snaps it back instead and calls `heldBack` (the page asks "discard changes?").
    /// Unlike `swipeBack = false` the gesture still begins, so the user sees the page resist rather than nothing happening.
    /// `holdProbe` is asked at the moment the swipe commits (a live read: a flag pushed up through the parent's re-render arrived
    /// AFTER the swipe in testing and the page closed anyway). The page installs it from its `pageMotion` environment.
    var holdProbe: (() -> Bool)?
    var heldBack: (() -> Void)?
    /// The page this presenter lives in (nil = the app root).
    weak var enclosing: PageMotion?
    /// Set by the presenter: close (the swipe-back committed), open (a swipe-in committed),
    /// mount (a swipe-in started — draw the page).
    var commitBack: (() -> Void)?
    var commitOpen: (() -> Void)?
    var mountForOpen: (() -> Void)?
    var unmountAfterCancelledOpen: (() -> Void)?
    var opener = false
    var generation = 0
    /// ios-120-all: the slide's own 120 Hz driver (push, pop, crossfade, the settle after a swipe).
    let anim = PageAnimator()
    /// Called by `anim` when a slide comes to rest at 0 (gone) or 1 (in place), whoever started it. The presenter marks the page covered /
    /// unmounts it here (these used to be timers matching the animation's length, which a spring that runs a little longer would outlive).
    var rested: ((CGFloat) -> Void)?
}

/// ios-120-all: moves one presenter's `progress` along a `PageTween`, one write per display frame from a link that asks for 80 - 120 Hz
/// (SwiftUI's `withAnimation` gave no control over the rate). The value written is the frame's real position (evaluated at the frame's
/// `targetTimestamp`), so a finger that catches a sliding page starts from where it is. Only the leaf effects observe `progress`, the same
/// per-frame cost as a finger drag.
final class PageAnimator {
    private var link: CADisplayLink?
    private weak var motion: PageMotion?
    private var from: CGFloat = 0
    private(set) var target: CGFloat = 0
    private var start: CFTimeInterval = 0
    private var tween: PageTween = .curve(CubicEase(x1: 0, y1: 0, x2: 1, y2: 1), seconds: 0)
    var running: Bool { link != nil }

    /// Slides `m` from where it is to `to`. Replaces a slide in flight.
    func run(_ m: PageMotion, to: CGFloat, _ tween: PageTween) {
        stop()
        motion = m; from = m.progress; target = to; self.tween = tween
        if abs(from - to) < 0.0005 { write(to); m.rested?(to); return }
        start = CACurrentMediaTime()
        FrameRateBoost.shared.hold("page")
        link = ClFrameRate.link("page") { [weak self] l in self?.step(l) }
    }

    /// A finger caught the page (or the page went away): it stays where it is.
    func stop() {
        guard let l = link else { return }
        l.invalidate(); link = nil
        FrameRateBoost.shared.release("page", tail: 0.1)
    }

    deinit { stop() }

    private func step(_ l: CADisplayLink) {
        guard let m = motion else { stop(); return }
        let r = tween.value(from: Double(from), to: Double(target), elapsed: l.targetTimestamp - start)
        // A fast fling's spring may cross the target once; a page never slides past its rest positions.
        write(min(max(CGFloat(r.value), 0), 1))
        if r.done { stop(); m.rested?(target) }
    }

    private func write(_ v: CGFloat) {
        guard let m = motion, m.progress != v else { return }
        var t = Transaction(); t.disablesAnimations = true
        withTransaction(t) { m.progress = v }
    }
}

/// How far the app's Home view (everything under the root pages) is currently shifted left by the pages above it, summed over the root presenters
/// (nested pushes stack their parallax). Only `PillStay` observes it.
final class PageShift: ObservableObject {
    static let shared = PageShift()
    @Published private(set) var x: CGFloat = 0
    private var parts: [ObjectIdentifier: CGFloat] = [:]
    func update(_ m: PageMotion) {
        let on = !(m.reduceParallax || m.fade)
        let v = on ? ClPageMotion.parallax * UIScreen.main.bounds.width * m.progress : 0
        if v == 0 { parts[ObjectIdentifier(m)] = nil } else { parts[ObjectIdentifier(m)] = v }
        let total = parts.values.reduce(0, +)
        if total != x { x = total }
    }
}

/// Keeps a view of the covered Home (the nav pill) in place while a page slides over it: the parallax's mirror image.
struct PillStay: ViewModifier {
    @ObservedObject private var shift = PageShift.shared
    func body(content: Content) -> some View { content.offset(x: shift.x) }
}

private struct PageMotionKey: EnvironmentKey { static let defaultValue: PageMotion? = nil }
private struct PagePrebuiltKey: EnvironmentKey { static let defaultValue = false }
extension EnvironmentValues {
    /// perf-f: this page is only built, off screen, ahead of a likely tap (`clPush(item:prepared:preparedKey:)`); it is not open. A page that acts on
    /// appearing (mark read, network refreshes) waits until this turns false.
    var pagePrebuilt: Bool {
        get { self[PagePrebuiltKey.self] }
        set { self[PagePrebuiltKey.self] = newValue }
    }
    /// The pushed page this view is inside, if any.
    var pageMotion: PageMotion? {
        get { self[PageMotionKey.self] }
        set { self[PageMotionKey.self] = newValue }
    }
}

// MARK: Leaf effects (the only views that re-render per frame)

/// The covered view: parallax + dim, hidden when fully covered and settled.
private struct UnderEffect: ViewModifier {
    @ObservedObject var motion: PageMotion
    let reduce: Bool
    func body(content: Content) -> some View {
        let p = motion.progress
        let w = UIScreen.main.bounds.width
        content
            .offset(x: reduce || motion.fade ? 0 : -ClPageMotion.parallax * w * p)
            .overlay(Color.black.opacity(ClPageMotion.dim * Double(p)).ignoresSafeArea().allowsHitTesting(false))
            // gestures #159: interactive again the moment the page on top starts leaving, not when its slide ends.
            .allowsHitTesting(p <= 0 || motion.leaving)
            // Covered: out of the accessibility tree too (VoiceOver and UI tests see the top page).
            .accessibilityHidden(p >= 1)
    }
}

/// The page: slides with progress (or fades, Reduce Motion), with a soft left edge.
private struct PageEffect: ViewModifier {
    @ObservedObject var motion: PageMotion
    let reduce: Bool
    /// perf-f: a pre-built page keeps a 1 pt sliver inside the window until its slide has started. Lazy stacks only build the rows that
    /// intersect the WINDOW: a page parked fully off screen built its header and composer but none of its rows, which were then built in the
    /// tap's frame after all (measured: no long frame at the pre-build, a 106 ms one at the tap). The sliver is invisible (opacity 0 while
    /// pre-built; during the slide the page is on screen anyway).
    var sliver = false
    func body(content: Content) -> some View {
        let p = motion.progress
        let w = UIScreen.main.bounds.width
        let x = sliver ? min((1 - p) * w, w - 1) : (1 - p) * w
        let fading = motion.fade && !motion.tracking
        content
            .background(alignment: .leading) {
                LinearGradient(colors: [.clear, .black.opacity(0.32)], startPoint: .leading, endPoint: .trailing)
                    .frame(width: 18).offset(x: -18).opacity(fading ? 0 : 1).ignoresSafeArea().allowsHitTesting(false)
            }
            .offset(x: fading ? 0 : x)
            .opacity(fading ? Double(p) : 1)
            // A leaving page's controls take nothing (a stray tap must not act on a closing page); what is left of it on
            // screen just absorbs taps. Back swipes over it are the window recogniser's and go to the page below.
            .allowsHitTesting(!motion.leaving)
            .overlay { if motion.leaving { Color.clear.contentShape(Rectangle()).onTapGesture {}.offset(x: fading ? 0 : (1 - p) * w) } }
    }
}

// MARK: The presenter

private struct PushPresenter<Item, Page: View>: ViewModifier {
    @Binding var item: Item?
    var opener: Bool
    var swipeBack: Bool
    var onHeldBack: (() -> Void)?
    var placeholder: Item?
    /// perf-f: an item the user is pressing (touch-down, before the tap): its page is built OFF SCREEN at progress 0 (no slide, not in the
    /// swipe stack, hidden from accessibility, ambient motion paused), so the expensive first build happens while the finger is down and the
    /// slide that starts on the tap moves a finished page. Dropped (unmounted) when it goes back to nil without becoming `item`. At most one.
    /// Read LIVE when it changes: `onChange`'s action runs with the view value of the PREVIOUS body (measured: a plain stored `prepared` was
    /// always one change behind, so each press mounted the previous press's item, or nothing).
    var prepared: (() -> Item?)? = nil
    /// Identifies `prepared`'s current item for `onChange` (nil = none).
    var preparedKey: AnyHashable? = nil
    @ViewBuilder var page: (Item) -> Page
    @ClReduceMotion private var reduceMotion
    /// Reduce Motion (iOS or in-app), or iOS "Prefer Cross-Fade Transitions": pages cross-fade instead of sliding.
    private var reduce: Bool { reduceMotion || UIAccessibility.prefersCrossFadeTransitions }
    @Environment(\.pageMotion) private var enclosing
    @Environment(\.clPageCovered) private var parentCovered
    // A reference in @State (not @StateObject): this view must NOT re-render on every frame.
    @State private var motion = PageMotion()
    @State private var shown: Item?
    @State private var mounted = false
    /// The page is in place: the covered view leaves the accessibility tree (VoiceOver, UI tests).
    @State private var covered = false
    /// perf-f: the mounted page is a pre-build for `prepared` (not presented).
    @State private var prebuilding = false
    /// perf-f: a pre-built page that is sliding in (keeps the 1 pt sliver until it rests; see `PageEffect.sliver`).
    @State private var prebuiltSlide = false

    func body(content: Content) -> some View {
        content
            // Ambient motion (Ambient.swift) stops under a page that fully covers this one.
            .environment(\.clPageCovered, covered || parentCovered)
            .modifier(UnderEffect(motion: motion, reduce: reduce))
            // ios-accessibility: hidden AFTER the container is made, or the `.ignore` container became a new, unlabelled
            // element over the covered page (Xcode's audit: "Element has no description", 480 × 812 behind every pushed page).
            .accessibilityElement(children: covered ? .ignore : .contain)
            .accessibilityHidden(covered)
            .overlay {
                if mounted, let s = item ?? shown ?? placeholder {
                    page(s)
                        .environment(\.pageMotion, motion)
                        .environment(\.pagePrebuilt, prebuilding)
                        // A pre-build is off screen and not open: no ambient motion in it, nothing for VoiceOver or a tap.
                        .environment(\.clPageCovered, prebuilding || parentCovered)
                        // smooth-ios: VoiceOver's "back" (two-finger scrub) closes the page as a swipe-back does: held pages (unsaved changes)
                        // ask instead, and a page that refuses swipe-back refuses this too. Pages had no escape before (the scrub did nothing).
                        // A PRE-BUILT page (perf-f) must not be in the accessibility tree at all. `accessibilityHidden` alone did not do it (on
                        // int/perf too, SmoothnessTests.testPrebuiltPageHidden found the hidden page's Back button), so while pre-built the
                        // children are folded into this one element (`.ignore`) and that element is hidden: the same pattern as the covered view.
                        .accessibilityElement(children: prebuilding ? .ignore : .contain)
                        .accessibilityAction(.escape) { escape() }
                        .accessibilityHidden(prebuilding)
                        .allowsHitTesting(!prebuilding)
                        .modifier(PageEffect(motion: motion, reduce: reduce, sliver: prebuilding || prebuiltSlide))
                        // After PageEffect: its soft left-edge shadow is part of what must not show while pre-built.
                        .opacity(prebuilding ? 0 : 1)
                }
            }
            // perf-b: the first pushed chat's one-time UIKit / font costs are paid at idle after the first page host appears, not in the push.
            .onAppear { wire(); if item != nil { present(animated: false) }; ThreadPrefetch.warmUIOnce() }
            .onDisappear { SwipeCenter.shared.remove(motion) }
            .onChange(of: item != nil) { now in now ? present(animated: true) : dismiss() }
            .onChange(of: preparedKey) { _ in prepare() }
            .onChange(of: opener) { _ in wire() }
    }

    private func wire() {
        motion.enclosing = enclosing
        motion.swipeBack = swipeBack
        motion.heldBack = onHeldBack
        motion.opener = opener
        motion.reduceParallax = reduce
        let binding = $item
        motion.commitBack = {
            binding.wrappedValue = nil
            // ios-channel-open: the owner may answer "back" with ANOTHER item (AppRoot's channel trail: back from a channel opened from a
            // banner returns to the channel you were reading). The page has already slid away by now, so bring that item in again. Left
            // alone, `item != nil` never changed: the page stayed mounted off screen with an item set, and every later open only swapped
            // its hidden content (the thread mounted and marked the channel read; nothing showed) until the app was relaunched.
            if binding.wrappedValue != nil { present(animated: true) }
        }
        motion.commitOpen = { if binding.wrappedValue == nil, let p = placeholder { binding.wrappedValue = p } }
        motion.mountForOpen = { shown = placeholder; mounted = true; motion.mounted = true; SwipeCenter.shared.push(motion) }
        motion.unmountAfterCancelledOpen = { if item == nil { mounted = false; motion.mounted = false; SwipeCenter.shared.remove(motion) } }
        // ios-120-all: the slide's end, from any origin (present / dismiss / a swipe's settle). Replaces the old fixed-length timers.
        motion.rested = { p in
            prebuiltSlide = false
            if p >= 1 { if item != nil { covered = true } }
            else if p <= 0 { unmountIfGone() }
        }
        SwipeCenter.shared.register(motion)
    }

    private func escape() {
        guard item != nil, !prebuilding, swipeBack, !motion.tracking, !motion.leaving else { return }
        if motion.holdProbe?() == true { motion.heldBack?(); return }
        motion.commitBack?()
    }

    /// perf-f: mount `prepared`'s page at progress 0 (off screen), or drop a pre-build that was not opened. Never touches a presented page.
    private func prepare() {
        guard item == nil, !motion.tracking, !motion.anim.running else { return }
        if let p = prepared?() {
            if mounted && !prebuilding { return }   // a page is still mounted (e.g. resting after a pop): leave it alone
            shown = p; prebuilding = true
            mounted = true; motion.mounted = true
            motion.leaving = false
            motion.progress = 0
        } else if prebuilding {
            prebuilding = false; prebuiltSlide = false
            mounted = false; motion.mounted = false; shown = nil
        }
    }

    private func present(animated: Bool) {
        wire()
        // perf-f: the page was pre-built off screen on the press: it is already in the tree at 0 (with this item's identity), so the slide can start
        // in this very frame instead of the next runloop.
        let prebuilt = prebuilding && mounted
        if prebuilding { prebuilding = false; prebuiltSlide = prebuilt; if prebuilt, motion.mounted { SwipeCenter.shared.push(motion) } }
        shown = item
        motion.generation += 1
        motion.leaving = false
        if motion.tracking { return }   // a swipe-in is already driving it
        if !mounted {
            mounted = true; motion.mounted = true
            SwipeCenter.shared.push(motion)
            motion.progress = 0
        }
        // ios-120-all: a swipe-in that just committed is already settling toward 1 on its spring: let it finish (restarting it on the push
        // curve broke its speed mid-slide). `rested(1)` marks the page covered.
        if motion.anim.running && motion.anim.target == 1 { return }
        motion.fade = reduce
        let gen = motion.generation
        if animated && motion.progress < 1 && prebuilt {
            motion.anim.run(motion, to: 1, reduce ? ClPageMotion.fadeTween : ClPageMotion.pushTween)
        } else if animated && motion.progress < 1 {
            // Next runloop so the page is in the tree at 0 before it slides to 1.
            DispatchQueue.main.async {
                guard gen == motion.generation, !motion.tracking, item != nil else { return }
                motion.anim.run(motion, to: 1, reduce ? ClPageMotion.fadeTween : ClPageMotion.pushTween)
            }
        } else { motion.anim.stop(); motion.progress = 1; covered = true }
    }

    private func dismiss() {
        covered = false
        guard mounted, !motion.tracking else { return }
        motion.leaving = true
        // ios-120-all: a committed swipe-back is already settling toward 0 (SwipeCenter started it): `rested(0)` unmounts. Otherwise slide out.
        if motion.anim.running && motion.anim.target == 0 { return }
        if motion.progress > 0 {
            motion.fade = reduce
            motion.anim.run(motion, to: 0, reduce ? ClPageMotion.fadeTween : ClPageMotion.popTween)
        } else { unmountIfGone() }
    }

    /// The page has slid away and nothing brought it back: take it out of the tree (and out of SwipeCenter's stack).
    private func unmountIfGone() {
        guard mounted, item == nil, !motion.tracking else { return }
        mounted = false; motion.mounted = false; motion.leaving = false; shown = nil
        SwipeCenter.shared.remove(motion)
    }
}

extension View {
    /// Pushes `page` while `isPresented`; Back = the page's own button, or swipe left → right.
    func clPush<Page: View>(isPresented: Binding<Bool>, opener: Bool = false, swipeBack: Bool = true, @ViewBuilder page: @escaping () -> Page) -> some View {
        let item = Binding<Bool?>(get: { isPresented.wrappedValue ? true : nil }, set: { isPresented.wrappedValue = $0 != nil })
        return modifier(PushPresenter(item: item, opener: opener, swipeBack: swipeBack, placeholder: true, page: { _ in page() }))
    }

    /// Pushes `page` for `item` while it is non-nil (the last item stays while it slides away).
    /// `onHeldBack`: called when a committed swipe-back was held by the page's `holdProbe` (unsaved changes): the page springs back.
    func clPush<Item, Page: View>(item: Binding<Item?>, swipeBack: Bool = true, onHeldBack: (() -> Void)? = nil, @ViewBuilder page: @escaping (Item) -> Page) -> some View {
        modifier(PushPresenter(item: item, opener: false, swipeBack: swipeBack, onHeldBack: onHeldBack, placeholder: nil, page: page))
    }

    /// perf-f: as `clPush(item:)`, plus `prepared`: the item being pressed. Its page is built off screen before the tap (see `PushPresenter.prepared`);
    /// `id` identifies an item (the page must carry the same `.id`, so the pre-built page IS the page that slides in).
    /// `prepared` is read live (a closure), `preparedKey` tells the presenter it changed.
    func clPush<Item, Page: View>(item: Binding<Item?>, prepared: @escaping () -> Item?, preparedKey: AnyHashable?, @ViewBuilder page: @escaping (Item) -> Page) -> some View {
        modifier(PushPresenter(item: item, opener: false, swipeBack: true, onHeldBack: nil, placeholder: nil, prepared: prepared, preparedKey: preparedKey, page: page))
    }

    /// A region where a horizontal drag belongs to the control (a slider), never to swipe-back.
    /// `control: false` = a page region that pages sideways itself (tab swipe), not a control.
    func clNoPageSwipe(control: Bool = true) -> some View { modifier(NoPageSwipe(control: control)) }

    /// A narrow vertical list (the server rail): a drag that starts here pages only when it is CLEARLY sideways
    /// (`PagerAxis.strictRatio`); anything steeper scrolls the list (ios-chrome-pass C).
    func clPreferVerticalScroll() -> some View { modifier(PreferVertical()) }

    /// B7 (profile-polish): swipe left / right on the content to move between `count` tabs. Swipe-back still
    /// works on the first tab (the region is only claimed from swipe-back when `tab > 0`); a drag that starts on
    /// a control (slider, colour square) stays the control's.
    func clTabSwipe(_ tab: Binding<Int>, count: Int) -> some View { modifier(TabSwipe(tab: tab, count: count)) }
}

private struct NoPageSwipe: ViewModifier {
    var control = true
    @State private var id = UUID()
    func body(content: Content) -> some View {
        content.background(GeometryReader { g in
            Color.clear
                .onAppear { SwipeCenter.shared.exclude(id, g.frame(in: .global), control: control) }
                .onChange(of: g.frame(in: .global)) { SwipeCenter.shared.exclude(id, $0, control: control) }
                .onDisappear { SwipeCenter.shared.exclude(id, nil, control: control) }
        })
    }
}

private struct PreferVertical: ViewModifier {
    @State private var id = UUID()
    func body(content: Content) -> some View {
        content.background(GeometryReader { g in
            Color.clear
                .onAppear { SwipeCenter.shared.preferVertical(id, g.frame(in: .global)) }
                .onChange(of: g.frame(in: .global)) { SwipeCenter.shared.preferVertical(id, $0) }
                .onDisappear { SwipeCenter.shared.preferVertical(id, nil) }
        })
    }
}

private struct TabSwipe: ViewModifier {
    @Binding var tab: Int
    let count: Int
    @ClReduceMotion private var reduce
    func body(content: Content) -> some View {
        content
            .background { if tab > 0 { Color.clear.clNoPageSwipe(control: false) } }
            .simultaneousGesture(DragGesture(minimumDistance: 24, coordinateSpace: .global).onEnded { v in
                let dx = v.translation.width, dy = v.translation.height
                guard abs(dx) > 70, abs(dx) > abs(dy) * 1.8, !SwipeCenter.shared.isControl(at: v.startLocation) else { return }
                let next = dx < 0 ? tab + 1 : tab - 1
                guard next >= 0, next < count else { return }
                UISelectionFeedbackGenerator().selectionChanged()
                withAnimation(reduce ? nil : .easeOut(duration: 0.2)) { tab = next }
            })
    }
}

/// Server pages opened from the Servers tab (members), pushed at the app root so they
/// cover the whole screen (the tab itself sits under the nav pill).
final class ServerPageNav: ObservableObject {
    static let shared = ServerPageNav()
    struct Page: Identifiable { let id: String; let name: String }
    @Published var members: Page?
    @Published var settings: ServerFfi?
}

/// A full-screen page opened from a view that is too small to host `clPush` itself (a card, a 0 pt
/// anchor): pushed at the app root with the standard slide + interactive swipe-back (ios-polish: these were
/// `fullScreenCover`s with no edge swipe). Open with `RootPageNav.shared.show(id) { … }`, close with `.close()`.
final class RootPageNav: ObservableObject {
    static let shared = RootPageNav()
    struct Page: Identifiable { let id: String; let view: AnyView }
    @Published var page: Page?
    func show<V: View>(_ id: String, @ViewBuilder _ v: () -> V) { page = Page(id: id, view: AnyView(v())) }
    func close() { page = nil }
}

// MARK: - The gesture

/// Owns the one pan recogniser on the key window and routes it to the top page (swipe back) or
/// to an opener on the visible view (swipe in).
/// The Home pager's side of the sideways drag (HomeView installs it while it is on screen).
struct PagerHooks {
    var began: () -> Void
    /// The finger's horizontal travel since it landed (pt).
    var changed: (CGFloat) -> Void
    /// Lifted (or cancelled: 0): the horizontal velocity in pt/s.
    var ended: (CGFloat) -> Void
}

/// profile-swipe: a region of a page whose content pages sideways itself (the profile's tabs). SwipeCenter drives it with the same pan
/// as swipe-back, so the two never race: when a sideways drag starts inside `anchor` on the TOP page, `takes` decides between the
/// pager (`hooks`) and swipe-back. The anchor is a plain UIView behind the region, converted to window coordinates only when a drag
/// begins (no per-frame geometry).
final class TabPagerRegion {
    weak var anchor: UIView?
    /// The page the region lives on (nil = the app root): only the top page's region can take a drag.
    weak var page: PageMotion?
    /// (rightward, start x in the window) -> true = the pager takes it; false = leave it to swipe-back.
    var takes: (Bool, CGFloat) -> Bool = { _, _ in false }
    var hooks = PagerHooks(began: {}, changed: { _ in }, ended: { _ in })
}

final class SwipeCenter: NSObject, UIGestureRecognizerDelegate {
    static let shared = SwipeCenter()
    /// Set by HomeView while mounted. Drives the page pager when no pushed page covers it and no opener claims the swipe.
    var pager: PagerHooks?
    /// ios-chrome-pass A: the hooks the CURRENT pager drag started with. Its changed / ended go to these even if HomeView
    /// re-installs or removes `pager` mid-drag (rotation, the view leaving) — before, `pager?.ended` then hit nil and the strip
    /// stayed wherever the finger had left it, between two pages.
    private var driving: PagerHooks?
    private var pagerDriving: Bool { driving != nil }
    /// Set when a drag's remaining samples must be ignored (`cancelPagerDrag`): the page was moved by the app meanwhile.
    private var pagerDropped = false
    private var pagerOwnsSwipe: Bool { pager != nil && top == nil && visibleOpener() == nil }
    private weak var pan: UIPanGestureRecognizer?
    /// Regions (window coordinates) holding a narrow vertical list (the server rail): a drag there must be CLEARLY sideways to
    /// page (`PagerAxis.strictRatio`), so the thumb's arc scrolls the list (ios-chrome-pass C).
    private var strictAxis: [UUID: CGRect] = [:]
    func preferVertical(_ id: UUID, _ rect: CGRect?) { strictAxis[id] = rect }
    /// A control is holding the finger for its own drag (the rail's press-and-drag reorder): no page swipe may start.
    var holdBusy = false

    /// The app moved the pager itself (HomePager.jump): drop the rest of the drag in flight without settling it.
    func cancelPagerDrag() {
        guard driving != nil else { return }
        driving = nil
        pagerDropped = true
    }
    private final class Weak { weak var m: PageMotion?; init(_ m: PageMotion) { self.m = m } }
    /// Mounted pages, bottom → top.
    private var stack: [Weak] = []
    /// Presenters that may open by a swipe from the right.
    private var openers: [Weak] = []
    private var excluded: [UUID: CGRect] = [:]
    private weak var installedOn: UIWindow?
    private var active: PageMotion?
    private var opening = false
    /// The page's progress when the finger caught it (a page caught mid-animation continues from there, not from 0 / 1).
    private var startProgress: CGFloat = 1
    /// ios-swipe-hitch: ONE generator, prepared when a drag begins. A new `UIImpactFeedbackGenerator` per commit was created (and the Taptic engine
    /// woken) in the middle of the release frame: ~1 ms on the main thread in the profile, the first frame of the settle.
    private let commitHaptic = UIImpactFeedbackGenerator(style: .light)
    private var reduce: Bool { A11yStore.shared.reduced || UIAccessibility.prefersCrossFadeTransitions }

    func register(_ m: PageMotion) {
        openers.removeAll { $0.m == nil || $0.m === m }
        if m.opener { openers.append(Weak(m)) }
    }
    func push(_ m: PageMotion) { stack.removeAll { $0.m == nil || $0.m === m }; stack.append(Weak(m)) }
    func remove(_ m: PageMotion) { stack.removeAll { $0.m == nil || $0.m === m } }
    private var tabPagers: [TabPagerRegion] = []
    /// The tab pager `gestureRecognizerShouldBegin` gave the drag to (handed to `driving` when the pan begins).
    private var claimedTabs: PagerHooks?
    func addTabPager(_ r: TabPagerRegion) { tabPagers.removeAll { $0 === r || $0.anchor == nil }; tabPagers.append(r) }
    func removeTabPager(_ r: TabPagerRegion) { tabPagers.removeAll { $0 === r || $0.anchor == nil } }
    /// The top page's tab pager under a window point (the last registered wins: a nested page registers later).
    private func tabPager(at p: CGPoint, in w: UIWindow) -> TabPagerRegion? {
        let t = top
        return tabPagers.last { r in
            guard let a = r.anchor, a.window === w, !a.isHidden, r.page === t else { return false }
            return a.convert(a.bounds, to: nil).contains(p)
        }
    }
    func exclude(_ id: UUID, _ rect: CGRect?, control: Bool = true) { excluded[id] = rect; if control { controls[id] = rect } }
    private var controls: [UUID: CGRect] = [:]
    /// A point (window coordinates) on a control that owns sideways drags (a slider…).
    func isControl(at p: CGPoint) -> Bool { controls.values.contains { $0.contains(p) } }
    /// The page back acts on: mounted and staying (a leaving page is not the top, gestures #159).
    private var top: PageMotion? { stack.last(where: { $0.m?.mounted == true && $0.m?.leaving == false })?.m }

    /// perf-f: Home is what a finger lands on: no page is pushed over it and no sheet is up (PressAhead's guard).
    func homeTouchable(_ w: UIWindow) -> Bool { top == nil && !presentingSheet(w) }

    /// Called once from the root view; attaches the recogniser to the window.
    func install(on window: UIWindow) {
        guard installedOn !== window else { return }
        let pan = UIPanGestureRecognizer(target: self, action: #selector(handle(_:)))
        pan.delegate = self
        pan.maximumNumberOfTouches = 1
        window.addGestureRecognizer(pan)
        installedOn = window
        self.pan = pan
    }

    private func presentingSheet(_ w: UIWindow) -> Bool {
        var vc = w.rootViewController
        while let p = vc?.presentedViewController { if !p.isBeingDismissed { return true }; vc = p }
        return false
    }

    /// The call overlay (ringing, securing, the full call page) sits over every page: a sideways
    /// drag there belongs to the call (tile paging, a zoomed video), never to the page beneath.
    private var callCovers: Bool {
        MainActor.assumeIsolated {
            switch CallManager.shared.state {
            case .idle: return false
            case .inCall: return !CallManager.shared.minimized
            default: return true
            }
        }
    }

    /// The opener on the view that is currently on top (not covered by any page).
    private func visibleOpener() -> PageMotion? {
        let t = top
        // A page still sliding away from a close counts as closed: a swipe-in catches it where it is (gestures #159).
        return openers.compactMap(\.m).last { m in (!m.mounted || m.leaving) && m.enclosing === t }
    }

    func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
        claimedTabs = nil
        guard let pan = g as? UIPanGestureRecognizer, let w = installedOn, !presentingSheet(w), !callCovers, !holdBusy else { return false }
        // `v` keeps the direction rules below (swipe-back vs open); the AXIS is decided from the travel since touch-down.
        let t = pan.translation(in: w)
        let v0 = pan.velocity(in: w)
        let v = abs(t.x) >= 1 ? CGPoint(x: t.x, y: v0.y) : v0
        let at = pan.location(in: w)
        // Same axis rule as Android's AxisRule (design/AxisLock.kt): sideways while |dy| <= 1.2 * |dx| (within ~50 degrees of the
        // horizontal); in a narrow vertical list (the server rail) only within ~30 degrees (PagerAxis, ios-chrome-pass C). It used
        // the velocity at this instant, which is noisy right at the threshold: a thumb's upward arc on the rail read as sideways.
        let start = CGPoint(x: at.x - t.x, y: at.y - t.y)
        let strict = strictAxis.values.contains { $0.contains(start) }
        guard PagerAxis.isSideways(translation: t, velocity: v0, strict: strict) else { return false }
        if excluded.values.contains(where: { $0.contains(at) }) { return false }
        // A child that scrolls sideways in this direction, a slider, or text being selected wins.
        var view = w.hitTest(at, with: nil)
        while let cur = view {
            if let s = cur as? UIScrollView, s.isScrollEnabled, s.contentSize.width > s.bounds.width + 1 {
                if v.x > 0 ? s.contentOffset.x > -s.adjustedContentInset.left + 0.5 : s.contentOffset.x < s.contentSize.width - s.bounds.width + s.adjustedContentInset.right - 0.5 { return false }
            }
            if cur is UISlider { return false }
            if let tv = cur as? UITextView, tv.isFirstResponder, tv.selectedRange.length > 0 { return false }
            if cur === w { break }
            view = cur.superview
        }
        // profile-swipe: a tab pager on the top page takes the drag unless it is swipe-back's (rightward on its first tab, or from the edge).
        if let r = tabPager(at: start, in: w), r.takes(v.x > 0, start.x) { claimedTabs = r.hooks; return true }
        if pagerOwnsSwipe { return true }
        if v.x > 0 { return top?.swipeBack == true && top?.tracking == false }
        return visibleOpener() != nil
    }

    // Vertical scroll views wait for this recogniser to fail (it fails at once on a vertical start).
    func gestureRecognizer(_ g: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        if let s = other.view as? UIScrollView, other === s.panGestureRecognizer {
            if s.contentSize.width <= s.bounds.width + 1 { return true }
            // ios-profile item 3: a SIDEWAYS scroll view resting at its left edge (the profile's tab pager on its first tab) also waits.
            // `gestureRecognizerShouldBegin` already leaves a rightward drag there to swipe-back / the pager (the scroll view cannot
            // move that way), but both pans then raced and the scroll view's edge bounce won: the profile could not be swiped closed
            // from its first tab. A leftward drag fails this pan at once (that scroll view can scroll left), so paging is not delayed.
            return s.contentOffset.x <= -s.adjustedContentInset.left + 0.5
        }
        return false
    }
    /// SwiftUI gestures are UIKit recognisers too (iOS 18+): the feed's DragGesture(minimumDistance: 6)
    /// that marks "the user holds the feed", a button's press DragGesture(minimumDistance: 0)…
    /// They recognise before this pan has moved its 10 pt and — exclusive by default — failed it
    /// before `gestureRecognizerShouldBegin` was ever asked: a real finger could not swipe back or
    /// swipe to chat info on a thread. Run alongside them; only scroll views' own pans stay
    /// exclusive (vertical ones wait for this pan to fail above, sideways ones win in ShouldBegin).
    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
        if let s = other.view as? UIScrollView, other === s.panGestureRecognizer { return false }
        return true
    }

    /// ios-chrome-2 item 1: the finger this pan is following (one touch: `maximumNumberOfTouches = 1`).
    private weak var touch: UITouch?
    func gestureRecognizer(_ g: UIGestureRecognizer, shouldReceive t: UITouch) -> Bool {
        if g === pan { touch = t }
        return true
    }

    /// ios-chrome-2 item 1 (TouchClaim): the pan has taken this drag (a page swipe, swipe-back or swipe-in) — every other recogniser on the
    /// same touch is cancelled, so the row / server icon / button the finger landed on can never act on lift-off. They run alongside
    /// this pan (above), and the row moves WITH the finger while the strip follows it, so before this their tap fired on release.
    /// Toggling `isEnabled` is UIKit's own way to cancel a recogniser; it is re-enabled at once for the next touch.
    private func claimTouch(_ pan: UIPanGestureRecognizer) {
        guard let t = touch else { return }
        var cancelled: [String] = []
        for r in t.gestureRecognizers ?? [] {
            let scrollOwn: Bool = { guard let s = r.view as? UIScrollView else { return false }; return r === s.panGestureRecognizer || r === s.pinchGestureRecognizer }()
            guard TouchClaim.cancels(isSelf: r === pan, isScrollViewPanOrPinch: scrollOwn, enabled: r.isEnabled), !FrameRateBoost.isWatcher(r) else { continue }
            r.isEnabled = false
            r.isEnabled = true
            cancelled.append(String(describing: type(of: r)))
        }
        #if DEBUG
        if DevHooks.env["CL_DEV_TOUCHLOG"] != nil { NSLog("CL_TOUCHCLAIM cancelled %d: %@", cancelled.count, cancelled.joined(separator: ",")) }
        #endif
    }

    @objc fileprivate func handle(_ pan: UIPanGestureRecognizer) {
        guard let w = installedOn else { return }
        let width = max(w.bounds.width, 1)
        let dx = pan.translation(in: w).x
        if pan.state == .began { pagerDropped = false }
        if pan.state == .began, let p = claimedTabs { claimedTabs = nil; driving = p; FrameRateBoost.shared.hold("swipe"); claimTouch(pan); p.began(); p.changed(dx); return }
        if pan.state == .began, pagerOwnsSwipe, let p = pager { driving = p; FrameRateBoost.shared.hold("swipe"); claimTouch(pan); p.began(); p.changed(dx); return }
        if let d = driving {
            switch pan.state {
            case .changed: d.changed(dx)
            // Every way a pan can stop ends in `ended`, which always lands on a whole page (PagerSettle.target).
            case .ended: driving = nil; FrameRateBoost.shared.release("swipe"); d.ended(pan.velocity(in: w).x)
            case .cancelled, .failed: driving = nil; FrameRateBoost.shared.release("swipe"); d.ended(0)
            default: break
            }
            return
        }
        if pagerDropped { if pan.state == .ended || pan.state == .cancelled || pan.state == .failed { pagerDropped = false }; return }
        switch pan.state {
        case .began:
            if pan.velocity(in: w).x > 0 {
                guard let t = top else { active = nil; return }
                // ios-120-all: a page caught mid-slide stops where it is ON SCREEN (the animator's value is the real one).
                t.anim.stop()
                active = t; opening = false; startProgress = t.progress
            } else {
                guard let o = visibleOpener() else { active = nil; return }
                o.anim.stop()
                active = o; opening = true
                if o.leaving {
                    // Caught mid-exit: cancel its pending unmount (generation) and carry on from where it is.
                    o.leaving = false; o.generation += 1; startProgress = o.progress
                } else { o.progress = 0; startProgress = 0 }
                o.mountForOpen?()
            }
            active?.fade = false
            active?.tracking = true
            if active != nil { commitHaptic.prepare(); FrameRateBoost.shared.hold("swipe"); claimTouch(pan) }
        case .changed:
            guard let m = active else { return }
            var t = Transaction(); t.disablesAnimations = true
            withTransaction(t) { m.progress = opening ? min(max(startProgress - dx / width, 0), 1) : min(max(startProgress - dx / width, 0), 1) }
        case .ended, .cancelled, .failed:
            guard let m = active else { return }
            active = nil
            FrameRateBoost.shared.release("swipe")
            let vx = pan.state == .ended ? pan.velocity(in: w).x : 0
            m.tracking = false
            // ios-120-all: the settle runs on the page's own 120 Hz animator (same critically damped Snappy spring as before).
            let settle = { (to: CGFloat) in
                let distance = abs(to - m.progress) * width
                let velocity = distance > 1 ? abs(vx) / distance : 0
                m.anim.run(m, to: to, self.reduce ? ClPageMotion.fadeTween : ClPageMotion.settleTween(velocity: velocity))
            }
            if opening {
                let commit = pan.state == .ended && ClPageMotion.commits(travel: m.progress - startProgress, shown: m.progress, velocity: -vx, width: width)
                if commit {
                    commitHaptic.impactOccurred()
                    UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                    settle(1)
                    m.commitOpen?()
                } else {
                    // Back to 0: the presenter's `rested(0)` takes the half-opened page out again (it was a timer + `progress == 0` check).
                    settle(0)
                }
            } else {
                let commit = pan.state == .ended && ClPageMotion.commits(travel: startProgress - m.progress, shown: 1 - m.progress, velocity: vx, width: width)
                if commit && m.holdProbe?() == true {
                    // Unsaved changes: the page springs back and asks instead of closing.
                    settle(1)
                    m.heldBack?()
                } else if commit {
                    commitHaptic.impactOccurred()
                    UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                    settle(0)
                    m.leaving = true   // the page below takes the next swipe at once (gestures #159)
                    m.commitBack?()
                } else {
                    settle(1)
                }
            }
        default: break
        }
    }
}

/// Put once at the app root: attaches `SwipeCenter`'s recogniser to the window.
struct SwipeCenterInstaller: UIViewRepresentable {
    final class Probe: UIView {
        override func didMoveToWindow() { super.didMoveToWindow(); if let w = window { SwipeCenter.shared.install(on: w); StatusBarTone.shared.install(on: w); FrameRateBoost.shared.install(on: w); PressAhead.shared.install(on: w) } }
    }
    func makeUIView(context: Context) -> Probe { let p = Probe(); p.isUserInteractionEnabled = false; return p }
    func updateUIView(_ uiView: Probe, context: Context) {}
}

#if DEBUG
/// DEV ONLY (ios-swipe-hitch): a pan the frame meter's scripter drives through the REAL `SwipeCenter.handle` (same began / changed / ended
/// path, same commit, same re-renders as a finger), minus the recogniser's `ShouldBegin` hit-test. Compiled out of Release.
final class DevFakePan: UIPanGestureRecognizer {
    var fakeState: UIGestureRecognizer.State = .possible
    var dx: CGFloat = 0, vx: CGFloat = 0
    override var state: UIGestureRecognizer.State { get { fakeState } set { fakeState = newValue } }
    override func translation(in view: UIView?) -> CGPoint { CGPoint(x: dx, y: 0) }
    override func velocity(in view: UIView?) -> CGPoint { CGPoint(x: vx, y: 0) }
}

extension SwipeCenter {
    private static let fake = DevFakePan()
    /// One scripted frame. `t` in 0...1 over the drag; t < 0 = begin, t > 1 = lift. `sign` +1 = toward the right (swipe back), -1 = toward the left
    /// (pager next page, or a swipe-in opener). Returns false when no window is installed.
    @discardableResult func devDrag(phase: Int, t: CGFloat, fraction: CGFloat, sign: CGFloat) -> Bool {
        guard let w = installedOn else { return false }
        let f = SwipeCenter.fake
        f.dx = sign * fraction * w.bounds.width * min(max(t, 0), 1)
        f.vx = sign * 900
        f.fakeState = phase == 0 ? .began : phase == 1 ? .changed : .ended
        handle(f)
        return true
    }
}
#endif
