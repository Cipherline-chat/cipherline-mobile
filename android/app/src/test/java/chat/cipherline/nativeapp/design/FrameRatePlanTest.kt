package chat.cipherline.nativeapp.design

import chat.cipherline.nativeapp.core.PerfTier
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class FrameRatePlanTest {
    private fun m(id: Int, w: Int, h: Int, hz: Float) = FrameRatePlan.Mode(id, w, h, hz)

    @Test fun picksTheFastestModeAtTheCurrentResolution() {
        val modes = listOf(m(1, 1080, 2400, 60f), m(2, 1080, 2400, 120f), m(3, 1080, 2400, 90f))
        assertEquals(2, FrameRatePlan.pick(modes, modes[0])?.id)
        // Already at the top mode: it is still the one asked for (holds it there instead of letting the system drop to 60).
        assertEquals(2, FrameRatePlan.pick(modes, modes[1])?.id)
    }

    @Test fun neverSwitchesResolution() {
        // A QHD panel offering 120 Hz only at FHD (several Samsung phones): staying at QHD means asking for nothing faster.
        val modes = listOf(m(1, 1440, 3200, 60f), m(2, 1080, 2400, 120f), m(3, 1080, 2400, 60f))
        assertNull(FrameRatePlan.pick(modes, modes[0]))
        assertEquals(2, FrameRatePlan.pick(modes, modes[2])?.id)
        val qhd120 = modes + m(4, 1440, 3200, 120f)
        assertEquals(4, FrameRatePlan.pick(qhd120, modes[0])?.id)
    }

    @Test fun nothingToGainOnA60HzPanel() {
        val modes = listOf(m(1, 540, 1200, 60.000004f))
        assertNull(FrameRatePlan.pick(modes, modes[0]))
        assertNull(FrameRatePlan.pick(emptyList(), modes[0]))
        // The dev-only force (emulator proof) asks anyway.
        assertEquals(1, FrameRatePlan.pick(modes, modes[0], force = true)?.id)
    }

    @Test fun takesThePanelsHighestRateEvenAbove120() {
        val modes = listOf(m(1, 1080, 2400, 60f), m(2, 1080, 2400, 120f), m(3, 1080, 2400, 144f))
        assertEquals(3, FrameRatePlan.pick(modes, modes[0])?.id)
    }

    @Test fun batterySaverAndStillTierNeverAsk_liteStillAsks() {
        assertTrue(FrameRatePlan.allowed(powerSave = false, tier = PerfTier.Full))
        // Lite may cap ambient art, never interactive motion.
        assertTrue(FrameRatePlan.allowed(powerSave = false, tier = PerfTier.Lite))
        assertFalse(FrameRatePlan.allowed(powerSave = false, tier = PerfTier.Still))
        assertFalse(FrameRatePlan.allowed(powerSave = true, tier = PerfTier.Full))
        assertFalse(FrameRatePlan.allowed(powerSave = true, tier = PerfTier.Lite))
    }
}
