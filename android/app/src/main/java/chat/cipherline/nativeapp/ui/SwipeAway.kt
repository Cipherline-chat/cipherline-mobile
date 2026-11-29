package chat.cipherline.nativeapp.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.dismiss
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.foundation.layout.offset
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.roundToInt

/** True once a horizontal drag of [offsetPx] on a notice [widthPx] wide (at [densityPx] px per dp) should dismiss it. */
internal fun swipeAwayCommits(offsetPx: Float, widthPx: Float, densityPx: Float): Boolean {
    val threshold = minOf(widthPx * 0.3f, 120f * densityPx).coerceAtLeast(24f * densityPx)
    return abs(offsetPx) >= threshold
}

/**
 * The one way every transient notice (snackbar, toast, banner chip) goes away early: drag it sideways
 * (it follows the finger and fades; past ~30% of its width, or 120dp, it leaves), and TalkBack gets a
 * "Dismiss" action. Auto-dismiss timers stay the caller's. [key] resets the offset when a new notice replaces the old.
 * Reduce Motion: the drag still follows the finger, but the exit is instant (no fly-out).
 */
internal fun Modifier.swipeAwayNotice(onDismiss: () -> Unit, key: Any? = null): Modifier = composed {
    val still = LocalReduceMotion.current
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current.density
    val latest by rememberUpdatedState(onDismiss)
    val x = remember(key) { Animatable(0f) }
    var width by remember(key) { mutableFloatStateOf(0f) }
    this
        .semantics {
            dismiss { latest(); true }
            customActions = listOf(CustomAccessibilityAction("Dismiss") { latest(); true })
        }
        .pointerInput(key) {
            detectHorizontalDragGestures(
                onDragEnd = {
                    scope.launch {
                        if (swipeAwayCommits(x.value, width, density)) {
                            if (!still) x.animateTo(if (x.value < 0) -width else width, tween(140))
                            latest()
                        } else x.animateTo(0f, tween(if (still) 0 else 160))
                    }
                },
                onDragCancel = { scope.launch { x.animateTo(0f, tween(if (still) 0 else 160)) } },
            ) { change, dx -> change.consume(); scope.launch { x.snapTo(x.value + dx) } }
        }
        .onSizeChanged { width = it.width.toFloat() }
        .offset { IntOffset(x.value.roundToInt(), 0) }
        .graphicsLayer { alpha = if (width > 0f) (1f - abs(x.value) / width).coerceIn(0.25f, 1f) else 1f }
}
