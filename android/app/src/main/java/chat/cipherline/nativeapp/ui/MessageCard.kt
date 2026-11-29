package chat.cipherline.nativeapp.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.LinearGradientShader
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.PathOperation
import androidx.compose.ui.graphics.RadialGradientShader
import androidx.compose.ui.graphics.Shader
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.asAndroidPath
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.constrainWidth
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.DeviceClass
import chat.cipherline.nativeapp.design.LocalReduceMotion
import uniffi.cl_ffi.CardFfi
import uniffi.cl_ffi.CardStopFfi
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * Desktop `MessageCard` (packages/shared card-style.ts → messageCard/MessageCard.tsx): the box a styled message's BODY
 * sits in. It draws ONLY from the core's resolved card ([CardFfi]: validated, clamped and readability-checked, concrete
 * colours) — never a sender string. The SAME composable draws the posted row's card and the composer's live preview
 * ([ComposerCardSurface]), so the two cannot drift.
 *
 * Containment (desktop message-card.css): the card is fit-content up to the column width, clips its content to its
 * padding box, and its shadows paint inside an app frame that reserves their reach and clips there, so nothing reaches
 * another row. The name, avatar and time stay outside, drawn by the row.
 *
 * Motion: desktop's three app-defined animations (drift / pulse / shimmer) play a few cycles and then rest (the app's
 * Ambient rule: decoration is bounded, never a forever animation in a scrolling list); none with Reduce Motion, on a
 * low-end phone (core/DeviceClass), in the "Without animation" mode or the server's "No animation" (the core resolves
 * those to no animation).
 */

/** What the body text inside a card reads (desktop: the card element's colour / alignment, and `data-card-fg` rules). */
@Stable
class CardInk(
    /** The card's text colour, or null = the app's own (then nothing else changes). */
    val color: Color?,
    val align: TextAlign,
    val headingAlign: TextAlign?,
    val letterSpacing: TextUnit,
    val glow: Shadow?,
)

/** Set by [MessageCard] for the text inside it; null everywhere else (plain rows look exactly as before). */
val LocalCardInk = compositionLocalOf<CardInk?> { null }

fun argbColor(v: UInt): Color = Color(v.toInt())

private fun align(s: String?): TextAlign? = when (s) { "center" -> TextAlign.Center; "right" -> TextAlign.End; "left" -> TextAlign.Start; else -> null }

fun cardInk(card: CardFfi, density: Float): CardInk = CardInk(
    color = card.textColor?.let(::argbColor),
    align = align(card.align) ?: TextAlign.Start,
    headingAlign = align(card.headingAlign),
    letterSpacing = if (card.letterSpacing != 0f) card.letterSpacing.sp else TextUnit.Unspecified,
    // CSS text-shadow `0 0 Bpx`: a blur radius in px (dp here).
    glow = card.glowColor?.let { Shadow(argbColor(it), Offset.Zero, card.glowBlur * density) },
)

/** How many times a card animation plays before it rests. */
private const val ANIM_CYCLES = 2

/** Desktop's gutter borrow for the shadow frame (12 px into the avatar gap, 8 px into the right padding). */
private val GUTTER_LEFT = 12.dp
private val GUTTER_RIGHT = 8.dp

/**
 * [card] null = [content] unchanged. [maxShadowSide] caps how far a shadow may paint sideways (the composer passes its
 * pill padding); null = desktop's row gutters.
 */
