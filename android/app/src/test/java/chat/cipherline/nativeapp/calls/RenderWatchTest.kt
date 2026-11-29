package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.calls.RenderWatch.Action
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** render-view-blank: a track that decodes while its renderer draws nothing must always get repaired, however long the call has run. */
class RenderWatchTest {
    private fun RenderWatch.tick(now: Long, hasView: Boolean = true, attached: Boolean = true, fps: Double = 30.0, sinceDraw: Long) =
        observe(now, hasView, attached, fps, sinceDraw)

    /**
     * The pre-fix policy, reproduced from CallVideoPicture / RendererCache.drawingSince before this change: a detached renderer counts as
     * drawing (`if (!r.isAttachedToWindow) return true`), and a replacement is made only while `gen < 4`.
     */
    private fun legacyRepairs(attached: Boolean, decoding: Double, sinceDraw: Long, gen: Int): Boolean {
        val drawingSince6s = if (!attached) true else sinceDraw < 6_000
        return !drawingSince6s && decoding > 2.0 && gen < 4
    }

    @Test fun healthyTileIsLeftAlone() {
        val w = RenderWatch()
        for (i in 0 until 20) assertEquals(Action.None, w.tick(i * 1_000L, sinceDraw = 40))
    }

    @Test fun decodingButNotDrawnRebindsThenRecreates() {
        val w = RenderWatch()
        assertEquals(Action.None, w.tick(0, sinceDraw = 1_500))
        assertEquals(Action.Rebind, w.tick(1_000, sinceDraw = 2_500))   // stuck >= 2 s: cheap rung first
        assertEquals(Action.None, w.tick(2_000, sinceDraw = 3_500))     // let the rebind work
        assertEquals(Action.Recreate, w.tick(3_000, sinceDraw = 4_500)) // still nothing: new renderer
    }

    @Test fun stillPictureThatIsNotDecodingIsNotRepaired() {
        val w = RenderWatch()
        for (i in 0 until 30) assertEquals(Action.None, w.tick(i * 1_000L, fps = 0.0, sinceDraw = 60_000))
    }

    @Test fun drawingAgainResetsTheLadder() {
        val w = RenderWatch()
        assertEquals(Action.Rebind, w.tick(0, sinceDraw = 3_000))
        assertEquals(Action.None, w.tick(1_000, sinceDraw = 30))
        assertEquals(0, w.repairs)
        assertEquals(Action.Rebind, w.tick(60_000, sinceDraw = 3_000)) // a later blank starts at the cheap rung again
    }

    @Test fun neverGivesUpAfterManyRepairs() {
        val w = RenderWatch()
        var n = 0
        var t = 0L
        // 10 minutes of a renderer that stays dead: the old policy stopped after 4 replacements; this keeps trying.
        while (t < 600_000) { if (w.tick(t, sinceDraw = 5_000 + t) != Action.None) n++; t += 1_000 }
        assertTrue("repairs in 10 min: $n", n > 40)
        assertTrue(w.tick(t + 8_000, sinceDraw = 999_999) != Action.None) // still retrying, no cap
    }

    @Test fun orphanedViewIsReclaimedAfterTwoTicks() {
        val w = RenderWatch()
        assertEquals(Action.None, w.tick(0, attached = false, sinceDraw = 100))
        assertEquals(Action.Reclaim, w.tick(1_000, attached = false, sinceDraw = 100))
        assertEquals(Action.None, w.tick(1_500, attached = false, sinceDraw = 100)) // cooldown
        assertEquals(Action.Reclaim, w.tick(3_000, attached = false, sinceDraw = 100)) // and again if it is still orphaned
    }

    @Test fun briefDetachDuringCompositionIsNotAnOrphan() {
        val w = RenderWatch()
        assertEquals(Action.None, w.tick(0, attached = false, sinceDraw = 100))
        assertEquals(Action.None, w.tick(1_000, attached = true, sinceDraw = 100))
        assertEquals(Action.None, w.tick(2_000, attached = false, sinceDraw = 100)) // counter restarted
    }

    @Test fun noViewYetIsNotAnOrphan() {
        val w = RenderWatch()
        for (i in 0 until 5) assertEquals(Action.None, w.tick(i * 1_000L, hasView = false, attached = false, fps = 0.0, sinceDraw = 100))
    }

    // --- the old policy, for the record: both owner-visible failure modes were invisible to it ---
    @Test fun legacyPolicyIgnoredAnOrphanedRenderer() {
        assertTrue("legacy: no repair for an orphaned renderer", !legacyRepairs(attached = false, decoding = 30.0, sinceDraw = 60_000, gen = 0))
    }
    @Test fun legacyPolicyGaveUpAfterFourReplacements() {
        assertTrue("legacy: stuck at gen 0 is repaired", legacyRepairs(attached = true, decoding = 30.0, sinceDraw = 60_000, gen = 3))
        assertTrue("legacy: no repair at gen 4", !legacyRepairs(attached = true, decoding = 30.0, sinceDraw = 60_000, gen = 4))
    }
}
