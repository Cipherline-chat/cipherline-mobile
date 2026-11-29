package chat.cipherline.nativeapp.design

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver

// ── Ambient (decorative / indefinite) motion — the "nothing draws when nothing changes" rule ───────────
//
// An infinite animation asks for a new frame on every vsync for as long as it is composed. Our page
// stack keeps covered pages composed (a pushed thread sits on top of the Home pager) and the pager keeps
// its neighbours composed, so an `rememberInfiniteTransition` anywhere in there kept the whole window
// redrawing at 60 fps with the user doing nothing — a battery drain on a phone and a queue of frames
// in front of every touch.
//
// Rules for everything in this file's callers:
//   * decorative motion runs only while its page is the visible top page, the app is foreground and
//     Reduce Motion is off — otherwise it holds still (and asks for no frames);
//   * decorative motion is BOUNDED (a few cycles, then rests) — re-armed by coming back to the page;
//   * read the returned State inside a graphicsLayer / drawBehind lambda, never in composition.

/** Foreground state of the app window, owned by [PageStackHost] (one lifecycle observer, not one per animation). */
object AmbientGate {
    var foreground by mutableStateOf(true)
    /** Debug negative control (`setprop log.tag.CLPERFOLD DEBUG` before launch): the pre-fix behaviour — endless, even when covered. */
    val legacy: Boolean = chat.cipherline.nativeapp.core.ClLog.isLoggable("CLPERFOLD", chat.cipherline.nativeapp.core.ClLog.DEBUG)
}

/**
 * Whether the page this composable sits on may animate (not fully covered by another page).
 * `null` outside a page stack (gallery, previews): treated as visible.
 */
val LocalPageVisible = staticCompositionLocalOf<State<Boolean>?> { null }

/** Observes the lifecycle once and feeds [AmbientGate.foreground]. Called by [PageStackHost]. */
@Composable
internal fun TrackForeground() {
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        AmbientGate.foreground = owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)
        val obs = LifecycleEventObserver { _, _ -> AmbientGate.foreground = owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
}

/** True while decorative motion may run here. Flips are rare (page cover / background / Reduce Motion). */
@Composable
fun rememberAmbientActive(): Boolean {
    val reduce = LocalReduceMotion.current
    if (AmbientGate.legacy) return !reduce
    val visible = LocalPageVisible.current?.value ?: true
    return !reduce && visible && AmbientGate.foreground
}

/**
 * A 0..1 progress that loops ([reverse] = 0→1→0) up to [cycles] times while [rememberAmbientActive], then rests at 0.
 * Holds still (no frames requested) while inactive. Read `.value` in a draw/graphicsLayer lambda.
 */
@Composable
fun rememberAmbientLoop(durationMs: Int, easing: Easing = LinearEasing, reverse: Boolean = false, cycles: Int = Int.MAX_VALUE): State<Float> {
    val active = rememberAmbientActive()
    val p = remember { Animatable(0f) }
    LaunchedEffect(active) {
        if (!active) return@LaunchedEffect
        var n = 0
        while (n < (if (AmbientGate.legacy) Int.MAX_VALUE else cycles)) {
            p.animateTo(1f, tween(durationMs, easing = easing))
            if (reverse) p.animateTo(0f, tween(durationMs, easing = easing)) else p.snapTo(0f)
            n++
        }
        p.snapTo(0f)
    }
    return p.asState()
}
