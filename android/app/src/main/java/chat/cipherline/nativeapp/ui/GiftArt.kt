package chat.cipherline.nativeapp.ui

import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.Easing
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * The Gift Pro box, drawn natively: the same art and the same unwrap as desktop's `GiftBox.tsx` + `styles/gifts.css`
 * (a Lume present with a Glow ribbon and the Pro crown inside), as a pure function of time so there is no animator to
 * leave running. [GiftArtMode.Wrapped] = unopened / waiting, [GiftArtMode.Open] = accepted, [GiftArtMode.Unwrap] = the
 * ~1.3 s sequence at `ms`, [GiftArtMode.Muted] = refunded / unavailable (grey, dim).
 *
 * Desktop beats (ms from the Accept): squash 0-380; bow loops fall 120/140-720; knot 160-680; lid pops off 150-910;
 * vertical ribbon drops 200-620; inside fades in 280-540; halo blooms 440-1300; crown rises 460-1280; sparks 800-1300.
 */
internal sealed interface GiftArtMode {
    data object Wrapped : GiftArtMode
    data object Open : GiftArtMode
    data object Muted : GiftArtMode
    /** [ms] since the unwrap began (0..[UNWRAP_MS]). */
    data class Unwrap(val ms: Float) : GiftArtMode
    /** The small one-shot wiggle an unopened card plays once when it appears (0..[WIGGLE_MS]). */
    data class Wiggle(val ms: Float) : GiftArtMode
}

internal const val UNWRAP_MS = 1300
internal const val WIGGLE_MS = 700

private val easeOut: Easing = CubicBezierEasing(0f, 0f, 0.58f, 1f)
private val easeIn: Easing = CubicBezierEasing(0.42f, 0f, 1f, 1f)
private val easeInOut: Easing = CubicBezierEasing(0.42f, 0f, 0.58f, 1f)
private val fallE: Easing = CubicBezierEasing(0.45f, 0f, 0.8f, 0.5f)
private val lidE: Easing = CubicBezierEasing(0.3f, 0.7f, 0.4f, 1f)
private val crownE: Easing = CubicBezierEasing(0.3f, 1.4f, 0.5f, 1f)

/** CSS keyframes for ONE property: stops are (fraction, value); the easing applies between each pair of stops. */
private fun kf(p: Float, stops: List<Pair<Float, Float>>, ease: Easing): Float {
    if (p <= stops.first().first) return stops.first().second
    for (i in 1 until stops.size) {
        val (a, av) = stops[i - 1]; val (b, bv) = stops[i]
        if (p <= b) { val l = if (b == a) 1f else (p - a) / (b - a); return av + (bv - av) * ease.transform(l) }
    }
    return stops.last().second
}
private fun prog(t: Float, delay: Float, dur: Float) = ((t - delay) / dur).coerceIn(0f, 1f)

private class Xf(val tx: Float = 0f, val ty: Float = 0f, val rot: Float = 0f, val sx: Float = 1f, val sy: Float = 1f, val a: Float = 1f)

internal data class GiftPoseSnapshot(val lidA: Float, val crownA: Float, val crownDy: Float, val haloA: Float, val insideA: Float, val ribbonA: Float)

private class Pose(
    val rig: Xf, val loopL: Xf, val loopR: Xf, val knot: Xf, val lid: Xf, val ribV: Xf, val inside: Float, val halo: Xf, val crown: Xf,
    val sparkP: Float,
)

private val wrappedPose = Pose(Xf(), Xf(), Xf(), Xf(), Xf(), Xf(), 0f, Xf(a = 0f), Xf(0f, 30f, 0f, .55f, .55f, 0f), -1f)
private val openPose = Pose(Xf(), Xf(a = 0f), Xf(a = 0f), Xf(a = 0f), Xf(a = 0f), Xf(a = 0f), 1f, Xf(a = .8f), Xf(0f, -6f, 0f, 1f, 1f, 1f), -1f)

