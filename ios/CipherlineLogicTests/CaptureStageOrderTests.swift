import XCTest

/// The mixed share-audio fallback adds the shared app's sound as the LAST stage of the capture frame (CaptureStageOrder.swift): it must never meet
/// the voice stages (noise suppression, AGC, the gate, the mic volume). The DSP itself is proven in core/cl-audio-ffi/tests/share_order.rs.
final class CaptureStageOrderTests: XCTestCase {
    func testShareRunsAfterVoiceExactlyOnceEachAndTheVoiceStageNeverSeesIt() {
        var trace: [String] = []
        var frame = [Float](repeating: 100, count: 4)
        CaptureStageOrder.run(voice: {
            trace.append("voice")
            XCTAssertEqual(frame, [100, 100, 100, 100], "the voice stage must see the microphone only")
            for i in frame.indices { frame[i] *= 0.5 }
        }, share: {
            trace.append("share")
            for i in frame.indices { frame[i] += 1000 }
        })
        XCTAssertEqual(trace, ["voice", "share"])
        XCTAssertEqual(frame, [1050, 1050, 1050, 1050], "voice gain applied to the mic only, the share added on top")
    }

    func testAClosedGateSilencesTheVoiceButNotTheShare() {
        var frame = [Float](repeating: 321, count: 480)
        let share = (0..<480).map { Float(3000 * sin(2 * Double.pi * 1000 * Double($0) / 48000)) }
        CaptureStageOrder.run(voice: { frame = [Float](repeating: 0, count: 480) /* gate shut */ }, share: { for i in frame.indices { frame[i] += share[i] } })
        XCTAssertEqual(frame, share)
    }

    func testAVoiceStageThatDoesNothingBecauseTheEngineIsWarmingUpStillGetsTheShare() {
        var ran = false
        CaptureStageOrder.run(voice: { /* v2 engine not ready: frame untouched */ }, share: { ran = true })
        XCTAssertTrue(ran)
    }
}
