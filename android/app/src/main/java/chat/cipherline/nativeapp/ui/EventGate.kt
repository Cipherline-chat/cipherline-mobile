package chat.cipherline.nativeapp.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.LocalPageVisible
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.conflate
import uniffi.cl_ffi.EngineEventFfi

/**
 * Re-read something because an engine event says it changed, but only for a page that can be SEEN (perf-1).
 *
 * Every incoming message emits ConversationsChanged, and several always-composed pages (the Servers page and its rail under an open chat, the
 * pager neighbours) re-read their whole layout on each one: ~16 ms of IO and a recomposition per message, for a screen nobody is looking at.
 * Here events only mark the page dirty; [refresh] runs
 *  - at most ~3 times a second (`sample`), ending on the latest state,
 *  - never while this page is covered / off-screen (`LocalPageVisible`, design/Ambient.kt), and once, on the way back, if anything changed meanwhile.
 * Outside a page stack (`LocalPageVisible` null) the page counts as visible, i.e. the old behaviour minus the burst coalescing.
 */
@Composable
fun RefreshOnEventsWhileVisible(matches: (EngineEventFfi) -> Boolean, sampleMs: Long = 350, refresh: suspend () -> Unit) {
    val visible = LocalPageVisible.current
    // smooth-android: and nothing moving over / across it (a page sliding away, the Home pager mid-swipe): a refresh re-lays the whole pane.
    val settled = chat.cipherline.nativeapp.design.LocalPageSettled.current
    var dirty by remember { mutableIntStateOf(0) }
    // The caller's lambdas close over the current composition (the server on screen, ...): always call the latest, never the first.
    val matchesNow by rememberUpdatedState(matches)
    val refreshNow by rememberUpdatedState(refresh)
    LaunchedEffect(Unit) { Core.events.collect { if (matchesNow(it)) dirty++ } }
    LaunchedEffect(Unit) {
        var handled = 0
        // perf-2 (BATTERY): `Flow.sample` runs a fixed-period ticker for as long as it is collected: ~3 main-thread wake-ups a second per page that
        // uses this gate, idle or backgrounded (the battery lane measured exactly this on Home and fixed it there). conflate() + a trailing delay
        // is the same "at most ~3 refreshes a second, always ending on the latest state" with ZERO wake-ups while nothing is dirty.
        snapshotFlow { if (visible?.value != false && settled?.value != false) dirty else -1 }.conflate().filter { it > handled }.collect { handled = it; refreshNow(); delay(sampleMs) }
    }
}
