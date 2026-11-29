import SwiftUI

// Ambient (decorative / indefinite) motion — "nothing draws when nothing changes".
//
// `TimelineView(.animation)` and `repeatForever` run for as long as the view is in the hierarchy, and a page
// covered by a pushed page stays in it. Every decorative loop therefore goes through here:
//   * it runs only while the app is active, the view's page is not covered, and Reduce Motion is off;
//   * it is BOUNDED (a few cycles, then rests) and re-armed by coming back to the page / the app;
//   * it uses an implicit animation (the render server drives it) instead of a per-frame TimelineView where it can.
// Android twin: design/Ambient.kt.

private struct PageCoveredKey: EnvironmentKey { static let defaultValue = false }
extension EnvironmentValues {
    /// True while a pushed page fully covers the page this view is on (set by `clPush`).
    var clPageCovered: Bool {
        get { self[PageCoveredKey.self] }
        set { self[PageCoveredKey.self] = newValue }
    }
}

/// `@AmbientActive private var ambient` → `ambient` is true while decorative motion may run here.
@propertyWrapper
struct AmbientActive: DynamicProperty {
    @Environment(\.scenePhase) private var phase
    @Environment(\.clPageCovered) private var covered
    @ClReduceMotion private var reduce
    var wrappedValue: Bool { phase == .active && !covered && !reduce }
}

/// `@DecorActive private var decor` → like `@AmbientActive`, and also false while the phone's `PerfTier` has no budget for purely
/// decorative loops (old phone, Low Power Mode, hot). For motion that carries NO information (a float, falling snow). Typing dots,
/// spinners and presence pings keep `@AmbientActive`: they say something.
@propertyWrapper
struct DecorActive: DynamicProperty {
    @AmbientActive private var ambient
    @ClPerfTier private var tier
    var wrappedValue: Bool { ambient && tier.decorativeLoops }
}

private struct AmbientLoop: ViewModifier {
    @Binding var flag: Bool
    let animation: Animation
    let decorative: Bool
    @AmbientActive private var ambient
    @ClPerfTier private var tier
    private var active: Bool { ambient && (!decorative || tier.decorativeLoops) }
    func body(content: Content) -> some View {
        content
            .onAppear { apply(active) }
            .onChange(of: active) { apply($0) }
    }
    private func apply(_ on: Bool) {
        if on {
            flag = false   // restart from rest, then run
            DispatchQueue.main.async { withAnimation(animation) { flag = true } }
        } else {
            var t = Transaction(); t.disablesAnimations = true
            withTransaction(t) { flag = false }   // cancels a running repeat
        }
    }
}

extension View {
    /// Drives `flag` false → true with `animation` (use `.repeatCount(odd, …)` so it ends on its target) only while ambient-active.
    /// `decorative: true` = the loop carries no information, so it also rests while `PerfTier.decorativeLoops` is false (perf lane E).
    func clAmbientLoop(_ flag: Binding<Bool>, _ animation: Animation, decorative: Bool = false) -> some View {
        modifier(AmbientLoop(flag: flag, animation: animation, decorative: decorative))
    }
}
