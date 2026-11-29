package chat.cipherline.nativeapp.design

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.keyframes
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

enum class ClButtonVariant { Primary, Danger, Ok, Ghost, Link, Hero }
enum class ClButtonSize { Sm, Md, Lg }

private class Paint(val cap: Color, val slab1: Color, val slab2: Color, val on: Color, val flat: Boolean, val glass: Glass)
private class Glass(val cap: Color, val ring: Color, val label: Color, val l1: Color, val l2: Color)

// App themes: getters, so a theme switch repaints buttons (ClTheme.kt). A dark island (call stage) paints Dark.
private val LumeGlass get() = Glass(Cl.SeaGlass.Lume.cap, Cl.SeaGlass.Lume.ring, Cl.SeaGlass.Lume.label, Cl.SeaGlass.Lume.l1, Cl.SeaGlass.Lume.l2)
private val FlashGlass get() = Glass(Cl.SeaGlass.Flash.cap, Cl.SeaGlass.Flash.ring, Cl.SeaGlass.Flash.label, Cl.SeaGlass.Flash.l1, Cl.SeaGlass.Flash.l2)
private val OkGlass get() = Glass(Cl.SeaGlass.Ok.cap, Cl.SeaGlass.Ok.ring, Cl.SeaGlass.Ok.label, Cl.SeaGlass.Ok.l1, Cl.SeaGlass.Ok.l2)
private val DarkLumeGlass get() = Glass(ClDark.SeaGlass.Lume.cap, ClDark.SeaGlass.Lume.ring, ClDark.SeaGlass.Lume.label, ClDark.SeaGlass.Lume.l1, ClDark.SeaGlass.Lume.l2)
private val DarkFlashGlass get() = Glass(ClDark.SeaGlass.Flash.cap, ClDark.SeaGlass.Flash.ring, ClDark.SeaGlass.Flash.label, ClDark.SeaGlass.Flash.l1, ClDark.SeaGlass.Flash.l2)

private fun paintOf(v: ClButtonVariant, island: Boolean = false) = if (island) when (v) {
    ClButtonVariant.Primary, ClButtonVariant.Hero -> Paint(ClDark.Colors.lume, ClDark.Colors.lumePress, ClDark.Colors.lumeDeep, ClDark.Colors.onLume, false, DarkLumeGlass)
    ClButtonVariant.Danger -> Paint(ClDark.Colors.flash, ClDark.Colors.flashPress, ClDark.Colors.flashDeep, ClDark.Colors.onFlash, false, DarkFlashGlass)
    ClButtonVariant.Ok -> Paint(Cl.OkButton.cap, Cl.OkButton.press, Cl.OkButton.deep, Cl.OkButton.on, false, OkGlass)
    ClButtonVariant.Ghost -> Paint(ClDark.Colors.surface, Color.Transparent, Color.Transparent, ClDark.Colors.text, true, DarkLumeGlass)
    ClButtonVariant.Link -> Paint(Color.Transparent, Color.Transparent, Color.Transparent, ClDark.Colors.lume, true, DarkLumeGlass)
} else when (v) {
    ClButtonVariant.Primary, ClButtonVariant.Hero -> Paint(Cl.Colors.lume, Cl.Colors.lumePress, Cl.Colors.lumeDeep, Cl.Colors.onLume, false, LumeGlass)
    ClButtonVariant.Danger -> Paint(Cl.Colors.flash, Cl.Colors.flashPress, Cl.Colors.flashDeep, Cl.Colors.onFlash, false, FlashGlass)
    ClButtonVariant.Ok -> Paint(Cl.OkButton.cap, Cl.OkButton.press, Cl.OkButton.deep, Cl.OkButton.on, false, OkGlass)
    ClButtonVariant.Ghost -> Paint(Cl.Colors.surface, Color.Transparent, Color.Transparent, Cl.Colors.text, true, LumeGlass)
    ClButtonVariant.Link -> Paint(Color.Transparent, Color.Transparent, Color.Transparent, Cl.Colors.lumeText, true, LumeGlass)
}

private class Dims(val radius: Float, val padV: Float, val padH: Float, val role: TextStyle, val l1: Float, val l2: Float, val iconCap: Float)

