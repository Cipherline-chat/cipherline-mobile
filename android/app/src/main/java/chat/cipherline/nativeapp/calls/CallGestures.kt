package chat.cipherline.nativeapp.calls

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitVerticalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.verticalDrag
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/*
 * calls-3 (owner, real phone: "still can't swipe down to minimise the call"). Root cause: calls-ux-2's swipe (L8) listened on the
 * HEADER only — the strip with the call name, ~56 dp under the status bar. Everything below it (the video grid, a focused picture,
 * the people list of a voice call) had no swipe at all, and the header's own taps (title → stats, people pill) cover most of its
 * width. On the emulator it was "verified" with `adb input swipe` started exactly on the header; a thumb on a real phone swipes
 * the middle of the screen. It also needed ~120 dp of slow travel — a quick flick, how people actually dismiss, never counted.
 *
 * Now: a downward swipe ANYWHERE on the call page minimises — on plain content through a pointer detector that runs after the
 * children (it never steals a tap, a long-press, a sideways pager swipe or the self-view drag: anything a child consumed cancels it),
 * and on scrolling content (the people list, a scrolling filmstrip grid) through nested scroll, so a list scrolls first and only a
 * pull past its top moves the page. A flick counts: ≥ 700 dp/s after ≥ 20 dp, or a slow pull past 80 dp.
 */

/** Pure decision (unit-tested): does releasing a pull of [pulledPx] at [velocityPxPerS] minimise? */
fun pullMinimises(pulledPx: Float, velocityPxPerS: Float, thresholdPx: Float, flingPxPerS: Float, flingMinPx: Float): Boolean =
    pulledPx >= thresholdPx || (velocityPxPerS >= flingPxPerS && pulledPx >= flingMinPx)

class PullToMinimizeState internal constructor(
    private val scope: CoroutineScope,
    private val thresholdPx: Float,
    private val flingPxPerS: Float,
    private val flingMinPx: Float,
    private val reduceMotion: () -> Boolean,
    private val onMinimize: () -> Unit,
) {
    /** How far the page follows the finger (px, ≥ 0). */
    val offset = Animatable(0f)
    private var raw = 0f

    private var startedAt = 0L
    fun dragBy(dy: Float) {
        if (raw == 0f && dy > 0f) startedAt = android.os.SystemClock.uptimeMillis()
        raw = (raw + dy).coerceAtLeast(0f)
        val v = raw
        scope.launch { offset.snapTo(v) }
    }

    fun release(reportedVelocityY: Float) {
        val v = raw
        raw = 0f
        // A short fast flick can reach us with too few move events for any velocity tracker (the list's own, or ours): then the
        // pull's average speed stands in. A slow pull's average is low, so it never turns a slow drag into a flick.
        val dt = android.os.SystemClock.uptimeMillis() - startedAt
        val velocityY = if (reportedVelocityY > 0f || dt <= 0) reportedVelocityY else v * 1000f / dt
        if (CallRx.log) chat.cipherline.nativeapp.core.ClLog.i("CallGestures", "pull release ${v.toInt()}px at ${velocityY.toInt()}px/s (reported ${reportedVelocityY.toInt()}) (threshold ${thresholdPx.toInt()}px, flick ${flingPxPerS.toInt()}px/s)")
        if (pullMinimises(v, velocityY, thresholdPx, flingPxPerS, flingMinPx)) { onMinimize(); scope.launch { offset.snapTo(0f) } }
        else scope.launch { if (reduceMotion()) offset.snapTo(0f) else offset.animateTo(0f, tween(Cl.Timings.viewEnter.toInt())) }
    }

    /** Scrolling children (people list, grids): the page moves only with what they could not scroll (a pull past their top). */
    val connection = object : NestedScrollConnection {
        override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
            if (source == NestedScrollSource.UserInput && raw > 0f && available.y < 0f) { val c = maxOf(available.y, -raw); dragBy(c); return Offset(0f, c) }
            return Offset.Zero
        }
        override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
            if (source == NestedScrollSource.UserInput && available.y > 0f) { dragBy(available.y); return Offset(0f, available.y) }
            return Offset.Zero
        }
        override suspend fun onPreFling(available: Velocity): Velocity {
            if (raw > 0f) { release(available.y); return available }
            return Velocity.Zero
        }
    }
}

@Composable
fun rememberPullToMinimize(onMinimize: (() -> Unit)?): PullToMinimizeState? {
    if (onMinimize == null) return null
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    val reduce = rememberUpdatedState(chat.cipherline.nativeapp.design.LocalReduceMotion.current)
    val cb = rememberUpdatedState(onMinimize)
    return remember(density) {
        with(density) { PullToMinimizeState(scope, 80.dp.toPx(), 700.dp.toPx(), 20.dp.toPx(), { reduce.value }, { cb.value() }) }
    }
}

/** The whole call page listens; children keep every gesture they claim. */
fun Modifier.pullToMinimize(s: PullToMinimizeState?): Modifier = if (s == null) this else this.nestedScroll(s.connection).pointerInput(s) {
    val vt = VelocityTracker()
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false)
        vt.resetTracking(); vt.addPosition(down.uptimeMillis, down.position)
        // Only a DOWNWARD drag starts it (an upward one is left alone, not consumed); a child that consumed the move wins.
        val start = awaitVerticalTouchSlopOrCancellation(down.id) { ch, over -> if (over > 0f) { ch.consume(); s.dragBy(over) } } ?: return@awaitEachGesture
        vt.addPosition(start.uptimeMillis, start.position)
        var travelled = 0f
        val ended = verticalDrag(start.id) { ch -> vt.addPosition(ch.uptimeMillis, ch.position); val dy = ch.positionChange().y; travelled += dy; s.dragBy(dy); ch.consume() }
        // A short, fast flick may carry only two or three move events (too few for the tracker): fall back to the average speed.
        val dt = (currentEvent.changes.firstOrNull()?.uptimeMillis ?: start.uptimeMillis) - down.uptimeMillis
        val avg = if (dt > 0) (start.position.y - down.position.y + travelled) * 1000f / dt else 0f
        s.release(if (ended) maxOf(vt.calculateVelocity().y, avg) else 0f)
    }
}
