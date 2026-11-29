package chat.cipherline.nativeapp.calls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** share-ramp: a phone share never publishes LiveKit's default 3 fps / half-size "lighter copy"; the layer rule is desktop's. */
class ShareSendTest {
    @Test fun smoothIsASingleLayerLikeDesktopsSub1080Share() {
        assertFalse(ShareSend.hasLowerLayer(ShareQuality.Smooth))
        assertNull(ShareSend.lowLayer(ShareQuality.Smooth))
        val d = ShareSend.publishDefaults(ShareQuality.Smooth)
        assertFalse(d.simulcast)
        assertTrue(d.simulcastLayers.isNullOrEmpty())
        assertEquals(2_500_000, d.videoEncoding!!.maxBitrate)
        assertEquals(30, d.videoEncoding!!.maxFps)
        assertEquals("vp8", d.videoCodec)
    }

    @Test fun sharpGetsOneLowerLayerAt720pAndTheSameFrameRate() {
        val low = ShareSend.lowLayer(ShareQuality.Sharp)
        assertNotNull(low)
        assertEquals(1280, low!!.longEdge); assertEquals(720, low.shortEdge)
        // min(30, 15 fps): NOT the SDK's 3 fps.
        assertEquals(15, low.fps)
        // desktop computeSSBitrate('720p', 15, 'vp8') = 2_000_000 * 0.5 * 1.25
        assertEquals(1_250_000, low.maxBitrateBps)
    }

    @Test fun theLowerLayerNeverFallsToTheSdkDefaultThreeFps() {
        for (q in ShareQuality.entries) ShareSend.lowLayer(q)?.let { assertTrue("${q.label} low layer fps", it.fps >= 10) }
    }

    @Test fun sharpPublishesTwoLayersTopCeilingKept() {
        val d = ShareSend.publishDefaults(ShareQuality.Sharp)
        assertTrue(d.simulcast)
        assertEquals(1, d.simulcastLayers!!.size)
        assertEquals(4_000_000, d.videoEncoding!!.maxBitrate)
        assertEquals(15, d.videoEncoding!!.maxFps)
        val p = d.simulcastLayers!![0]
        assertEquals(1280, p.capture.width); assertEquals(720, p.capture.height); assertEquals(15, p.encoding.maxFps)
    }

    @Test fun lowLayerStaysLighterThanTheTopLayer() {
        for (q in ShareQuality.entries) ShareSend.lowLayer(q)?.let { assertTrue(it.maxBitrateBps < q.maxBitrateBps) }
    }

    @Test fun bothPresetsPublishVp8() {
        for (q in ShareQuality.entries) assertEquals("vp8", ShareSend.publishDefaults(q).videoCodec)
    }
}
