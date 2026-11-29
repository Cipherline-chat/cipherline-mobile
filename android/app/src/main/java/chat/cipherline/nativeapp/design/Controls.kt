package chat.cipherline.nativeapp.design

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.toggleableState
import kotlinx.coroutines.launch

/** Press state with the house feel: in over 80 ms, back on the spring. */
@Composable
private fun pressAmount(interactions: MutableInteractionSource): Float {
    val pressed by interactions.collectIsPressedAsState()
    val v = remember { Animatable(0f) }
    LaunchedEffect(pressed) {
        if (pressed) v.animateTo(1f, tween(Cl.Timings.press.toInt())) else v.animateTo(0f, clSpring())
    }
    return v.value
}

@Composable
private fun ControlLabels(label: String?, description: String?, tone: ClTone, modifier: Modifier = Modifier, role: androidx.compose.ui.text.TextStyle = Cl.Roles.rowTitle) {
    if (label == null) return
    Column(modifier, verticalArrangement = Arrangement.spacedBy(2.dp)) {
        ClText(label, role, tone)
        if (description != null) ClText(description, Cl.Roles.caption, ClTone.Tertiary)
    }
}

/**
 * `ClToggle` — a 52×30 pill on a sink-coloured sheet. The knob spring-slides 22 pt, the track
 * crossfades to lume over 300 ms, and while held the track seats 1 pt and the knob squishes ×0.85.
 */
@Composable
fun ClToggle(value: Boolean, onChange: (Boolean) -> Unit, modifier: Modifier = Modifier, label: String? = null, description: String? = null, enabled: Boolean = true) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val rowLabel = LocalControlLabel.current
    val interactions = remember { MutableInteractionSource() }
    val held = pressAmount(interactions)
    val haptics = LocalHapticFeedback.current
    val tint by animateFloatAsState(if (value) 1f else 0f, tween(300, easing = ClEase.sine), label = "tint")
    val knobX by animateFloatAsState(if (value) Cl.Controls.Toggle.travel else 0f, clSpring(), label = "knob")
    val shape = CircleShape
    Row(
        modifier
            .heightIn(min = Cl.Controls.minTouchTarget.dp)
            .alpha(if (enabled) 1f else 0.5f)
            // a11y baseline: TalkBack hears the row's title and "on / off" (it heard a bare "Switch").
            .semantics { toggleableState = androidx.compose.ui.state.ToggleableState(value); if (label == null) rowLabel?.let { contentDescription = it } }
            .clFocusRing(16.dp).clickable(interactions, null, enabled = enabled, role = Role.Switch) {
                haptics.performHapticFeedback(HapticFeedbackType.ToggleOn)
                onChange(!value)
            }
            .padding(vertical = Cl.Spacing.xs.dp),
        horizontalArrangement = Arrangement.spacedBy(Cl.Spacing.md.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(Cl.Controls.Toggle.width.dp, Cl.Controls.Toggle.height.dp)) {
            Box(Modifier.matchParentSize().offset(y = 2.dp).graphicsLayer { scaleX = 1f + held * 0.04f }.background(lerp(clK.tokens.colorsSink, clK.tokens.colorsLumeDeep, tint), shape))
            Box(
                Modifier.matchParentSize().offset(y = held.dp)
                    .background(lerp(clK.tokens.colorsSurface, clK.tokens.colorsLume, tint), shape)
                    .border(1.5.dp, clK.tokens.colorsBorder.copy(alpha = 1f - tint), shape),
            )
            Box(
                Modifier.offset(x = (Cl.Controls.Toggle.knobInset + knobX).dp, y = (Cl.Controls.Toggle.knobInset + held).dp)
                    .size(Cl.Controls.Toggle.knob.dp)
                    .graphicsLayer { scaleX = 1f - held * 0.15f; scaleY = scaleX }
                    .background(lerp(clK.tokens.colorsFaint, clK.tokens.colorsText, tint), shape),
            )
        }
        ControlLabels(label, description, if (enabled) ClTone.Body else ClTone.Tertiary, Modifier.weight(1f, fill = true))
    }
}

private val CHECK = parsePath("M2.5 7.5L5.5 10.5L11.5 3.5")

