package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.PushPage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.CategoryDeleteConfirmFfi
import uniffi.cl_ffi.CategoryFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ServerFfi

// CATEGORIES & SUB-CATEGORIES (docs/design/channel-flows.md §5.4, §6). A sub-category is a folder
// inside a top-level text category: one level deep, holds channels and dividers, starts with its
// parent's permissions. Create = a one-field page; settings = the same hub shape as a channel.

/** The one-line helper on the create page (owner: no paragraphs; the name says the rest). */
internal const val SUBCATEGORY_EXPLAINER = "A folder inside a category — one level deep."

/** Create a category, or a sub-category of [parentId]. [layoutSupported] = the API knows sub-categories. */
@Composable
internal fun CategoryCreatePage(server: ServerFfi, parentId: String?, layoutSupported: Boolean, onDismiss: () -> Unit, onDirty: (Boolean) -> Unit = {}, onCreated: (String) -> Unit = {}, startCalls: Boolean = false) {
    val sid = server.serverId
    val scope = rememberCoroutineScope()
    val all = remember { Core.engine.serverLayout(sid)?.categories.orEmpty() }
    val parents = remember(all) { topLevelCategories(all).filter { it.kind == "text" } }
    var name by remember { mutableStateOf("") }
    var note by remember { mutableStateOf<String?>(null) }
    var parent by remember { mutableStateOf(parentId?.takeIf { p -> parents.any { it.categoryId == p } }) }
    var calls by remember { mutableStateOf(startCalls) }
    // Sub-categories take an approved icon (free emoji are retired server-side; desktop ChannelIconPicker).
    var icon by remember { mutableStateOf<String?>(null) }
    var pickIcon by remember { mutableStateOf(false) }
    // DIVIDER CATEGORY (desktop "Looks like", top-level only, an API that knows it).
    val lookSupported = remember { Core.engine.serverChannelTree(sid)?.categoryLookSupported == true }
    var look by remember { mutableStateOf<String?>(null) }
    var lookColor by remember { mutableStateOf<String?>(null) }
    var pickParent by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // WHO CAN SEE IT (owner 2026-11-20: "When creating categories I don't see anywhere to set their permissions"):
    // the same chips + Advanced permissions as the category's settings, on a draft applied by the create.
    var roles by remember { mutableStateOf(Core.engine.adminRoles(sid)) }
    var myRoles by remember { mutableStateOf<List<String>>(emptyList()) }
    var overrides by remember { mutableStateOf<List<uniffi.cl_ffi.OverrideFfi>>(emptyList()) }
    var advanced by remember { mutableStateOf(false) }
    var askLockout by remember { mutableStateOf(false) }
    var ctxSeq by remember { mutableStateOf(0) }
    var view by remember { mutableStateOf<uniffi.cl_ffi.OverrideEditorViewFfi?>(null) }
    val isSub = parent != null
    val kind = if (calls && !isSub) "huddle" else "text"
    LaunchedEffect(sid) {
        runCatching { roles = Core.engine.refreshAdminRoles(sid) }
        runCatching { Core.engine.refreshRoster(sid) }
        myRoles = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { myPickableRoleIds(sid, roles) }
    }
    LaunchedEffect(sid, parent) { runCatching { Core.engine.overrideEditorOpen(sid, "category", null, parent) }; ctxSeq++ }
    LaunchedEffect(ctxSeq, overrides, kind) { if (ctxSeq > 0) view = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.overrideEditorView(sid, "category", null, kind, emptyList(), overrides, "", "", null) }.getOrNull() } }
    val leave = rememberDiscardGuard((name.isNotBlank() || overrides.isNotEmpty()) && !saving, onDirty, onDismiss)
    val parentName = parents.firstOrNull { it.categoryId == parent }?.name
    if (pickIcon) ChannelIconSheet(icon, { icon = it; pickIcon = false }, { pickIcon = false })
    if (pickParent) PlacePickerSheet(parents.map { ChannelPlace(it.categoryId, it.name, false) }, parent, "Inside", { parent = it }, { pickParent = false })
    chat.cipherline.nativeapp.design.PushPage(advanced, onBack = { advanced = false }) {
        AdvancedPermissionsPage(server, "category", "", kind, name.trim().ifEmpty { if (isSub) "New sub-category" else "New category" }, parent,
            onDismiss = { advanced = false }, draftOf = overrides, onDraftDone = { overrides = it; advanced = false })
    }
    fun create(confirmed: Boolean = false) {
        val n = name.trim()
        if (n.isEmpty() || saving) return
        if (!confirmed && view?.selfLockout == true) { askLockout = true; return }
        scope.launch {
            saving = true; error = null
            runCatching {
                Core.engine.createCategoryFull(sid, uniffi.cl_ffi.NewCategoryFfi(n, kind, parent, icon.takeIf { isSub }, look.takeIf { !isSub }, lookColor.takeIf { !isSub && look != null }, overrides))
            }
                .onSuccess { out ->
                    onDirty(false)
                    when {
                        out.exposed -> FlowSnack.show("Created $n, but it could NOT be made private and every member can see it. Open its settings → Who can see it.")
                        out.notApplied.isNotEmpty() -> FlowSnack.show("Created $n without: ${out.notApplied.joinToString("; ")}")
                        else -> FlowSnack.show(if (isSub) "Created sub-category $n in $parentName" else "Created category $n")
                    }
                    onCreated(out.id); onDismiss()
                }
                .onFailure { error = it.adminMessage(if (isSub) "Couldn't create the sub-category" else "Couldn't create the category") }
            saving = false
        }
    }
    if (askLockout) FlowConfirmSheet("You won't see it any more", "With these permissions you won't be able to see this ${if (isSub) "sub-category" else "category"} yourself after it is created. Add one of your roles, or create it anyway.", "Create anyway",
        onConfirm = { askLockout = false; create(true) }) { askLockout = false }
    FlowPage(if (isSub) "New sub-category" else "New category", if (isSub) "Inside $parentName" else server.name, onBack = leave, bottomBar = {
        ClButton(if (saving) "Creating…" else if (isSub) "Create sub-category" else "Create category", { create() }, Modifier.fillMaxWidth(), enabled = name.isNotBlank() && !saving, loading = saving, fullWidth = true)
    }) {
        Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (isSub) Box(Modifier.padding(top = 26.dp)) { CategoryIconButton(icon, onPick = { pickIcon = true }, onClear = { icon = null }) }
            FlowField(name, { raw -> val kept = uniffi.cl_ffi.plainName(raw).take(50); note = if (kept.length < raw.take(50).length) "Only letters, numbers, spaces and - _ . ' can be used." else null; name = kept; error = null },
                if (isSub) "Woodworking" else if (calls) "Calls" else "Projects", Modifier.weight(1f), label = "Name", note = note, error = error, counter = "${name.length}/50", autoFocus = true, onDone = { create() })
        }
        if (layoutSupported && parents.isNotEmpty() && !calls) FlowGroup(footer = if (isSub) SUBCATEGORY_EXPLAINER else null) {
            FlowChoice("Category", null, !isSub, first = true, icon = ClIcons.Folder) { parent = null }
            FlowChoice("Sub-category", null, isSub, icon = ClIcons.ChevronRight) { if (parent == null) parent = parentId?.takeIf { p -> parents.any { it.categoryId == p } } ?: parents.first().categoryId }
            if (isSub && parents.size > 1) FlowItem("Inside", parentName, icon = ClIcons.Folder) { pickParent = true }
        }
        if (!isSub) FlowGroup("Holds") {
            FlowChoice("Text channels", null, !calls, first = true, icon = ClIcons.Hash) { calls = false }
            FlowChoice("Calls channels", null, calls, icon = ClIcons.Volume) { calls = true }
        }
        if (!isSub && lookSupported) CategoryLookEditor(name.trim().ifEmpty { if (calls) "Calls" else "Channels" }, look, lookColor, { look = it }, { lookColor = it })
        // WHO CAN SEE IT — same component and wording as the category's settings page.
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (view?.canManageHere == false) ClText("You need View Channel and Manage Channels here to set who can see it.", Cl.Roles.bodySm, ClTone.Warm, modifier = Modifier.padding(horizontal = 6.dp))
            else {
                AccessChips(accessOf(overrides, kind, roles) ?: AccessChoice("sync"), kind, parentName, roles, myRoles - rolesAboveMe(sid, roles, view?.privileged), enabled = !saving,
                    writable = { a -> presetWritable(a, kind, roles, view?.editable) },
                    lockedRoleIds = view?.locked?.filter { it.key.startsWith("role:") }?.map { it.key.removePrefix("role:") }?.toSet().orEmpty() + rolesAboveMe(sid, roles, view?.privileged)) { a -> overrides = draftFor(a, kind, roles).orEmpty() }
                if (view?.selfLockout == true) ClText("With these settings you won’t be able to see it yourself.", Cl.Roles.caption, ClTone.Warm, modifier = Modifier.padding(horizontal = 6.dp))
                AdvancedPermissionsRow(ruleCount(overrides, kind)) { advanced = true }
            }
        }
        FlowEndSpace()
    }
}

