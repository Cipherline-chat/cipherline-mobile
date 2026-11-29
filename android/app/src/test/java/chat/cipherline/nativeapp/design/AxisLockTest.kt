package chat.cipherline.nativeapp.design

import kotlin.test.Test
import kotlin.test.assertEquals

class AxisLockTest {
    private val slop = 20f

    private fun run(vararg moves: Pair<Float, Float>): DragAxis {
        val t = AxisTracker(slop)
        for ((x, y) in moves) t.add(x, y)
        return t.axis
    }

    @Test fun insideSlopIsUndecided() {
        assertEquals(DragAxis.Undecided, run(5f to 5f, 5f to 5f, 3f to 3f))
    }

    @Test fun decisionTableByAngle() {
        // (dx, dy) after one big move, angle from the horizontal in the name.
        val table = listOf(
            Triple(100f, 0f, DragAxis.Horizontal),     // 0 deg
            Triple(-100f, 0f, DragAxis.Horizontal),    // 0 deg, leftwards
            Triple(100f, 27f, DragAxis.Horizontal),    // 15 deg
            Triple(100f, 58f, DragAxis.Horizontal),    // 30 deg
            Triple(100f, 100f, DragAxis.Horizontal),   // 45 deg: the old behaviour gave this to the list
            Triple(100f, 119f, DragAxis.Horizontal),   // just inside the 1.2 line
            Triple(100f, 125f, DragAxis.Vertical),     // just outside
            Triple(100f, 173f, DragAxis.Vertical),     // 60 deg
            Triple(10f, 100f, DragAxis.Vertical),      // near vertical
            Triple(0f, -100f, DragAxis.Vertical),      // straight up
        )
        for ((dx, dy, want) in table) assertEquals(want, AxisRule.decide(dx, dy, slop), "dx=$dx dy=$dy")
    }

    @Test fun decidesOnceAndLocks() {
        // Starts clearly horizontal, then drifts vertical: stays horizontal (no jitter).
        assertEquals(DragAxis.Horizontal, run(40f to 5f, 0f to 300f))
        // Starts vertical, then drifts sideways: stays vertical.
        assertEquals(DragAxis.Vertical, run(5f to 40f, 300f to 0f))
    }

    @Test fun decidesFromAccumulatedSmallMoves() {
        // Many tiny events (a slow drag) add up past the slop on the diagonal-ish line.
        val moves = Array(10) { 3f to 2f }
        assertEquals(DragAxis.Horizontal, run(*moves))
        val steep = Array(10) { 1f to 3f }
        assertEquals(DragAxis.Vertical, run(*steep))
    }

    @Test fun slopIsPerAxisEdge() {
        assertEquals(DragAxis.Undecided, run(19f to 19f))
        assertEquals(DragAxis.Horizontal, run(20f to 19f))
        assertEquals(DragAxis.Vertical, run(5f to 20f))
    }

    @Test fun secondFingerIgnores() {
        val t = AxisTracker(slop)
        t.add(50f, 0f)
        t.ignore()
        assertEquals(DragAxis.Ignored, t.axis)
    }

    @Test fun tickerOneTickPerPageCrossed() {
        val t = PageTicker(0)
        assertEquals(0, t.onPosition(0f))
        assertEquals(0, t.onPosition(0.4f))      // not yet past the line
        assertEquals(0, t.onPosition(0.55f))     // past the rounding line but inside the hysteresis
        assertEquals(1, t.onPosition(0.65f))     // page 1
        assertEquals(0, t.onPosition(1f))        // settling onto it: no second tick
        assertEquals(1, t.onPosition(1.7f))      // page 2
        assertEquals(1, t.onPosition(0.9f))  // back from 2 to 1 (0.9 is 1.1 away from page 2)
        assertEquals(0, t.onPosition(0.9f))      // same place: never double-fires
    }

    @Test fun wobbleOnTheBoundaryDoesNotBuzzRepeatedly() {
        val t = PageTicker(0)
        var ticks = 0
        for (p in listOf(0.45f, 0.52f, 0.48f, 0.55f, 0.5f, 0.58f, 0.49f)) ticks += t.onPosition(p)
        assertEquals(0, ticks)
        ticks += t.onPosition(0.7f)
        assertEquals(1, ticks)
    }

    @Test fun fastFlingAcrossThreePagesEarnsThreeTicks() {
        val t = PageTicker(0)
        // The pager was sampled at page 0 and then at 3.0 (two frames dropped / conflated snapshot).
        assertEquals(3, t.onPosition(3f))
        assertEquals(3, TickPace.count(3))
    }

    @Test fun flingSampledEveryFrameStillOneTickPerPage() {
        val t = PageTicker(0)
        var ticks = 0
        var pos = 0f
        while (pos < 3f) { pos = minOf(3f, pos + 0.13f); ticks += t.onPosition(pos) }
        assertEquals(3, ticks)
    }

    @Test fun interruptedFlingCountsFromWhereItStopped() {
        val t = PageTicker(0)
        assertEquals(2, t.onPosition(2f))   // fling heading for 3...
        assertEquals(1, t.onPosition(1f))   // ...caught and dragged back
        assertEquals(1, t.onPosition(2f))
    }

    @Test fun mutedMoveEarnsNothingButIsRemembered() {
        val t = PageTicker(0)
        assertEquals(0, t.onPosition(2f, muted = true))   // tab tap: the pill already buzzed
        assertEquals(1, t.onPosition(3f))                 // the next swipe counts from page 2
    }

    @Test fun paceIsBounded() {
        assertEquals(0, TickPace.count(0))
        assertEquals(TickPace.MAX, TickPace.count(9))
    }
}
