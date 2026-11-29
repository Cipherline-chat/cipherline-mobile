package chat.cipherline.nativeapp.core

import kotlin.math.sqrt
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class NotifArtBadgeTest {
    @Test fun proportionsAre32PercentWith3PercentRing() {
        val g = NotifArt.badgeGeo(256f)
        assertEquals(256 * 0.32f, g.side, 0.001f)
        assertEquals(256 * 0.03f, g.ringPad, 0.001f)
        assertEquals(g.side * 0.3f, g.ringRadius, 0.001f)
    }

    @Test fun badgeSitsTopLeftAndInsideTheCircle() {
        for (size in listOf(96f, 192f, 256f, 512f)) {
            val g = NotifArt.badgeGeo(size)
            val mid = g.boxLeft + g.side / 2
            assertTrue(mid < size / 2, "centre is left of the middle")
            assertEquals(g.boxLeft, g.boxTop, 0.001f)
            val c = size / 2
            val half = g.side / 2 + g.ringPad
            // farthest painted point of the ring (its rounded corner, along the diagonal) from the circle centre
            val farthest = (c - mid) * sqrt(2f) + (half - g.ringRadius) * sqrt(2f) + g.ringRadius
            assertTrue(farthest <= c + 0.01f, "ring corner inside the circle at $size")
            assertTrue(g.boxLeft - g.ringPad >= 0f)
        }
    }

    @Test fun badgeIsOppositeTheBottomRightAppIcon() {
        val g = NotifArt.badgeGeo(256f)
        assertTrue(g.boxLeft + g.side < 256f / 2 + g.side, "does not reach the bottom-right quadrant corner")
        assertTrue(g.boxLeft + g.side / 2 < 128f && g.boxTop + g.side / 2 < 128f)
    }
}
