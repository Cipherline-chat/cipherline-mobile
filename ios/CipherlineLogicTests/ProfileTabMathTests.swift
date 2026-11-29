import XCTest

/// ios-profile item 3: the profile tab pager's position, underline and height arithmetic (ProfileTabMath).
final class ProfileTabMathTests: XCTestCase {
    let w: CGFloat = 375

    func testNearestTab() {
        XCTAssertEqual(ProfileTabMath.nearest(1.49, count: 4), 1)
        XCTAssertEqual(ProfileTabMath.nearest(1.5, count: 4), 2)
        XCTAssertEqual(ProfileTabMath.nearest(-0.3, count: 4), 0)
        XCTAssertEqual(ProfileTabMath.nearest(9, count: 4), 3)
    }

    func testIndicatorSlidesAndBlendsWidth() {
        let spans: [(x: CGFloat, w: CGFloat)] = [(10, 80), (110, 120), (250, 100)]
        let a = ProfileTabMath.indicator(spans: spans, position: 0)!
        XCTAssertEqual(a.x, 10); XCTAssertEqual(a.w, 80)
        let m = ProfileTabMath.indicator(spans: spans, position: 0.5)!
        XCTAssertEqual(m.x, 60); XCTAssertEqual(m.w, 100)
        let e = ProfileTabMath.indicator(spans: spans, position: 2)!
        XCTAssertEqual(e.x, 250); XCTAssertEqual(e.w, 100)
        XCTAssertEqual(ProfileTabMath.indicator(spans: spans, position: 7)!.x, 250)
        XCTAssertNil(ProfileTabMath.indicator(spans: [], position: 0))
    }

    // profile-swipe: the window pan's arbitration between the tab pager and swipe-back.
    func testRightwardOnTheFirstTabIsSwipeBack() {
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: true, startX: 180, position: 0), .back)
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: true, startX: 180, position: -0.05), .back) // resting in its rubber band
    }

    func testRightwardOnALaterTabPagesUnlessFromTheEdge() {
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: true, startX: 180, position: 2), .tabs)
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: true, startX: ProfileTabMath.backEdge + 1, position: 1), .tabs)
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: true, startX: ProfileTabMath.backEdge, position: 1), .back)
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: true, startX: 3, position: 3), .back)
    }

    func testAGlideAwayFromTheFirstTabIsCaughtNotClosed() {
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: true, startX: 200, position: 0.3), .tabs)
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: true, startX: 200, position: 0.0005), .back)
    }

    func testLeftwardAlwaysPagesTheTabs() {
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: false, startX: 5, position: 0), .tabs)
        XCTAssertEqual(ProfileTabMath.swipeOwner(rightward: false, startX: 300, position: 4), .tabs) // last tab: rubber band
    }

    func testReleaseSettlesOnAWholePage() {
        // Slow drag past halfway commits; short of halfway springs back.
        XCTAssertEqual(ProfileTabMath.release(start: 0, dx: -0.6 * w, velocity: 0, width: w, count: 4), 1)
        XCTAssertEqual(ProfileTabMath.release(start: 1, dx: -0.3 * w, velocity: 0, width: w, count: 4), 1)
        XCTAssertEqual(ProfileTabMath.release(start: 2, dx: 0.6 * w, velocity: 0, width: w, count: 4), 1)
        // A flick commits a short drag; a flick back against the drag cancels it.
        XCTAssertEqual(ProfileTabMath.release(start: 1, dx: -40, velocity: -900, width: w, count: 4), 2)
        XCTAssertEqual(ProfileTabMath.release(start: 1, dx: -0.7 * w, velocity: 900, width: w, count: 4), 1)
        // Stop mid-drag and let go: the nearer page.
        XCTAssertEqual(ProfileTabMath.release(start: 1, dx: -0.49 * w, velocity: 0, width: w, count: 4), 1)
    }

    func testReleasePastTheEndsStaysOnTheEndPage() {
        XCTAssertEqual(ProfileTabMath.release(start: 3, dx: -0.9 * w, velocity: -1500, width: w, count: 4), 3)
        XCTAssertEqual(ProfileTabMath.release(start: 0, dx: 0.9 * w, velocity: 1500, width: w, count: 4), 0)
        XCTAssertEqual(ProfileTabMath.release(start: 0, dx: -w, velocity: 0, width: w, count: 1), 0)
    }

    func testReleaseFromACaughtGlideKeepsItsTarget() {
        // Caught at 0.6 on its way to page 1, then barely moved: lands on 1, not back on 0.
        XCTAssertEqual(ProfileTabMath.release(start: 0.6, dx: 10, velocity: 0, width: w, count: 4), 1)
    }

    func testReleaseIsSafeWithoutAWidth() {
        XCTAssertEqual(ProfileTabMath.release(start: 1, dx: -200, velocity: 0, width: 0, count: 3), 1)
    }
}
