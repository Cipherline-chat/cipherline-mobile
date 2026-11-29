import XCTest

/// The `voice.*` rows -> engine settings mapping must be desktop's `engineSettingsFor` (apps/desktop/src/utils/clAudioSettings.ts).
final class AudioEngineParamsTests: XCTestCase {
    func testNoiseModeMapsOffAndLightOnly() {
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "off", volumeNormalization: true, micVolumePct: 100).noise, 0)
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 100).noise, 1)
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "strong", volumeNormalization: true, micVolumePct: 100).noise, 1, "a stored strong reads as Light on phones")
        XCTAssertFalse(AudioEngineParams.map(noiseMode: "strong", volumeNormalization: false, micVolumePct: 100).original)
        XCTAssertEqual(AudioEngineParams.normalizeNoiseMode("strong"), "light")
        XCTAssertEqual(AudioEngineParams.normalizeNoiseMode("off"), "off")
        XCTAssertEqual(AudioEngineParams.normalizeNoiseMode("light"), "light")
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "x", volumeNormalization: true, micVolumePct: 100).noise, 1)
    }
    func testMicVolumeFollowsTheDesktopSliderLawAndIsAPreLevellerGainWithAutoGainOn() {
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 100).manualGainDb, 0, "100 % with auto gain on is exactly 0 dB")
        XCTAssertGreaterThan(AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 150).manualGainDb, 0, "auto gain on: a positive pre-gain")
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 200).manualGainDb, 7.53, accuracy: 0.01)
        XCTAssertLessThan(AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 50).manualGainDb, 0)
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: false, micVolumePct: 50).manualGainDb, -7.53, accuracy: 0.01, "(0.5)^1.25, not -6.02")
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: false, micVolumePct: 200).manualGainDb, 7.53, accuracy: 0.01)
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: false, micVolumePct: 100).manualGainDb, 0)
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: false, micVolumePct: 0).manualGainDb, -40)
    }
    func testOriginalSoundIsATrueBypassOnlyWithNothingOn() {
        XCTAssertTrue(AudioEngineParams.map(noiseMode: "off", volumeNormalization: false, micVolumePct: 100).original)
        XCTAssertFalse(AudioEngineParams.map(noiseMode: "off", volumeNormalization: true, micVolumePct: 100).original)
        XCTAssertFalse(AudioEngineParams.map(noiseMode: "light", volumeNormalization: false, micVolumePct: 100).original)
        XCTAssertFalse(AudioEngineParams.map(noiseMode: "off", volumeNormalization: false, micVolumePct: 120).original)
        XCTAssertFalse(AudioEngineParams.map(noiseMode: "off", volumeNormalization: false, micVolumePct: 100, gateOn: true).original, "a gate that is on prevents the bypass")
    }
    func testManualGateIsOffByDefaultAndClampedToTheDesktopRange() {
        let d = AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 100)
        XCTAssertFalse(d.gateOn); XCTAssertEqual(d.gateDb, -55)
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 100, gateOn: true, gateDb: -200).gateDb, -80)
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 100, gateOn: true, gateDb: 5).gateDb, -20)
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 100, gateOn: true, gateDb: .nan).gateDb, -55)
        XCTAssertEqual(AudioEngineParams.map(noiseMode: "light", volumeNormalization: true, micVolumePct: 100, gateOn: true, gateDb: -61.6).gateDb, -62)
    }
    func testDelaysAreTheDesktopFigures() {
        XCTAssertEqual(AudioEngineParams.lightLatencyMs, 11)
    }
}
