import UIKit
import UIKit.UIGestureRecognizerSubclass

// ios-120-all: the app's frame-rate plumbing (owner 2026-11-26: "EVERYTHING SHOULD BE 120hz").
//
// `CADisableMinimumFrameDurationOnPhone` (Info.plist, ios-120hz) only ALLOWS more than 60 Hz. ProMotion still runs the panel at the rate
// the content asks for, and a custom drag (swipe-back, the Home pager, the pill scrub, any SwiftUI DragGesture) asks for nothing: UIKit's
// scroll views request 120 Hz for themselves, a pan recogniser does not, so a finger dragging a page was delivered and drawn at whatever
// rate something else happened to hold. Three pieces fix that:
//   * `ClFrameRate.link(...)`: every display link the app owns asks for 80 - 120 Hz (preferred 120), never a fixed 60.
//   * `FrameRateBoost`: while a finger is on the glass (and `FrameRateSpec.touchTail` after it lifts, for the release animation) and while
//     a page slides, an empty display link asks for 120 Hz so the panel, touch delivery and every SwiftUI commit run at the full rate.
//   * page slides run on their own 120 Hz link (PageStack.swift `PageAnimator`) instead of SwiftUI `withAnimation`.
// Static screens are untouched: with no finger down and nothing moving, nothing asks, and ProMotion drops to its idle rate as before.

enum ClFrameRate {
    /// What every interactive / animating link asks for.
    static let interactive = CAFrameRateRange(minimum: FrameRateSpec.minimum, maximum: FrameRateSpec.maximum, preferred: FrameRateSpec.preferred)

    /// A display link on the main run loop (common modes: it keeps ticking while a scroll view tracks) asking for `interactive`.
    /// `target` is held weakly through a trampoline, so the owner is not retained by its own link. `name` labels it in the DEV frame log.
    static func link(_ name: String, paused: Bool = false, _ tick: @escaping (CADisplayLink) -> Void) -> CADisplayLink {
        let l = CADisplayLink(target: Trampoline(tick), selector: #selector(Trampoline.fire(_:)))
        l.preferredFrameRateRange = interactive
        l.isPaused = paused
        l.add(to: .main, forMode: .common)
        #if DEBUG
        DevFrameMeter.shared.note("link \(name) range=\(Int(interactive.minimum))-\(Int(interactive.maximum)) preferred=\(Int(interactive.preferred ?? 0))")
        #endif
        return l
    }

    private final class Trampoline: NSObject {
        let f: (CADisplayLink) -> Void
        init(_ f: @escaping (CADisplayLink) -> Void) { self.f = f }
        @objc func fire(_ l: CADisplayLink) { f(l) }
    }

    /// Decorative TimelineViews: `nil` (every display frame) unless Low Power Mode or a low-RAM phone (`AmbientRate`).
    static var ambientInterval: Double? { AmbientRate.interval(lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled, lowEnd: DeviceClass.lowEnd) }
    /// A TimelineView that used to tick every `legacy` seconds.
    static func ambientInterval(legacy: Double) -> Double? {
        AmbientRate.interval(legacy: legacy, lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled, lowEnd: DeviceClass.lowEnd)
    }
}

/// Holds the panel at 120 Hz while something moves (see the file header). Main thread only.
final class FrameRateBoost {
    static let shared = FrameRateBoost()
    private var clock = BoostClock()
    private var link: CADisplayLink?
    #if DEBUG
    private var runStart: CFTimeInterval = 0, frames = 0, granted: CFTimeInterval = 0, last: CFTimeInterval = 0, gaps: CFTimeInterval = 0
    #endif

    private var now: Double { CACurrentMediaTime() }

    func hold(_ reason: String) { clock.hold(reason); update() }
    func release(_ reason: String, tail: Double = FrameRateSpec.touchTail) { clock.release(reason, now: now, tail: tail); update() }
    func pulse(_ seconds: Double) { clock.pulse(now: now, seconds: seconds); update() }
    func clear(_ reason: String) { clock.clear(reason); update() }
    var running: Bool { link?.isPaused == false }

    private func update() {
        let want = clock.wants(now: now)
        if want, link == nil { link = ClFrameRate.link("boost", paused: true) { [weak self] l in self?.tick(l) } }
        guard let l = link, l.isPaused == want else { return }
        l.isPaused = !want
        #if DEBUG
        if want { runStart = now; frames = 0; granted = 0; last = 0; gaps = 0 }
        else if frames > 0 {
            DevFrameMeter.shared.note(String(format: "boost ran %.2fs frames=%d meanGap=%.2fms granted=%.2fms", now - runStart, frames, gaps / Double(max(frames - 1, 1)) * 1000, granted / Double(frames) * 1000))
        }
        #endif
    }

    private func tick(_ l: CADisplayLink) {
        #if DEBUG
        frames += 1; granted += l.targetTimestamp - l.timestamp
        if last > 0 { gaps += l.timestamp - last }
        last = l.timestamp
        #endif
        if !clock.wants(now: now) { update() }
    }

    /// SwipeCenter's TouchClaim cancels every other recogniser on a claimed touch; the watcher must keep seeing it (or the boost would end
    /// the moment a page swipe began).
    static func isWatcher(_ r: UIGestureRecognizer) -> Bool { r is TouchWatch }

    /// Put once on the app's window (SwipeCenterInstaller): every touch, on any view, boosts while it is down.
    func install(on window: UIWindow) {
        guard !(window.gestureRecognizers ?? []).contains(where: { $0 is TouchWatch }) else { return }
        window.addGestureRecognizer(TouchWatch())
    }
}

/// Watches every touch in the window without ever taking part: never recognises, never cancels or delays a touch, never blocks or is
/// blocked by another recogniser. It only tells `FrameRateBoost` when fingers land and lift.
private final class TouchWatch: UIGestureRecognizer, UIGestureRecognizerDelegate {
    private var down = 0
    init() {
        super.init(target: nil, action: nil)
        cancelsTouchesInView = false
        delaysTouchesBegan = false
        delaysTouchesEnded = false
        delegate = self
    }
    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        if down == 0 { FrameRateBoost.shared.hold("touch") }
        down += touches.count
    }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) { lift(touches.count) }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) { lift(touches.count) }
    private func lift(_ n: Int) {
        down = max(0, down - n)
        if down == 0 {
            FrameRateBoost.shared.release("touch")
            state = .failed   // reset for the next touch sequence (it never recognised anything)
        }
    }
    override func reset() {
        super.reset()
        if down > 0 { down = 0; FrameRateBoost.shared.release("touch") }
    }
    override func canPrevent(_ preventedGestureRecognizer: UIGestureRecognizer) -> Bool { false }
    override func canBePrevented(by preventingGestureRecognizer: UIGestureRecognizer) -> Bool { false }
    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }
}
