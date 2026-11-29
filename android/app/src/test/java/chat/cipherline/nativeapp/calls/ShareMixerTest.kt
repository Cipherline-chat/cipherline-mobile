package chat.cipherline.nativeapp.calls

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * The mixed share-audio path hands the shared app's sound to the capture post-processor instead of summing it into the microphone buffer
 * (so it never meets noise suppression / AGC / the gate). These pin the Kotlin glue; the native mixer and the engine order are proven in
 * core/cl-audio-ffi/tests/share_order.rs, and the real VoiceProcessor + JNI order on a device by AudioSelfTest.
 */
class ShareMixerTest {
    private class RecordingSink : ShareMixSink {
        val pushed = ArrayList<Triple<ByteArray, Int, Int>>()
        override fun push(buffer: ByteBuffer, bytes: Int, rate: Int) { val b = ByteArray(bytes); buffer.duplicate().also { it.position(0) }.get(b); pushed.add(Triple(b, bytes, rate)) }
        override fun mix(buffer: ByteBuffer, numFloats: Int, hookRate: Int) = false
    }

    private fun direct(vararg v: Short): ByteBuffer { val b = ByteBuffer.allocateDirect(v.size * 2).order(ByteOrder.LITTLE_ENDIAN); v.forEach { b.putShort(it) }; b.rewind(); return b }

    @Test fun theMicrophoneBufferIsLeftExactlyAsItWasAndThePlaybackPcmGoesToTheSink() {
        val mic = direct(100, -200, 300, -400)
        val before = ByteArray(8).also { mic.duplicate().get(it) }
        val share = direct(1000, 2000, -3000, 4000)
        val sink = RecordingSink()
        val cb = ShareSideCapture({ _, _, _, _, _, _ -> share }, sink)
        val ts = cb.onBuffer(mic, 2, 1, 48_000, 8, 12345L)
        assertEquals(12345L, ts)
        val after = ByteArray(8).also { mic.duplicate().get(it) }
        assertArrayEquals("the mixed share must not touch the mic buffer", before, after)
        assertEquals(1, sink.pushed.size)
        assertEquals(48_000, sink.pushed[0].third)
        assertEquals(8, sink.pushed[0].second)
        val got = ByteBuffer.wrap(sink.pushed[0].first).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(listOf<Short>(1000, 2000, -3000, 4000), List(4) { got.short })
    }

    @Test fun nothingFromTheCapturerPushesNothingAndNeverThrows() {
        val sink = RecordingSink()
        ShareSideCapture({ _, _, _, _, _, _ -> null }, sink).onBuffer(direct(1, 2), 2, 1, 48_000, 4, 1L)
        ShareSideCapture({ _, _, _, _, _, _ -> error("capturer failed") }, sink).onBuffer(direct(1, 2), 2, 1, 48_000, 4, 1L)
        assertTrue(sink.pushed.isEmpty())
    }

    @Test fun anythingButMono16BitIsDroppedNotGuessedAt() {
        val sink = RecordingSink()
        val src = SharePcmSource { _, _, _, _, _, _ -> direct(1, 2, 3, 4) }
        ShareSideCapture(src, sink).onBuffer(direct(1, 2), 2, 2, 48_000, 4, 1L) // stereo
        ShareSideCapture(src, sink).onBuffer(direct(1, 2), 4, 1, 48_000, 4, 1L) // float
        assertTrue(sink.pushed.isEmpty())
    }

    @Test fun anOddByteCountIsRoundedDownToWholeSamples() {
        val sink = RecordingSink()
        ShareSideCapture({ _, _, _, _, _, _ -> ByteBuffer.allocateDirect(7) }, sink).onBuffer(direct(1, 2), 2, 1, 44_100, 4, 1L)
        assertEquals(6, sink.pushed.single().second)
        assertEquals(44_100, sink.pushed.single().third)
    }
}
