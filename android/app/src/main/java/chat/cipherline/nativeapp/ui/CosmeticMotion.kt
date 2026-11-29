package chat.cipherline.nativeapp.ui

import kotlin.math.abs
import kotlin.math.floor

// Desktop `styles/profile-cosmetics.css` decoration loops, as functions of time (seconds). Every value is
// what the CSS animation would show at time t; under Reduce Motion (`still`) each returns the element's
// BASE style (CSS `animation: none`), e.g. a facet sweep is invisible and a traced constellation is drawn.
// `speed` = desktop `--pc-speed` (the item's speed option: 1 -> 1.6, 2 -> 1, 3 -> 0.6).
class Mo(val t: Double, val still: Boolean, val speed: Double = 1.0) {
    /** CSS `ease-in-out` = cubic-bezier(.42, 0, .58, 1). */
    private fun ease(x: Double): Double = cubic(.42, 0.0, .58, 1.0, x)

    /** 0..1..0 alternate with ease-in-out (`infinite alternate`); `delay` is the CSS animation-delay. */
    fun alt(dur: Double, delay: Double = 0.0): Double {
        val x = (t - delay) / dur; val c = floor(x); var f = x - c
        if (((c.toLong() % 2) + 2) % 2 == 1L) f = 1 - f
        return ease(f)
    }
    /** 0..1 linear repeat (`linear infinite`). */
    fun lin(dur: Double, delay: Double = 0.0): Double { val x = (t - delay) / dur; return x - floor(x) }
    private fun lerp(a: Double, b: Double, f: Double) = a + (b - a) * f

    fun breathe() = if (still) 1.0 else lerp(.55, 1.0, alt(5.2))
    /** pathLength-100 dash offset of `.pc-glint` (dasharray 5 95). */
    fun glint() = if (still) 0.0 else 100 - 100 * lin(9.0)
    /** `.pc-dashflow`: offset 0 -> -dash over dash * .42 s * speed. */
    fun dashflow(dash: Double) = if (still) 0.0 else -dash * lin(dash * .42 * speed)
    fun flicker() = if (still) 1.0 else steps(lin(2.3), FLICKER)
    fun neonFlicker() = if (still) 1.0 else steps(lin(4.1), NEON_FLICKER)
    /** `.pc-twinkle`: (opacity, scale). */
    fun twinkle(delay: Double = 0.0, dur: Double = 3.6): Pair<Double, Double> = if (still) 1.0 to 1.0 else alt(dur, delay).let { lerp(.25, 1.0, it) to lerp(.7, 1.05, it) }
    fun sway(delay: Double = 0.0) = if (still) 0.0 else lerp(-2.6, 2.6, alt(6.8 * speed, delay))
    /** `.pc-sway--long`: (rotate, skewX) degrees. */
    fun swayLong(delay: Double = 0.0): Pair<Double, Double> = if (still) 0.0 to 0.0 else alt(7.6 * speed, delay).let { lerp(-3.4, 2.4, it) to lerp(1.5, -1.5, it) }
    fun swayFan() = if (still) 0.0 else lerp(-2.0, 2.0, alt(9.0))
    fun bob() = if (still) 0.0 else lerp(1.5, -2.5, alt(4.6))
    /** `.pc-glide`: (translateY, rotate, scaleX). */
    fun glide(): Triple<Double, Double, Double> = if (still) Triple(0.0, 0.0, 1.0) else alt(8.0).let { Triple(lerp(1.0, -2.0, it), lerp(-2.2, 2.0, it), lerp(.97, 1.0, it)) }
    /** `.pc-spin` degrees (24 s; `--rev` 37 s reversed). */
    fun spin(rev: Boolean = false) = if (still) 0.0 else if (rev) -360 * lin(37 * speed) else 360 * lin(24 * speed)
    /** `.pc-orbit` degrees (30 s * speed); the counter-rotation is its negative. */
    fun orbit() = if (still) 0.0 else 360 * lin(30 * speed)
    /** `.pc-flap`: (scaleX, scaleY). */
    fun flap(delay: Double): Pair<Double, Double> = if (still) 1.0 to 1.0 else alt(.34, delay).let { lerp(1.0, .92, it) to lerp(1.0, .3, it) }
    /** `.pc-facet` opacity (base 0). */
    fun facet(delay: Double): Double {
        if (still) return 0.0
        val p = lin(7.2, delay)
        return when { p < .03 -> p / .03; p < .10 -> 1 - (p - .03) / .07; else -> 0.0 }
    }
    /** `.pc-trace` dash offset (pathLength 100, dasharray 100 100). */
    fun trace(delay: Double): Double {
        if (still) return 0.0
        val p = lin(9.3, delay)
        return when { p < .35 -> 100 * (1 - ease(p / .35)); p < .65 -> 0.0; else -> -100 * ease((p - .65) / .35) }
    }
    fun corona(delay: Double, dur: Double) = if (still) 1.0 else lerp(.62, 1.0, alt(dur, delay))

    companion object {
        private val FLICKER = listOf(0.0 to .92, .09 to .74, .17 to 1.0, .31 to .86, .44 to .97, .58 to .78, .66 to .95, .83 to .84)
        private val NEON_FLICKER = listOf(0.0 to 1.0, .71 to .35, .72 to 1.0, .74 to .2, .755 to .95, .88 to .55, .89 to 1.0)
        private fun steps(p: Double, k: List<Pair<Double, Double>>): Double { var v = k[0].second; for ((at, x) in k) if (p >= at) v = x; return v }
        /** Solve a CSS cubic-bezier timing function for progress x. */
        fun cubic(x1: Double, y1: Double, x2: Double, y2: Double, x: Double): Double {
            if (x <= 0) return 0.0; if (x >= 1) return 1.0
            fun bx(s: Double) = 3 * (1 - s) * (1 - s) * s * x1 + 3 * (1 - s) * s * s * x2 + s * s * s
            fun by(s: Double) = 3 * (1 - s) * (1 - s) * s * y1 + 3 * (1 - s) * s * s * y2 + s * s * s
            var lo = 0.0; var hi = 1.0; var s = x
            repeat(24) { val v = bx(s); if (abs(v - x) < 1e-5) return by(s); if (v < x) lo = s else hi = s; s = (lo + hi) / 2 }
            return by(s)
        }
    }
}
