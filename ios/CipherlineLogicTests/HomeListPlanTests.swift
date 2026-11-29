import XCTest

final class HomeListPlanTests: XCTestCase {
    typealias P = HomeListPlan<String>

    func testColdStartIsBlankThenSkeletonNeverEmpty() {
        var p = P()
        XCTAssertEqual(p.display, .blank)
        p.graceDone()
        XCTAssertEqual(p.display, .skeleton)
        XCTAssertNotEqual(p.display, .empty)
    }

    func testEmptyOnlyAfterACompletedZeroChatRead() {
        var p = P()
        XCTAssertTrue(p.request()); let t = p.begin()
        XCTAssertNotEqual(p.display, .empty)           // reading: never "no chats"
        _ = p.finish(token: t, result: [], account: "a")
        XCTAssertEqual(p.display, .empty)
    }

    func testRowsAfterRead() {
        var p = P(); let t = p.begin()
        let o = p.finish(token: t, result: ["x"], account: "a")
        XCTAssertTrue(o.shown); XCTAssertEqual(p.display, .rows)
    }

    func testRememberedListShowsAtOnceAndNeverSkeleton() {
        var p = P(items: ["x", "y"], owner: "a")
        XCTAssertEqual(p.display, .rows)
        p.graceDone(); XCTAssertEqual(p.display, .rows)
    }

    func testRememberedEmptyListIsEmptyState() {
        XCTAssertEqual(P(items: [], owner: "a").display, .empty)
    }

    func testBurstCoalescesIntoOneFollowUp() {
        var p = P()
        XCTAssertTrue(p.request()); let t1 = p.begin()
        for _ in 0..<50 { XCTAssertFalse(p.request()) }  // a flood while reading: no new reads
        let o = p.finish(token: t1, result: ["a"], account: "a")
        XCTAssertTrue(o.readAgain)
        let t2 = p.begin()
        let o2 = p.finish(token: t2, result: ["a", "b"], account: "a")
        XCTAssertFalse(o2.readAgain)                       // exactly one follow-up
        XCTAssertEqual(p.items ?? [], ["a", "b"])
    }

    func testNoFollowUpWhenNothingArrivedDuringRead() {
        var p = P(); let t = p.begin()
        XCTAssertFalse(p.finish(token: t, result: [], account: "a").readAgain)
        XCTAssertTrue(p.request())                         // idle again: next request starts a read
    }

    func testStaleResultCannotOverwriteNewer() {
        var p = P(items: ["old"], owner: "a")
        let t1 = p.begin(); let t2 = p.begin()             // two overlapping reads (defensive: should not happen)
        XCTAssertTrue(p.finish(token: t2, result: ["new"], account: "a").shown)
        let late = p.finish(token: t1, result: ["older"], account: "a")
        XCTAssertFalse(late.shown)
        XCTAssertEqual(p.items ?? [], ["new"])
    }

    func testResultForAnotherAccountIsDropped() {
        var p = P(items: ["mine"], owner: "a"); let t = p.begin()
        XCTAssertFalse(p.finish(token: t, result: ["theirs"], account: "b").shown)
        XCTAssertEqual(p.items ?? [], ["mine"])
    }

    func testResetForgetsListAndRejectsInFlight() {
        var p = P(items: ["x"], owner: "a"); let t = p.begin()
        p.reset()
        XCTAssertEqual(p.display, .blank)
        XCTAssertFalse(p.finish(token: t, result: ["x"], account: "a").shown)
        XCTAssertEqual(p.display, .blank)
        XCTAssertTrue(p.request())                         // can read again after reset
    }
}

/// perf-a F4 #10: the first-run chain asks `GET /auth/me` only when it must.
final class SetupGatePlanTests: XCTestCase {
    func testNoMarkerAndNothingProvenAsksTheServer() {
        XCTAssertTrue(SetupGatePlan.needsServerCheck(markerPresent: false, verified: false))
    }
    func testVerifiedAccountNeverAsks() {
        XCTAssertFalse(SetupGatePlan.needsServerCheck(markerPresent: false, verified: true))
    }
    func testMarkerMeansTheFlowRunsNotTheServerCheck() {
        XCTAssertFalse(SetupGatePlan.needsServerCheck(markerPresent: true, verified: false))
    }
    func testOnlyACompletedAnswerProvesDone() {
        XCTAssertTrue(SetupGatePlan.provesDone(markerPresent: false, answered: true, usernamePending: false))
        XCTAssertTrue(SetupGatePlan.provesDone(markerPresent: false, answered: true, usernamePending: nil))
        XCTAssertFalse(SetupGatePlan.provesDone(markerPresent: false, answered: false, usernamePending: nil), "offline proves nothing")
        XCTAssertFalse(SetupGatePlan.provesDone(markerPresent: false, answered: true, usernamePending: true), "username still pending")
        XCTAssertFalse(SetupGatePlan.provesDone(markerPresent: true, answered: true, usernamePending: false), "marker present = flow not finished")
    }
    func testKeyIsPerAccount() {
        XCTAssertNotEqual(SetupGatePlan.verifiedKey("a"), SetupGatePlan.verifiedKey("b"))
    }
}
