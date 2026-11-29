import XCTest

/// Mirrors Android KeyTiltTest: clamp, recentre, calm = zero, smoothing, outputs.
final class KeyTiltTests: XCTestCase {
    private func run(_ rx: Float, _ ry: Float, ms: Int, from: TiltState = .zero, calm: Bool = false) -> TiltState {
        var s = from
        for _ in 0..<(ms / 16) { s = KeyTilt.step(s, rawX: rx, rawY: ry, dtMs: 16, calm: calm) }
        return s
    }
    func testRestingPhoneStaysCentred() { let s = run(0, 0, ms: 2000); XCTAssertEqual(s.x, 0); XCTAssertEqual(s.y, 0) }
    func testSmallTiltMovesProportionallyAndSigned() {
        let s = run(0.06, -0.06, ms: 600)
        XCTAssert(s.x > 0.1 && s.x < 0.25, "x=\(s.x)"); XCTAssert(s.y < -0.1 && s.y > -0.25, "y=\(s.y)")
    }
    func testBigTiltIsClamped() {
        let s = run(3, -3, ms: 800)
        XCTAssert(s.x <= 1 && s.x > 0.95); XCTAssert(s.y >= -1 && s.y < -0.95)
        let one = KeyTilt.step(.zero, rawX: 1000, rawY: 1000, dtMs: 100, calm: false)
        XCTAssert(one.x <= 1 && one.y <= 1)
    }
    func testHeldTiltRecentres() {
        let tilted = run(0.2, 0.2, ms: 500); XCTAssert(tilted.x > 0.4)
        let later = run(0.2, 0.2, ms: 20_000, from: tilted)
        XCTAssert(abs(later.x) < 0.02 && abs(later.y) < 0.02)
    }
    func testCalmIsExactlyZero() {
        let tilted = run(0.2, -0.1, ms: 500)
        XCTAssertEqual(KeyTilt.step(tilted, rawX: 0.2, rawY: -0.1, dtMs: 16, calm: true), .zero)
        let s = run(0.3, 0.3, ms: 1000, calm: true)
        XCTAssertEqual(s, .zero); XCTAssertEqual(KeyTilt.sceneYaw(s), 0); XCTAssertEqual(KeyTilt.lightX(s), 0); XCTAssertEqual(KeyTilt.layerShiftX(s, depth: 1, maxPx: 20), 0)
    }
    func testLowPassSmoothsASingleFrame() {
        let one = KeyTilt.step(.zero, rawX: KeyTilt.maxRad, rawY: 0, dtMs: 16, calm: false)
        XCTAssert(one.x > 0 && one.x < 0.3)
    }
    func testBadSamplesAreIgnored() {
        let s = run(0.1, 0.1, ms: 300)
        XCTAssertEqual(KeyTilt.step(s, rawX: .nan, rawY: 0, dtMs: 16, calm: false), s)
    }
    func testOutputsScaleWithPose() {
        let full = TiltState(x: 1, y: -1)
        XCTAssertEqual(KeyTilt.sceneYaw(full), KeyTilt.sceneRad); XCTAssertEqual(KeyTilt.scenePitch(full), KeyTilt.sceneRad)
        XCTAssertEqual(KeyTilt.layerShiftX(full, depth: 0.5, maxPx: 20), 10); XCTAssertEqual(KeyTilt.layerShiftX(full, depth: 0, maxPx: 20), 0)
        XCTAssert(KeyTilt.lightX(full) < 0 && KeyTilt.lightY(full) < 0)
    }
}
