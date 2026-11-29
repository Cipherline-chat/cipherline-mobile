package chat.cipherline.nativeapp.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.dismiss
import kotlin.math.abs
import kotlin.math.roundToInt
import androidx.compose.foundation.layout.offset
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.KeyWaitPaneFfi

// SRV-089: desktop's whole-pane "Getting this channel's keys" (ChannelKeyWait.tsx +
// useChannelKeyWait.ts + channelKeyWait.ts). The lifecycle, stages (from REAL signals only), give-up
// and its memory live in the core (cl-sync key_wait_pane.rs); this file only draws them.
// A channel whose on-screen rows need a key this phone does not hold yet shows this view instead of
// a feed of "Couldn't decrypt" pills on every open; a wait nobody answers hands over to the feed
// with ONE banner (and the placeholders collapsed into one row).

/**
 * The pane's current state for a server channel (null for a DM / group). Opens a fresh lifecycle
 * per channel visit, then re-reads on change events and on the core's own poll hint.
 * [loading]: the channel's first history fetch is still running.
 */
@Composable
fun rememberKeyWaitPane(channelId: String, isChannel: Boolean, loading: Boolean): KeyWaitPaneFfi? {
    var view by remember(channelId) { mutableStateOf<KeyWaitPaneFfi?>(null) }
    if (!isChannel) return null
    val reduce = LocalReduceMotion.current
    var nudge by remember(channelId) { mutableStateOf(0) }
    LaunchedEffect(channelId) {
        withContext(Dispatchers.IO) { Core.engine.keyWaitPaneOpen(channelId) }
        Core.events.collect { e ->
            if ((e is EngineEventFfi.MessagesChanged && channelId in e.conversationIds) || (e is EngineEventFfi.ChannelKeysChanged && channelId in e.channelIds)) nudge++
        }
    }
    // battery-3: WhileStarted: a pane left open when the app goes to the background used to poll the core every 1-5 s for as long as the process lived.
    WhileStarted(listOf(channelId, loading, reduce, nudge)) {
        while (true) {
            val v = withContext(Dispatchers.IO) { Core.engine.keyWaitPaneView(channelId, loading, reduce) }
            view = v
            delay((v.pollMs ?: 5_000u).toLong())
        }
    }
    return view
}

/** The staged key-loading layer over the feed (desktop `ChannelKeyWait`). */
@Composable
fun ChannelKeyWaitLayer(v: KeyWaitPaneFfi, modifier: Modifier = Modifier) {
    val reduce = LocalReduceMotion.current
    val exiting = v.phase == "exiting"
    val steps = listOf("asking", "asked", "received", "building")
    val at = if (v.stage == "stalled") 1 else steps.indexOf(v.stage).coerceAtLeast(0)
    // perf-2 (BATTERY): the pulse used to be read in composition (`.value`), so the whole layer RECOMPOSED every frame, and it kept running when the
    // stage is "stalled" (where the icon is a flat 0.7 and the pulse is not shown at all): measured ~47 frames/s and 20 % of a core for as long as a
    // channel sat in "waiting for keys". Now it exists only while it is visible, and is read in the graphics layer (redraw only, no recomposition).
    val stalled = v.stage == "stalled"
    val pulse: androidx.compose.runtime.State<Float>? = if (reduce || stalled) null else {
        val t = rememberInfiniteTransition(label = "keywait")
        t.animateFloat(0.55f, 1f, infiniteRepeatable(tween(1100), RepeatMode.Reverse), label = "pulse")
    }
    Box(modifier.fillMaxSize().background(Cl.Colors.abyss).alpha(if (exiting) 0.6f else 1f).semantics { liveRegion = LiveRegionMode.Polite }, contentAlignment = Alignment.Center) {
        Column(Modifier.padding(horizontal = 32.dp).widthIn(max = 340.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Box(
                Modifier.size(64.dp).graphicsLayer { alpha = if (stalled) 0.7f else (pulse?.value ?: 1f) }.background(Cl.Colors.lume.copy(alpha = 0.10f), CircleShape).border(1.dp, Cl.Colors.lume.copy(alpha = 0.30f), CircleShape),
                contentAlignment = Alignment.Center,
            ) { ClIcon(if (v.stage == "received" || v.stage == "building") ClIcons.Check else ClIcons.Lock, 26.dp, Cl.Colors.lume) }
            ClText(v.title, Cl.Roles.bodyStrong, align = TextAlign.Center)
            ClText(v.detail, Cl.Roles.caption, ClTone.Secondary, align = TextAlign.Center)
            // Four real steps: asked → request sent → keys received → building. Filled up to the
            // current one; "stalled" holds at step two (nothing arrived).
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(top = 4.dp)) {
                steps.forEachIndexed { i, _ ->
                    Box(Modifier.size(width = 28.dp, height = 4.dp).background(if (i <= at) Cl.Colors.lume.copy(alpha = if (i == at) 0.95f else 0.5f) else Cl.Colors.border, RoundedCornerShape(2.dp)))
                }
            }
        }
    }
}

