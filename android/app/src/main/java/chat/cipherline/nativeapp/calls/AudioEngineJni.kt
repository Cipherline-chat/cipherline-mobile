package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.core.ClLog as Log
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * JNI bridge to the shared Rust call-audio engine (`core/cl-audio` via `core/cl-audio-ffi`, linked into `libcl_ffi.so`).
 * Deliberately NOT UniFFI: the capture hook runs every 10 ms on a platform audio thread and UniFFI would allocate and
 * copy per call. These are plain static natives that work in place on the direct buffer LiveKit hands the hook.
 */
object AudioEngineJni {
    /** False when the library could not be loaded (the app then runs the legacy path; nothing else breaks). */
    val loaded: Boolean = try { System.loadLibrary("cl_ffi"); true } catch (t: Throwable) { Log.e("AudioEngine", "cl_ffi not loadable: $t"); false }

    @JvmStatic external fun nCreate(sampleRate: Int): Long
    @JvmStatic external fun nFree(h: Long)
    /** Process [numFloats] floats of the direct [buffer] in place. [scaleS16] != 0: samples are FloatS16 (+-32768). Returns 0 or a bypass code. */
    @JvmStatic external fun nProcess(h: Long, buffer: ByteBuffer, numFloats: Int, scaleS16: Int): Int
    @JvmStatic external fun nNoteBypass(h: Long, reason: Int)
    @JvmStatic external fun nSetSettings(h: Long, noise: Int, autoGain: Int, manualGainDb: Float, originalSound: Int): Int
    /** Make a hook that runs at [rate] Hz (16 / 24 / 32 kHz) processable: resampled to 48 kHz and back in place. Allocates: control thread. */
    @JvmStatic external fun nPrepareRate(h: Long, rate: Int): Int
    /** Manual noise gate (desktop `voiceGateManual` / `voiceGateManualDb`). */
    /** Debug self-test only: the synthetic test voice is not speech to the detector. */
    @JvmStatic external fun nTestAssumeSpeech(on: Int)
    @JvmStatic external fun nSetGate(h: Long, enabled: Int, thresholdDb: Float)
    @JvmStatic external fun nGateOpen(h: Long): Int
    /** Delay (samples at 48 kHz) a Strong call adds on top of Light. */
    @JvmStatic external fun nStrongDelaySamples(): Int
    @JvmStatic external fun nDeviceChanged(h: Long, hasGain: Int, gainDb: Float)
    @JvmStatic external fun nSetInitialGain(h: Long, db: Float)
    @JvmStatic external fun nDeviceGain(h: Long): Float
    @JvmStatic external fun nLevelDb(h: Long): Float
    @JvmStatic external fun nGainDbFromPercent(pct: Float): Float
    @JvmStatic external fun nStats(h: Long, out: ByteBuffer): Int

    // Share sound added after the voice processing (core/cl-audio-ffi/src/share_mix.rs); see ShareMixer.
    @JvmStatic external fun nShareNew(primeMs: Int): Long
    @JvmStatic external fun nShareFree(h: Long)
    /** [buffer]: direct ByteBuffer of little-endian int16 mono PCM; [bytes] valid bytes at [rate] Hz. */
    @JvmStatic external fun nSharePush(h: Long, buffer: ByteBuffer, bytes: Int, rate: Int)
    /** Add the share sound to the hook's FloatS16 frame in place; 1 = added, 0 = frame untouched. */
    @JvmStatic external fun nShareMix(h: Long, buffer: ByteBuffer, numFloats: Int, hookRate: Int): Int
    @JvmStatic external fun nShareReset(h: Long)
    @JvmStatic external fun nShareStats(h: Long, out: ByteBuffer): Int
}

/** Snapshot of `cla_stats` (see core/cl-audio-ffi/src/lib.rs for the word layout). */
data class AudioEngineStats(
    val frames: Long, val badSamples: Long, val clamped: Long, val resets: Long, val idleFrames: Long, val inputClips: Long,
    val mutedAtDevice: Boolean, val effectiveNoise: Int, val inputLevelDb: Float, val deviceGainDb: Float, val speechProb: Float,
    val delaySamples: Int, val processed: Long, val bypassArgs: Long, val bypassRate: Long, val bypassBusy: Long, val bypassFailed: Long,
    val panics: Long, val failed: Boolean, val outLevelDb: Float,
    /** 0 off, 1 warming, 2 on, 3 paused (Light plays), 4 failed. */
    val strongState: Int = 0, val strongNative: Long = 0, val strongLight: Long = 0, val strongLate: Long = 0, val strongPauses: Int = 0,
    val gateOpen: Boolean = true, val gateOn: Boolean = false, val totalDelaySamples: Int = 0,
)

