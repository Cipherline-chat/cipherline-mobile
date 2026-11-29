import XCTest

/// sheets-avatars: the content-hugging sheet's detent from a measured content height.
final class HugSheetMathTests: XCTestCase {
    func testNotMeasuredYetIsZero() {
        XCTAssertEqual(ClHugSheetMath.detent(0), 0)
        XCTAssertEqual(ClHugSheetMath.detent(-12), 0)
        XCTAssertEqual(ClHugSheetMath.detent(.nan), 0)
        XCTAssertEqual(ClHugSheetMath.detent(.infinity), 0)
    }
    func testWholePointsRoundUp() {
        XCTAssertEqual(ClHugSheetMath.detent(214.0), 214)
        XCTAssertEqual(ClHugSheetMath.detent(214.01), 215)
        XCTAssertEqual(ClHugSheetMath.detent(0.3), 1)
    }
    func testNoExtraAddedForHomeIndicator() {
        // `.height` is measured from the bottom safe area: the system adds the home indicator, so we must not.
        XCTAssertEqual(ClHugSheetMath.detent(300), 300)
    }
}

final class HugSheetKeyboardTests: XCTestCase {
    func testKeyboardDownKeepsMeasuredHeight() {
        XCTAssertEqual(ClHugSheetMath.detent(240, keyboardUp: false, bottomInset: 34), 240)
    }
    func testKeyboardUpDropsHomeIndicatorInset() {
        XCTAssertEqual(ClHugSheetMath.detent(240, keyboardUp: true, bottomInset: 34), 206)
        XCTAssertEqual(ClHugSheetMath.detent(240, keyboardUp: true, bottomInset: 21), 219)   // landscape inset
    }
    func testNoInsetDevice() {
        // Home-button iPhones (SE): no bottom inset, nothing to take off.
        XCTAssertEqual(ClHugSheetMath.detent(240, keyboardUp: true, bottomInset: 0), 240)
    }
    func testNotMeasuredStaysZeroAndNeverNegative() {
        XCTAssertEqual(ClHugSheetMath.detent(0, keyboardUp: true, bottomInset: 34), 0)
        XCTAssertEqual(ClHugSheetMath.detent(20, keyboardUp: true, bottomInset: 34), 1)
    }
}

/// ios-verify-fixes (a): with the keyboard up the sheet is capped to the room above the keyboard, below the status bar.
final class HugSheetRoomTests: XCTestCase {
    // iPhone 13 mini portrait: 812 tall, 50 pt top inset, 34 pt home indicator, ~336 pt keyboard with its suggestion bar.
    func testShortFormKeepsItsHeight() {
        XCTAssertEqual(ClHugSheetMath.keyboardDetent(240, bottomInset: 34, windowHeight: 812, keyboardHeight: 336, topInset: 50), 206)
        // Home-button iPhone (no bottom inset): the full room.
        XCTAssertEqual(ClHugSheetMath.keyboardDetent(520, bottomInset: 0, windowHeight: 667, keyboardHeight: 260, topInset: 20), 375)
    }
    func testTallFormIsCappedBelowTheStatusBar() {
        // Set your status: ~520 pt of content; room = 812 - 336 - 50 - 12 - 34 (the inset iOS adds back) = 380.
        XCTAssertEqual(ClHugSheetMath.keyboardDetent(520, bottomInset: 34, windowHeight: 812, keyboardHeight: 336, topInset: 50), 380)
    }
    func testNoKeyboardIsTheMeasuredHeight() {
        XCTAssertEqual(ClHugSheetMath.keyboardDetent(520, bottomInset: 34, windowHeight: 812, keyboardHeight: 0, topInset: 50), 520)
    }
    func testUnknownGeometryOrNoRoomFallsBack() {
        XCTAssertEqual(ClHugSheetMath.keyboardDetent(300, bottomInset: 34, windowHeight: 0, keyboardHeight: 336, topInset: 50), 266)
        XCTAssertEqual(ClHugSheetMath.keyboardDetent(300, bottomInset: 0, windowHeight: 300, keyboardHeight: 336, topInset: 0), 300)
        XCTAssertEqual(ClHugSheetMath.keyboardDetent(0, bottomInset: 34, windowHeight: 812, keyboardHeight: 336, topInset: 50), 0)
    }
}
