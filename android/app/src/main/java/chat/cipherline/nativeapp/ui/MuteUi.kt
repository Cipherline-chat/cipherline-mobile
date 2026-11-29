package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.A11y
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.MuteViewFfi

// TIMED MUTE (desktop channelMute.ts + muteMenu.tsx). The core owns the record, the cascade and the expiry; this file only
// draws it: the "Mute <noun>" row -> duration sheet, "Unmute" + "Muted until 3:45 PM" when muted, and the per-server view
// the lists dim from. A lapse is re-announced by the core as a ServersChanged event, so what is on screen follows at once.

internal object MuteUi {
    /** Bumped on every ServersChanged (a mute set / cleared / lapsed): everything below re-reads. */
    var tick by mutableIntStateOf(0)
        private set
    fun bump() { tick++ }
}

/** One server's mute state for the lists (null until the first read). */
internal val LocalMuteView = compositionLocalOf<MuteViewFfi?> { null }

/** Reads the server's [MuteViewFfi] off the main thread and re-reads it on every change; the lists below dim from it. */
@Composable
internal fun ProvideMuteView(serverId: String, content: @Composable () -> Unit) {
    val tick = MuteUi.tick
    var view by remember(serverId) { mutableStateOf<MuteViewFfi?>(null) }
    LaunchedEffect(serverId) { Core.events.collect { if (it is EngineEventFfi.ServersChanged) MuteUi.bump() } }
    LaunchedEffect(serverId, tick) { view = withContext(Dispatchers.IO) { runCatching { Core.engine.muteView(serverId) }.getOrNull() } ?: view }
    CompositionLocalProvider(LocalMuteView provides view, content = content)
}

/** "Muted until 3:45 PM" (same day), "Muted until Sat 3:45 PM" (later day), "Muted until you turn it back on" — desktop `mutedHint`; times follow the Time format setting. */
internal fun muteHint(untilMs: Long?, nowMs: Long = System.currentTimeMillis()): String =
    muteHintText(untilMs, nowMs, java.time.ZoneId.systemDefault(), { A11y.clockText(it) }, { java.time.format.DateTimeFormatter.ofPattern("EEE", java.util.Locale.getDefault()).format(it) })

/** The small bell-off glyph on a muted row (desktop `MutedGlyph`), labelled for screen readers. */
@Composable
internal fun MutedGlyph(size: Int = 14) {
    ClIcon(ClIcons.BellOff, size.dp, Cl.Colors.faint, modifier = Modifier.size(size.dp).semantics { contentDescription = "muted" })
}

/** One row of a mute menu: icon, label, enabled, tap. Each menu draws it in its own style. */
internal typealias MuteRowDraw = @Composable (chat.cipherline.nativeapp.design.ClIconData, String, Boolean, () -> Unit) -> Unit

/**
 * The mute rows of a context menu (desktop `buildMuteItems`): not muted -> "Mute <noun>" opening the durations; muted ->
 * "Unmute <noun>" and a disabled "Muted until …" row. [noun] is desktop's: Channel, Category, Sub-category, Server.
 */
@Composable
internal fun MuteRowsCore(id: String, noun: String, onChanged: () -> Unit = {}, draw: MuteRowDraw) {
    val tick = MuteUi.tick
    var local by remember(id) { mutableIntStateOf(0) }
    val rec = rememberIoKeyed(id, tick, local) { Core.engine.muteRec(id)?.let { it.untilMs to true } ?: (null to false) }
    var pick by remember(id) { mutableStateOf(false) }
    val muted = rec?.second == true
    if (pick) MuteDurationSheet(noun, id, onDismiss = { pick = false }, onDone = { local++; onChanged() })
    if (muted) {
        draw(ClIcons.Bell, "Unmute $noun", true) { TreeWrites.launch(Dispatchers.IO) { runCatching { Core.engine.unmute(id) }; local++; onChanged() } }
        draw(ClIcons.BellOff, muteHint(rec?.first), false) {}
    } else {
        draw(ClIcons.BellOff, "Mute $noun", true) { pick = true }
    }
}

/** [MuteRowsCore] in the settings-card style ([FlowGroup] menus). */
@Composable
internal fun ColumnScope.MuteRows(id: String, noun: String, first: Boolean = false, onChanged: () -> Unit = {}) {
    MuteRowsCore(id, noun, onChanged) { icon, label, enabled, click ->
        FlowItem(label, icon = icon, first = first && enabled, chevron = false, enabled = enabled, onClick = click)
    }
}

/** The choices desktop offers, in its order and words; a tap mutes and closes. */
@Composable
internal fun MuteDurationSheet(noun: String, id: String, onDismiss: () -> Unit, onDone: () -> Unit) {
    val durations = rememberIoKeyed(Unit) { Core.engine.muteDurations() }
    chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Mute $noun", Cl.Roles.sectionLabel, ClTone.Tertiary, modifier = Modifier.padding(start = 6.dp))
            FlowGroup {
                durations.orEmpty().forEachIndexed { i, d ->
                    FlowItem(d.label, icon = ClIcons.Clock, first = i == 0, chevron = false) {
                        closer.close()
                        TreeWrites.launch(Dispatchers.IO) { runCatching { Core.engine.muteSet(id, d.id) }; onDone() }
                    }
                }
            }
        }
    }
}

/** Dim + glyph state of a row, from the server's view. */
@Composable
internal fun rememberChannelMuted(channelId: String): Boolean = LocalMuteView.current?.mutedChannels?.contains(channelId) == true

@Composable
internal fun rememberCategoryMuted(categoryId: String): Boolean = LocalMuteView.current?.mutedCategories?.contains(categoryId) == true
