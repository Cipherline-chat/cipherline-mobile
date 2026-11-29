package chat.cipherline.nativeapp.design

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.runtime.MonotonicFrameClock
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** smooth-android: a fresh push's first frames may be long, but the slide's clock counts at most one refresh period for each of them. */
class PushWaitTest {
    /** Hands out frame times from [gapsMs] (the time since the previous frame), then 16 ms frames. */
    private class FakeClock(private val gapsMs: List<Long>) : MonotonicFrameClock {
        var t = 1_000_000_000L
        var i = 0
        override suspend fun <R> withFrameNanos(onFrame: (Long) -> R): R {
            val gap = gapsMs.getOrElse(i) { 16L }
            i++
            t += gap * 1_000_000L
            return onFrame(t)
        }
    }

    private fun run(gaps: List<Long>): List<Float> {
        val values = ArrayList<Float>()
        runBlocking(FakeClock(gaps)) {
            PushWait.animateCapped(0f, 1f, 0f, tween(400, easing = LinearEasing), null) { values.add(it) }
        }
        return values
    }

    @Test fun longEarlyFramesPauseTheSlideInsteadOfJumping() {
        // A 100 ms and a 60 ms frame right at the start (the page's first effects / first draw).
        val v = run(listOf(0, 100, 60, 16, 16))
        assertEquals(0f, v[0])
        // 60 Hz fallback (no view): each early step is at most 16.7 ms of a 400 ms linear slide.
        assertTrue(v[1] <= 16.7f / 400f + 1e-3f, "first visible step ${v[1]}")
        assertTrue(v[2] - v[1] <= 16.7f / 400f + 1e-3f, "second step ${v[2] - v[1]}")
        assertEquals(1f, v.last())
    }

    @Test fun afterTheEarlyFramesTimeRunsNormally() {
        // Frame 6 is long: past the early window, so it counts in full (the slide keeps its real-time length).
        val v = run(listOf(0, 16, 16, 16, 16, 100))
        val step = v[5] - v[4]
        assertTrue(step > 90f / 400f, "late long frame counted in full: $step")
        assertEquals(1f, v.last())
    }

    @Test fun ordinaryFramesMatchAPlainTween() {
        val v = run(List(40) { if (it == 0) 0L else 16L })
        // 16 ms frames are under the cap: frame k is at k*16 ms of 400.
        assertEquals(16f / 400f, v[1], 1e-3f)
        assertEquals(80f / 400f, v[5], 1e-3f)
        assertEquals(1f, v.last())
    }
}
