package chat.cipherline.nativeapp.calls

import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * The DSP the previous call-audio lane called "not possible on mobile" — what LiveKit's Android
 * SDK really exposes:
 *
 *  - the capture post-processor hands us the mic's float32 PCM (so a biquad Mic EQ is just maths);
 *  - every remote track has an `AudioTrackSink` that receives its decoded 16-bit PCM (read only)
 *    and an independent `setVolume()` — so a PER-PERSON level meter + gain controller is possible,
 *    which is exactly what desktop's receive leveler is (apps/desktop/src/audio/receiveLeveler.js);
 *  - the render pre-processor only sees the MIXED output, and nothing lets us rewrite one person's
 *    samples before the mix. So real per-person noise suppression (desktop runs RNNoise per
 *    participant) cannot be done; the nearest equivalent is a per-person noise GATE through volume.
 */

/** Mic EQ: five RBJ peaking biquads (80 / 250 / 1k / 4k / 12k Hz, Q 1.4, +-12 dB — desktop `voiceProcessor.ts`). */
class MicEq {
    private class Stage(val f: Double) { var b0 = 1.0; var b1 = 0.0; var b2 = 0.0; var a1 = 0.0; var a2 = 0.0; var z1 = 0.0; var z2 = 0.0; var active = false }
    private val stages = FREQS.map { Stage(it) }
    private var rate = 0
    private var gains = FloatArray(5)
    /** True when at least one band is doing something at the current sample rate. */
    val active get() = stages.any { it.active }

    /** The 12 kHz band needs a sample rate above 24 kHz; the phone's capture runs at 16 kHz, so it is inert there. */
    fun configure(rateHz: Int, bandsDb: FloatArray, enabled: Boolean) {
        rate = rateHz; gains = bandsDb.copyOf()
        chat.cipherline.nativeapp.core.ClLog.i("MicEq", "configure rate=$rateHz enabled=$enabled bands=${bandsDb.joinToString()}")
        stages.forEachIndexed { i, s ->
            val db = if (enabled) bandsDb.getOrElse(i) { 0f }.toDouble().coerceIn(-12.0, 12.0) else 0.0
            val usable = abs(db) >= 0.05 && s.f < rateHz * 0.45
            if (usable != s.active || usable) {
                s.active = usable
                if (usable) {
                    val a = 10.0.pow(db / 40.0); val w0 = 2 * PI * s.f / rateHz; val alpha = sin(w0) / (2 * Q)
                    val a0 = 1 + alpha / a
                    s.b0 = (1 + alpha * a) / a0; s.b1 = -2 * cos(w0) / a0; s.b2 = (1 - alpha * a) / a0
                    s.a1 = -2 * cos(w0) / a0; s.a2 = (1 - alpha / a) / a0
                } else { s.z1 = 0.0; s.z2 = 0.0 }
            }
        }
    }

    /** [full] is the largest legal sample (1.0 for +-1.0 floats, 32767 for FloatS16 as LiveKit's capture hook delivers). */
    fun process(fb: java.nio.FloatBuffer, n: Int, full: Float = 1f) {
        for (s in stages) {
            if (!s.active) continue
            for (i in 0 until n) {
                val x = fb.get(i).toDouble()
                val y = s.b0 * x + s.z1
                s.z1 = s.b1 * x - s.a1 * y + s.z2
                s.z2 = s.b2 * x - s.a2 * y
                fb.put(i, y.toFloat().coerceIn(-full, full))
            }
        }
    }

    companion object {
        val FREQS = doubleArrayOf(80.0, 250.0, 1000.0, 4000.0, 12000.0)
        const val Q = 1.4
        val KEYS = listOf("80", "250", "1k", "4k", "12k")
    }
}

/**
 * Port of desktop `receiveLeveler.js` (the "Normalize voice volume" stage): per talker, measure the
 * level of their ACTIVE speech, and slowly move a gain (-24..+6 dB) so everyone lands near the target.
 * It holds in silence (never decays), starts at -3 dB, rises 12 dB/s, falls 36 dB/s, bootstraps 2x.
 */
