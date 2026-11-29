import Foundation

// iOS VoIP push (PushKit + CallKit): the pure part. Foundation only, so the decision table runs in unit tests
// (CipherlineLogicTests compiles this file on its own). Contract: docs/handoff/ios-voip.md / voip-push.md.
//
// THE RULE APPLE PUNISHES: every VoIP push must end in a CallKit `reportNewIncomingCall` before the PushKit completion
// is called — whatever the payload, whatever our state. `VoipPushHandler.handle` guarantees exactly that on every path;
// `VoipDecider` only chooses WHAT to report.

/// Wire reasons of a `call_end` push, mapped to what CallKit calls them.
enum VoipEndReason: String, Equatable {
    case cancelled, declined, timeout, answeredElsewhere = "answered_elsewhere", ended

    init(wire: String?) { self = wire.flatMap(Self.init(rawValue:)) ?? .ended }

    /// `CXCallEndedReason` without importing CallKit here: the bridge maps these.
    var callKit: VoipEndedAs {
        switch self {
        case .cancelled, .ended: return .remoteEnded
        case .declined: return .declinedElsewhere
        case .timeout: return .unanswered
        case .answeredElsewhere: return .answeredElsewhere
        }
    }
}

enum VoipEndedAs: Equatable { case remoteEnded, declinedElsewhere, unanswered, answeredElsewhere, failed }

struct VoipPayload: Equatable {
    enum Kind: Equatable { case ring, end(VoipEndReason), unusable }
    var kind: Kind
    var callId: UUID?
    var conversationId: String?
    var callerUserId: String?
    var isGroup = false
    var hasVideo = false
    var expiresAt: Date?
    /// Revision 2 (additive): seconds from RECEIPT the ring lasts, and the server's send time (epoch seconds).
    var ringTtl: TimeInterval?
    var sentAt: Date?

    /// The newest wire version this build understands.
    static let knownVersion = 1

    /// Never throws, never trusts: anything it cannot read is `.unusable` (which is reported-then-ended, never ignored).
    static func parse(_ d: [AnyHashable: Any]) -> VoipPayload {
        let id = (d["call_id"] as? String).flatMap { UUID(uuidString: $0) }
        let v = (d["v"] as? Int) ?? (d["v"] as? NSNumber)?.intValue
        var p = VoipPayload(kind: .unusable, callId: id)
        // A newer version than we know cannot be trusted past its call id: report it, then end it.
        guard let v, v <= knownVersion, id != nil else { return p }
        switch d["t"] as? String {
        case "call":
            p.kind = .ring
            p.conversationId = d["conversation_id"] as? String
            p.callerUserId = d["caller_user_id"] as? String
            p.isGroup = (d["kind"] as? String) == "group"
            p.hasVideo = (d["has_video"] as? Bool) ?? false
            if let e = (d["ring_expires_at"] as? NSNumber)?.doubleValue ?? (d["ring_expires_at"] as? Double) { p.expiresAt = Date(timeIntervalSince1970: e) }
            if let t = (d["ring_ttl_s"] as? NSNumber)?.doubleValue { p.ringTtl = t }
            if let s = (d["sent_at"] as? NSNumber)?.doubleValue { p.sentAt = Date(timeIntervalSince1970: s) }
            if p.expiresAt == nil && p.ringTtl == nil { p.kind = .unusable } // no window at all = cannot enforce it
        case "call_end": p.kind = .end(VoipEndReason(wire: d["reason"] as? String))
        default: break
        }
        return p
    }
}

struct VoipRing: Equatable {
    var uuid: UUID
    var conversationId: String?
    var callerUserId: String?
    var isGroup: Bool
    var hasVideo: Bool
    var expiresAt: Date
    /// How long the ring has left, measured at receipt (run it on a monotonic timer — never against the wall clock).
    var remaining: TimeInterval
}

/// What to do with one push. `uuid` is always the CallKit UUID (= call id).
enum VoipDecision: Equatable {
    /// Report a real incoming call. `duplicate`: this call is already shown — the report is expected to answer
    /// `callUUIDAlreadyExists`, which is fine and leaves the live call alone.
    case showRing(VoipRing, duplicate: Bool)
    /// Report an incoming call and end it at once (expired, unknown version, malformed, signed out, already ended…).
    case reportThenEnd(UUID, VoipEndedAs, why: String)
    /// A live CallKit call exists for this end push: just end it.
    case endLive(UUID, VoipEndedAs)
}

/// Which calls CallKit shows right now / ended recently (a ring that arrives after its end must be dismissed, not shown).
final class VoipDecider {
    private(set) var live = Set<UUID>()
    private var ended: [(UUID, Date)] = []
    var now: () -> Date = Date.init
    var isSignedIn: () -> Bool = { true }
    /// Remember ended ids for this long / at most this many (contract: "a few hundred, a few minutes").
    static let memory: TimeInterval = 10 * 60
    static let capacity = 400

