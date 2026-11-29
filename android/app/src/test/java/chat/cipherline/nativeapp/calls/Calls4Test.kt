package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

/** calls-4: the owner's two reports from a call with a desktop — the pure rules. */
class Calls4Test {
    // A desktop share: the lighter copy (short side 720) and the full layer (1440 on an ultrawide).
    private val shorts = listOf(720, 1440)

    @Test fun aPhoneStageShareAsksForTheLighterCopy() {
        // 3440x1440 letterboxed into a 1080 px wide portrait tile: 1080 x 452 on screen -> short side 452, far under what the copy covers
        val need = ShareLayerPick.need(1080, 640, 3440f / 1440f)!!
        assertEquals(452, need)
        assertEquals(0, ShareLayerPick.pick(shorts, need, fullscreen = false))
    }

    @Test fun aPictureThatNeedsMorePixelsThanTheCopyCoversAsksForTheFullLayer() {
        // landscape, the whole 2400 x 1080 screen: short side 1005 > 720 * 1.15 = 828 -> full
        assertEquals(1, ShareLayerPick.pick(shorts, ShareLayerPick.need(2400, 1080, 3440f / 1440f)!!, fullscreen = false))
        assertEquals(0, ShareLayerPick.pick(shorts, 828, fullscreen = false), "exactly what the copy covers")
        assertEquals(1, ShareLayerPick.pick(shorts, 829, fullscreen = false))
    }

    @Test fun fullscreenAndAnUnmeasuredViewKeepTheFullLayer() {
        assertEquals(1, ShareLayerPick.pick(shorts, 300, fullscreen = true), "fullscreen: pinch + read text")
        assertEquals(1, ShareLayerPick.pick(shorts, null, fullscreen = false), "not measured yet: the layer the phone asked for before this change")
        assertNull(ShareLayerPick.need(0, 0, 1.5f))
    }

    @Test fun dataSaverAlwaysTakesTheLowestAndASingleLayerIsJustThatLayer() {
        assertEquals(0, ShareLayerPick.pick(shorts, 5000, fullscreen = false, dataSaver = true))
        assertEquals(0, ShareLayerPick.pick(listOf(1440), 5000, fullscreen = false))
        assertEquals(0, ShareLayerPick.pick(emptyList(), 100, fullscreen = true))
    }

    @Test fun steppingDownNeedsTheViewToBeClearlySmallerLikeDesktop() {
        // switch point 828, hysteresis 0.85 -> 704: a view that shrank to 750 stays on the full layer, 700 steps down
        assertEquals(1, ShareLayerPick.pick(shorts, 750, fullscreen = false, current = 1))
        assertEquals(0, ShareLayerPick.pick(shorts, 700, fullscreen = false, current = 1))
        assertEquals(0, ShareLayerPick.pick(shorts, 750, fullscreen = false, current = 0), "and from the low layer it stays low")
    }

    @Test fun threeLayersTakeTheSmallestThatCoversTheView() {
        val three = listOf(360, 720, 1440)
        assertEquals(0, ShareLayerPick.pick(three, 400, fullscreen = false))
        assertEquals(1, ShareLayerPick.pick(three, 700, fullscreen = false))
        assertEquals(2, ShareLayerPick.pick(three, 1000, fullscreen = false))
    }

    @Test fun letterboxedNeedFollowsTheShortSideOfTheShownPicture() {
        assertEquals(540, ShareLayerPick.need(1080, 2000, 2f)) // 1080 x 540
        assertEquals(1000, ShareLayerPick.need(1000, 1000, null)) // unknown aspect: the view's short side
        assertEquals(900, ShareLayerPick.need(1600, 900, 16f / 9f)) // fits exactly
    }

    @Test fun txLayersAreReadableWordsAndAPausedLayerIsOff() {
        val l = listOf(
            CallStats.TxLayer("q", 160, 284, 15.2, 1000, true, null, "libvpx"),
            CallStats.TxLayer("h", 640, 1136, 0.0, 0, false, null, null),
            CallStats.TxLayer("f", null, null, 0.0, 0, true, "bandwidth", null),
        )
        assertEquals(listOf("q 160x284@15", "h off paused", "f off"), CallStats.layerWords(l))
    }
}
