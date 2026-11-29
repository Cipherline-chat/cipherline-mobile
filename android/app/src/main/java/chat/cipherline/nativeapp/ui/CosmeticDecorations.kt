package chat.cipherline.nativeapp.ui

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Matrix
import androidx.compose.ui.graphics.Paint
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.withTransform
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

// Avatar decoration ART — a faithful port of desktop `components/cosmetics/decorations.tsx` + `halos.tsx` +
// `svgParts.tsx`. Every item is the same SVG geometry (the path strings are built by the same code and parsed),
// the same palette (derived from ONE tint with `shade`), the same gradients and masks, in desktop's 100-unit
// avatar box (the avatar is 0..100; art overflows it). Motion is the CSS loops of `profile-cosmetics.css`
// (CosmeticMotion.kt) applied as transforms / opacity / dash offsets on the same groups. Nothing draws in the
// status-dot SAFE_ZONE: the caller clips it out of both layers (desktop masks it).

/** `u` = device pixels per art unit (for art cached as bitmaps). */
/** Dev-only bisection switches (`--es skip a,b` on the dev pages). */
object ArtDebug { @Volatile var skip: Set<String> = emptySet() }
private fun sk(k: String) = k in ArtDebug.skip

class DecoCtx(val o: Opts, val tint: Long?, val compact: Boolean, val mo: Mo, val u: Float = 1f)

private const val RAD = PI / 180
private fun d(v: Double) = v.toFloat()

// ── drawing helpers (100-unit space) ─────────────────────────────────────────────────────────────
private fun stroke(w: Double, cap: StrokeCap = StrokeCap.Butt, join: StrokeJoin = StrokeJoin.Miter, dash: PathEffect? = null) = Stroke(d(w), cap = cap, join = join, pathEffect = dash)
private val ROUND = StrokeCap.Round

private fun DrawScope.fillD(p: String, c: Color) = drawPath(svgPath(p), c)
private fun DrawScope.fillD(p: String, b: Brush, alpha: Double = 1.0) = drawPath(svgPath(p), b, alpha = d(alpha))
private fun DrawScope.strokeD(p: String, c: Color, w: Double, cap: StrokeCap = StrokeCap.Butt, join: StrokeJoin = StrokeJoin.Miter, dash: PathEffect? = null) = drawPath(svgPath(p), c, style = stroke(w, cap, join, dash))
private fun DrawScope.strokeD(p: String, b: Brush, w: Double, cap: StrokeCap = StrokeCap.Butt, alpha: Double = 1.0) = drawPath(svgPath(p), b, alpha = d(alpha), style = stroke(w, cap))
private fun DrawScope.circle(cx: Double, cy: Double, r: Double, c: Color) = drawCircle(c, d(r), Offset(d(cx), d(cy)))
private fun DrawScope.circle(cx: Double, cy: Double, r: Double, b: Brush, alpha: Double = 1.0) = drawCircle(b, d(r), Offset(d(cx), d(cy)), alpha = d(alpha))
private fun DrawScope.line(x1: Double, y1: Double, x2: Double, y2: Double, c: Color, w: Double, cap: StrokeCap = StrokeCap.Butt) = drawLine(c, Offset(d(x1), d(y1)), Offset(d(x2), d(y2)), d(w), cap)
private fun ovalPath(cx: Double, cy: Double, rx: Double, ry: Double) = "M${f1(cx + rx)} ${f1(cy)} A${f1(rx)} ${f1(ry)} 0 1 1 ${f1(cx - rx)} ${f1(cy)} A${f1(rx)} ${f1(ry)} 0 1 1 ${f1(cx + rx)} ${f1(cy)} Z"
private fun bounds(p: String): Rect = svgPath(p).getBounds()
private fun lenOf(p: String): Float = memo("len|$p") { PathMeasure().apply { setPath(svgPath(p), false) }.length }
/** A dash pattern on a path with SVG `pathLength` (intervals normalised to `pl`). */
private fun dashPL(p: String, pl: Double, arr: DoubleArray, offset: Double): PathEffect {
    val k = lenOf(p) / pl.toFloat()
    return PathEffect.dashPathEffect(arr.map { (it * k).toFloat() }.toFloatArray(), (offset * k).toFloat())
}

/**
 * A circle filled with an objectBoundingBox radial gradient (pearls, moons, glints, star glows), drawn as a cached
 * sprite. Drawing these small gradient discs directly made the emulator's GPU renderer die (dev-box finding); a
 * bitmap sprite is also what desktop's own effect engine does for glows.
 */
private fun DrawScope.glowCircle(cx: Double, cy: Double, r: Double, stops: Stops, fcx: Double, fcy: Double, fr: Double, alpha: Double, u: Float) {
    if (r <= 0 || alpha <= 0) return
    val px = ceil(2 * r * u * 2).toInt().coerceIn(4, 512)
    val img = memo("glow|${stops.hashCode()}|$fcx|$fcy|$fr|$px") {
        val b = androidx.compose.ui.graphics.ImageBitmap(px, px)
        androidx.compose.ui.graphics.drawscope.CanvasDrawScope().draw(androidx.compose.ui.unit.Density(1f), androidx.compose.ui.unit.LayoutDirection.Ltr, androidx.compose.ui.graphics.Canvas(b), Size(px.toFloat(), px.toFloat())) {
            drawCircle(radBox(Rect(0f, 0f, px.toFloat(), px.toFloat()), stops, fcx, fcy, fr), px / 2f, Offset(px / 2f, px / 2f))
        }
        b
    }
    val k = (2 * r / px).toFloat()
    withTransform({ translate(d(cx - r), d(cy - r)); scale(k, k, Offset.Zero) }) { drawImage(img, alpha = d(min(1.0, alpha)), filterQuality = androidx.compose.ui.graphics.FilterQuality.Medium) }
}

/**
 * Static art rasterised ONCE (per avatar pixel size) into a bitmap covering units [l, t, l+w, t+h] and drawn as an
 * image. For complex static geometry (icicles, the sea fan): the emulator's GPU renderer died re-rasterising some of
 * these paths every frame, and a bitmap is cheaper on any phone.
 */
private fun DrawScope.cachedArt(key: String, u: Float, l: Int, t: Int, w: Int, h: Int, alpha: Float = 1f, block: DrawScope.() -> Unit) {
    val pw = ceil(w * u.toDouble()).toInt().coerceAtLeast(1); val ph = ceil(h * u.toDouble()).toInt().coerceAtLeast(1)
    val img = memo("art|$key|$pw|$ph") {
        val b = androidx.compose.ui.graphics.ImageBitmap(pw, ph)
        androidx.compose.ui.graphics.drawscope.CanvasDrawScope().draw(androidx.compose.ui.unit.Density(1f), androidx.compose.ui.unit.LayoutDirection.Ltr, androidx.compose.ui.graphics.Canvas(b), Size(pw.toFloat(), ph.toFloat())) {
            withTransform({ scale(pw.toFloat() / w, ph.toFloat() / h, Offset.Zero); translate(-l.toFloat(), -t.toFloat()) }, block)
        }
        b
    }
    drawImage(img, dstOffset = androidx.compose.ui.unit.IntOffset(l, t), dstSize = androidx.compose.ui.unit.IntSize(w, h), alpha = alpha, filterQuality = androidx.compose.ui.graphics.FilterQuality.Medium)
}

/**
 * A dashed stroke drawn segment by segment (SVG dasharray / dashoffset semantics, `pathLength` = `pl` or real length).
 * Near-zero dashes (desktop's "dots": 0.01 with round caps) become circles. Used instead of a dash PathEffect for
 * animated / dotted patterns: a PathEffect with sub-pixel dashes crashed the emulator's GPU path renderer.
 */
private fun DrawScope.dashed(p: String, pl: Double?, arr: DoubleArray, offset: Double, c: Color, w: Double, cap: StrokeCap = ROUND) {
    val pm = memo("pm|$p") { PathMeasure().apply { setPath(svgPath(p), false) } }
    val len = pm.length.toDouble(); if (len <= 0) return
    val k = if (pl != null) len / pl else 1.0
    val pat = arr.map { it * k }; val period = pat.sum(); if (period <= 0) return
    var ph = ((offset * k) % period + period) % period
    var i = 0; while (ph >= pat[i]) { ph -= pat[i]; i = (i + 1) % pat.size }
    var pos = -ph
    val seg = Path()
    while (pos < len) {
        val dl = pat[i]
        if (i % 2 == 0) {
            val a = max(0.0, pos); val b = min(len, pos + dl)
            if (dl < .05) { if (pos >= 0) { val q = pm.getPosition(d(pos)); drawCircle(c, d(w / 2), q) } }
            else if (b > a) { seg.reset(); pm.getSegment(d(a), d(b), seg, true); drawPath(seg, c, style = Stroke(d(w), cap = cap, join = StrokeJoin.Round)) }
        }
        pos += dl; i = (i + 1) % pat.size
    }
}
private fun dashU(arr: DoubleArray, offset: Double) = PathEffect.dashPathEffect(arr.map { it.toFloat() }.toFloatArray(), offset.toFloat())
private fun hsl(hex: String) = hexToHsl(hex)

