package chat.cipherline.nativeapp.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.delay
import uniffi.cl_ffi.BackOnlineStateFfi

/**
 * Desktop OfflineScreen + BackOnlineHost, in a mobile form. A phone drops its connection all the time
 * and every chat is still readable from the local store, so a full-screen blocker (desktop) would be the
 * wrong call here: instead a slim "You're offline" strip stays under the status bar for as long as the
 * socket is down (it reconnects by itself), and after an outage of 2 minutes or more a small
 * "Back online" note says how long it was (core `back_online_step`: same 2 min / 10 min rules as desktop).
 * A server kill switch (close 4503) is NOT offline: the suspended screen owns that.
 */
@Stable
internal class ConnectivityState {
    var offline by mutableStateOf(false)
    var note by mutableStateOf<String?>(null)
    /** A "Back online" note that is due (the outage's length); shown a beat later if the socket is still up. */
    var pendingMs by mutableStateOf<Long?>(null)
    fun dismissNote() { note = null }
}

/**
 * conv-state: the note used to be shown and cleared INSIDE the one effect keyed on the connection state, so a flap
 * (Open → Reconnecting → Open) that landed in the 4.5 s the note was up cancelled that effect before `note = null`
 * ran and the toast stayed on screen forever (owner, production build). The three jobs are now separate effects: the
 * tracker step (never suspends, so it cannot be cancelled half way), the beat before showing, and the dismissal timer
 * (keyed on the note itself, so only a new note restarts it).
 */
@Composable
internal fun rememberConnectivity(signedIn: Boolean, suspended: Boolean): ConnectivityState {
    val state = remember { ConnectivityState() }
    val conn by Core.connection.collectAsState()
    // Only a socket that is waiting to redial is "offline"; Connecting at boot, Paused (app in the background) and
    // Stopped are not an outage.
    val down = conn.startsWith("Reconnecting")
    val up = conn == "Open"
    var tracker by remember { mutableStateOf(BackOnlineStateFfi(null, null)) }
    LaunchedEffect(conn, signedIn, suspended) {
        if (!signedIn) { state.offline = false; state.note = null; state.pendingMs = null; tracker = BackOnlineStateFfi(null, null); return@LaunchedEffect }
        if (!down && !up) return@LaunchedEffect
        state.offline = down && !suspended
        // Offline again: a note that is still up is stale (never both the strip and "Back online").
        if (down) { state.note = null; state.pendingMs = null }
        val step = uniffi.cl_ffi.backOnlineStep(tracker, up, System.currentTimeMillis())
        tracker = step.state
        step.showAfterMs?.let { state.pendingMs = it }
    }
    LaunchedEffect(state.pendingMs) {
        val ms = state.pendingMs ?: return@LaunchedEffect
        delay(1500)          // a beat after the return, and only if it is still up then
        if (Core.connection.value == "Open") state.note = "You were offline for ${uniffi.cl_ffi.formatOutage(ms)}."
        state.pendingMs = null
    }
    LaunchedEffect(state.note) {
        if (state.note == null) return@LaunchedEffect
        delay(4500)
        state.note = null
    }
    return state
}

@Composable
internal fun OfflineStrip() {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().background(Cl.Colors.abyss).statusBarsPadding().padding(horizontal = 10.dp, vertical = 6.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
    ) {
        Row(
            Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.flash.copy(alpha = 0.5f), shape).padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ClIcon(ClIcons.Signal, 16.dp, Cl.Colors.flash)
            ClText("You’re offline", Cl.Roles.rowTitle, ClTone.Body)
            ClText("Reconnecting automatically", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
        }
    }
}

@Composable
internal fun BackOnlineToast(note: String?, modifier: Modifier = Modifier, onDismiss: () -> Unit = {}) {
    var last by remember { mutableStateOf("") }
    if (note != null) last = note
    Box(modifier.fillMaxWidth().statusBarsPadding().padding(top = 8.dp, start = 16.dp, end = 16.dp), contentAlignment = Alignment.TopCenter) {
        AnimatedVisibility(note != null, enter = fadeIn() + slideInVertically { -it / 2 }, exit = fadeOut() + slideOutVertically { -it / 2 }) {
            val shape = RoundedCornerShape(14.dp)
            Row(
                Modifier.swipeAwayNotice(onDismiss).background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.ok.copy(alpha = 0.5f), shape)
                    // Tap or swipe it away.
                    .pointerInput(Unit) { detectVerticalDragGestures { _, d -> if (d < -6f) onDismiss() } }
                    .clickable { onDismiss() }
                    .padding(horizontal = 14.dp, vertical = 10.dp)
                    .semantics { liveRegion = LiveRegionMode.Polite },
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                ClIcon(ClIcons.Success, 18.dp, Cl.Colors.ok)
                androidx.compose.foundation.layout.Column {
                    ClText("Back online", Cl.Roles.rowTitle)
                    ClText(last, Cl.Roles.caption, ClTone.Secondary)
                }
            }
        }
    }
}
