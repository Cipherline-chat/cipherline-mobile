package chat.cipherline.nativeapp.ui.onboarding

import kotlin.math.exp

/**
 * The phone's tilt → the key sculpture's motion, as ONE pure function (no Android types, unit-tested
 * in KeyTiltTest; mirrored 1:1 in iOS `KeyTilt` in KeySculpture.swift).
 *
 * Input is the device's rotation since the step appeared, in radians, about the screen's two axes
 * (`rawX`: turning the right edge away = positive; `rawY`: tipping the top edge away = positive).
 * The sensor code (KeySculpture.kt) only produces those two numbers; everything that shapes the
 * feel lives here:
 *  - a slow BASELINE follows the raw pose, so a held tilt drifts back to centre (recentre) and a
 *    phone put down on a desk ends up still;
 *  - the difference is scaled so [MAX_RAD] of tilt reaches the edge, and CLAMPED to -1..1;
 *  - a short low-pass smooths sensor noise;
 *  - calm mode (Reduce Motion / Background motion off) is always exactly zero.
 */
data class TiltState(val baseX: Float = 0f, val baseY: Float = 0f, val x: Float = 0f, val y: Float = 0f) {
    companion object { val ZERO = TiltState() }
}

object KeyTilt {
    /** Tilt (rad, ~17°) that reaches the edge of the range. */
    const val MAX_RAD = 0.30f
    /** Low-pass time constant for sensor noise (ms). */
    const val SMOOTH_MS = 110f
    /** Recentre time constant: a held pose drifts back to centre over a few seconds (ms). */
    const val RECENTRE_MS = 3200f
    /** How far the whole scene turns at full tilt (rad, ~16°): the depth layers part in parallax. */
    const val SCENE_RAD = 0.28f
    /** How far the highlight travels across the key at full tilt (sculpture units; the key is ~0.5 wide). */
    const val LIGHT_TRAVEL = 0.32f

    /** One filter step. [dtMs] is the frame time; a long gap (resume) is capped so nothing jumps. */
    fun step(s: TiltState, rawX: Float, rawY: Float, dtMs: Float, calm: Boolean): TiltState {
        if (calm) return TiltState.ZERO
        if (!rawX.isFinite() || !rawY.isFinite()) return s
        val dt = dtMs.coerceIn(0f, 100f)
        val kb = 1f - exp(-dt / RECENTRE_MS)
        val bx = s.baseX + (rawX - s.baseX) * kb
        val by = s.baseY + (rawY - s.baseY) * kb
        val tx = ((rawX - bx) / MAX_RAD).coerceIn(-1f, 1f)
        val ty = ((rawY - by) / MAX_RAD).coerceIn(-1f, 1f)
        val ks = 1f - exp(-dt / SMOOTH_MS)
        return TiltState(bx, by, (s.x + (tx - s.x) * ks).coerceIn(-1f, 1f), (s.y + (ty - s.y) * ks).coerceIn(-1f, 1f))
    }

    /** Scene rotation for a pose: (yaw about the vertical axis, pitch about the horizontal one), rad. */
    fun sceneYaw(s: TiltState): Float = s.x * SCENE_RAD
    fun scenePitch(s: TiltState): Float = -s.y * SCENE_RAD

    /** A flat layer's shift for a pose: [depth] 0 = pinned, 1 = foreground; [maxPx] at full tilt. */
    fun layerShiftX(s: TiltState, depth: Float, maxPx: Float): Float = s.x * depth * maxPx
    fun layerShiftY(s: TiltState, depth: Float, maxPx: Float): Float = s.y * depth * maxPx

    /** Where the highlight sits on the key (sculpture units, y up), like light sliding across metal. */
    fun lightX(s: TiltState): Float = 0f - s.x * LIGHT_TRAVEL   // (0 - x, not -x: no negative zero at rest)
    fun lightY(s: TiltState): Float = s.y * LIGHT_TRAVEL
}
