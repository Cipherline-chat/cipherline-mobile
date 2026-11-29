import XCTest

/// ios-round-7: what a watched share asks of the SFU (Android Calls4Test twin for the parts iOS owns).
final class ShareLayerPickTests: XCTestCase {
    func testNeedLetterboxesThePictureIntoTheView() {
        // An ultrawide share on a portrait phone stage: full width, short height.
        let n = ShareLayerPick.need(viewW: 1179, viewH: 1400, aspect: 3440.0 / 1440.0)
        XCTAssertEqual(n?.w, 1179); XCTAssertEqual(n?.h, 494)
        // A tall view limits by width; a wide view limits by height.
        let wide = ShareLayerPick.need(viewW: 2556, viewH: 1000, aspect: 16.0 / 9.0)
        XCTAssertEqual(wide?.w, 1778); XCTAssertEqual(wide?.h, 1000)
    }

    func testNeedWithoutAspectOrSize() {
        XCTAssertNil(ShareLayerPick.need(viewW: 0, viewH: 500, aspect: 1.5))
        XCTAssertNil(ShareLayerPick.need(viewW: 500, viewH: -1, aspect: 1.5))
        let n = ShareLayerPick.need(viewW: 800, viewH: 600, aspect: nil)
        XCTAssertEqual(n?.w, 800); XCTAssertEqual(n?.h, 600)
    }

    func testOnlyARealResizeReAsks() {
        XCTAssertTrue(ShareLayerPick.changed(nil, (1179, 494)))
        XCTAssertFalse(ShareLayerPick.changed((1179, 494), (1179, 500)))
        XCTAssertFalse(ShareLayerPick.changed((1179, 494), (1160, 486)))
        XCTAssertTrue(ShareLayerPick.changed((1179, 494), (1778, 1000)), "rotation")
        XCTAssertTrue(ShareLayerPick.changed((1179, 494), (1179, 519)))
    }

    func testFramesKeepTheFittedRequest() {
        var q = ShareQuiet()
        for s in 0..<30 { XCTAssertEqual(q.step(fitting: true, frames: 15, nowMs: Int64(s) * 1_000), .none) }
        XCTAssertFalse(q.forced)
    }

    func testACopyThatNeverDeliversGoesFullForGood() {
        var q = ShareQuiet()
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 0), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 3_000), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 4_000), .forceFull(delivered: false))
        XCTAssertTrue(q.forced)
        XCTAssertEqual(q.step(fitting: false, frames: 0, nowMs: 600_000), .none, "never tried again")
        XCTAssertTrue(q.forced)
    }

    func testFramesStillInFlightDoNotCountAsDelivered() {
        var q = ShareQuiet()
        XCTAssertEqual(q.step(fitting: true, frames: 20, nowMs: 0), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 4, nowMs: 1_000), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 2_000), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 6_000), .forceFull(delivered: false))
    }

    func testACopyThatHadDeliveredIsRetriedAfterAMinute() {
        var q = ShareQuiet()
        XCTAssertEqual(q.step(fitting: true, frames: 10, nowMs: 0), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 10, nowMs: 3_000), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 4_000), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 8_000), .forceFull(delivered: true))
        XCTAssertEqual(q.step(fitting: false, frames: 30, nowMs: 30_000), .none)
        XCTAssertEqual(q.step(fitting: false, frames: 30, nowMs: 67_999), .none)
        XCTAssertEqual(q.step(fitting: false, frames: 30, nowMs: 68_000), .retryFit)
        XCTAssertFalse(q.forced)
    }

    func testNotFittingNeverForces() {
        var q = ShareQuiet()
        for s in 0..<20 { XCTAssertEqual(q.step(fitting: false, frames: 0, nowMs: Int64(s) * 1_000), .none) }
        XCTAssertFalse(q.forced)
    }

    func testAQuietSpellResetsWhenFramesReturn() {
        var q = ShareQuiet()
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 0), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 1, nowMs: 3_000), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 4_000), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 7_000), .none)
        XCTAssertEqual(q.step(fitting: true, frames: 0, nowMs: 8_000), .forceFull(delivered: true))
    }
}

/// ios-call-2 #8: a stalled fitted copy pins the full layer for the rest of the share (no dark gap at the 60 s retry).
final class ShareStallTests: XCTestCase {
    func testForceFullIsForGood() {
        var q = ShareQuiet()
        XCTAssertFalse(q.forced)
        q.forceFull(nowMs: 1_000)
        XCTAssertTrue(q.forced)
        // Ticks long after the usual 60 s retry window never go back to the fitted copy.
        XCTAssertEqual(q.step(fitting: false, frames: 5, nowMs: 1_000 + ShareQuiet.retryMs + 5_000), .none)
        XCTAssertTrue(q.forced)
        XCTAssertEqual(ShareStall.thresholdMs, 1_000)
    }
}