/**
 * The ONE banner over the feed once a wait has gone unanswered (desktop `ChannelKeyWaitBanner`). It can be swiped away (either way) or
 * dismissed from TalkBack's actions; [onDismiss] hides it for the current wait only (the caller re-arms it when the banner goes away
 * or a new wait episode starts). It never covers more than its own height and never blocks reading.
 */
@Composable
fun ChannelKeyWaitBanner(v: KeyWaitPaneFfi, serverId: String, channelId: String, modifier: Modifier = Modifier, onDismiss: () -> Unit = {}) {
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var asked by remember(channelId) { mutableStateOf(false) }
    val shape = RoundedCornerShape(14.dp)
    val offset = remember { Animatable(0f) }
    val threshold = with(LocalDensity.current) { 96.dp.toPx() }
    val dismissLabel = "Dismiss"
    Row(
        modifier.fillMaxWidth().offset { androidx.compose.ui.unit.IntOffset(offset.value.roundToInt(), 0) }
            .alpha((1f - abs(offset.value) / (threshold * 3f)).coerceIn(0.2f, 1f))
            .pointerInput(Unit) {
                detectHorizontalDragGestures(
                    onDragEnd = { scope.launch { if (abs(offset.value) >= threshold) { offset.animateTo(if (offset.value > 0) size.width.toFloat() else -size.width.toFloat(), tween(140)); onDismiss() } else offset.animateTo(0f, tween(140)) } },
                    onDragCancel = { scope.launch { offset.animateTo(0f, tween(140)) } },
                ) { change, dx -> change.consume(); scope.launch { offset.snapTo(offset.value + dx) } }
            }
            .padding(horizontal = 10.dp, vertical = 8.dp).background(Cl.Colors.raise, shape).border(1.dp, Cl.Colors.border, shape).padding(12.dp)
            .semantics {
                liveRegion = LiveRegionMode.Polite
                dismiss { onDismiss(); true }
                customActions = listOf(CustomAccessibilityAction(dismissLabel) { onDismiss(); true })
            },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(Modifier.size(28.dp).background(Cl.Colors.lume.copy(alpha = 0.12f), CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Lock, 14.dp, Cl.Colors.lume) }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText(v.bannerTitle, Cl.Roles.bodyStrong)
            ClText(v.bannerDetail, Cl.Roles.caption, ClTone.Secondary)
        }
        ClButton(if (asked) v.bannerRetried else v.bannerRetry, {
            asked = true
            scope.launch {
                withContext(Dispatchers.IO) { runCatching { Core.engine.retryChannelKeys(serverId, channelId) } }
                // The request is filed at once; a second tap could only be refused by the API's bucket.
                delay(8_000); asked = false
            }
        }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !asked)
    }
}
