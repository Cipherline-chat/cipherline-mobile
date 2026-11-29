import SwiftUI

// SRV-089 (iOS twin of KeyWaitPane.kt — written blind, the Mac build host is unreachable): desktop's
// whole-pane "Getting this channel's keys". The lifecycle, stages (real signals only), give-up and
// its memory live in the core (cl-sync key_wait_pane.rs); this file draws them.

/// The pane's state for a server channel, opened per visit and re-read on change events and on the
/// core's own poll hint.
@MainActor final class KeyWaitPaneModel: ObservableObject {
    @Published var view: KeyWaitPaneFfi?
    private let channelId: String
    init(channelId: String) { self.channelId = channelId; Core.shared.engine.keyWaitPaneOpen(channelId: channelId) }
    func refresh(loading: Bool, reduceMotion: Bool) {
        view = Core.shared.engine.keyWaitPaneView(channelId: channelId, loading: loading, reducedMotion: reduceMotion)
    }
}

struct KeyWaitPaneHost<Content: View>: View {
    let serverId: String
    let channelId: String
    let loading: Bool
    @ViewBuilder let content: (KeyWaitPaneFfi?) -> Content
    @StateObject private var model: KeyWaitPaneModel
    @ObservedObject private var core = Core.shared
    @ClReduceMotion private var reduce
    init(serverId: String, channelId: String, loading: Bool, @ViewBuilder content: @escaping (KeyWaitPaneFfi?) -> Content) {
        self.serverId = serverId; self.channelId = channelId; self.loading = loading; self.content = content
        _model = StateObject(wrappedValue: KeyWaitPaneModel(channelId: channelId))
    }
    var body: some View {
        content(model.view)
            .task(id: "\(channelId)|\(loading)") {
                while !Task.isCancelled {
                    model.refresh(loading: loading, reduceMotion: reduce)
                    try? await Task.sleep(nanoseconds: UInt64(model.view?.pollMs ?? 5_000) * 1_000_000)
                }
            }
            .onReceive(core.events) { e in
                switch e {
                case let .messagesChanged(ids) where ids.contains(channelId): model.refresh(loading: loading, reduceMotion: reduce)
                case let .channelKeysChanged(ids) where ids.contains(channelId): model.refresh(loading: loading, reduceMotion: reduce)
                default: break
                }
            }
    }
}

/// The staged key-loading layer over the feed (desktop `ChannelKeyWait`).
struct ChannelKeyWaitLayer: View {
    let v: KeyWaitPaneFfi
    @ClReduceMotion private var reduce
    @State private var pulse = false
    private var steps: [String] { ["asking", "asked", "received", "building"] }
    private var at: Int { v.stage == "stalled" ? 1 : max(0, steps.firstIndex(of: v.stage) ?? 0) }
    var body: some View {
        VStack(spacing: 12) {
            ZStack {
                Circle().fill(Cl.Colors.lume.opacity(0.10)).overlay(Circle().strokeBorder(Cl.Colors.lume.opacity(0.30), lineWidth: 1))
                ClIconView(icon: v.stage == "received" || v.stage == "building" ? .check : .lock, size: 26, color: Cl.Colors.lume)
            }
            .frame(width: 64, height: 64)
            .opacity(v.stage == "stalled" ? 0.7 : (reduce ? 1 : (pulse ? 1 : 0.55)))
            ClText(v.title, Cl.Roles.bodyStrong, align: .center)
            ClText(v.detail, Cl.Roles.caption, tone: .secondary, align: .center)
            HStack(spacing: 6) {
                ForEach(0..<steps.count, id: \.self) { i in
                    RoundedRectangle(cornerRadius: 2).fill(i <= at ? Cl.Colors.lume.opacity(i == at ? 0.95 : 0.5) : Cl.Colors.border).frame(width: 28, height: 4)
                }
            }.padding(.top, 4)
        }
        .padding(.horizontal, 32).frame(maxWidth: 340 + 64)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Cl.Colors.abyss)
        .opacity(v.phase == "exiting" ? 0.6 : 1)
        .accessibilityElement(children: .combine)
        .onAppear { if !reduce { withAnimation(.easeInOut(duration: 1.1).repeatForever(autoreverses: true)) { pulse = true } } }
    }
}