private fun dimsOf(v: ClButtonVariant, s: ClButtonSize) = if (v == ClButtonVariant.Hero) {
    Dims(16f, Cl.Geometry.HeroPadding.vertical, Cl.Geometry.HeroPadding.horizontal, Cl.Roles.labelHero, Cl.Geometry.ButtonSlabOffsetsLg.l1, Cl.Geometry.ButtonSlabOffsetsLg.l2, Cl.Geometry.IconCap.md)
} else when (s) {
    ClButtonSize.Sm -> Dims(11f, 9f, 18f, Cl.Roles.labelSm, 2f, 4f, Cl.Geometry.IconCap.sm)
    ClButtonSize.Md -> Dims(14f, 13f, 25f, Cl.Roles.label, 2f, 4f, Cl.Geometry.IconCap.md)
    ClButtonSize.Lg -> Dims(16f, 16f, 32f, Cl.Roles.labelLg, 3f, 5f, Cl.Geometry.IconCap.md)
}

/**
 * `ClButton` — RN `src/design/primitives/ClButton.tsx`.
 *
 * A primary is a CAP standing on two SHEETS (ledges 2/4, or 3/5 at lg/hero). Press: the cap seats
 * 2 pt and the sheets bulge (×1.025 / ×1.045) on the house spring; release: a white bloom from
 * the touch point. Disabled is "sea glass": the colour drains to a translucent tint with an inset
 * ring and the cap stays seated; re-enabling pops it awake (−3 pt overshoot) while the colour
 * floods back over 350 ms. Ghost is flat with a hairline ring; link is text only.
 */
