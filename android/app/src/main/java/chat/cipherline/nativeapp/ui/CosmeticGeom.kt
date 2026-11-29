package chat.cipherline.nativeapp.ui

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.vector.PathParser
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.acos
import kotlin.math.cos
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin

// Shared maths for the cosmetics art — a line-for-line port of desktop `components/cosmetics/geometry.ts` and
// `colour.ts`, so the decoration paths and the seeded art come out identical (same PRNG, same Bezier ribbons,
// same status-dot gap). Geometry is in desktop's 100-unit avatar box; numbers are Double where a seeded
// decision depends on them (so a threshold lands on the same side as in JavaScript).

// ── colour ───────────────────────────────────────────────────────────────────────────────────────
data class Hsl(val h: Double, val s: Double, val l: Double)

fun hexToHsl(hex: String): Hsl {
    val n = hex.trim().removePrefix("#").toLong(16)
    return rgbToHsl(((n shr 16) and 255).toInt(), ((n shr 8) and 255).toInt(), (n and 255).toInt())
}
fun rgbToHsl(ri: Int, gi: Int, bi: Int): Hsl {
    val r = ri / 255.0; val g = gi / 255.0; val b = bi / 255.0
    val mx = max(r, max(g, b)); val mn = min(r, min(g, b)); val l = (mx + mn) / 2
    var h = 0.0; var s = 0.0
    if (mx != mn) {
        val d = mx - mn
        s = if (l > .5) d / (2 - mx - mn) else d / (mx + mn)
        h = (when (mx) { r -> (g - b) / d + (if (g < b) 6 else 0); g -> (b - r) / d + 2; else -> (r - g) / d + 4 }) * 60
    }
    return Hsl(h, s * 100, l * 100)
}
private fun clampD(v: Double, lo: Double, hi: Double) = min(hi, max(lo, v))

/** HSL (degrees / percent) -> r,g,b 0..255 (desktop `hslToRgb`). */
fun hslToRgb(c: Hsl): DoubleArray {
    val h = (((c.h % 360) + 360) % 360) / 360; val s = clampD(c.s, 0.0, 100.0) / 100; val l = clampD(c.l, 0.0, 100.0) / 100
    if (s == 0.0) return doubleArrayOf(l * 255, l * 255, l * 255)
    val q = if (l < .5) l * (1 + s) else l + s - l * s; val p = 2 * l - q
    fun f(t0: Double): Double { var t = t0; if (t < 0) t += 1; if (t > 1) t -= 1
        return if (t < 1.0 / 6) p + (q - p) * 6 * t else if (t < .5) q else if (t < 2.0 / 3) p + (q - p) * (2.0 / 3 - t) * 6 else p }
    return doubleArrayOf(f(h + 1.0 / 3) * 255, f(h) * 255, f(h - 1.0 / 3) * 255)
}

/** Desktop `shade(c, dl, a, ds, dh)`: the colour shifted in lightness / saturation / hue, at alpha `a`. */
fun shade(c: Hsl, dl: Double = 0.0, a: Double = 1.0, ds: Double = 0.0, dh: Double = 0.0): Color {
    val rgb = hslToRgb(Hsl(((c.h + dh) % 360 + 360) % 360, clampD(c.s + ds, 0.0, 100.0), clampD(c.l + dl, 0.0, 100.0)))
    return Color((rgb[0] / 255).toFloat(), (rgb[1] / 255).toFloat(), (rgb[2] / 255).toFloat(), clampD(a, 0.0, 1.0).toFloat())
}
/** ARGB int of [shade] (for android.graphics paints in the effect engine). */
fun shadeArgb(c: Hsl, dl: Double = 0.0, a: Double = 1.0, ds: Double = 0.0, dh: Double = 0.0): Int {
    val rgb = hslToRgb(Hsl(((c.h + dh) % 360 + 360) % 360, clampD(c.s + ds, 0.0, 100.0), clampD(c.l + dl, 0.0, 100.0)))
    return android.graphics.Color.argb((clampD(a, 0.0, 1.0) * 255).toInt(), rgb[0].toInt().coerceIn(0, 255), rgb[1].toInt().coerceIn(0, 255), rgb[2].toInt().coerceIn(0, 255))
}
fun hslCss(h: Double, s: Double, l: Double, a: Double = 1.0) = shade(Hsl(h, s, l), a = a)

