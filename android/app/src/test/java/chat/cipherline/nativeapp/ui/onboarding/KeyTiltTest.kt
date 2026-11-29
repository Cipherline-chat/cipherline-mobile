package chat.cipherline.nativeapp.ui.onboarding

import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** The key sculpture's tilt maths (KeyTilt): clamp, recentre, calm = zero, smoothing, outputs. */
class KeyTiltTest {
    private fun run(raw: Pair<Float, Float>, ms: Int, from: TiltState = TiltState.ZERO, calm: Boolean = false): TiltState {
        var s = from
        repeat(ms / 16) { s = KeyTilt.step(s, raw.first, raw.second, 16f, calm) }
        return s
    }

    @Test fun restingPhoneStaysCentred() {
        val s = run(0f to 0f, 2000)
        assertEquals(0f, s.x); assertEquals(0f, s.y)
    }

    @Test fun smallTiltMovesProportionallyAndSigned() {
        val s = run(0.06f to -0.06f, 600)
        assertTrue(s.x > 0.1f && s.x < 0.25f, "x=${s.x}")
        assertTrue(s.y < -0.1f && s.y > -0.25f, "y=${s.y}")
    }

    @Test fun bigTiltIsClamped() {
        val s = run(3f to -3f, 800)
        assertTrue(s.x <= 1f && s.x > 0.95f, "x=${s.x}")
        assertTrue(s.y >= -1f && s.y < -0.95f, "y=${s.y}")
        // A single wild frame cannot overshoot either.
        val one = KeyTilt.step(TiltState.ZERO, 1000f, 1000f, 100f, false)
        assertTrue(one.x <= 1f && one.y <= 1f)
    }

    @Test fun heldTiltRecentres() {
        val tilted = run(0.2f to 0.2f, 500)
        assertTrue(tilted.x > 0.4f, "first it leans: ${tilted.x}")
        val later = run(0.2f to 0.2f, 20_000, tilted)
        assertTrue(abs(later.x) < 0.02f && abs(later.y) < 0.02f, "then it drifts home: ${later.x}, ${later.y}")
    }

    @Test fun calmIsExactlyZero() {
        val tilted = run(0.2f to -0.1f, 500)
        assertEquals(TiltState.ZERO, KeyTilt.step(tilted, 0.2f, -0.1f, 16f, calm = true))
        val s = run(0.3f to 0.3f, 1000, calm = true)
        assertEquals(TiltState.ZERO, s)
        assertEquals(0f, KeyTilt.sceneYaw(s)); assertEquals(0f, KeyTilt.lightX(s)); assertEquals(0f, KeyTilt.layerShiftX(s, 1f, 20f))
    }

    @Test fun lowPassSmoothsASingleFrame() {
        val one = KeyTilt.step(TiltState.ZERO, KeyTilt.MAX_RAD, 0f, 16f, false)
        assertTrue(one.x > 0f && one.x < 0.3f, "one frame only moves part way: ${one.x}")
    }

    @Test fun badSamplesAreIgnored() {
        val s = run(0.1f to 0.1f, 300)
        assertEquals(s, KeyTilt.step(s, Float.NaN, 0f, 16f, false))
    }

    @Test fun outputsScaleWithPose() {
        val full = TiltState(x = 1f, y = -1f)
        assertEquals(KeyTilt.SCENE_RAD, KeyTilt.sceneYaw(full))
        assertEquals(KeyTilt.SCENE_RAD, KeyTilt.scenePitch(full))
        assertEquals(10f, KeyTilt.layerShiftX(full, 0.5f, 20f))
        assertEquals(0f, KeyTilt.layerShiftX(full, 0f, 20f))
        assertTrue(KeyTilt.lightX(full) < 0f && KeyTilt.lightY(full) < 0f)
    }
}
