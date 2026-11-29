package chat.cipherline.nativeapp.design

import androidx.compose.foundation.MutatePriority
import androidx.compose.foundation.gestures.FlingBehavior
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.pager.PagerState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChangeIgnoreConsumed
import androidx.compose.ui.input.pointer.util.VelocityTracker
import kotlin.math.abs
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

/**
 * Direction lock for the page gestures (gestures-perf).
 *
 * The problem: Compose settles who owns a drag by "first scroller to cross its touch slop, CHILD FIRST". A vertical
 * list under a horizontal page swipe therefore wins every swipe that has a little downward drift, because its
 * vertical slop is crossed before (or in the same pointer event as) the parent's. The owner felt that as "swiping
 * sideways is touchy, it thinks I'm scrolling down".
 *
 * The fix is one object per page frame (see [LocalAxisGate]):
 *  1. [axisGate] watches the gesture on the INITIAL pass (before any child) and locks the axis once with [AxisRule],
 *     from the whole movement since the finger went down.
 *  2. If the lock is horizontal, someone registered as wanting that direction ([RegisterTaker]: swipe-back, swipe-to-open,
 *     the Home pager) and the gesture has ALREADY moved vertically past the slop (so a list would claim it in this very
 *     event), the gate consumes the pointer on the Initial pass: the list, seeing a consumed pointer, never claims, and
 *     the takers claim a [preempted] gesture although it arrives consumed.
 *  3. A gesture whose vertical movement is still under the slop at the decision is untouched: nobody has claimed it yet, so a
 *     horizontal child (carousel, slider, row drag) still wins it and, failing that, the takers do, exactly as before.
 *  A vertical or unwanted-direction gesture is never touched: the list scrolls as it always did.
 */
@Stable
class AxisGate {
    @Volatile var axis = DragAxis.Undecided
        internal set
    /** This horizontal gesture was taken from the lists on the Initial pass (see 2). Reset on the next finger down. */
    @Volatile var preempted = false
        internal set

    private val takers = java.util.concurrent.CopyOnWriteArrayList<(Int) -> Boolean>()
    internal fun wants(dir: Int) = takers.any { it(dir) }
    internal fun add(t: (Int) -> Boolean) { takers.add(t) }
    internal fun remove(t: (Int) -> Boolean) { takers.remove(t) }

    internal fun begin() { axis = DragAxis.Undecided; preempted = false }
}

val LocalAxisGate = compositionLocalOf<AxisGate?> { null }

/** Declares that something under this gate takes a sideways gesture in direction `dir` (+1 rightwards, -1 leftwards) right now. */
@androidx.compose.runtime.Composable
fun AxisGate.RegisterTaker(taker: (Int) -> Boolean) {
    val latest = androidx.compose.runtime.rememberUpdatedState(taker)
    androidx.compose.runtime.DisposableEffect(this) {
        val f: (Int) -> Boolean = { latest.value(it) }
        add(f)
        onDispose { remove(f) }
    }
}

/** Observes the gesture (Initial pass) and locks [gate]'s axis; consumes only to pre-empt a list (see [AxisGate]). Put it OUTSIDE the lists it governs. */
fun Modifier.axisGate(gate: AxisGate): Modifier = this
    .pointerInput(gate) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            gate.begin()
            val slop = viewConfiguration.touchSlop
            val tracker = AxisTracker(slop)
            var decided = false
            while (true) {
                val ev = awaitPointerEvent(PointerEventPass.Initial)
                if (ev.changes.count { it.pressed } > 1) { tracker.ignore(); gate.axis = DragAxis.Ignored; gate.preempted = false }
                val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                if (!ch.pressed) break
                if (gate.axis != DragAxis.Ignored) {
                    val d = ch.positionChangeIgnoreConsumed()
                    gate.axis = tracker.add(d.x, d.y)
                    if (gate.axis == DragAxis.Horizontal && !decided) {
                        decided = true
                        if (abs(tracker.dy) >= slop && gate.wants(if (tracker.dx > 0f) 1 else -1)) gate.preempted = true
                    }
                }
                if (gate.preempted) ch.consume()
            }
        }
    }

private sealed interface TakeoverEvent {
    class Delta(val px: Float) : TakeoverEvent
    class End(val velocityX: Float) : TakeoverEvent
}

/**
 * The Home pager's half of the lock. The pager's own drag still handles every gesture no list claimed; this only
 * takes over when the gate pre-empted a horizontal gesture from a list ([AxisGate.preempted]): it then drives the pager by hand
 * (follow the finger, then the pager's own fling), so a sideways swipe with a downward drift pages instead of scrolling.
 * [onActive] is true while this drives (the nav pill treats it as a drag).
 */
fun Modifier.pagerTakeover(pager: PagerState, fling: FlingBehavior, gate: AxisGate?, onActive: (Boolean) -> Unit): Modifier =
    if (gate == null) this else pointerInput(pager, gate) {
        coroutineScope {
            val scope = this
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                val vt = VelocityTracker()
                vt.addPosition(down.uptimeMillis, down.position)
                var total = 0f
                var channel: Channel<TakeoverEvent>? = null
                while (true) {
                    val ev = awaitPointerEvent()
                    val ch = ev.changes.firstOrNull { it.id == down.id }
                    val multi = ev.changes.count { it.pressed } > 1
                    if (ch == null || !ch.pressed || multi) {
                        channel?.let { c ->
                            var vx = 0f
                            if (ch != null && !multi) {
                                val dx = ch.positionChangeIgnoreConsumed().x
                                if (dx != 0f) c.trySend(TakeoverEvent.Delta(dx))
                                vt.addPosition(ch.uptimeMillis, ch.position)
                                vx = runCatching { vt.calculateVelocity().x }.getOrDefault(0f)
                            }
                            c.trySend(TakeoverEvent.End(vx))
                        }
                        break
                    }
                    val dx = ch.positionChangeIgnoreConsumed().x
                    total += dx
                    vt.addPosition(ch.uptimeMillis, ch.position)
                    val c = channel
                    if (c == null) {
                        if (gate.preempted && gate.axis == DragAxis.Horizontal && !pager.isScrollInProgress) {
                            val fresh = Channel<TakeoverEvent>(Channel.UNLIMITED)
                            channel = fresh
                            onActive(true)
                            fresh.trySend(TakeoverEvent.Delta(total))
                            scope.launch {
                                try {
                                    pager.scroll(MutatePriority.UserInput) {
                                        var velocity = 0f
                                        while (true) {
                                            when (val e = fresh.receive()) {
                                                is TakeoverEvent.Delta -> scrollBy(-e.px)
                                                is TakeoverEvent.End -> { velocity = e.velocityX; break }
                                            }
                                        }
                                        with(fling) { performFling(-velocity) }
                                    }
                                } finally { onActive(false) }
                            }
                            ch.consume()
                        }
                    } else {
                        c.trySend(TakeoverEvent.Delta(dx))
                        ch.consume()
                    }
                }
            }
        }
    }
