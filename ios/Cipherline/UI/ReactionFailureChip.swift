import SwiftUI

/// Desktop shows a reaction that failed to send ON THE MESSAGE, as a red chip in the reaction row;
/// tapping it opens Retry / Remove instead of toggling. One shared store, refreshed by
/// `ReactionFailureWatcher`, so a message row reads it without a signature change.
@MainActor final class ReactionFailures: ObservableObject {
    static let shared = ReactionFailures()
    /// perf-b: publishes ONLY when a conversation's list really changed (`FailureIndex.set`). Every visible message row observes this
    /// store, and the old unconditional write on each chat open (and each incoming message) re-rendered the whole feed.
    private var index = FailureIndex<FailedReactionFfi>(messageId: { $0.messageId }, key: { "\($0.messageId)\u{1}\($0.emoji)\u{1}\($0.add)\u{1}\($0.title)\u{1}\($0.reason)" })
    func forMessage(_ id: String) -> [FailedReactionFfi] { index.forMessage(id) }
    func refresh(_ conversationId: String) {
        Task { set(conversationId, await engineIO { Core.shared.engine.failedReactions(conversationId: conversationId) }) }
    }
    /// Also fed by `ThreadPrefetch` (read before the tap lands), so the open finds the list already in place and publishes nothing.
    func set(_ conversationId: String, _ list: [FailedReactionFfi]) {
        var next = index
        guard next.set(conversationId, list) else { return }
        objectWillChange.send()
        index = next
    }
}

struct ReactionFailureWatcher: View {
    let conversationId: String
    @ObservedObject private var core = Core.shared
    var body: some View {
        Color.clear.frame(height: 0)
            .task(id: conversationId) { ReactionFailures.shared.refresh(conversationId) }
            .onReceive(core.events) { e in
                if case let .messagesChanged(ids) = e, ids.contains(conversationId) { ReactionFailures.shared.refresh(conversationId) }
            }
    }
}

struct FailedReactionChip: View {
    let conversationId: String
    let f: FailedReactionFfi
    let count: Int
    @State private var open = false
    var body: some View {
        HStack(spacing: 5) {
            Text(f.emoji).font(.system(size: 18))
            ClText("\(count)", Cl.TypeRole(postScriptName: "Nunito-Bold", size: 12.5, lineHeight: 16, tracking: 0), color: Cl.Colors.flash)
        }
        .padding(.horizontal, 8).frame(minWidth: 48, minHeight: 28)
        .background(Cl.Colors.flash.opacity(0.15), in: Capsule())
        .overlay(Capsule().strokeBorder(Cl.Colors.flash.opacity(0.6), lineWidth: 1))
        .contentShape(Capsule())
        .onTapGesture { open = true }
        .accessibilityLabel("\(f.title): \(f.emoji) \(count). Opens options.").accessibilityAddTraits(.isButton)
        .confirmationDialog("\(f.emoji)  \(f.title)", isPresented: $open, titleVisibility: .visible) {
            Button("Retry") { try? Core.shared.engine.retryFailedReaction(messageId: f.messageId, emoji: f.emoji); ReactionFailures.shared.refresh(conversationId) }
            Button(f.add ? "Remove" : "Keep", role: .destructive) { Core.shared.engine.discardFailedReaction(messageId: f.messageId, emoji: f.emoji); ReactionFailures.shared.refresh(conversationId) }
            Button("Cancel", role: .cancel) {}
        } message: { Text(f.reason) }
    }
}
