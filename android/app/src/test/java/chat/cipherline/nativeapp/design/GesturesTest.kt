package chat.cipherline.nativeapp.design

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** gestures lane: the release rule for page / panel swipes (#158) and the nav pill's scrub slots (#166). */
class GesturesTest {
    private val w = 360f   // a 360 dp wide phone

    @Test fun slowShortDragCommitsPastTheFraction() {
        // A slow drag (no fling) of 80 dp = 0.22 of the width commits; 0.35 of the width was needed before.
        assertTrue(SwipeCommit.commits(travel = 80f / w, shown = 80f / w, velocityDps = 50f, widthDp = w))
        assertFalse(SwipeCommit.commits(travel = 70f / w, shown = 70f / w, velocityDps = 50f, widthDp = w))
    }

    @Test fun flingCommitsAtThePlatformSpeedOnceItMoved() {
        assertTrue(SwipeCommit.commits(travel = 20f / w, shown = 20f / w, velocityDps = 400f, widthDp = w))
        assertFalse(SwipeCommit.commits(travel = 20f / w, shown = 20f / w, velocityDps = 399f, widthDp = w))
        // A twitch (under 16 dp since the claim) is not a fling.
        assertFalse(SwipeCommit.commits(travel = 10f / w, shown = 10f / w, velocityDps = 2000f, widthDp = w))
    }

    @Test fun flingBackCancelsEvenFarIn() {
        assertFalse(SwipeCommit.commits(travel = 0.6f, shown = 0.6f, velocityDps = -400f, widthDp = w))
        // A slow drift back past the fraction still commits (only a real fling back cancels).
        assertTrue(SwipeCommit.commits(travel = 0.5f, shown = 0.5f, velocityDps = -100f, widthDp = w))
    }

    @Test fun caughtMidExitCountsWhereThePageIs() {
        // A page caught while still sliding (shown 0.3 already) commits on a slow drag even if this gesture moved it little.
        assertTrue(SwipeCommit.commits(travel = 0.05f, shown = 0.3f, velocityDps = 0f, widthDp = w))
    }

    @Test fun scrubSlotsFollowTheButtons() {
        // Pill: border 1.5 + pad 6, then 4 buttons of 54 with 4 gaps. Button centres at 34.5, 92.5, 150.5, 208.5 dp.
        assertEquals(0, NavScrub.slotAt(0f, 4))
        assertEquals(0, NavScrub.slotAt(30.5f, 4))
        assertEquals(0, NavScrub.slotAt(59f, 4))
        assertEquals(1, NavScrub.slotAt(60f, 4))
        assertEquals(1, NavScrub.slotAt(88.5f, 4))
        assertEquals(2, NavScrub.slotAt(146.5f, 4))
        assertEquals(3, NavScrub.slotAt(204.5f, 4))
        assertEquals(3, NavScrub.slotAt(500f, 4))
        assertEquals(0, NavScrub.slotAt(-50f, 4))
    }
}