    func decide(_ p: VoipPayload) -> VoipDecision {
        let t = now()
        ended.removeAll { t.timeIntervalSince($0.1) > Self.memory }
        switch p.kind {
        case .unusable:
            return .reportThenEnd(p.callId ?? UUID(), .unanswered, why: "unusable payload")
        case let .end(reason):
            let id = p.callId!
            if live.contains(id) { markEnded(id); return .endLive(id, reason.callKit) }
            markEnded(id)
            return .reportThenEnd(id, reason.callKit, why: "end without a live call")
        case .ring:
            let id = p.callId!
            // Deadline: `ring_ttl_s` seconds from RECEIPT (monotonic by construction: it is a duration), so a wrong phone clock
            // cannot shorten or lengthen it. The absolute `ring_expires_at` is only an extra bound when the phone's clock
            // agrees with the server's (`sent_at` within 5 s); revision-1 payloads (no ttl) use it alone.
            var remaining: TimeInterval
            if let ttl = p.ringTtl {
                remaining = ttl
                if let exp = p.expiresAt, let sent = p.sentAt, abs(t.timeIntervalSince(sent)) <= Self.clockAgreement { remaining = min(remaining, exp.timeIntervalSince(t)) }
            } else {
                remaining = p.expiresAt!.timeIntervalSince(t)
            }
            let exp = t.addingTimeInterval(remaining)
            if !isSignedIn() { return .reportThenEnd(id, .unanswered, why: "signed out") }
            if live.contains(id) { return .showRing(ring(p, id, exp, max(remaining, 0)), duplicate: true) }
            if ended.contains(where: { $0.0 == id }) { return .reportThenEnd(id, .unanswered, why: "ring after its end") }
            if remaining <= 0 { markEnded(id); return .reportThenEnd(id, .unanswered, why: "expired") }
            live.insert(id)
            return .showRing(ring(p, id, exp, remaining), duplicate: false)
        }
    }

    static let clockAgreement: TimeInterval = 5

    private func ring(_ p: VoipPayload, _ id: UUID, _ exp: Date, _ remaining: TimeInterval) -> VoipRing {
        VoipRing(uuid: id, conversationId: p.conversationId, callerUserId: p.callerUserId, isGroup: p.isGroup, hasVideo: p.hasVideo, expiresAt: exp, remaining: remaining)
    }

    /// The call is over by any route (end push, ring timeout, answered/declined/hung up here).
    func markEnded(_ id: UUID) {
        live.remove(id)
        ended.removeAll { $0.0 == id }
        ended.append((id, now()))
        if ended.count > Self.capacity { ended.removeFirst(ended.count - Self.capacity) }
    }
    func markLive(_ id: UUID) { live.insert(id) }
}

// MARK: - the handler (CallKit / PushKit behind protocols)

enum VoipReportResult: Equatable { case ok, alreadyExists, failed }

struct VoipCallInfo: Equatable {
    var name: String
    var hasVideo: Bool
}

protocol VoipCallReporter: AnyObject {
    func reportNewIncoming(_ uuid: UUID, info: VoipCallInfo, completion: @escaping (VoipReportResult) -> Void)
    func reportEnded(_ uuid: UUID, as reason: VoipEndedAs)
    func updateCaller(_ uuid: UUID, name: String)
    /// A real ring is now live: arm its ring-expiry timer.
    func armExpiry(_ ring: VoipRing)
}

/// What the app does after the report (never in front of it).
protocol VoipFollowUp: AnyObject {
    func ringReported(_ ring: VoipRing)
    func endPushed(callId: UUID, live: Bool, reason: VoipEndReason?)
}

final class VoipPushHandler {
    let decider: VoipDecider
    unowned let reporter: VoipCallReporter
    weak var followUp: VoipFollowUp?
    /// Synchronous name lookup (a small cache, never the database, never the network). nil = unknown.
    var callerName: (VoipRing) -> String? = { _ in nil }
    static let fallbackName = "Cipherline"

    init(decider: VoipDecider, reporter: VoipCallReporter) { self.decider = decider; self.reporter = reporter }

    /// Exactly one CallKit report (two only for the fresh-UUID retry) and then `completion()` exactly once.
    func handle(_ dict: [AnyHashable: Any], completion: @escaping () -> Void) {
        let payload = VoipPayload.parse(dict)
        var finished = false
        func done() { if !finished { finished = true; completion() } }
        let decision = decider.decide(payload)
        #if DEBUG
        NSLog("voip decision: \(decision)")
        #endif
        switch decision {
        case let .showRing(ring, duplicate):
            let name = callerName(ring) ?? Self.fallbackName
            reporter.reportNewIncoming(ring.uuid, info: VoipCallInfo(name: name, hasVideo: ring.hasVideo)) { [self] result in
                switch result {
                case .ok:
                    reporter.armExpiry(ring)
                    followUp?.ringReported(ring)
                case .alreadyExists:
                    if !duplicate { decider.markLive(ring.uuid) }
                case .failed:
                    // CallKit refused (e.g. Focus / blocked / system limit): the call cannot ring. Keep the books straight.
                    decider.markEnded(ring.uuid)
                }
                done()
            }
        case let .reportThenEnd(uuid, reason, _):
            reportThenEnd(uuid, reason, done)
        case let .endLive(uuid, reason):
            reporter.reportEnded(uuid, as: reason)
            // Ending a live call is the report this push needs: complete FIRST, then let the app catch up.
            done()
            followUp?.endPushed(callId: uuid, live: true, reason: payload.endReason)
        }
    }

    private func reportThenEnd(_ uuid: UUID, _ reason: VoipEndedAs, _ done: @escaping () -> Void) {
        reporter.reportNewIncoming(uuid, info: VoipCallInfo(name: Self.fallbackName, hasVideo: false)) { [self] result in
            switch result {
            case .ok:
                reporter.reportEnded(uuid, as: reason); done()
            case .alreadyExists:
                // A call with this id is on screen already: leave it alone (the report counted).
                done()
            case .failed:
                // Anything else: a fresh UUID satisfies Apple's "report" rule, and is ended at once.
                let fresh = UUID()
                reporter.reportNewIncoming(fresh, info: VoipCallInfo(name: Self.fallbackName, hasVideo: false)) { [self] r2 in
                    if r2 == .ok { reporter.reportEnded(fresh, as: reason) }
                    done()
                }
            }
        }
    }
}

extension VoipPayload {
    var endReason: VoipEndReason? { if case let .end(r) = kind { return r }; return nil }
}