/**
 * Desktop CategoryFormDialog "Looks like": Category | Divider category; for a divider category the
 * four label styles (tiles) + the divider colour, and a preview with the category's own name.
 * Top-level categories only (the server refuses a divider look on a sub-category).
 */
@Composable
internal fun CategoryLookEditor(sample: String, look: String?, color: String?, onLook: (String?) -> Unit, onColor: (String?) -> Unit) {
    FlowGroup("Looks like", footer = if (look != null) "Drawn as a divider you can collapse. It still holds channels and sub-categories, with its own permissions." else "The usual category heading.") {
        FlowChoice("Category", null, look == null, first = true, icon = ClIcons.Folder) { onLook(null) }
        FlowChoice("Divider category", null, look != null, icon = ClIcons.Minimize) { if (look == null) onLook("header") }
    }
    if (look != null) {
        val default = remember { uniffi.cl_ffi.dividerColorPresets().first() }
        Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(16.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.3f), RoundedCornerShape(16.dp)).padding(vertical = 8.dp)
            .semantics(mergeDescendants = true) { contentDescription = "Preview" }) {
            Row(Modifier.padding(start = 8.dp, end = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                ClIcon(ClIcons.ChevronDown, 14.dp, (hexColor(color ?: default) ?: Cl.Colors.glow).copy(alpha = 0.85f))
                Box(Modifier.weight(1f)) { DividerVisual(look, sample, null, color ?: default, compact = true) }
            }
            ClText("# general", Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp))
        }
        DividerStyleTiles(STYLE_NAMES.filter { uniffi.cl_ffi.isLabelDividerStyle(it.first) }, look, color ?: default, { onLook(it) }, perRow = 2, sample = sample)
        DividerColorGroup(color, onColor, title = "Divider colour")
    }
}

