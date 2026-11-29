import XCTest

/// ghost-call-confirm: "Leave Current Call?" only for a call that is really live (Calls/CallLiveness.swift; Android twin CallLivenessTest.kt).
final class CallLivenessTests: XCTestCase {
    func testASecuringStateWithoutARunningAttemptIsNotBacked() {
        XCTAssertFalse(CallLiveness.backed(securing: true, attemptRunning: false, roomEnded: false))
        XCTAssertTrue(CallLiveness.backed(securing: true, attemptRunning: true, roomEnded: false))
    }

    func testAnInCallStateWhoseRoomHasEndedIsNotBacked() {
        XCTAssertFalse(CallLiveness.backed(securing: false, attemptRunning: true, roomEnded: true))
        XCTAssertTrue(CallLiveness.backed(securing: false, attemptRunning: false, roomEnded: false))
    }

    /// The old resume check read "no active call" (nil) as "unknown" and never tore the stuck state down.
    func testDmNoActiveCallMeansOver() {
        XCTAssertFalse(CallLiveness.dmAlive(activeCallId: nil, myCallId: "c1"))
        XCTAssertFalse(CallLiveness.dmAlive(activeCallId: "c2", myCallId: "c1"))
        XCTAssertTrue(CallLiveness.dmAlive(activeCallId: "C1", myCallId: "c1"))
    }

    func testHuddleOnlyAFreshListWithoutTheCallSaysOver() {
        XCTAssertNil(CallLiveness.huddleAlive(refreshed: false, listed: false, connectedAgo: 60))
        XCTAssertNil(CallLiveness.huddleAlive(refreshed: false, listed: true, connectedAgo: 60))
        XCTAssertEqual(CallLiveness.huddleAlive(refreshed: true, listed: true, connectedAgo: 0), true)
        XCTAssertNil(CallLiveness.huddleAlive(refreshed: true, listed: false, connectedAgo: 3))
        XCTAssertEqual(CallLiveness.huddleAlive(refreshed: true, listed: false, connectedAgo: 60), false)
    }

    func testTheGenuineSecondCallStillAsks() {
        XCTAssertTrue(CallLiveness.mustAsk(backed: true, serverAlive: true))
        XCTAssertTrue(CallLiveness.mustAsk(backed: true, serverAlive: nil))
        XCTAssertFalse(CallLiveness.mustAsk(backed: true, serverAlive: false))
        XCTAssertFalse(CallLiveness.mustAsk(backed: false, serverAlive: true))
        XCTAssertFalse(CallLiveness.mustAsk(backed: false, serverAlive: nil))
    }
}