class ReceiveLeveler {
    var gainDb = INITIAL_GAIN_DB; private set
    private var levelPower = 0.0
    private var activeSec = 0.0
    private var noiseFloorDb = FLOOR_DB
    val levelDb get() = if (levelPower > 0) 10 * log10(levelPower) else Double.NEGATIVE_INFINITY

    fun push(levelDbIn: Double, dtIn: Double): Double {
        if (!(dtIn > 0) || !levelDbIn.isFinite()) return gainDb
        val dt = min(dtIn, 0.5)
        val level = levelDbIn + BIAS_DB
        noiseFloorDb = if (level < noiseFloorDb) noiseFloorDb + (level - noiseFloorDb) * NOISE_FALL_FRACTION else noiseFloorDb + NOISE_RISE_DB_PER_SEC * dt
        if (levelPower > 0) noiseFloorDb = min(noiseFloorDb, 10 * log10(levelPower) - 15)
        noiseFloorDb = noiseFloorDb.coerceIn(-90.0, 0.0)
        val active = level >= max(FLOOR_DB, noiseFloorDb + NOISE_MARGIN_DB)
        if (!active) return gainDb
        activeSec += dt
        val p = 10.0.pow(level / 10)
        val alpha = max(1 - exp(-dt / SMOOTHING_SEC), dt / activeSec)
        levelPower = if (levelPower > 0) levelPower + (p - levelPower) * alpha else p
        if (activeSec < MIN_EVIDENCE_SEC) return gainDb
        val err = TARGET_DB - levelDb
        var desired = 0.0
        if (err > DEADBAND_DB) desired = err - DEADBAND_DB else if (err < -DEADBAND_ABOVE_DB) desired = err + DEADBAND_ABOVE_DB
        desired = desired.coerceIn(MIN_GAIN_DB, MAX_GAIN_DB)
        val mult = if (activeSec < BOOTSTRAP_SEC) BOOTSTRAP_MULT else 1.0
        gainDb = if (desired > gainDb) min(desired, gainDb + RISE_DB_PER_SEC * mult * dt) else max(desired, gainDb - FALL_DB_PER_SEC * mult * dt)
        return gainDb
    }

    companion object {
        // Desktop RX_TARGET_DB: -15 since 2026-11-21 (owner "people are too loud"; the cl-audio engine puts every talker near -18..-19 on the wire), was -11.
        const val TARGET_DB = -15.0; const val DEADBAND_DB = 2.5; const val DEADBAND_ABOVE_DB = 1.0
        const val MIN_GAIN_DB = -24.0; const val MAX_GAIN_DB = 6.0; const val INITIAL_GAIN_DB = -3.0
        const val RISE_DB_PER_SEC = 12.0; const val FALL_DB_PER_SEC = 36.0; const val SMOOTHING_SEC = 1.5
        const val BOOTSTRAP_SEC = 2.0; const val BOOTSTRAP_MULT = 2.0; const val MIN_EVIDENCE_SEC = 0.25
        const val FLOOR_DB = -55.0; const val NOISE_MARGIN_DB = 10.0; const val NOISE_FALL_FRACTION = 0.2
        const val NOISE_RISE_DB_PER_SEC = 0.5; const val BIAS_DB = 1.4
    }
}

/**
 * One remote voice track under analysis: an `AudioTrackSink` that measures its decoded PCM every
 * ~100 ms and feeds the receive leveler, the per-person noise gate and the audio-health numbers.
 * [onChange] asks the session to re-apply volumes (it multiplies [volumeFactor] in).
 */
class RemoteVoiceDsp(val identity: String, private val onChange: () -> Unit) : livekit.org.webrtc.AudioTrackSink {
    val leveler = ReceiveLeveler()
    private val speakingSrc = SpeakingFast.source(identity)
    @Volatile var levelDb = -90.0; private set
    @Volatile var lastDataMs = 0L; private set
    @Volatile var normalize = true
    @Volatile var gateOn = false
    /** Linear factor the controller wants on top of the person's own volume. */
    @Volatile var volumeFactor = 1.0; private set
    @Volatile var gateOpen = true; private set
    private var sumSq = 0.0; private var count = 0; private var winMs = 0.0
    private var noise = -60.0; private var holdMs = 0.0; private var gateGain = 1.0

