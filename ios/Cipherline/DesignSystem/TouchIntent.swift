import CoreGraphics

/// Pure rule for "is this drag the control's, or the page's?" — no UIKit so it is unit-tested without a host app.
///
/// Why (owner, real iPhone): a vertical swipe that STARTS on a control must scroll the enclosing ScrollView. SwiftUI drag gestures
/// attached to a view inside a ScrollView stop it scrolling, however they are attached (measured on the simulator: exclusive
/// `DragGesture(minimumDistance: 0)`, a simultaneous one, and a simultaneous `DragGesture(minimumDistance: 6)` all did). A UIKit pan
/// recogniser that FAILS on a vertical start (see `HScrub`) leaves the scroll view's own pan alone.
enum ScrubAxis {
    /// A pan whose initial direction (travel or velocity) is more sideways than vertical belongs to the control; anything else (including a dead tie) scrolls.
    static func isHorizontal(velocity v: CGPoint) -> Bool { abs(v.x) > abs(v.y) }
}

/// ios-chrome-2 (owner, real iPhone): "when swiping between pages it is opening the channels / chats my finger first laid on".
/// The page / swipe-back pan on the window runs ALONGSIDE every other recogniser on the touch (SwipeCenter's
/// `shouldRecognizeSimultaneouslyWith` — needed so SwiftUI's own press gestures do not fail it before it has moved). The rows under
/// the finger travel WITH the finger while the strip follows it, so their tap recognisers saw a touch that never left them and fired
/// on lift-off (measured on the simulator: a slow 19 pt sideways drag starting on a rail icon opened that server; on iOS 16 SwiftUI's
/// gestures all ride one recogniser per hosting view, so Buttons do the same). The moment the pan takes the drag, every other
/// recogniser on that touch is cancelled — except the scroll views' own pan / pinch (a vertical list is waiting for this pan to fail
/// and must stay able to scroll the next touch) and the pan itself.
enum TouchClaim {
    static func cancels(isSelf: Bool, isScrollViewPanOrPinch: Bool, enabled: Bool) -> Bool {
        enabled && !isSelf && !isScrollViewPanOrPinch
    }
}
