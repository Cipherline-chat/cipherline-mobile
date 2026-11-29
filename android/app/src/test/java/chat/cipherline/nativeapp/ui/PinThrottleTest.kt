package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class PinThrottleTest {
    private val boot = 1_000_000_000L

    @Test fun firstFiveWrongPinsAreFreeThenBackoffDoubles() {
        assertEquals(0, PinThrottle.lockoutFor(4))
        assertEquals(30_000, PinThrottle.lockoutFor(5))
        assertEquals(60_000, PinThrottle.lockoutFor(6))
        assertEquals(120_000, PinThrottle.lockoutFor(7))
        assertEquals(PinThrottle.MAX_MS, PinThrottle.lockoutFor(40))   // capped, no overflow
    }

    @Test fun lockoutCountsDownOnTheMonotonicClock() {
        var s = ThrottleState()
        for (i in 1..5) s = PinThrottle.onFailure(s, 10_000L * i, boot)
        assertEquals(5, s.failures)
        assertEquals(30_000, PinThrottle.remainingMs(s, 50_000, boot))
        assertEquals(10_000, PinThrottle.remainingMs(s, 70_000, boot))
        assertEquals(0, PinThrottle.remainingMs(s, 80_000, boot))
    }

    @Test fun theCountSurvivesAnExpiredLockoutSoTheNextMissIsLonger() {
        var s = ThrottleState()
        for (i in 1..5) s = PinThrottle.onFailure(s, 1_000L * i, boot)
        s = PinThrottle.onFailure(s, 100_000, boot)                       // first miss after the 30 s wait
        assertEquals(60_000, PinThrottle.remainingMs(s, 100_000, boot))
    }

    @Test fun restartingTheProcessKeepsTheStateBecauseItIsPersisted() {
        var s = ThrottleState()
        for (i in 1..6) s = PinThrottle.onFailure(s, 5_000L * i, boot)
        val back = PinThrottle.decode(PinThrottle.encode(s))
        assertEquals(s, back)
        assertEquals(60_000 - 1_000, PinThrottle.remainingMs(back, 30_000 + 1_000, boot))
    }

    @Test fun aRebootRestartsTheLockoutInFullAndAWallClockJumpNeverShortensIt() {
        var s = ThrottleState()
        for (i in 1..5) s = PinThrottle.onFailure(s, 500_000L + i, boot)
        // reboot: elapsedRealtime is small again
        assertEquals(30_000, PinThrottle.remainingMs(s, 3_000, boot + 400_000))
        val re = PinThrottle.reanchor(s, 3_000, boot + 400_000)
        assertEquals(30_000, PinThrottle.remainingMs(re, 3_000, boot + 400_000))
        assertEquals(20_000, PinThrottle.remainingMs(re, 13_000, boot + 400_000))
        // clock moved forward an hour in the same boot: treated as "not provably the same boot" = full wait, never less
        assertEquals(30_000, PinThrottle.remainingMs(s, 510_000, boot + 3_600_000))
    }

    @Test fun tamperedOrGarbledStorageReadsAsLockedNotAsClean() {
        for (bad in listOf("", "x", "1|2|3", "-1|0|0|0|0", "a|b|c|d|e")) {
            val s = PinThrottle.decode(bad)
            assertTrue(s.failures >= PinThrottle.FREE_ATTEMPTS, bad)
            assertTrue(PinThrottle.remainingMs(s, 5, boot) > 0, bad)
        }
        assertEquals(ThrottleState(), PinThrottle.decode(null))
    }
}
