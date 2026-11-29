package chat.cipherline.nativeapp.core

import android.graphics.Bitmap
import android.graphics.BitmapFactory

/**
 * Every decode of bytes a PEER controls (avatars, banners, link-card images, emoji, attachment pictures) goes
 * through here (security review M-4). A few hundred bytes can declare a 60000 x 60000 picture; decoding that
 * unbounded asks for gigabytes, which kills the process (or, in the FCM wake thread, the notification).
 *
 * Two layers: (1) the declared size is read straight from the header in pure Kotlin ([dimensions]) and an
 * absurd size is refused before any native decoder runs; (2) a legal-but-big picture is decoded with
 * `inSampleSize` so the result never exceeds [maxSide] on a side, a hard pixel cap, and an OutOfMemoryError
 * is caught and becomes "no picture".
 */
object ImageGuard {
    /** A side longer than this is not a picture we will ever show (the largest legitimate upload is far below it). */
    const val MAX_SIDE = 16_384
    /** Declared pixels above this are refused outright (16384 x 6000 ~ 98 MP; a 48 MP phone photo passes). */
    const val MAX_PIXELS = 100_000_000L
    /** Pixels we will actually allocate for a result (4 bytes each): 16 MP = 64 MB, and only if a caller asks for it. */
    const val MAX_DECODED_PIXELS = 16_000_000L

    /** Width x height declared by the header of a PNG / JPEG / GIF / WebP, or null when it is none of those or truncated. */
    fun dimensions(b: ByteArray): Pair<Int, Int>? {
        fun u8(i: Int) = b[i].toInt() and 0xFF
        fun be16(i: Int) = (u8(i) shl 8) or u8(i + 1)
        fun be32(i: Int): Long = (u8(i).toLong() shl 24) or (u8(i + 1).toLong() shl 16) or (u8(i + 2).toLong() shl 8) or u8(i + 3).toLong()
        fun le16(i: Int) = u8(i) or (u8(i + 1) shl 8)
        fun le24(i: Int) = u8(i) or (u8(i + 1) shl 8) or (u8(i + 2) shl 16)
        fun clamp(v: Long): Int = if (v > Int.MAX_VALUE) Int.MAX_VALUE else v.toInt()
        // PNG: signature, then IHDR (width, height as big-endian u32 at 16 and 20).
        if (b.size >= 24 && u8(0) == 0x89 && b[1] == 'P'.code.toByte() && b[2] == 'N'.code.toByte() && b[3] == 'G'.code.toByte()) return clamp(be32(16)) to clamp(be32(20))
        // GIF: "GIF8" then little-endian u16 width, height at 6 and 8.
        if (b.size >= 10 && b[0] == 'G'.code.toByte() && b[1] == 'I'.code.toByte() && b[2] == 'F'.code.toByte() && b[3] == '8'.code.toByte()) return le16(6) to le16(8)
        // JPEG: walk the markers to the first start-of-frame (SOF0-3, 5-7, 9-11, 13-15).
        if (b.size >= 4 && u8(0) == 0xFF && u8(1) == 0xD8) {
            var i = 2
            while (i + 9 < b.size) {
                if (u8(i) != 0xFF) { i++; continue }
                val m = u8(i + 1)
                if (m == 0xFF) { i++; continue }
                if (m == 0xD8 || m == 0x01 || m in 0xD0..0xD7) { i += 2; continue }
                val len = be16(i + 2)
                if (m in 0xC0..0xCF && m != 0xC4 && m != 0xC8 && m != 0xCC) return be16(i + 7) to be16(i + 5)
                if (len < 2) return null
                i += 2 + len
            }
            return null
        }
        // WebP: RIFF....WEBP, then VP8 (lossy), VP8L (lossless) or VP8X (extended).
        if (b.size >= 30 && b[0] == 'R'.code.toByte() && b[1] == 'I'.code.toByte() && b[2] == 'F'.code.toByte() && b[3] == 'F'.code.toByte() &&
            b[8] == 'W'.code.toByte() && b[9] == 'E'.code.toByte() && b[10] == 'B'.code.toByte() && b[11] == 'P'.code.toByte()) {
            return when (String(b, 12, 4, Charsets.ISO_8859_1)) {
                "VP8X" -> (le24(24) + 1) to (le24(27) + 1)
                "VP8L" -> if (u8(20) == 0x2F) { val v = u8(21) or (u8(22) shl 8) or (u8(23) shl 16) or (u8(24) shl 24); ((v and 0x3FFF) + 1) to (((v shr 14) and 0x3FFF) + 1) } else null
                "VP8 " -> (le16(26) and 0x3FFF) to (le16(28) and 0x3FFF)
                else -> null
            }
        }
        return null
    }

    /** Pure rule: is a picture that declares [w] x [h] acceptable to decode at all? */
    fun acceptable(w: Int, h: Int): Boolean = w in 1..MAX_SIDE && h in 1..MAX_SIDE && w.toLong() * h <= MAX_PIXELS

    /** The power-of-two `inSampleSize` that brings [w] x [h] to at most [maxSide] on the long side AND [maxPixels] in area. */
    fun sampleFor(w: Int, h: Int, maxSide: Int, maxPixels: Long = MAX_DECODED_PIXELS): Int {
        var s = 1
        while ((maxOf(w, h) / s > maxSide) || (w.toLong() / s) * (h.toLong() / s) > maxPixels) s *= 2
        return s
    }

