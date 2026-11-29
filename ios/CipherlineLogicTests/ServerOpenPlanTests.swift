import XCTest

final class ServerOpenPlanTests: XCTestCase {
    func testSelectedServerIsPrefetchedFirstRestKeepRailOrder() {
        XCTAssertEqual(ServerOpenPlan.order(["a", "b", "c", "d"], selected: "c"), ["c", "a", "b", "d"])
        XCTAssertEqual(ServerOpenPlan.order(["a", "b"], selected: "a"), ["a", "b"])
        XCTAssertEqual(ServerOpenPlan.order(["a", "b"], selected: "zzz"), ["a", "b"])
        XCTAssertEqual(ServerOpenPlan.order(["a", "b"], selected: nil), ["a", "b"])
        XCTAssertEqual(ServerOpenPlan.order([], selected: "a"), [])
    }

    func testFreshnessWindowIsHalfOpenAndRejectsTheFuture() {
        XCTAssertTrue(ServerOpenPlan.isFresh(at: 100, now: 100))
        XCTAssertTrue(ServerOpenPlan.isFresh(at: 100, now: 102.9))
        XCTAssertFalse(ServerOpenPlan.isFresh(at: 100, now: 103))
        XCTAssertFalse(ServerOpenPlan.isFresh(at: 100, now: 99), "a clock that went back is not fresh")
    }

    func testCollapsedSettingRoundTripsAndMapsTheCallsBlock() {
        XCTAssertEqual(ServerOpenPlan.parseCollapsed(nil), [])
        XCTAssertEqual(ServerOpenPlan.parseCollapsed(""), [])
        let s = ServerOpenPlan.parseCollapsed("c1,@calls,c2")
        XCTAssertEqual(s, ["c1", ServerOpenPlan.callsKey, "c2"])
        XCTAssertEqual(ServerOpenPlan.encodeCollapsed(s), "@calls,c1,c2")
        XCTAssertNil(ServerOpenPlan.encodeCollapsed([]))
        XCTAssertEqual(ServerOpenPlan.parseCollapsed(ServerOpenPlan.encodeCollapsed(s)), s)
    }
}
