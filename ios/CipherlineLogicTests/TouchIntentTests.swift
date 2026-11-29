import XCTest

final class TouchIntentTests: XCTestCase {
    func testSidewaysIsTheControls() {
        XCTAssertTrue(ScrubAxis.isHorizontal(velocity: CGPoint(x: 120, y: 30)))
        XCTAssertTrue(ScrubAxis.isHorizontal(velocity: CGPoint(x: -80, y: 79)))
    }
    func testVerticalAndDiagonalTieScroll() {
        XCTAssertFalse(ScrubAxis.isHorizontal(velocity: CGPoint(x: 5, y: -400)))
        XCTAssertFalse(ScrubAxis.isHorizontal(velocity: CGPoint(x: 50, y: 50)))
        XCTAssertFalse(ScrubAxis.isHorizontal(velocity: .zero))
    }
}

/// ios-chrome-2 item 1: what the page swipe cancels when it takes a drag.
final class TouchClaimTests: XCTestCase {
    func testRowTapsAndPressesAreCancelled() {
        XCTAssertTrue(TouchClaim.cancels(isSelf: false, isScrollViewPanOrPinch: false, enabled: true))
    }
    func testThePanItselfIsKept() {
        XCTAssertFalse(TouchClaim.cancels(isSelf: true, isScrollViewPanOrPinch: false, enabled: true))
    }
    func testScrollViewsKeepTheirPanAndPinch() {
        XCTAssertFalse(TouchClaim.cancels(isSelf: false, isScrollViewPanOrPinch: true, enabled: true))
    }
    func testDisabledRecognisersAreLeftAlone() {
        XCTAssertFalse(TouchClaim.cancels(isSelf: false, isScrollViewPanOrPinch: false, enabled: false))
    }
}
