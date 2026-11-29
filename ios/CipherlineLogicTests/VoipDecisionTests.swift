import XCTest

/// The decision table for iOS VoIP pushes (Calls/VoipDecision.swift, Foundation only).
/// The rule under test: EVERY push ends in exactly one CallKit report before the PushKit completion — on every path.
final class VoipDecisionTests: XCTestCase {
    final class FakeReporter: VoipCallReporter {
        enum Ev: Equatable { case incoming(UUID, String, Bool), ended(UUID, VoipEndedAs), updated(UUID, String), armed(UUID) }
        var events: [Ev] = []
        var results: [VoipReportResult] = []      // consumed per reportNewIncoming; default .ok
        var deferCompletions = false
        var pending: [() -> Void] = []
        func reportNewIncoming(_ uuid: UUID, info: VoipCallInfo, completion: @escaping (VoipReportResult) -> Void) {
            events.append(.incoming(uuid, info.name, info.hasVideo))
            let r = results.isEmpty ? VoipReportResult.ok : results.removeFirst()
            if deferCompletions { pending.append { completion(r) } } else { completion(r) }
        }
        func reportEnded(_ uuid: UUID, as reason: VoipEndedAs) { events.append(.ended(uuid, reason)) }
        func updateCaller(_ uuid: UUID, name: String) { events.append(.updated(uuid, name)) }
        func armExpiry(_ ring: VoipRing) { events.append(.armed(ring.uuid)) }
        var incomingCount: Int { events.filter { if case .incoming = $0 { return true }; return false }.count }
    }
    final class FakeFollowUp: VoipFollowUp {
        var rings: [VoipRing] = []; var ends: [(UUID, Bool, VoipEndReason?)] = []
        func ringReported(_ ring: VoipRing) { rings.append(ring) }
        func endPushed(callId: UUID, live: Bool, reason: VoipEndReason?) { ends.append((callId, live, reason)) }
    }

    let id = UUID()
    let t0 = Date(timeIntervalSince1970: 1_800_000_000)
    var reporter = FakeReporter()
    var follow = FakeFollowUp()
    var decider = VoipDecider()
    var handler: VoipPushHandler!
    var completions = 0

    override func setUp() {
        reporter = FakeReporter(); follow = FakeFollowUp(); decider = VoipDecider(); completions = 0
        decider.now = { [unowned self] in self.t0 }
        handler = VoipPushHandler(decider: decider, reporter: reporter)
        handler.followUp = follow
    }

    func ring(_ callId: UUID? = nil, v: Int = 1, expires: TimeInterval = 45, extra: [String: Any] = [:]) -> [AnyHashable: Any] {
        var d: [AnyHashable: Any] = ["v": v, "t": "call", "call_id": (callId ?? id).uuidString.lowercased(), "conversation_id": "c1",
                                     "caller_user_id": "u1", "kind": "dm", "has_video": false, "ring_expires_at": Int(t0.timeIntervalSince1970 + expires)]
        for (k, x) in extra { d[k] = x }
        return d
    }
    func end(_ reason: String, callId: UUID? = nil) -> [AnyHashable: Any] { ["v": 1, "t": "call_end", "call_id": (callId ?? id).uuidString.lowercased(), "reason": reason] }
    func push(_ d: [AnyHashable: Any]) { handler.handle(d) { self.completions += 1 } }

