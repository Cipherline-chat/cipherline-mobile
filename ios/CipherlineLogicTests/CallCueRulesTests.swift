import XCTest

/// Desktop CallPane's join / leave cue rules (Calls/CallCueRules.swift; Android twin CallCueRulesTest.kt).
final class CallCueRulesTests: XCTestCase {
    func testSomeoneJoiningAfterTheSettleWindowPlaysJoin() {
        XCTAssertEqual(CallCueRules.rosterCue(previous: 1, now: 2, sinceConnect: 5), .join)
    }
    func testThePeopleAlreadyThereAreSilentDuringTheSettleWindow() {
        XCTAssertNil(CallCueRules.rosterCue(previous: 1, now: 2, sinceConnect: 0.5))
        XCTAssertNil(CallCueRules.rosterCue(previous: 1, now: 2, sinceConnect: 2))
    }
    func testOurOwnTileAppearingIsNotAJoin() {
        XCTAssertNil(CallCueRules.rosterCue(previous: 0, now: 1, sinceConnect: 5))
    }
    func testAnyoneLeavingPlaysLeaveEvenInsideTheSettleWindow() {
        XCTAssertEqual(CallCueRules.rosterCue(previous: 3, now: 2, sinceConnect: 5), .leave)
        XCTAssertEqual(CallCueRules.rosterCue(previous: 2, now: 1, sinceConnect: 0.1), .leave)
    }
    func testNoChangeIsSilent() {
        XCTAssertNil(CallCueRules.rosterCue(previous: 2, now: 2, sinceConnect: 9))
    }
}