/** SVG `<g transform-box: fill-box>` rotation / skew about a point. */
private inline fun DrawScope.about(ox: Double, oy: Double, rotDeg: Double, skewXDeg: Double = 0.0, sx: Double = 1.0, sy: Double = 1.0, block: DrawScope.() -> Unit) {
    if (rotDeg == 0.0 && skewXDeg == 0.0 && sx == 1.0 && sy == 1.0) { block(); return }
    val c = cos(rotDeg * RAD); val s = sin(rotDeg * RAD); val k = kotlin.math.tan(skewXDeg * RAD)
    // M = T(o) * R * SkX * S * T(-o)
    val a = c * sx; val b = s * sx; val cc = (c * k - s) * sy; val dd = (s * k + c) * sy
    val m = Matrix().apply {
        values[Matrix.ScaleX] = d(a); values[Matrix.SkewY] = d(b); values[Matrix.SkewX] = d(cc); values[Matrix.ScaleY] = d(dd)
        values[Matrix.TranslateX] = d(ox - (a * ox + cc * oy)); values[Matrix.TranslateY] = d(oy - (b * ox + dd * oy))
    }
    withTransform({ transform(m) }, block)
}


// ── Rings ────────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.lumeRing(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#25E0C8"); val g = x.o.k("i"); val style = x.o.int("p", 0)
    val ring = gappedRing(53.6, 3.6, 1.2)
    if (style == 2) circle(50.0, 50.0, 66.0, radUser(50.0, 50.0, 66.0, listOf(.74 to shade(t, 0.0, 0.0), .82 to shade(t, 6.0, .42 * g), .9 to shade(t, -6.0, .12 * g), 1.0 to shade(t, 0.0, 0.0))), x.mo.breathe())
    strokeD(ring.d, shade(t, 0.0, .2 * g), 7.0, ROUND)
    strokeD(ring.d, shade(t, 4.0), if (style == 1) 1.8 else 2.4, ROUND)
    if (style == 1) strokeD(gappedRing(58.6, 1.2, .6).d, shade(t, 12.0, .7), .9, ROUND)
    dashed(ring.d, 100.0, doubleArrayOf(5.0, 95.0), x.mo.glint(), shade(t, 30.0, .95, -25.0), 1.5)
}

private val MORSE = mapOf('C' to "-.-.", 'I' to "..", 'P' to ".--.", 'H' to "....", 'E' to ".", 'R' to ".-.", 'L' to ".-..", 'N' to "-.")
private fun morse(word: String): DoubleArray {
    val out = ArrayList<Double>()
    for (ch in word) { val code = MORSE[ch] ?: continue; code.forEachIndexed { i, s -> out.add(if (s == '-') 3.6 else .01); out.add(if (i == code.length - 1) 7.0 else 3.0) } }
    out[out.size - 1] = 12.0
    return out.toDoubleArray()
}
private fun DrawScope.deepDash(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#5E8EE0"); val p = x.o.int("p", 0)
    val pattern = when (p) { 1 -> doubleArrayOf(.01, 4.8); 2 -> morse("CIPHERLINE"); else -> doubleArrayOf(6.4, 4.4) }
    val period = pattern.sum()
    val ring = gappedRing(54.6, 1.6, 1.5)
    strokeD(ring.d, shade(t, -8.0, .32), .7)
    dashed(ring.d, null, pattern, x.mo.dashflow(period), shade(t, 6.0), if (p == 1) 3.1 else 2.5)
}

private fun DrawScope.diveBezel(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#25E0C8"); val r = 58.2; val w = 9.4; val lumeDots = x.o.int("p", 0) == 1
    val band = gappedRing(r, w / 2, w / 2)
    strokeD(band.d, linBox(bounds(band.d), listOf(0.0 to hexC("#26345E"), .5 to hexC("#121A35"), 1.0 to hexC("#0A1024"))), w, ROUND)
    if (!lumeDots) strokeD(arcPath(r, 0.0, 90.0), shade(t, 0.0, .2), w)
    strokeD(gappedRing(r + w / 2 - .5, .6, .6).d, shade(t, 18.0, .32), .7, ROUND)
    strokeD(arcPath(r + w / 2 - .9, -62.0, 62.0), Color.White.copy(alpha = .2f), .8, ROUND)
    strokeD(gappedRing(r - w / 2 + .3, .5, .5).d, Color.Black.copy(alpha = .35f), .7)
    for (i in 1 until 60) {
        val deg = i * 6.0
        if (inGap(deg, r, w / 2 + 2)) continue
        val major = i % 5 == 0
        if (lumeDots && major) { val p = polar(r, deg); circle(p[0], p[1], 1.45, shade(t, 14.0)); continue }
        val a = polar(if (major) 54.8 else 56.6, deg); val b = polar(if (major) 61.4 else 59.8, deg)
        val col = if (!lumeDots && deg <= 90) shade(t, 10.0) else hexC("#DCE4F7")
        line(a[0], a[1], b[0], b[1], col.copy(alpha = col.alpha * (if (major) .95f else .5f)), if (major) 1.6 else .75, ROUND)
    }
    val tri = "M45.2 -11.6 L54.8 -11.6 L50 -3.8 Z"
    fillD(tri, shade(t, 10.0)); strokeD(tri, shade(t, 10.0), 1.1, join = StrokeJoin.Round)
    circle(50.0, -8.8, 1.2, hexC("#0B1226"))
}

private fun DrawScope.auroraRing(x: DecoCtx) {
    val base = hsl(pick(AURORA_RING, x.o["c"] as? Int).second)
    val c0 = shade(base, 4.0); val c1 = shade(base, 0.0, 1.0, 0.0, 55.0); val c2 = shade(base, 6.0, 1.0, 0.0, -70.0)
    val core = gappedRing(54.0, 3.0, 1.6); val wide = gappedRing(54.0, 6.5, 3.0)
    // Desktop: two counter-rotating gradient discs under two stroke masks (the gap never moves). Masking a
    // disc by a stroke == stroking with the disc's (rotated) gradient, so no offscreen layer is needed.
    val spin = x.mo.spin(); val rev = x.mo.spin(rev = true)
    fun rotated(deg: Double, x1: Double, y1: Double, x2: Double, y2: Double, stops: List<Pair<Float, Color>>): Brush {
        // objectBoundingBox of the r=62 disc, rotated about (50, 50).
        fun p(fx: Double, fy: Double): Offset { val px = -12 + 124 * fx - 50; val py = -12 + 124 * fy - 50; val c = cos(deg * RAD); val s = sin(deg * RAD)
            return Offset(d(50 + px * c - py * s), d(50 + px * s + py * c)) }
        return Brush.linearGradient(*stops.toTypedArray(), start = p(x1, y1), end = p(x2, y2))
    }
    val a = rotated(spin, 0.0, 0.0, 1.0, 1.0, listOf(0f to c0, .5f to c1, 1f to c2))
    val b = rotated(rev, 1.0, 0.0, 0.0, 1.0, listOf(0f to c2, .5f to c0, 1f to c1))
    for ((m, mw, ma) in listOf(Triple(wide, 11.0, .28), Triple(core, 3.4, 1.0))) {
        strokeD(m.d, a, mw, ROUND, alpha = ma)
        strokeD(m.d, b, mw, ROUND, alpha = ma * .65)
    }
}

private fun DrawScope.abyssHalo(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#25E0C8"); val gold = hsl("#FFC94D"); val g = x.o.k("i")
    circle(50.0, 50.0, 70.0, radUser(50.0, 50.0, 70.0, listOf(.7 to shade(t, 0.0, 0.0), .77 to shade(t, 8.0, .5 * g), .84 to shade(gold, 0.0, .2 * g), 1.0 to shade(gold, 0.0, 0.0))), x.mo.breathe())
    strokeD(gappedRing(53.0, 1.3, 1.2).d, shade(t, 10.0), 2.2, ROUND)
    strokeD(gappedRing(57.6, .5, .5).d, shade(gold, 4.0, .75), .9, ROUND)
}

private fun DrawScope.pearlString(x: DecoCtx) {
    val col = hsl(pick(PEARL, x.o["c"] as? Int).second)
    val r = 55.2; val pr = 3.25; val g = gapHalf(r, pr + .6)
    val a0 = 135 + g + 4; val a1 = 495 - g - 2
    val step = (2 * pr + .55) / r * 180 / PI
    val n = floor((a1 - a0) / step).toInt() + 1
    strokeD(arcPath(r, a0, a1), hexC("#E9EEF8").copy(alpha = .35f), .45)
    for (i in 0 until n) {
        val p = polar(r, a0 + i * step); val bx = circleBox(p[0], p[1], pr)
        circle(p[0] + .55, p[1] + .85, pr, Color.Black.copy(alpha = .38f))
        glowCircle(p[0], p[1], pr, listOf(0.0 to Color.White, .3 to shade(col, 10.0), .75 to shade(col, -4.0), 1.0 to shade(col, -26.0)), .36, .3, .78, 1.0, x.u)
        glowCircle(p[0], p[1], pr, listOf(0.0 to hslCss(320.0, 70.0, 80.0, .28), .6 to hslCss(160.0, 60.0, 75.0, .12), 1.0 to hslCss(0.0, 0.0, 100.0, 0.0)), .7, .75, .6, 1.0, x.u)
        circle(p[0] - 1.1, p[1] - 1.2, .75, Color.White.copy(alpha = .9f))
    }
    val c = polar(r, a0 - 3.4)
    withTransform({ translate(d(c[0]), d(c[1])); rotate(d(a0 - 3.4 + 90), Offset.Zero) }) {
        val rr = Rect(-2.6f, -2f, 2.6f, 2f)
        val rp = Path().apply { addRoundRect(androidx.compose.ui.geometry.RoundRect(rr, androidx.compose.ui.geometry.CornerRadius(1.2f))) }
        drawPath(rp, linBox(rr, listOf(0.0 to hexC("#FFE39A"), .5 to hexC("#E2A93A"), 1.0 to hexC("#9C6A12"))))
        drawPath(rp, hexC("#7A5208"), style = Stroke(.4f))
        drawCircle(hexC("#FFF3CC"), .8f, Offset.Zero)
    }
}

