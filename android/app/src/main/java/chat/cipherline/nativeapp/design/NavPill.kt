package chat.cipherline.nativeapp.design

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Paint
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.chrisbanes.haze.HazeState
import dev.chrisbanes.haze.HazeStyle
import dev.chrisbanes.haze.HazeTint
import dev.chrisbanes.haze.hazeEffect
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

// The nav pill — the mobile app's `src/shell/pill/NavPill.tsx`, built to the owner's spec
// (the nav-bubble design spec): a floating glass capsule of four buttons with a lume MEMBRANE
// behind them. The membrane is two edges each chasing the same target on its own spring (the
// nearer edge stiff, the farther loose); the gap between them is the bubble, so the stretch is
// emergent. Width and left animate — never a scale — and every corner pair sums to 100 %, so
// the caps stay round. It tracks the pager live: follows the thumb at 62 % up to halfway, then
// pops to the next slot.

data class NavGlyphCut(val d: String, val strokeWidth: Float)
data class NavGlyphLayer(val d: String, val fill: Boolean, val strokeWidth: Float, val cutouts: List<NavGlyphCut>, val occluder: NavGlyphCut?)
data class NavPage(val id: String, val label: String, val layers: List<NavGlyphLayer>)

// ── geometry (math/blob.ts) ──
private const val BUTTON_W = 54f
private const val BUTTON_H = 46f
private const val GAP = 4f
private const val PAD = 6f
// Owner (2026-11-18): the blob's gap to the pill's rounded END must equal its gap to the top / bottom edge (PAD + BORDER = 7.5 dp), so the
// blob is concentric with the end cap. Buttons are 54 wide and the blob 46, so the row's end padding is PAD less the 4 dp the button
// already leaves each side of the blob: icon pitch (58) and 54 dp touch targets unchanged, the pill 8 dp narrower.
private const val PAD_X = PAD - (BUTTON_W - 46f) / 2f
private const val BORDER = 1.5f
private const val SLOT = BUTTON_W + GAP
private const val SZ = 46f
private const val BLOB_LEFT = PAD_X + (BUTTON_W - 46f) / 2f
private const val BLOB_TOP = 6f
val PILL_WIDTH_DP = 4 * BUTTON_W + 3 * GAP + 2 * PAD_X + 2 * BORDER
val PILL_HEIGHT_DP = BUTTON_H + 2 * PAD + 2 * BORDER

// ── the spring (math/membrane.ts — constants verbatim from the spec) ──
private const val STIFF_LEAD = 360f
private const val STIFF_TRAIL = 92f
private const val DAMP_LEAD = 30f
private const val DAMP_TRAIL = 16f

/** The membrane's state; read in the draw phase only, so a frame never recomposes. */
class Membrane(at: Float) {
    var a by mutableFloatStateOf(at)
    var b by mutableFloatStateOf(at)
    var va = 0f
    var vb = 0f
    var wob by mutableFloatStateOf(0f)
    var landing by mutableIntStateOf(0)

    fun step(target: Float, dt: Float) {
        val leadA = abs(target - a) <= abs(target - b)
        val (sa, da) = if (leadA) STIFF_LEAD to DAMP_LEAD else STIFF_TRAIL to DAMP_TRAIL
        val (sb, db) = if (!leadA) STIFF_LEAD to DAMP_LEAD else STIFF_TRAIL to DAMP_TRAIL
        va += (-sa * (a - target) - da * va) * dt
        val na = a + va * dt
        vb += (-sb * (b - target) - db * vb) * dt
        val nb = b + vb * dt
        wob = wob * 0.9f + (va - vb) * dt * 0.5f
        a = na; b = nb
    }

    fun settled(target: Float) =
        abs(a - target) < 0.4f && abs(b - target) < 0.4f && abs(va) < 10f && abs(vb) < 10f && abs(wob) < 0.15f

    fun snap(target: Float) { a = target; b = target; va = 0f; vb = 0f; wob = 0f }
}

