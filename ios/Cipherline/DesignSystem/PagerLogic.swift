import CoreGraphics

// Pure rules for the Home pager (Servers · Messages · Group chats · Friends) and for "is this drag the pager's or the list's?".
// No SwiftUI / UIKit, so CipherlineLogicTests covers them without a host app (ios-chrome-pass A and C).

/// Where the pager lands. Positions are in pages (0 = the first page); `width` is one page in points.
enum PagerSettle {
    /// Past either end the page follows the finger at 0.3 (the mobile pager's `math/pager.ts`).
    static func rubberBand(_ raw: CGFloat, count: Int) -> CGFloat {
        let last = CGFloat(max(count - 1, 0))
        return raw < 0 ? raw * 0.3 : raw > last ? last + (raw - last) * 0.3 : raw
    }

    /// The page a released drag commits to: past halfway, or a flick over 0.4 pt/ms in the drag's direction; a flick AGAINST the
    /// drag cancels it. A long drag can cross more than one page. `velocity` is the finger's horizontal speed in pt/s.
    static func target(start: Int, position: CGFloat, velocity: CGFloat, width: CGFloat, count: Int) -> Int {
        guard count > 0 else { return 0 }
        guard position.isFinite, width > 0 else { return clamp(start, count) }
        let disp = position - CGFloat(start)
        let dx = -disp * width
        let v = velocity.isFinite ? velocity / 1000 : 0
        var dir = 0
        if abs(dx) > width * 0.5 { dir = disp > 0 ? 1 : -1 }
        else if abs(v) > 0.4 && dx != 0 && (v > 0) == (dx > 0) { dir = disp > 0 ? 1 : -1 }
        if dir != 0 && abs(v) > 0.4 && (v > 0) != (dx > 0) { dir = 0 }
        let steps = dir == 0 ? 0 : max(1, Int(abs(disp).rounded()))
        return clamp(start + dir * steps, count)
    }

    /// Where an INTERRUPTED gesture settles (cancelled by the system, the app sent to the background, the pager torn down or
    /// re-laid out mid-drag): the nearest whole page. Never a fraction — a fractional resting position is the "stuck between
    /// pages" state the owner hit on his iPhone X.
    static func nearest(_ position: CGFloat, count: Int) -> Int {
        guard count > 0 else { return 0 }
        guard position.isFinite else { return 0 }
        return clamp(Int(position.rounded()), count)
    }

    /// Is the pager at rest on a whole page?
    static func isSettled(_ position: CGFloat, dragging: Bool) -> Bool {
        !dragging && position.isFinite && position == position.rounded()
    }

    static func clamp(_ i: Int, _ count: Int) -> Int { min(max(i, 0), max(count - 1, 0)) }
}

/// The shared Home top bar (Messages · Group chats · Friends) sits over the pages from `first` on; toward a page before it
/// (Servers, which has its own masthead) it must leave EXACTLY as fast as the page under it. Computed from the (animated)
/// position every frame, so a jump across two pages (a pill tap, a long fling) keeps bar and page together.
enum PagerBar {
    static func offset(position: CGFloat, first: Int, width: CGFloat) -> CGFloat {
        position < CGFloat(first) ? (CGFloat(first) - position) * width : 0
    }
}

/// Is this drag the pager's (sideways) or the list's (vertical)? Decided once, from the travel since the finger went down
/// (the velocity right at the threshold is noisy; it is the fallback only when there is no travel yet).
enum PagerAxis {
    /// Sideways while |dy| <= 1.2 |dx| (within ~50 degrees of the horizontal) — Android's AxisRule (design/AxisLock.kt).
    static let ratio: CGFloat = 1.2
    /// In a narrow vertical list that the thumb scrolls in an arc (the server rail), only a clearly sideways drag pages:
    /// |dy| <= 0.58 |dx| (within ~30 degrees). ios-chrome-pass C: "I really struggle to scroll up and down in the server rail".
    static let strictRatio: CGFloat = 0.58

    static func isSideways(translation t: CGPoint, velocity v: CGPoint, strict: Bool) -> Bool {
        let d = abs(t.x) + abs(t.y) >= 2 ? t : v
        guard d.x != 0, d.x.isFinite, d.y.isFinite else { return false }
        return abs(d.y) <= abs(d.x) * (strict ? strictRatio : ratio)
    }
}

/// The settle curve the pager runs itself, frame by frame: CSS cubic-bezier(0.24, 0.76, 0.18, 1) over `duration` (the mobile
/// pager's). ios-chrome-pass A: the settle used to be a SwiftUI animation of `position`; every view that reads the position (the
/// strip, the shared top bar drawn OUTSIDE the strip, the pill) then interpolated its OWN derived value, and the bar could land on
/// a different page than the strip — reproduced on the simulator: after a quick flick from the server rail to Messages the strip
/// showed Messages while the bar was still parked off-screen where it sits for Servers. Writing the real position every frame
/// leaves one truth that every view reads.
enum PagerEase {
    static let duration: Double = 0.47
    /// Eased progress 0...1 for linear time `t` 0...1 (exactly 0 at 0 and 1 at 1, never outside).
    static func value(_ t: Double) -> Double {
        if !(t > 0) { return 0 }
        if t >= 1 { return 1 }
        let (x1, y1, x2, y2) = (0.24, 0.76, 0.18, 1.0)
        // Solve bezierX(u) = t for u (Newton, then bisection as a fallback), return bezierY(u).
        func bx(_ u: Double) -> Double { let m = 1 - u; return 3 * m * m * u * x1 + 3 * m * u * u * x2 + u * u * u }
        func by(_ u: Double) -> Double { let m = 1 - u; return 3 * m * m * u * y1 + 3 * m * u * u * y2 + u * u * u }
        func dbx(_ u: Double) -> Double { let m = 1 - u; return 3 * m * m * x1 + 6 * m * u * (x2 - x1) + 3 * u * u * (1 - x2) }
        var u = t
        for _ in 0..<8 {
            let d = dbx(u)
            if abs(d) < 1e-6 { break }
            let next = u - (bx(u) - t) / d
            if next < 0 || next > 1 { break }
            u = next
        }
        if abs(bx(u) - t) > 1e-5 {
            var lo = 0.0, hi = 1.0
            for _ in 0..<40 { let mid = (lo + hi) / 2; if bx(mid) < t { lo = mid } else { hi = mid } }
            u = (lo + hi) / 2
        }
        return min(max(by(u), 0), 1)
    }

    /// The position at `elapsed` seconds of a settle from `from` to `to`.
    static func position(from: CGFloat, to: CGFloat, elapsed: Double, duration: Double = PagerEase.duration) -> CGFloat {
        guard duration > 0 else { return to }
        let k = value(elapsed / duration)
        return k >= 1 ? to : from + (to - from) * CGFloat(k)
    }
}

/// The Home pages on screen at a pager position (a page between two shows parts of both). ios-chrome-2 item 2: an animated picture
/// on a page that is not shown (the Servers banner while Messages is up) stays still instead of playing off screen.
enum PagerVisible {
    static func range(_ position: CGFloat, count: Int) -> ClosedRange<Int> {
        guard count > 0 else { return 0...0 }
        guard position.isFinite else { return 0...0 }
        let p = min(max(position, 0), CGFloat(count - 1))
        // 0.001 of a page (well under a point) does not count: a settled pager shows exactly one page.
        let lo = Int((p + 0.001).rounded(.down)), hi = Int((p - 0.001).rounded(.up))
        return min(lo, hi)...max(lo, hi)
    }
}