/** Desktop `itemTint`: the hue option, else the theme "match" colour, else the item's stock colour. */
fun itemTint(o: Opts, themeTint: Long?, stock: String): Hsl {
    (o["h"] as? Int)?.let { return Hsl(it.toDouble(), 78.0, 62.0) }
    if (themeTint != null) { val v = themeTint.toInt(); return rgbToHsl((v shr 16) and 255, (v shr 8) and 255, v and 255) }
    return hexToHsl(stock)
}

/** Option level 1..3 -> a multiplier (desktop `K` / `lvl`). */
fun Opts.lvl(key: String, a: Double, b: Double, c: Double): Double = when (this[key] as? Int) { 1 -> a; 3 -> c; else -> b }
fun Opts.k(key: String) = lvl(key, .6, 1.0, 1.45)
fun Opts.int(key: String, d: Int) = (this[key] as? Int) ?: d
fun <T> pick(list: List<T>, i: Int?): T = list[max(0, min(list.size - 1, i ?: 0))]

// ── geometry.ts ──────────────────────────────────────────────────────────────────────────────────
object SafeZone { const val cx = 85.5; const val cy = 85.5; const val r = 17.5 }
const val DOT_DEG = 135.0
private val D0 = hypot(SafeZone.cx - 50, SafeZone.cy - 50)

/** A point `r` from (cx, cy) at `deg` degrees clockwise from twelve o'clock. */
fun polar(r: Double, deg: Double, cx: Double = 50.0, cy: Double = 50.0): DoubleArray {
    val a = (deg - 90) * PI / 180
    return doubleArrayOf(cx + r * cos(a), cy + r * sin(a))
}
fun f1(n: Double): String { val v = Math.round(n * 100) / 100.0; return if (v == floor(v) && abs(v) < 1e15) v.toLong().toString() else v.toString() }
fun pt(p: DoubleArray) = "${f1(p[0])} ${f1(p[1])}"

fun gapHalf(r: Double, pad: Double, capPad: Double = 0.0): Double {
    val rr = SafeZone.r + pad + 1
    val c = (r * r + D0 * D0 - rr * rr) / (2 * r * D0)
    val base = if (c >= 1) 0.0 else if (c <= -1) 180.0 else acos(c) * 180 / PI
    return base + (capPad / r) * 180 / PI
}
fun arcPath(r: Double, a0: Double, a1: Double): String {
    val large = if ((a1 - a0) % 360 > 180) 1 else 0
    return "M${pt(polar(r, a0))} A${f1(r)} ${f1(r)} 0 $large 1 ${pt(polar(r, a1))}"
}
class Gapped(val d: String, val a0: Double, val a1: Double)
fun gappedRing(r: Double, pad: Double, capPad: Double = 0.0): Gapped {
    val g = gapHalf(r, pad, capPad); val a0 = DOT_DEG + g; val a1 = DOT_DEG + 360 - g
    return Gapped(arcPath(r, a0, a1), a0, a1)
}
fun inGap(deg: Double, r: Double, pad: Double): Boolean {
    val g = gapHalf(r, pad)
    val d = abs((((deg - DOT_DEG) % 360) + 540) % 360 - 180)
    return d < g
}
fun bez(p0: DoubleArray, p1: DoubleArray, p2: DoubleArray, p3: DoubleArray, t: Double): DoubleArray {
    val u = 1 - t
    return doubleArrayOf(
        u * u * u * p0[0] + 3 * u * u * t * p1[0] + 3 * u * t * t * p2[0] + t * t * t * p3[0],
        u * u * u * p0[1] + 3 * u * u * t * p1[1] + 3 * u * t * t * p2[1] + t * t * t * p3[1],
    )
}
/** Desktop `rng` (mulberry32): same seed, same sequence as the JavaScript. */
fun rng(seed: Int): () -> Double {
    var a = seed
    return {
        a += 0x6D2B79F5
        var t = a
        t = (t xor (t ushr 15)) * (t or 1)
        t = t xor (t + (t xor (t ushr 7)) * (t or 61))
        ((t xor (t ushr 14)).toLong() and 0xFFFFFFFFL) / 4294967296.0
    }
}
fun ribbon(p0: DoubleArray, p1: DoubleArray, p2: DoubleArray, p3: DoubleArray, w0: Double, w1: Double, steps: Int = 18): String {
    val l = ArrayList<String>(); val r = ArrayList<String>()
    for (i in 0..steps) {
        val t = i.toDouble() / steps
        val (x, y) = bez(p0, p1, p2, p3, t).let { it[0] to it[1] }
        val a = bez(p0, p1, p2, p3, min(1.0, t + .01)); val b = bez(p0, p1, p2, p3, max(0.0, t - .01))
        var nx = -(a[1] - b[1]); var ny = a[0] - b[0]
        val nl = hypot(nx, ny).takeIf { it != 0.0 } ?: 1.0
        nx /= nl; ny /= nl
        val w = (w0 + (w1 - w0) * t) / 2
        l.add("${f1(x + nx * w)} ${f1(y + ny * w)}"); r.add("${f1(x - nx * w)} ${f1(y - ny * w)}")
    }
    return "M${l.joinToString(" L")} L${r.reversed().joinToString(" L")} Z"
}