/** Follow, then pop (spec §4): under halfway the aim travels with the thumb at 62 %. */
private fun landingOf(frac: Float?, page: Int, count: Int) = ((frac ?: page.toFloat()).roundToInt()).coerceIn(0, count - 1)
private fun aimOf(frac: Float?, page: Int, count: Int): Float {
    val at = frac ?: page.toFloat()
    val landing = landingOf(frac, page, count)
    val off = at - page
    val aim = if (abs(off) <= 0.5f && landing == page) page + off * 0.62f else landing.toFloat()
    return aim.coerceIn(0f, (count - 1).toFloat())
}

/** The blob's outline (spec §5): elliptical corners whose pairs always sum to 100 %. */
private fun blobPath(m: Membrane, unit: Float): Path {
    val left = min(m.a, m.b)
    val right = max(m.a, m.b)
    val w = SZ + (right - left)
    val s = min((w - SZ) / SZ, 1.6f)
    val jig = (m.wob * 0.5f).coerceIn(-1f, 1f)
    val h = SZ * (1 - s * 0.22f + jig * 0.11f)
    val round = s > 0.015f || abs(jig) > 0.02f
    val taper = if (round) min(50 + s * 24 + jig * 5, 80f) else 50f
    val head = 100 - taper
    val headRight = m.landing * SLOT >= right - 0.5f
    val hx = if (headRight) floatArrayOf(taper, head, head, taper) else floatArrayOf(head, taper, taper, head)
    val x = (BORDER + BLOB_LEFT + left) * unit
    val y = (BORDER + BLOB_TOP + (SZ - h) / 2) * unit
    val W = w * unit
    val H = h * unit
    fun cr(i: Int) = CornerRadius(hx[i] / 100f * W, 0.5f * H)
    return Path().apply { addRoundRect(RoundRect(x, y, x + W, y + H, cr(0), cr(1), cr(2), cr(3))) }
}

/**
 * A nav glyph on its 24-unit grid. Cutouts and occluders are erased in an offscreen layer — drawn ONCE into a white alpha
 * mask (per page and density) and tinted when drawn. It used to open a `saveLayer` per glyph layer on EVERY frame; the pill sits
 * over every Home list, so that was ~8 offscreen passes per frame while scrolling (daily-fixes: +80 ms/frame on a software
 * renderer, and tile-based GPUs dislike saveLayer too).
 */
@Composable
fun NavGlyph(page: NavPage, color: Color, size: androidx.compose.ui.unit.Dp = 21.dp, modifier: Modifier = Modifier) = NavGlyph(page, { color }, size, modifier)

/** [NavGlyph] with the colour read in the DRAW phase (smooth-android): an animated tint redraws the glyph, it never recomposes the button. */
@Composable
fun NavGlyph(page: NavPage, color: () -> Color, size: androidx.compose.ui.unit.Dp = 21.dp, modifier: Modifier = Modifier) {
    val density = LocalDensity.current
    val px = with(density) { size.toPx() }
    val mask = remember(page.id, px) { glyphMask(page, px) }
    Canvas(modifier.size(size)) {
        drawImage(mask, dstSize = androidx.compose.ui.unit.IntSize(this.size.width.roundToInt(), this.size.height.roundToInt()), filterQuality = androidx.compose.ui.graphics.FilterQuality.Medium, colorFilter = androidx.compose.ui.graphics.ColorFilter.tint(color()))
    }
}

/** The glyph as white-on-transparent at 2x its drawn size (the 28-unit bleed around the 24 grid keeps round caps whole). */
private fun glyphMask(page: NavPage, px: Float): ImageBitmap {
    val scalePx = (px * 2f).coerceAtLeast(8f)
    val side = scalePx.roundToInt()
    val bmp = ImageBitmap(side, side)
    val canvas = androidx.compose.ui.graphics.Canvas(bmp)
    androidx.compose.ui.graphics.drawscope.CanvasDrawScope().draw(androidx.compose.ui.unit.Density(1f), androidx.compose.ui.unit.LayoutDirection.Ltr, canvas, androidx.compose.ui.geometry.Size(scalePx, scalePx)) {
        val u = scalePx / 24f
        scale(u, u, pivot = Offset.Zero) {
            for (layer in page.layers) {
                val path = parsePath(layer.d)
                val erasers = layer.cutouts.map { parsePath(it.d) to it.strokeWidth } + listOfNotNull(layer.occluder?.let { parsePath(it.d) to it.strokeWidth })
                drawIntoCanvas { c ->
                    c.saveLayer(androidx.compose.ui.geometry.Rect(-4f, -4f, 28f, 28f), Paint())
                    if (layer.fill) drawPath(path, Color.White, style = Fill)
                    else drawPath(path, Color.White, style = Stroke(layer.strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round))
                    for ((i, e) in erasers.withIndex()) {
                        val isOccluder = layer.occluder != null && i == erasers.lastIndex
                        if (isOccluder) drawPath(e.first, Color.Black, style = Fill, blendMode = BlendMode.Clear)
                        drawPath(e.first, Color.Black, style = Stroke(e.second, cap = StrokeCap.Round, join = StrokeJoin.Round), blendMode = BlendMode.Clear)
                    }
                    c.restore()
                }
            }
        }
    }
    return bmp
}

