package chat.cipherline.nativeapp.core

import kotlin.test.Test
import kotlin.test.assertEquals

/** photo-orient: the EXIF Orientation reader and the rotate/mirror table. Plain JVM (the Bitmap / Matrix half is checked on the emulator). */
class ExifOrientationTest {
    private fun seg(m: Int, p: ByteArray) = byteArrayOf(0xFF.toByte(), m.toByte(), ((p.size + 2) shr 8).toByte(), (p.size + 2).toByte()) + p

    private fun jpegWith(orientation: Int, littleEndian: Boolean = true, junkFirst: Boolean = false): ByteArray {
        val tiff = java.io.ByteArrayOutputStream()
        fun u16(v: Int) { if (littleEndian) { tiff.write(v and 255); tiff.write(v shr 8) } else { tiff.write(v shr 8); tiff.write(v and 255) } }
        fun u32(v: Int) { if (littleEndian) { u16(v and 0xFFFF); u16(v ushr 16) } else { u16(v ushr 16); u16(v and 0xFFFF) } }
        tiff.write(if (littleEndian) "II".toByteArray() else "MM".toByteArray()); u16(42); u32(8)
        u16(2)
        u16(0x010F); u16(2); u32(4); u32(0)            // Make (ASCII), ignored
        u16(0x0112); u16(3); u32(1); u16(orientation); u16(0)
        u32(0)
        val exif = "Exif".toByteArray() + byteArrayOf(0, 0) + tiff.toByteArray()
        val out = java.io.ByteArrayOutputStream()
        out.write(byteArrayOf(0xFF.toByte(), 0xD8.toByte()))
        if (junkFirst) out.write(seg(0xE0, "JFIF".toByteArray() + byteArrayOf(0, 1, 1, 0, 0, 1, 0, 1, 0, 0)))
        out.write(seg(0xE1, exif))
        out.write(byteArrayOf(0xFF.toByte(), 0xDA.toByte(), 0, 2, 0xFF.toByte(), 0xD9.toByte()))
        return out.toByteArray()
    }

    @Test fun readsEveryOrientationInBothByteOrders() {
        for (o in 1..8) for (le in listOf(true, false)) {
            assertEquals(o, ExifOrientation.of(jpegWith(o, le)), "orientation $o le=$le")
            assertEquals(o, ExifOrientation.of(jpegWith(o, le, junkFirst = true)), "orientation $o le=$le after JFIF")
        }
    }

    @Test fun absentMalformedAndOutOfRangeAreUpright() {
        assertEquals(1, ExifOrientation.of(ByteArray(0)))
        assertEquals(1, ExifOrientation.of("not a jpeg at all".toByteArray()))
        assertEquals(1, ExifOrientation.of(byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xD9.toByte(), 0, 0, 0, 0, 0, 0, 0, 0)))
        assertEquals(1, ExifOrientation.of(jpegWith(0)))
        assertEquals(1, ExifOrientation.of(jpegWith(9)))
        val cut = jpegWith(6); assertEquals(1, ExifOrientation.of(cut.copyOf(cut.size - 12)))   // truncated mid-EXIF: never throws
        assertEquals(1, ExifOrientation.of(jpegWith(6, littleEndian = true).also { it[12] = 'X'.code.toByte() }))   // bad byte-order mark
    }

    /** Source pixel -> where it lands upright, from the EXIF spec's definition of each orientation (a w x h source). */
    private fun spec(o: Int, w: Int, h: Int, x: Int, y: Int): Pair<Int, Int> = when (o) {
        1 -> x to y
        2 -> w - 1 - x to y
        3 -> w - 1 - x to h - 1 - y
        4 -> x to h - 1 - y
        5 -> y to x
        6 -> h - 1 - y to x
        7 -> h - 1 - y to w - 1 - x
        8 -> y to w - 1 - x
        else -> error("o")
    }

    /** What Matrix(mirror, then rotate clockwise by deg) does to a source pixel of a w x h picture. */
    private fun viaTransform(o: Int, w: Int, h: Int, x0: Int, y0: Int): Pair<Int, Int> {
        val (deg, mirror) = ExifOrientation.transform(o)
        var (x, y) = if (mirror) (w - 1 - x0) to y0 else x0 to y0
        var cw = w; var ch = h
        repeat(deg / 90) { val nx = ch - 1 - y; val ny = x; x = nx; y = ny; val t = cw; cw = ch; ch = t }
        return x to y
    }

    @Test fun transformTableMatchesTheExifSpecForEveryPixel() {
        val (w, h) = 5 to 3
        for (o in 1..8) for (y in 0 until h) for (x in 0 until w) assertEquals(spec(o, w, h, x, y), viaTransform(o, w, h, x, y), "orientation $o pixel ($x,$y)")
    }

    @Test fun quarterTurnsSwapTheSides() {
        for (o in 1..8) assertEquals(if (o >= 5) 3 to 5 else 5 to 3, ExifOrientation.displaySize(5, 3, o), "orientation $o")
    }

    @Test fun readsTheOrientationOfAWebp() {
        fun chunk(tag: String, d: ByteArray) = tag.toByteArray() + byteArrayOf(d.size.toByte(), (d.size shr 8).toByte(), 0, 0) + d + (if (d.size % 2 == 1) byteArrayOf(0) else byteArrayOf())
        val tiff = byteArrayOf('M'.code.toByte(), 'M'.code.toByte(), 0, 42, 0, 0, 0, 8, 0, 1, 1, 0x12, 0, 3, 0, 0, 0, 1, 0, 8, 0, 0, 0, 0, 0, 0)
        for (prefix in listOf(byteArrayOf(), "Exif".toByteArray() + byteArrayOf(0, 0))) {
            val body = "WEBP".toByteArray() + chunk("VP8X", ByteArray(10)) + chunk("VP8 ", ByteArray(7)) + chunk("EXIF", prefix + tiff)
            val f = "RIFF".toByteArray() + byteArrayOf(body.size.toByte(), (body.size shr 8).toByte(), 0, 0) + body
            assertEquals(8, ExifOrientation.of(f))
        }
        assertEquals(1, ExifOrientation.of("RIFF".toByteArray() + byteArrayOf(4, 0, 0, 0) + "WEBP".toByteArray() + ByteArray(10)))
    }
}
