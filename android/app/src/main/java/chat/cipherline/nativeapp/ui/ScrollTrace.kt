package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.core.ClLog as Log
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput

/**
 * Debug trace for the feed's scroll position. Silent unless enabled with
 * `adb shell setprop log.tag.CLSCROLL DEBUG`; scripts/dev/scroll-fling-test.sh reads it.
 *   `f i=<first index> o=<offset px> s=<0|1 scroll in progress> n=<item count> h=<first item px>`   per frame
 *   `prog <reason> i=… o=…`                                                       a programmatic move/insert
 */
/** Non-consuming: mirrors whether any finger is on the feed into [down] (Initial pass, so nothing can hide it). */
fun Modifier.trackFeedTouch(down: androidx.compose.runtime.MutableState<Boolean>): Modifier = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) {
            val e = awaitPointerEvent(PointerEventPass.Initial)
            down.value = e.changes.any { it.pressed }
        }
    }
}

fun Modifier.scrollTracePointers(): Modifier = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) {
            val e = awaitPointerEvent(PointerEventPass.Final)
            if (ScrollTrace.on()) {
                val c = e.changes.first()
                Log.d("CLSCROLL", "ptr ${e.type} n=${e.changes.size} y=${c.position.y.toInt()} pressed=${c.pressed} consumed=${c.isConsumed} prevPressed=${c.previousPressed}")
            }
        }
    }
}

object ScrollTrace {
    private const val TAG = "CLSCROLL"
    /** Negative control for the regression script: `setprop log.tag.CLSCROLLOLD DEBUG` restores the pre-fix auto-follow. */
    fun legacy() = Log.isLoggable("CLSCROLLOLD", Log.DEBUG)
    fun on() = Log.isLoggable(TAG, Log.DEBUG)

    fun prog(reason: String, st: LazyListState) {
        if (on()) Log.d(TAG, "prog $reason i=${st.firstVisibleItemIndex} o=${st.firstVisibleItemScrollOffset} s=${if (st.isScrollInProgress) 1 else 0}")
    }

    /** Drag start / stop / cancel from the feed's own interaction source ("drag cancel" mid-gesture = something stole it). */
    suspend fun watchDrags(st: LazyListState) {
        st.interactionSource.interactions.collect { if (on()) Log.d(TAG, "drag ${it::class.java.simpleName} i=${st.firstVisibleItemIndex} o=${st.firstVisibleItemScrollOffset}") }
    }

    /** Same for any other scroller (a grid in a sheet, whose window the root pointer trace cannot see). */
    suspend fun watchDrags(name: String, src: androidx.compose.foundation.interaction.InteractionSource) {
        src.interactions.collect { if (on()) Log.d(TAG, "drag[$name] ${it::class.java.simpleName}") }
    }

    suspend fun watch(st: LazyListState) {
        snapshotFlow { listOf(st.firstVisibleItemIndex, st.firstVisibleItemScrollOffset, if (st.isScrollInProgress) 1 else 0, st.layoutInfo.totalItemsCount, st.layoutInfo.visibleItemsInfo.firstOrNull()?.size ?: 0) }
            .collect { v -> if (on()) Log.d(TAG, "f i=${v[0]} o=${v[1]} s=${v[2]} n=${v[3]} h=${v[4]}") }
    }
}
