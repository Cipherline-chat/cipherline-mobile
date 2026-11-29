import Foundation

/// "Normalize voice volume" (`voice.normalize_incoming_volume`, default on): a slow per-person gain that lifts quiet speakers toward
/// a common level. Pure math, unit-tested in `CipherlineLogicTests/ReceiveLevelerTests.swift`; fed by `RemoteVoiceMeter`
/// (CallAudio.swift) with the decoded level of each remote MICROPHONE track, never screen-share audio.
///
/// Port of Android's `ReceiveLeveler` (calls/CallDsp.kt): measure only while the person is actually speaking (above a noise floor),
/// smooth the level, and move a gain toward the one that lands the level on `targetDb`. It HOLDS in silence (never decays), rises
/// 12 dB/s, falls 36 dB/s, and bootstraps 2x for the first 2 s of speech.
/// Differences from Android, on purpose (the owner's "other people are really quiet on iPhone"): the ceiling is +12 dB (4x) instead of
/// +6 dB, the starting gain is 0 dB instead of -3 dB, and the floor is -6 dB instead of -24 dB (this only ever shouts-down a truly
/// loud person a little; it does not make a quiet room quieter).
struct ReceiveLeveler {
    static let targetDb = -11.0, deadbandDb = 2.5, deadbandAboveDb = 1.0
    static let minGainDb = -6.0, maxGainDb = 12.0, initialGainDb = 0.0
    static let riseDbPerSec = 12.0, fallDbPerSec = 36.0, smoothingSec = 1.5
    static let bootstrapSec = 2.0, bootstrapMult = 2.0, minEvidenceSec = 0.25
    static let floorDb = -55.0, noiseMarginDb = 10.0, noiseFallFraction = 0.2, noiseRiseDbPerSec = 0.5, biasDb = 1.4
    /// RemoteAudioTrack.volume is 0...10 in the SDK; the product of master x person x this gain is clamped here.
    static let maxTrackVolume = 10.0

    private(set) var gainDb = ReceiveLeveler.initialGainDb
    private var levelPower = 0.0
    private var activeSec = 0.0
    private var noiseFloorDb = ReceiveLeveler.floorDb

    var levelDb: Double { levelPower > 0 ? 10 * log10(levelPower) : -.infinity }
    /// Linear factor to multiply into the person's own volume.
    var factor: Double { Self.linear(gainDb) }

    static func linear(_ db: Double) -> Double { pow(10, db / 20) }

    /// One measurement: `levelDbIn` = RMS of the window in dBFS, `dtIn` = its length in seconds. Returns the gain in dB.
    @discardableResult
    mutating func push(levelDb levelDbIn: Double, dt dtIn: Double) -> Double {
        guard dtIn > 0, levelDbIn.isFinite else { return gainDb }
        let dt = min(dtIn, 0.5)
        let level = levelDbIn + Self.biasDb
        noiseFloorDb = level < noiseFloorDb ? noiseFloorDb + (level - noiseFloorDb) * Self.noiseFallFraction : noiseFloorDb + Self.noiseRiseDbPerSec * dt
        if levelPower > 0 { noiseFloorDb = min(noiseFloorDb, 10 * log10(levelPower) - 15) }
        noiseFloorDb = min(0, max(-90, noiseFloorDb))
        let active = level >= max(Self.floorDb, noiseFloorDb + Self.noiseMarginDb)
        if !active { return gainDb }
        activeSec += dt
        let p = pow(10, level / 10)
        let alpha = max(1 - exp(-dt / Self.smoothingSec), dt / activeSec)
        levelPower = levelPower > 0 ? levelPower + (p - levelPower) * alpha : p
        if activeSec < Self.minEvidenceSec { return gainDb }
        let err = Self.targetDb - levelDb
        var desired = 0.0
        if err > Self.deadbandDb { desired = err - Self.deadbandDb } else if err < -Self.deadbandAboveDb { desired = err + Self.deadbandAboveDb }
        desired = min(Self.maxGainDb, max(Self.minGainDb, desired))
        let mult = activeSec < Self.bootstrapSec ? Self.bootstrapMult : 1.0
        gainDb = desired > gainDb ? min(desired, gainDb + Self.riseDbPerSec * mult * dt) : max(desired, gainDb - Self.fallDbPerSec * mult * dt)
        return gainDb
    }

    /// The volume a voice track plays at: base (master x person, 0 when muted / deaf) x the leveler's factor, within the SDK's 0...10.
    static func trackVolume(base: Double, normalize: Bool, factor: Double) -> Double {
        guard base > 0 else { return 0 }
        return min(maxTrackVolume, base * (normalize ? factor : 1))
    }
}
