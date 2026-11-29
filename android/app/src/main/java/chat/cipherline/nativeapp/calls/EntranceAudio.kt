package chat.cipherline.nativeapp.calls

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaCodecList
import android.media.MediaDataSource
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import chat.cipherline.nativeapp.core.ClLog as Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * The platform half of custom entrance sounds (desktop `browser.ts`): decode any picked file to mono PCM,
 * encode a levelled clip to raw Opus packets (the core muxes them into WebM, byte-for-byte desktop's file),
 * decode a WebM back for playback, and play PCM through the call route. Everything that decides levels,
 * limits and wire formats lives in the Rust core (`cl_sync::entrance_sound`).
 */
object EntranceAudio {
    private const val TAG = "EntranceAudio"
    private const val TIMEOUT_US = 10_000L

    /** Decoded mono PCM, 16-bit, at the source's own rate (the core resamples the chosen window). */
    class Pcm(val samples: ShortArray, val rate: Int) {
        val seconds get() = samples.size.toDouble() / rate
    }

    class Failure(val code: String) : Exception(code)

    // ── decode ────────────────────────────────────────────────────────────────────────────────────

    /** Decode a picked file in full, downmixed to mono. Throws [Failure] (`too_long`, `empty`, anything else = unreadable). */
    suspend fun decodeUri(context: Context, uri: Uri, maxSeconds: Double): Pcm = withContext(Dispatchers.IO) {
        val ex = MediaExtractor()
        try {
            ex.setDataSource(context.applicationContext, uri, null)
            decode(ex, maxSeconds)
        } catch (f: Failure) { throw f } catch (e: Exception) { Log.w(TAG, "decode failed", e); throw Failure("unreadable") } finally { runCatching { ex.release() } }
    }

    /** Decode in-memory sound bytes (a WebM from the core or a peer). Null when it does not decode. */
    fun decodeBytes(bytes: ByteArray, maxSeconds: Double = 30.0): Pcm? {
        val ex = MediaExtractor()
        return try {
            ex.setDataSource(object : MediaDataSource() {
                override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
                    if (position >= bytes.size) return -1
                    val n = minOf(size, bytes.size - position.toInt())
                    System.arraycopy(bytes, position.toInt(), buffer, offset, n); return n
                }
                override fun getSize() = bytes.size.toLong()
                override fun close() {}
            })
            decode(ex, maxSeconds)
        } catch (e: Exception) { Log.w(TAG, "decodeBytes failed: ${e.message}"); null } finally { runCatching { ex.release() } }
    }

    private fun decode(ex: MediaExtractor, maxSeconds: Double): Pcm {
        var track = -1
        var fmt: MediaFormat? = null
        for (i in 0 until ex.trackCount) {
            val f = ex.getTrackFormat(i)
            if (f.getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true) { track = i; fmt = f; break }
        }
        if (track < 0 || fmt == null) throw Failure("unreadable")
        if (fmt.containsKey(MediaFormat.KEY_DURATION) && fmt.getLong(MediaFormat.KEY_DURATION) / 1e6 > maxSeconds) throw Failure("too_long")
        ex.selectTrack(track)
        val codec = MediaCodec.createDecoderByType(fmt.getString(MediaFormat.KEY_MIME)!!)
        var out = ShortArray(48_000 * 4)
        var n = 0
        var rate = if (fmt.containsKey(MediaFormat.KEY_SAMPLE_RATE)) fmt.getInteger(MediaFormat.KEY_SAMPLE_RATE) else 48_000
        var ch = if (fmt.containsKey(MediaFormat.KEY_CHANNEL_COUNT)) fmt.getInteger(MediaFormat.KEY_CHANNEL_COUNT) else 1
        var float = false
        try {
            codec.configure(fmt, null, null, 0); codec.start()
            val info = MediaCodec.BufferInfo()
            var inputDone = false; var outputDone = false
            while (!outputDone) {
                if (!inputDone) {
                    val i = codec.dequeueInputBuffer(TIMEOUT_US)
                    if (i >= 0) {
                        val buf = codec.getInputBuffer(i)!!
                        val sz = ex.readSampleData(buf, 0)
                        if (sz < 0) { codec.queueInputBuffer(i, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM); inputDone = true }
                        else { codec.queueInputBuffer(i, 0, sz, ex.sampleTime, 0); ex.advance() }
                    }
                }
                val o = codec.dequeueOutputBuffer(info, TIMEOUT_US)
                when {
                    o == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        val of = codec.outputFormat
                        if (of.containsKey(MediaFormat.KEY_SAMPLE_RATE)) rate = of.getInteger(MediaFormat.KEY_SAMPLE_RATE)
                        if (of.containsKey(MediaFormat.KEY_CHANNEL_COUNT)) ch = of.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                        float = of.containsKey(MediaFormat.KEY_PCM_ENCODING) && of.getInteger(MediaFormat.KEY_PCM_ENCODING) == AudioFormat.ENCODING_PCM_FLOAT
                    }
                    o >= 0 -> {
                        if (info.size > 0) {
                            val bb = codec.getOutputBuffer(o)!!.order(ByteOrder.nativeOrder())
                            bb.position(info.offset); bb.limit(info.offset + info.size)
                            val frames = info.size / ((if (float) 4 else 2) * ch.coerceAtLeast(1))
                            if (n + frames > out.size) out = out.copyOf(maxOf(out.size * 2, n + frames))
                            for (f in 0 until frames) {
                                var acc = 0f
                                for (c in 0 until ch) acc += if (float) bb.float * 32767f else bb.short.toFloat()
                                out[n++] = (acc / ch).toInt().coerceIn(-32768, 32767).toShort()
                            }
                            if (n.toDouble() / rate > maxSeconds) throw Failure("too_long")
                        }
                        codec.releaseOutputBuffer(o, false)
                        if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) outputDone = true
                    }
                }
            }
        } finally { runCatching { codec.stop() }; runCatching { codec.release() } }
        if (n == 0) throw Failure("empty")
        return Pcm(out.copyOf(n), rate)
    }

    // ── encode ────────────────────────────────────────────────────────────────────────────────────

    class Encoded(val packets: List<ByteArray>, val timestampsUs: List<Long>, val opusHead: ByteArray?)

    /** True when this device has an Opus encoder (MediaCodec `audio/opus`, Android 10+). */
    fun canEncodeOpus(): Boolean = runCatching {
        MediaCodecList(MediaCodecList.REGULAR_CODECS).findEncoderForFormat(MediaFormat.createAudioFormat("audio/opus", 48_000, 1)) != null
    }.getOrDefault(false)

    /** Mono 48 kHz s16le [pcm] -> raw Opus packets at [bitrate]. Null when this device cannot encode. */
    suspend fun encodeOpus(pcm: ByteArray, bitrate: Int): Encoded? = withContext(Dispatchers.Default) {
        if (!canEncodeOpus()) return@withContext null
        val fmt = MediaFormat.createAudioFormat("audio/opus", 48_000, 1).apply {
            setInteger(MediaFormat.KEY_BIT_RATE, bitrate)
            setInteger(MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
        }
        val codec = MediaCodec.createEncoderByType("audio/opus")
        val packets = ArrayList<ByteArray>(); val stamps = ArrayList<Long>()
        var head: ByteArray? = null
        fun takeHead(b: ByteArray?) { if (b != null && head == null && b.size >= 19 && String(b, 0, 8, Charsets.US_ASCII) == "OpusHead") head = b.copyOf() }
        try {
            codec.configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE); codec.start()
            val info = MediaCodec.BufferInfo()
            var pos = 0; var inputDone = false; var done = false
            var fed = 0L
            while (!done) {
                if (!inputDone) {
                    val i = codec.dequeueInputBuffer(TIMEOUT_US)
                    if (i >= 0) {
                        val buf = codec.getInputBuffer(i)!!
                        buf.clear()
                        val n = minOf(buf.remaining(), pcm.size - pos) and -2
                        if (n <= 0) { codec.queueInputBuffer(i, 0, 0, fed * 1_000_000L / 48_000, MediaCodec.BUFFER_FLAG_END_OF_STREAM); inputDone = true }
                        else { buf.put(pcm, pos, n); codec.queueInputBuffer(i, 0, n, fed * 1_000_000L / 48_000, 0); pos += n; fed += n / 2 }
                    }
                }
                val o = codec.dequeueOutputBuffer(info, TIMEOUT_US)
                when {
                    o == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> codec.outputFormat.getByteBuffer("csd-0")?.let { bb -> takeHead(ByteArray(bb.remaining()).also { bb.duplicate().get(it) }) }
                    o >= 0 -> {
                        val bb = codec.getOutputBuffer(o)!!
                        val data = ByteArray(info.size).also { bb.position(info.offset); bb.get(it) }
                        if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) takeHead(data)
                        else if (info.size > 0) { packets.add(data); stamps.add(info.presentationTimeUs) }
                        codec.releaseOutputBuffer(o, false)
                        if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) done = true
                    }
                }
            }
        } catch (e: Exception) { Log.w(TAG, "encode failed", e); return@withContext null }
        finally { runCatching { codec.stop() }; runCatching { codec.release() } }
        if (packets.isEmpty()) null else Encoded(packets, stamps, head)
    }

    // ── helpers ───────────────────────────────────────────────────────────────────────────────────

    fun toBytes(s: ShortArray, from: Int = 0, to: Int = s.size): ByteArray {
        val bb = ByteBuffer.allocate((to - from) * 2).order(ByteOrder.LITTLE_ENDIAN)
        for (i in from until to) bb.putShort(s[i])
        return bb.array()
    }

    fun fromBytes(b: ByteArray): ShortArray {
        val bb = ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN)
        return ShortArray(b.size / 2) { bb.short }
    }

    /** `buckets` peak magnitudes 0..1 across [pcm], scaled to its own loudest point (a quiet file still draws a readable strip). */
    fun waveform(pcm: ShortArray, buckets: Int): FloatArray {
        val out = FloatArray(buckets)
        val per = pcm.size.toDouble() / buckets
        var top = 0f
        for (b in 0 until buckets) {
            val from = (b * per).toInt(); val to = maxOf(from + 1, ((b + 1) * per).toInt())
            var m = 0
            for (i in from until minOf(to, pcm.size)) { val a = Math.abs(pcm[i].toInt()); if (a > m) m = a }
            out[b] = m / 32768f; if (out[b] > top) top = out[b]
        }
        if (top > 0f) for (i in out.indices) out[i] /= top
        return out
    }

    // ── play ──────────────────────────────────────────────────────────────────────────────────────

    /** Play mono [pcm] through the call route at [volume] (0..1); the track frees itself when done. */
    fun play(pcm: ShortArray, rate: Int, volume: Float, tag: String) {
        val track = AudioTrack.Builder()
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build())
            .setAudioFormat(AudioFormat.Builder().setSampleRate(rate).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
            .setBufferSizeInBytes(pcm.size * 2).setTransferMode(AudioTrack.MODE_STATIC).build()
        track.write(pcm, 0, pcm.size)
        track.setVolume(volume)
        track.setNotificationMarkerPosition(pcm.size)
        track.setPlaybackPositionUpdateListener(object : AudioTrack.OnPlaybackPositionUpdateListener {
            override fun onMarkerReached(t: AudioTrack) { t.release() }
            override fun onPeriodicNotification(t: AudioTrack) {}
        })
        track.play()
        Log.i("EntranceSounds", "play:$tag@${"%.2f".format(volume)}")
    }
}