    // MARK: rings
    func testValidRingReportsOnceWithTheCachedNameThenCompletes() {
        handler.callerName = { $0.callerUserId == "u1" ? "Alice" : nil }
        push(ring())
        XCTAssertEqual(reporter.events, [.incoming(id, "Alice", false), .armed(id)])
        XCTAssertEqual(completions, 1)
        XCTAssertEqual(follow.rings.count, 1)
    }
    func testUnknownNameFallsBackToCipherline_databaseLockedOrColdStart() {
        handler.callerName = { _ in nil }
        push(ring())
        XCTAssertEqual(reporter.events.first, .incoming(id, "Cipherline", false))
        XCTAssertEqual(completions, 1)
    }
    func testCompletionOnlyAfterCallKitAnswersTheReport() {
        reporter.deferCompletions = true
        push(ring())
        XCTAssertEqual(completions, 0, "completion must not run before CallKit has taken the report")
        XCTAssertEqual(reporter.incomingCount, 1, "but the report itself is made synchronously, in the push's run loop")
        reporter.pending.forEach { $0() }
        XCTAssertEqual(completions, 1)
    }
    func testExpiredRingIsReportedThenEnded() {
        push(ring(expires: -1))
        XCTAssertEqual(reporter.events, [.incoming(id, "Cipherline", false), .ended(id, .unanswered)])
        XCTAssertEqual(completions, 1)
        XCTAssertTrue(follow.rings.isEmpty)
    }
    func testMalformedPayloadsAreAllReportedThenEnded() {
        let cases: [[AnyHashable: Any]] = [
            [:], ["junk": 1], ["v": 1, "t": "call"], ["v": 1, "t": "call", "call_id": "not-a-uuid"],
            ["v": "x", "t": "call", "call_id": id.uuidString], ["v": 1, "t": "nope", "call_id": id.uuidString],
            ["v": 1, "t": "call", "call_id": id.uuidString.lowercased()],                       // no ring_expires_at
            ["v": 1, "t": "call", "call_id": id.uuidString.lowercased(), "ring_expires_at": "soon"],
        ]
        for c in cases {
            reporter.events = []; completions = 0; decider = VoipDecider(); decider.now = { self.t0 }
            handler = VoipPushHandler(decider: decider, reporter: reporter)
            push(c)
            XCTAssertEqual(reporter.incomingCount, 1, "\(c)")
            XCTAssertEqual(reporter.events.filter { if case .ended = $0 { return true }; return false }.count, 1, "\(c)")
            XCTAssertEqual(completions, 1, "\(c)")
        }
    }
    func testUnknownNewerVersionIsReportedThenEnded() {
        push(ring(v: 2))
        XCTAssertEqual(reporter.events, [.incoming(id, "Cipherline", false), .ended(id, .unanswered)])
        XCTAssertEqual(completions, 1)
    }
    func testUnknownExtraKeysAreIgnored() {
        push(ring(extra: ["future_field": ["a": 1]]))
        XCTAssertEqual(follow.rings.count, 1)
    }
    func testDuplicateLiveRingReportsAgainToleratesAlreadyExistsAndKeepsTheCall() {
        push(ring())
        reporter.results = [.alreadyExists]
        push(ring())
        XCTAssertEqual(reporter.incomingCount, 2)
        XCTAssertFalse(reporter.events.contains(.ended(id, .unanswered)), "the live call must be left alone")
        XCTAssertEqual(completions, 2)
        XCTAssertTrue(decider.live.contains(id))
    }
    func testRingArrivingAfterItsEndIsDismissedNotShown() {
        push(end("cancelled"))      // end first (collapse id replaced the ring at Apple)
        reporter.events = []
        push(ring())
        XCTAssertEqual(reporter.events, [.incoming(id, "Cipherline", false), .ended(id, .unanswered)])
        XCTAssertTrue(follow.rings.isEmpty)
    }
    func testSignedOutIsReportedThenEnded() {
        decider.isSignedIn = { false }
        push(ring())
        XCTAssertEqual(reporter.events, [.incoming(id, "Cipherline", false), .ended(id, .unanswered)])
        XCTAssertEqual(completions, 1)
    }
    func testCallKitRefusingTheReportRetriesWithAFreshUUIDForAnUnusablePush() {
        reporter.results = [.failed, .ok]
        push(["v": 9])
        XCTAssertEqual(reporter.incomingCount, 2)
        guard case let .ended(fresh, _)? = reporter.events.last else { return XCTFail("no end") }
        XCTAssertNotEqual(fresh, id)
        XCTAssertEqual(completions, 1)
    }
    func testRefusedRealRingFreesTheBooksAndStillCompletes() {
        reporter.results = [.failed]
        push(ring())
        XCTAssertEqual(completions, 1)
        XCTAssertFalse(decider.live.contains(id))
    }

    // MARK: ends
    func testEndOfALiveRingEndsItWithoutANewReport() {
        push(ring())
        reporter.events = []
        push(end("answered_elsewhere"))
        XCTAssertEqual(reporter.events, [.ended(id, .answeredElsewhere)])
        XCTAssertEqual(completions, 2)
        XCTAssertEqual(follow.ends.last?.1, true)
    }
    func testEndWithoutALiveCallIsReportedThenEnded() {
        push(end("timeout"))
        XCTAssertEqual(reporter.events, [.incoming(id, "Cipherline", false), .ended(id, .unanswered)])
        XCTAssertEqual(completions, 1)
    }
    func testEveryEndReasonMapsToItsCallKitReason() {
        let table: [(String, VoipEndedAs)] = [("cancelled", .remoteEnded), ("declined", .declinedElsewhere), ("timeout", .unanswered),
                                              ("answered_elsewhere", .answeredElsewhere), ("ended", .remoteEnded), ("something_new", .remoteEnded)]
        for (wire, want) in table {
            let r = VoipEndReason(wire: wire)
            XCTAssertEqual(r.callKit, want, wire)
        }
    }
    func testTwoEndsInARowBothReport() {
        push(end("ended")); push(end("ended"))
        XCTAssertEqual(reporter.incomingCount, 2)
        XCTAssertEqual(completions, 2)
    }
    func testEndedRingMemoryExpiresAndIsBounded() {
        push(end("ended"))
        decider.now = { self.t0.addingTimeInterval(VoipDecider.memory + 1) }
        reporter.events = []
        push(ring(expires: VoipDecider.memory + 40))   // same id, long after: a NEW ring is allowed again
        XCTAssertEqual(follow.rings.count, 1)
        for _ in 0..<(VoipDecider.capacity + 50) { decider.markEnded(UUID()) }
        XCTAssertLessThanOrEqual(decider.live.count, 1)
    }

