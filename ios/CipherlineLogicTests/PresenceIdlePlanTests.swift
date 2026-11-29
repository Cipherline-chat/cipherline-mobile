import XCTest

final class PresenceIdlePlanTests: XCTestCase {
    func testTimeoutWithNoInputGoesIdle() {
        var p = PresenceIdlePlan(now: 0)
        XCTAssertEqual(p.tick(now: 299, limit: 300, appActive: true, inCall: false, mediaPlaying: false), .none)
        XCTAssertEqual(p.tick(now: 300, limit: 300, appActive: true, inCall: false, mediaPlaying: false), .reportIdle)
        XCTAssertEqual(p.tick(now: 400, limit: 300, appActive: true, inCall: false, mediaPlaying: false), .none) // once
    }
    func testInputInASheetOrTypingResetsAndReturnsFromIdle() {
        var p = PresenceIdlePlan(now: 0)
        XCTAssertEqual(p.input(now: 200), .none)
        XCTAssertEqual(p.tick(now: 400, limit: 300, appActive: true, inCall: false, mediaPlaying: false), .none)
        XCTAssertEqual(p.tick(now: 500, limit: 300, appActive: true, inCall: false, mediaPlaying: false), .reportIdle)
        XCTAssertEqual(p.input(now: 510), .reportActive)
        XCTAssertFalse(p.idle)
    }
    func testInCallNeverIdle() {
        var p = PresenceIdlePlan(now: 0)
        XCTAssertEqual(p.tick(now: 10_000, limit: 300, appActive: true, inCall: true, mediaPlaying: false), .none)
        XCTAssertEqual(p.tick(now: 10_100, limit: 300, appActive: true, inCall: false, mediaPlaying: false), .none) // full timeout restarts after the call
        XCTAssertEqual(p.tick(now: 10_400, limit: 300, appActive: true, inCall: false, mediaPlaying: false), .reportIdle)
    }
    func testCallStartingWhileIdleReportsActive() {
        var p = PresenceIdlePlan(now: 0)
        _ = p.tick(now: 400, limit: 300, appActive: true, inCall: false, mediaPlaying: false)
        XCTAssertEqual(p.tick(now: 410, limit: 300, appActive: true, inCall: true, mediaPlaying: false), .reportActive)
    }
    func testForegroundMediaNeverIdle() {
        var p = PresenceIdlePlan(now: 0)
        XCTAssertEqual(p.tick(now: 5_000, limit: 300, appActive: true, inCall: false, mediaPlaying: true), .none)
    }
    func testBackgroundSendsNothing() {
        var p = PresenceIdlePlan(now: 0)
        XCTAssertEqual(p.tick(now: 5_000, limit: 300, appActive: false, inCall: false, mediaPlaying: false), .none)
        XCTAssertFalse(p.idle)
    }
    func testResumeResetsAndResendOnlyWhenIdle() {
        var p = PresenceIdlePlan(now: 0)
        XCTAssertEqual(p.resend(), .none)
        _ = p.tick(now: 400, limit: 300, appActive: true, inCall: false, mediaPlaying: false)
        XCTAssertEqual(p.resend(), .reportIdle)
        XCTAssertEqual(p.resume(now: 500), .reportActive)
        XCTAssertEqual(p.resend(), .none)
    }
}
