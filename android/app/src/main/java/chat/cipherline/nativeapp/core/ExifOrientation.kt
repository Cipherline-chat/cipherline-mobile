package chat.cipherline.nativeapp.core

import android.graphics.Bitmap
import android.graphics.Matrix

/**
 * EXIF `Orientation` of a JPEG (1-8), read from the bytes in pure Kotlin (unit-testable on the JVM, no `android.media.ExifInterface`).
 *
 * Phone cameras store pixels sideways and say so ONLY here; `BitmapFactory` ignores the tag, so a portrait photo drew on its side. Pictures sent by
 * this build are already upright and carry no EXIF (the core's `photo_prep` bakes the rotation in on send); this is what makes pictures sent by
 * OLDER builds, and by anything else that forwards a raw camera file, show upright too. Twin: iOS `UIImage` honours the tag natively.
 */
object ExifOrientation {
    /** The orientation of [b] (1 = upright), or 1 when it is not a JPEG, has no EXIF, or the tag is missing / malformed / out of range. */
    fun of(b: ByteArray): Int {
        fun u8(i: Int) = b[i].toInt() and 0xFF
        if (b.size >= 20 && b[0] == 'R'.code.toByte() && b[1] == 'I'.code.toByte() && b[8] == 'W'.code.toByte() && b[9] == 'E'.code.toByte()) return ofWebp(b)
        if (b.size < 12 || u8(0) != 0xFF || u8(1) != 0xD8) return 1
        var i = 2
        while (i + 4 <= b.size) {
            if (u8(i) != 0xFF) return 1
            val m = u8(i + 1)
            if (m == 0xFF) { i++; continue }
            if (m == 0xD9 || m == 0xDA) return 1          // end of image / start of scan: no EXIF after this point
            if (m == 0x01 || m in 0xD0..0xD7) { i += 2; continue }
            val len = (u8(i + 2) shl 8) or u8(i + 3)
            if (len < 2 || i + 2 + len > b.size) return 1
            if (m == 0xE1 && len >= 16 && b[i + 4] == 'E'.code.toByte() && b[i + 5] == 'x'.code.toByte() && b[i + 6] == 'i'.code.toByte() &&
                b[i + 7] == 'f'.code.toByte() && u8(i + 8) == 0 && u8(i + 9) == 0) {
                tiff(b, i + 10, i + 2 + len)?.let { return it }
            }
            i += 2 + len
        }
        return 1
    }

    /** WebP keeps its EXIF in an `EXIF` RIFF chunk (the TIFF block, sometimes behind an `Exif\0\0` prefix). */
    private fun ofWebp(b: ByteArray): Int {
        fun u8(i: Int) = b[i].toInt() and 0xFF
        var i = 12
        while (i + 8 <= b.size) {
            val len = u8(i + 4) or (u8(i + 5) shl 8) or (u8(i + 6) shl 16) or (u8(i + 7) shl 24)
            if (len < 0 || i + 8 + len > b.size) return 1
            if (b[i] == 'E'.code.toByte() && b[i + 1] == 'X'.code.toByte() && b[i + 2] == 'I'.code.toByte() && b[i + 3] == 'F'.code.toByte()) {
                var t = i + 8
                if (len >= 6 && b[t] == 'E'.code.toByte() && b[t + 1] == 'x'.code.toByte() && u8(t + 4) == 0 && u8(t + 5) == 0) t += 6
                return tiff(b, t, i + 8 + len) ?: 1
            }
            i += 8 + len + (len and 1)
        }
        return 1
    }

    private fun tiff(b: ByteArray, t: Int, end: Int): Int? {
        fun u8(i: Int) = b[i].toInt() and 0xFF
        if (t + 8 > end) return null
        val le = when { u8(t) == 'I'.code && u8(t + 1) == 'I'.code -> true; u8(t) == 'M'.code && u8(t + 1) == 'M'.code -> false; else -> return null }
        fun u16(i: Int): Int? = if (i < t || i + 2 > end) null else if (le) u8(i) or (u8(i + 1) shl 8) else (u8(i) shl 8) or u8(i + 1)
        fun u32(i: Int): Long? = if (i < t || i + 4 > end) null else if (le) (u8(i).toLong() or (u8(i + 1).toLong() shl 8) or (u8(i + 2).toLong() shl 16) or (u8(i + 3).toLong() shl 24))
            else ((u8(i).toLong() shl 24) or (u8(i + 1).toLong() shl 16) or (u8(i + 2).toLong() shl 8) or u8(i + 3).toLong())
        if (u16(t + 2) != 42) return null
        val ifd = t + (u32(t + 4) ?: return null).coerceAtMost(Int.MAX_VALUE.toLong() / 2).toInt()
        val n = u16(ifd) ?: return null
        for (k in 0 until minOf(n, 512)) {
            val e = ifd + 2 + k * 12
            if (u16(e) == 0x0112) { val v = u16(e + 8) ?: return null; return if (v in 1..8) v else null }
        }
        return null
    }

    /** `(clockwise degrees, mirror horizontally first)` that puts a stored picture of orientation [o] upright. */
    fun transform(o: Int): Pair<Int, Boolean> = when (o) {
        2 -> 0 to true
        3 -> 180 to false
        4 -> 180 to true      // flip vertical = rotate 180 + mirror horizontal
        5 -> 270 to true      // transpose
        6 -> 90 to false
        7 -> 90 to true      // transverse
        8 -> 270 to false
        else -> 0 to false
    }

    /** True when the upright picture swaps width and height (orientations 5-8). */
    fun swapsSides(o: Int): Boolean = o in 5..8

    /** [bmp] put upright for orientation [o]; the same instance for 1. Returns the original when the platform cannot allocate the rotated copy. */
    fun apply(bmp: Bitmap, o: Int): Bitmap {
        if (o !in 2..8) return bmp
        val (deg, mirror) = transform(o)
        val m = Matrix()
        if (mirror) m.postScale(-1f, 1f, bmp.width / 2f, bmp.height / 2f)
        if (deg != 0) m.postRotate(deg.toFloat(), bmp.width / 2f, bmp.height / 2f)
        return try {
            Bitmap.createBitmap(bmp, 0, 0, bmp.width, bmp.height, m, true).also { if (it !== bmp) bmp.recycle() }
        } catch (_: Throwable) { bmp }
    }

    /** The declared size of a picture as it is DRAWN: sides swapped when the orientation turns it a quarter. */
    fun displaySize(w: Int, h: Int, o: Int): Pair<Int, Int> = if (swapsSides(o)) h to w else w to h
}
