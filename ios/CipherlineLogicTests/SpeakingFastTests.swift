import XCTest

/// speaking-fast: desktop's speakingAnalyser rule (-60 dBFS, instant attack, 300 ms release) on the phone's windows. Mirror of Android's SpeakingFastTest.
final class SpeakingFastTests: XCTestCase {
    private let loud = 0.05, quiet = 0.0001
    private func energy(_ rms: Double, _ ms: Double) -> Double { rms * rms * (ms * 48) }

    func testThresholdIsDesktopsMinusSixtyDb() {
        XCTAssertEqual(SpeakingFast.threshold, 0.001)
        XCTAssertEqual(20 * log10(SpeakingFast.threshold), -60, accuracy: 1e-9)
        XCTAssertEqual(SpeakingFast.releaseMs, 300)
    }
    func testAttackIsInstant() {
        var d = SpeakingFast.Detector()
        XCTAssertFalse(d.update(rms: quiet, nowMs: 0))
        XCTAssertTrue(d.update(rms: loud, nowMs: 30))
    }
    func testExactlyAtThresholdIsNotSpeaking() {
        var a = SpeakingFast.Detector(); XCTAssertFalse(a.update(rms: SpeakingFast.threshold, nowMs: 0))
        var b = SpeakingFast.Detector(); XCTAssertTrue(b.update(rms: SpeakingFast.threshold * 1.01, nowMs: 0))
    }
    func testReleaseHangsThreeHundredMsFromTheFirstQuietWindow() {
        var d = SpeakingFast.Detector()
        d.update(rms: loud, nowMs: 0)
        XCTAssertTrue(d.update(rms: quiet, nowMs: 30))
        XCTAssertTrue(d.update(rms: quiet, nowMs: 200))
        XCTAssertTrue(d.update(rms: quiet, nowMs: 329))
        XCTAssertFalse(d.update(rms: quiet, nowMs: 330))
    }
    func testALoudWindowInsideTheHangCancelsTheRelease() {
        var d = SpeakingFast.Detector()
        d.update(rms: loud, nowMs: 0); d.update(rms: quiet, nowMs: 30); d.update(rms: quiet, nowMs: 250)
        XCTAssertTrue(d.update(rms: loud, nowMs: 270))
        XCTAssertTrue(d.update(rms: quiet, nowMs: 300))
        XCTAssertTrue(d.update(rms: quiet, nowMs: 599))
        XCTAssertFalse(d.update(rms: quiet, nowMs: 600))
    }
    func testSourceWindowsTenMsFramesIntoThirtyMsPolls() {
        var t: Int64 = 0
        let s = SpeakingFast.Source { t }
        for _ in 0..<2 { t += 10; XCTAssertFalse(s.feed(energy: energy(loud, 10), samples: 480, durMs: 10)) }
        t += 10
        XCTAssertTrue(s.feed(energy: energy(loud, 10), samples: 480, durMs: 10))
        XCTAssertTrue(s.speaking)
    }
    func testSourceReleasesAfterTheHang() {
        var t: Int64 = 0
        let s = SpeakingFast.Source { t }
        for _ in 0..<3 { t += 10; _ = s.feed(energy: energy(loud, 10), samples: 480, durMs: 10) }
        XCTAssertTrue(s.speaking)
        var offAt: Int64 = -1
        for _ in 0..<60 { t += 10; if s.feed(energy: energy(quiet, 10), samples: 480, durMs: 10), offAt < 0 { offAt = t } }
        XCTAssertTrue((330...360).contains(offAt), "off at \(offAt)")
        XCTAssertFalse(s.speaking)
    }
    func testFramesThatStopArrivingReleaseThroughPoll() {
        var t: Int64 = 0
        let s = SpeakingFast.Source { t }
        for _ in 0..<3 { t += 10; _ = s.feed(energy: energy(loud, 10), samples: 480, durMs: 10) }
        XCTAssertFalse(s.poll(now: t + 20))
        XCTAssertFalse(s.poll(now: t + 100)); XCTAssertTrue(s.speaking)
        XCTAssertTrue(s.poll(now: t + 400)); XCTAssertFalse(s.speaking)
    }
    func testMutedSilentFramesNeverLight() {
        var t: Int64 = 0
        let s = SpeakingFast.Source { t }
        for _ in 0..<100 { t += 10; XCTAssertFalse(s.feed(energy: 0, samples: 480, durMs: 10)) }
        XCTAssertFalse(s.speaking); XCTAssertTrue(s.available(now: t))
    }
    func testDbFeedMatchesTheThreshold() {
        var t: Int64 = 0
        let s = SpeakingFast.Source { t }
        for _ in 0..<3 { t += 10; _ = s.feed(db: -61, durMs: 10) }
        XCTAssertFalse(s.speaking)
        for _ in 0..<3 { t += 10; _ = s.feed(db: -59, durMs: 10) }
        XCTAssertTrue(s.speaking)
    }
    func testSfuFlagIsOnlyTheFallback() {
        SpeakingFast.clear()
        XCTAssertTrue(SpeakingFast.effective("p1", sfu: true))
        XCTAssertFalse(SpeakingFast.effective("p1", sfu: false))
        let s = SpeakingFast.source("p1")
        let now = SpeakingFast.nowMs()
        _ = s.feed(energy: 0, samples: 480, durMs: 40)
        XCTAssertFalse(SpeakingFast.effective("p1", sfu: true, now: now + 10))
        XCTAssertTrue(SpeakingFast.effective("p1", sfu: true, now: now + 5_000))
        SpeakingFast.clear()
    }
}
