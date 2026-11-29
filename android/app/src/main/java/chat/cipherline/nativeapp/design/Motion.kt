package chat.cipherline.nativeapp.design

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.IntOffset

// ── Small motion helpers shared by the screens (all honour LocalReduceMotion) ────────────────
// Everything here animates transform / alpha only, or uses the lazy-list placement animator,
// which moves already-measured items — nothing re-measures per frame.

/** List rows: inserts fade in, removals fade out, reorders glide (lazy lists only). */
@Composable
fun LazyItemScope.clAnimateItem(moves: Boolean = true): Modifier =
    if (LocalReduceMotion.current) Modifier.animateItem(fadeInSpec = null, placementSpec = null, fadeOutSpec = null)
    else Modifier.animateItem(
        fadeInSpec = tween(Cl.Timings.viewEnter.toInt(), easing = ClEase.decelerate),
        // `moves = false` (a big reshuffle) keeps the SAME modifier configuration with a snap: switching the spec
        // to null mid-flight left rows frozen at their old offsets (daily-fixes: the list stopped redrawing).
        placementSpec = if (moves) spring(dampingRatio = 1f, stiffness = Spring.StiffnessMediumLow, visibilityThreshold = IntOffset(1, 1)) else snap(),
        fadeOutSpec = tween(Cl.Timings.modalExit.toInt(), easing = ClEase.standard),
    )

/** A small pop the first time this element appears (reactions, badges, new chips). */
fun Modifier.popIn(from: Float = 0.6f, enabled: Boolean = true): Modifier = composed {
    val reduce = LocalReduceMotion.current
    val s = remember { Animatable(if (enabled && !reduce) from else 1f) }
    LaunchedEffect(Unit) { if (s.value < 1f) s.animateTo(1f, clSpring(Cl.Springs.Bouncy.stiffness, Cl.Springs.Bouncy.damping, Cl.Springs.Bouncy.mass)) }
    graphicsLayer { scaleX = s.value; scaleY = s.value; alpha = ((s.value - from) / (1f - from)).coerceIn(0f, 1f) }
}

/** Fades content in once (a decrypted image, a loaded page) — mount it when it is ready. */
fun Modifier.fadeInOnce(ms: Float = Cl.Timings.viewEnter): Modifier = composed {
    val reduce = LocalReduceMotion.current
    val a = remember { Animatable(if (reduce) 1f else 0f) }
    LaunchedEffect(Unit) { if (a.value < 1f) a.animateTo(1f, tween(ms.toInt(), easing = ClEase.decelerate)) }
    graphicsLayer { alpha = a.value }
}

/** A number that rolls: up when it grows, down when it shrinks (badge counts, reaction counts). */
@Composable
fun <T : Comparable<T>> ClRolling(value: T, modifier: Modifier = Modifier, content: @Composable (T) -> Unit) {
    if (LocalReduceMotion.current) { content(value); return }
    AnimatedContent(
        value, modifier,
        transitionSpec = {
            val up = targetState > initialState
            val d = Cl.Timings.viewEnter.toInt()
            (slideInVertically(tween(d, easing = ClEase.decelerate)) { h -> if (up) h / 2 else -h / 2 } + fadeIn(tween(d))) togetherWith
                (slideOutVertically(tween(d, easing = ClEase.decelerate)) { h -> if (up) -h / 2 else h / 2 } + fadeOut(tween(Cl.Timings.plainExit.toInt()))) using
                SizeTransform(clip = false)
        },
        label = "rolling",
    ) { content(it) }
}

/** Show / hide a section (typing line, banners, strips, collapsible groups) by growing it. */
@Composable
fun ClReveal(visible: Boolean, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val reduce = LocalReduceMotion.current
    AnimatedVisibility(
        visible, modifier,
        enter = if (reduce) EnterTransition.None else expandVertically(tween(Cl.Timings.viewEnter.toInt(), easing = ClEase.standard)) + fadeIn(tween(Cl.Timings.viewEnter.toInt())),
        exit = if (reduce) ExitTransition.None else shrinkVertically(tween(Cl.Timings.modalExit.toInt(), easing = ClEase.standard)) + fadeOut(tween(Cl.Timings.plainExit.toInt())),
        label = "reveal",
    ) { content() }
}

/** Overlays that are not pages (dialogs' cards, popovers, the ring page): scale + fade in. */
@Composable
fun ClPopover(visible: Boolean, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val reduce = LocalReduceMotion.current
    AnimatedVisibility(
        visible, modifier,
        enter = if (reduce) fadeIn(tween(Cl.Timings.plainExit.toInt())) else scaleIn(tween(Cl.Timings.menuIn.toInt(), easing = ClEase.decelerate), initialScale = 0.92f) + fadeIn(tween(Cl.Timings.menuIn.toInt())),
        exit = if (reduce) fadeOut(tween(Cl.Timings.plainExit.toInt())) else scaleOut(tween(Cl.Timings.menuOut.toInt()), targetScale = 0.96f) + fadeOut(tween(Cl.Timings.menuOut.toInt())),
        label = "popover",
    ) { content() }
}
