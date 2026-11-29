import SwiftUI
import UIKit

// ios-round-4 — calls-3 #1 on iOS: swipe down ANYWHERE on the call page minimises it.
// A SwiftUI gesture on the page never sees a drag that starts on the video stage: the stage pages in a TabView (a UIKit
// paging scroll view), whose pan recognizer takes the touch first. So the page installs one UIKit pan recognizer on its
// hosting view that recognises SIMULTANEOUSLY with everything (taps, long-presses, the pager, lists keep working) and only
// acts on a mostly-vertical downward drag inside the call page. A vertical list scrolled away from its top scrolls instead
// (the pull starts only from a list at its top, like Android's nested-scroll rule).

/// ios-call-pass: places on the call page that own their own drag (the floating self-view you move between corners). A pull that
/// STARTS there is theirs, never a minimise (the page used to slide down with the self-view: both recognised at once). Window points.
@MainActor
enum PullToMinimizeExclusions {
    static var rects: [String: CGRect] = [:]
    static func set(_ id: String, _ r: CGRect?) { rects[id] = r }
    static func contains(_ p: CGPoint) -> Bool { rects.values.contains { $0.contains(p) } }
}

extension View {
    /// Marks this view's frame as "a pull starting here is not a minimise".
    func noPullToMinimize(_ id: String) -> some View {
        background(GeometryReader { g in
            Color.clear
                .onAppear { PullToMinimizeExclusions.set(id, g.frame(in: .global)) }
                .onChange(of: g.frame(in: .global)) { PullToMinimizeExclusions.set(id, $0) }
                .onDisappear { PullToMinimizeExclusions.set(id, nil) }
        })
    }
}

struct PullToMinimizeInstaller: UIViewRepresentable {
    /// Follows the finger (pt, ≥ 0); nil when the page cannot be minimised.
    let onPull: ((CGFloat) -> Void)?
    /// The finger lifted: true = minimise.
    let onRelease: (Bool) -> Void

    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIView(context: Context) -> UIView {
        let v = Anchor(); v.isUserInteractionEnabled = false; v.backgroundColor = .clear
        v.coordinator = context.coordinator
        return v
    }
    func updateUIView(_ v: UIView, context: Context) {
        context.coordinator.onPull = onPull
        context.coordinator.onRelease = onRelease
        context.coordinator.anchor = v
    }
    static func dismantleUIView(_ v: UIView, coordinator: Coordinator) { coordinator.detach() }

    /// Attaches the recognizer once it is in a window (to the hosting view that contains the whole call page).
    final class Anchor: UIView {
        weak var coordinator: Coordinator?
        override func didMoveToWindow() {
            super.didMoveToWindow()
            if window != nil { coordinator?.attach(from: self) } else { coordinator?.detach() }
        }
    }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        var onPull: ((CGFloat) -> Void)?
        var onRelease: (Bool) -> Void = { _ in }
        weak var anchor: UIView?
        private weak var host: UIView?
        private var pan: UIPanGestureRecognizer?
        private var active = false

        func attach(from anchor: UIView) {
            self.anchor = anchor
            guard pan == nil else { return }
            // The nearest view controller's view: an ancestor of every tile, list and button on the call page.
            var r: UIResponder? = anchor
            while let next = r?.next, !(next is UIViewController) { r = next }
            guard let host = (r?.next as? UIViewController)?.view else { return }
            let p = UIPanGestureRecognizer(target: self, action: #selector(handle(_:)))
            p.delegate = self
            p.cancelsTouchesInView = false
            p.delaysTouchesBegan = false
            p.delaysTouchesEnded = false
            host.addGestureRecognizer(p)
            self.host = host; pan = p
        }

        func detach() {
            if let p = pan { host?.removeGestureRecognizer(p) }
            pan = nil; host = nil; active = false
        }

        func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }

        func gestureRecognizer(_ g: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            guard onPull != nil, let anchor, anchor.window != nil else { NSLog("[pull] refuse: no anchor/onPull"); return false }
            // Only touches on the call page itself (the anchor fills it), and never a slider / text field.
            guard anchor.bounds.contains(touch.location(in: anchor)) else { return false }
            if MainActor.assumeIsolated({ PullToMinimizeExclusions.contains(touch.location(in: nil)) }) { NSLog("[pull] refuse: excluded rect"); return false }
            var v = touch.view
            while let x = v {
                if x is UISlider || x is UITextField || x is UITextView { NSLog("[pull] refuse: control \(type(of: x))"); return false }
                // A vertical list away from its top owns the drag.
                if let s = x as? UIScrollView, s.contentSize.height > s.bounds.height + 1, s.contentOffset.y > -s.adjustedContentInset.top + 1 { NSLog("[pull] refuse: scroll \(type(of: s)) cs=\(s.contentSize) b=\(s.bounds.size) off=\(s.contentOffset.y) inset=\(s.adjustedContentInset.top)"); return false }
                if x === host { break }
                v = x.superview
            }
            NSLog("[pull] receive on \(touch.view.map { String(describing: type(of: $0)) } ?? "nil")")
            return true
        }

        func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
            guard let p = g as? UIPanGestureRecognizer, let view = p.view else { return false }
            let t = p.translation(in: view), vel = p.velocity(in: view)
            let dy = t.y != 0 ? t.y : vel.y, dx = t.x != 0 ? t.x : vel.x
            let ok = dy > 0 && abs(dy) > abs(dx) * 1.3
            NSLog("[pull] shouldBegin \(ok) dy=\(dy) dx=\(dx)")
            return ok
        }

        @objc func handle(_ p: UIPanGestureRecognizer) {
            guard let view = p.view, let onPull else { return }
            let t = p.translation(in: view)
            if p.state == .began || p.state == .ended || p.state == .cancelled || p.state == .failed { NSLog("[pull] state=\(p.state.rawValue) ty=\(t.y)") }
            switch p.state {
            case .began: active = true; onPull(max(0, t.y))
            case .changed: if active { onPull(max(0, t.y)) }
            case .ended:
                guard active else { return }
                active = false
                let v = p.velocity(in: view).y
                // calls-3 thresholds in points: 96 pt, or a flick (≥ 700 pt/s after ≥ 24 pt).
                onRelease(t.y > 96 || (t.y >= 24 && v >= 700))
            default:
                if active { active = false; onRelease(false) }
            }
        }
    }
}
