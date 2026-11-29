package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertSame
import kotlin.test.assertTrue

class VideoRulesTest {
    @Test fun dismissOnlyForAPlainOneFingerDrag() {
        assertTrue(VideoRules.canStartDismiss(fill = false, multi = false, scrubbing = false))
        assertFalse(VideoRules.canStartDismiss(fill = true, multi = false, scrubbing = false))
        assertFalse(VideoRules.canStartDismiss(fill = false, multi = true, scrubbing = false))
        assertFalse(VideoRules.canStartDismiss(fill = false, multi = false, scrubbing = true))
    }
    @Test fun closeNeedsADownwardDragPastTheThresholdAndNoCancel() {
        assertTrue(VideoRules.closeOnRelease(141f, cancelled = false))
        assertFalse(VideoRules.closeOnRelease(140f, cancelled = false))
        assertFalse(VideoRules.closeOnRelease(-300f, cancelled = false))   // upward never closes
        assertFalse(VideoRules.closeOnRelease(500f, cancelled = true))     // a pinch joined mid-drag
    }
    @Test fun pinchHasADeadZone() {
        assertTrue(VideoRules.fillAfterPinch(1.2f, fill = false))
        assertFalse(VideoRules.fillAfterPinch(0.8f, fill = true))
        assertTrue(VideoRules.fillAfterPinch(1.0f, fill = true))
        assertFalse(VideoRules.fillAfterPinch(1.05f, fill = false))
    }
    @Test fun holderAdoptsTheSameSessionOnce() {
        val released = mutableListOf<String>()
        val h = SessionHolder<String>(2) { released += it }
        h.park("a", "A")
        assertSame("A", h.adopt("a"))
        assertNull(h.adopt("a"))
        assertTrue(released.isEmpty())
    }
    @Test fun holderEvictsTheOldestBeyondItsCapAndReleasesOnlyUnadopted() {
        val released = mutableListOf<String>()
        val h = SessionHolder<String>(2) { released += it }
        h.park("a", "A"); h.park("b", "B"); h.park("c", "C")
        assertEquals(listOf("A"), released)
        assertEquals(2, h.size)
        assertTrue(h.releaseIfParked("b", "B"))
        assertFalse(h.releaseIfParked("b", "B"))        // already gone
        assertSame("C", h.adopt("c"))
        assertFalse(h.releaseIfParked("c", "C"))        // adopted: the timeout must not free it
        assertEquals(listOf("A", "B"), released)
    }
    @Test fun reparkingADifferentSessionReleasesTheOldOne() {
        val released = mutableListOf<String>()
        val h = SessionHolder<String>(2) { released += it }
        h.park("a", "A1"); h.park("a", "A2")
        assertEquals(listOf("A1"), released)
    }
    @Test fun clockFormats() {
        assertEquals("0:05", clockMs(5_400)); assertEquals("1:40", clockMs(100_000)); assertEquals("1:01:01", clockMs(3_661_000)); assertEquals("0:00", clockMs(-5))
    }
}
