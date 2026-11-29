import Foundation
import SwiftUI

/// Crash / kill / network-drop "Rejoin call?" (gap-calls L14), iOS side — WRITTEN BLIND. The core owns the
/// record (`rejoinSave` / `rejoinLoad`, SQLCipher, <= 150 s old, DM key included, never a LiveKit token); this
/// object heartbeats it while a call is live, clears it on every normal way out, and on launch (or an
/// involuntary disconnect) confirms the call is still going before offering the banner. Never an
/// automatic re-entry: the mic only opens when the person taps Rejoin. Mirrors Android calls/CallRejoin.kt.
@MainActor
final class CallRejoin: ObservableObject {
    static let shared = CallRejoin()
    @Published private(set) var offer: CallRejoinFfi?
    @Published private(set) var busy = false
    @Published private(set) var lost = false
    private var beat: Task<Void, Never>?
    private var checked = false
    private var core: ClEngine { CallManager.shared.core }

    func save() {
        guard let d = CallManager.shared.rejoinSnapshot() else { return }
        _ = core.rejoinSave(d: d)
    }

    func begin() {
        beat?.cancel(); offer = nil; save()
        let every = UInt64(max(1, core.rejoinHeartbeatMs())) * 1_000_000
        beat = Task { [weak self] in
            while !Task.isCancelled { try? await Task.sleep(nanoseconds: every); self?.save() }
        }
    }

    func end() { beat?.cancel(); beat = nil; core.rejoinClear() }

    /// The connection dropped while in the call: keep the record, confirm, offer.
    func dropped() {
        beat?.cancel(); beat = nil
        guard let d = core.rejoinLoad() ?? CallManager.shared.rejoinSnapshot() else { return }
        lost = true
        Task { await confirm(d) }
    }

    func check() {
        guard !checked else { return }
        checked = true
        guard case .idle = CallManager.shared.state, let d = core.rejoinLoad() else { return }
        lost = false
        Task { await confirm(d) }
    }

    private func confirm(_ d: CallRejoinFfi) async {
        let started = Date()
        while true {
            let st = try? await core.callStatus(callId: d.sessionId)
            let active: Bool? = st.flatMap { $0.error ? nil : $0.active }
            switch core.decideRejoinOffer(active: active, elapsedMs: Int64(Date().timeIntervalSince(started) * 1000)) {
            case "offer": if case .idle = CallManager.shared.state { offer = d }; return
            case "discard": core.rejoinClear(); return
            default: try? await Task.sleep(nanoseconds: UInt64(core.rejoinStatusRetryMs()) * 1_000_000)
            }
        }
    }

    func rejoin() {
        guard let d = offer else { return }
        busy = true
        CallManager.shared.rejoin(d)
        offer = nil; busy = false
    }

    func dismiss() { offer = nil; busy = false; core.rejoinClear() }
}

/// The banner (desktop CallRejoinBanner copy). Hook: one line in CallOverlay's ZStack.
struct CallRejoinBanner: View {
    @ObservedObject var model = CallRejoin.shared
    var body: some View {
        if let d = model.offer {
            let target = CallManager.shared.core.describeRejoinTarget(kind: d.kind, title: d.title)
            VStack {
                HStack(spacing: 10) {
                    Image(systemName: "phone.fill").foregroundStyle(.green)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(model.lost ? "You were disconnected from \(target)." : "Cipherline restarted while you were in \(target).").font(.subheadline.bold())
                        Text("It's still going — rejoin?").font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 4)
                    Button("Rejoin") { model.rejoin() }.buttonStyle(.borderedProminent).disabled(model.busy)
                    Button { model.dismiss() } label: { Image(systemName: "xmark") }.accessibilityLabel("Dismiss")
                }
                .padding(12)
                .background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 14))   // call-popups-dark: a call surface = dark island (Android's card)
                .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(ClDark.Colors.lume.opacity(0.35), lineWidth: 1))
                .padding(.horizontal, 10)
                Spacer()
            }
            .task { }
            .clIsland()
        }
    }
}