/**
 * [position] is the pager's live fractional page, [committed] the page it rests on (or is
 * settling to), [dragging] whether a finger is on it. [hazeState] is the pager content's blur
 * source; null draws the flat fallback tint.
 */
@Composable
fun NavPill(
    position: () -> Float,
    committed: () -> Int,
    dragging: () -> Boolean,
    selected: Int,
    badges: Map<String, Int>,
    onPick: (Int) -> Unit,
    hazeState: HazeState?,
    modifier: Modifier = Modifier,
    /** True while a tab tap's own animation runs: that tap already buzzed (VirtualKey), so the page ticks stay quiet. */
    muteTicks: () -> Boolean = { false },
    /**
     * gestures #166: press and slide along the pill — the page under the finger is picked live ([onScrub] with its index, a light
     * tick on each change), lift to stay there. Null = no scrubbing. A plain tap still goes to [onPick] exactly as before.
     */
    onScrub: ((Int) -> Unit)? = null,
) {
    chat.cipherline.nativeapp.core.RecompProbe("NavPill")
    val reduce = LocalReduceMotion.current
    val haptics = LocalHapticFeedback.current
    val count = NavPages.size
    val membrane = remember { Membrane(selected * SLOT).also { it.landing = selected } }
    val pos by rememberUpdatedState(position)
    val com by rememberUpdatedState(committed)
    val drag by rememberUpdatedState(dragging)
    val muted by rememberUpdatedState(muteTicks)
    val scrubTo by rememberUpdatedState(onScrub)
    val sel by rememberUpdatedState(selected)
    // A scrub buzzes per slot itself (below); the pager's page ticks stay quiet while it runs.
    var scrubbing by remember { androidx.compose.runtime.mutableStateOf(false) }

    // One tick per page boundary actually crossed (design/AxisLock.kt PageTicker). It follows the pager's own position, so it
    // fires for a drag, for a fling that skips several pages and for a fling caught and dragged back, not just for the page
    // the pill's spring happens to land on, which is what the old per-frame "landing changed" check did: a fast swipe through
    // pages moved `landing` by several pages between two frames and earned one tick, or none.
    // The ticks go through the platform's haptic setting (View.performHapticFeedback), so "Touch feedback off" silences them.
    LaunchedEffect(Unit) {
        val ticker = PageTicker(pos().roundToInt().coerceIn(0, count - 1))
        snapshotFlow { pos().coerceIn(0f, (count - 1).toFloat()) }.collect { p ->
            val n = TickPace.count(ticker.onPosition(p, muted() || scrubbing))
            for (i in 0 until n) {
                if (i > 0) delay(TickPace.GAP_MS)
                haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                if (PageTickLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLTICK", "tick page=${"%.2f".format(p)} burst=${i + 1}/$n")
            }
        }
    }

    fun frac(): Float? = if (drag()) pos().coerceIn(0f, (count - 1).toFloat()) else null
    fun target() = aimOf(frac(), com(), count) * SLOT

    // The spring loop: runs only while something moves, wakes on a tap, a drag, or a page change.
    LaunchedEffect(reduce) {
        var last = 0L
        while (true) {
            val t = target()
            val landing = landingOf(frac(), com(), count)
            membrane.landing = landing
            if (reduce) {
                membrane.snap(t)
                snapshotFlow { target() }.first { it != t }
                continue
            }
            if (!drag() && membrane.a == t && membrane.b == t && membrane.va == 0f && membrane.vb == 0f) {
                last = 0L
                snapshotFlow { Triple(target(), drag(), landingOf(frac(), com(), count)) }.first { it.first != t || it.second }
                continue
            }
            withFrameNanos { now ->
                val dt = if (last == 0L) 1f / 60f else min((now - last) / 1e9f, 1f / 30f)
                last = now
                membrane.step(t, dt)
                if (!drag() && membrane.settled(t)) membrane.snap(t)
            }
        }
    }

    // The 7 s ±2.5 pt float (cl-float), off under reduced motion. Bounded: two cycles after the pill
    // appears / the app resumes / Home is uncovered, then it rests (design/Ambient.kt). It used to loop
    // forever UNDER every pushed page, re-blurring the pager behind the pill on every frame.
    val liftP = rememberAmbientLoop(3500, ClEase.sine, reverse = true, cycles = 2)
    val density = LocalDensity.current

    val shape = CircleShape
    Box(
        modifier
            .graphicsLayer { translationY = if (reduce) 0f else -2.5f * liftP.value * density.density }
            .size(PILL_WIDTH_DP.dp, PILL_HEIGHT_DP.dp)
            // Lift + faint "alive" glow (mobile PILL_SHADOWS, softened from the prototype).
            .shadow((if (chat.cipherline.nativeapp.core.PerfTierMonitor.tier.liveBlur) 24 else 10).dp, shape, ambientColor = Color.Black.copy(alpha = 0.35f), spotColor = Color.Black.copy(alpha = 0.35f))
            .clip(shape)
            .then(
                // Below the Full tier (core/PerfTier.kt: a low-end phone, Battery Saver, a hot phone) the pill skips the live blur: it re-renders the whole pager into a layer and blurs it on every
                // scrolled frame; the pill gets the same dark glass as a screen without a haze source.
                if (hazeState != null && chat.cipherline.nativeapp.core.PerfTierMonitor.tier.liveBlur) Modifier.hazeEffect(hazeState, HazeStyle(backgroundColor = Cl.Colors.abyss, tints = listOf(HazeTint(Cl.Colors.abyss.copy(alpha = 0.10f))), blurRadius = 14.dp, noiseFactor = 0f))   // app themes: the pill takes the theme's ground
                else Modifier.background(Cl.Colors.abyss.copy(alpha = 0.82f)),
            )
            .border(1.dp, if (ClTheme.palette.isLight) Cl.Colors.border else Color.White.copy(alpha = 0.10f), shape)
            .semantics { contentDescription = "Navigation" }
            .then(if (onScrub == null) Modifier else Modifier.pointerInput(Unit) {
                // Initial pass: once the finger slides sideways past the touch slop the gesture is the scrub's — consuming it
                // cancels the button's own press, so a scrub never also "taps" where it started. Before that nothing is
                // consumed: a tap (or a press that wanders less than the slop) is the button's, as it always was.
                val initial = androidx.compose.ui.input.pointer.PointerEventPass.Initial
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false, pass = initial)
                    val slop = viewConfiguration.touchSlop
                    var at = -1
                    var scrub = false
                    try {
                        while (true) {
                            val ev = awaitPointerEvent(initial)
                            val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                            if (!ch.pressed) { if (scrub) ch.consume(); break }
                            if (!scrub) {
                                if (ev.changes.count { it.pressed } > 1) break
                                val d = ch.position - down.position
                                if (abs(d.x) > slop && abs(d.x) >= abs(d.y)) { scrub = true; scrubbing = true }
                                else if (abs(d.y) > slop) break
                                else continue
                            }
                            ch.consume()
                            val i = NavScrub.slotAt(ch.position.x / (this as androidx.compose.ui.unit.Density).density, count)
                            if (i != at) {
                                val change = at != -1 || i != sel
                                at = i
                                if (change) {
                                    haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                                    scrubTo?.invoke(i)
                                }
                            }
                        }
                    } finally { if (scrub) scrubbing = false }
                }
            }),
    ) {
        Canvas(Modifier.fillMaxSize()) {
            val u = density.density
            val p = blobPath(membrane, u)
            drawPath(p, Cl.Colors.lumeTint)
            clipPath(p) { drawPath(p, Cl.Colors.lume, style = Stroke(3f * u)) }
        }
        Row(Modifier.padding(horizontal = (PAD_X + BORDER).dp, vertical = (PAD + BORDER).dp), horizontalArrangement = Arrangement.spacedBy(GAP.dp)) {
            NavPages.forEachIndexed { i, page ->
                NavButton(page, i, lit = { (if (drag()) pos().roundToInt().coerceIn(0, count - 1) else com()) == i }, selected = selected == i, badge = badges[page.id] ?: 0) {
                    haptics.performHapticFeedback(HapticFeedbackType.VirtualKey)
                    onPick(i)
                }
            }
        }
    }
}

