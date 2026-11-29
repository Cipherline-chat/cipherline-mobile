@file:OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
package chat.cipherline.nativeapp.ui

import android.widget.Toast
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.ui.draw.clip
import chat.cipherline.nativeapp.design.ClIcon
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.calls.CallManager
import chat.cipherline.nativeapp.calls.CallPermission
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.clAnimateItem
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.CallsRowFfi
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.ChannelTreeFfi
import uniffi.cl_ffi.HeaderRollupFfi

// The Calls block (dividers-roles lane, owner 2026-11-19: "Dividers in the call view don't show up
// at all"). Desktop's Calls panel (ServerContextPanel) is its own list: Calls categories — ordinary
// or DIVIDER categories — holding Calls channels and Calls dividers (`list_kind: calls`), plus
// dividers at its top. The phone keeps the owner's 2026-11-14 rule (every call channel in ONE block
// at the bottom of the server list) and now draws that block row by row from the core
// (`ChannelTreeFfi.callsRows`): top items, the voice / Calls channels filed in text categories,
// then each Calls category with its header, channels and dividers. Long-press = the row's menu.

/** What the Calls block draws with. */
internal class CallsUi(
    val serverId: String,
    val tree: ChannelTreeFfi,
    val collapsed: Set<String>,
    val blockCollapsed: Boolean,
    val isMine: (String) -> Boolean,
    val onToggle: (String) -> Unit,
    val onMenu: (String) -> Unit,
    val row: @Composable (ChannelFfi, onMenu: () -> Unit) -> Unit,
    /** Managers: a Calls category's + (the Add menu for it; same place, size and rule as a text category's). */
    val onAdd: ((String) -> Unit)? = null,
)

/**
 * The default server layout seeds an ordinary Calls category literally named "Calls": drawn under the block's own "Calls" header it
 * printed the label twice. The block header stands for it (its channels sit right under the block and the block's collapse covers
 * them), so that one header row is not drawn. A category with another name or a divider look is a real second heading and stays.
 */
internal fun callsHeaderAbsorbed(c: uniffi.cl_ffi.CategoryFfi): Boolean = c.headerStyle == null && c.name.trim().equals("Calls", ignoreCase = true)

/** Ids of the Calls categories whose header is absorbed: with no header to expand, a stale collapsed flag on them must not hide rows. */
private fun ChannelTreeFfi.absorbedCallsSections(): Set<String> = callsRows.mapNotNull { it.header }.filter(::callsHeaderAbsorbed).map { it.categoryId }.toSet()

/** The rows under the "Calls" header. A collapsed block / Calls category still shows the channel you are in. */
internal fun LazyListScope.callsBlockItems(ui: CallsUi) {
    val absorbed = ui.tree.absorbedCallsSections()
    ui.tree.callsRows.forEach { r ->
        if (r.header?.let(::callsHeaderAbsorbed) == true) return@forEach
        val inCollapsed = (r.section != null && r.header == null && r.section in ui.collapsed && r.section !in absorbed)
        val mine = r.channel?.let { ui.isMine(it.channelId) } == true
        if ((ui.blockCollapsed || inCollapsed) && !mine) return@forEach
        when {
            r.header != null -> item(key = r.key, contentType = "calls-cat") { CallsCategoryHeader(ui, r, clAnimateItem()) }
            r.divider != null -> item(key = r.key, contentType = "divider") { Box(clAnimateItem()) { CallsDividerRow(ui, r) } }
            r.channel != null -> item(key = "call-" + r.channel!!.channelId, contentType = "call") {
                Box(clAnimateItem().padding(bottom = 6.dp)) { ui.row(r.channel!!) { ui.onMenu(r.key) } }
            }
        }
    }
}

/** Order keys of the rows on screen (the unread pills' list), matching [callsBlockItems]. */
internal fun callsOrderKeys(ui: CallsUi): List<String> = ui.tree.callsRows.mapNotNull { r ->
    val absorbed = ui.tree.absorbedCallsSections()
    val inCollapsed = (r.section != null && r.header == null && r.section in ui.collapsed && r.section !in absorbed)
    val mine = r.channel?.let { ui.isMine(it.channelId) } == true
    if (r.header?.let(::callsHeaderAbsorbed) == true) null
    else if ((ui.blockCollapsed || inCollapsed) && !mine) null
    else if (r.channel != null) "call-" + r.channel!!.channelId else r.key
}

