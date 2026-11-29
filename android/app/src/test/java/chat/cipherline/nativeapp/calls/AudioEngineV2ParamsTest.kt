package chat.cipherline.nativeapp.calls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The `voice.*` rows -> engine settings mapping must be desktop's `engineSettingsFor` (apps/desktop/src/utils/clAudioSettings.ts). */
class AudioEngineV2ParamsTest {
    @Test fun noiseModeMapsOffAndLightOnly() {
        assertEquals(0, AudioEngineV2.mapParams("off", true, 100f).noise)
        assertEquals(1, AudioEngineV2.mapParams("light", true, 100f).noise)
        assertEquals("a stored strong reads as Light on phones", 1, AudioEngineV2.mapParams("strong", true, 100f).noise)
        assertFalse(AudioEngineV2.mapParams("strong", false, 100f).original)
        assertEquals("light", AudioEngineV2.normalizeNoiseMode("strong"))
        assertEquals("off", AudioEngineV2.normalizeNoiseMode("off"))
        assertEquals("light", AudioEngineV2.normalizeNoiseMode("light"))
        assertEquals(1, AudioEngineV2.mapParams("anything-else", true, 100f).noise)
    }

    @Test fun micVolumeFollowsTheDesktopSliderLawWithAutoGainOffAndIsAPreGainWithItOn() {
        assertEquals(-7.53f, AudioEngineV2.mapParams("light", false, 50f).manualGainDb, 0.01f) // (0.5)^1.25 = -7.53 dB, not -6.02
        assertEquals(7.53f, AudioEngineV2.mapParams("light", false, 200f).manualGainDb, 0.01f)
        assertEquals(0f, AudioEngineV2.mapParams("light", false, 100f).manualGainDb, 0f)
        assertEquals(-40f, AudioEngineV2.mapParams("light", false, 0f).manualGainDb, 0f)
    }

    @Test fun micVolumeStillWorksWithAutoGainOnAsAPreLevellerGain() {
        val at100 = AudioEngineV2.mapParams("light", true, 100f)
        assertTrue(at100.autoGain); assertEquals("100 % is exactly 0 dB, the bit-identical path", 0f, at100.manualGainDb, 0f)
        val at150 = AudioEngineV2.mapParams("light", true, 150f)
        assertTrue(at150.autoGain); assertTrue("150 % is a positive pre-gain: ${at150.manualGainDb}", at150.manualGainDb > 0f)
        assertEquals(AudioEngineV2.mapParams("light", false, 150f).manualGainDb, at150.manualGainDb, 0f) // one slider law either way
        assertEquals(7.53f, AudioEngineV2.mapParams("light", true, 200f).manualGainDb, 0.01f)
        assertTrue(AudioEngineV2.mapParams("light", true, 50f).manualGainDb < 0f)
        assertFalse("auto gain on is never the original-sound bypass", AudioEngineV2.mapParams("off", true, 150f).original)
    }

    @Test fun originalSoundIsATrueBypassOnlyWithNothingOn() {
        assertTrue(AudioEngineV2.mapParams("off", false, 100f).original)
        assertFalse(AudioEngineV2.mapParams("off", true, 100f).original)
        assertFalse(AudioEngineV2.mapParams("light", false, 100f).original)
        assertFalse(AudioEngineV2.mapParams("off", false, 120f).original)
        assertFalse("a gate that is on prevents the bypass", AudioEngineV2.mapParams("off", false, 100f, gateOn = true).original)
    }

    @Test fun manualGateIsOffByDefaultAndClampedToTheDesktopRange() {
        val d = AudioEngineV2.mapParams("light", true, 100f)
        assertFalse(d.gateOn); assertEquals(-55f, d.gateDb, 0f)
        assertEquals(-80f, AudioEngineV2.mapParams("light", true, 100f, true, -200f).gateDb, 0f)
        assertEquals(-20f, AudioEngineV2.mapParams("light", true, 100f, true, 5f).gateDb, 0f)
        assertEquals(-55f, AudioEngineV2.mapParams("light", true, 100f, true, Float.NaN).gateDb, 0f)
        assertEquals(-62f, AudioEngineV2.mapParams("light", true, 100f, true, -61.6f).gateDb, 0f)
    }

    @Test fun delaysAreTheDesktopFigures() {
        assertEquals(11, AudioEngineV2.lightLatencyMs()) // 480 + 45 samples
    }

    @Test fun receiveLevelerTargetIsDesktops() {
        assertEquals(-15.0, ReceiveLeveler.TARGET_DB, 0.0)
    }
}
