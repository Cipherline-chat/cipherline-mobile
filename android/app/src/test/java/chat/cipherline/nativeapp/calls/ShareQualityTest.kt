package chat.cipherline.nativeapp.calls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Smooth = motion (frame rate first), Sharp = text (resolution first) — the same numbers as iOS `SharePreset`. */
class ShareQualityTest {
    @Test fun smoothIsMotion() {
        val q = ShareQuality.Smooth
        assertEquals(1280, q.longEdge); assertEquals(720, q.shortEdge)
        assertEquals(30, q.fps); assertEquals(2_500_000, q.maxBitrateBps)
        assertTrue(q.maintainFramerate)
    }

    @Test fun sharpIsText() {
        val q = ShareQuality.Sharp
        assertEquals(1920, q.longEdge); assertEquals(1080, q.shortEdge)
        assertEquals(15, q.fps); assertEquals(4_000_000, q.maxBitrateBps)
        assertFalse(q.maintainFramerate)
    }

    @Test fun sharpTradesFramesForPixelsAndSmoothTheOtherWay() {
        assertTrue(ShareQuality.Sharp.longEdge > ShareQuality.Smooth.longEdge)
        assertTrue(ShareQuality.Sharp.fps < ShareQuality.Smooth.fps)
        assertTrue(ShareQuality.Sharp.maxBitrateBps > ShareQuality.Smooth.maxBitrateBps)
    }

    @Test fun copyStatesTheRealNumbers() {
        assertEquals("Up to 30 fps, up to 1280 px — scrolling, video and games", ShareQuality.Smooth.sub)
        assertEquals("Up to 15 fps, up to 1920 px — small text and documents", ShareQuality.Sharp.sub)
        assertTrue(ShareQuality.Smooth.spec.contains("30 fps") && ShareQuality.Smooth.spec.contains("1280"))
        assertTrue(ShareQuality.Sharp.spec.contains("15 fps") && ShareQuality.Sharp.spec.contains("1920"))
    }

    @Test fun defaultStaysSmooth() = assertEquals(ShareQuality.Smooth, ShareQuality.entries.first())
}
