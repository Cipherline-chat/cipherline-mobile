package chat.cipherline.nativeapp.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** M-4: a few bytes can declare a picture of any size. Plain JVM: the header rules run before any platform decoder. */
class ImageGuardTest {
    private fun png(w: Long, h: Long): ByteArray {
        fun be(v: Long) = byteArrayOf((v shr 24).toByte(), (v shr 16).toByte(), (v shr 8).toByte(), v.toByte())
        // signature + IHDR chunk header + width + height, and nothing else: 33 bytes for an "image" that claims gigapixels.
        return byteArrayOf(0x89.toByte(), 'P'.code.toByte(), 'N'.code.toByte(), 'G'.code.toByte(), 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, 'I'.code.toByte(), 'H'.code.toByte(), 'D'.code.toByte(), 'R'.code.toByte()) + be(w) + be(h) + byteArrayOf(8, 6, 0, 0, 0)
    }

    @Test fun readsPngDimensionsFromTheHeader() = assertEquals(640 to 480, ImageGuard.dimensions(png(640, 480)))

    @Test fun aTinyPngThatDeclaresSixtyThousandSquarePixelsIsRefusedWithoutDecoding() {
        val crafted = png(60_000, 60_000)
        assertTrue(crafted.size < 40)
        assertEquals(60_000 to 60_000, ImageGuard.dimensions(crafted))
        assertFalse(ImageGuard.acceptable(60_000, 60_000))
        assertNull(ImageGuard.decode(crafted, 256))          // never reaches BitmapFactory (that would throw "not mocked" here)
        assertNull(ImageGuard.decode(png(0xFFFFFFFFL, 1), 256))
    }

    @Test fun refusesAbsurdSidesAndAreasButAcceptsRealPhotos() {
        assertFalse(ImageGuard.acceptable(0, 100))
        assertFalse(ImageGuard.acceptable(16_385, 10))
        assertFalse(ImageGuard.acceptable(16_384, 16_384))   // 268 MP
        assertTrue(ImageGuard.acceptable(8_000, 6_000))      // 48 MP phone photo
        assertTrue(ImageGuard.acceptable(1, 1))
    }

    @Test fun sampleSizeBringsAPictureUnderBothCaps() {
        assertEquals(1, ImageGuard.sampleFor(500, 400, 1024))
        assertEquals(4, ImageGuard.sampleFor(4000, 3000, 1024))
        val s = ImageGuard.sampleFor(12_000, 12_000, 100_000)           // side cap is lax, the pixel cap decides
        assertTrue((12_000L / s) * (12_000L / s) <= ImageGuard.MAX_DECODED_PIXELS)
    }

    @Test fun readsJpegGifAndWebpHeaders() {
        val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 0, 4, 0, 0, 0xFF.toByte(), 0xC0.toByte(), 0, 11, 8, 0x04, 0x00, 0x08, 0x00, 3, 0, 0, 0)
        assertEquals(2048 to 1024, ImageGuard.dimensions(jpeg))
        val gif = "GIF89a".toByteArray() + byteArrayOf(0x10, 0, 0x20, 0, 0, 0)
        assertEquals(16 to 32, ImageGuard.dimensions(gif))
        val webpX = "RIFF".toByteArray() + byteArrayOf(0, 0, 0, 0) + "WEBPVP8X".toByteArray() + byteArrayOf(10, 0, 0, 0, 0, 0, 0, 0, 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte(), 0xFF.toByte())
        assertEquals(16_777_216 to 16_777_216, ImageGuard.dimensions(webpX))
        assertFalse(ImageGuard.acceptable(16_777_216, 16_777_216))
        assertNull(ImageGuard.dimensions(ByteArray(10)))
    }

    @Test fun pdfPagesAreCappedInPixelsAndHeight() {
        val normal = ImageGuard.pageSize(1000, 595, 842)!!            // A4
        assertEquals(1000 to 1415, normal)
        val tall = ImageGuard.pageSize(1000, 1, 100_000)!!            // a 1 x 100000 pt strip
        assertTrue(tall.second <= ImageGuard.MAX_PAGE_SIDE && tall.first.toLong() * tall.second <= ImageGuard.MAX_PAGE_PIXELS)
        val wide = ImageGuard.pageSize(4000, 100, 100)!!
        assertTrue(wide.first.toLong() * wide.second <= ImageGuard.MAX_PAGE_PIXELS)
        assertNull(ImageGuard.pageSize(1000, 0, 100))
    }

    /** security-2 P-04: a ~1 KB GIF can declare 10000 x 10000; the animation must never be decoded at that size. */
    @Test fun anAnimationThatDeclaresTenThousandSquareIsDecodedAtABoundedSize() {
        val (tw, th) = ImageGuard.animatedTarget(10_000, 10_000, 1024, 1024)!!
        assertTrue(tw.toLong() * th <= ImageGuard.MAX_ANIMATED_PIXELS, "$tw x $th")
        assertTrue(tw >= 1000 && th >= 1000, "still covers the box: $tw x $th")
        // no box at all asks for tiny: still bounded by the pixel cap
        val (bw, bh) = ImageGuard.animatedTarget(16_000, 16_000, 100_000, 100_000)!!
        assertTrue(bw.toLong() * bh <= ImageGuard.MAX_ANIMATED_PIXELS)
        // an ordinary GIF is not touched
        assertNull(ImageGuard.animatedTarget(480, 270, 1024, 1024))
        assertNull(ImageGuard.animatedTarget(1920, 1080, 4000, 4000)) // under 4 MP
    }
}
