import XCTest

final class CallKitIconTests: XCTestCase {
    func testWideMarkFitsInsidePaddedSquareCentred() {
        let r = CallKitIcon.fitRect(for: CGSize(width: 96, height: 72)) // the 4:3 brand mark
        XCTAssertEqual(r.width, 34, accuracy: 0.001)
        XCTAssertEqual(r.height, 25.5, accuracy: 0.001)
        XCTAssertEqual(r.midX, 20, accuracy: 0.001); XCTAssertEqual(r.midY, 20, accuracy: 0.001)
        XCTAssertGreaterThanOrEqual(r.minX, CallKitIcon.padding); XCTAssertLessThanOrEqual(r.maxX, 40 - CallKitIcon.padding)
    }
    func testTallMarkIsLimitedByHeight() {
        let r = CallKitIcon.fitRect(for: CGSize(width: 10, height: 100))
        XCTAssertEqual(r.height, 34, accuracy: 0.001); XCTAssertEqual(r.width, 3.4, accuracy: 0.001)
    }
    func testDegenerateSizeIsZero() { XCTAssertEqual(CallKitIcon.fitRect(for: .zero), .zero) }
    func testRenderedSizeIs120Pixels() { XCTAssertEqual(CallKitIcon.pixels, 120) }

    func testTealStaysOpaqueDarkEyeBecomesHoleTransparentStays() {
        var px: [UInt8] = [0x25, 0xE0, 0xC8, 255,   // brand teal, opaque
                           0x0B, 0x0F, 0x1E, 255,   // eye navy, opaque
                           0, 0, 0, 0]              // empty
        CallKitIcon.templateize(rgba: &px)
        XCTAssertEqual(px[3], 255)
        XCTAssertEqual(px[7], 0)
        XCTAssertEqual(px[11], 0)
    }
    func testAntialiasedEdgeKeepsPartialCoverage() {
        // teal at 50% coverage, premultiplied
        var px: [UInt8] = [0x12, 0x70, 0x64, 128]
        CallKitIcon.templateize(rgba: &px)
        XCTAssertEqual(Int(px[3]), 128, accuracy: 2)
    }
}

final class PipPolicyTests: XCTestCase {
    func testNoVideoNoPip() { XCTAssertFalse(PipPolicy.allowed(remoteCameras: 0, remoteShares: 0)) }
    func testRemoteCameraAllows() { XCTAssertTrue(PipPolicy.allowed(remoteCameras: 1, remoteShares: 0)) }
    func testRemoteShareAllows() { XCTAssertTrue(PipPolicy.allowed(remoteCameras: 0, remoteShares: 1)) }
    func testTrackWithoutAFrameYetDoesNot() { XCTAssertFalse(PipPolicy.allowed(remoteCameras: 1, remoteShares: 0, firstFrameSeen: false)) }
    func testWindowClosesWhenAppIsForegroundOrVideoStops() {
        XCTAssertTrue(PipPolicy.shouldClose(windowOpen: true, allowed: true, appInForeground: true))
        XCTAssertTrue(PipPolicy.shouldClose(windowOpen: true, allowed: false, appInForeground: false))
        XCTAssertFalse(PipPolicy.shouldClose(windowOpen: true, allowed: true, appInForeground: false))
        XCTAssertFalse(PipPolicy.shouldClose(windowOpen: false, allowed: false, appInForeground: true))
    }
}