/** `ClCheckbox` — 22 pt box on a 2 pt sheet; the check draws itself over 280 ms. */
@Composable
fun ClCheckbox(checked: Boolean, onChange: (Boolean) -> Unit, modifier: Modifier = Modifier, label: String? = null, indeterminate: Boolean = false, enabled: Boolean = true) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val interactions = remember { MutableInteractionSource() }
    val pressed = pressAmount(interactions)
    val haptics = LocalHapticFeedback.current
    val draw by animateFloatAsState(if (checked) 1f else 0f, tween(Cl.Timings.drawCheck.toInt(), Cl.Timings.drawCheckDelay.toInt(), ClEase.decelerate), label = "draw")
    val selected = checked || indeterminate
    val shape = RoundedCornerShape(Cl.Controls.Checkbox.radius.dp)
    Row(
        modifier.heightIn(min = Cl.Controls.minTouchTarget.dp).alpha(if (enabled) 1f else 0.5f)
            .semantics { toggleableState = if (indeterminate) androidx.compose.ui.state.ToggleableState.Indeterminate else androidx.compose.ui.state.ToggleableState(checked) }
            .clFocusRing(6.dp).clickable(interactions, null, enabled = enabled, role = Role.Checkbox) {
                haptics.performHapticFeedback(HapticFeedbackType.ToggleOn)
                onChange(!checked)
            }
            .padding(vertical = Cl.Spacing.xs.dp),
        horizontalArrangement = Arrangement.spacedBy(11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(Cl.Controls.Checkbox.box.dp)) {
            Box(Modifier.matchParentSize().offset(y = 2.dp).graphicsLayer { scaleX = 1f + pressed * 0.1f }.background(if (selected) clK.tokens.colorsLumeDeep else clK.tokens.colorsSink, shape))
            Box(
                Modifier.matchParentSize().offset(y = (pressed * 2).dp)
                    .background(if (selected) clK.tokens.colorsLume else clK.tokens.colorsSurface, shape)
                    .border(Cl.Borders.hairlineWidth.dp, if (selected) clK.tokens.colorsLume else clK.tokens.colorsBorder, shape),
                contentAlignment = Alignment.Center,
            ) {
                if (indeterminate) {
                    Box(Modifier.size(10.dp, 3.dp).background(clK.tokens.colorsOnLume, RoundedCornerShape(2.dp)))
                } else if (draw > 0f) {
                    Canvas(Modifier.size(14.dp)) {
                        val s = size.width / 14f
                        val m = PathMeasure().apply { setPath(CHECK, false) }
                        val part = Path()
                        m.getSegment(0f, m.length * draw, part, true)
                        drawContext.transform.scale(s, s, Offset.Zero)
                        drawPath(part, clK.tokens.colorsOnLume, style = Stroke(3f, cap = StrokeCap.Round, join = StrokeJoin.Round))
                    }
                }
            }
        }
        if (label != null) ClText(label, Cl.Roles.bodySm.merge(androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = androidx.compose.ui.text.font.FontWeight(700))), if (checked) ClTone.Body else ClTone.Secondary, Modifier.weight(1f))
    }
}

/** `ClRadio` — 22 pt disc on a sheet; the 9 pt dot springs in. */
@Composable
fun ClRadio(selected: Boolean, onSelect: () -> Unit, label: String, modifier: Modifier = Modifier, description: String? = null, enabled: Boolean = true) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val interactions = remember { MutableInteractionSource() }
    val pressed = pressAmount(interactions)
    val dot by animateFloatAsState(if (selected) 1f else 0f, if (selected) clSpring() else tween(Cl.Timings.press.toInt()), label = "dot")
    Row(
        modifier.heightIn(min = Cl.Controls.minTouchTargetCompact.dp).alpha(if (enabled) 1f else 0.5f)
            .semantics { this.selected = selected }
            .clFocusRing(8.dp).clickable(interactions, null, enabled = enabled, role = Role.RadioButton) { onSelect() }
            .padding(vertical = Cl.Spacing.xs.dp),
        horizontalArrangement = Arrangement.spacedBy(11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(Cl.Geometry.Radio.box.dp)) {
            Box(Modifier.matchParentSize().offset(y = 2.dp).graphicsLayer { scaleX = 1f + pressed * 0.1f }.background(if (selected) clK.tokens.colorsLumeDeep else clK.tokens.colorsSink, CircleShape))
            Box(
                Modifier.matchParentSize().offset(y = (pressed * 2).dp)
                    .background(if (selected) clK.tokens.colorsLume else clK.tokens.colorsSurface, CircleShape)
                    .border(1.5.dp, if (selected) clK.tokens.colorsLume else clK.tokens.colorsBorder, CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(Cl.Geometry.Radio.dot.dp).graphicsLayer { scaleX = dot; scaleY = dot }.background(clK.tokens.colorsOnLume, CircleShape))
            }
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText(label, Cl.Roles.bodySm.merge(androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = androidx.compose.ui.text.font.FontWeight(700))), if (selected) ClTone.Body else ClTone.Secondary)
            if (description != null) ClText(description, Cl.Roles.caption, ClTone.Tertiary)
        }
    }
}

data class ClOption<T>(val value: T, val label: String, val count: Int? = null, val attention: Boolean = false)

@Composable
fun <T> ClRadioGroup(value: T, onChange: (T) -> Unit, options: List<ClOption<T>>, descriptions: Map<T, String> = emptyMap()) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        for (o in options) ClRadio(o.value == value, { onChange(o.value) }, o.label, description = descriptions[o.value])
    }
}

/**
 * `ClSegmented` — a surface track with a lume indicator that glides to the selection
 * (360 ms, mild overshoot). The first placement snaps; only a new selection animates.
 */