// ── Keys (svgParts.tsx) ─────────────────────────────────────────────────────────────────────────

private fun DrawScope.keysHead(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#25E0C8"); val mood = x.o.int("p", 0)
    withTransform({ translate(.5f, -42f); scale(.9f, .9f, Offset.Zero) }) {
        val head = "M21 48 A34 34 0 0 1 89 48 L89 53 L21 53 Z"
        fillD(head, linBox(bounds(head), listOf(0.0 to shade(t, 12.0), .55 to shade(t, 0.0), 1.0 to shade(t, -12.0))))
        strokeD("M30 24 A26 26 0 0 1 52 15.5", Color.White.copy(alpha = .35f), 3.0, ROUND)
        val eye = hexC("#0B0F1E")
        fun happy(px: Double) = "M${f1(px)} 41 l5 -5 l5 5 l5 -5 l5 5"
        fun s(p: String) = strokeD(p, eye, 3.5, ROUND, StrokeJoin.Round)
        when (mood) {
            1 -> { s("M29.5 38 q6.5 5 13 0"); s("M66.5 38 q6.5 5 13 0") }
            2 -> { withTransform({ translate(0f, -3f) }) { s(happy(28.5)) }; s("M58 37.5 q8 -5 16 0") }
            else -> withTransform({ translate(0f, -3f) }) { s(happy(28.5)); s(happy(56.5)) }
        }
    }
}
private fun DrawScope.keysPaws(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#25E0C8")
    for ((px, rot) in listOf(26.6 to -26.0, 73.3 to 26.0)) {
        withTransform({ rotate(d(rot), Offset(d(px), 6f)) }) {
            line(px + .9, 5.4, px + .9, 12.6, Color.Black.copy(alpha = .3f), 8.6, ROUND)
            line(px, 3.0, px, 10.6, shade(t, 0.0), 8.6, ROUND)
            line(px - 2, 3.4, px - 2, 8.0, Color.White.copy(alpha = .3f), 1.5, ROUND)
            strokeD("M${f1(px - 2.2)} 11.6 L${f1(px - 2.2)} 13.2 M${f1(px + 2.2)} 11.6 L${f1(px + 2.2)} 13.2", shade(t, -30.0), 1.1, ROUND)
        }
    }
}

// ── Plants ───────────────────────────────────────────────────────────────────────────────────────

/** A drawable in absolute 100-unit coordinates (geometry memoised; brush already resolved). */
private class Op(val path: Path, val brush: Brush, val stroke: Stroke? = null)
private fun DrawScope.draw(ops: List<Op>) = ops.forEach { if (it.stroke != null) drawPath(it.path, it.brush, style = it.stroke) else drawPath(it.path, it.brush, style = Fill) }
private fun union(ops: List<Op>): Rect = ops.map { it.path.getBounds() }.reduce { a, b -> Rect(min(a.left, b.left), min(a.top, b.top), max(a.right, b.right), max(a.bottom, b.bottom)) }
private fun moved(p: String, tx: Double, ty: Double, rot: Double): Path = Path().apply {
    addPath(svgPath(p)); transform(Matrix().apply { translate(d(tx), d(ty)); rotateZ(d(rot)) })
}

private class Frond(val ops: List<Op>, val box: Rect, val delay: Double)
private fun frond(key: Char, c: Array<DoubleArray>, blades: Int, len0: Double, t: Hsl, side: String = "both", outSign: Int = 1): Frond {
    val ops = ArrayList<Op>()
    val (p0, p1, p2, p3) = c
    ops.add(Op(svgPath("M${pt(p0)} C ${pt(p1)}, ${pt(p2)}, ${pt(p3)}"), SolidColor(shade(t, -18.0)), Stroke(2.4f, cap = ROUND)))
    for (i in 0 until blades) {
        val tt = .14 + (i.toDouble() / max(1, blades - 1)) * .82
        val q = bez(p0, p1, p2, p3, tt); val qa = bez(p0, p1, p2, p3, min(1.0, tt + .02))
        val tan = atan2(qa[1] - q[1], qa[0] - q[0]) * 180 / PI
        val s = if (side == "out") outSign else (if (i % 2 == 1) 1 else -1)
        val rot = tan + s * 34; val len = len0 * (1 - tt * .38); val w = len * .25
        val blade = "M0 0 C ${f1(len * .12)} ${f1(-w * .9)}, ${f1(len * .3)} ${f1(-w * 1.1)}, ${f1(len * .45)} ${f1(-w * .86)} Q ${f1(len * .55)} ${f1(-w * 1.12)} ${f1(len * .66)} ${f1(-w * .72)} Q ${f1(len * .78)} ${f1(-w * .82)} ${f1(len * .86)} ${f1(-w * .36)} L ${f1(len)} ${f1(-w * .1)} C ${f1(len * .7)} ${f1(w * .9)}, ${f1(len * .25)} ${f1(w * .95)}, 0 0 Z"
        // The blade's fill runs along its own length (objectBoundingBox x2=1): map its local ends through the transform.
        val lb = bounds(blade); val m = Matrix().apply { translate(d(q[0]), d(q[1])); rotateZ(d(rot)) }
        val g0 = m.map(Offset(lb.left, lb.center.y)); val g1 = m.map(Offset(lb.right, lb.center.y))
        ops.add(Op(moved(blade, q[0], q[1], rot), Brush.linearGradient(0f to shade(t, -18.0), .55f to shade(t, 0.0), 1f to shade(t, 14.0), start = g0, end = g1)))
        ops.add(Op(moved("M${f1(len * .08)} 0 Q ${f1(len * .5)} ${f1(-w * .15)} ${f1(len * .86)} 0", q[0], q[1], rot), SolidColor(shade(t, -22.0, .55)), Stroke(.35f)))
        ops.add(Op(moved(ovalPath(-.6, 0.0, 1.5, 1.15), q[0], q[1], rot), SolidColor(shade(t, 10.0))))
    }
    return Frond(ops, union(ops), -(key.code % 7) * .9)
}
private fun DrawScope.swayed(f: Frond, mo: Mo) = about(f.box.center.x.toDouble(), f.box.bottom.toDouble(), mo.sway(f.delay)) { draw(f.ops) }

private fun pts(vararg v: Double) = Array(v.size / 2) { doubleArrayOf(v[it * 2], v[it * 2 + 1]) }
private fun DrawScope.kelpBack(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#3FD49A"); val n = x.o.int("n", 2)
    val fronds = memo("kelp|$t|$n") {
        listOfNotNull(
            if (n >= 3) frond('c', pts(-20.0, 114.0, -34.0, 84.0, -18.0, 58.0, -34.0, 24.0), 7, 20.0, t) else null,
            frond('a', pts(-4.0, 118.0, -24.0, 80.0, -2.0, 42.0, -16.0, -6.0), 10, 26.0, t),
            if (n >= 2) frond('b', pts(12.0, 120.0, 0.0, 102.0, 16.0, 86.0, 2.0, 64.0), 5, 18.0, t) else null,
            frond('r', pts(118.0, 100.0, 128.0, 80.0, 112.0, 60.0, 122.0, 28.0), if (n >= 3) 6 else 4, 19.0, t, "out", 1),
        )
    }
    fronds.forEach { swayed(it, x.mo) }
}
private fun DrawScope.kelpFront(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#3FD49A")
    val leaf = "M-6 76 C 0 70, 8 68.6, 18 70.4 Q 13 73.4 9 73.6 Q 4 76.4 -6 76 Z"; val rib = "M-4 75.4 Q 6 71.6 16 70.8"
    val b = bounds(leaf)
    about(b.center.x.toDouble(), b.bottom.toDouble(), x.mo.sway(-2.4)) {
        fillD(leaf, linBox(b, listOf(0.0 to shade(t, -14.0), 1.0 to shade(t, 12.0)), x2 = 1.0, y2 = 0.0))
        strokeD(rib, shade(t, -24.0, .5), .4)
    }
}

private fun DrawScope.seagrass(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#7BD65A"); val n = x.o.int("n", 2)
    val all = listOf(
        pts(-10.0, 116.0, -22.0, 76.0, -18.0, 30.0, 12.0, -12.0) to 4.6, pts(-2.0, 118.0, -10.0, 80.0, -4.0, 36.0, 30.0, -20.0) to 4.2,
        pts(-18.0, 114.0, -30.0, 82.0, -34.0, 50.0, -24.0, 16.0) to 4.0, pts(8.0, 120.0, 4.0, 98.0, 10.0, 80.0, 30.0, 72.0) to 3.4,
        pts(-14.0, 116.0, -24.0, 94.0, -28.0, 72.0, -42.0, 54.0) to 3.6, pts(-6.0, 118.0, -16.0, 70.0, 6.0, 18.0, 48.0, -24.0) to 3.8,
        pts(14.0, 120.0, 14.0, 106.0, 24.0, 94.0, 40.0, 92.0) to 3.0,
    )
    val blades = all.take(if (n == 1) 3 else if (n == 2) 5 else 7)
    blades.forEachIndexed { i, (c, w) ->
        val (p0, p1, p2, p3) = c
        val rib = ribbon(p0, p1, p2, p3, w, .5)
        val mid = "M${pt(bez(p0, p1, p2, p3, .15))} C ${pt(bez(p0, p1, p2, p3, .45))}, ${pt(bez(p0, p1, p2, p3, .7))}, ${pt(bez(p0, p1, p2, p3, .92))}"
        val b = bounds(rib).let { r -> val m = bounds(mid); Rect(min(r.left, m.left), min(r.top, m.top), max(r.right, m.right), max(r.bottom, m.bottom)) }
        val (rot, skew) = x.mo.swayLong(-i * 1.15)
        about(b.center.x.toDouble(), b.bottom.toDouble(), rot, skew) {
            fillD(rib, linBox(bounds(rib), listOf(0.0 to shade(t, -26.0), .5 to shade(t, -6.0), 1.0 to shade(t, 14.0)), y1 = 1.0, y2 = 0.0))
            strokeD(mid, shade(t, 26.0, .45), .45, ROUND)
        }
    }
}

