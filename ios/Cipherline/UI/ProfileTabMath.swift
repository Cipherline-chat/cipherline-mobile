import CoreGraphics

/// ios-profile item 3: the pure arithmetic behind the profile tab pager (logic-tested in ProfileTabMathTests).
/// `position` is the pager's fractional page index: 1.0 = the second tab fully shown, 1.4 = 40 % of the way to the third.
enum ProfileTabMath {
    /// The tab the row should treat as selected (text colour, VoiceOver) while the pager is between two pages.
    static func nearest(_ position: CGFloat, count: Int) -> Int {
        guard count > 0 else { return 0 }
        return min(max(Int(position.rounded()), 0), count - 1)
    }

    /// The underline under the tab row at a fractional `position`: it slides from tab ⌊p⌋ to tab ⌈p⌉ and its width blends
    /// between the two tabs' widths, so it moves in step with the finger. `spans[i]` = tab i's (x, width) in the row.
    static func indicator(spans: [(x: CGFloat, w: CGFloat)], position: CGFloat) -> (x: CGFloat, w: CGFloat)? {
        guard !spans.isEmpty else { return nil }
        let p = min(max(position, 0), CGFloat(spans.count - 1))
        let lo = Int(p.rounded(.down)), hi = min(lo + 1, spans.count - 1)
        let f = p - CGFloat(lo)
        let a = spans[lo], b = spans[hi]
        return (a.x + (b.x - a.x) * f, a.w + (b.w - a.w) * f)
    }

    /// profile-swipe: who takes a sideways drag that starts on the profile's tab pages. Rightward on the FIRST tab (at rest there) or
    /// from the screen edge = the page's swipe-back; anything else pages the tabs (leftward on the last tab rubber-bands). A pager
    /// caught mid-glide away from the first tab keeps the drag, so a quick reverse flick catches it instead of closing the profile.
    enum SwipeOwner: Equatable { case tabs, back }
    /// The edge strip (pt, from the window's left) where a rightward drag always means back, like UIKit's edge-pop.
    static let backEdge: CGFloat = 24
    static func swipeOwner(rightward: Bool, startX: CGFloat, position: CGFloat) -> SwipeOwner {
        guard rightward else { return .tabs }
        if startX <= backEdge || !(position > 0.001) { return .back }
        return .tabs
    }

    /// The tab a released drag lands on: the drag started at `start` (pages, fractional when it caught a glide), moved `dx` pt
    /// (positive = rightward), lifted at `velocity` pt/s. Same rule as the Home pager (`PagerSettle`: past halfway or a flick).
    static func release(start: CGFloat, dx: CGFloat, velocity: CGFloat, width: CGFloat, count: Int) -> Int {
        let at = PagerSettle.rubberBand(start - dx / max(width, 1), count: count)
        return PagerSettle.target(start: PagerSettle.nearest(start, count: count), position: at, velocity: velocity, width: width, count: count)
    }
}
