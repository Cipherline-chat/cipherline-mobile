import XCTest

/// ios-round-4: the camera watchdog's decisions (Android CameraHealthTest twin).
final class CameraHealthTests: XCTestCase {
    let t0 = Date(timeIntervalSince1970: 1_000)
    func at(_ s: TimeInterval) -> Date { t0.addingTimeInterval(s) }

    func testGraceBeforeTheFirstFrame() {
        var h = CameraHealth(now: t0)
        XCTAssertEqual(h.check(now: at(4.9)), .none)
        XCTAssertEqual(h.check(now: at(5)), .rebuild)
    }

    func testFramesKeepItHealthy() {
        var h = CameraHealth(now: t0)
        for i in 1...20 { h.frame(now: at(Double(i))); XCTAssertEqual(h.check(now: at(Double(i) + 0.5)), .none) }
    }

    func testStallRebuildsOnceThenFails() {
        var h = CameraHealth(now: t0)
        h.frame(now: at(1))
        XCTAssertEqual(h.check(now: at(3.9)), .none)
        XCTAssertEqual(h.check(now: at(4)), .rebuild)
        h.restarted(now: at(4.5))
        XCTAssertEqual(h.check(now: at(9)), .none, "a rebuild gets its own grace window")
        XCTAssertEqual(h.check(now: at(9.5)), .fail, "still nothing after the rebuild: give up")
    }

    func testThirtyHealthySecondsRearmTheRebuild() {
        var h = CameraHealth(now: t0)
        h.frame(now: at(1))
        XCTAssertEqual(h.check(now: at(4)), .rebuild)
        h.restarted(now: at(4))
        for i in 5...36 { h.frame(now: at(Double(i))) }
        XCTAssertEqual(h.check(now: at(40)), .rebuild, "after 30 s of frames the next stall rebuilds again")
    }
}