const val SEA_FAN_REACH = 66.0
private class Fan(val mesh: String, val byDepth: List<String>, val polyps: String, val sector: String, val root: DoubleArray, val r: Double)
private fun seaFanGeometry(n: Int): Fan = memo("fan|$n") {
    val depthMax = 5 + n; val rand = rng(1907)
    val byDepth = Array(depthMax + 1) { StringBuilder() }; val tips = ArrayList<DoubleArray>(); val levels = Array(depthMax + 1) { ArrayList<DoubleArray>() }
    val r = SEA_FAN_REACH - 3.5; val root = polar(52.0, 218.0); val axis = -112.0; val sector = 74.0
    fun grow(x: Double, y: Double, ang: Double, len: Double, depth: Int) {
        var ad = max(axis - sector, min(axis + sector, ang))
        val side = if (ad >= axis) 1 else -1
        fun over(dg: Double) = hypot(x + cos(dg * RAD) * len - 50, y + sin(dg * RAD) * len - 50) > r
        var k2 = 0; while (k2 < 10 && over(ad)) { ad += side * 8; k2++ }
        val a = ad * RAD; val dx = cos(a); val dy = sin(a); val px = x - 50; val py = y - 50
        val bq = px * dx + py * dy; val cq = px * px + py * py - r * r
        val sMax = -bq + sqrt(max(0.0, bq * bq - cq))
        val clipped = len >= sMax
        val l = if (clipped) max(0.0, sMax - .6) else len
        if (l < 1) { tips.add(doubleArrayOf(x, y)); return }
        val ex = x + dx * l; val ey = y + dy * l
        val bend = (rand() - .5) * l * .3
        val mx = (x + ex) / 2 - dy * bend; val my = (y + ey) / 2 + dx * bend
        byDepth[depth].append("M${f1(x)} ${f1(y)} Q ${f1(mx)} ${f1(my)} ${f1(ex)} ${f1(ey)} ")
        levels[depth].add(doubleArrayOf(ex, ey))
        if (clipped || depth >= depthMax) { tips.add(doubleArrayOf(ex, ey)); return }
        val spread = 13 + rand() * 9
        val kids = if (depth < 2) 2 else if (rand() < .84) 2 else 1
        for (i in 0 until kids) {
            val na = ad + (if (kids == 1) (rand() - .5) * 14 else (if (i != 0) spread else -spread)) + (rand() - .5) * 8
            grow(ex, ey, na, len * (.85 + rand() * .07), depth + 1)
        }
    }
    grow(root[0], root[1], axis + 8, 11.0, 0)
    val mesh = StringBuilder()
    for (dd in 2..depthMax) {
        val lv = levels[dd].sortedWith { p, q -> atan2(p[1] - root[1], p[0] - root[0]).compareTo(atan2(q[1] - root[1], q[0] - root[0])) }
        for (i in 1 until lv.size) { val a = lv[i - 1]; val b = lv[i]; if (hypot(a[0] - b[0], a[1] - b[1]) < 8) mesh.append("M${f1(a[0])} ${f1(a[1])} L${f1(b[0])} ${f1(b[1])} ") }
    }
    val polyps = tips.joinToString(" ") { (x, y) -> "M${f1(x - .85)} ${f1(y)} a0.85 0.85 0 1 0 1.7 0 a0.85 0.85 0 1 0 -1.7 0" }
    val a0 = 170.0; val a1 = 420.0
    val sectorPath = "M${pt(polar(r + 4, a0))} A${f1(r + 4)} ${f1(r + 4)} 0 1 1 ${pt(polar(r + 4, a1))} L${pt(polar(30.0, a1))} A30 30 0 1 0 ${pt(polar(30.0, a0))} Z"
    Fan(mesh.toString(), byDepth.map { it.toString() }, polyps, sectorPath, root, r)
}

private fun DrawScope.seaFanStatic(f: Fan, col: Hsl) {
    // Desktop masks the fan with a radial luminance fade (#000 at .46 -> #555 at .68 -> #fff at .78 of R+4) over the
    // fan's sector: clip to the sector and give every stroke / fill a radial shader whose alpha is that fade.
    fun faded(c: Color) = Brush.radialGradient(.46f to c.copy(alpha = 0f), .68f to c.copy(alpha = c.alpha * (0x55 / 255f)), .78f to c, center = Offset(50f, 50f), radius = d(f.r + 4))
    clipPath(svgPath(f.sector)) {
        if (f.mesh.isNotBlank()) strokeD(f.mesh, faded(shade(col, -6.0, .55)), .42, ROUND)
        f.byDepth.forEachIndexed { dd, p -> if (p.isNotBlank()) strokeD(p, faded(shade(col, -22.0 + dd * 5, 1.0, -30.0 + dd * 5)), max(.5, 2.8 - dd * .36), ROUND) }
        fillD(f.polyps, faded(shade(col, 26.0)))
    }
}
private fun DrawScope.seaFan(x: DecoCtx) {
    val ci = max(0, min(SEA_FAN.size - 1, x.o.int("c", 0))); val col = hsl(SEA_FAN[ci].second); val n = x.o.int("n", 2)
    val f = seaFanGeometry(n)
    // The fan is ~1000 stroked curve segments. Re-rasterising them under a new rotation every frame (the sway)
    // exhausted the emulator's GPU path atlas; draw the still fan ONCE into a bitmap at this avatar's pixel size and
    // sway the bitmap (the mask then turns with the fan by at most 2 degrees).
    val px = (160 * x.u).toInt().coerceAtLeast(1)
    val img = memo("fanbmp|$n|$ci|$px") {
        val b = androidx.compose.ui.graphics.ImageBitmap(px, px)
        androidx.compose.ui.graphics.drawscope.CanvasDrawScope().draw(androidx.compose.ui.unit.Density(1f), androidx.compose.ui.unit.LayoutDirection.Ltr, androidx.compose.ui.graphics.Canvas(b), Size(px.toFloat(), px.toFloat())) {
            withTransform({ scale(x.u, x.u, Offset.Zero); translate(30f, 30f) }) { seaFanStatic(f, col) }
        }
        b
    }
    about(f.root[0], f.root[1], x.mo.swayFan()) {
        drawImage(img, dstOffset = androidx.compose.ui.unit.IntOffset(-30, -30), dstSize = androidx.compose.ui.unit.IntSize(160, 160), filterQuality = androidx.compose.ui.graphics.FilterQuality.Medium)
    }
}

// ── Creatures ────────────────────────────────────────────────────────────────────────────────────

private val MANTA: String by lazy {
    val start = doubleArrayOf(0.0, -25.0)
    val right = listOf(
        pts(3.0, -25.0, 5.0, -25.4, 6.4, -25.8), pts(6.0, -30.0, 7.4, -34.6, 9.6, -33.2), pts(11.2, -31.6, 11.0, -27.4, 11.6, -24.6),
        pts(28.0, -24.4, 52.0, -16.6, 71.0, 4.0), pts(56.0, 4.4, 36.0, 11.6, 21.0, 27.0), pts(15.0, 33.0, 8.0, 34.6, 0.0, 34.0),
    )
    fun mx(p: DoubleArray) = "${f1(-p[0])} ${f1(p[1])}"
    val sb = StringBuilder("M${pt(start)}")
    for (c in right) sb.append(" C ${pt(c[0])}, ${pt(c[1])}, ${pt(c[2])}")
    for (i in right.indices.reversed()) { val s = if (i == 0) start else right[i - 1][2]; sb.append(" C ${mx(right[i][1])}, ${mx(right[i][0])}, ${mx(s)}") }
    "$sb Z"
}
private fun DrawScope.manta(x: DecoCtx) {
    val black = x.o.int("p", 0) == 1; val rim = itemTint(x.o, x.tint, "#8EC5FF")
    val (ty, rot, sx) = x.mo.glide()
    withTransform({ translate(16f, -9f); rotate(-27f, Offset.Zero); scale(.84f, .84f, Offset.Zero); translate(0f, d(ty)); rotate(d(rot), Offset.Zero); scale(d(sx), 1f, Offset.Zero) }) {
        strokeD("M0 33 C 1 46, -1 58, -5 70", hexC("#141D42"), 1.8, ROUND)
        withTransform({ translate(2f, 4f) }) { fillD(MANTA, Color.Black.copy(alpha = .32f)) }
        val md = if (black) listOf(0.0 to hexC("#232C52"), .5 to hexC("#121935"), 1.0 to hexC("#070A18")) else listOf(0.0 to hexC("#33477E"), .45 to hexC("#1B2754"), 1.0 to hexC("#0B1230"))
        fillD(MANTA, linBox(bounds(MANTA), md))
        fillD(MANTA, radUser(0.0, -8.0, 40.0, listOf(0.0 to hslCss(220.0, 60.0, 80.0, .16), 1.0 to hslCss(220.0, 60.0, 80.0, 0.0))))
        if (!black) {
            val w = hexC("#E8EFFF").copy(alpha = .7f)
            fillD("M6 -15 C 15 -17, 27 -13, 36 -5 C 26 -7.6, 15 -6, 8 -2.4 C 9 -7, 8 -11, 6 -15 Z", w)
            fillD("M-6 -15 C -15 -17, -27 -13, -36 -5 C -26 -7.6, -15 -6, -8 -2.4 C -9 -7, -8 -11, -6 -15 Z", w)
        }
        strokeD("M0 -20 C 1 -4, 1 14, 0 28", Color.White.copy(alpha = .1f), 3.0, ROUND)
        strokeD("M11.6 -24.6 C 28 -24.4, 52 -16.6, 71 4 M-11.6 -24.6 C -28 -24.4, -52 -16.6, -71 4", shade(rim, 12.0, .9), 1.3, ROUND)
        strokeD("M9.6 -33.2 C 11.2 -31.6, 11 -27.4, 11.6 -24.6 M-9.6 -33.2 C -11.2 -31.6, -11 -27.4, -11.6 -24.6", shade(rim, 18.0, .7), .9, ROUND)
        strokeD("M-6.4 -25.8 C -3 -24, 3 -24, 6.4 -25.8", (if (black) hexC("#E8EFFF") else hexC("#070A18")).copy(alpha = if (black) .75f else .7f), 1.0, ROUND)
    }
}