@Composable
fun MessageCard(card: CardFfi?, modifier: Modifier = Modifier, composer: Boolean = false, content: @Composable BoxScope.() -> Unit) {
    if (card == null) { Box(modifier, content = content); return }
    val reduce = LocalReduceMotion.current
    val anim = card.animation.takeIf { !reduce && chat.cipherline.nativeapp.core.PerfTierMonitor.tier.decorativeLoops }
    // One bounded run per card on screen: 0 -> ANIM_CYCLES (drift alternates, the others repeat), then rest at the start.
    val t = remember(card) { Animatable(0f) }
    LaunchedEffect(card, anim) {
        if (anim != null) {
            t.snapTo(0f)
            t.animateTo(ANIM_CYCLES.toFloat(), tween((card.animSeconds * 1000 * ANIM_CYCLES).toInt(), easing = LinearEasing))
            t.snapTo(0f)
        }
    }
    val reach = card.reach
    val density = androidx.compose.ui.platform.LocalDensity.current.density
    val ink = remember(card, density) { cardInk(card, density) }
    val (pl, pt, pr, pb) = if (reach.size == 4) {
        val side = if (composer) 5.dp else null
        listOf(
            minOf(reach[3].dp, side ?: GUTTER_LEFT), if (composer) minOf(reach[0].dp, 5.dp) else reach[0].dp,
            minOf(reach[1].dp, side ?: GUTTER_RIGHT), if (composer) minOf(reach[2].dp, 5.dp) else reach[2].dp,
        )
    } else listOf(0.dp, 0.dp, 0.dp, 0.dp)
    val bw = card.borderWidths.let { if (it.size == 4) it else listOf(0f, 0f, 0f, 0f) }
    // The frame: reserves the shadows' reach and clips there (desktop .cl-msg-card-frame). Sideways it borrows the gutters.
    // Like desktop's negative margins, the frame's sideways room is borrowed from the gutters: the card itself stays exactly
    // where a plain message's text would be.
    Box(modifier.then(if (reach.size == 4) Modifier.borrowSides(pl, pr).clipToBounds().padding(start = pl, top = pt, end = pr, bottom = pb) else Modifier)) {
        Box(
            Modifier
                .drawWithContent {
                    val phase = if (anim != null) t.value else 0f
                    drawCardBack(card, phase, anim, !chat.cipherline.nativeapp.core.PerfTierMonitor.tier.decorativeLoops)
                    clipPath(innerPath(card, size, density)) { this@drawWithContent.drawContent() }
                    drawCardFront(card, phase, anim)
                }
                .padding(
                    start = (bw[3] + card.padH + card.stripeWidth).dp, top = (bw[0] + card.padV).dp,
                    end = (bw[1] + card.padH).dp, bottom = (bw[2] + card.padV).dp,
                ),
        ) {
            CompositionLocalProvider(LocalCardInk provides ink) { content() }
        }
    }
}

// ── geometry ─────────────────────────────────────────────────────────────────────────────────────

private fun radii(card: CardFfi, d: Float): List<Float> = card.radius.let { if (it.size == 4) it.map { r -> r * d } else List(4) { 10f * d } }

/** The border box inset per side (top, right, bottom, left, px); corner radii shrink by the larger adjacent inset. */
private fun insetRound(size: Size, r: List<Float>, ins: List<Float>): RoundRect {
    val (t, rr, b, l) = ins
    val rect = Rect(l, t, size.width - rr, size.height - b)
    fun c(rad: Float, a: Float, bb: Float) = CornerRadius(max(0f, rad - a), max(0f, rad - bb))
    return RoundRect(rect, topLeft = c(r[0], l, t), topRight = c(r[1], rr, t), bottomRight = c(r[2], rr, b), bottomLeft = c(r[3], l, b))
}

private fun pathOf(rr: RoundRect) = Path().apply { addRoundRect(rr) }

private fun borderPx(card: CardFfi, d: Float): List<Float> = card.borderWidths.let { if (it.size == 4) it.map { w -> w * d } else listOf(0f, 0f, 0f, 0f) }

/** The padding box (inside the border): content, the stripe and the shimmer are clipped here (desktop overflow: hidden). */
private fun innerPath(card: CardFfi, size: Size, d: Float): Path = pathOf(insetRound(size, radii(card, d), borderPx(card, d)))

private fun ring(size: Size, r: List<Float>, outer: List<Float>, inner: List<Float>): Path =
    Path().apply { op(pathOf(insetRound(size, r, outer)), pathOf(insetRound(size, r, inner)), PathOperation.Difference) }

/** The CSS gradient line for [angleDeg] across [box]: (start, end). */
private fun cssLine(box: Rect, angleDeg: Float): Pair<Offset, Offset> {
    val a = angleDeg / 180f * PI.toFloat()
    val dx = sin(a); val dy = -cos(a)
    val len = abs(box.width * sin(a)) + abs(box.height * cos(a))
    val c = box.center
    return Offset(c.x - dx * len / 2, c.y - dy * len / 2) to Offset(c.x + dx * len / 2, c.y + dy * len / 2)
}

private fun stopArrays(stops: List<CardStopFfi>, period: Float): Pair<List<Color>, List<Float>> =
    stops.map { argbColor(it.color) } to stops.map { (it.at / period).coerceIn(0f, 1f) }

