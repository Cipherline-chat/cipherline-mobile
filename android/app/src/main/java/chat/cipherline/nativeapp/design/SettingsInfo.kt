package chat.cipherline.nativeapp.design

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties

/**
 * The settings (i): a 48 dp button beside a row's title that opens a small anchored popover with the
 * one or two sentences the title cannot carry (a trade-off, a cost, something that leaves the phone).
 * Tap outside or Back closes it. TalkBack reads the button as "More about <title>".
 */
@Composable
fun SdInfoButton(about: String, text: String, modifier: Modifier = Modifier) {
    var open by remember { mutableStateOf(false) }
    // srv-settings #162: the glyph's box is 28 × 24 so it no longer inflates the title line beside it (it used to take a
    // 48 dp square, pushing titles apart and stacked controls down: "Sign out others", the camera picker, Scan). The
    // touch target is still ≥ 48 dp: Compose extends a small clickable's hit area to the minimum touch size.
    Box(
        modifier.padding(start = 4.dp).size(width = 28.dp, height = 24.dp)
            .clickable(remember { MutableInteractionSource() }, ripple(bounded = false, radius = 20.dp), role = Role.Button) { open = !open }
            .semantics { contentDescription = "More about $about"; role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        ClIcon(ClIcons.Info, 17.dp, if (open) Cl.Colors.lume else Cl.Colors.faint, strokeWidth = 2.2f)
        if (open) SdInfoPopover(text) { open = false }
    }
}

/** The same (i) glyph and size as [SdInfoButton] for an explanation that opens a sheet of its own ([onClick]). */
@Composable
fun SdInfoIcon(contentDescription: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier.padding(start = 4.dp).size(width = 28.dp, height = 24.dp)
            .clickable(remember { MutableInteractionSource() }, ripple(bounded = false, radius = 20.dp), role = Role.Button, onClick = onClick)
            .semantics { this.contentDescription = contentDescription; role = Role.Button },
        contentAlignment = Alignment.Center,
    ) { ClIcon(ClIcons.Info, 17.dp, Cl.Colors.faint, strokeWidth = 2.2f) }
}

private class BelowOrAbove(private val marginPx: Int, private val gapPx: Int, val onSide: (Boolean) -> Unit) : PopupPositionProvider {
    override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize): IntOffset {
        // Centre on the (i), clamp inside the window with a margin; below if it fits, else above.
        val x = (anchorBounds.center.x - popupContentSize.width / 2).coerceIn(marginPx, (windowSize.width - popupContentSize.width - marginPx).coerceAtLeast(marginPx))
        val below = anchorBounds.bottom - gapPx
        val fitsBelow = below + popupContentSize.height + marginPx * 4 <= windowSize.height
        onSide(fitsBelow)
        return IntOffset(x, if (fitsBelow) below else (anchorBounds.top + gapPx - popupContentSize.height).coerceAtLeast(marginPx))
    }
}

@Composable
private fun SdInfoPopover(text: String, onDismiss: () -> Unit) {
    val density = androidx.compose.ui.platform.LocalDensity.current
    val reduce = LocalReduceMotion.current
    var below by remember { mutableStateOf(true) }
    val provider = remember(density) { with(density) { BelowOrAbove(12.dp.roundToPx(), 6.dp.roundToPx()) { below = it } } }
    Popup(popupPositionProvider = provider, onDismissRequest = onDismiss, properties = PopupProperties(focusable = true, dismissOnBackPress = true, dismissOnClickOutside = true)) {
        val t = remember { Animatable(if (reduce) 1f else 0f) }
        LaunchedEffect(Unit) { if (t.value < 1f) t.animateTo(1f, tween(Cl.Timings.menuIn.toInt(), easing = ClEase.decelerate)) }
        val shape = RoundedCornerShape(14.dp)
        Column(
            Modifier
                .graphicsLayer {
                    alpha = t.value
                    val s = 0.92f + 0.08f * t.value; scaleX = s; scaleY = s
                    transformOrigin = TransformOrigin(0.5f, if (below) 0f else 1f)
                    translationY = (1f - t.value) * (if (below) -6f else 6f) * density.density
                }
                .widthIn(max = 300.dp)
                .shadow(16.dp, shape)
                .background(Cl.Colors.raise, shape)
                .border(1.dp, Cl.Colors.lume.copy(alpha = 0.35f), shape)
                .clickable(remember { MutableInteractionSource() }, null, onClick = onDismiss)
                .semantics { liveRegion = LiveRegionMode.Polite }
                .padding(horizontal = 14.dp, vertical = 12.dp),
        ) {
            ClText(text, Cl.Roles.bodySm, ClTone.Secondary)
        }
    }
}
