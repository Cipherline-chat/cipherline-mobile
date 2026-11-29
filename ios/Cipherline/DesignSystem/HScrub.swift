import SwiftUI
import UIKit

/// A transparent overlay that gives a slider-like control its touches WITHOUT stealing the page's vertical scroll.
/// Sideways drags (`onDrag`) and taps (`onTap`, `onDoubleTap`) are the control's; a pan that starts vertical FAILS, so the
/// enclosing ScrollView's own pan scrolls the page and the control is untouched. Locations are in the overlay's own space.
struct HScrub: UIViewRepresentable {
    /// `ended` is true on the last call of a drag (and on a cancelled one).
    var onDrag: (CGPoint, _ ended: Bool) -> Void
    var onTap: (CGPoint) -> Void
    var onDoubleTap: (() -> Void)? = nil

    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIView(context: Context) -> UIView {
        let v = UIView()
        v.backgroundColor = .clear
        let c = context.coordinator
        let pan = UIPanGestureRecognizer(target: c, action: #selector(Coordinator.pan(_:)))
        pan.delegate = c
        pan.maximumNumberOfTouches = 1
        let tap = UITapGestureRecognizer(target: c, action: #selector(Coordinator.tap(_:)))
        let dbl = UITapGestureRecognizer(target: c, action: #selector(Coordinator.double(_:)))
        dbl.numberOfTapsRequired = 2
        tap.delegate = c; dbl.delegate = c
        v.addGestureRecognizer(pan); v.addGestureRecognizer(tap); v.addGestureRecognizer(dbl)
        return v
    }
    func updateUIView(_ uiView: UIView, context: Context) {
        let c = context.coordinator
        c.onDrag = onDrag; c.onTap = onTap; c.onDoubleTap = onDoubleTap
    }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        var onDrag: (CGPoint, Bool) -> Void = { _, _ in }
        var onTap: (CGPoint) -> Void = { _ in }
        var onDoubleTap: (() -> Void)?

        @objc func pan(_ g: UIPanGestureRecognizer) {
            let p = g.location(in: g.view)
            switch g.state {
            case .began, .changed: onDrag(p, false)
            case .ended, .cancelled, .failed: onDrag(p, true)
            default: break
            }
        }
        @objc func tap(_ g: UITapGestureRecognizer) { if g.state == .ended { onTap(g.location(in: g.view)) } }
        @objc func double(_ g: UITapGestureRecognizer) { if g.state == .ended { onDoubleTap?() } }

        /// The pan only begins for a sideways start; a vertical one fails here and the scroll view takes it.
        func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
            guard let pan = g as? UIPanGestureRecognizer else { return true }
            // The travel so far is the reliable signal at this moment (the velocity can still read ~0 right at the threshold).
            let t = pan.translation(in: pan.view)
            return ScrubAxis.isHorizontal(velocity: t == .zero ? pan.velocity(in: pan.view) : t)
        }
        func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
            // The single and double tap coexist (the single fires at once, as the old SwiftUI pair did).
            g is UITapGestureRecognizer && other is UITapGestureRecognizer
        }
    }
}

/// ios-chrome-pass C: press-and-hold, then drag — for a row inside a SCROLLING list (the server rail's reorder) — plus the row's
/// tap. The rail used SwiftUI's `LongPressGesture.sequenced(before: DragGesture(minimumDistance: 0))` on every tile: a SwiftUI
/// gesture on content inside a ScrollView holds the scroll back (TouchIntent.swift's measurements; worst on iOS 16, the iPhone X),
/// and the rail is wall-to-wall tiles, so most scrolls started on one. A UIKit long press fails as soon as the finger travels
/// (`allowableMovement`), which leaves the scroll view's own pan alone; once it has fired it owns the finger (and the page swipe
/// stands aside via `SwipeCenter.holdBusy`).
struct HoldDrag: UIViewRepresentable {
    var minimumDuration: TimeInterval = 0.45
    var onTap: () -> Void
    /// The hold fired: the finger's point in the overlay's own space.
    var onBegan: (CGPoint) -> Void
    /// The finger moved: its travel in the enclosing scroll view's CONTENT space since the hold fired (auto-scroll included),
    /// and its travel on screen.
    var onMoved: (_ content: CGPoint, _ screen: CGPoint) -> Void
    /// Lifted (false) or cancelled by the system (true).
    var onEnded: (_ cancelled: Bool) -> Void

    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeUIView(context: Context) -> UIView {
        let v = UIView()
        v.backgroundColor = .clear
        v.isAccessibilityElement = false
        let c = context.coordinator
        let hold = UILongPressGestureRecognizer(target: c, action: #selector(Coordinator.hold(_:)))
        hold.minimumPressDuration = minimumDuration
        hold.allowableMovement = 10
        let tap = UITapGestureRecognizer(target: c, action: #selector(Coordinator.tap(_:)))
        v.addGestureRecognizer(hold); v.addGestureRecognizer(tap)
        return v
    }
    func updateUIView(_ uiView: UIView, context: Context) {
        let c = context.coordinator
        c.onTap = onTap; c.onBegan = onBegan; c.onMoved = onMoved; c.onEnded = onEnded
    }

    final class Coordinator: NSObject {
        var onTap: () -> Void = {}
        var onBegan: (CGPoint) -> Void = { _ in }
        var onMoved: (CGPoint, CGPoint) -> Void = { _, _ in }
        var onEnded: (Bool) -> Void = { _ in }
        private var startContent: CGPoint = .zero
        private var startScreen: CGPoint = .zero
        private weak var scroll: UIScrollView?

        @objc func tap(_ g: UITapGestureRecognizer) { if g.state == .ended { onTap() } }
        @objc func hold(_ g: UILongPressGestureRecognizer) {
            guard let v = g.view else { return }
            let screen = g.location(in: v.window)
            let content = scroll.map { g.location(in: $0) } ?? screen
            switch g.state {
            case .began:
                var p: UIView? = v.superview
                while let cur = p, !(cur is UIScrollView) { p = cur.superview }
                scroll = p as? UIScrollView
                startScreen = screen
                startContent = scroll.map { g.location(in: $0) } ?? screen
                SwipeCenter.shared.holdBusy = true
                onBegan(g.location(in: v))
            case .changed:
                onMoved(CGPoint(x: content.x - startContent.x, y: content.y - startContent.y), CGPoint(x: screen.x - startScreen.x, y: screen.y - startScreen.y))
            case .ended, .cancelled, .failed:
                SwipeCenter.shared.holdBusy = false
                onEnded(g.state != .ended)
            default: break
            }
        }
    }
}