private fun unwrapPose(t: Float): Pose {
    val sq = prog(t, 0f, 380f)
    val rigSx = kf(sq, listOf(0f to 1f, .4f to 1.07f, .75f to .98f, 1f to 1f), easeOut)
    val rigSy = kf(sq, listOf(0f to 1f, .4f to .9f, .75f to 1.04f, 1f to 1f), easeOut)
    fun loop(delay: Float, sgn: Float): Xf {
        val p = prog(t, delay, 600f)
        return Xf(
            tx = kf(p, listOf(0f to 0f, .25f to 9f * sgn, 1f to 48f * sgn), fallE),
            ty = kf(p, listOf(0f to 0f, .25f to -10f, 1f to 42f), fallE),
            rot = kf(p, listOf(0f to 0f, .25f to 16f * sgn, 1f to 100f * sgn), fallE),
            a = kf(p, listOf(0f to 1f, .55f to 1f, 1f to 0f), fallE),
        )
    }
    val kp = prog(t, 160f, 520f)
    val knot = Xf(tx = kf(kp, listOf(0f to 0f, 1f to 4f), fallE), ty = kf(kp, listOf(0f to 0f, 1f to 30f), fallE), rot = kf(kp, listOf(0f to 0f, 1f to 40f), fallE), a = kf(kp, listOf(0f to 1f, .4f to 1f, 1f to 0f), fallE))
    val lp = prog(t, 150f, 760f)
    val lid = Xf(
        tx = kf(lp, listOf(0f to 0f, .28f to 0f, 1f to 56f), lidE), ty = kf(lp, listOf(0f to 0f, .28f to -26f, 1f to -66f), lidE),
        rot = kf(lp, listOf(0f to 0f, .28f to -8f, 1f to 34f), lidE), a = kf(lp, listOf(0f to 1f, .6f to 1f, 1f to 0f), lidE),
    )
    val rp = prog(t, 200f, 420f)
    val ribV = Xf(sy = kf(rp, listOf(0f to 1f, 1f to 0f), easeIn), a = kf(rp, listOf(0f to 1f, 1f to 0f), easeIn))
    val inside = kf(prog(t, 280f, 260f), listOf(0f to 0f, 1f to 1f), easeOut)
    val hp = prog(t, 440f, 860f)
    val halo = Xf(sx = kf(hp, listOf(0f to .2f, .55f to 1.15f, 1f to 1f), easeOut), sy = kf(hp, listOf(0f to .2f, .55f to 1.15f, 1f to 1f), easeOut), a = kf(hp, listOf(0f to 0f, .55f to 1f, 1f to .8f), easeOut))
    val cp = prog(t, 460f, 820f)
    val s = kf(cp, listOf(0f to .55f, 1f to 1f), crownE)
    val crown = Xf(ty = kf(cp, listOf(0f to 30f, 1f to -6f), crownE), sx = s, sy = s, a = kf(cp, listOf(0f to 0f, .22f to 1f, 1f to 1f), crownE))
    return Pose(Xf(sx = rigSx, sy = rigSy), loop(120f, -1f), loop(140f, 1f), knot, lid, ribV, inside, halo, crown, prog(t, 800f, 500f))
}

private val SPARKS = listOf(0f to -34f, 24f to -24f, 34f to 0f, 24f to 22f, -24f to 22f, -34f to 0f, -24f to -24f, 12f to -36f)

private val bodyG = listOf(Color(0xFF3BEAD6), Color(0xFF0E8F7C))
private val lidG = listOf(Color(0xFF6AF5E5), Color(0xFF19C3AB))
private val ribG = listOf(Color(0xFFE8A93A), Color(0xFFFFD978), Color(0xFFF0B444))
private val crownG = listOf(Color(0xFFFFEBB0), Color(0xFFFFC94D), Color(0xFFE09A2B))
private val gold = Color(0xFFC98A1E)

@Composable
internal fun GiftArt(mode: GiftArtMode, size: Dp = 112.dp, modifier: Modifier = Modifier) = GiftArt({ mode }, size, modifier)

