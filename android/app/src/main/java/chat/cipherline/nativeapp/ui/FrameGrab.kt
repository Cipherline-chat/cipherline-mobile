package chat.cipherline.nativeapp.ui

import android.graphics.Bitmap
import android.media.MediaDataSource
import android.media.MediaMetadataRetriever
import android.os.Build
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.IOException
import java.nio.ByteBuffer

// A real frame of a video as a link preview's picture (desktop `src/utils/linkEmbeds/frameGrab.ts`; docs/handoff/embeds-send.md round 3).
//
// The platform decoder (MediaMetadataRetriever) is fed ONLY by bytes the core's guarded fetch returned: its data source below answers every read
// through `linkGrabRead` (the same SSRF-checked, address-pinned, cookie-less, Range-based client the phone's own video player uses, under a 24 MiB
// byte budget and a request cap). The decoder is never handed a URL, so it cannot connect anywhere, follow a redirect, send a cookie or read a
// local file. Memory is bounded twice: frames are decoded already scaled to at most `maxFrameEdge` on a side (the core refuses anything bigger),
// and the data source keeps at most 8 blocks of 512 KiB.
//
// The core owns every decision (which video, which moments, which frame is best, whether it is flat, the re-encode); this file only decodes.
// Fail closed: below API 27 there is no scaled frame call, so no frame is taken (the card keeps its designed picture).
internal object FrameGrab {
    private const val BLOCK = 512 * 1024
    private const val KEEP = 8

    /** A random-access source whose bytes come only from the core. Reads are block-aligned and cached so a decoder's small reads cost few requests. */
    private class CoreSource(val token: String, private val total: Long) : MediaDataSource() {
        private val blocks = object : LinkedHashMap<Long, ByteArray>(16, 0.75f, true) {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Long, ByteArray>?): Boolean = size > KEEP
        }

        override fun getSize(): Long = total

        @Synchronized
        override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
            if (position < 0 || position >= total) return -1
            var done = 0
            var pos = position
            while (done < size && pos < total) {
                val idx = pos / BLOCK
                val block = blocks[idx] ?: fetch(idx * BLOCK).also { blocks[idx] = it }
                val inBlock = (pos - idx * BLOCK).toInt()
                if (inBlock >= block.size) break
                val n = minOf(size - done, block.size - inBlock)
                System.arraycopy(block, inBlock, buffer, offset + done, n)
                done += n
                pos += n
            }
            return if (done == 0) -1 else done
        }

        private fun fetch(offset: Long): ByteArray {
            val want = minOf(BLOCK.toLong(), total - offset).toInt()
            return try {
                runBlocking(Dispatchers.IO) { Core.engine.linkGrabRead(token, offset.toULong(), want.toUInt()) }
            } catch (e: Exception) { throw IOException("refused") }
        }

        override fun close() { synchronized(this) { blocks.clear() } }
    }

    /** Decode the frames of one grab ticket and hand them to the core. Never throws; the caller aborts the ticket when this returns false. */
    suspend fun take(token: String, size: Long): Boolean {
        if (Build.VERSION.SDK_INT < 27) return false
        val limits = Core.engine.linkGrabLimits()
        val ok = withTimeoutOrNull(limits.timeoutMs.toLong() + 2000) { withContext(Dispatchers.IO) { decode(token, size, limits.maxFrameEdge.toInt()) } }
        return ok == true
    }

    private fun decode(token: String, size: Long, maxEdge: Int): Boolean {
        val source = CoreSource(token, size)
        val r = MediaMetadataRetriever()
        try {
            r.setDataSource(source)
            if (r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_HAS_VIDEO) == null) return false
            var vw = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)?.toIntOrNull() ?: return false
            var vh = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)?.toIntOrNull() ?: return false
            val rot = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION)?.toIntOrNull() ?: 0
            if (rot == 90 || rot == 270) { val t = vw; vw = vh; vh = t }
            if (vw <= 0 || vh <= 0) return false
            val durationS = (r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull() ?: 0L) / 1000.0
            val k = minOf(1.0, maxEdge.toDouble() / maxOf(vw, vh))
            val dw = maxOf(1, (vw * k).toInt())
            val dh = maxOf(1, (vh * k).toInt())
            val times = Core.engine.linkGrabSampleTimes(durationS)
            for (t in times) {
                if (Core.engine.linkGrabCancelled(token)) return false
                val bmp = r.getScaledFrameAtTime((t * 1_000_000).toLong(), MediaMetadataRetriever.OPTION_CLOSEST, dw, dh) ?: continue
                val more = try { offer(token, t, bmp) } finally { bmp.recycle() }
                if (!more) break
            }
            val result = runBlocking { Core.engine.linkGrabFinish(token, vw.toUInt(), vh.toUInt(), durationS) }
            return result == "ok"
        } catch (e: Exception) {
            return false
        } finally {
            runCatching { r.release() }
            runCatching { source.close() }
        }
    }

    private fun offer(token: String, at: Double, bmp: Bitmap): Boolean {
        val argb = if (bmp.config == Bitmap.Config.ARGB_8888) bmp else bmp.copy(Bitmap.Config.ARGB_8888, false) ?: return true
        val buf = ByteBuffer.allocate(argb.width * argb.height * 4)
        argb.copyPixelsToBuffer(buf)
        if (argb !== bmp) argb.recycle()
        return Core.engine.linkGrabOffer(token, at, argb.width.toUInt(), argb.height.toUInt(), buf.array())
    }
}