@Composable
fun ClButton(
    text: String? = null,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    variant: ClButtonVariant = ClButtonVariant.Primary,
    size: ClButtonSize = ClButtonSize.Md,
    enabled: Boolean = true,
    loading: Boolean = false,
    fullWidth: Boolean = false,
    icon: ClIconData? = null,
    iconOnly: Boolean = false,
    contentDescription: String? = null,
) {
    val paint = paintOf(variant, LocalClIsland.current)
    val dims = dimsOf(variant, size)
    val stacked = !paint.flat
    val ghost = variant == ClButtonVariant.Ghost
    val link = variant == ClButtonVariant.Link
    val inert = !enabled || loading
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val reduce = LocalReduceMotion.current

    val press = remember { Animatable(0f) }
    val seat = remember { Animatable(if (enabled) 0f else Cl.Controls.buttonCapPressY) }
    val bulge = remember { Animatable(if (enabled) 0f else 1f) }
    val flood = remember { Animatable(if (enabled) 1f else 0f) }
    val bloom = remember { Animatable(-1f) }
    var bloomAt by remember { mutableStateOf(Offset.Zero) }
    var wasEnabled by remember { mutableStateOf(enabled) }

    // Disabled ↔ enabled: settle into the glass, or pop awake while the colour floods back.
    LaunchedEffect(enabled) {
        if (wasEnabled == enabled) return@LaunchedEffect
        wasEnabled = enabled
        if (reduce) {
            seat.snapTo(if (enabled) 0f else Cl.Controls.buttonCapPressY); bulge.snapTo(if (enabled) 0f else 1f); flood.snapTo(if (enabled) 1f else 0f)
            return@LaunchedEffect
        }
        if (!enabled) {
            launch { seat.animateTo(Cl.Controls.buttonCapPressY, clSpring()) }
            launch { bulge.animateTo(1f, clSpring()) }
            launch { flood.animateTo(0f, tween(350)) }
        } else {
            launch {
                seat.snapTo(Cl.Controls.buttonCapPressY)
                seat.animateTo(0f, keyframes {
                    durationMillis = Cl.Timings.wakePop.toInt()
                    -3f at (Cl.Timings.wakePop * 0.45f).toInt() using ClEase.segmentOvershoot
                })
            }
            launch { bulge.animateTo(0f, tween(Cl.Timings.wakePop.toInt(), easing = ClEase.segmentOvershoot)) }
            launch { flood.animateTo(1f, tween(350)) }
        }
    }

    val interactions = remember { MutableInteractionSource() }
    LaunchedEffect(interactions, inert) {
        interactions.interactions.collect { i ->
            when (i) {
                is PressInteraction.Press -> if (!inert) {
                    bloomAt = i.pressPosition
                    scope.launch { press.animateTo(1f, tween(Cl.Timings.press.toInt(), easing = ClEase.standard)) }
                }
                is PressInteraction.Release, is PressInteraction.Cancel -> scope.launch { press.animateTo(0f, clSpring()) }
            }
        }
    }

    val radius = if (iconOnly) dims.iconCap / 2 else dims.radius
    val shape = if (iconOnly) CircleShape else RoundedCornerShape(radius.dp)
    val capColor = lerp(paint.glass.cap, paint.cap, flood.value)
    val clK = clHere   // call-popups-dark: ghost rings / disabled link from the island palette inside an island
    val labelColor = if (link) (if (enabled) paint.on else clK.tokens.colorsFaint) else lerp(paint.glass.label, paint.on, flood.value)
    val glyph = if (size == ClButtonSize.Sm) 16.dp else if (iconOnly) 20.dp else 18.dp

    val outer = modifier
        .then(if (fullWidth) Modifier.fillMaxWidth() else Modifier)
        .padding(top = if (ghost) (dims.l2 / 2).dp else 0.dp, bottom = (if (stacked) dims.l2 else dims.l2 / 2).dp)

    // propagateMinConstraints: whatever width the caller gives the button (fullWidth OR a
    // fillMaxWidth()/weight() modifier) reaches the cap too. Without it the slabs below
    // (matchParentSize) stretched while the cap stayed label-wide — a half-lit button.
    // verify-fixes #6: inside a sheet, a primary button reports where it is and what it says, so the sheet can show a pinned copy
    // at the keyboard's edge while a field has focus and the real button is below the fold (SheetBody). Outside a sheet: a no-op.
    val geo = LocalSheetGeometry.current
    val isPrimary = geo != null && text != null && !iconOnly && (variant == ClButtonVariant.Primary || variant == ClButtonVariant.Hero)
    val pinKey = remember { Any() }
    if (isPrimary) {
        androidx.compose.runtime.SideEffect { geo?.describe(pinKey, text, onClick, enabled, loading, size, icon) }
        androidx.compose.runtime.DisposableEffect(geo) { onDispose { geo?.forget(pinKey) } }
    }
    val pinned = if (!isPrimary) Modifier else Modifier.onGloballyPositioned { geo?.place(pinKey, it) }
    Box(outer.then(pinned), propagateMinConstraints = true) {
        if (stacked) {
            val b = maxOf(press.value, bulge.value)
            Sheet(lerp(paint.glass.l2, paint.slab2, flood.value), shape, dims.l2, 1f + b * 0.045f, Modifier.matchParentSize())
            Sheet(lerp(paint.glass.l1, paint.slab1, flood.value), shape, dims.l1, 1f + b * 0.025f, Modifier.matchParentSize())
        }
        val capMod = Modifier
            .then(if (fullWidth) Modifier.fillMaxWidth() else Modifier)
            .graphicsLayer {
                translationY = (seat.value + if (link) 0f else press.value * Cl.Controls.buttonCapPressY).dp.toPx()
                if (ghost) { scaleX = 1f - press.value * 0.04f; scaleY = scaleX }
                if (link) alpha = 1f - press.value * 0.35f
            }
            .clip(shape)
            .background(if (link) Color.Transparent else capColor)
            .semantics { if (contentDescription != null) this.contentDescription = contentDescription }
            .clFocusRing().clickable(interactionSource = interactions, indication = null, enabled = !inert, role = Role.Button) {
                haptics.performHapticFeedback(HapticFeedbackType.Confirm)
                if (stacked && !reduce) scope.launch {
                    bloom.snapTo(0f)
                    bloom.animateTo(1f, tween(Cl.Timings.bloom.toInt(), easing = ClEase.easeOut))
                    bloom.snapTo(-1f)
                }
                onClick()
            }
            .then(if (iconOnly) Modifier.size(dims.iconCap.dp) else Modifier)
            .drawWithContent {
                drawContent()
                // Bloom: a 12 pt white disc from the touch point, ×0.4 → ×11 while it fades.
                val t = bloom.value
                if (t >= 0f) {
                    val r = 6.dp.toPx() * (0.4f + t * (11f - 0.4f))
                    drawCircle(Brush.radialGradient(listOf(Color.White.copy(alpha = 0.65f * (1 - t)), Color.Transparent), bloomAt, r), r, bloomAt)
                }
            }

        // Item 5 (owner: "on light mode the send button has a weird shadow at the top"): the sea-glass inner top shadow and the
        // pressed ghost's black crush are Dark's depth cues; on a light theme they read as a grey smear along the top edge. Light
        // themes (outside a dark island) keep the ring only, and a pressed ghost gets the lume wash instead of the crush.
        val flatLight = ClTheme.palette.isLight && !LocalClIsland.current
        Box(capMod, contentAlignment = Alignment.Center) {
            if (ghost) {
                // Hairline ring at rest (fades with the flood); lume ring + crush while held.
                Box(Modifier.matchParentSize().graphicsLayer { alpha = flood.value }.border(1.5.dp, clK.tokens.colorsBorder, shape))
                Box(
                    Modifier.matchParentSize().graphicsLayer { alpha = press.value }
                        .then(if (flatLight) Modifier.background(clK.tokens.colorsLume.copy(alpha = 0.14f), shape) else Modifier
                            .background(Color.Black.copy(alpha = 0.18f), shape)
                            .background(Brush.verticalGradient(0f to Color.Black.copy(alpha = 0.55f), 0.35f to Color.Transparent), shape))
                        .border(1.5.dp, clK.tokens.colorsLume, shape),
                )
            }
            if (!link) {
                // Sea glass: inset ring + inner top shadow, visible as the colour drains.
                Box(
                    Modifier.matchParentSize().graphicsLayer { alpha = 1f - flood.value }
                        .then(if (flatLight) Modifier else Modifier.background(Brush.verticalGradient(0f to Color.Black.copy(alpha = 0.45f), 0.3f to Color.Transparent), shape))
                        .border(1.5.dp, paint.glass.ring, shape),
                )
            }
            if (loading) {
                // Same box as the label would take, so the cap does not change size.
                Box(if (iconOnly || link) Modifier else Modifier.padding(vertical = dims.padV.dp, horizontal = dims.padH.dp), contentAlignment = Alignment.Center) {
                    ClText(text ?: "", dims.role, color = Color.Transparent, maxLines = 2, align = androidx.compose.ui.text.style.TextAlign.Center)
                    ClTypingDots(color = if (enabled) paint.on else paint.glass.label)
                }
            } else {
                // Padding lives on the content, so the rings/overlays above fill the whole cap.
                val pad = if (iconOnly || link) Modifier else Modifier.padding(vertical = dims.padV.dp, horizontal = dims.padH.dp)
                Row(pad, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (icon != null) ClIcon(icon, glyph, labelColor)
                    // usability2 #3: a label that does not fit wraps to a second line instead of "Sync from de…"
                    // (ClButtonRow stacks a row of buttons before it comes to that).
                    if (text != null && !iconOnly) ClText(text, dims.role, color = labelColor, maxLines = 2, align = androidx.compose.ui.text.style.TextAlign.Center)
                }
            }
        }
    }
}

