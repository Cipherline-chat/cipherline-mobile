package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.core.ClLog as Log
import io.livekit.android.audio.AudioBufferCallback
import io.livekit.android.audio.MixerAudioBufferCallback
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * MIXED share-audio fallback, done in the right order (owner 2026-11-24: share-screen sound must never go through the phone's voice processing).
 *
 * The old wiring made the playback capture (`ScreenAudioCapturer`) the MIC track's buffer callback: LiveKit hands that callback the raw
 * microphone buffer BEFORE libwebrtc's audio processing and before our capture post-processor, so the shared app's sound was noise-suppressed,
 * levelled (AGC), gated and mic-gained like a voice. Now:
 *  1. [ShareSideCapture] (still the mic track's buffer callback, so it runs once per 10 ms on the record thread) asks the capturer for the playback
 *     PCM and hands it to [ShareMixer]; the microphone buffer is NOT touched.
 *  2. [VoiceProcessor.processAudio] (the capture post-processor = the LAST processing stage: after platform NS / AEC / AGC, after the cl-audio engine,
 *     manual gate and EQ) adds it to the frame that is about to be encoded ([ShareMixer.mix]).
 * So the share sound only ever meets a sum and an int16 limiter; it does not pass the voice gate, AGC, NS or the mic-volume slider. (It is still
 * silent while the mic track is muted: the encoder input of a muted track is silence whatever the post-processor adds; that stays the documented
 * mixed-mode trade-off, which is why viewers of such a share watch it automatically. The helper connection is the mode that has no such coupling.)
 */
interface ShareMixSink {
    /** The shared app's sound: little-endian int16 mono in a direct buffer, [bytes] valid, at [rate] Hz. */
    fun push(buffer: ByteBuffer, bytes: Int, rate: Int)
    /** Add the share sound to the hook frame ([numFloats] FloatS16 floats at [hookRate] Hz). True when something was added. */
    fun mix(buffer: ByteBuffer, numFloats: Int, hookRate: Int): Boolean
}

/** Where the playback PCM comes from: `ScreenAudioCapturer.onBufferRequest` in production, a fake in tests. Null = nothing this time. */
fun interface SharePcmSource {
    fun request(mic: ByteBuffer, audioFormat: Int, channels: Int, rate: Int, bytesRead: Int, captureTimeNs: Long): ByteBuffer?
}

/** Native share mixer (one per share). 60 ms of prime is not needed here: the producer and the hook run in step on the same record thread. */
class ShareMixer private constructor(private val h: Long) : ShareMixSink {
    private val statsBuf = ByteBuffer.allocateDirect(6 * 4).order(ByteOrder.nativeOrder())
    @Volatile private var closed = false
    override fun push(buffer: ByteBuffer, bytes: Int, rate: Int) { if (!closed) AudioEngineJni.nSharePush(h, buffer, bytes, rate) }
    override fun mix(buffer: ByteBuffer, numFloats: Int, hookRate: Int): Boolean = !closed && AudioEngineJni.nShareMix(h, buffer, numFloats, hookRate) == 1
    fun reset() { if (!closed) AudioEngineJni.nShareReset(h) }
    /** pushed, dropped (ring full), mixed frames, underruns, stale dropped, clipped frames. */
    fun stats(): LongArray {
        if (closed) return LongArray(6)
        statsBuf.clear()
        if (AudioEngineJni.nShareStats(h, statsBuf) < 6) return LongArray(6)
        val w = statsBuf.asIntBuffer()
        return LongArray(6) { w.get(it).toLong() and 0xFFFFFFFFL }
    }
    /** Only call after the hook can no longer reach it ([CallAudio.shareMixer] cleared and a hook frame passed): [ShareMixing.stop] does that. */
    fun close() { if (!closed) { closed = true; AudioEngineJni.nShareFree(h) } }

    companion object {
        fun create(primeMs: Int = 0): ShareMixer? {
            if (!AudioEngineJni.loaded) return null
            val h = runCatching { AudioEngineJni.nShareNew(primeMs) }.getOrDefault(0L)
            return if (h != 0L) ShareMixer(h) else null
        }
    }
}

/** The mic track's buffer callback while a mixed share is live: collects the playback PCM on the side and leaves the microphone buffer exactly as it is. */
class ShareSideCapture(private val source: SharePcmSource, private val sink: ShareMixSink) : AudioBufferCallback {
    override fun onBuffer(audioBuffer: ByteBuffer, audioFormat: Int, channelCount: Int, sampleRate: Int, bytesRead: Int, captureTimeNs: Long): Long {
        val pcm = runCatching { source.request(audioBuffer, audioFormat, channelCount, sampleRate, bytesRead, captureTimeNs) }.getOrNull()
        // 16-bit mono only (what the platform recorder gives the mic here); anything else is dropped rather than guessed at
        if (pcm != null && audioFormat == ENCODING_PCM_16BIT && channelCount == 1 && pcm.isDirect) {
            val bytes = pcm.capacity() and 1.inv()
            if (bytes > 0) sink.push(pcm, bytes, sampleRate)
        }
        return captureTimeNs
    }
    private companion object { const val ENCODING_PCM_16BIT = 2 /* android.media.AudioFormat.ENCODING_PCM_16BIT (a constant, so JVM tests need no Android stubs) */ }
}

/** Process-wide hand-over between the share (control thread) and the capture hook ([VoiceProcessor]). */
object ShareMixing {
    private const val TAG = "ShareMix"
    @Volatile var mixer: ShareMixSink? = null
        private set
    private var owned: ShareMixer? = null

    /** Mixed mode starts: the hook begins adding [capturer]'s sound after the voice chain. Returns the mic buffer callback to install. */
    fun start(capturer: io.livekit.android.audio.ScreenAudioCapturer): AudioBufferCallback? {
        val m = ShareMixer.create(0) ?: run { Log.w(TAG, "native share mixer unavailable"); return null }
        stop()
        owned = m
        mixer = m
        Log.i(TAG, "share sound is added after the voice processing")
        return ShareSideCapture({ mic, fmt, ch, rate, bytes, ts -> capturer.onBufferRequest(mic, fmt, ch, rate, bytes, ts)?.byteBuffer }, m)
    }

    /** Debug self-test: install a native mixer without a capturer. */
    internal fun attachForTest(m: ShareMixer) { stop(); owned = m; mixer = m }

    fun stop() {
        val m = owned ?: return
        mixer = null; owned = null
        runCatching { val s = m.stats(); Log.i(TAG, "stopped: pushed=${s[0]} dropped=${s[1]} mixed=${s[2]} underruns=${s[3]} stale=${s[4]} clipped=${s[5]}") }
        // a hook frame may still be inside nShareMix on the audio thread: free a moment later, never under it
        Thread { runCatching { Thread.sleep(300) }; m.close() }.apply { isDaemon = true; name = "share-mix-free" }.start()
    }
}

/**
 * DEV builds only (`BuildConfig.IS_DEV`; a no-op in staging / prod): with the setting `dev.dump_rx_pcm=true` the decoded PCM of every remote voice track and
 * every remote share-audio track is appended to `<cacheDir>/rx-<tag>-<rate>-<channels>.pcm` (raw int16 LE), so a measurement run can pull it and compare
 * spectra / levels (docs/handoff/share-audio-dsp.md). Capped at ~25 s per file.
 */
object DevPcmDump {
    @Volatile var dir: java.io.File? = null
    private val files = java.util.concurrent.ConcurrentHashMap<String, java.io.FileOutputStream>()
    private val written = java.util.concurrent.ConcurrentHashMap<String, Long>()
    @Volatile private var on = false
    @Volatile private var checkedAt = 0L

    fun write(tag: String, data: ByteBuffer, numFrames: Int, channels: Int, rate: Int) {
        if (!chat.cipherline.nativeapp.BuildConfig.IS_DEV) return
        val now = System.currentTimeMillis()
        if (now - checkedAt > 1000) { checkedAt = now; on = MainSafeSettings.get("dev.dump_rx_pcm") == "true" }
        val d = dir ?: return
        if (!on) return
        val key = "$tag-$rate-$channels"
        val bytes = numFrames * channels * 2
        if ((written[key] ?: 0L) > 25L * rate * channels * 2) return
        val f = files.getOrPut(key) { java.io.FileOutputStream(java.io.File(d, "rx-$key.pcm")) }
        val b = ByteArray(bytes); val dup = data.duplicate(); dup.position(0); dup.get(b, 0, minOf(bytes, dup.remaining()))
        f.write(b); written[key] = (written[key] ?: 0L) + bytes
    }
}
