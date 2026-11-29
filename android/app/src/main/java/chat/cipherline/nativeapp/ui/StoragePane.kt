package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdChip
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ConvStorageFfi
import java.io.File

// Desktop `StorageSettings` sections D (Conversation storage) and E (Orphaned chats) with
// `PurgeControls`: what each chat takes on this device, "clear history older than…" per chat (or
// everything), and history that outlived its conversation. Everything here is LOCAL ONLY — other
// devices and the people you talked to keep their copies (desktop's own confirm wording).

private const val FIRST_ROWS = 10

/** Something waiting for the "this cannot be undone" confirm. */
private class PendingClear(val title: String, val count: UInt, val windowLabel: String, val warning: String? = null, val commit: () -> Unit)

/** Desktop `PurgeConfirmModal` default, and `SERVER_PURGE_WARNING` for a server. */
private const val PURGE_WARNING = "This cannot be undone. Other devices and recipients keep their copies."
private const val SERVER_PURGE_WARNING = "This cannot be undone. It clears every channel of this server on this device only: other members and your other devices keep their copies. Pinned and saved messages are kept, and purged messages are not downloaded again."
private const val CHANNEL_PURGE_WARNING = "This cannot be undone. It clears this channel on this device only: other members and your other devices keep their copies. Pinned and saved messages are kept, and purged messages are not downloaded again."

private fun dirSize(f: File): Long = if (f.isFile) f.length() else f.listFiles()?.sumOf { dirSize(it) } ?: 0L