// ── Seasonal ─────────────────────────────────────────────────────────────────────────────────────

private fun DrawScope.jackOLantern(x: DecoCtx) {
    val g = x.o.k("i"); val face = x.o.int("p", 0); val cx = 12.0; val cy = 86.0
    val faces = mapOf(
        0 to "M${cx - 7} ${cy - 3} l3 -4 l3 4 Z M${cx + 1} ${cy - 3} l3 -4 l3 4 Z M${cx - 1} $cy l1 -2 l1 2 Z M${cx - 8} ${cy + 2.4} q8 7.4 16 0 l-2.4 1.2 l-1.4 -1.6 l-1.8 1.8 l-1.6 -1.8 l-1.6 1.8 l-1.8 -1.8 l-1.4 1.6 Z",
        1 to "M${cx - 7.4} ${cy - 5.6} l5.4 2.4 l-4.4 2.6 Z M${cx + 7.4} ${cy - 5.6} l-5.4 2.4 l4.4 2.6 Z M${cx - 8} ${cy + 3.6} l2 -2.6 l2 2 l2 -2.6 l2 2.6 l2 -2.6 l2 2 l2 -2.6 l2 2.6 l-1.6 2.6 l-2 -2 l-2 2.2 l-2 -2.2 l-2 2.2 l-2 -2.2 l-2 2 Z",
        2 to "M${cx - 6.4} ${cy - 3.6} a2.3 2.6 0 1 0 4.6 0 a2.3 2.6 0 1 0 -4.6 0 Z M${cx + 1.8} ${cy - 3.6} a2.3 2.6 0 1 0 4.6 0 a2.3 2.6 0 1 0 -4.6 0 Z M${cx - 6.6} ${cy + 1.4} q6.6 6.4 13.2 0 q-6.6 3.4 -13.2 0 Z",
    )
    val fp = faces[face] ?: faces[0]!!
    val fl = x.mo.flicker()
    withTransform({ scale(1.38f, 1.38f, Offset(d(cx), d(cy))) }) {
        // Candle glow: an objectBoundingBox radial on a 20x17 ellipse (squashed circle).
        withTransform({ scale(1f, 17f / 20f, Offset(d(cx + 9), d(cy - 7))) }) {
            glowCircle(cx + 9, cy - 7, 20.0, listOf(0.0 to hslCss(32.0, 100.0, 60.0, .34 * g), 1.0 to hslCss(32.0, 100.0, 60.0, 0.0)), .5, .5, .5, fl, x.u)
        }
        fillD(ovalPath(cx + 1, cy + 10.5, 12.5, 2.4), Color.Black.copy(alpha = .35f))
        val pk = radUser(cx - 3, cy - 6, 17.0, listOf(0.0 to hexC("#FFB25E"), .5 to hexC("#F57A1F"), 1.0 to hexC("#A93B0C")))
        for (e in listOf(ovalPath(cx - 6.2, cy, 7.2, 10.0), ovalPath(cx + 6.2, cy, 7.2, 10.0), ovalPath(cx, cy - .4, 7.8, 10.4))) { fillD(e, pk); strokeD(e, hexC("#7A2A06"), .6) }
        val stem = "M${cx - 2.2} ${cy - 13} C ${cx - 3} ${cy - 13}, ${cx - .2} ${cy - 17.4}, ${cx + 2.4} ${cy - 17} L ${cx + 2.2} ${cy - 15} C ${cx + 1} ${cy - 14.6}, ${cx + 1} ${cy - 13}, ${cx + 1.4} ${cy - 10.4} Z"
        fillD(stem, hexC("#4E6B2A")); strokeD(stem, hexC("#2C3F14"), .5)
        strokeD("M${cx + 2} ${cy - 15} q 5 -3 7 1 q -3 -1 -5 1.4", hexC("#6E8F3A"), .8, ROUND)
        fillD(fp, hexC("#3A1204"))
        fillD(fp, radUser(cx, cy, 9.0, listOf(0.0 to hexC("#FFF6C8"), .45 to hexC("#FFC94D"), 1.0 to hexC("#FF7A1A"))), fl)
        strokeD("M${cx - 11} ${cy - 5} C ${cx - 10} ${cy - 9}, ${cx - 7} ${cy - 10}, ${cx - 5} ${cy - 10}", Color.White.copy(alpha = .3f), .9, ROUND)
    }
}

private fun flake(x: Double, y: Double, r: Double, rot: Double): String {
    val sb = StringBuilder()
    for (i in 0 until 6) {
        val a = (rot + i * 60) * RAD; val ex = x + cos(a) * r; val ey = y + sin(a) * r
        sb.append("M${f1(x)} ${f1(y)} L${f1(ex)} ${f1(ey)} ")
        for (s in listOf(.45, .72)) {
            val px = x + cos(a) * r * s; val py = y + sin(a) * r * s; val bl = r * (if (s < .5) .36 else .24)
            for (side in listOf(-1, 1)) { val b = a + side * PI / 3; sb.append("M${f1(px)} ${f1(py)} L${f1(px + cos(b) * bl)} ${f1(py + sin(b) * bl)} ") }
        }
    }
    return sb.toString()
}
private fun DrawScope.frostCrown(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#BFE6FF"); val n = 7 + x.o.int("n", 2) * 4
    val icicles = memo("ice|$n") {
        val rand = rng(1225); val sb = StringBuilder()
        for (i in 0 until n) {
            val deg = -74 + (148.0 * i) / (n - 1) + (rand() - .5) * 5
            val l = 2.6 + rand() * (if (i % 3 == 1) 7 else 4); val w = .9 + rand() * .7
            val bx = polar(52.6, deg)[0]; val lp = polar(52.6, deg - w * 1.1); val rp = polar(52.6, deg + w * 1.1); val tp = polar(52.6 - l, deg + (rand() - .5) * 2)
            sb.append("M${f1(lp[0])} ${f1(lp[1])} Q ${f1((lp[0] + tp[0]) / 2 + (bx - tp[0]) * .1)} ${f1((lp[1] + tp[1]) / 2)} ${f1(tp[0])} ${f1(tp[1])} Q ${f1((rp[0] + tp[0]) / 2)} ${f1((rp[1] + tp[1]) / 2)} ${f1(rp[0])} ${f1(rp[1])} Z ")
        }
        sb.toString()
    }
    val arc = arcPath(53.0, -80.0, 80.0)
    // The rime edge and the icicles never move: drawn once into a bitmap (see cachedArt).
    cachedArt("frost|$n|${t}", x.u, -10, -20, 120, 60) {
        strokeD(arc, shade(t, 10.0, .3), 4.2, ROUND)
        strokeD(arc, shade(t, 30.0, .95), 1.1, ROUND, dash = dashU(doubleArrayOf(5.0, .8, 2.0, 1.2, 7.0, .6), 0.0))
        fillD(icicles, radUser(50.0, 50.0, 54.0, listOf(.82 to shade(t, 0.0, .15), .94 to shade(t, 22.0, .85), 1.0 to Color.White)))
    }
    listOf(doubleArrayOf(-50.0, 62.5, 7.4, 8.0), doubleArrayOf(6.0, 63.5, 5.4, 20.0), doubleArrayOf(46.0, 61.5, 6.2, 0.0)).forEachIndexed { i, (deg, r, size, rot) ->
        val p = polar(r, deg)
        // `.pc-twinkle` with no transform-box: scales about the SVG origin (0,0), exactly as desktop does.
        val (op, sc) = x.mo.twinkle(-i * 1.2)
        withTransform({ scale(d(sc), d(sc), Offset.Zero) }) {
            if (!sk("f-glow")) glowCircle(p[0], p[1], size * 1.5, listOf(0.0 to shade(t, 30.0, .85), .4 to shade(t, 10.0, .3), 1.0 to shade(t, 0.0, 0.0)), .5, .5, .5, op, x.u)
        }
        val fk = flake(p[0], p[1], size, rot)
        if (!sk("f-flake")) { strokeD(fk, shade(t, 4.0, .5), 1.5, ROUND); strokeD(fk, shade(t, 32.0), .6, ROUND) }
    }
}

// ── Halos (halos.tsx) ────────────────────────────────────────────────────────────────────────────

