package chat.cipherline.nativeapp.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsIgnoringVisibility
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.launch
import kotlin.math.abs

/**
 * Full-screen viewer for media that is not a stored attachment (a linked image, a KLIPY GIF):
 * desktop opens ImageLightbox on click and shows a bookmark to favourite a GIF. `favourite` null =
 * no bookmark (not a GIF / not favouritable). Tap outside or swipe down closes.
 */
@Composable
fun MediaLightbox(onClose: () -> Unit, favourite: Boolean?, onFavourite: () -> Unit, content: @Composable () -> Unit) {
    ImmersiveViewer(onClose = onClose, title = null, aspect = null, actions = {
        if (favourite != null) ClButton(null, onFavourite, variant = ClButtonVariant.Ghost, icon = ClIcons.Star, iconOnly = true, contentDescription = if (favourite) "Remove from favorites" else "Add to favorites")
    }) { _ -> content() }
}

/** Zoom / pan state the viewer hands its content (graphicsLayer it with [scale] and [pan]). */
class ViewerTransform { var scale by mutableFloatStateOf(1f); var pan by mutableStateOf(Offset.Zero) }

/**
 * The house immersive media viewer (desktop ImageLightbox, made a phone viewer — ux-polish #3):
 * an OPAQUE black stage (nothing of the chat shows through), dark system bars that leave with the
 * chrome on a tap, Close at the start and [actions] at the end of a top bar on a scrim, pinch to
 * zoom (1–6×) with the pan clamped to the picture, double-tap to zoom in / out, a one-finger swipe
 * down (or up) at 1× to dismiss with the stage fading as it goes, Back closes.
 * [aspect] = the content's width / height when it fills the stage with ContentScale.Fit; it enables
 * zoom and tells a tap ON the picture (toggles the chrome) from a tap beside it (closes, as desktop).
 * Null = not zoomable, any tap closes. Reduce Motion: no settle, no glide.
 */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