@Composable
internal fun ConversationStorageCards() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var version by remember { mutableStateOf(0) }
    var overview by remember { mutableStateOf<uniffi.cl_ffi.StorageOverviewFfi?>(null) }
    var onDisk by remember { mutableStateOf<Long?>(null) }
    var showAll by remember { mutableStateOf(false) }
    var menuFor by remember { mutableStateOf<ConvStorageFfi?>(null) }
    var pending by remember { mutableStateOf<PendingClear?>(null) }
    var cleared by remember { mutableStateOf<String?>(null) }
    var info by remember { mutableStateOf(false) }
    var serverMenu by remember { mutableStateOf<uniffi.cl_ffi.ServerFfi?>(null) }

    // SRV-071 (desktop ServerStorageSection): which server each stored channel belongs to, for per-server rows.
    var channelServer by remember { mutableStateOf<Map<String, uniffi.cl_ffi.ServerFfi>>(emptyMap()) }
    LaunchedEffect(version) {
        withContext(Dispatchers.IO) {
            channelServer = runCatching {
                buildMap { for (sv in Core.engine.servers().orEmpty()) Core.engine.serverLayout(sv.serverId)?.channels?.forEach { put(it.channelId, sv) } }
            }.getOrDefault(emptyMap())
            overview = runCatching { Core.engine.conversationStorage() }.getOrNull()
            onDisk = dirSize(File(context.applicationInfo.dataDir))
        }
    }

    val rows = overview?.rows.orEmpty().filter { !it.orphaned }
    val orphans = overview?.rows.orEmpty().filter { it.orphaned }
    val shown = if (showAll) rows else rows.take(FIRST_ROWS)
    val biggest = rows.maxOfOrNull { it.bytes }?.coerceAtLeast(1u) ?: 1uL

    SdCard("Space used on this device") {
        SdRow("Everything", icon = ClIcons.Storage, first = true, control = {
            ClText(onDisk?.let(::formatBytes) ?: "…", Cl.Roles.monoStrong, ClTone.Accent)
        })
        // usability2 #3: the totals drop under the label rather than crushing it ("Conve / rsatio / n").
        chat.cipherline.nativeapp.design.AdaptiveTrailing(Modifier.fillMaxWidth().padding(top = 14.dp), stackGap = 2.dp) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText("Conversation storage", Cl.Roles.bodyStrong)
                chat.cipherline.nativeapp.design.SdInfoIcon("About purging", { info = true })
            }
            ClText(overview?.let { "${formatBytes(it.totalBytes.toLong())} · ${"%,d".format(it.totalMessages.toLong())} msgs" } ?: "", Cl.Roles.caption, ClTone.Tertiary)
        }
        if (overview == null) {
            ClText("Counting…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(vertical = 14.dp))
        } else if (overview!!.rows.isEmpty()) {
            ClText("No messages stored locally yet.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(vertical = 14.dp))
        } else {
            // Per-server totals first (desktop groups server channels under their server); each can be cleared whole.
            val perServer = rows.filter { it.kind == "channel" && it.id in channelServer }.groupBy { channelServer.getValue(it.id) }
            if (perServer.isNotEmpty()) {
                ClText("Servers", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(top = 12.dp))
                Column(Modifier.padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    perServer.entries.sortedByDescending { e -> e.value.sumOf { it.bytes.toLong() } }.forEach { (sv, rs) ->
                        val bytes = rs.sumOf { it.bytes.toLong() }; val msgs = rs.sumOf { it.messages.toLong() }
                        chat.cipherline.nativeapp.design.AdaptiveTrailing(Modifier.fillMaxWidth(), gap = 8.dp, stackGap = 6.dp) {
                            Column {
                                ClText(sv.name, Cl.Roles.bodyStrong, maxLines = 1)
                                ClText("${formatBytes(bytes)} · %,d msgs · ${rs.size} channel${if (rs.size == 1) "" else "s"}".format(msgs), Cl.Roles.caption, ClTone.Tertiary)
                            }
                            ClButton("Purge…", { serverMenu = sv }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                        }
                    }
                }
                ClText("Chats", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(top = 14.dp))
            }
            Column(Modifier.padding(top = 10.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                shown.forEach { r -> StorageRow(r, biggest.toLong(), channelServer[r.id]?.name) { menuFor = r } }
            }
            if (rows.size > FIRST_ROWS) {
                ClButton(if (showAll) "Show fewer" else "Show all ${rows.size} chats", { showAll = !showAll }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, modifier = Modifier.padding(top = 10.dp))
            }
        }
        cleared?.let { ClText(it, Cl.Roles.caption, ClTone.Accent, modifier = Modifier.padding(top = 10.dp)) }
        ClButton("Purge all local messages", {
            val total = overview?.totalMessages ?: 0u
            pending = PendingClear("every conversation", total, "Everything") { scope.launch { val n = withContext(Dispatchers.IO) { Core.engine.clearAllLocalHistory() }; cleared = "Purged %,d messages from this device.".format(n.toLong()); version++ } }
        }, variant = ClButtonVariant.Danger, modifier = Modifier.fillMaxWidth().padding(top = 14.dp), enabled = (overview?.totalMessages ?: 0u) > 0u)
    }

    if (orphans.isNotEmpty()) {
        SdCard("Orphaned chats") {
            orphans.forEachIndexed { i, r ->
                SdRow("Unknown chat", value = "${formatBytes(r.bytes.toLong())} · ${r.messages} messages", icon = ClIcons.Archive, first = i == 0, control = {
                    ClButton("Delete History", {
                        pending = PendingClear("this orphaned chat", r.messages, "Everything") { scope.launch { withContext(Dispatchers.IO) { Core.engine.clearHistoryOlderThan(r.id, 0L) }; version++ } }
                    }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
                })
            }
        }
    }

    menuFor?.let { r ->
        ClearWindowDialog(r, onPick = { w ->
            menuFor = null
            val n = Core.engine.purgePreview(r.id, w.olderThanMs)
            pending = PendingClear(r.title, n, w.label, if (r.kind == "channel") CHANNEL_PURGE_WARNING else null) {
                scope.launch { val removed = withContext(Dispatchers.IO) { Core.engine.clearHistoryOlderThan(r.id, w.olderThanMs) }; cleared = "Purged %,d messages from ${r.title}.".format(removed.toLong()); version++ }
            }
        }, onDismiss = { menuFor = null })
    }
    serverMenu?.let { sv ->
        ServerPurgeDialog(sv, onPick = { w ->
            serverMenu = null
            val n = Core.engine.serverPurgePreview(sv.serverId, w.olderThanMs)
            pending = PendingClear(sv.name, n, w.label, SERVER_PURGE_WARNING) {
                scope.launch { val removed = withContext(Dispatchers.IO) { Core.engine.serverPurge(sv.serverId, w.olderThanMs) }; cleared = if (removed > 0u) "Removed %,d messages from this device.".format(removed.toLong()) else "Nothing was removed."; version++ }
            }
        }, onDismiss = { serverMenu = null })
    }
    if (info) PurgeInfoDialog { info = false }
    pending?.let { p -> ConfirmClearDialog(p, onDismiss = { pending = null }) }
}

@Composable
private fun StorageRow(r: ConvStorageFfi, biggest: Long, serverName: String? = null, onClear: () -> Unit) {
    val frac = (r.bytes.toFloat() / biggest.toFloat()).coerceIn(0.02f, 1f)
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        chat.cipherline.nativeapp.design.AdaptiveTrailing(Modifier.fillMaxWidth(), gap = 8.dp, stackGap = 6.dp) {
            Column {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    ClText(r.title, Cl.Roles.bodyStrong, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                    SdChip(when (r.kind) { "group" -> "Group"; "channel" -> serverName ?: "Left server"; else -> "DM" }, SdTone.Dim)
                }
                ClText("${formatBytes(r.bytes.toLong())} · %,d msgs${if (r.attachments > 0u) " · ${r.attachments} attachments" else ""}".format(r.messages.toLong()), Cl.Roles.caption, ClTone.Tertiary)
            }
            ClButton("Purge…", onClear, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
        Box(Modifier.fillMaxWidth().height(4.dp).clip(RoundedCornerShape(2.dp)).background(Cl.Colors.border)) {
            Box(Modifier.fillMaxWidth(frac).height(4.dp).clip(RoundedCornerShape(2.dp)).background(Cl.Colors.lume))
        }
    }
}

/** Desktop `PurgeDropdown`: pick how far back to clear, each option with how many it removes. */
@Composable
private fun ClearWindowDialog(r: ConvStorageFfi, onPick: (uniffi.cl_ffi.PurgeWindowFfi) -> Unit, onDismiss: () -> Unit) {
    val windows = remember { uniffi.cl_ffi.purgeWindows() }
    val counts = remember(r.id) { windows.map { Core.engine.purgePreview(r.id, it.olderThanMs) } }
    SettingsDialog(onDismiss) {
        ClText("Purge older than…", Cl.Roles.modalTitle)
        ClText(r.title, Cl.Roles.body, ClTone.Secondary)
        windows.forEachIndexed { i, w ->
            val label = if (w.olderThanMs == 0L) w.label else "Older than ${w.label}"
            SdRow(label, value = "%,d messages".format(counts[i].toLong()), first = i == 0, enabled = counts[i] > 0u, control = {
                ClButton("Choose", { onPick(w) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = counts[i] > 0u)
            })
        }
        ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, modifier = Modifier.fillMaxWidth())
    }
}

/** Desktop `PurgeConfirmModal`. */
@Composable
private fun ConfirmClearDialog(p: PendingClear, onDismiss: () -> Unit) {
    SettingsDialog(onDismiss) {
        ClText(if (p.count == 0u) "Nothing to purge" else "Purge messages", Cl.Roles.modalTitle)
        val n = "%,d".format(p.count.toLong())
        ClText(
            if (p.windowLabel == "Everything") "This will permanently delete $n ${if (p.count == 1u) "message" else "messages"} from ${p.title} on this device."
            else "This will permanently delete $n ${if (p.count == 1u) "message" else "messages"} older than ${p.windowLabel} from ${p.title} on this device.",
            Cl.Roles.body, ClTone.Secondary,
        )
        if (p.count == 0u) ClText("No messages match ${p.windowLabel}. Nothing to delete.", Cl.Roles.caption, ClTone.Secondary)
        else ClText(p.warning ?: PURGE_WARNING, Cl.Roles.caption, ClTone.Careful)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClButton(if (p.count == 0u) "Close" else "Cancel", onDismiss, variant = ClButtonVariant.Ghost)
            if (p.count > 0u) ClButton("Delete $n", { p.commit(); onDismiss() }, variant = ClButtonVariant.Danger)
        }
    }
}


/** A server's "Purge older than…" (desktop ServerStorageSection → PurgeDropdown): every channel of it, this device only. */
@Composable
private fun ServerPurgeDialog(sv: uniffi.cl_ffi.ServerFfi, onPick: (uniffi.cl_ffi.PurgeWindowFfi) -> Unit, onDismiss: () -> Unit) {
    val windows = remember { uniffi.cl_ffi.purgeWindows() }
    val counts = remember(sv.serverId) { windows.map { Core.engine.serverPurgePreview(sv.serverId, it.olderThanMs) } }
    SettingsDialog(onDismiss) {
        ClText("Purge older than…", Cl.Roles.modalTitle)
        ClText(sv.name, Cl.Roles.body, ClTone.Secondary)
        windows.forEachIndexed { i, w ->
            val label = if (w.olderThanMs == 0L) w.label else "Older than ${w.label}"
            SdRow(label, value = "%,d messages".format(counts[i].toLong()), first = i == 0, enabled = counts[i] > 0u, control = {
                ClButton("Choose", { onPick(w) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = counts[i] > 0u)
            })
        }
        ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, modifier = Modifier.fillMaxWidth())
    }
}

/** The (i) next to Conversation storage: what Purge does and does not touch (kept out of the rows). */
@Composable
private fun PurgeInfoDialog(onDismiss: () -> Unit) {
    SettingsDialog(onDismiss) {
        ClText("About purging", Cl.Roles.modalTitle)
        ClText("Purge deletes a chat’s messages, reactions and downloaded attachments from this phone, older than the window you pick or everything. The storage numbers update at once and the space is given back.", Cl.Roles.body, ClTone.Secondary)
        ClText("It never touches your other devices, the people you talked to or the server: their copies stay. The chat stays in your list and keeps receiving new messages. Drafts and messages that haven’t been sent yet are never removed. In a server, pinned and saved messages are kept and purged ones are not downloaded again.", Cl.Roles.body, ClTone.Secondary)
        ClText("This cannot be undone.", Cl.Roles.caption, ClTone.Careful)
        ClButton("Close", onDismiss, modifier = Modifier.fillMaxWidth())
    }
}
