import Foundation

/// The `voice.*` rows -> engine settings mapping, exactly desktop's `engineSettingsFor` (apps/desktop/src/utils/clAudioSettings.ts). Pure: unit-tested in
/// `CipherlineLogicTests/AudioEngineParamsTests.swift`; `AudioEngineV2` (AudioEngine.swift) applies it. Android twin: `AudioEngineV2.mapParams`.
///
/// Off / Light -> noise 0 / 1 (a stored Strong reads as Light on phones); `voice.volume_normalization` -> auto gain; mic volume -> manual gain in dB by desktop's slider law
/// ((percent / 100) ^ 1.25, `micGainLaw.ts`); with auto gain on it is a pre-gain ahead of the leveller (engine `manual_gain_db`), off it is the fixed gain; `voice.voice_gate_manual` + `voice.voice_gate_manual_db` (off, -55, -80...-20)
/// -> the manual gate; "original sound" (a true bypass) = noise off AND auto gain off AND mic 100 % AND no gate. The legacy gate rows are ignored.
enum AudioEngineParams {
    struct Params: Equatable { var noise: UInt32; var autoGain: Bool; var manualGainDb: Float; var original: Bool; var gateOn: Bool; var gateDb: Float }

    static let gateMinDb: Float = -80, gateMaxDb: Float = -20, gateDefaultDb: Float = -55
    static func clampGateDb(_ v: Float) -> Float { Swift.min(Swift.max((v.isFinite ? v : gateDefaultDb).rounded(), gateMinDb), gateMaxDb) }

    /// The slider (0...200 %) as dB, clamped to the engine's +-40 dB. The same formula as `gain_db_from_percent` in core/cl-audio-ffi (tested there).
    static func gainDb(fromPercent pct: Float) -> Float {
        guard pct.isFinite else { return 0 }
        if pct <= 0 { return -40 }
        return Swift.min(Swift.max(25 * Float(log10(Double(pct) / 100)), -40), 40)
    }

    /// Phones offer Off / Light only (owner 2026-11-25). A stored "strong" (old setting, desktop backup restore) reads as Light everywhere and is never
    /// rewritten, so a backup exported from this phone still carries the desktop's Strong. Android twin: `AudioEngineV2.normalizeNoiseMode`.
    static func normalizeNoiseMode(_ raw: String) -> String { raw == "strong" ? "light" : raw }

    static func map(noiseMode: String, volumeNormalization: Bool, micVolumePct: Float, gateOn: Bool = false, gateDb: Float = gateDefaultDb) -> Params {
        let mic = micVolumePct.isFinite ? micVolumePct : 100
        let db = gainDb(fromPercent: mic)
        return Params(noise: normalizeNoiseMode(noiseMode) == "off" ? 0 : 1, autoGain: volumeNormalization,
                      manualGainDb: (db * 100).rounded() / 100, // auto gain on: a pre-gain ahead of the leveller (engine); off: the fixed gain
                      original: noiseMode == "off" && !volumeNormalization && mic == 100 && !gateOn,
                      gateOn: gateOn, gateDb: clampGateDb(gateDb))
    }

    /// Mic-to-wire delay the modes add, ms (engine + the 45 samples it does not report; desktop `clAudioLatency.ts` without the browser's 9 ms buffer).
    static var lightLatencyMs: Int { Int((Double(480 + 45) / 48).rounded()) }
}
