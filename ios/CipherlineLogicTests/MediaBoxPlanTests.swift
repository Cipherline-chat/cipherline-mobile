import XCTest

/// perf-c: a picture's row keeps the size of its final picture from the first frame; thumbnails are sized for the screen.
final class MediaBoxPlanTests: XCTestCase {
    func testRowSizeIsIdenticalBeforeAndAfterTheImageLoadsWhenDimensionsAreKnown() {
        let before = MediaBoxPlan.box(declaredW: 4032, declaredH: 3024, decodedW: nil, decodedH: nil)
        // After the load the decoded picture is a downsample (960 x 720) of the same shape; the declared size still decides, so nothing moves.
        let after = MediaBoxPlan.box(declaredW: 4032, declaredH: 3024, decodedW: 960, decodedH: 720)
        XCTAssertEqual(before, after)
        XCTAssertEqual(before.width, 320, accuracy: 0.01)
        XCTAssertEqual(before.height, 240, accuracy: 0.01)
    }
    func testUnknownDimensionsReserveTheFallbackThenTheDecodedShape() {
        XCTAssertEqual(MediaBoxPlan.box(declaredW: nil, declaredH: nil, decodedW: nil, decodedH: nil), CGSize(width: 240, height: 180))
        XCTAssertEqual(MediaBoxPlan.box(declaredW: nil, declaredH: nil, decodedW: 600, decodedH: 300), CGSize(width: 320, height: 160))
    }
    func testNeverUpscalesAndRejectsNonsense() {
        XCTAssertEqual(MediaBoxPlan.fit(100, 50), CGSize(width: 100, height: 50))
        XCTAssertNil(MediaBoxPlan.fit(0, 50))
        XCTAssertNil(MediaBoxPlan.fit(-3, 50))
        XCTAssertNil(MediaBoxPlan.fit(nil, 50))
        XCTAssertEqual(MediaBoxPlan.box(declaredW: 0, declaredH: 0, decodedW: nil, decodedH: nil), MediaBoxPlan.unknown)
    }
    func testTallPictureFitsTheLongSide() {
        let b = MediaBoxPlan.fit(1000, 4000)!
        XCTAssertEqual(b.height, 320, accuracy: 0.01)
        XCTAssertEqual(b.width, 80, accuracy: 0.01)
    }
    func testThumbnailPixelsFollowTheScreenAndCapAtTheCoreBucket() {
        XCTAssertEqual(MediaBoxPlan.thumbPx(scale: 1), 320)
        XCTAssertEqual(MediaBoxPlan.thumbPx(scale: 2), 640)
        XCTAssertEqual(MediaBoxPlan.thumbPx(scale: 3), 960)
        XCTAssertEqual(MediaBoxPlan.thumbPx(scale: 10), 1024)
    }
    func testTransparencyKeepsPng() {
        XCTAssertTrue(MediaBoxPlan.thumbIsPNG(hasAlpha: true))
        XCTAssertFalse(MediaBoxPlan.thumbIsPNG(hasAlpha: false))
    }
}
