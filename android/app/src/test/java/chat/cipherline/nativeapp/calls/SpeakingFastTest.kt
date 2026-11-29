package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** speaking-fast: desktop's speakingAnalyser rule (-60 dBFS, instant attack, 300 ms release) on the phone's windows. */
class SpeakingFastTest {
    private val loud = 0.05
    private val quiet = 0.0001

    @Test fun thresholdIsDesktopsMinusSixtyDb() {
        assertEquals(0.001, SpeakingFast.THRESHOLD)
        assertEquals(-60.0, 20 * Math.log10(SpeakingFast.THRESHOLD), 1e-9)
        assertEquals(300L, SpeakingFast.RELEASE_MS)
    }

    @Test fun attackIsInstant() {
        val d = SpeakingFast.Detector()
        assertFalse(d.update(quiet, 0))
        assertTrue(d.update(loud, 30))
    }

    @Test fun exactlyAtThresholdIsNotSpeaking() {
        assertFalse(SpeakingFast.Detector().update(SpeakingFast.THRESHOLD, 0))
        assertTrue(SpeakingFast.Detector().update(SpeakingFast.THRESHOLD * 1.01, 0))
    }

    @Test fun releaseHangsThreeHundredMsFromTheFirstQuietWindow() {
        val d = SpeakingFast.Detector()
        d.update(loud, 0)
        assertTrue(d.update(quiet, 30))   // first quiet window starts the hang
        assertTrue(d.update(quiet, 200))
        assertTrue(d.update(quiet, 329))
        assertFalse(d.update(quiet, 330)) // 30 + 300
    }

    @Test fun aLoudWindowInsideTheHangCancelsTheRelease() {
        val d = SpeakingFast.Detector()
        d.update(loud, 0); d.update(quiet, 30); d.update(quiet, 250)
        assertTrue(d.update(loud, 270))
        assertTrue(d.update(quiet, 300))     // a NEW hang from 300
        assertTrue(d.update(quiet, 599))
        assertFalse(d.update(quiet, 600))
    }

    private fun rmsEnergy(rms: Double, ms: Double) = rms * rms * (ms * 48)   // samples at 48 kHz

    @Test fun sourceWindowsTenMsFramesIntoThirtyMsPolls() {
        var t = 0L
        val s = SpeakingFast.Source { t }
        for (i in 0 until 2) { t += 10; assertFalse(s.feedEnergy(rmsEnergy(loud, 10.0), 480, 10.0)) }
        t += 10
        assertTrue(s.feedEnergy(rmsEnergy(loud, 10.0), 480, 10.0)) // the third frame completes the 30 ms window: lit
        assertTrue(s.speaking)
    }

    @Test fun sourceReleasesAfterTheHang() {
        var t = 0L
        val s = SpeakingFast.Source { t }
        repeat(3) { t += 10; s.feedEnergy(rmsEnergy(loud, 10.0), 480, 10.0) }
        assertTrue(s.speaking)
        var offAt = -1L
        repeat(60) { t += 10; if (s.feedEnergy(rmsEnergy(quiet, 10.0), 480, 10.0) && offAt < 0) offAt = t }
        assertTrue(offAt in 330..360, "off at $offAt")
        assertFalse(s.speaking)
    }

    @Test fun framesThatStopArrivingReleaseThroughPoll() {
        var t = 0L
        val s = SpeakingFast.Source { t }
        repeat(3) { t += 10; s.feedEnergy(rmsEnergy(loud, 10.0), 480, 10.0) }
        assertFalse(s.poll(t + 20))        // a gap shorter than SILENT_AFTER_MS is not silence yet
        assertFalse(s.poll(t + 100)); assertTrue(s.speaking) // hang started at +100
        assertTrue(s.poll(t + 400)); assertFalse(s.speaking)
    }

    @Test fun mutedSilentFramesNeverLight() {
        var t = 0L
        val s = SpeakingFast.Source { t }
        repeat(100) { t += 10; assertFalse(s.feedEnergy(0.0, 480, 10.0)) }
        assertFalse(s.speaking)
        assertTrue(s.available(t))
    }

    @Test fun dbFeedMatchesTheThreshold() {
        var t = 0L
        val s = SpeakingFast.Source { t }
        repeat(3) { t += 10; s.feedDb(-61f, 10.0) }
        assertFalse(s.speaking)
        repeat(3) { t += 10; s.feedDb(-59f, 10.0) }
        assertTrue(s.speaking)
    }

    @Test fun sfuFlagIsOnlyTheFallback() {
        SpeakingFast.clear()
        assertTrue(SpeakingFast.effective("p1", true), "no audio read: the SFU flag decides")
        assertFalse(SpeakingFast.effective("p1", false))
        val s = SpeakingFast.source("p1")
        val now = System.currentTimeMillis()
        s.feedEnergy(0.0, 480, 40.0)       // audio is being read and it is silent
        assertFalse(SpeakingFast.effective("p1", true, now + 10), "audio says quiet: the lingering SFU flag must not light the ring")
        assertTrue(SpeakingFast.effective("p1", true, now + 5_000), "audio stopped arriving for a long while: back to the flag")
        SpeakingFast.clear()
    }

    @Test fun listenerFiresOnTransitionsOnly() {
        SpeakingFast.clear()
        var n = 0
        SpeakingFast.listener = { n++ }
        repeat(10) { SpeakingFast.feedDb("p2", -20f, 10.0) }
        assertEquals(1, n)
        SpeakingFast.listener = null
        SpeakingFast.clear()
    }

    /** Cost per 10 ms frame on the audio thread (JVM, includes the lock + the 30 ms window): printed, with a very loose bound. */
    @Test fun costPerFrameIsMicroseconds() {
        var t = 0L
        val s = SpeakingFast.Source { t }
        val n = 2_000_000
        repeat(200_000) { t += 10; s.feedEnergy(0.0025, 480, 10.0) } // warm up
        val t0 = System.nanoTime()
        for (i in 0 until n) { t += 10; s.feedEnergy(if (i % 300 < 100) 0.0025 else 0.0, 480, 10.0) }
        val ns = (System.nanoTime() - t0).toDouble() / n
        println("SpeakingFast.feedEnergy: %.0f ns per 10 ms frame".format(ns))
        assertTrue(ns < 20_000, "$ns ns per frame")
    }
}