fun ImmersiveViewer(
    onClose: () -> Unit,
    title: String?,
    aspect: Float?,
    actions: @Composable RowScope.() -> Unit,
    content: @Composable (ViewerTransform) -> Unit,
) {
    val reduce = LocalReduceMotion.current
    val scope = rememberCoroutineScope()
    val enter = remember { Animatable(if (reduce) 1f else 0f) }
    LaunchedEffect(Unit) { enter.animateTo(1f, tween(Cl.Timings.viewEnter.toInt(), easing = chat.cipherline.nativeapp.design.ClEase.decelerate)) }
    var closing by remember { mutableStateOf(false) }
    var dragY by remember { mutableFloatStateOf(0f) }   // swipe-to-dismiss offset, px
    val t = remember { ViewerTransform() }
    var chrome by remember { mutableStateOf(true) }
    fun close() {
        if (closing) return
        closing = true
        scope.launch { if (!reduce) enter.animateTo(0f, tween(Cl.Timings.modalExit.toInt())); onClose() }
    }
    Dialog(onDismissRequest = { close() }, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        val view = LocalView.current
        val window = (view.parent as? DialogWindowProvider)?.window
        // Dark, edge-to-edge bars; they leave with the chrome (a swipe from an edge shows them for a moment).
        DisposableEffect(window, chrome) {
            if (window != null) {
                window.setDimAmount(0f)
                WindowCompat.setDecorFitsSystemWindows(window, false)
                val c = WindowInsetsControllerCompat(window, view)
                c.isAppearanceLightStatusBars = false; c.isAppearanceLightNavigationBars = false
                c.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                if (chrome) c.show(WindowInsetsCompat.Type.systemBars()) else c.hide(WindowInsetsCompat.Type.systemBars())
            }
            onDispose {}
        }
        val slop = LocalViewConfiguration.current.touchSlop
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val w = constraints.maxWidth.toFloat(); val h = constraints.maxHeight.toFloat()
            // The fitted picture's size on the stage (ContentScale.Fit), for the pan clamp and the tap test.
            val fit = aspect?.takeIf { it > 0f && w > 0f && h > 0f }?.let { a -> if (w / h > a) Offset(h * a, h) else Offset(w, w / a) }
            fun clamp(p: Offset, s: Float): Offset {
                val f = fit ?: return Offset.Zero
                val mx = ((f.x * s - w) / 2f).coerceAtLeast(0f); val my = ((f.y * s - h) / 2f).coerceAtLeast(0f)
                return Offset(p.x.coerceIn(-mx, mx), p.y.coerceIn(-my, my))
            }
            fun zoomTo(target: Float, at: Offset?) {
                val from = t.scale; val fromPan = t.pan
                // Zoom toward the tapped point: it stays under the finger.
                val toPan = if (target == 1f || at == null) Offset.Zero else clamp((Offset(w / 2f, h / 2f) - at) * (target - 1f), target)
                if (reduce) { t.scale = target; t.pan = toPan; return }
                scope.launch {
                    androidx.compose.animation.core.animate(0f, 1f, animationSpec = chat.cipherline.nativeapp.design.clSpring(Cl.Springs.Snappy.stiffness, 26f)) { v, _ ->
                        t.scale = from + (target - from) * v; t.pan = fromPan + (toPan - fromPan) * v
                    }
                }
            }
            val progress = (abs(dragY) / (h / 3f)).coerceIn(0f, 1f)
            Box(
                Modifier.fillMaxSize()
                    .graphicsLayer { alpha = enter.value.coerceIn(0f, 1f) * (1f - 0.7f * progress) }
                    .background(Color.Black),
            )
            Box(
                Modifier.fillMaxSize()
                    .pointerInput(fit) {
                        detectTapGestures(
                            onTap = { p ->
                                val f = fit
                                val onPicture = f != null && abs(p.x - w / 2f - t.pan.x) <= f.x * t.scale / 2f && abs(p.y - h / 2f - t.pan.y) <= f.y * t.scale / 2f
                                if (onPicture) chrome = !chrome else close()
                            },
                            onDoubleTap = if (fit != null) { p -> if (t.scale > 1f) zoomTo(1f, null) else zoomTo(2.5f, p) } else null,
                        )
                    }
                    .pointerInput(fit) {
                        awaitEachGesture {
                            awaitFirstDown(requireUnconsumed = false)
                            var moved = 0f; var dragging = false; var multi = false
                            while (true) {
                                val ev = awaitPointerEvent()
                                val down = ev.changes.count { it.pressed }
                                if (down == 0) break
                                if (down >= 2 && fit != null) {
                                    multi = true
                                    val s = (t.scale * ev.calculateZoom()).coerceIn(1f, 6f)
                                    t.scale = s; t.pan = clamp(t.pan + ev.calculatePan(), s)
                                    ev.changes.forEach { it.consume() }
                                } else if (down == 1 && !multi) {
                                    val d = ev.changes.first { it.pressed }.positionChange()
                                    moved += abs(d.x) + abs(d.y)
                                    if (!dragging && moved > slop) dragging = true
                                    if (dragging) {
                                        if (t.scale > 1f) t.pan = clamp(t.pan + d, t.scale)
                                        else dragY += d.y
                                        ev.changes.forEach { it.consume() }
                                    }
                                }
                            }
                            if (t.scale <= 1f && dragY != 0f) {
                                if (abs(dragY) > h / 6f) close()
                                else if (reduce) dragY = 0f
                                else { val from = dragY; scope.launch { androidx.compose.animation.core.animate(from, 0f, animationSpec = tween(200)) { v, _ -> dragY = v } } }
                            }
                        }
                    },
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    Modifier.fillMaxSize().graphicsLayer {
                        val e = 0.92f + 0.08f * enter.value
                        translationY = dragY
                        val shrink = 1f - 0.15f * progress
                        scaleX = e * shrink; scaleY = e * shrink
                        alpha = enter.value.coerceIn(0f, 1f)
                    },
                    contentAlignment = Alignment.Center,
                ) { content(t) }
            }
            // The chrome: Close first, the name, then the actions; on a scrim so light photos keep them
            // readable. Insets ignore bar visibility, so it never jumps when the bars come and go.
            if (chrome && !closing) {
                Row(
                    Modifier.fillMaxWidth().align(Alignment.TopCenter)
                        .graphicsLayer { alpha = enter.value.coerceIn(0f, 1f) * (1f - progress) }
                        .background(Brush.verticalGradient(listOf(Color.Black.copy(alpha = 0.7f), Color.Transparent)))
                        .windowInsetsPadding(WindowInsets.systemBarsIgnoringVisibility.union(WindowInsets.displayCutout).only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
                        .padding(start = 8.dp, end = 8.dp, top = 4.dp, bottom = 16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    ClButton(null, { close() }, variant = ClButtonVariant.Ghost, icon = ClIcons.Close, iconOnly = true, contentDescription = "Close")
                    Box(Modifier.weight(1f).padding(horizontal = 4.dp)) {
                        if (title != null) ClText(title, Cl.Roles.rowTitle, color = Color.White, maxLines = 1)
                    }
                    actions()
                }
            }
        }
    }
}