    /** Pixels an ANIMATED picture may hold per frame once decoded (4 bytes each, several frames live at once): 4 MP = 16 MB per frame. */
    const val MAX_ANIMATED_PIXELS = 4_000_000L

    /**
     * The size to decode an animation (declared [iw] x [ih]) at so it covers a [w] x [h] box without being upscaled, and never holds more
     * than [maxPixels] per frame; null = decode at the native size. A tiny GIF can declare 10000 x 10000 (~400 MB per frame at full size).
     */
    fun animatedTarget(iw: Int, ih: Int, w: Int, h: Int, maxPixels: Long = MAX_ANIMATED_PIXELS): Pair<Int, Int>? {
        val sw = iw.coerceAtLeast(1); val sh = ih.coerceAtLeast(1)
        var scale = maxOf(w.toFloat() / sw, h.toFloat() / sh).coerceAtMost(1f)
        val px = sw.toDouble() * sh
        if (px * scale * scale > maxPixels) scale = minOf(scale.toDouble(), Math.sqrt(maxPixels / px)).toFloat()
        if (scale >= 1f) return null
        return (sw * scale).toInt().coerceAtLeast(1) to (sh * scale).toInt().coerceAtLeast(1)
    }

    /** True when the header (or, for an unknown format, the platform) says these bytes are a sane picture size. */
    fun sane(bytes: ByteArray): Boolean {
        if (!AnimationGuard.stillAllowed(bytes)) return false
        val d = dimensions(bytes) ?: return runCatching {
            val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, o)
            o.outWidth > 0 && acceptable(o.outWidth, o.outHeight)
        }.getOrDefault(false)
        return acceptable(d.first, d.second)
    }

    /**
     * Decode [bytes] so that neither side exceeds [maxSide] (never upscaled). Null for a refused / corrupt / too-big
     * picture; never throws, including OutOfMemoryError.
     */
    fun decode(bytes: ByteArray, maxSide: Int = 1024): Bitmap? = try {
        val d = dimensions(bytes)
        if (d != null && !acceptable(d.first, d.second)) null
        // gif-freeze: an animation's first frame costs the WHOLE canvas (Skia's GIF codec buffers it), so a 10000 x 9000 GIF is refused here too.
        else if (!AnimationGuard.stillAllowed(bytes)) null
        else {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0 || !acceptable(bounds.outWidth, bounds.outHeight)) null
            else BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sampleFor(bounds.outWidth, bounds.outHeight, maxSide) })
                // photo-orient: BitmapFactory ignores the EXIF Orientation tag; a camera JPEG stores its pixels sideways, so put them upright here (after the downsample: smaller copy).
                ?.let { ExifOrientation.apply(it, ExifOrientation.of(bytes)) }
        }
    } catch (_: Throwable) { null }

    /**
     * ui-4 (owner: "profile banners look low-res"): a banner (1200 x 480, same as desktop) decoded at full size and
     * MIPMAPPED, so HWUI filters it down cleanly where it is drawn 2-3x smaller (cards, the profile sheet). Without
     * mipmaps a big downscale is plain bilinear and fine detail aliases into a crunchy, low-res look. Never upscaled
     * from a thumbnail: the core hands over the full decrypted upload.
     */
    fun decodeBanner(bytes: ByteArray): Bitmap? = decode(bytes, 2048)?.also { it.setHasMipMap(true) }

    /** [decode] for a stream the person picked themselves (own gallery): same bounds, read once for the size and once for the pixels. */
    fun decodeStream(open: () -> java.io.InputStream?, maxSide: Int = 2048): Bitmap? = try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        open()?.use { BitmapFactory.decodeStream(it, null, bounds) }
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0 || !acceptable(bounds.outWidth, bounds.outHeight)) null
        else {
            // photo-orient: the tag lives in the first segments of the file; read just that much.
            val head = open()?.use { s -> ByteArray(256 * 1024).let { buf -> var n = 0; while (n < buf.size) { val r = s.read(buf, n, buf.size - n); if (r <= 0) break; n += r }; buf.copyOf(n) } }
            open()?.use { BitmapFactory.decodeStream(it, null, BitmapFactory.Options().apply { inSampleSize = sampleFor(bounds.outWidth, bounds.outHeight, maxSide) }) }
                ?.let { b -> ExifOrientation.apply(b, if (head != null) ExifOrientation.of(head) else 1) }
        }
    } catch (_: Throwable) { null }

    /** Page size for a PDF render: the requested width, but never more than [MAX_PAGE_PIXELS] pixels or [MAX_PAGE_SIDE] tall. */
    const val MAX_PAGE_PIXELS = 4_000_000L
    const val MAX_PAGE_SIDE = 4_096
    fun pageSize(widthPx: Int, pageW: Int, pageH: Int): Pair<Int, Int>? {
        if (widthPx <= 0 || pageW <= 0 || pageH <= 0) return null
        var w = widthPx.toLong()
        var h = (w * pageH / pageW).coerceAtLeast(1)
        if (h > MAX_PAGE_SIDE) { w = (w * MAX_PAGE_SIDE / h).coerceAtLeast(1); h = MAX_PAGE_SIDE.toLong() }
        if (w * h > MAX_PAGE_PIXELS) { val f = Math.sqrt(MAX_PAGE_PIXELS.toDouble() / (w * h)); w = (w * f).toLong().coerceAtLeast(1); h = (h * f).toLong().coerceAtLeast(1) }
        return w.toInt() to h.toInt()
    }
}