/** The approved-icon field of a sub-category (tap to pick, a small "×" clears). */
@Composable
internal fun CategoryIconButton(value: String?, onPick: () -> Unit, onClear: () -> Unit) {
    val glyph = channelIconOf(value)
    Box(
        Modifier.size(52.dp).clip(RoundedCornerShape(14.dp)).background(Cl.Colors.surface).border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp))
            .clickable(onClickLabel = "Pick an icon", onClick = onPick)
            .semantics { contentDescription = "Sub-category icon: ${value ?: "none"}" },
        contentAlignment = Alignment.Center,
    ) {
        ClIcon(glyph ?: ClIcons.Folder, 22.dp, if (glyph != null) Cl.Colors.lume else Cl.Colors.muted)
        if (value != null) Box(Modifier.align(Alignment.TopEnd).size(20.dp).clip(CircleShape).background(Cl.Colors.raise).clickable(onClick = onClear), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Close, 10.dp, Cl.Colors.muted) }
    }
}

/** Category / sub-category settings hub: name (+ emoji), where it sits, who can see it, delete. */
@Composable
internal fun CategorySettingsPage(server: ServerFfi, initial: CategoryFfi, onDismiss: () -> Unit, onOrganise: () -> Unit, startOn: String? = null) {
    val sid = server.serverId
    var cat by remember(initial.categoryId) { mutableStateOf<CategoryFfi?>(initial) }
    var all by remember { mutableStateOf(Core.engine.serverLayout(sid)?.categories.orEmpty()) }
    LaunchedEffect(initial.categoryId) {
        Core.events.collect { e ->
            if (e is EngineEventFfi.ServersChanged) withContext(Dispatchers.IO) { Core.engine.serverLayout(sid)?.categories.orEmpty() }.let { all = it; cat = it.firstOrNull { c -> c.categoryId == initial.categoryId } }
        }
    }
    val c = cat ?: initial
    LaunchedEffect(cat == null) { if (cat == null) { FlowSnack.show("${initial.name} was deleted."); onDismiss() } }
    val tree = remember(all) { Core.engine.serverChannelTree(sid) }
    val v2 = tree?.layoutSupported == true
    val parent = c.parentCategoryId?.takeIf { it != c.categoryId }?.let { p -> all.firstOrNull { it.categoryId == p } }
    val isSub = parent != null
    val hasSubs = subcategoriesOf(all, c.categoryId).isNotEmpty()
    val kind = if (c.kind == "huddle") "huddle" else "text"
    val noun = if (isSub) "Sub-category" else "Category"
    var page by remember { mutableStateOf(startOn) }
    var sheet by remember { mutableStateOf<String?>(null) }
    var dirty by remember { mutableStateOf(false) }
    val roles = remember { Core.engine.adminRoles(sid) }
    var overrides by remember { mutableStateOf<List<uniffi.cl_ffi.OverrideFfi>?>(null) }
    LaunchedEffect(c.categoryId, page) { if (page == null) overrides = runCatching { Core.engine.listOverrides(sid, "category", c.categoryId) }.getOrNull() ?: overrides }
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    PushPage(page == "name", onBack = { page = null }, swipeBack = !dirty) {
        FlowTextEditPage("$noun name", c.name, c.name, "Projects", onDismiss = { page = null }, onDirty = { dirty = it }, transform = { uniffi.cl_ffi.plainName(it) }) { v ->
            runCatching { Core.engine.updateCategory(sid, c.categoryId, v, null, null) }.fold({ FlowSnack.show("Renamed to $v"); null }, { it.adminMessage("Couldn't rename") })
        }
    }
    PushPage(page == "look", onBack = { page = null }) { CategoryLookPage(sid, c, onDismiss = { page = null }) }
    PushPage(page == "advanced", onBack = { page = null }, swipeBack = !dirty) {
        AdvancedPermissionsPage(server, "category", c.categoryId, kind, c.name, null, onDismiss = { page = null }, onDirty = { dirty = it })
    }
    when (sheet) {
        "icon" -> ChannelIconSheet(c.iconName, { picked ->
            sheet = null
            val before = c.iconName
            flowWrite("Couldn't change the icon") {
                Core.engine.updateCategory(sid, c.categoryId, null, picked ?: "", null)
                FlowSnack.show("Icon changed", "Undo") { flowWrite("Couldn't undo") { Core.engine.updateCategory(sid, c.categoryId, null, before ?: "", null) } }
            }
        }, { sheet = null })
        "parent" -> {
            val options = buildList {
                add(ChannelPlace(null, "Top level (its own category)", false))
                topLevelCategories(all).filter { it.kind == "text" && it.categoryId != c.categoryId }.forEach { add(ChannelPlace(it.categoryId, it.name, false)) }
            }
            PlacePickerSheet(options, parent?.categoryId, "Sits in", { to ->
                val before = parent?.categoryId
                if (to != before) flowWrite("Couldn't move ‘${c.name}’. It's back where it was.") {
                    if (to == null) Core.engine.moveSubcategoryToTop(sid, c.categoryId) else Core.engine.updateCategory(sid, c.categoryId, null, null, to)
                    FlowSnack.show(if (to == null) "${c.name} is now a category" else "${c.name} is now inside ${options.firstOrNull { it.id == to }?.label}", "Undo") {
                        flowWrite("Couldn't undo") { if (before == null) Core.engine.moveSubcategoryToTop(sid, c.categoryId) else Core.engine.updateCategory(sid, c.categoryId, null, null, before) }
                    }
                }
            }, { sheet = null })
        }
        "delete" -> CategoryDeleteSheet(sid, c, onOrganise = { sheet = null; onDismiss(); onOrganise() }, onDeleted = onDismiss) { sheet = null }
    }
    FlowPage(c.name, "$noun settings", onBack = onDismiss) {
        FlowHeaderCard(c.name, if (isSub) "Sub-category · inside ${parent!!.name}" else if (kind == "huddle") "Calls category" else "Category") {
            val own = channelIconOf(c.iconName)
            if (own != null) ClIcon(own, 24.dp, Cl.Colors.lume)
            else if (isSub && c.iconEmoji != null) ClText(c.iconEmoji!!, TextStyle(fontSize = 24.sp, lineHeight = 28.sp)) else ClIcon(if (kind == "huddle") ClIcons.Volume else ClIcons.Folder, 24.dp, Cl.Colors.lume)
        }
        FlowGroup("Overview") {
            FlowItem("Name", c.name, icon = ClIcons.Edit, first = true) { page = "name" }
            if (isSub) FlowItem("Icon", c.iconName?.let { it } ?: if (c.iconEmoji != null) "${c.iconEmoji} (retired emoji)" else "None", icon = channelIconOf(c.iconName) ?: ClIcons.Folder, trailing = if (c.iconName != null || c.iconEmoji != null) ({ ClButton("Remove", {
                val before = c.iconName
                flowWrite("Couldn't remove the icon") { Core.engine.updateCategory(sid, c.categoryId, null, "", null); FlowSnack.show("Icon removed", "Undo") { flowWrite("Couldn't undo") { Core.engine.updateCategory(sid, c.categoryId, null, before ?: "", null) } } }
            }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Link) }) else null) { sheet = "icon" }
            // DIVIDER CATEGORY: top-level only, an API that knows it.
            if (!isSub && tree?.categoryLookSupported == true) FlowItem("Looks like", c.headerStyle?.let { st -> "Divider · " + (STYLE_NAMES.firstOrNull { it.first == st }?.second ?: st) } ?: "Category", icon = ClIcons.Minimize) { page = "look" }
        }
        // Where it sits: only an API with sub-categories, only text categories, and a category that holds
        // sub-categories itself can't become one (one level deep).
        // Desktop: "Sits in" is hidden while the divider look is on (a divider category stays top-level).
        if (v2 && kind == "text" && c.headerStyle == null && (isSub || !hasSubs) && topLevelCategories(all).any { it.kind == "text" && it.categoryId != c.categoryId })
            FlowGroup("Placement") {
                FlowItem("Sits in", parent?.name ?: "Top level", icon = ClIcons.Folder, first = true) { sheet = "parent" }
            }
        AccessInline(server, "category", c.categoryId, kind, c.name, parent?.name, refresh = page) { page = "advanced" }
        FlowGroup {
            FlowItem("Copy ${noun.lowercase()} ID", icon = ClIcons.Copy, first = true, chevron = false) { clipboard.setText(androidx.compose.ui.text.AnnotatedString(c.categoryId)); FlowSnack.show("ID copied") }
        }
        FlowGroup(danger = true) { FlowItem("Delete ${noun.lowercase()}", icon = ClIcons.Delete, first = true, danger = true, chevron = false) { sheet = "delete" } }
        FlowEndSpace()
    }
}