@Composable
private fun CallsCategoryHeader(ui: CallsUi, r: CallsRowFfi, modifier: Modifier) {
    val cat = r.header!!
    val isCollapsed = cat.categoryId in ui.collapsed
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.Bottom) {
        Row(
            Modifier.weight(1f).heightIn(min = 44.dp)
                .combinedClickable(onClickLabel = if (isCollapsed) "Expand" else "Collapse", onLongClickLabel = "Calls category options", onClick = { ui.onToggle(cat.categoryId) }, onLongClick = { ui.onMenu(r.key) })
                .semantics(mergeDescendants = true) {
                    heading()
                    contentDescription = "${cat.name}, Calls category"
                    stateDescription = if (isCollapsed) "Collapsed" else "Expanded"
                }
                .padding(start = if (cat.headerStyle != null) 8.dp else 14.dp, end = if (cat.headerStyle != null) 6.dp else 14.dp, top = if (cat.headerStyle != null) 8.dp else 14.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            CategoryHeading(cat, isCollapsed, null as HeaderRollupFfi?, icon = channelIconOf(cat.iconName) ?: ClIcons.Volume)
        }
        // Owner 2026-11-20: "call categories are missing a plus button" — the text category's + (TreeCategoryHeader).
        val add = ui.onAdd
        if (add != null && ui.tree.canManage) Box(
            Modifier.padding(end = 6.dp).size(40.dp).clip(CircleShape).clickable(onClickLabel = "Add to ${cat.name}") { add(cat.categoryId) }
                .semantics { contentDescription = "Add to ${cat.name}" },
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Plus, 16.dp, Cl.Colors.muted) }
    }
}

@Composable
private fun CallsDividerRow(ui: CallsUi, r: CallsRowFfi) {
    val d = r.divider!!
    val manage = ui.tree.canManage
    Box(
        Modifier.fillMaxWidth().padding(horizontal = 6.dp)
            .then(if (manage) Modifier.combinedClickable(remember { MutableInteractionSource() }, null, onLongClickLabel = "Divider options", onClick = {}, onLongClick = { ui.onMenu(r.key) }) else Modifier)
            .semantics(mergeDescendants = true) {
                contentDescription = d.a11y + if (r.faded) ", members only see it next to a channel they can see" else ""
                if (manage) customActions = listOf(CustomAccessibilityAction("Divider options") { ui.onMenu(r.key); true })
            },
    ) {
        DividerVisual(d.style, d.label, null, d.drawColor)
        if (r.faded) HiddenFromMembersMark(Modifier.align(Alignment.CenterEnd))
    }
}

/** Find a Calls row by its key (`hcat:` / `ch:` / `div:`). */
internal fun callsRow(t: ChannelTreeFfi, key: String): CallsRowFfi? = t.callsRows.firstOrNull { it.key == key }

/**
 * Hold a Calls channel — desktop's Calls-channel context menu: Start a new call (or the greyed
 * "not allowed" row for join-only), managers: Edit Calls channel / Delete Calls channel, then Copy
 * Channel ID; the phone adds Move… for managers (no drag here). A voice channel (desktop's voice
 * row menu): Join Voice / Disconnect, Copy Channel ID; managers also get its settings + delete.
 * Every gate is UX only: the server refuses what is not allowed.
 */
