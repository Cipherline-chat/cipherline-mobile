package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import uniffi.cl_ffi.CreateEntryFfi

// THE "ADD" MENU (owner 2026-11-20: "if you tap the plus button on a category it should give you all
// the options in a menu, create subcategory, divider, channel"; "call categories are missing a plus
// button"). ONE list for every place that creates something — a category's / sub-category's / Calls
// category's +, the Calls header's +, the server's "Create…", a category's long-press "Add here" and
// Organise's Add — decided by the core (`create_menu`: desktop's buildAddMenu / blank-space / Calls
// panel menus, and only what the server accepts there). Each entry opens its create form with the
// place pre-selected. No entries = no permission (no +); one entry = the + goes straight to it.

/** `where`: `top` | `calls` | `cat:<id>` (any category / sub-category / Calls category). */
internal fun createEntries(serverId: String, where: String): List<CreateEntryFfi> = runCatching { Core.engine.createMenu(serverId, where) }.getOrDefault(emptyList())

internal fun createEntryIcon(action: String): ClIconData = when (action) {
    "channel" -> ClIcons.Hash
    "calls_channel" -> ClIcons.Volume
    "category", "calls_category" -> ClIcons.Folder
    "subcategory" -> ClIcons.ChevronRight
    else -> ClIcons.Minimize
}

/** Open the form an entry stands for, in its place. */
internal fun runCreateEntry(e: CreateEntryFfi, act: TreeActions) = when (e.action) {
    "channel" -> act.createChannel(e.container)
    "calls_channel" -> act.createCallsChannel(e.container)
    "category" -> act.createCategory()
    "calls_category" -> act.createCallsCategory()
    "subcategory" -> e.container?.let(act.createSub) ?: Unit
    "calls_divider" -> act.addCallsDivider(e.container)
    else -> act.addDivider(e.container)
}

/**
 * The menu as a sheet (the app's QuickSheet). With exactly one entry it opens that form at once and
 * never shows. [more] = extra groups under the entries (the server menu's "Organise channels").
 */
@Composable
internal fun CreateHereSheet(serverId: String, where: String, title: String, act: TreeActions, onDismiss: () -> Unit, more: (@Composable ColumnScope.(go: (() -> Unit) -> Unit) -> Unit)? = null) {
    val entries = remember(serverId, where) { createEntries(serverId, where) }
    if (entries.size <= 1 && more == null) {
        LaunchedEffect(where) { entries.firstOrNull()?.let { runCreateEntry(it, act) }; onDismiss() }
        return
    }
    QuickSheet(title, onDismiss) { go ->
        if (entries.isNotEmpty()) FlowGroup {
            entries.forEachIndexed { i, e -> FlowItem(e.label, icon = createEntryIcon(e.action), first = i == 0) { go { runCreateEntry(e, act) } } }
        }
        more?.invoke(this, go)
    }
}

/** The entries inline in another sheet (a category's long-press "Add here"). */
@Composable
internal fun CreateHereGroup(serverId: String, where: String, act: TreeActions, go: (() -> Unit) -> Unit) {
    val entries = remember(serverId, where) { createEntries(serverId, where) }
    if (entries.isEmpty()) return
    FlowGroup("Add here") {
        entries.forEachIndexed { i, e -> FlowItem(e.label, icon = createEntryIcon(e.action), first = i == 0) { go { runCreateEntry(e, act) } } }
    }
}
