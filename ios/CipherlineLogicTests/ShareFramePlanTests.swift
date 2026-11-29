import XCTest

/// ios-call-2 #9 / #10: what the broadcast extension forwards (size + pacing) per preset.
final class ShareFramePlanTests: XCTestCase {
    func testPresetsMeanMotionVersusText() {
        XCTAssertEqual(SharePreset.smooth.fps, 30); XCTAssertEqual(SharePreset.smooth.longEdge, 1280); XCTAssertTrue(SharePreset.smooth.maintainsFramerate)
        XCTAssertEqual(SharePreset.sharp.fps, 15); XCTAssertEqual(SharePreset.sharp.longEdge, 1920); XCTAssertFalse(SharePreset.sharp.maintainsFramerate)
        XCTAssertLessThan(SharePreset.smooth.maxBitrate, SharePreset.sharp.maxBitrate)
    }

    func testTargetCapsTheLongEdgeKeepsAspectAndEvenSizes() {
        // iPhone XS / 11 Pro portrait screen.
        let s = ShareFramePlan.target(width: 1125, height: 2436, longEdge: 1280)
        XCTAssertEqual(s.h, 1280); XCTAssertEqual(s.w, 590)
        let l = ShareFramePlan.target(width: 2436, height: 1125, longEdge: 1920)
        XCTAssertEqual(l.w, 1920); XCTAssertEqual(l.h, 886)
        XCTAssertEqual(s.w % 2, 0); XCTAssertEqual(l.h % 2, 0)
    }

    func testTargetNeverUpscales() {
        let s = ShareFramePlan.target(width: 750, height: 1334, longEdge: 1920) // iPhone SE / 8
        XCTAssertEqual(s.w, 750); XCTAssertEqual(s.h, 1334)
        XCTAssertEqual(ShareFramePlan.target(width: 0, height: 10, longEdge: 1280).w, 0)
    }

    func testPacerHoldsTheFrameRate() {
        var p = FramePacer(fps: 15)
        var admitted = 0
        // A 60 fps ProMotion source for one second.
        for i in 0 ..< 60 where p.admit(nowMs: Double(i) * 1000.0 / 60.0) { admitted += 1 }
        XCTAssertEqual(admitted, 15)
        var q = FramePacer(fps: 30)
        admitted = 0
        // A 30 fps source with jitter is not halved.
        for i in 0 ..< 30 where q.admit(nowMs: Double(i) * 33.3 + (i % 2 == 0 ? 1.5 : -1.5)) { admitted += 1 }
        XCTAssertGreaterThanOrEqual(admitted, 29)
    }
    // share-ramp: desktop's layer rule (shareHasLowerLayer / shareLowLayer, VP8 table), never LiveKit's default "lighter copy".
    func testSmoothIsASingleLayerLikeDesktopsSub1080Share() {
        XCTAssertFalse(SharePreset.smooth.hasLowerLayer)
    }

    func testSharpGetsOneLower720pLayerAtTheSameFrameRate() {
        let s = SharePreset.sharp
        XCTAssertTrue(s.hasLowerLayer)
        XCTAssertEqual(s.lowLayerLongEdge, 1280); XCTAssertEqual(s.lowLayerShortEdge, 720)
        XCTAssertEqual(s.lowLayerFps, 15)
        XCTAssertEqual(s.lowLayerBitrate, 1_250_000) // 2 Mbit/s * (15/30) * 1.25
        XCTAssertLessThan(s.lowLayerBitrate, s.maxBitrate)
    }

    func testLowLayerIsNeverTheSdkDefaultOfAHalfSizeCopy() {
        for p in [SharePreset.smooth, .sharp] where p.hasLowerLayer { XCTAssertGreaterThanOrEqual(p.lowLayerFps, 10) }
        XCTAssertEqual(SharePreset.smooth.lowLayerFps, 30)
        XCTAssertEqual(SharePreset.smooth.lowLayerBitrate, 2_500_000)
    }
}