private class Orbit(val cx: Double, val cy: Double, val tilt: Double, val rx: Double, val ry: Double)
/** One half of a tilted orbit frame (far = behind the avatar), clipped; `block` draws in the frame's own coordinates. */
private inline fun DrawScope.orbitHalf(f: Orbit, far: Boolean, block: DrawScope.() -> Unit) {
    withTransform({ translate(d(f.cx), d(f.cy)); rotate(d(f.tilt), Offset.Zero) }) {
        val top = if (far) -f.ry - 40 else 0.0
        if (sk("clip")) block() else clipRect(d(-f.rx - 20), d(top), d(f.rx + 20), d(top + f.ry + 40)) { block() }
    }
}
/** Bodies riding the orbit, upright and round: position on the ellipse at phase + the shared spin. */
private inline fun DrawScope.riders(f: Orbit, phases: List<Double>, spin: Double, body: DrawScope.(Int) -> Unit) {
    phases.forEachIndexed { i, ph ->
        val a = (ph + spin) * RAD
        withTransform({ translate(d(f.rx * cos(a)), d(f.ry * sin(a))) }) { body(i) }
    }
}
// Ellipses go through a Path, not drawOval: the emulator's GPU died on Skia's analytic stroked-ellipse shader for
// these thin, eccentric orbits.
private fun DrawScope.ellipseStroke(rx: Double, ry: Double, c: Color, w: Double, cy: Double = 0.0, dash: PathEffect? = null) =
    drawPath(svgPath(ovalPath(0.0, cy, rx, ry)), c, style = Stroke(d(w), cap = if (dash != null) ROUND else StrokeCap.Butt, pathEffect = dash))
private fun DrawScope.ellipseStroke(rx: Double, ry: Double, b: Brush, w: Double) = drawPath(svgPath(ovalPath(0.0, 0.0, rx, ry)), b, style = Stroke(d(w)))

private val ORRERY = Orbit(50.0, 50.0, -22.0, 66.0, 17.0)
private val MOONS = listOf(205.0 to 4.4, 52.0 to 2.9, 318.0 to 1.9)
private fun DrawScope.orrery(x: DecoCtx, far: Boolean) {
    val t = itemTint(x.o, x.tint, "#9FB8FF"); val n = x.o.int("p", 1) + 1; val f = ORRERY; val cp = x.compact
    val dim = if (far) (if (cp) .7 else .55) else 1.0
    orbitHalf(f, far) {
        if (sk("o-lines")) {} else if (cp) ellipseStroke(f.rx, f.ry, shade(t, 16.0, .85 * dim, -10.0), 2.2)
        else {
            ellipseStroke(f.rx, f.ry, shade(t, 6.0, .42 * dim), .7)
            ellipseStroke(f.rx + 2.4, f.ry + .62, shade(t, 0.0, .16 * dim), .45)
            val ov = ovalPath(0.0, 0.0, f.rx, f.ry)
            if (!sk("o-dust")) dashed(ov, 100.0, doubleArrayOf(.01, 1.99, .01, 3.49, .01, 2.49), x.mo.dashflow(10.0), shade(t, 24.0, .85 * dim, -20.0), 1.05)
        }
        riders(f, MOONS.take(n).map { it.first }, x.mo.orbit()) { i ->
            val r = MOONS[i].second * (if (cp) 1.8 else 1.0)
            val gr = r * (if (cp) 2.2 else 2.6)
            if (!sk("o-glow")) glowCircle(0.0, 0.0, gr, listOf(0.0 to shade(t, 20.0, (if (cp) .8 else .5) * dim), 1.0 to shade(t, 0.0, 0.0)), .5, .5, .5, 1.0, x.u)
            if (!sk("o-moon")) glowCircle(0.0, 0.0, r, listOf(0.0 to shade(t, 34.0, 1.0, -30.0), .45 to shade(t, 8.0), .85 to shade(t, -26.0), 1.0 to shade(t, -40.0)), .34, .3, .8, 1.0, x.u)
            if (!sk("o-hl")) strokeD("M${f1(-r * .15)} ${f1(-r)} A ${f1(r)} ${f1(r)} 0 0 1 ${f1(r * .98)} ${f1(r * .2)}", Color.White.copy(alpha = (if (far) (if (cp) .45 else .25) else (if (cp) .85 else .55)).toFloat()), if (cp) 1.1 else .45, ROUND)
        }
    }
}

private class Corona(val groups: List<String>, val limb: String)
private fun DrawScope.eclipseBack(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#FFE3A6"); val g = x.o.k("i"); val cp = x.compact
    val geo = memo("eclipse|$cp") {
        val rand = rng(1999 + 8 * 11); val helmets = listOf(28.0 to 15.0, 196.0 to 13.0, 292.0 to 10.0)
        val groups = Array(3) { StringBuilder() }; val count = if (cp) 40 else 96; val pad = if (cp) 2.4 else 1.6
        for (i in 0 until count) {
            val deg = (i.toDouble() / count) * 360 + (rand() - .5) * (if (cp) 5.0 else 3.2)
            var l = 3 + rand() * rand() * 9
            for ((hd, hl) in helmets) { val dd = abs((((deg - hd) % 360) + 540) % 360 - 180); l += hl * (if (cp) 1.25 else 1.0) * exp(-(dd * dd) / (2 * 11 * 11)) * (.75 + rand() * .25) }
            val r1 = 50.5 + l; val bend = (rand() - .5) * 3.5
            if (inGap(deg, 50.5, pad) || inGap(deg, r1, pad) || inGap(deg + bend, r1, pad)) continue
            val p0 = polar(50.5, deg); val pm = polar(50.5 + l * .55, deg + bend * .5); val p1 = polar(r1, deg + bend)
            groups[i % 3].append("M${f1(p0[0])} ${f1(p0[1])} Q ${f1(pm[0])} ${f1(pm[1])} ${f1(p1[0])} ${f1(p1[1])} ")
        }
        Corona(groups.map { it.toString() }, gappedRing(51.2, if (cp) 2.0 else 1.2, 1.2).d)
    }
    val glow = if (cp) listOf(.66 to shade(t, 14.0, .8 * g), .74 to shade(t, 6.0, .38 * g), .86 to shade(t, 0.0, .1 * g), 1.0 to shade(t, 0.0, 0.0))
    else listOf(.66 to shade(t, 10.0, .55 * g), .72 to shade(t, 4.0, .24 * g), .82 to shade(t, 0.0, .07 * g), 1.0 to shade(t, 0.0, 0.0))
    val fade = if (cp) listOf(.68 to shade(t, 30.0, 1.0, -20.0), .82 to shade(t, 18.0, .8), .94 to shade(t, 8.0, .32), 1.0 to shade(t, 0.0, .05))
    else listOf(.68 to shade(t, 30.0, .95, -20.0), .78 to shade(t, 16.0, .5), .9 to shade(t, 6.0, .12), 1.0 to shade(t, 0.0, 0.0))
    circle(50.0, 50.0, 74.0, radUser(50.0, 50.0, 74.0, glow), x.mo.breathe())
    val st = radUser(50.0, 50.0, 74.0, fade)
    // The streamers and the limb never move (only each streamer group's opacity shimmers): rasterised once per size.
    geo.groups.forEachIndexed { i, p ->
        val so = min(1.0, (if (cp) .8 + i * .1 else .45 + i * .12) * g)
        cachedArt("corona|$cp|$i|$t|$g", x.u, -30, -30, 160, 160, d(x.mo.corona(-i * 1.9, 5.4 + i * .9))) { strokeD(p, st, if (cp) 1.5 + i * .35 else .32 + i * .1, ROUND, alpha = so) }
    }
    cachedArt("limb|$cp|$t|$g", x.u, -10, -10, 120, 120) {
        strokeD(geo.limb, shade(t, 10.0, (if (cp) .6 else .4) * g), if (cp) 4.0 else 3.2, ROUND)
        strokeD(geo.limb, shade(t, 34.0, .95, -30.0), if (cp) 1.8 else .9, ROUND)
    }
}
private fun DrawScope.eclipseFront(x: DecoCtx) {
    if (x.o.int("p", 0) != 1) return
    val t = itemTint(x.o, x.tint, "#FFE3A6"); val (px, py) = polar(51.4, 312.0)
    glowCircle(px, py, 11.0, listOf(0.0 to hslCss(48.0, 100.0, 98.0), .18 to shade(t, 30.0, .9, -20.0), .5 to shade(t, 10.0, .25), 1.0 to shade(t, 0.0, 0.0)), .5, .5, .5, x.mo.breathe(), x.u)
    val (op, sc) = x.mo.twinkle()
    about(px, py, 0.0, sx = sc, sy = sc) { strokeD("M${f1(px - 12)} ${f1(py)} L${f1(px + 12)} ${f1(py)} M${f1(px)} ${f1(py - 9)} L${f1(px)} ${f1(py + 9)}", hexC("#FFFBEF").copy(alpha = (.85 * op).toFloat()), .55, ROUND) }
    circle(px, py, 1.5, hexC("#FFFDF6"))
    for ((deg, r) in listOf(300.0 to .7, 323.0 to .55, 292.0 to .45)) { val b = polar(51.2, deg); circle(b[0], b[1], r, hexC("#FFF6DC").copy(alpha = .9f)) }
}