/// The ONE banner over the feed once a wait has gone unanswered (desktop `ChannelKeyWaitBanner`).
struct ChannelKeyWaitBanner: View {
    let v: KeyWaitPaneFfi
    let serverId: String
    let channelId: String
    /// Hides the banner for the current wait (the host re-arms it when the banner goes away or a new wait starts). Swipe either way, or
    /// VoiceOver's "Dismiss" action.
    var onDismiss: () -> Void = {}
    @State private var asked = false
    @State private var dragX: CGFloat = 0
    var body: some View {
        HStack(spacing: 10) {
            ZStack { Circle().fill(Cl.Colors.lume.opacity(0.12)); ClIconView(icon: .lock, size: 14, color: Cl.Colors.lume) }.frame(width: 28, height: 28)
            VStack(alignment: .leading, spacing: 2) {
                ClText(v.bannerTitle, Cl.Roles.bodyStrong)
                ClText(v.bannerDetail, Cl.Roles.caption, tone: .secondary)
            }
            Spacer(minLength: 0)
            ClButton(asked ? v.bannerRetried : v.bannerRetry, variant: .ghost, size: .sm) {
                asked = true
                Task {
                    await Core.shared.engine.retryChannelKeys(serverId: serverId, channelId: channelId)
                    try? await Task.sleep(nanoseconds: 8_000_000_000)
                    asked = false
                }
            }.disabled(asked)
        }
        .padding(12)
        .background(Cl.Colors.raise, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
        .padding(.horizontal, 10).padding(.vertical, 8)
        .clNoPageSwipe()  // a sideways drag on the banner dismisses it; it must not open chat info
        .offset(x: dragX)
        .opacity(1 - min(0.8, abs(dragX) / 300))
        .gesture(DragGesture(minimumDistance: 12)
            .onChanged { g in if abs(g.translation.width) > abs(g.translation.height) { dragX = g.translation.width } }
            .onEnded { g in
                if abs(g.translation.width) >= 96 {
                    withAnimation(.easeOut(duration: 0.14)) { dragX = g.translation.width > 0 ? 600 : -600 }
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.14) { onDismiss() }
                } else { withAnimation(.easeOut(duration: 0.14)) { dragX = 0 } }
            })
        .accessibilityElement(children: .combine)
        .accessibilityAction(named: "Dismiss") { onDismiss() }
    }
}

/// Wraps a server channel's feed: hides it while the pane holds the list, draws the staged layer over it
/// and the single banner after a give-up. A DM / group passes through untouched.
struct KeyWaitPaneOverlay: ViewModifier {
    let serverId: String?
    let channelId: String
    let loading: Bool
    /// The banner was swiped away for this wait: it returns only after it has gone and a new wait raises it again.
    @State private var bannerDismissed = false
    func body(content: Content) -> some View {
        if let sid = serverId {
            KeyWaitPaneHost(serverId: sid, channelId: channelId, loading: loading) { v in
                content
                    .opacity(v?.holdList == true ? 0 : 1)
                    .overlay { if let v, v.phase == "shown" || v.phase == "exiting" { ChannelKeyWaitLayer(v: v) } }
                    // channel-blank: "pending" holds the feed back (<= 1.2 s) while a refresh decides whether the layer is needed; it drew nothing.
                    .overlay { if let v, v.phase == "pending" { ProgressView().progressViewStyle(.circular).tint(Cl.Colors.lume).accessibilityLabel("Loading messages") } }
                    .overlay(alignment: .top) { if let v, v.banner, v.phase == "hidden", !bannerDismissed { ChannelKeyWaitBanner(v: v, serverId: sid, channelId: channelId, onDismiss: { bannerDismissed = true }) } }
                    .onChange(of: v?.banner ?? false) { on in if !on { bannerDismissed = false } }
            }
        } else {
            content
        }
    }
}
