import XCTest

/// call-device-id: how this device's side of a call ends — a leave request only for a deliberate hang-up of a call we are in
/// (Calls/CallEndPlan.swift, Foundation only; Android twin CallEndPlanTest.kt).
final class CallEndPlanTests: XCTestCase {
    func testOnlyADeliberateLeaveOfACallWeAreInSendsALeave() {
        for c in CallEndPlan.Cause.allCases {
            for inCall in [true, false] {
                let p = CallEndPlan.plan(c, inCall: inCall)
                XCTAssertEqual(p.sendLeave, inCall && c == .userLeave, "\(c) inCall=\(inCall)")
                XCTAssertEqual(p.teardown, inCall, "\(c) inCall=\(inCall)")
            }
        }
    }

    func testDuplicateIdentityClosesLocallyQuietlyWithTheDesktopWordingAndNoRejoin() {
        let p = CallEndPlan.plan(CallEndPlan.cause(ofLiveKitReason: "DUPLICATE_IDENTITY"), inCall: true)
        XCTAssertTrue(p.teardown); XCTAssertFalse(p.sendLeave); XCTAssertFalse(p.offerRejoin)
        XCTAssertEqual(p.notice, "Answered on another device: This call was answered on one of your other devices.")
        let t = CallEndPlan.plan(.takenOverElsewhere, inCall: true)
        XCTAssertTrue(t.teardown && !t.sendLeave && !t.offerRejoin && t.notice != nil)
    }

    func testALostConnectionKeepsTheRejoinBannerAndNeverLeaves() {
        let p = CallEndPlan.plan(CallEndPlan.cause(ofLiveKitReason: "SIGNAL_CLOSE"), inCall: true)
        XCTAssertTrue(p.teardown && p.offerRejoin); XCTAssertFalse(p.sendLeave); XCTAssertNil(p.notice)
    }

    func testOnlyDuplicateIdentityIsATakeover() {
        XCTAssertEqual(CallEndPlan.cause(ofLiveKitReason: "duplicate_identity"), .duplicateIdentity)
        for r in ["SIGNAL_CLOSE", "SERVER_SHUTDOWN", "ROOM_DELETED", "PARTICIPANT_REMOVED", "CLIENT_INITIATED", "UNKNOWN_REASON", ""] as [String?] + [nil] {
            XCTAssertEqual(CallEndPlan.cause(ofLiveKitReason: r), .connectionLost, "\(String(describing: r))")
        }
    }

    /// The CallKit End screen: ending a call this device IS in leaves exactly once; ending one it is not in never leaves.
    func testCallKitEndLeavesOnlyForACallTheAppIsIn() {
        let mine = CallEndPlan.callKitEnd(appIsInThatCall: true)
        XCTAssertTrue(mine.teardown && mine.sendLeave && mine.notice == nil)
        let theirs = CallEndPlan.callKitEnd(appIsInThatCall: false)
        XCTAssertTrue(theirs.teardown && !theirs.sendLeave && !theirs.offerRejoin)
    }

    // MARK: the system refusing to host our outgoing call (a phone / the simulator with no in-call UI ends it ~0.1 s after it started)

    /// The reported bug: an unrequested End 0.05-0.2 s after CallKit accepted OUR outgoing call, before it connected, is not a hang-up.
    func testAnEndRightAfterOurOutgoingCallStartedIsTheSystemRefusingNotAHangUp() {
        for t in [0.0, 0.058, 0.17, 1.0, 2.99] as [TimeInterval] {
            XCTAssertTrue(CallEndPlan.isSystemRefusal(outgoing: true, connected: false, sinceStart: t), "\(t)")
        }
    }

    /// Controls: every other End stays a deliberate hang-up (it still leaves exactly once through `callKitEnd`).
    func testEveryOtherEndStaysAHangUp() {
        XCTAssertFalse(CallEndPlan.isSystemRefusal(outgoing: true, connected: false, sinceStart: CallEndPlan.systemRefusalWindow), "on the window edge")
        XCTAssertFalse(CallEndPlan.isSystemRefusal(outgoing: true, connected: false, sinceStart: 12), "well after the start: a person")
        XCTAssertFalse(CallEndPlan.isSystemRefusal(outgoing: true, connected: true, sinceStart: 0.1), "the call had connected")
        XCTAssertFalse(CallEndPlan.isSystemRefusal(outgoing: false, connected: false, sinceStart: 0.1), "an incoming call's End is a decline / hang-up")
        XCTAssertFalse(CallEndPlan.isSystemRefusal(outgoing: true, connected: false, sinceStart: nil), "the start action was never performed")
        XCTAssertFalse(CallEndPlan.isSystemRefusal(outgoing: true, connected: false, sinceStart: -0.5), "clock went backwards: never guess")
        XCTAssertTrue(CallEndPlan.callKitEnd(appIsInThatCall: true).sendLeave)
    }
}
