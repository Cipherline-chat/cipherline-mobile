import XCTest

/// The call-length reading behind the iOS rate-the-app ask. The rule itself (day 2 vs 3, 4 vs 5 open days, 19th vs 20th message,
/// 1:59 vs 2:00, 120-day cooldown, 3-request cap) is tested in the Rust core: `cl_sync::review_prompt`.
final class ReviewPromptPlanTests: XCTestCase {
    private let t0 = Date(timeIntervalSince1970: 1_800_000_000)

    func testCallSecondsAroundTheTwoMinuteBoundary() {
        XCTAssertEqual(ReviewPromptPlan.callSeconds(connectedAt: t0, now: t0.addingTimeInterval(119.9)), 119)
        XCTAssertEqual(ReviewPromptPlan.callSeconds(connectedAt: t0, now: t0.addingTimeInterval(120)), 120)
    }

    func testACallThatNeverConnectedHasNoLength() {
        XCTAssertNil(ReviewPromptPlan.callSeconds(connectedAt: nil, now: t0))
    }

    func testAClockStepBackReadsAsZeroNotAnOverflow() {
        XCTAssertEqual(ReviewPromptPlan.callSeconds(connectedAt: t0, now: t0.addingTimeInterval(-500)), 0)
        XCTAssertEqual(ReviewPromptPlan.callSeconds(connectedAt: t0, now: t0.addingTimeInterval(1e12)), UInt32.max)
    }

    func testTimeZoneOffsetIsInSecondsEastOfUtc() {
        XCTAssertEqual(ReviewPromptPlan.tzOffsetSeconds(TimeZone(secondsFromGMT: 3600)!, at: t0), 3600)
        XCTAssertEqual(ReviewPromptPlan.tzOffsetSeconds(TimeZone(secondsFromGMT: -18000)!, at: t0), -18000)
    }
}