private val DRIFT = easing(Cl.Easings.drift)

/** The pill's slot geometry for the scrub (pure: unit-tested). */
object NavScrub {
    /** The slot whose button is nearest to [xDp] (dp from the pill's left edge), clamped to the [count] slots. */
    fun slotAt(xDp: Float, count: Int): Int =
        ((xDp - PAD_X - BORDER - BUTTON_W / 2f) / SLOT).roundToInt().coerceIn(0, count - 1)
}

/** Debug proof for the page ticks: `adb shell setprop log.tag.CLTICK DEBUG`, relaunch, `logcat -s CLTICK`. */
internal object PageTickLog { val on: Boolean = chat.cipherline.nativeapp.core.ClLog.isLoggable("CLTICK", chat.cipherline.nativeapp.core.ClLog.DEBUG) }

@Composable
private fun NavButton(page: NavPage, index: Int, lit: () -> Boolean, selected: Boolean, badge: Int, onClick: () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("NavButton")
    val reduce = LocalReduceMotion.current
    // smooth-android: `lit` reads the pager's live position while a finger drags it; read straight in composition that re-ran all four
    // buttons on EVERY frame of a pager swipe. Derived: a button recomposes only when it actually lights up or goes out.
    val litNow by androidx.compose.runtime.rememberUpdatedState(lit)
    val on by remember { androidx.compose.runtime.derivedStateOf { litNow() } }
    // smooth-android: the State, not its value: the 250 ms tint fade is read when the glyph draws, so it no longer recomposes the button per frame.
    val tint = animateColorAsState(if (on) Cl.Colors.lumeUi else Cl.Colors.muted, if (reduce) tween(0) else tween(250), label = "tint")
    // cl-pop: 1 → 1.22 → 1 over 420 ms on the drift curve, each time the icon lights.
    val pop = remember { Animatable(1f) }
    var first by remember { androidx.compose.runtime.mutableStateOf(true) }
    LaunchedEffect(on) {
        if (first) { first = false; return@LaunchedEffect }
        if (on && !reduce) {
            pop.snapTo(1f)
            pop.animateTo(1.22f, tween(168, easing = DRIFT))
            pop.animateTo(1f, tween(252, easing = DRIFT))
        }
    }
    val label = if (badge > 0) "${page.label}, $badge unread" else page.label
    Box(
        Modifier.size(BUTTON_W.dp, BUTTON_H.dp)
            .selectable(selected, interactionSource = remember { MutableInteractionSource() }, indication = null, role = Role.Tab, onClick = onClick)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        NavGlyph(page, { tint.value }, modifier = Modifier.graphicsLayer { scaleX = pop.value; scaleY = pop.value })
        if (badge > 0) FlashBadge(badge, Modifier.align(Alignment.TopEnd).offset(x = (-8).dp, y = 4.dp))
    }
}

@Composable
private fun FlashBadge(count: Int, modifier: Modifier) {
    val reduce = LocalReduceMotion.current
    val s = remember { Animatable(1f) }
    LaunchedEffect(count) { if (!reduce) { s.snapTo(0.72f); s.animateTo(1f, clSpring()) } }
    Box(
        modifier.graphicsLayer { scaleX = s.value; scaleY = s.value }
            .heightIn(min = 17.dp).widthIn(min = 17.dp)
            .background(Cl.Colors.flash, CircleShape).padding(horizontal = 4.dp),
        contentAlignment = Alignment.Center,
    ) {
        ClText(if (count > 99) "99+" else "$count", TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 9.5.sp, lineHeight = 12.sp), color = Cl.Colors.onFlash)
    }
}