@Composable
private fun Sheet(color: Color, shape: androidx.compose.ui.graphics.Shape, offsetY: Float, scaleX: Float, modifier: Modifier) {
    Box(modifier.offset(y = offsetY.dp).graphicsLayer { this.scaleX = scaleX }.background(color, shape))
}

/** Three dots hopping 4 pt in turn — RN `ClTypingDots` (1.1 s loop, 150 ms stagger). */
@Composable
fun ClTypingDots(color: Color = Cl.Colors.onLume, dot: Dp = 7.dp, gap: Dp = 5.dp) {
    if (LocalReduceMotion.current) {
        // Still: three dots at rest still read as "busy / typing".
        Row(horizontalArrangement = Arrangement.spacedBy(gap)) { repeat(3) { Canvas(Modifier.size(dot)) { drawCircle(color) } } }
        return
    }
    // Runs only while visible (design/Ambient.kt); read in the draw phase so a frame is a transform, not a recomposition.
    val clock = rememberAmbientLoop(Cl.Timings.typingDots.toInt(), LinearEasing)
    Row(horizontalArrangement = Arrangement.spacedBy(gap), verticalAlignment = Alignment.CenterVertically) {
        for (i in 0..2) {
            Canvas(Modifier.size(dot).graphicsLayer {
                val phase = ((clock.value - i * Cl.Timings.typingDotsStagger / Cl.Timings.typingDots + 1f) % 1f)
                val smooth = { t: Float -> t * t * (3 - 2 * t) }
                val y = when {
                    phase < 0.3f -> -4f * smooth(phase / 0.3f)
                    phase < 0.6f -> -4f * (1 - smooth((phase - 0.3f) / 0.3f))
                    else -> 0f
                }
                translationY = y * density
            }) { drawCircle(color) }
        }
    }
}
