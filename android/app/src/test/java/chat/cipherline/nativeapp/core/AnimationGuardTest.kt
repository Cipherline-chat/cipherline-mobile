package chat.cipherline.nativeapp.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** gif-freeze: the header-only budget for received animations. Plain JVM: nothing here decodes a pixel. */
class AnimationGuardTest {
    /** A GIF with a [w] x [h] logical screen and [n] frames of [fw] x [fh]: a few hundred bytes whatever the canvas. */
    private fun gif(w: Int, h: Int, n: Int, fw: Int = 1, fh: Int = 1): ByteArray {
        val o = java.io.ByteArrayOutputStream()
        fun u16(v: Int) { o.write(v and 255); o.write((v shr 8) and 255) }
        o.write("GIF89a".toByteArray()); u16(w); u16(h); o.write(0x80); o.write(0); o.write(0)
        o.write(byteArrayOf(0, 0, 0, -1, -1, -1))
        o.write(byteArrayOf(0x21, 0xFF.toByte(), 0x0B)); o.write("NETSCAPE2.0".toByteArray()); o.write(byteArrayOf(3, 1, 0, 0, 0))
        repeat(n) {
            o.write(byteArrayOf(0x21, 0xF9.toByte(), 4, 4, 5, 0, 0, 0))
            o.write(0x2C); u16(0); u16(0); u16(fw); u16(fh); o.write(0)
            o.write(byteArrayOf(2, 1, 0x44, 0))   // LZW min code size, one sub-block, terminator: the data is never read
        }
        o.write(0x3B)
        return o.toByteArray()
    }

    @Test fun readsCanvasAndFrameCountFromTheBlocksOnly() {
        assertEquals(Triple(240, 180, 20), AnimationGuard.scanGif(gif(240, 180, 20)))
        assertNull(AnimationGuard.scanGif(byteArrayOf(1, 2, 3)))
        assertEquals(3, AnimationGuard.scanGif(gif(10, 10, 50), stopAt = 3)!!.third)   // stops walking at the cap
    }

    @Test fun aNormalGifAnimates() {
        assertEquals(AnimationGuard.Plan.ANIMATE, AnimationGuard.plan(gif(240, 180, 20)).plan)
        assertEquals(AnimationGuard.Plan.ANIMATE, AnimationGuard.plan(gif(1920, 1080, 190)).plan)   // 2 MP x 190 = 394 M <= 400 M
    }

    @Test fun aHundredByteGifThatDeclaresASixtyThousandSquareCanvasIsRefusedNotDecoded() {
        val bomb = gif(65_535, 65_535, 3)
        assertTrue(bomb.size < 200)
        assertEquals(AnimationGuard.Plan.REFUSE, AnimationGuard.plan(bomb).plan)
        assertFalse(AnimationGuard.stillAllowed(bomb))
        assertEquals(AnimationGuard.Plan.REFUSE, AnimationGuard.plan(gif(10_000, 9_000, 3)).plan)
        assertEquals(AnimationGuard.Plan.REFUSE, AnimationGuard.plan(gif(4097, 10, 3)).plan)
    }

    @Test fun aBigButSaneCanvasShowsItsFirstFrameOnly() {
        val v = AnimationGuard.plan(gif(4000, 4000, 40))      // 16 MP > 8.4 MP
        assertEquals(AnimationGuard.Plan.STILL, v.plan)
        assertTrue(AnimationGuard.stillAllowed(gif(4000, 4000, 40)))
        assertEquals(AnimationGuard.Plan.STILL, AnimationGuard.plan(gif(4096, 2049, 2)).plan)
        assertEquals(AnimationGuard.Plan.ANIMATE, AnimationGuard.plan(gif(3840, 2160, 2)).plan)       // 4K UHD is exactly inside
    }

    @Test fun tooManyFramesOrTooMuchWorkFreezesOnTheFirstFrame() {
        assertEquals(AnimationGuard.Plan.STILL, AnimationGuard.plan(gif(64, 64, 601)).plan)
        assertEquals(AnimationGuard.Plan.ANIMATE, AnimationGuard.plan(gif(64, 64, 600)).plan)
        assertEquals(AnimationGuard.Plan.STILL, AnimationGuard.plan(gif(1920, 1080, 200)).plan)       // 415 M > 400 M
        assertEquals(AnimationGuard.Plan.STILL, AnimationGuard.plan(gif(1920, 1080, 300)).plan)
        assertEquals(AnimationGuard.Plan.STILL, AnimationGuard.plan(gif(320, 240, 2500)).plan)
    }

