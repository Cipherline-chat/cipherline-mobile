import Combine
import Foundation

/// Closed-beta call diagnostics — twin of android calls/CallBeta.kt (diagnostics lane; written without a
/// Mac, NOT compiled). Observes `CallManager.state`; `CallManager` only says WHY a call ended
/// (`noteEnd`) and when a join failed. Peers (a COUNT), reconnects and E2EE failures feed the core's
/// per-call accumulator; the summary is built at call end (sent only when sharing is on, see BetaDiag).
///
/// The WebRTC stats sampler (round trip, loss, jitter, codecs, quality limitation, ICE route, per-track
/// video rows incl. the phone's own screen share) is `CallStatsSampler` (ios-share-q), started/stopped here.
/// STILL NOT WRITTEN on iOS: the one-way-audio watch (`betaCallInbound`).
@MainActor
enum CallBeta {
    private static var bag = Set<AnyCancellable>()
    private static var room: CallRoom?
    private static var task: Task<Void, Never>?
    private static var callType = "dm"

    private static var attached = false
    static func attach(_ mgr: CallManager) {
        guard !attached else { return }
        attached = true
        mgr.$state.sink { s in
            let r: CallRoom? = { if case let .inCall(room, _, _, _) = s { return room }; return nil }()
            if r === room { return }
            if room != nil { end() }
            if let r { begin(r, s) }
        }.store(in: &bag)
    }

    static func noteEnd(_ reason: String) { betaCallEndReason(reason: reason) }

    /// A join that never reached the room (REST refused, room connect failed). Enums only.
    /// calls-ux-2: `stage` = rest / key_wait / key_timeout / connect / setup; `reason` an enum (Android CallBeta.reasonOf twin).
    static func joinFailed(stage: String, kind: String, reason: String = "unknown") {
        BetaDiag.shared.report("call_join_failed", ["stage": stage, "kind": kind, "reason": reason])
        diagRecordFailure(kind: "call_join", message: "call join failed: stage=\(stage) kind=\(kind) reason=\(reason)") // Diagnostics' recent errors
    }

    private static func now() -> Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    private static func begin(_ r: CallRoom, _ s: CallManager.State) {
        room = r
        if case let .inCall(_, _, _, source) = s {
            switch source { case .dm: callType = "dm"; case .huddle: callType = "group"; case .voice: callType = "channel" }
        }
        betaCallBegin(callType: callType, e2ee: true, nowMs: now())
        task = Task { await watch(r) }
        CallStatsSampler.shared.start(r)
    }

    private static func end() {
        task?.cancel(); task = nil
        CallStatsSampler.shared.stop()
        room = nil
        BetaDiag.shared.callEnded()
    }

    private static func watch(_ r: CallRoom) async {
        var wasReconnecting = false
        var started = false
        var failed = Set<String>()
        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: 1_000_000_000)
            let t = now()
            switch r.phase {
            case .ended: return
            case .reconnecting: if !wasReconnecting { wasReconnecting = true; betaCallEvent(kind: "reconnecting", detailJson: nil, nowMs: t) }
            case .connected:
                if wasReconnecting { wasReconnecting = false; betaCallEvent(kind: "reconnected", detailJson: nil, nowMs: t) }
                if !started { started = true; betaCallEvent(kind: "call_join", detailJson: nil, nowMs: t) }
                betaCallPeers(n: UInt32(r.tiles.filter { !$0.isLocal && !$0.isShare }.count))
                for tile in r.tiles where !tile.isLocal && tile.e2ee == .failed && failed.insert(tile.id).inserted {
                    betaCallEvent(kind: "e2ee_decrypt_error", detailJson: nil, nowMs: t)
                }
            case .connecting: break
            }
        }
    }
}
