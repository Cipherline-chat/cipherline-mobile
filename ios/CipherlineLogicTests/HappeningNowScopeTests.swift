import XCTest

/// Owner 2026-11-26: the channel list's "Happening now" shows only the OPEN server's calls (Android twin HappeningNowScopeTest.kt).
final class HappeningNowScopeTests: XCTestCase {
    func testACallInAnotherServerDoesNotLeakIn() {
        XCTAssertEqual(HappeningNowScope.indices(serverIds: ["B", "A"], open: "A", summarised: false), [1])
    }
    func testOnlyOtherServersMeansNothing() {
        XCTAssertEqual(HappeningNowScope.indices(serverIds: ["B", "C"], open: "A", summarised: false), [])
    }
    func testMyOwnCallElsewhereIsNotListedHere() {
        XCTAssertEqual(HappeningNowScope.indices(serverIds: ["B"], open: "A", summarised: false), [])
    }
    func testSummarisedListsNone() {
        XCTAssertEqual(HappeningNowScope.indices(serverIds: ["A", "A", "A", "B"], open: "A", summarised: true), [])
    }
    func testOrderIsKept() {
        XCTAssertEqual(HappeningNowScope.indices(serverIds: ["A", "B", "A"], open: "A", summarised: false), [0, 2])
    }
}