/** A CSS linear / radial (repeating) gradient over [box] (desktop backgroundImage). */
private fun gradientBrush(kind: String, repeating: Boolean, angle: Float, circle: Boolean, stops: List<CardStopFfi>, box: Rect): Brush {
    val last = (stops.lastOrNull()?.at ?: 100f).coerceAtLeast(1f)
    val period = if (repeating) last else 100f
    val (colors, pos) = stopArrays(stops, period)
    val mode = if (repeating) TileMode.Repeated else TileMode.Clamp
    return if (kind == "linear") {
        val (s, e) = cssLine(box, angle)
        val k = period / 100f
        val end = Offset(s.x + (e.x - s.x) * k, s.y + (e.y - s.y) * k)
        object : ShaderBrush() { override fun createShader(size: Size): Shader = LinearGradientShader(s, end, colors, pos, mode) }
    } else {
        // CSS default size: farthest-corner. An ellipse keeps the box's aspect (radius w/2·√2 by h/2·√2).
        val c = box.center
        val rx = if (circle) sqrt(box.width * box.width + box.height * box.height) / 2 else box.width / 2 * sqrt(2f)
        val ry = if (circle) rx else box.height / 2 * sqrt(2f)
        val radius = max(1f, rx) * (period / 100f)
        object : ShaderBrush() {
            override fun createShader(size: Size): Shader = RadialGradientShader(c, radius, colors, pos, mode).also { sh ->
                if (!circle && rx > 0f) sh.setLocalMatrix(android.graphics.Matrix().apply { setScale(1f, ry / rx, c.x, c.y) })
            }
        }
    }
}

// ── drawing ──────────────────────────────────────────────────────────────────────────────────────

/** Shadows, background, border (behind the content). [phase] runs 0..ANIM_CYCLES while an animation plays. */
private fun DrawScope.drawCardBack(card: CardFfi, phase: Float, anim: String?, lowEnd: Boolean) {
    val d = density
    val r = radii(card, d)
    val outerRR = insetRound(size, r, listOf(0f, 0f, 0f, 0f))
    val outer = pathOf(outerRR)
    // Outer shadows only (never inset), painted outside the card: the card's own area is clipped out (CSS box-shadow).
    if (card.shadows.isNotEmpty()) {
        // pulse: full -> dim -> full each cycle.
        val pulse = if (anim == "pulse") (1f - cos(phase * 2f * PI.toFloat())) / 2f else 0f
        drawIntoCanvas { cv ->
            val nc = cv.nativeCanvas
            nc.save()
            nc.clipOutPath(outer.asAndroidPath())
            for (sh in card.shadows.asReversed()) {
                val col = androidx.compose.ui.graphics.lerp(argbColor(sh.color), argbColor(sh.dimColor), pulse)
                val blur = (sh.blur + (sh.dimBlur - sh.blur) * pulse) * d
                val sp = sh.spread * d
                val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply {
                    color = if (lowEnd && blur > 0f) col.copy(alpha = col.alpha * 0.5f).toArgb() else col.toArgb()
                    // CSS blur radius B is a Gaussian of sigma B/2; BlurMaskFilter's radius ≈ sigma / 0.57735.
                    if (blur > 0f && !lowEnd) maskFilter = android.graphics.BlurMaskFilter(blur / 2f / 0.57735f, android.graphics.BlurMaskFilter.Blur.NORMAL)
                }
                val rect = android.graphics.RectF(sh.x * d - sp, sh.y * d - sp, size.width + sh.x * d + sp, size.height + sh.y * d + sp)
                val rad = r.map { if (it > 0f) it + sp else 0f }
                val p = android.graphics.Path().apply {
                    addRoundRect(rect, floatArrayOf(rad[0], rad[0], rad[1], rad[1], rad[2], rad[2], rad[3], rad[3]), android.graphics.Path.Direction.CW)
                }
                nc.drawPath(p, paint)
            }
            nc.restore()
        }
    }
    val bw = borderPx(card, d)
    val gradientBorder = card.borderKind == "gradient"
    // Background: the border box (CSS background-clip default), or the padding box over the row colour for a gradient ring.
    val bgPath = if (gradientBorder) innerPath(card, size, d) else outer
    if (gradientBorder) drawPath(bgPath, argbColor(card.rowBase))
    when (card.bgKind) {
        "solid" -> drawPath(bgPath, argbColor(card.bgColor))
        "linear", "radial" -> {
            // drift: background-size 220 %, position 0 % -> 100 % horizontally (alternating), 50 % vertically.
            val box = if (anim == "drift") {
                val p = phase % 2f; val x = if (p <= 1f) p else 2f - p
                Rect(-1.2f * size.width * x, -0.6f * size.height, -1.2f * size.width * x + 2.2f * size.width, 1.6f * size.height)
            } else Rect(Offset.Zero, size)
            drawPath(bgPath, gradientBrush(card.bgKind, card.bgRepeating, card.bgAngle, card.bgCircle, card.bgStops, box))
        }
    }
    // Border.
    if (gradientBorder) {
        drawPath(ring(size, r, listOf(0f, 0f, 0f, 0f), bw), gradientBrush("linear", false, card.borderAngle, false, card.borderStops, Rect(Offset.Zero, size)))
    } else if (card.borderKind == "sides") drawSides(card, r, bw)
}

