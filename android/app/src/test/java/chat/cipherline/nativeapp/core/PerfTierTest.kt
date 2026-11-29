package chat.cipherline.nativeapp.core

import org.junit.Assert.assertEquals
import org.junit.Test

/** The decide table, same cases as iOS `PerfTierTests` (low RAM / Battery Saver / thermal / override). */
class PerfTierTest {
    private fun d(low: Boolean = false, save: Boolean = false, th: Int = 0, o: String? = null) = PerfTier.decide(low, save, th, o)

    @Test fun capablePhoneIsFull() = assertEquals(PerfTier.Full, d())
    @Test fun lightAndModerateHeatDoNotChangeTheLook() { assertEquals(PerfTier.Full, d(th = 1)); assertEquals(PerfTier.Full, d(th = 2)) }
    @Test fun lowEndIsLite() = assertEquals(PerfTier.Lite, d(low = true))
    @Test fun batterySaverIsLite() = assertEquals(PerfTier.Lite, d(save = true))
    @Test fun severeHeatIsLiteOnACapablePhoneStillOnALowEndOne() { assertEquals(PerfTier.Lite, d(th = 3)); assertEquals(PerfTier.Still, d(low = true, th = 3)) }
    @Test fun criticalAndWorseIsStill() { for (t in 4..6) { assertEquals(PerfTier.Still, d(th = t)); assertEquals(PerfTier.Still, d(low = true, save = true, th = t)) } }
    @Test fun overrideWinsOverEverything() { assertEquals(PerfTier.Full, d(low = true, save = true, th = 6, o = "full")); assertEquals(PerfTier.Still, d(o = "STILL")); assertEquals(PerfTier.Lite, d(o = "lite")) }
    @Test fun unknownOverrideIsIgnored() = assertEquals(PerfTier.Full, d(o = "turbo"))
    @Test fun onlyFullDrawsLoopsAndBlur() { assertEquals(true, PerfTier.Full.liveBlur && PerfTier.Full.decorativeLoops); for (t in listOf(PerfTier.Lite, PerfTier.Still)) assertEquals(false, t.liveBlur || t.decorativeLoops) }
}