/**
 * Delete a category / sub-category, decided first (core `category_delete_check`, desktop
 * categoryDelete.ts). Blocked (a private category that still holds sub-categories, server 409):
 * no Delete at all — it says why and offers Organise to move the sub-categories out.
 */
@Composable
internal fun CategoryDeleteSheet(serverId: String, cat: CategoryFfi, onOrganise: (() -> Unit)?, onDeleted: () -> Unit = {}, onDismiss: () -> Unit) {
    var c by remember(cat.categoryId) { mutableStateOf<CategoryDeleteConfirmFfi?>(null) }
    LaunchedEffect(cat.categoryId) {
        c = runCatching { Core.engine.categoryDeleteCheck(serverId, cat.categoryId) }.getOrElse { CategoryDeleteConfirmFfi("Delete \"${cat.name}\"?", "Channels inside will become uncategorized.", null, false) }
    }
    val conf = c ?: return
    if (!conf.blocked) FlowConfirmSheet(conf.title, conf.message, "Delete", hint = conf.hint, onConfirm = {
        flowWrite("Failed to delete ${cat.name}") { Core.engine.deleteCategory(serverId, cat.categoryId); FlowSnack.show("Deleted ${cat.name}") }
        onDeleted()
    }, onDismiss = onDismiss)
    else chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 18.dp).padding(bottom = 18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) { ClIcon(ClIcons.Lock, 18.dp, Cl.Colors.glow); ClText(conf.title, Cl.Roles.modalTitle) }
            ClText(conf.message, Cl.Roles.bodySm, ClTone.Secondary)
            // The core's hint names desktop's menu item; on the phone the fix lives in Organise / "Sits in".
            ClText("In Organise channels, move each sub-category into another category, or tap it and choose “Make it a category”.", Cl.Roles.caption, ClTone.Tertiary)
            if (onOrganise != null) ClButton("Organise channels", { closer.close(); onOrganise() }, Modifier.fillMaxWidth(), fullWidth = true)
            ClButton("Got it", { closer.close() }, Modifier.fillMaxWidth(), variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}