@Composable
internal fun CallsChannelMenuSheet(serverId: String, c: ChannelFfi, canManage: Boolean, movable: Boolean, onEdit: () -> Unit, onMove: () -> Unit, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    val huddle = c.kind == "huddle"
    val info = remember(c.channelId) { runCatching { Core.engine.callsChannelInfo(serverId, c.channelId) }.getOrNull() }
    var confirmDelete by remember { mutableStateOf(false) }
    if (confirmDelete) {
        FlowConfirmSheet("Delete \"${c.name}\"?", "This channel will be permanently removed.", if (huddle) "Delete Calls channel" else "Delete channel", onConfirm = {
            flowWrite("Couldn't delete ${c.name}. It's back in the list.") { Core.engine.deleteChannel(serverId, c.channelId); FlowSnack.show("Deleted ${c.name}") }
            onDismiss()
        }, onDismiss = { confirmDelete = false })
        return
    }
    val mineVoice = (CallManager.activeSource() as? CallManager.Source.Voice)?.channelId == c.channelId
    QuickSheet(if (huddle) c.name else "🔊 ${c.name}", onDismiss) { go ->
        FlowGroup {
            if (huddle) {
                val canJoin = info?.canJoin ?: true
                val canStart = canJoin && (info?.canStart ?: true) && info?.atCallLimit != true
                if (canStart) FlowItem("Start a new call", icon = ClIcons.PhoneCall, first = true, chevron = false) {
                    go { CallPermission.then(false) { CallManager.startHuddle(serverId, c.channelId, c.name) } }
                } else if (canJoin) FlowItem(if (info?.atCallLimit == true) "Start a new call (call limit reached)" else "Start a new call (you don't have permission)", icon = ClIcons.PhoneCall, first = true, chevron = false, enabled = false) {}
            } else if (info?.canJoin != false) {
                FlowItem(if (mineVoice) "Disconnect" else "Join Voice", icon = if (mineVoice) ClIcons.SignOut else ClIcons.Volume, first = true, chevron = false) {
                    go { if (mineVoice) CallManager.leave() else CallPermission.then(false) { CallManager.joinVoice(serverId, c.channelId, c.name) } }
                }
            }
            FlowItem("Copy Channel ID", icon = ClIcons.Copy, chevron = false) {
                go { clipboard.setText(androidx.compose.ui.text.AnnotatedString(c.channelId)); if (android.os.Build.VERSION.SDK_INT < 33) Toast.makeText(context, "Channel ID copied", Toast.LENGTH_SHORT).show() }
            }
        }
        FlowGroup { MuteRows(c.channelId, "Channel", first = true) }   // timed mute (desktop shows it on Calls and voice rows too)
        if (canManage) {
            FlowGroup {
                FlowItem(if (huddle) "Edit Calls channel" else "Voice channel settings", sub = if (huddle) "Name, icon, limits, call names, access" else "Name, icon, access", icon = ClIcons.Sliders, first = true) { go(onEdit) }
                if (movable) FlowItem("Move to…", icon = ClIcons.Expand) { go(onMove) }
            }
            FlowGroup(danger = true) { FlowItem(if (huddle) "Delete Calls channel" else "Delete channel", icon = ClIcons.Delete, first = true, danger = true, chevron = false) { confirmDelete = true } }
        }
    }
}

/** Hold the "Calls" block header (managers): desktop's blank-space menu of the Calls panel. */
@Composable
internal fun CallsCreateSheet(serverId: String, act: TreeActions, onDismiss: () -> Unit) = CreateHereSheet(serverId, "calls", "Add to Calls", act, onDismiss)

/**
 * "Move to…" for a Calls channel / Calls divider (desktop drags them; `planCallsDrop`): up / down
 * among its neighbours, to the top of Calls, or into another Calls category (at its end).
 */
@Composable
internal fun CallsMoveSheet(serverId: String, tree: ChannelTreeFfi, key: String, title: String, onDismiss: () -> Unit) {
    val row = callsRow(tree, key) ?: run { LaunchedEffect(Unit) { onDismiss() }; return }
    val here = row.section
    // Neighbours in the same container (Calls channels + dividers; voice channels filed in text categories don't move here).
    val siblings = tree.callsRows.filter { it.header == null && it.section == here && (it.divider != null || it.channel?.kind == "huddle") }
    val at = siblings.indexOfFirst { it.key == key }
    val cats = tree.callsRows.mapNotNull { it.header }
    data class T(val label: String, val over: String?, val to: String?, val icon: chat.cipherline.nativeapp.design.ClIconData)
    val targets = buildList {
        if (at > 0) add(T("Move up", siblings[at - 1].key, here, ClIcons.ChevronUp))
        if (at >= 0 && at < siblings.size - 1) add(T("Move down", siblings[at + 1].key, here, ClIcons.ChevronDown))
        if (here != null) add(T("To the top of Calls", null, null, ClIcons.ChevronRight))
        cats.filter { it.categoryId != here }.forEach { add(T("Into ${it.name}", null, it.categoryId, ClIcons.ChevronRight)) }
    }
    QuickSheet("Move $title", onDismiss) { go ->
        if (targets.isEmpty()) ClText("There's nowhere else this can go.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(8.dp))
        else FlowGroup {
            targets.forEachIndexed { i, t ->
                FlowItem(t.label, icon = t.icon, first = i == 0, chevron = false) {
                    go {
                        TreeWrites.launch {
                            runCatching { withContext(Dispatchers.IO) { Core.engine.applyCallsDrop(serverId, key, t.over, t.to) } }
                                .onSuccess { if (it) FlowSnack.show("Moved") }
                                .onFailure { FlowSnack.show(it.adminMessage("Couldn't move that. It's back where it was.")) }
                        }
                    }
                }
            }
        }
    }
}
