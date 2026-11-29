package chat.cipherline.nativeapp.design

import androidx.compose.ui.graphics.Color
import kotlin.math.pow

/**
 * Role / username colours as TEXT (desktop utils/roleColor.ts readableNameColor), light-theme sweep: Dark shows a role colour
 * exactly as picked (`nameMinContrast` 1); a light theme keeps the hue + saturation and darkens it (a dark one with a floor
 * lightens it) until it clears the theme's `nameMinContrast` against the hardest of page / panel / sunk well. Pure (unit-tested
 * in `NameColorTest`); twin of iOS `ClNameColor`.
 */
object ClNameColor {
    fun luminance(c: Color): Double {
        fun ch(v: Float): Double { val d = v.toDouble(); return if (d <= 0.03928) d / 12.92 else ((d + 0.055) / 1.055).pow(2.4) }
        return 0.2126 * ch(c.red) + 0.7152 * ch(c.green) + 0.0722 * ch(c.blue)
    }
    fun contrast(a: Color, b: Color): Double { val x = luminance(a); val y = luminance(b); return (maxOf(x, y) + 0.05) / (minOf(x, y) + 0.05) }

    private fun hsl(c: Color): Triple<Double, Double, Double> {
        val r = c.red.toDouble(); val g = c.green.toDouble(); val b = c.blue.toDouble()
        val mx = maxOf(r, g, b); val mn = minOf(r, g, b); val l = (mx + mn) / 2
        if (mx == mn) return Triple(0.0, 0.0, l)
        val d = mx - mn; val s = if (l > 0.5) d / (2 - mx - mn) else d / (mx + mn)
        val h = when (mx) { r -> (g - b) / d + (if (g < b) 6 else 0); g -> (b - r) / d + 2; else -> (r - g) / d + 4 } / 6
        return Triple(h, s, l)
    }
    private fun rgb(h: Double, s: Double, l: Double): Color {
        if (s == 0.0) return Color(l.toFloat(), l.toFloat(), l.toFloat())
        fun hue(p: Double, q: Double, t0: Double): Double {
            var t = t0; if (t < 0) t += 1; if (t > 1) t -= 1
            return when { t < 1.0 / 6 -> p + (q - p) * 6 * t; t < 0.5 -> q; t < 2.0 / 3 -> p + (q - p) * (2.0 / 3 - t) * 6; else -> p }
        }
        val q = if (l < 0.5) l * (1 + s) else l + s - l * s; val p = 2 * l - q
        return Color(hue(p, q, h + 1.0 / 3).toFloat(), hue(p, q, h).toFloat(), hue(p, q, h - 1.0 / 3).toFloat())
    }

    /** The readable shade of [color] for text on [grounds] (page, panel, sunk well), or [color] itself when it clears. */
    fun readable(color: Color, minRatio: Double, grounds: List<Color>): Color {
        if (minRatio <= 1 || grounds.isEmpty()) return color
        val light = luminance(grounds.getOrElse(1) { grounds[0] }) > 0.4
        val bg = grounds.reduce { a, b -> if ((luminance(b) < luminance(a)) == light) b else a }
        if (contrast(color, bg) >= minRatio) return color
        val (h, s, _) = hsl(color)
        var lo = 0.0; var hi = 1.0
        repeat(24) {
            val mid = (lo + hi) / 2
            val ok = contrast(rgb(h, s, mid), bg) >= minRatio
            if (light) { if (ok) lo = mid else hi = mid } else { if (ok) hi = mid else lo = mid }
        }
        return rgb(h, s, if (light) lo else hi)
    }
}

/** A role / username colour (`#rrggbb`) as text on the theme on screen (Dark inside an island: pass [island]). Null for none. */
fun readableNameColor(c: Color?, island: Boolean = false): Color? {
    c ?: return null
    val p = if (island) ClTheme.island else ClTheme.palette
    return ClNameColor.readable(c, p.nameMinContrast.toDouble(), listOf(p.tokens.colorsAbyss, p.tokens.colorsDeep, p.tokens.colorsSink))
}
