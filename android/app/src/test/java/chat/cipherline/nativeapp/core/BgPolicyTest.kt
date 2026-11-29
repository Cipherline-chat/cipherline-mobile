package chat.cipherline.nativeapp.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** bg-battery: a backgrounded app stops doing the thing; a retry cannot run for ever. */
class BgPolicyTest {
    // ── wake retry ───────────────────────────────────────────────────────────────────
    @Test fun `a retry never runs while the app is on screen`() =
        assertEquals(WakeRetryPolicy.Before.SkipForeground, WakeRetryPolicy.before(1, 0, true))

    @Test fun `the guard runs at most MAX_ATTEMPTS times`() {
        for (a in 1..WakeRetryPolicy.MAX_ATTEMPTS) assertEquals(WakeRetryPolicy.Before.Run, WakeRetryPolicy.before(a, 0, false), "attempt $a")
        assertEquals(WakeRetryPolicy.Before.GiveUp, WakeRetryPolicy.before(WakeRetryPolicy.MAX_ATTEMPTS + 1, 0, false))
        // after the last allowed attempt fails it is not retried again
        assertEquals(WakeRetryPolicy.After.GiveUp, WakeRetryPolicy.after(false, WakeRetryPolicy.MAX_ATTEMPTS, 1))
        assertEquals(WakeRetryPolicy.After.Retry, WakeRetryPolicy.after(false, WakeRetryPolicy.MAX_ATTEMPTS - 1, 1))
    }

    @Test fun `the hourly budget caps retries across pushes`() {
        assertEquals(WakeRetryPolicy.Before.GiveUp, WakeRetryPolicy.before(1, WakeRetryPolicy.HOURLY_RUNS.toLong(), false))
        assertEquals(WakeRetryPolicy.After.GiveUp, WakeRetryPolicy.after(false, 1, WakeRetryPolicy.HOURLY_RUNS.toLong()))
        assertEquals(WakeRetryPolicy.After.Done, WakeRetryPolicy.after(true, 1, 99))
    }

    /** The failure the owner's phone shows: the network says connected, every pass fails, and pushes keep arriving. Before: 8 full passes per push, unbounded per hour. */
    @Test fun `a hostile network plus a busy account is bounded per hour`() {
        var runsThisHour = 0L
        var passes = 0
        repeat(30) { /* 30 pushes in the hour, each re-arms a guard */
            var attempt = 1
            while (WakeRetryPolicy.before(attempt, runsThisHour, false) == WakeRetryPolicy.Before.Run) {
                passes++; runsThisHour++
                if (WakeRetryPolicy.after(false, attempt, runsThisHour) != WakeRetryPolicy.After.Retry) break
                attempt++
            }
        }
        assertTrue(passes <= WakeRetryPolicy.HOURLY_RUNS, "passes=$passes")
        val before = 30 * 8 // the old policy: MAX_ATTEMPTS = 8, no budget
        assertTrue(passes * 10 < before)
    }

    // ── orphan call service ──────────────────────────────────────────────────────────
    @Test fun `a call service with no call stops after the grace and not before`() {
        val w = IdleWatch(ServiceWatch.CALL_ORPHAN_GRACE_MS)
        assertFalse(w.shouldStop(false, 0))
        assertFalse(w.shouldStop(false, ServiceWatch.CALL_ORPHAN_GRACE_MS - 1))
        assertTrue(w.shouldStop(false, ServiceWatch.CALL_ORPHAN_GRACE_MS))
    }

    @Test fun `a call coming up inside the grace resets it`() {
        val w = IdleWatch(20_000)
        assertFalse(w.shouldStop(false, 0)); assertFalse(w.shouldStop(false, 15_000))
        assertFalse(w.shouldStop(true, 16_000))     // Securing / InCall
        assertFalse(w.shouldStop(false, 30_000))    // a new idle stretch starts here
        assertFalse(w.shouldStop(false, 49_000)); assertTrue(w.shouldStop(false, 50_000))
    }

    @Test fun `a call that never ends keeps its service`() {
        val w = IdleWatch(20_000)
        for (t in 0..(8 * 3600) step 30) assertFalse(w.shouldStop(true, t * 1000L))
    }

    // ── history transfer service ─────────────────────────────────────────────────────
    @Test fun `bytes that keep moving never stall`() {
        val w = StallWatch(ServiceWatch.TRANSFER_STALL_MS)
        var t = 0L
        for (i in 0 until 400) { assertFalse(w.stalled(i * 1000L, t)); t += ServiceWatch.TICK_MS }
    }

    @Test fun `a transfer whose bytes stop for the stall window ends`() {
        val w = StallWatch(ServiceWatch.TRANSFER_STALL_MS)
        assertFalse(w.stalled(5_000, 0))
        var t = 0L; var stoppedAt = -1L
        while (t < 3 * 3600_000L && stoppedAt < 0) { t += ServiceWatch.TICK_MS; if (w.stalled(5_000, t)) stoppedAt = t }
        assertEquals(ServiceWatch.TRANSFER_STALL_MS, stoppedAt)
        // the stall window is longer than the core's own 15-minute pause cap and far shorter than the old 2-hour wake lock
        assertTrue(ServiceWatch.TRANSFER_STALL_MS > 15 * 60_000L && ServiceWatch.TRANSFER_STALL_MS < 2 * 3600_000L)
    }

    @Test fun `a resume after a pause starts a new window`() {
        val w = StallWatch(20 * 60_000L)
        assertFalse(w.stalled(10, 0)); assertFalse(w.stalled(10, 19 * 60_000L))
        assertFalse(w.stalled(11, 19 * 60_000L + 1))
        assertFalse(w.stalled(11, 38 * 60_000L)); assertTrue(w.stalled(11, 39 * 60_000L + 1))
    }
}