@Composable
fun <T> ClSegmented(value: T, onChange: (T) -> Unit, options: List<ClOption<T>>, modifier: Modifier = Modifier) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val layouts = remember { mutableStateMapOf<Int, Pair<Float, Float>>() }
    val density = LocalDensity.current
    val haptics = LocalHapticFeedback.current
    val selectedIndex = options.indexOfFirst { it.value == value }
    val target = layouts[selectedIndex]
    val left = remember { Animatable(-1f) }
    val width = remember { Animatable(0f) }
    LaunchedEffect(target) {
        if (target == null) return@LaunchedEffect
        val spec = tween<Float>(Cl.Timings.segmentIndicator.toInt(), easing = ClEase.segmentOvershoot)
        if (left.value < 0f) {
            left.snapTo(target.first); width.snapTo(target.second)
        } else {
            kotlinx.coroutines.coroutineScope {
                launch { left.animateTo(target.first, spec) }
                launch { width.animateTo(target.second, spec) }
            }
        }
    }
    val pad = Cl.Controls.Segment.padding.dp
    Box(
        modifier
            // usertest3: at a large font on a narrow phone the last segment ("Blocked") was clipped off;
            // the track now scrolls sideways when it is wider than the screen.
            .horizontalScroll(androidx.compose.foundation.rememberScrollState())
            .background(clK.tokens.colorsSurface, RoundedCornerShape(Cl.Controls.Segment.radius.dp))
            .border(Cl.Borders.hairlineWidth.dp, clK.tokens.colorsBorder, RoundedCornerShape(Cl.Controls.Segment.radius.dp))
            .padding(pad),
    ) {
        if (width.value > 0f) {
            Box(Modifier.matchParentSize()) {
                Box(
                    Modifier.offset(x = with(density) { left.value.toDp() })
                        .width(with(density) { width.value.toDp() })
                        .fillMaxHeight()
                        .background(clK.tokens.colorsLume, RoundedCornerShape(Cl.Controls.Segment.indicatorRadius.dp)),
                )
            }
        }
        Row {
            options.forEachIndexed { i, o ->
                val selected = i == selectedIndex
                Row(
                    Modifier
                        .onGloballyPositioned { layouts[i] = it.positionInParent().x to it.size.width.toFloat() }
                        .clip(RoundedCornerShape(Cl.Controls.Segment.indicatorRadius.dp))
                        .semantics { this.selected = selected }
                        .clFocusRing(10.dp).clickable(remember { MutableInteractionSource() }, null, role = Role.Tab) {
                            if (!selected) haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                            onChange(o.value)
                        }
                        .heightIn(min = (Cl.Controls.minTouchTargetCompact - Cl.Controls.Segment.padding * 2).dp)
                        .padding(horizontal = Cl.Spacing.lg.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    ClText(o.label, Cl.Roles.segment, if (selected) ClTone.OnAccent else ClTone.Secondary, maxLines = 1)
                    if (o.count != null) ClText("${o.count}", Cl.Roles.segment, if (selected) ClTone.OnAccent else if (o.attention) ClTone.Careful else ClTone.Tertiary, maxLines = 1)
                }
            }
        }
    }
}

enum class ClIconButtonVariant { Plain, Filled, Danger, Ok }

/** `ClIconButton` — the 44 pt hit square (`IconBtn`); scale ×0.9 on the spring while held. */
@Composable
fun ClIconButton(
    icon: ClIconData,
    onClick: () -> Unit,
    contentDescription: String,
    modifier: Modifier = Modifier,
    variant: ClIconButtonVariant = ClIconButtonVariant.Plain,
    active: Boolean = false,
    enabled: Boolean = true,
    tone: Color? = null,
    strokeWidth: Float = 2.2f,
) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val interactions = remember { MutableInteractionSource() }
    val held = pressAmount(interactions)
    val (bg, glyph0, border) = when {
        !enabled -> Triple(Color.Transparent, clK.tokens.colorsFaint, clK.tokens.colorsBorder)
        variant == ClIconButtonVariant.Filled -> Triple(clK.tokens.colorsLume, clK.tokens.colorsOnLume, null)
        variant == ClIconButtonVariant.Danger -> if (active) Triple(clK.tokens.colorsFlash, clK.tokens.colorsOnFlash, null) else Triple(clK.tokens.colorsFlashTint, clK.tokens.colorsFlash, null)
        variant == ClIconButtonVariant.Ok -> Triple(Cl.OkButton.cap, Cl.OkButton.on, null)
        else -> if (active) Triple(clK.tokens.colorsLumeTint, clK.tokens.colorsLume, null) else Triple(Color.Transparent, clK.tokens.colorsMuted, null)
    }
    val glyph = if (tone != null && enabled) tone else glyph0
    val shape = if (variant == ClIconButtonVariant.Plain) RoundedCornerShape(Cl.Geometry.IconButton.radius.dp) else CircleShape
    Box(
        modifier.size(Cl.Geometry.IconButton.size.dp)
            .graphicsLayer { scaleX = 1f - held * 0.1f; scaleY = scaleX }
            .background(bg, shape)
            .then(if (border != null) Modifier.border(Cl.Borders.hairlineWidth.dp, border, shape) else Modifier)
            .semantics { this.contentDescription = contentDescription }
            .clFocusRing(20.dp).clickable(interactions, null, enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { ClIcon(icon, 22.dp, glyph, strokeWidth) }
}
