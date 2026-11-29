package chat.cipherline.nativeapp.ui

import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withStyle
import chat.cipherline.nativeapp.design.Cl
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin

// Drawing kit for the full-screen easter-egg moments (desktop `components/moments/views/*` + `styles/moment-*.css`).
// Scenes draw in DESIGN units (= desktop CSS px) around an anchor at the centre of the stage; [MomentHost] scales the
// canvas, so a scene never needs to know the phone's density. Time `t` is milliseconds since the moment began.

internal val MC_LUME = Color(0xFF25E0C8)
internal val MC_FLASH = Color(0xFFFF6B5E)
internal val MC_GLOW = Color(0xFFFFC94D)
internal val MC_PINK = Color(0xFFFF8FB1)
internal val MC_BLUE = Color(0xFF5E8EE0)
internal val MC_TEXT = Color(0xFFF4F7FF)
internal val MC_ABYSS = Color(0xFF0B0F1E)
internal val MC_DEEP = Color(0xFF131A30)
internal val MC_BORDER = Color(0xFF2A3558)
internal val MC_MUTED = Color(0xFF9AA6C8)

internal fun mhex(s: String) = Color(android.graphics.Color.parseColor(s))

/** What a scene needs besides the DrawScope: the clock, the stage size in design units and a text measurer. */
internal class MStage(val tm: TextMeasurer, val t: Float, val W: Float, val H: Float, val exitAt: Float, val exitDur: Float) {
    val vw get() = W / 100f
    val vh get() = H / 100f
}

internal fun seg(t: Float, a: Float, b: Float) = ((t - a) / (b - a)).coerceIn(0f, 1f)
internal fun lerp(a: Float, b: Float, f: Float) = a + (b - a) * f

/** CSS cubic-bezier solver. */
internal fun cbez(x1: Float, y1: Float, x2: Float, y2: Float, x: Float): Float {
    if (x <= 0f) return 0f
    if (x >= 1f) return 1f
    fun bx(s: Float) = 3 * (1 - s) * (1 - s) * s * x1 + 3 * (1 - s) * s * s * x2 + s * s * s
    fun by(s: Float) = 3 * (1 - s) * (1 - s) * s * y1 + 3 * (1 - s) * s * s * y2 + s * s * s
    var lo = 0f; var hi = 1f; var s = x
    repeat(22) { val v = bx(s); if (abs(v - x) < 1e-4f) return by(s); if (v < x) lo = s else hi = s; s = (lo + hi) / 2 }
    return by(s)
}
internal fun eInOut(x: Float) = cbez(.45f, 0f, .55f, 1f, x)
internal fun eOut(x: Float) = cbez(.2f, .8f, .3f, 1f, x)
internal fun eBack(x: Float) = cbez(.2f, .8f, .3f, 1.25f, x)
internal fun eEase(x: Float) = cbez(.25f, .1f, .25f, 1f, x)
internal fun eIn(x: Float) = cbez(.42f, 0f, 1f, 1f, x)
/** Eased progress of [a, b]. */
internal fun MStage.p(a: Float, b: Float, e: (Float) -> Float = ::eInOut) = e(seg(t, a, b))
/** 1 until the exit starts, then eases to 0 over [exitDur] (the host's `mo-view-out`). */
internal fun MStage.alive(): Float = 1f - eInOut(seg(t, exitAt, exitAt + exitDur))
internal fun MStage.exitDrop(): Float = 12f * eInOut(seg(t, exitAt, exitAt + exitDur))

/** Global alpha multiplier for the helpers below (set by [fade]). Drawing is single-threaded. */
private var ALPHA = 1f
internal inline fun fade(a: Float, block: () -> Unit) { val old = ALPHA; ALPHA = old * a.coerceIn(0f, 1f); try { block() } finally { ALPHA = old } }
private fun Color.fa() = copy(alpha = alpha * ALPHA)

internal inline fun DrawScope.at(x: Float, y: Float, rot: Float = 0f, sx: Float = 1f, sy: Float = sx, block: DrawScope.() -> Unit) {
    withTransform({ translate(x, y); if (rot != 0f) rotate(rot, Offset.Zero); if (sx != 1f || sy != 1f) scale(sx, sy, Offset.Zero) }) { block() }
}