    @Test fun oversizedFilesAreNeverAnimated() {
        assertEquals(AnimationGuard.Plan.STILL, AnimationGuard.judge(AnimationGuard.MAX_BYTES + 1, 100, 100, 10).plan)
        assertEquals(AnimationGuard.Plan.ANIMATE, AnimationGuard.judge(AnimationGuard.MAX_BYTES, 100, 100, 10).plan)
    }

    @Test fun singleFrameAndUnknownBytesAreNotAnimations() {
        assertEquals(AnimationGuard.Plan.NOT_ANIMATED, AnimationGuard.plan(gif(100, 100, 1)).plan)
        assertEquals(AnimationGuard.Plan.NOT_ANIMATED, AnimationGuard.plan(byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)).plan)
        assertFalse(AnimationGuard.isAnimation(gif(100, 100, 1)))
        assertTrue(AnimationGuard.isAnimation(gif(100, 100, 2)))
        assertTrue(AnimationGuard.isAnimation(gif(10_000, 9_000, 3)))   // refused, but still "a GIF" (wears the tag)
    }

    @Test fun truncatedAndCorruptGifsNeverThrow() {
        val d = gif(100, 100, 10)
        for (cut in listOf(0, 5, 12, 13, 14, 20, 40, d.size / 2, d.size - 1)) AnimationGuard.plan(d.copyOf(cut))
        val junk = d.copyOf(); var i = 14; while (i < junk.size) { junk[i] = 0xAA.toByte(); i += 7 }
        AnimationGuard.plan(junk)
        assertEquals(AnimationGuard.Plan.REFUSE, AnimationGuard.plan(d.copyOf(14)).plan)   // header only: no frame at all
        // a sub-block length that runs past the end
        val lie = d.copyOf(); lie[lie.size - 6] = 0x7F
        AnimationGuard.plan(lie)
    }

    @Test fun animatedWebPIsJudgedByCanvasAndFrames() {
        fun riff(w: Int, h: Int, anmf: Int): ByteArray {
            val o = java.io.ByteArrayOutputStream()
            o.write("RIFF".toByteArray()); o.write(ByteArray(4)); o.write("WEBPVP8X".toByteArray()); o.write(byteArrayOf(10, 0, 0, 0, 0x02, 0, 0, 0))
            fun le24(v: Int) { o.write(v and 255); o.write((v shr 8) and 255); o.write((v shr 16) and 255) }
            le24(w - 1); le24(h - 1)
            repeat(anmf) { o.write("ANMF".toByteArray()); o.write(byteArrayOf(16, 0, 0, 0)); o.write(ByteArray(16)) }
            return o.toByteArray()
        }
        assertEquals(AnimationGuard.Plan.ANIMATE, AnimationGuard.plan(riff(200, 200, 10)).plan)
        assertEquals(AnimationGuard.Plan.REFUSE, AnimationGuard.plan(riff(30_000, 30_000, 10)).plan)
        assertEquals(AnimationGuard.Plan.STILL, AnimationGuard.plan(riff(200, 200, 700)).plan)
    }

    @Test fun movingSlotsAreBoundedUnlessATapForcesOne() {
        while (AnimationGuard.playingNow() > 0) AnimationGuard.releasePlaying()
        repeat(AnimationGuard.MAX_PLAYING) { assertTrue(AnimationGuard.tryAcquirePlaying()) }
        assertFalse(AnimationGuard.tryAcquirePlaying())
        assertTrue(AnimationGuard.tryAcquirePlaying(force = true))
        repeat(AnimationGuard.MAX_PLAYING + 1) { AnimationGuard.releasePlaying() }
        assertEquals(0, AnimationGuard.playingNow())
    }

    @Test fun theStillDecodePathRefusesABombCanvasWithoutTouchingBitmapFactory() {
        // ImageGuard.decode would throw "not mocked" on the JVM if it reached BitmapFactory.
        assertNull(ImageGuard.decode(gif(10_000, 9_000, 3), 256))
        assertFalse(ImageGuard.sane(gif(65_535, 65_535, 3)))
    }
}