/** One native engine context (48 kHz input). Thread rules: [process] only from the audio thread; everything else from any thread. */
class AudioEngine private constructor(private val h: Long) {
    private val statsBuf = ByteBuffer.allocateDirect(28 * 4).order(ByteOrder.nativeOrder())

    fun process(buffer: ByteBuffer, numFloats: Int, scaleS16: Boolean = true): Int = AudioEngineJni.nProcess(h, buffer, numFloats, if (scaleS16) 1 else 0)
    /** The hook skipped the engine (reason 2 = hook rate is not 48 kHz). */
    fun noteBypass(reason: Int) = AudioEngineJni.nNoteBypass(h, reason)
    /** noise: 0 off, 1 light, 2 strong (worker thread + Light fallback, core/cl-audio-ffi/src/strong.rs). Takes a few ms (chain rebuild; learned gain is kept). */
    fun setSettings(noise: Int, autoGain: Boolean, manualGainDb: Float, originalSound: Boolean = false): Boolean =
        AudioEngineJni.nSetSettings(h, noise, if (autoGain) 1 else 0, manualGainDb, if (originalSound) 1 else 0) == 1
    /** The hook runs at [rate] Hz instead of 48 kHz: build the resamplers (control thread, before the first frame of that rate). */
    fun prepareRate(rate: Int): Boolean = AudioEngineJni.nPrepareRate(h, rate) == 1
    /** Manual noise gate: silences the output while the raw mic level is under [thresholdDb] (dBFS); [enabled] false removes it. */
    fun setGate(enabled: Boolean, thresholdDb: Float) = AudioEngineJni.nSetGate(h, if (enabled) 1 else 0, thresholdDb)
    /** False while the gate holds the output silent (true when off). Lock-free. */
    fun gateOpen(): Boolean = AudioEngineJni.nGateOpen(h) != 0
    fun deviceChanged(gainDb: Float?) = AudioEngineJni.nDeviceChanged(h, if (gainDb != null) 1 else 0, gainDb ?: 0f)
    fun setInitialGain(db: Float) = AudioEngineJni.nSetInitialGain(h, db)
    fun deviceGainDb(): Float = AudioEngineJni.nDeviceGain(h)
    /** Output level of the latest processed 10 ms block, dBFS (-120 = silence). Lock-free. */
    fun levelDb(): Float = AudioEngineJni.nLevelDb(h)
    fun stats(): AudioEngineStats {
        statsBuf.clear()
        if (AudioEngineJni.nStats(h, statsBuf) < 28) error("stats unavailable")
        val w = statsBuf.asIntBuffer()
        fun u(i: Int) = w.get(i).toLong() and 0xFFFFFFFFL
        fun f(i: Int) = java.lang.Float.intBitsToFloat(w.get(i))
        return AudioEngineStats(u(0), u(1), u(2), u(3), u(4), u(5), u(6) != 0L, u(7).toInt(), f(8), f(9), f(10), u(11).toInt(), u(12), u(13), u(14), u(15), u(16), u(17), u(18) != 0L, f(19),
            u(20).toInt(), u(21), u(22), u(23), u(24).toInt(), u(25) != 0L, u(26) != 0L, u(27).toInt())
    }
    fun close() = AudioEngineJni.nFree(h)

    companion object {
        /** Null when the native library or the engine is unavailable. Allocates and warms the models up: not on the audio thread. */
        fun create(sampleRate: Int = 48_000): AudioEngine? {
            if (!AudioEngineJni.loaded) return null
            val h = runCatching { AudioEngineJni.nCreate(sampleRate) }.getOrDefault(0L)
            return if (h != 0L) AudioEngine(h) else null
        }
        /** Delay a Strong call adds, ms (the engine's 64 ms look-ahead plus the hand-off frames). */
        fun strongDelaySamples(): Int = 3072 + 3 * 480 // the engine's 3072 + 3 hand-off frames; core/cl-audio-ffi `cla_strong_delay_samples()` says the same (tested there)
        /** Desktop's mic slider law (apps/desktop/src/utils/micGainLaw.ts): gain = (percent / 100) ^ 1.25, in dB, clamped to the engine's +-40 dB. The same formula as `gain_db_from_percent` in core/cl-audio-ffi (tested there). */
        fun gainDbFromPercent(pct: Float): Float = if (!pct.isFinite()) 0f else if (pct <= 0f) -40f else (25.0 * Math.log10(pct / 100.0)).toFloat().coerceIn(-40f, 40f)
    }
}