/** A coloured border, side by side (CSS splits corners on the diagonal from the outer to the inner corner). */
private fun DrawScope.drawSides(card: CardFfi, r: List<Float>, bw: List<Float>) {
    val w = size.width; val h = size.height
    val cols = card.borderColors.map(::argbColor).let { if (it.size == 4) it else List(4) { Color.Transparent } }
    val (t, rt, b, l) = bw
    val regions = listOf(
        listOf(Offset(0f, 0f), Offset(w, 0f), Offset(w - rt, t), Offset(l, t)),
        listOf(Offset(w, 0f), Offset(w, h), Offset(w - rt, h - b), Offset(w - rt, t)),
        listOf(Offset(w, h), Offset(0f, h), Offset(l, h - b), Offset(w - rt, h - b)),
        listOf(Offset(0f, h), Offset(0f, 0f), Offset(l, t), Offset(l, h - b)),
    ).map { pts -> Path().apply { moveTo(pts[0].x, pts[0].y); for (p in pts.drop(1)) lineTo(p.x, p.y); close() } }
    val zero = listOf(0f, 0f, 0f, 0f)
    for (i in 0..3) {
        if (bw[i] <= 0f || cols[i].alpha == 0f) continue
        clipPath(regions[i]) {
            when (card.borderStyle) {
                "dashed", "dotted" -> {
                    val sw = bw[i]
                    val mid = pathOf(insetRound(size, r, List(4) { sw / 2 }))
                    val effect = if (card.borderStyle == "dashed") PathEffect.dashPathEffect(floatArrayOf(sw * 3, sw * 3)) else PathEffect.dashPathEffect(floatArrayOf(0.01f, sw * 2))
                    drawPath(mid, cols[i], style = Stroke(sw, cap = if (card.borderStyle == "dotted") StrokeCap.Round else StrokeCap.Butt, pathEffect = effect))
                }
                // CSS double: two lines of a third each, a third apart.
                "double" -> if (bw.all { it < 3f * density }) drawPath(ring(size, r, zero, bw), cols[i]) else {
                    drawPath(ring(size, r, zero, bw.map { it / 3f }), cols[i])
                    drawPath(ring(size, r, bw.map { it * 2f / 3f }, bw), cols[i])
                }
                else -> drawPath(ring(size, r, zero, bw), cols[i])
            }
        }
    }
}

/** Over the content: the stripe, the shimmer sweep, and the app's own hairline edge. */
private fun DrawScope.drawCardFront(card: CardFfi, phase: Float, anim: String?) {
    val d = density
    val bw = borderPx(card, d)
    val inner = innerPath(card, size, d)
    if (card.stripeWidth > 0f) clipPath(inner) {
        drawRect(argbColor(card.stripeColor), Offset(bw[3], bw[0]), Size(card.stripeWidth * d, size.height - bw[0] - bw[2]))
    }
    if (anim == "shimmer") {
        // translateX -100 % -> 100 % over the first 45 % of each cycle, then rest (desktop keyframes).
        val p = phase % 1f
        if (phase < ANIM_CYCLES && p < 0.45f) clipPath(inner) {
            val x = (-1f + 2f * (p / 0.45f)) * size.width
            val box = Rect(x, 0f, x + size.width, size.height)
            val (s, e) = cssLine(box, 105f)
            drawRect(Brush.linearGradient(0.38f to Color.Transparent, 0.5f to Color.White.copy(alpha = 0.07f), 0.62f to Color.Transparent, start = s, end = e), box.topLeft, box.size)
        }
    }
    if (card.edge) {
        val hw = 0.5f * d
        drawPath(pathOf(insetRound(size, radii(card, d), List(4) { hw })), Color(244, 247, 255).copy(alpha = 0.10f), style = Stroke(1f * d))
    }
}


/** Lay the content out [left] / [right] wider than the space given, overhanging both sides by that much (CSS negative margins). */
fun Modifier.borrowSides(left: Dp, right: Dp): Modifier = layout { m, c ->
    val l = left.roundToPx(); val r = right.roundToPx()
    val wide = if (c.hasBoundedWidth) c.copy(maxWidth = c.maxWidth + l + r) else c
    val p = m.measure(wide)
    val w = c.constrainWidth((p.width - l - r).coerceAtLeast(0))
    layout(w, p.height) { p.place(-l, 0) }
}

/** Overhang the end edge by [by] (the composer's card reaches the message column's right edge). */
fun Modifier.expandEnd(by: Dp): Modifier = borrowSides(0.dp, by)
