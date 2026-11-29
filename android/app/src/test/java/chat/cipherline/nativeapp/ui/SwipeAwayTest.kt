package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** When a sideways drag on a notice commits to a dismissal (plain JVM). */
class SwipeAwayTest {
    private val d = 3f           // px per dp
    private val w = 1000f        // 30% = 300px; the 120dp cap is 360px -> 300px

    @Test fun aShortDragSnapsBack() { assertFalse(swipeAwayCommits(100f, w, d)); assertFalse(swipeAwayCommits(-100f, w, d)) }
    @Test fun pastAThirdOfTheWidthDismissesEitherWay() { assertTrue(swipeAwayCommits(300f, w, d)); assertTrue(swipeAwayCommits(-320f, w, d)) }
    @Test fun aWideNoticeIsCappedAt120dp() { assertTrue(swipeAwayCommits(360f, 3000f, d)); assertFalse(swipeAwayCommits(350f, 3000f, d)) }
    @Test fun aTinyChipStillNeedsAReal24dpDrag() { assertFalse(swipeAwayCommits(60f, 90f, d)); assertTrue(swipeAwayCommits(72f, 90f, d)) }
}