internal fun DrawScope.circ(x: Float, y: Float, r: Float, c: Color) { if (r > 0f) drawCircle(c.fa(), r, Offset(x, y)) }
internal fun DrawScope.ov(x: Float, y: Float, w: Float, h: Float, c: Color) { drawOval(c.fa(), Offset(x, y), Size(w, h)) }
internal fun DrawScope.ring(x: Float, y: Float, r: Float, c: Color, sw: Float) { if (r > 0f) drawCircle(c.fa(), r, Offset(x, y), style = Stroke(sw)) }
internal fun DrawScope.rr(x: Float, y: Float, w: Float, h: Float, r: Float, c: Color) { drawRoundRect(c.fa(), Offset(x, y), Size(w, h), CornerRadius(r, r)) }
internal fun DrawScope.rrs(x: Float, y: Float, w: Float, h: Float, r: Float, c: Color, sw: Float) { drawRoundRect(c.fa(), Offset(x, y), Size(w, h), CornerRadius(r, r), style = Stroke(sw)) }
internal fun DrawScope.ln(x1: Float, y1: Float, x2: Float, y2: Float, c: Color, sw: Float, round: Boolean = true) {
    drawLine(c.fa(), Offset(x1, y1), Offset(x2, y2), sw, if (round) StrokeCap.Round else StrokeCap.Butt)
}
internal fun DrawScope.mfillD(d: String, c: Color) { drawPath(svgPath(d), c.fa(), style = Fill) }
internal fun DrawScope.mstrokeD(d: String, c: Color, sw: Float, round: Boolean = true) {
    drawPath(svgPath(d), c.fa(), style = Stroke(sw, cap = if (round) StrokeCap.Round else StrokeCap.Butt, join = if (round) StrokeJoin.Round else StrokeJoin.Miter))
}
internal fun DrawScope.dashD(d: String, c: Color, sw: Float, on: Float, off: Float) {
    drawPath(svgPath(d), c.fa(), style = Stroke(sw, cap = StrokeCap.Butt, pathEffect = androidx.compose.ui.graphics.PathEffect.dashPathEffect(floatArrayOf(on, off))))
}
internal fun DrawScope.star4(x: Float, y: Float, r: Float, c: Color) {
    at(x, y) { mfillD("M0 ${-r} L${r * .2f} ${-r * .2f} L$r 0 L${r * .2f} ${r * .2f} L0 $r L${-r * .2f} ${r * .2f} L${-r} 0 L${-r * .2f} ${-r * .2f} Z", c) }
}

// Text sizes are in design px: the canvas is already scaled by the stage factor, so lay out at `size` device px.
private fun DrawScope.style(size: Float, color: Color, weight: Int = 600) =
    TextStyle(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(weight), color = color.fa(), fontSize = size.toSp())

/** Text centred (or left/right) on a point. */
internal fun DrawScope.txt(m: MStage, s: String, x: Float, y: Float, size: Float, c: Color = MC_TEXT, weight: Int = 600, align: Int = 0, maxW: Float = Float.MAX_VALUE) {
    var sz = size
    var r = m.tm.measure(s, style(sz, c, weight))
    if (r.size.width > maxW) { sz = size * maxW / r.size.width; r = m.tm.measure(s, style(sz, c, weight)) }
    val w = r.size.width.toFloat(); val h = r.size.height.toFloat()
    val left = when (align) { 1 -> x; 2 -> x - w; else -> x - w / 2 }
    drawText(r, topLeft = Offset(left, y - h / 2))
}

/** The read pill: arrives at [inAt] (rises 10 px + fades in over 500 ms), centred at (0, [y]). [parts] = (text, bold-accent). */
internal fun DrawScope.pill(m: MStage, parts: List<Pair<String, Boolean>>, y: Float, inAt: Float, size: Float = 22f, accent: Color = MC_GLOW) {
    val k = eOut(seg(m.t, inAt, inAt + 500f))
    if (k <= 0f) return
    val maxW = m.W - 28f
    val padX = size * 1.1f; val padY = size * .45f
    fun build(sz: Float) = buildAnnotatedString {
        for ((s, b) in parts) withStyle(SpanStyle(color = (if (b) accent else MC_TEXT).fa(), fontWeight = FontWeight(if (b) 700 else 500))) { append(s) }
    }.let { a -> m.tm.measure(a, TextStyle(fontFamily = Cl.Fonts.fredoka, fontSize = sz.toSp())) }
    var sz = size
    var r = build(sz)
    if (r.size.width + 2 * padX > maxW) { sz = size * (maxW - 2 * padX) / r.size.width; r = build(sz) }
    val w = r.size.width + 2 * padX; val h = r.size.height + 2 * padY
    fade(k) {
        at(0f, y + 10f * (1 - k)) {
            rr(-w / 2, -h / 2, w, h, h / 2, MC_DEEP)
            rrs(-w / 2, -h / 2, w, h, h / 2, MC_BORDER, 1.2f)
            drawText(r, topLeft = Offset(-r.size.width / 2f, -r.size.height / 2f))
        }
    }
}

