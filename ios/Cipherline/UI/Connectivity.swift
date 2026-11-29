import SwiftUI

/// Desktop OfflineScreen + BackOnlineHost, in a mobile form (twin of android/.../ui/Connectivity.kt). A phone drops its connection
/// all the time and every chat is still readable from the local store, so a full-screen blocker (desktop) would be the wrong call here:
/// a slim "You're offline" strip stays under the status bar while the socket is down (it reconnects by itself), and after an outage of
/// 2 minutes or more a small "Back online" note says how long it was (core `backOnlineStep`: desktop's 2 min / 10 min rules). A server kill
/// switch (close 4503) is NOT offline: the suspended screen owns that. WRITTEN BLIND (Mac unreachable).
@MainActor
final class Connectivity: ObservableObject {
    static let shared = Connectivity()
    @Published var offline = false
    @Published var note: String?
    private var tracker = BackOnlineStateFfi(offlineSinceMs: nil, lastShownMs: nil)
    private var noteTask: Task<Void, Never>?

    func dismissNote() { noteTask?.cancel(); note = nil }

    func update(connection conn: String, signedIn: Bool, suspended: Bool) {
        guard signedIn else { offline = false; note = nil; tracker = BackOnlineStateFfi(offlineSinceMs: nil, lastShownMs: nil); return }
        // Only a socket that is waiting to redial is "offline"; Connecting at boot, Paused (backgrounded) and Stopped are not an outage.
        let down = conn.hasPrefix("Reconnecting"), up = conn == "Open"
        guard down || up else { return }
        offline = down && !suspended
        if down { noteTask?.cancel(); note = nil }   // conv-state: offline again, a note still up is stale
        let step = backOnlineStep(state: tracker, online: up, nowMs: Int64(Date().timeIntervalSince1970 * 1000))
        tracker = step.state
        guard let ms = step.showAfterMs else { return }
        noteTask?.cancel()
        noteTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 1_500_000_000)   // a beat after the return, and only if it is still up then
            guard !Task.isCancelled, Core.shared.connection == "Open" else { return }
            self?.note = "You were offline for \(formatOutage(ms: ms))."
            try? await Task.sleep(nanoseconds: 4_500_000_000)
            if !Task.isCancelled { self?.note = nil }
        }
    }
}

struct OfflineStrip: View {
    var body: some View {
        HStack(spacing: 10) {
            ClIconView(icon: .signal, size: 16, color: Cl.Colors.flash)
            ClText("You’re offline", Cl.Roles.rowTitle)
            ClText("Reconnecting automatically", Cl.Roles.caption, tone: .tertiary).lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.flash.opacity(0.5)))
        .padding(.horizontal, 10).padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }
}

struct BackOnlineToast: View {
    let note: String
    var onDismiss: () -> Void = {}
    var body: some View {
        HStack(spacing: 10) {
            ClIconView(icon: .success, size: 18, color: Cl.Colors.ok)
            VStack(alignment: .leading, spacing: 2) {
                ClText("Back online", Cl.Roles.rowTitle)
                ClText(note, Cl.Roles.caption, tone: .secondary)
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(Cl.Colors.ok.opacity(0.5)))
        .swipeAwayNotice(onDismiss)
        .padding(.top, 8)
        .transition(.move(edge: .top).combined(with: .opacity))
        .accessibilityElement(children: .combine)
    }
}