// ── SVG path strings -> Compose paths (cached: decoration geometry is static, motion is a transform) ─────
private val pathCache = object : LinkedHashMap<String, Path>(256, .75f, true) { override fun removeEldestEntry(e: MutableMap.MutableEntry<String, Path>?) = size > 900 }
fun svgPath(d: String): Path = synchronized(pathCache) { pathCache.getOrPut(d) { PathParser().parsePathString(d).toPath() } }
private val memoCache = object : LinkedHashMap<String, Any>(64, .75f, true) { override fun removeEldestEntry(e: MutableMap.MutableEntry<String, Any>?) = size > 800 }
/** Memoise built geometry under a key (id + options). */
@Suppress("UNCHECKED_CAST")
fun <T : Any> memo(key: String, build: () -> T): T = synchronized(memoCache) { memoCache.getOrPut(key, build) as T }

// ── SVG gradients ────────────────────────────────────────────────────────────────────────────────
typealias Stops = List<Pair<Double, Color>>
private fun Stops.arr() = map { it.first.toFloat() to it.second }.toTypedArray()
/** `<linearGradient>` in objectBoundingBox units over `b` (default top -> bottom). */
fun linBox(b: Rect, stops: Stops, x1: Double = 0.0, y1: Double = 0.0, x2: Double = 0.0, y2: Double = 1.0): Brush =
    Brush.linearGradient(*stops.arr(), start = Offset(b.left + b.width * x1.toFloat(), b.top + b.height * y1.toFloat()), end = Offset(b.left + b.width * x2.toFloat(), b.top + b.height * y2.toFloat()))
/** `<radialGradient>` in objectBoundingBox units over a (near-square) box `b`. */
fun radBox(b: Rect, stops: Stops, cx: Double = .5, cy: Double = .5, r: Double = .5): Brush =
    Brush.radialGradient(*stops.arr(), center = Offset(b.left + b.width * cx.toFloat(), b.top + b.height * cy.toFloat()), radius = (max(b.width, b.height) * r.toFloat()).coerceAtLeast(.01f))
/** `<radialGradient gradientUnits="userSpaceOnUse">`. */
fun radUser(cx: Double, cy: Double, r: Double, stops: Stops): Brush = Brush.radialGradient(*stops.arr(), center = Offset(cx.toFloat(), cy.toFloat()), radius = r.toFloat())
fun circleBox(cx: Double, cy: Double, r: Double) = Rect((cx - r).toFloat(), (cy - r).toFloat(), (cx + r).toFloat(), (cy + r).toFloat())