    override fun onData(audioData: ByteBuffer, bitsPerSample: Int, sampleRate: Int, numberOfChannels: Int, numberOfFrames: Int, absoluteCaptureTimestampMs: Long) {
        if (bitsPerSample != 16 || sampleRate <= 0 || numberOfFrames <= 0) return
        val sb = audioData.duplicate().order(ByteOrder.LITTLE_ENDIAN).asShortBuffer()
        val n = min(sb.remaining(), numberOfFrames * numberOfChannels.coerceAtLeast(1))
        DevPcmDump.write("voice-${identity.take(8)}", audioData, numberOfFrames, numberOfChannels.coerceAtLeast(1), sampleRate)
        var e = 0.0
        for (i in 0 until n) { val v = sb.get(i) / 32768.0; e += v * v }
        sumSq += e
        count += n
        winMs += 1000.0 * numberOfFrames / sampleRate
        lastDataMs = System.currentTimeMillis()
        // speaking-fast: the same decoded samples drive the instant speaking ring (no second analyser, no extra pass over the PCM).
        if (speakingSrc.feedEnergy(e, n, 1000.0 * numberOfFrames / sampleRate)) SpeakingFast.listener?.invoke()
        if (winMs >= 100.0) { window(winMs / 1000.0); sumSq = 0.0; count = 0; winMs = 0.0 }
    }

    private fun window(dt: Double) {
        val rms = if (count > 0) sqrt(sumSq / count) else 0.0
        val db = if (rms <= 1e-9) -90.0 else 20 * log10(rms)
        levelDb = db
        var factor = 1.0
        if (normalize) factor *= 10.0.pow(leveler.push(db, dt) / 20)
        // Per-person noise gate: hold the stream shut while only their background is audible.
        if (gateOn) {
            noise = if (db < noise) noise + (db - noise) * 0.2 else min(noise + 0.5 * dt, db)
            val open = db >= max(-52.0, noise + 10.0)
            if (open) holdMs = 400.0 else holdMs = max(0.0, holdMs - dt * 1000)
            gateOpen = holdMs > 0
            gateGain = if (gateOpen) min(1.0, gateGain + 0.5) else max(0.0, gateGain - 0.34)
            factor *= gateGain
        } else { gateOpen = true; gateGain = 1.0 }
        if (abs(factor - volumeFactor) > 0.01) { volumeFactor = factor; onChange() } else volumeFactor = factor
    }
}

/** Measures a person's screen-share audio as it is delivered (logged once a second as `ShareAudio`; used to verify Screen Audio / Mute Stream). */
class ShareAudioMeter(val identity: String) : livekit.org.webrtc.AudioTrackSink {
    private var sumSq = 0.0; private var count = 0; private var winMs = 0.0
    @Volatile var levelDb = -90.0; private set
    override fun onData(audioData: ByteBuffer, bitsPerSample: Int, sampleRate: Int, numberOfChannels: Int, numberOfFrames: Int, absoluteCaptureTimestampMs: Long) {
        if (bitsPerSample != 16 || sampleRate <= 0 || numberOfFrames <= 0) return
        val sb = audioData.duplicate().order(ByteOrder.LITTLE_ENDIAN).asShortBuffer()
        val n = min(sb.remaining(), numberOfFrames * numberOfChannels.coerceAtLeast(1))
        DevPcmDump.write("share-${identity.take(8)}", audioData, numberOfFrames, numberOfChannels.coerceAtLeast(1), sampleRate)
        for (i in 0 until n) { val v = sb.get(i) / 32768.0; sumSq += v * v }
        count += n; winMs += 1000.0 * numberOfFrames / sampleRate
        if (winMs >= 1000.0) {
            val rms = if (count > 0) sqrt(sumSq / count) else 0.0
            levelDb = if (rms <= 1e-9) -90.0 else 20 * log10(rms)
            chat.cipherline.nativeapp.core.ClLog.i("ShareAudio", "id=$identity level=${"%.1f".format(levelDb)} dB")
            sumSq = 0.0; count = 0; winMs = 0.0
        }
    }
}
