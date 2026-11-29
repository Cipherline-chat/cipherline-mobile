import XCTest

final class CameraOrientationTests: XCTestCase {
    func testGravityPicksTheDominantAxis() {
        XCTAssertEqual(CameraOrientation.held(gx: 0, gy: -1, gz: 0), .portrait)
        XCTAssertEqual(CameraOrientation.held(gx: 0, gy: 1, gz: 0), .upsideDown)
        XCTAssertEqual(CameraOrientation.held(gx: -1, gy: 0, gz: 0), .landscapeLeft)
        XCTAssertEqual(CameraOrientation.held(gx: 1, gy: 0, gz: 0), .landscapeRight)
    }
    func testFlatOrDiagonalIsUndecided() {
        XCTAssertNil(CameraOrientation.held(gx: 0, gy: 0, gz: -1))
        XCTAssertNil(CameraOrientation.held(gx: -0.5, gy: -0.5, gz: -0.7))
    }
    func testRotationMatchesWebRTCForBothCameras() {
        XCTAssertEqual(CameraOrientation.rotation(.portrait, front: true), 90)
        XCTAssertEqual(CameraOrientation.rotation(.portrait, front: false), 90)
        XCTAssertEqual(CameraOrientation.rotation(.upsideDown, front: false), 270)
        XCTAssertEqual(CameraOrientation.rotation(.landscapeLeft, front: false), 0)
        XCTAssertEqual(CameraOrientation.rotation(.landscapeRight, front: false), 180)
        XCTAssertEqual(CameraOrientation.rotation(.landscapeLeft, front: true), 180)
        XCTAssertEqual(CameraOrientation.rotation(.landscapeRight, front: true), 0)
    }
}