/** [modeOf] is read in the DRAW phase: a clock state read inside it redraws the canvas each frame without recomposing the card. */
@Composable
internal fun GiftArt(modeOf: () -> GiftArtMode, size: Dp = 112.dp, modifier: Modifier = Modifier) {
    Canvas(modifier.size(size)) {
        val mode = modeOf()
        val k = this.size.width / 120f
        val muted = mode is GiftArtMode.Muted
        val pose = when (mode) {
            is GiftArtMode.Unwrap -> unwrapPose(mode.ms.coerceIn(0f, UNWRAP_MS.toFloat()))
            GiftArtMode.Open, GiftArtMode.Muted -> if (mode is GiftArtMode.Open) openPose else wrappedPose
            else -> wrappedPose
        }
        // Wiggle: desktop's idle rotation keyframes (-5, 4, -2.5, 1 deg) compressed to one pass.
        val wiggle = (mode as? GiftArtMode.Wiggle)?.let { w ->
            val p = (w.ms / WIGGLE_MS).coerceIn(0f, 1f)
            kf(p, listOf(0f to 0f, .2f to -5f, .45f to 4f, .7f to -2.5f, .9f to 1f, 1f to 0f), easeInOut)
        } ?: 0f
        val g = muted
        val dim = if (muted) .42f else 1f
        fun c(col: Color): Color = if (g) { val l = (col.red * .3f + col.green * .59f + col.blue * .11f); Color(l, l, l, col.alpha) } else col
        fun vg(cols: List<Color>, y0: Float, y1: Float) = Brush.verticalGradient(cols.map { c(it) }, startY = y0, endY = y1)
        fun hg(cols: List<Color>, x0: Float, x1: Float) = Brush.horizontalGradient(cols.map { c(it) }, startX = x0, endX = x1)
        scale(k, k, pivot = Offset.Zero) {
            fun part(origin: Offset, x: Xf, body: DrawScope.(Float) -> Unit) {
                if (x.a <= 0.002f || x.sx == 0f || x.sy == 0f) return
                withTransform({ translate(x.tx, x.ty); rotate(x.rot, origin); scale(x.sx, x.sy, origin) }) { body(x.a * dim) }
            }
            withTransform({ rotate(wiggle, Offset(60f, 110f)); scale(pose.rig.sx, pose.rig.sy, Offset(60f, 110f)) }) {
                // shadow
                drawOval(Color.Black.copy(alpha = .38f * dim), Offset(24f, 106.5f), Size(72f, 9f))
                // halo
                part(Offset(60f, 44f), pose.halo) { a ->
                    drawCircle(Brush.radialGradient(listOf(c(Color(0xB325E0C8)), c(Color(0x3825E0C8)), Color(0x0025E0C8)), center = Offset(60f, 44f), radius = 46f), 46f, Offset(60f, 44f), alpha = a)
                }
                // crown
                part(Offset(60f, 58f), pose.crown) { a ->
                    val p = Path().apply { moveTo(38f, 57f); lineTo(34.5f, 32.5f); lineTo(48.5f, 44f); lineTo(60f, 26.5f); lineTo(71.5f, 44f); lineTo(85.5f, 32.5f); lineTo(82f, 57f); close() }
                    drawPath(p, vg(crownG, 26f, 57f), alpha = a)
                    drawPath(p, c(gold), style = Stroke(1.2f), alpha = a)
                    drawPath(Path().apply { moveTo(41.5f, 50f); lineTo(39.6f, 37.5f); lineTo(46.5f, 43.2f); close() }, Color.White.copy(alpha = .45f), alpha = a)
                    drawRoundRect(c(Color(0xFFE8A93A)), Offset(36.5f, 51.5f), Size(47f, 7.5f), CornerRadius(2.6f), alpha = a)
                    drawRoundRect(c(gold), Offset(36.5f, 51.5f), Size(47f, 7.5f), CornerRadius(2.6f), style = Stroke(1f), alpha = a)
                    drawCircle(c(Color(0xFF25E0C8)), 2.7f, Offset(60f, 55.25f), alpha = a)
                    drawCircle(c(Color(0xFFFFF6DA)), 1.7f, Offset(47f, 55.25f), alpha = a); drawCircle(c(Color(0xFFFFF6DA)), 1.7f, Offset(73f, 55.25f), alpha = a)
                    for ((cx, cy, r) in listOf(Triple(34.5f, 32.5f, 2.7f), Triple(60f, 26.5f, 3.1f), Triple(85.5f, 32.5f, 2.7f))) drawCircle(c(Color(0xFFFFEBB0)), r, Offset(cx, cy), alpha = a)
                }
                // body
                drawRoundRect(vg(bodyG, 62f, 108f), Offset(24f, 62f), Size(72f, 46f), CornerRadius(7f), alpha = dim)
                drawRoundRect(Color.White.copy(alpha = .22f * dim), Offset(28f, 66f), Size(3f, 34f), CornerRadius(1.5f))
                if (pose.inside > 0f) drawRoundRect(c(Color(0xFF073F37)), Offset(24f, 62f), Size(72f, 9f), CornerRadius(4f), alpha = pose.inside * dim)
                // vertical ribbon
                part(Offset(60f, 108f), pose.ribV) { a -> drawRect(hg(ribG, 54f, 66f), Offset(54f, 62f), Size(12f, 46f), alpha = a) }
                // lid
                part(Offset(60f, 56f), pose.lid) { a ->
                    drawRoundRect(vg(lidG, 48f, 64f), Offset(18f, 48f), Size(84f, 16f), CornerRadius(5f), alpha = a)
                    drawRoundRect(Color.Black.copy(alpha = .14f), Offset(18f, 60f), Size(84f, 4f), CornerRadius(2f), alpha = a)
                    drawRoundRect(Color.White.copy(alpha = .45f), Offset(23f, 50.5f), Size(28f, 2.4f), CornerRadius(1.2f), alpha = a)
                    drawRect(hg(ribG, 54f, 66f), Offset(54f, 48f), Size(12f, 16f), alpha = a)
                }
                // bow
                for ((xf, sg) in listOf(pose.loopL to -1f, pose.loopR to 1f)) part(Offset(60f, 46f), xf) { a ->
                    val p = Path().apply { moveTo(60f, 46f); cubicTo(60f + 8f * sg, 29f, 60f + 26.5f * sg, 27.5f, 60f + 24.5f * sg, 40f); cubicTo(60f + 23.2f * sg, 47.5f, 60f + 10f * sg, 48.5f, 60f, 46f); close() }
                    drawPath(p, hg(ribG, 34f, 86f), alpha = a)
                    drawPath(p, c(gold), style = Stroke(1f), alpha = a)
                }
                part(Offset(60f, 46f), pose.knot) { a ->
                    drawRoundRect(hg(ribG, 54f, 66f), Offset(54f, 40.5f), Size(12f, 10f), CornerRadius(3.8f), alpha = a)
                    drawRoundRect(c(gold), Offset(54f, 40.5f), Size(12f, 10f), CornerRadius(3.8f), style = Stroke(1f), alpha = a)
                }
                // sparks
                if (pose.sparkP in 0f..1f && pose.sparkP > 0f) {
                    val e = easeOut.transform(pose.sparkP)
                    val alpha = if (pose.sparkP < .12f) pose.sparkP / .12f else 1f - (pose.sparkP - .12f) / .88f
                    SPARKS.forEachIndexed { i, (sx, sy) ->
                        drawCircle(if (i % 3 == 0) Color(0xFFFFEBB0) else Color(0xFF25E0C8), (if (i % 2 == 1) 1.6f else 2.2f) * (1f - .7f * e), Offset(60f + sx * e, 42f + sy * e), alpha = alpha.coerceIn(0f, 1f))
                    }
                }
            }
        }
    }
}