private class Crystal(val facets: List<Pair<String, String?>>, val lit: List<Pair<Double, Double>>, val edges: String, val outs: List<String>, val outer: String, val inner: String, val fringe: List<String>, val count: Int)
private fun DrawScope.crystalRing(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#C9D8FF"); val g = x.o.k("i"); val prism = x.o.int("p", 0) == 1
    val r0 = 53.6; val r1 = 60.0; val n = 40; val step = 360.0 / n
    val geo = memo("crystal") {
        val gh = gapHalf((r0 + r1) / 2, (r1 - r0) / 2 + .8); val end = 495 - gh - .5
        val rand = rng(4111); fun p(r: Double, dg: Double) = pt(polar(r, dg))
        val first = 135 + gh + .5; val count = floor((end - first) / step).toInt(); val last = first + count * step
        val facets = ArrayList<Pair<String, String?>>(); val lits = ArrayList<Pair<Double, Double>>(); val edges = StringBuilder(); val fringe = ArrayList<String>()
        for (i in 0 until count) {
            val a0 = first + i * step; val a1 = a0 + step; val am = a0 + step / 2
            val lit = min(1.0, (.5 + .5 * cos(((am - 315) * PI) / 180)) * .6 + rand().pow(1.6) * .6)
            val lit2 = min(1.0, lit * .45 + rand() * .4)
            facets.add("M${p(r1, a0)} L${p(r1, a1)} L${p(r0, am)} Z" to (if (i < count - 1) "M${p(r0, am)} L${p(r1, a1)} L${p(r0, am + step)} Z" else null))
            lits.add(lit to lit2)
            edges.append("M${p(r0, am)} L${p(r1, a0)} M${p(r0, am)} L${p(r1, a1)} ")
            fringe.add(arcPath(r1 + .9, a0 + .4, a1 - .4))
        }
        Crystal(facets, lits, edges.toString(), facets.map { it.first }, arcPath(r1, first, last), arcPath(r0, first + step / 2, last - step / 2), fringe, count)
    }
    geo.facets.forEachIndexed { i, (out, inn) ->
        val (lit, lit2) = geo.lit[i]
        fillD(out, shade(t, -16 + 46 * lit, .32 + .6 * lit, -22 - 14 * lit))
        if (inn != null) fillD(inn, shade(t, -18 + 38 * lit2, .24 + .4 * lit2, -30.0))
    }
    strokeD(geo.edges, shade(t, 40.0, .42, -50.0), .22)
    val sweepA = min(1.0, .6 * g)
    geo.outs.forEachIndexed { i, out -> val a = x.mo.facet(-(i.toDouble() / geo.count) * 7.2); if (a > 0) fillD(out, SolidColor(shade(t, 40.0, .95, -50.0)), a * sweepA) }
    strokeD(geo.outer, shade(t, 40.0, .85, -50.0), .4)
    strokeD(geo.inner, shade(t, 30.0, .4, -40.0), .3)
    if (prism) geo.fringe.forEachIndexed { i, f -> val hue = ((i * 360.0) / geo.count * 1.4 + 200) % 360; strokeD(f, hslCss(hue, 95.0, 70.0, .6 * min(1.2, g)), .8) }
    listOf(Triple(312.0, r1 - .3, 6.5), Triple(30.0, r1 - .4, 4.4), Triple(238.0, r1 - .4, 3.6)).forEachIndexed { i, (deg, r, sz) ->
        val (px, py) = polar(r, deg); val (op, sc) = x.mo.twinkle(-i * 1.3)
        about(px, py, 0.0, sx = sc, sy = sc) {
            glowCircle(px, py, sz * .55, listOf(0.0 to hslCss(0.0, 0.0, 100.0, .95), .25 to shade(t, 30.0, .45), 1.0 to shade(t, 0.0, 0.0)), .5, .5, .5, op, x.u)
            strokeD("M${f1(px - sz)} ${f1(py)} L${f1(px + sz)} ${f1(py)} M${f1(px)} ${f1(py - sz * .8)} L${f1(px)} ${f1(py + sz * .8)}", Color.White.copy(alpha = (.9 * op).toFloat()), .45, ROUND)
        }
    }
}

private class Sky(val stars: List<DoubleArray>, val chains: List<String>)
private fun DrawScope.starChart(x: DecoCtx) {
    val t = itemTint(x.o, x.tint, "#CFE0FF"); val count = listOf(0, 16, 24, 34).getOrElse(x.o.int("n", 2)) { 24 }
    val sky = memo("sky|$count") {
        val rand = rng(1987); val stars = ArrayList<DoubleArray>() // x, y, deg, m
        var tries = 0
        while (stars.size < count && tries < 600) {
            tries++
            val deg = rand() * 360; val r = 53.5 + rand() * 12.5
            if (inGap(deg, r, 3.2)) continue
            if (r > 62 && (deg < 0 || deg > 360)) continue
            val (sx, sy) = polar(r, deg)
            if (stars.any { hypot(it[0] - sx, it[1] - sy) < 4.2 }) continue
            stars.add(doubleArrayOf(sx, sy, deg, rand().pow(2.6)))
        }
        val byAngle = stars.sortedBy { it[2] }; val chains = ArrayList<String>(); var cur = ArrayList<DoubleArray>()
        fun chain() = cur.mapIndexed { i, p -> "${if (i > 0) "L" else "M"}${f1(p[0])} ${f1(p[1])}" }.joinToString(" ")
        for (s in byAngle) {
            val prev = cur.lastOrNull()
            if (prev != null && (s[2] - prev[2] > 24 || hypot(s[0] - prev[0], s[1] - prev[1]) > 14 || cur.size >= 5)) { if (cur.size >= 3) chains.add(chain()); cur = ArrayList() }
            cur.add(s)
        }
        if (cur.size >= 3) chains.add(chain())
        Sky(stars, chains)
    }
    val linked = x.o.int("p", 0) == 0
    strokeD(gappedRing(59.5, .6, .3).d, shade(t, 6.0, .3), .35, dash = dashU(doubleArrayOf(.5, 1.8), 0.0))
    if (linked) sky.chains.take(4).forEachIndexed { i, c -> dashed(c, 100.0, doubleArrayOf(100.0, 100.0), x.mo.trace(-i * 3.1), shade(t, 18.0, .55, -10.0), .42) }
    sky.stars.forEachIndexed { i, s ->
        val size = .45 + s[3] * 1.5; val bright = s[3] > .42
        val (op, sc) = if (i % 2 == 1) x.mo.twinkle(-(i % 7) * .7, 2.6 + (i % 5) * .5) else 1.0 to 1.0
        about(s[0], s[1], 0.0, sx = sc, sy = sc) {
            if (bright) {
                glowCircle(s[0], s[1], size * 3, listOf(0.0 to hslCss(0.0, 0.0, 100.0), .3 to shade(t, 22.0, .55, -20.0), 1.0 to shade(t, 0.0, 0.0)), .5, .5, .5, op, x.u)
                strokeD("M${f1(s[0] - size * 3.2)} ${f1(s[1])} L${f1(s[0] + size * 3.2)} ${f1(s[1])} M${f1(s[0])} ${f1(s[1] - size * 3.2)} L${f1(s[0])} ${f1(s[1] + size * 3.2)}", shade(t, 30.0, .7 * op, -30.0), .3, ROUND)
            }
            circle(s[0], s[1], size * .55, shade(t, 32.0, op, -45.0))
        }
    }
}

private fun DrawScope.neonRing(x: DecoCtx) {
    val ci = max(0, min(NEON.size - 1, x.o.int("c", 0)))
    val a = hsl(NEON[ci].second); val b = hsl(NEON_OUTER[ci])
    val inner = gappedRing(54.2, 2.4, 2.0); val g2 = gapHalf(60.0, 2.4, 2.0)
    val runs = listOf(135 + g2 to 252.0, 262.0 to 495 - g2)
    val br = x.mo.breathe()
    fun tube(p: String, c: Hsl, op: Double = 1.0) {
        strokeD(p, shade(c, 0.0, .26 * br * op), 6.5, ROUND)
        strokeD(p, shade(c, 2.0, op), 2.1, ROUND)
        strokeD(p, shade(c, 36.0, .95 * op, -40.0), .7, ROUND)
    }
    tube(inner.d, a); tube(arcPath(60.0, runs[0].first, runs[0].second), b)
    tube(arcPath(60.0, runs[1].first, runs[1].second), b, if (x.o.int("p", 0) == 1) x.mo.neonFlicker() else 1.0)
    for (deg in listOf(200.0, 300.0, 20.0, 80.0)) { val p1 = polar(52.4, deg); val p2 = polar(61.8, deg); line(p1[0], p1[1], p2[0], p2[1], hexC("#0F1322").copy(alpha = .85f), 1.1, ROUND) }
    fun cap(r: Double, deg: Double) {
        val (cx, cy) = polar(r, deg)
        withTransform({ rotate(d(deg), Offset(d(cx), d(cy))) }) {
            val rp = Path().apply { addRoundRect(androidx.compose.ui.geometry.RoundRect(Rect(d(cx - 1.6), d(cy - 1.6), d(cx + 1.6), d(cy + 1.6)), androidx.compose.ui.geometry.CornerRadius(.9f))) }
            drawPath(rp, hexC("#14182A")); drawPath(rp, hexC("#3A4266"), style = Stroke(.4f))
        }
    }
    cap(54.2, inner.a0 - 1.2); cap(54.2, inner.a1 + 1.2)
    cap(60.0, runs[0].first - 1); cap(60.0, runs[0].second + 1); cap(60.0, runs[1].first - 1); cap(60.0, runs[1].second + 1)
}

