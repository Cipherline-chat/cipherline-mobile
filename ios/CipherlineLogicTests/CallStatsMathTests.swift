import XCTest

final class CallStatsMathTests: XCTestCase {
    func testKbps() {
        XCTAssertEqual(CallStatsMath.kbps(prevBytes: 1_000, bytes: 626_000, dtSeconds: 5), 1000)
        XCTAssertNil(CallStatsMath.kbps(prevBytes: 5_000, bytes: 1_000, dtSeconds: 5), "a counter that went backwards (track restarted) is no rate")
        XCTAssertNil(CallStatsMath.kbps(prevBytes: nil, bytes: 1_000, dtSeconds: 5))
        XCTAssertNil(CallStatsMath.kbps(prevBytes: 0, bytes: 1_000, dtSeconds: 0))
    }
    func testLossPct() {
        XCTAssertEqual(CallStatsMath.lossPct(prevLost: 0, lost: 5, prevRecv: 0, recv: 95), 5.0)
        XCTAssertNil(CallStatsMath.lossPct(prevLost: 0, lost: 0, prevRecv: 10, recv: 10), "nothing arrived, nothing lost")
        XCTAssertNil(CallStatsMath.lossPct(prevLost: 9, lost: 3, prevRecv: 0, recv: 10))
    }
    func testCodecAndProfile() {
        XCTAssertEqual(CallStatsMath.codecName("video/VP8"), "vp8")
        XCTAssertEqual(CallStatsMath.codecName("video/H265"), "h265")
        XCTAssertNil(CallStatsMath.codecName(""))
        XCTAssertEqual(CallStatsMath.profileLevel(fmtp: "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=640c1f"), "640c1f")
        XCTAssertNil(CallStatsMath.profileLevel(fmtp: "packetization-mode=1"))
    }
    func testTokenAndDetailJsonKeepOnlySafeShapes() {
        XCTAssertEqual(CallStatsMath.token("Apple H264 (HW) encoder!"), "Apple_H264_HW_encoder")
        XCTAssertNil(CallStatsMath.token("   "))
        let j = CallStatsMath.detailJson([("k", "share"), ("w", 1125 as UInt), ("fps", 14.26), ("hw", true), ("bad", Double.nan), ("impl", "a\"b")])
        XCTAssertEqual(j, "{\"k\":\"share\",\"w\":1125,\"fps\":14.3,\"hw\":true,\"impl\":\"a_b\"}")
        XCTAssertEqual(CallStatsMath.detailJson((0..<30).map { ("k\($0)", $0) }).split(separator: ",").count, 12, "at most 12 keys, like the API")
    }
    func testShareOffGraceHoldsThenReleases() {
        XCTAssertTrue(ShareOffGrace.holds(sinceMs: 1_000, nowMs: 1_000 + ShareOffGrace.holdMs - 1))
        XCTAssertFalse(ShareOffGrace.holds(sinceMs: 1_000, nowMs: 1_000 + ShareOffGrace.holdMs))
        XCTAssertGreaterThan(ShareOffGrace.recheckSeconds * 1000, Double(ShareOffGrace.holdMs))
    }
    func testStallJudgeVideoAndShare() {
        var j = RxStallJudge()
        XCTAssertEqual(j.update(decoded: 10, bytes: 1_000, freezes: 0, isShare: false), .ok, "first reading: nothing to compare")
        XCTAssertEqual(j.update(decoded: 40, bytes: 90_000, freezes: 0, isShare: false), .ok)
        XCTAssertEqual(j.update(decoded: 40, bytes: 200_000, freezes: 0, isShare: false), .ok, "one flat reading is not a stall")
        XCTAssertEqual(j.update(decoded: 40, bytes: 300_000, freezes: 0, isShare: false), .stalled, "bytes flow, no frame decoded: decoder / cryptor")
        XCTAssertEqual(j.update(decoded: 70, bytes: 400_000, freezes: 0, isShare: false), .ok, "recovers")
        var k = RxStallJudge()
        _ = k.update(decoded: 5, bytes: 100, freezes: 0, isShare: false)
        _ = k.update(decoded: 5, bytes: 100, freezes: 0, isShare: false)
        XCTAssertEqual(k.update(decoded: 5, bytes: 100, freezes: 0, isShare: false), .noBytes, "nothing forwarded at all")
        var f = RxStallJudge()
        _ = f.update(decoded: 5, bytes: 100, freezes: 0, isShare: false)
        XCTAssertEqual(f.update(decoded: 9, bytes: 900, freezes: 1, isShare: false), .frozen, "a new freeze event is reported at once")
    }
    func testStaticShareNeedsLongerSilence() {
        var j = RxStallJudge()
        _ = j.update(decoded: 3, bytes: 100, freezes: 0, isShare: true)
        for _ in 0..<2 { XCTAssertEqual(j.update(decoded: 3, bytes: 150, freezes: 0, isShare: true), .ok, "a still screen decodes almost nothing") }
        _ = j.update(decoded: 3, bytes: 190, freezes: 0, isShare: true)
        XCTAssertEqual(j.update(decoded: 3, bytes: 230, freezes: 0, isShare: true), .noBytes)
    }
}
