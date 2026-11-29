package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals

/** Lifecycle of the alone-in-a-call timer. Plain JVM (no Android, no coroutines). */
class SoloTimerTest {
    private val solo = 15 * 60_000L
    private val grace = 10_000L

    @Test fun warnsAfterTheSoloWindowThenLeavesAfterTheGrace() {
        val t = SoloTimer(solo, grace); t.update(1, 0)
        assertEquals(SoloTimer.Action.None, t.poll(solo - 1))
        assertEquals(SoloTimer.Action.Warn, t.poll(solo))
        assertEquals(SoloTimer.Action.None, t.poll(solo + grace - 1))
        assertEquals(SoloTimer.Action.Leave, t.poll(solo + grace))
    }
    @Test fun someoneJoiningDuringTheCountdownCancelsIt() {
        val t = SoloTimer(solo, grace); t.update(1, 0); t.poll(solo)
        t.update(2, solo + 3_000)
        assertEquals(SoloTimer.Action.None, t.poll(solo + grace + 1))
    }
    @Test fun leavingDuringTheCountdownNeverFires() {
        val t = SoloTimer(solo, grace); t.update(1, 0); assertEquals(SoloTimer.Action.Warn, t.poll(solo))
        t.cancel()
        assertEquals(SoloTimer.Action.None, t.poll(solo + grace + 1))
        t.update(1, solo + 5_000)
        assertEquals(SoloTimer.Action.None, t.poll(solo * 3))
    }
    @Test fun aCancelledTimerNeverWarns() {
        val t = SoloTimer(solo, grace); t.update(1, 0); t.cancel()
        assertEquals(SoloTimer.Action.None, t.poll(solo * 2))
    }
    @Test fun notAloneNeverArms() {
        val t = SoloTimer(solo, grace); t.update(3, 0)
        assertEquals(SoloTimer.Action.None, t.poll(solo * 2))
    }
}