private val CIRCLET_F = Orbit(50.0, 5.0, -5.0, 33.0, 8.4)
private fun DrawScope.circlet(x: DecoCtx, far: Boolean) {
    val metal = hsl(pick(CIRCLET, x.o["c"] as? Int).second); val gem = itemTint(x.o, x.tint, "#6FB7FF"); val f = CIRCLET_F
    val phases = List(9) { (it / 9.0) * 360 + 12 }
    withTransform({ translate(0f, d(x.mo.bob())) }) {
        if (far) withTransform({ scale(1f, d((f.ry + 9) / (f.rx + 10)), Offset(d(f.cx), d(f.cy - 4))) }) {
            glowCircle(f.cx, f.cy - 4, f.rx + 10, listOf(0.0 to shade(metal, 20.0, .36), .6 to shade(metal, 10.0, .12), 1.0 to shade(metal, 0.0, 0.0)), .5, .5, .5, x.mo.breathe(), x.u)
        }
        orbitHalf(f, far) {
            ellipseStroke(f.rx, f.ry, shade(metal, if (far) -34.0 else -26.0), 3.4)
            if (far) ellipseStroke(f.rx, f.ry, shade(metal, -10.0), 2.4)
            else ellipseStroke(f.rx, f.ry, linBox(Rect(d(-f.rx), d(-f.ry), d(f.rx), d(f.ry)), listOf(0.0 to shade(metal, 26.0), .5 to shade(metal, 0.0), 1.0 to shade(metal, -34.0))), 2.4)
            ellipseStroke(f.rx, f.ry, shade(metal, 34.0, if (far) .35 else .85, -30.0), .45, cy = -.75)
            riders(f, phases, x.mo.orbit()) { i ->
                if (i % 3 == 0) {
                    val sp = "M0 -6.2 L2 -1.4 L0 -0.4 L-2 -1.4 Z"
                    fillD(sp, shade(metal, if (far) -12.0 else 14.0)); strokeD(sp, shade(metal, -36.0), .3, join = StrokeJoin.Round)
                    val op = if (far) .75 else 1.0
                    glowCircle(0.0, 0.0, 2.1, listOf(0.0 to hslCss(0.0, 0.0, 100.0, .95), .3 to shade(gem, 14.0), 1.0 to shade(gem, -30.0)), .35, .3, .8, op, x.u)
                    drawCircle(shade(metal, -30.0, op), 2.1f, Offset.Zero, style = Stroke(.35f))
                } else circle(0.0, 0.0, .85, shade(metal, if (far) 6.0 else 30.0, if (far) .7 else 1.0, -20.0))
            }
        }
    }
}

private const val BAT_WING = "M0 -0.6 C -1.6 -2.6, -4.2 -3.6, -7.6 -2.4 C -6.6 -1.6, -6.4 -0.6, -6.8 0.6 C -5.6 -0.2, -4.6 0, -4 0.9 C -3.2 0.1, -2.2 0.2, -1.4 1.2 Z"
private fun DrawScope.bat(s: Double, delay: Double, rim: Color, rimW: Double, mo: Mo) {
    val ink = hexC("#120B1F")
    withTransform({ scale(d(s), d(s), Offset.Zero) }) {
        val (fx, fy) = mo.flap(delay)
        withTransform({ scale(d(fx), d(fy), Offset.Zero) }) {
            fillD(BAT_WING, ink); strokeD(BAT_WING, rim, rimW, join = StrokeJoin.Round)
            withTransform({ scale(-1f, 1f, Offset.Zero) }) { fillD(BAT_WING, ink); strokeD(BAT_WING, rim, rimW, join = StrokeJoin.Round) }
        }
        val body = ovalPath(0.0, .3, 1.25, 1.9)
        fillD(body, ink); strokeD(body, rim, rimW * .86)
        fillD("M-1 -1.2 L-1.1 -2.9 L-0.35 -1.7 L0.35 -1.7 L1.1 -2.9 L1 -1.2 Z", ink)
        circle(-.45, -.9, .22, hexC("#FFB34D")); circle(.45, -.9, .22, hexC("#FFB34D"))
    }
}
private val BATS = Orbit(50.0, 47.0, -10.0, 61.0, 15.0)
private fun DrawScope.batHalo(x: DecoCtx, far: Boolean) {
    val moon = itemTint(x.o, x.tint, "#F4E9C8"); val five = x.o.int("p", 0) == 1; val cp = x.compact
    val phases = if (five) listOf(8.0, 80.0, 150.0, 226.0, 300.0) else listOf(20.0, 140.0, 262.0)
    val sizes = listOf(2.1, 1.6, 1.85, 1.45, 1.75)
    val rim = if (cp) shade(moon, 8.0, if (far) .6 else .85) else shade(moon, 10.0, if (far) .35 else .6)
    val mx = if (cp) 12.0 else 13.0; val my = if (cp) 5.0 else 6.0; val mr = if (cp) 13.5 else 11.0
    fun m(v: Double) = v * (mr / 11)
    if (far) {
        circle(mx, my, mr * (24.0 / 11), radUser(mx, my, mr * (24.0 / 11), listOf(.45 to shade(moon, 0.0, if (cp) .5 else .32), 1.0 to shade(moon, 0.0, 0.0))), x.mo.breathe())
        glowCircle(mx, my, mr, listOf(0.0 to shade(moon, 16.0, 1.0, -10.0), .7 to shade(moon, if (cp) 4.0 else 0.0), 1.0 to shade(moon, -18.0)), .38, .34, .75, 1.0, x.u)
        val cr = shade(moon, -16.0, .55)
        circle(mx + m(-3.5), my + m(-2.4), m(2.1), cr); circle(mx + m(2.6), my + m(3.6), m(1.4), cr); circle(mx + m(3.4), my + m(-3.8), m(.9), cr); circle(mx + m(-4.4), my + m(3.2), m(.8), cr)
    }
    orbitHalf(BATS, far) {
        ellipseStroke(BATS.rx, BATS.ry, shade(moon, 0.0, if (far) .07 else .12), .5, dash = dashU(doubleArrayOf(.6, 2.4), 0.0))
        riders(BATS, phases, x.mo.orbit()) { i -> bat(sizes[i] * (if (far) .9 else 1.0) * (if (cp) 1.5 else 1.0), -i * .13, rim, if (cp) .62 else .35, x.mo) }
    }
}

// ── the table ────────────────────────────────────────────────────────────────────────────────────

private class Art(val back: (DrawScope.(DecoCtx) -> Unit)? = null, val front: (DrawScope.(DecoCtx) -> Unit)? = null)
private val ART: Map<String, Art> = mapOf(
    "lume-ring" to Art(front = { lumeRing(it) }),
    "deep-dash" to Art(front = { deepDash(it) }),
    "keys-peek" to Art(back = { keysHead(it) }, front = { keysPaws(it) }),
    "dive-bezel" to Art(front = { diveBezel(it) }),
    "kelp" to Art(back = { kelpBack(it) }, front = { kelpFront(it) }),
    "seagrass" to Art(back = { seagrass(it) }),
    "sea-fan" to Art(front = { seaFan(it) }),
    "aurora-ring" to Art(front = { auroraRing(it) }),
    "abyss-halo" to Art(front = { abyssHalo(it) }),
    "manta" to Art(back = { manta(it) }),
    "pearl-string" to Art(front = { pearlString(it) }),
    "jack-o-lantern" to Art(front = { jackOLantern(it) }),
    "frost-crown" to Art(front = { frostCrown(it) }),
    "orrery" to Art(back = { orrery(it, true) }, front = { orrery(it, false) }),
    "eclipse" to Art(back = { eclipseBack(it) }, front = { eclipseFront(it) }),
    "crystal-ring" to Art(front = { crystalRing(it) }),
    "star-chart" to Art(front = { starChart(it) }),
    "neon-ring" to Art(front = { neonRing(it) }),
    "circlet" to Art(back = { circlet(it, true) }, front = { circlet(it, false) }),
    "bat-halo" to Art(back = { batHalo(it, true) }, front = { batHalo(it, false) }),
)

/** Desktop `resolveDecoration`: the id, or a legacy `<base>-ember|violet` variant (the base art at a fixed hue). */
fun resolveDecoration(id: String?): Pair<String, Int?>? {
    if (id == null) return null
    if (id in ART) return id to null
    val m = Regex("^(lume-ring|deep-dash|keys-peek)-(ember|violet)$").find(id) ?: return null
    return m.groupValues[1] to (if (m.groupValues[2] == "ember") 22 else 272)
}
fun hasDecorationArt(id: String?) = resolveDecoration(id) != null
fun hasBackLayer(id: String?) = resolveDecoration(id)?.let { ART[it.first]?.back != null } == true

private val SPEED_K = mapOf(1 to 1.6, 2 to 1.0, 3 to .6)
/**
 * Draw one layer of a decoration over an avatar `sizePx` across (the DrawScope's origin = the avatar's top-left).
 * Art is in desktop's 100-unit box, scaled to the avatar, with the status-dot SAFE_ZONE cut out.
 */
fun DrawScope.drawDecorationLayer(id: String, opts: Opts, tint: Long?, sizePx: Float, back: Boolean, compact: Boolean, t: Double, still: Boolean) {
    val (base, legacyHue) = resolveDecoration(id) ?: return
    val art = ART[base] ?: return
    val layer = (if (back) art.back else art.front) ?: return
    val o = if (legacyHue != null) opts + ("h" to legacyHue) else opts
    val u = sizePx / 100f
    val ctx = DecoCtx(o, tint, compact, Mo(t, still, (o["s"] as? Int)?.let { SPEED_K[it] } ?: 1.0), u)
    withTransform({ scale(u, u, Offset.Zero) }) {
        val hole = Path().apply { addOval(Rect(Offset(SafeZone.cx.toFloat(), SafeZone.cy.toFloat()), SafeZone.r.toFloat())) }
        clipPath(hole, ClipOp.Difference) { layer(ctx) }
    }
}

private fun hexC(s: String) = Color(android.graphics.Color.parseColor(s))