/** A big punchline (no pill): rises in at [inAt]. */
internal fun DrawScope.punch(m: MStage, s: String, x: Float, y: Float, inAt: Float, size: Float, c: Color = MC_TEXT, maxW: Float = Float.MAX_VALUE) {
    val k = eOut(seg(m.t, inAt, inAt + 500f))
    if (k <= 0f) return
    fade(k) { txt(m, s, x, y + 10f * (1 - k), size, c, 600, 0, maxW) }
}

/** The notice beat's default cue: a soft Lume ripple where the action is about to happen. */
internal fun DrawScope.notice(m: MStage, x: Float, y: Float, dur: Float = 750f) {
    val k = seg(m.t, 0f, dur)
    if (k <= 0f || k >= 1f) return
    val s = lerp(.3f, 1.7f, k)
    val a = if (k < .3f) k / .3f * .85f else .85f * (1 - (k - .3f) / .7f)
    fade(a) { ring(x, y, 32f * s, MC_LUME, 2f) }
}

/** Keys (desktop `Keys.tsx` rig, simplified to the same silhouette: four limbs, dome, W-brows). [face] happy|awake|closed|wide|blank. */
internal fun DrawScope.keys(m: MStage, cx: Float, cy: Float, size: Float, face: String = "awake", sway: Boolean = true, party: Boolean = false, waveArm: Float = 0f, rot: Float = 0f, color: Color = MC_LUME) {
    val s = size / 110f
    at(cx, cy, rot) {
        withTransform({ scale(s, s, Offset.Zero); translate(-55f, -46f) }) {
            val legX = listOf(29f, 46.3f, 63.6f, 80.9f)
            for ((i, x) in legX.withIndex()) {
                val ph = i * 1.3f
                val a = if (sway) sin(m.t / 1000f * 2f * PI.toFloat() / 3.1f + ph) * 5f else 0f
                val extra = if (i == 3 && waveArm > 0f) -70f * waveArm + sin(m.t / 140f) * 14f * waveArm else if (i == 0 && waveArm > 0f) 8f * waveArm else 0f
                withTransform({ rotate(a + extra, Offset(x, 54f)) }) { ln(x, 54f, x, 74f, color, 13f) }
            }
            mfillD("M21 48 A34 34 0 0 1 89 48 L89 53 L21 53 Z", color)
            if (face != "blank") {
                fun brow(x: Float, y: Float, amp: Float) = "M$x $y l3.75 ${-amp} l3.75 $amp l3.75 ${-amp} l3.75 $amp"
                val (l, r) = when (face) {
                    "happy" -> brow(33.5f, 37f, 6f) to brow(61.5f, 37f, 6f)
                    "closed" -> "M33.5 39 q7.5 4 15 0" to "M61.5 39 q7.5 4 15 0"
                    "wide" -> brow(33.5f, 39f, 8f) to brow(61.5f, 39f, 8f)
                    else -> brow(33.5f, 40f, 5f) to brow(61.5f, 40f, 5f)
                }
                mstrokeD(l, MC_ABYSS, 3.5f); mstrokeD(r, MC_ABYSS, 3.5f)
            }
            if (party) {
                withTransform({ rotate(-9f, Offset(55f, 16f)) }) {
                    mfillD("M43 17 L58 -15 L71 17 Z", MC_GLOW)
                    mfillD("M47.5 8 L65.4 8 L67 12 L46 12 Z", MC_FLASH)
                    mfillD("M53 -4.5 L62.5 -4.5 L64.5 0 L51 0 Z", MC_FLASH)
                    circ(58f, -16f, 4.6f, Color.White)
                }
            }
        }
    }
}

internal fun Float.mod(d: Float): Float = ((this % d) + d) % d
internal fun frac(x: Float) = x - kotlin.math.floor(x)
internal fun clamp01(x: Float) = max(0f, min(1f, x))
internal fun sinD(deg: Float) = sin(deg * PI.toFloat() / 180f)
internal fun cosD(deg: Float) = cos(deg * PI.toFloat() / 180f)
internal fun mixC(a: Color, b: Color, f: Float) = Color(lerp(a.red, b.red, f), lerp(a.green, b.green, f), lerp(a.blue, b.blue, f), lerp(a.alpha, b.alpha, f))
internal fun spans(vararg p: Pair<String, Boolean>) = p.toList()
@Suppress("unused") private val keepImport: AnnotatedString? = null
