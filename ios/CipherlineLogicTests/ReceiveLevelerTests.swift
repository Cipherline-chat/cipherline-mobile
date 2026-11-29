import XCTest

/// "Normalize voice volume": the per-person receive gain. Real loudness needs an iPhone; this pins the math.
final class ReceiveLevelerTests: XCTestCase {
    private func run(_ db: Double, seconds: Double, _ l: inout ReceiveLeveler) { var t = 0.0; while t < seconds { l.push(levelDb: db, dt: 0.1); t += 0.1 } }

    func testQuietSpeakerIsRaisedAndClampedAtPlus12dB() {
        var l = ReceiveLeveler(); run(-40, seconds: 15, &l)
        XCTAssertEqual(l.gainDb, ReceiveLeveler.maxGainDb, accuracy: 0.001)
        XCTAssertEqual(l.factor, 3.98, accuracy: 0.02, "about 4x")
    }
    func testModeratelyQuietSpeakerLandsNearTarget() {
        var l = ReceiveLeveler(); run(-20, seconds: 15, &l)
        XCTAssertGreaterThan(l.gainDb, 3); XCTAssertLessThan(l.gainDb, 12)
        XCTAssertEqual(-20 + ReceiveLeveler.biasDb + l.gainDb, ReceiveLeveler.targetDb - ReceiveLeveler.deadbandDb, accuracy: 1.0)
    }
    func testOnTargetSpeakerKeepsUnityGain() {
        var l = ReceiveLeveler(); run(-12.4, seconds: 10, &l)
        XCTAssertEqual(l.gainDb, 0, accuracy: 0.001)
    }
    func testVeryLoudSpeakerIsOnlyReducedDownToTheFloor() {
        var l = ReceiveLeveler(); run(-3, seconds: 10, &l)
        XCTAssertEqual(l.gainDb, ReceiveLeveler.minGainDb, accuracy: 0.001)
    }
    func testSilenceAndNoiseDoNotRaiseTheGain() {
        var l = ReceiveLeveler(); run(-70, seconds: 20, &l)
        XCTAssertEqual(l.gainDb, 0, "below the floor nothing is 'speech'; background noise is never boosted")
        run(-60, seconds: 20, &l)
        XCTAssertEqual(l.gainDb, 0)
    }
    func testGainHoldsThroughSilence() {
        var l = ReceiveLeveler(); run(-30, seconds: 10, &l); let g = l.gainDb
        XCTAssertGreaterThan(g, 6)
        run(-80, seconds: 30, &l)
        XCTAssertEqual(l.gainDb, g, "never decays in silence")
    }
    func testRiseIsSlowFallIsFast() {
        var l = ReceiveLeveler(); run(-30, seconds: 0.6, &l)
        XCTAssertLessThan(l.gainDb, 12, "does not jump to the ceiling at once")
        var m = ReceiveLeveler(); run(-30, seconds: 10, &m); let high = m.gainDb
        run(-2, seconds: 1.0, &m)
        XCTAssertLessThan(m.gainDb, high - 6, "a shout is pulled down quickly")
    }
    func testBadInputIsIgnored() {
        var l = ReceiveLeveler()
        XCTAssertEqual(l.push(levelDb: .nan, dt: 0.1), 0); XCTAssertEqual(l.push(levelDb: -20, dt: 0), 0); XCTAssertEqual(l.push(levelDb: -.infinity, dt: 0.1), 0)
    }
    func testTrackVolumeComposition() {
        typealias L = ReceiveLeveler
        XCTAssertEqual(L.trackVolume(base: 1, normalize: true, factor: 4), 4)
        XCTAssertEqual(L.trackVolume(base: 1, normalize: false, factor: 4), 1, "setting off = plain master x person")
        XCTAssertEqual(L.trackVolume(base: 0, normalize: true, factor: 4), 0, "muted / deafened stays silent")
        XCTAssertEqual(L.trackVolume(base: 2, normalize: true, factor: 4), 8, "200 % person x 4x")
        XCTAssertEqual(L.trackVolume(base: 2, normalize: true, factor: 6), 10, "clamped to the SDK's 0...10")
    }
}
