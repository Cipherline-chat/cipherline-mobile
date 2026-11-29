import SwiftUI
import UIKit

/// A high five RECEIVED (desktop `HighFiveOverlay` + `useProfileMoments`): the server delivers `user:high_five` and stores nothing;
/// a small celebration slides in from the top for a moment, with a tap of haptics. Never under Do Not Disturb. The desktop mascot
/// overlay is a Home-deck piece (dropped on the phone), so this is a pill; under Reduce Motion it just appears. Twin of Android
/// `ui/HighFive.kt`. iOS: written blind — it has not been built or run.
struct HighFiveHost: View {
    @State private var from: String?
    @State private var seq = 0
    @ClCelebrationReduced private var reduce
    var body: some View { islandBody.clIsland() }   // app themes: a dark island (spec §4)
    @ViewBuilder private var islandBody: some View {
        Group {
            // In a top safe-area inset: pushes the pages down instead of covering a header button.
            if let from {
                HStack(spacing: 8) {
                    ClIconView(icon: .hand, size: 16, color: ClDark.Colors.glow)
                    ClText("High five from \(from)", Cl.Roles.bodyStrong)
                }
                .padding(.horizontal, 16).padding(.vertical, 10)
                .background(Capsule().fill(ClDark.Colors.raise))
                .overlay(Capsule().strokeBorder(ClDark.Colors.lume.opacity(0.5), lineWidth: 1))
                .padding(.vertical, 6)
                .transition(reduce ? .opacity : .move(edge: .top).combined(with: .opacity))
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.updatesFrequently)
            }
        }
        .animation(reduce ? nil : .easeOut(duration: 0.25), value: from)
        .onReceive(Core.shared.events) { e in
            guard case let .live(name, json) = e, name == "user:high_five",
                  let d = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any],
                  (d["from_user_id"] as? String)?.isEmpty == false else { return }
            if OwnStatus.shared.value.status == "dnd" { return }
            let n = (d["from_username"] as? String).map { String($0.prefix(64)) }.flatMap { $0.isEmpty ? nil : $0 } ?? "Someone"
            from = n; seq += 1
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            let mine = seq
            Task { try? await Task.sleep(nanoseconds: reduce ? 1_600_000_000 : 2_600_000_000); if seq == mine { from = nil } }
        }
    }
}