/** Change a top-level category's look (ordinary ⇄ divider category, style, colour) — saved with one PATCH. */
@Composable
internal fun CategoryLookPage(sid: String, c: CategoryFfi, onDismiss: () -> Unit) {
    var look by remember(c.categoryId) { mutableStateOf(c.headerStyle) }
    var color by remember(c.categoryId) { mutableStateOf(c.headerColor) }
    val dirty = look != c.headerStyle || (look != null && color != c.headerColor)
    var saving by remember { mutableStateOf(false) }
    val leave = rememberDiscardGuard(dirty && !saving, {}, onDismiss)
    val scope = rememberCoroutineScope()
    FlowPage("Looks like", c.name, onBack = leave, bottomBar = {
        ClButton(if (saving) "Saving…" else "Save", {
            scope.launch {
                saving = true
                runCatching { Core.engine.setCategoryLook(sid, c.categoryId, look, if (look != null) color else null) }
                    .onSuccess { FlowSnack.show(if (look != null) "${c.name} is now a divider category" else "${c.name} is an ordinary category again"); onDismiss() }
                    .onFailure { FlowSnack.show(it.adminMessage("Couldn't change how ${c.name} looks")) }
                saving = false
            }
        }, Modifier.fillMaxWidth(), enabled = dirty && !saving, loading = saving, fullWidth = true)
    }) {
        CategoryLookEditor(c.name, look, color, { look = it }, { color = it })
        FlowEndSpace()
    }
}
