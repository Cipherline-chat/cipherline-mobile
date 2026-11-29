import SwiftUI

/// The one way every transient notice (snackbar, toast, banner chip) goes away early: drag it sideways (it follows the finger and
/// fades; past ~30% of its width or 120 pt it leaves) and VoiceOver gets a "Dismiss" action. Auto-dismiss timers stay the caller's.
/// Twin of Android `Modifier.swipeAwayNotice` (SwipeAway.kt). Reduce Motion: the drag still follows the finger, the exit is instant.
func swipeAwayCommits(offset: CGFloat, width: CGFloat) -> Bool {
    let threshold = max(24, min(width * 0.3, 120))
    return abs(offset) >= threshold
}

private struct SwipeAwayNotice: ViewModifier {
    let onDismiss: () -> Void
    @ClReduceMotion private var still
    @State private var dx: CGFloat = 0
    @State private var width: CGFloat = 0
    func body(content: Content) -> some View {
        content
            .clNoPageSwipe()  // the page's own swipes (chat info, back) must not steal this drag
            .background(GeometryReader { g in Color.clear.onAppear { width = g.size.width }.onChange(of: g.size.width) { width = $0 } })
            .offset(x: dx)
            .opacity(width > 0 ? max(0.25, 1 - abs(dx) / width) : 1)
            .simultaneousGesture(
                DragGesture(minimumDistance: 12)
                    .onChanged { v in if abs(v.translation.width) > abs(v.translation.height) { dx = v.translation.width } }
                    .onEnded { _ in
                        if swipeAwayCommits(offset: dx, width: width) {
                            if still { onDismiss() }
                            else {
                                withAnimation(.easeOut(duration: 0.14)) { dx = dx < 0 ? -width : width }
                                DispatchQueue.main.asyncAfter(deadline: .now() + 0.14) { onDismiss() }
                            }
                        } else {
                            withAnimation(still ? nil : .easeOut(duration: 0.16)) { dx = 0 }
                        }
                    }
            )
            .accessibilityAction(named: "Dismiss") { onDismiss() }
    }
}

extension View {
    /// Make a transient notice swipe-dismissable (and VoiceOver-dismissable).
    func swipeAwayNotice(_ onDismiss: @escaping () -> Void) -> some View { modifier(SwipeAwayNotice(onDismiss: onDismiss)) }
}