    // MARK: revision 2: ring_ttl_s from receipt, sent_at, clock skew
    func ringV2(ttl: Double?, sentOffset: Double = 0, expiresOffset: Double = 45) -> [AnyHashable: Any] {
        var d = ring(expires: expiresOffset)
        if let ttl { d["ring_ttl_s"] = ttl }
        d["sent_at"] = Int(t0.timeIntervalSince1970 + sentOffset)
        return d
    }
    func remaining() -> TimeInterval? { follow.rings.last?.remaining }

    func testTtlPresentAndClocksAgreeUsesTheTtl() {
        push(ringV2(ttl: 45))
        XCTAssertEqual(remaining() ?? 0, 45, accuracy: 0.5)
    }
    func testAbsoluteExpiryIsAnExtraBoundOnlyWhenClocksAgree() {
        push(ringV2(ttl: 45, expiresOffset: 30))
        XCTAssertEqual(remaining() ?? 0, 30, accuracy: 0.5)
    }
    func testPhoneClockFastByTwoMinutesStillRingsTheFullTtl() {
        decider.now = { self.t0.addingTimeInterval(120) }          // the phone thinks it is 2 minutes later than the server
        push(ringV2(ttl: 45, expiresOffset: 45))                    // ring_expires_at looks 75 s in the past
        XCTAssertEqual(follow.rings.count, 1, "a fast clock must not dismiss the ring")
        XCTAssertEqual(remaining() ?? 0, 45, accuracy: 0.5)
        XCTAssertFalse(reporter.events.contains(.ended(id, .unanswered)))
    }
    func testPhoneClockSlowByTwoMinutesDoesNotRingLongerThanTheTtl() {
        decider.now = { self.t0.addingTimeInterval(-120) }
        push(ringV2(ttl: 45, expiresOffset: 45))
        XCTAssertEqual(remaining() ?? 0, 45, accuracy: 0.5, "the absolute expiry would say 165 s; the ttl wins")
    }
    func testTtlAbsentFallsBackToRevisionOneBehaviour() {
        push(ring(expires: 45))
        XCTAssertEqual(remaining() ?? 0, 45, accuracy: 0.5)
        reporter.events = []; follow.rings = []; decider = VoipDecider(); decider.now = { self.t0 }
        handler = VoipPushHandler(decider: decider, reporter: reporter); handler.followUp = follow
        push(ring(expires: -1))
        XCTAssertTrue(follow.rings.isEmpty, "expired by the absolute time when there is no ttl")
    }
    func testTtlOfZeroIsExpired() {
        push(ringV2(ttl: 0))
        XCTAssertTrue(follow.rings.isEmpty)
        XCTAssertEqual(reporter.events.last, .ended(id, .unanswered))
    }
    func testTtlWithoutAbsoluteExpiryIsValid() {
        var d = ringV2(ttl: 40); d.removeValue(forKey: "ring_expires_at")
        push(d)
        XCTAssertEqual(remaining() ?? 0, 40, accuracy: 0.5)
    }

    // MARK: parsing
    func testParsesNumbersAsIntDoubleAndNSNumber() {
        for e: Any in [1_800_000_045, 1_800_000_045.0, NSNumber(value: 1_800_000_045)] {
            let p = VoipPayload.parse(ring(extra: ["ring_expires_at": e]))
            XCTAssertEqual(p.expiresAt, Date(timeIntervalSince1970: 1_800_000_045))
        }
    }
    func testEveryPathCompletesExactlyOnce() {
        let all: [[AnyHashable: Any]] = [ring(), ring(expires: -5), ring(v: 3), end("cancelled"), end("declined"), [:], ["v": 1]]
        for p in all { push(p) }
        XCTAssertEqual(completions, all.count)
    }
}
