package chat.cipherline.nativeapp.core

import android.graphics.Bitmap

/**
 * speed round (Android lane): the platform half of the core's encrypted picture thumbnails (`media_thumb_get/put`, `avatar_thumbs`, lane C).
 * The core stores a small downsample as ciphertext under the picture's own file key; a hit means a list row draws from ~10-100 KB instead of
 * fetching, decrypting and decoding the whole picture. Everything here is a SQLite read + a small file read: CALL FROM A WORKER, never main.
 * Nothing is stored in the clear: the bytes this hands the core are encrypted by the core before they touch disk.
 */
object Thumbs {
    private val BUCKETS = intArrayOf(128, 256, 384, 512, 768, 1024)
    /** The stored size (longest side) a request for [px] is served from: the core rounds up to these; ask for exactly one. */
    fun bucket(px: Int): Int = BUCKETS.firstOrNull { it >= px } ?: BUCKETS.last()
    private const val MAX_BYTES = 700 * 1024

    /** The stored thumbnail of message [messageId]'s picture decoded at about [wantPx], or null (draw from `fetchMedia`, then [keep]). */
    fun image(messageId: String, wantPx: Int): Bitmap? {
        val px = bucket(wantPx)
        val bytes = runCatching { Core.engine.mediaThumbGet(messageId, px.toUInt()) }.getOrNull() ?: return null
        return ImageGuard.decode(bytes, px)
    }

    /** Hand a decoded picture back as the thumbnail (JPEG, or PNG when it has transparency). A no-op for anything implausible. */
    fun keep(messageId: String, wantPx: Int, bmp: Bitmap) {
        val bytes = encode(bmp, bucket(wantPx)) ?: return
        runCatching { Core.engine.mediaThumbPut(messageId, bucket(wantPx).toUInt(), bytes) }
    }

    /** JPEG q82 (PNG if alpha) of [bmp] scaled so its longest side is at most [px]; null when too big to be a plausible thumbnail. */
    fun encode(bmp: Bitmap, px: Int): ByteArray? = runCatching {
        val longest = maxOf(bmp.width, bmp.height)
        val src = if (longest > px) { val s = px.toFloat() / longest; Bitmap.createScaledBitmap(bmp, (bmp.width * s).toInt().coerceAtLeast(1), (bmp.height * s).toInt().coerceAtLeast(1), true) } else bmp
        val out = java.io.ByteArrayOutputStream(32 * 1024)
        val alpha = src.hasAlpha()
        src.compress(if (alpha) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG, 82, out)
        if (src !== bmp) src.recycle()
        out.toByteArray().takeIf { it.size in 1..MAX_BYTES }
    }.getOrNull()

    /** One display-size pixel target for an inline picture (320 dp, the box it is drawn in). */
    fun inlinePx(density: Float): Int = (320f * density).toInt()
}
