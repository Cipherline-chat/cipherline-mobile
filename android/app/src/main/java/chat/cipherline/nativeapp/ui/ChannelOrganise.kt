package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.PushPage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.CategoryFfi
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.ChannelTreeFfi
import uniffi.cl_ffi.DividerFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ServerFfi

// ORGANISE CHANNELS (docs/design/channel-flows.md §5.3): the ONE place where the channel list is
// arranged. Full width (no server rail), every row has a 48 dp ≡ handle that drags at once (no
// long-press guess), a drop line between rows, an "into" highlight on category / sub-category rows,
// (accent drop line / "into" highlight, no text over the list); a refused drop says why in the snackbar. Tap a row for its
// actions (settings, Move to…, delete); "+" on a category / sub-category adds there; "+ Add" at the
// bottom adds at the top level. TalkBack: Move up / Move down / Move to… on every row. The engine is
// the core's (channel_layout.rs): drop planner, allowed-check, optimistic writes with rollback.

/** The one-line "Drag ≡ to reorder…" helper at the top of Organise (owner asked; off by default). */
internal const val ORGANISE_HELPER = false

private val CatLabel = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 12.sp, lineHeight = 16.sp, letterSpacing = 1.sp)
private val SubLabel = TextStyle(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(500), fontSize = 15.sp, lineHeight = 19.sp)

/** One row of the Organise list. [key] = the core's layout key (`cat:` `sub:` `ch:` `div:`) or a decoration. */
private class OrgRow(val key: String, val depth: Int, val label: String, val sub: String? = null, val channel: ChannelFfi? = null, val category: CategoryFfi? = null, val divider: DividerFfi? = null, val container: String? = null)

private fun orgRows(t: ChannelTreeFfi, cats: List<CategoryFfi>): List<OrgRow> {
    val out = ArrayList<OrgRow>()
    out.add(OrgRow("top-zone", 0, "Top of the list"))
    t.top.forEach { l -> l.channel?.let { out.add(OrgRow(l.key, 0, it.name, channel = it)) }; l.divider?.let { out.add(OrgRow(l.key, 0, it.label ?: "", divider = it)) } }
    t.categories.forEach { sec ->
        val c = sec.category
        out.add(OrgRow(sec.key, 0, c.name, category = c))
        if (sec.items.isEmpty()) out.add(OrgRow("empty:cat:${c.categoryId}", 1, "Empty", container = sec.key))
        sec.items.forEach { i ->
            i.leaf?.let { l -> l.channel?.let { out.add(OrgRow(l.key, 1, it.name, channel = it)) }; l.divider?.let { out.add(OrgRow(l.key, 1, it.label ?: "", divider = it)) } }
            i.sub?.let { s ->
                out.add(OrgRow(s.key, 1, s.category.name, sub = "${s.items.count { it.channel != null }} channel${if (s.items.count { it.channel != null } == 1) "" else "s"}", category = s.category))
                if (s.items.isEmpty()) out.add(OrgRow("empty:sub:${s.category.categoryId}", 2, "Empty", container = s.key))
                s.items.forEach { l -> l.channel?.let { out.add(OrgRow(l.key, 2, it.name, channel = it)) }; l.divider?.let { out.add(OrgRow(l.key, 2, it.label ?: "", divider = it)) } }
            }
        }
    }
    // The Calls block as the list draws it (core `callsRows`): Calls categories (ordinary or divider look),
    // Calls dividers and channels. Calls items move with "Move to…" (desktop drags them in its Calls panel).
    if (t.callsRows.isNotEmpty()) {
        out.add(OrgRow("calls-header", 0, "Calls"))
        t.callsRows.forEach { r ->
            val depth = if (r.section != null && r.header == null) 1 else 0
            r.header?.let { c -> out.add(OrgRow("hcat:" + c.categoryId, 0, c.name, category = c)) }
            r.divider?.let { d -> out.add(OrgRow("cdiv:" + d.dividerId, depth, d.label ?: "", divider = d, container = r.section)) }
            r.channel?.let { ch -> out.add(OrgRow("call:" + ch.channelId, depth, ch.name, sub = ch.categoryId?.let { id -> cats.firstOrNull { c -> c.categoryId == id }?.let { c -> "in " + categoryPickLabel(cats, c) } }, channel = ch)) }
        }
    }
    return out
}

private fun draggable(key: String) = key.startsWith("ch:") || key.startsWith("div:") || key.startsWith("sub:") || key.startsWith("cat:")

/** Server Settings → Channels shows the same thing in place (no top bar of its own). */
@Composable
internal fun OrganisePage(server: ServerFfi, onDismiss: () -> Unit, embedded: Boolean = false) {
    val sid = server.serverId
    var tree by remember { mutableStateOf(Core.engine.serverChannelTree(sid)) }
    var cats by remember { mutableStateOf(Core.engine.serverLayout(sid)?.categories.orEmpty()) }
    LaunchedEffect(sid) {
        launch { runCatching { Core.engine.refreshServerLayout(sid) }; tree = withContext(Dispatchers.IO) { Core.engine.serverChannelTree(sid) } }
        Core.events.collect { e ->
            if (e is EngineEventFfi.ServersChanged || e is EngineEventFfi.ConversationsChanged) {
                tree = withContext(Dispatchers.IO) { Core.engine.serverChannelTree(sid) }
                cats = withContext(Dispatchers.IO) { Core.engine.serverLayout(sid)?.categories.orEmpty() }
            }
        }
    }
    // pages / sheets this page opens
    var createChannel by remember { mutableStateOf<Pair<String?, String>?>(null) }
    var createCategory by remember { mutableStateOf<String?>(null) }   // "" = top level, id = sub-category of
    var editChannel by remember { mutableStateOf<ChannelFfi?>(null) }
    var editCategory by remember { mutableStateOf<CategoryFfi?>(null) }
    var editDivider by remember { mutableStateOf<DividerEditTarget?>(null) }
    var rowSheet by remember { mutableStateOf<String?>(null) }
    var addSheet by remember { mutableStateOf<String?>(null) }         // "top" | "cat:<id>" | "sub:<id>"
    var moveKey by remember { mutableStateOf<String?>(null) }
    var deleteCat by remember { mutableStateOf<CategoryFfi?>(null) }
    var deleteDiv by remember { mutableStateOf<DividerFfi?>(null) }
    var deleteCh by remember { mutableStateOf<ChannelFfi?>(null) }
    var dirty by remember { mutableStateOf(false) }
    var createCallsCategory by remember { mutableStateOf(false) }
    var fixChannel by remember { mutableStateOf<Pair<ChannelFfi, String>?>(null) }
    PushPage(createChannel, onBack = { createChannel = null }, swipeBack = !dirty) { (cid, k) ->
        ChannelCreatePage(server, cid, k, onDismiss = { createChannel = null }, onDirty = { dirty = it }) { made ->
            createChannel = null
            // Something was not applied (or it could not be made private): land in its settings, saying what.
            if (made.needsAccess != null) TreeWrites.launch {
                runCatching { Core.engine.refreshServerLayout(sid) }
                Core.engine.serverLayout(sid)?.channels?.firstOrNull { it.channelId == made.id }?.let { fixChannel = it to made.needsAccess } ?: FlowSnack.show(made.needsAccess)
            }
            else FlowSnack.show("Created ${if (made.kind == "text") "#" else ""}${made.name}", "Create another") { createChannel = made.categoryId to made.kind }
        }
    }
    PushPage(createCategory, onBack = { createCategory = null }, swipeBack = !dirty) { p ->
        CategoryCreatePage(server, p.ifEmpty { null }, tree?.layoutSupported == true, onDismiss = { createCategory = null }, onDirty = { dirty = it })
    }
    PushPage(createCallsCategory, onBack = { createCallsCategory = false }, swipeBack = !dirty) {
        CategoryCreatePage(server, null, tree?.layoutSupported == true, onDismiss = { createCallsCategory = false }, onDirty = { dirty = it }, startCalls = true)
    }
    PushPage(fixChannel, onBack = { fixChannel = null }) { (c, msg) -> ChannelSettingsPage(server, c, onDismiss = { fixChannel = null }, startOnAccess = msg) }
    PushPage(editChannel, onBack = { editChannel = null }) { c -> ChannelSettingsPage(server, c, onDismiss = { editChannel = null }) }
    PushPage(editCategory, onBack = { editCategory = null }) { c -> CategorySettingsPage(server, c, onDismiss = { editCategory = null }, onOrganise = {}) }
    PushPage(editDivider, onBack = { editDivider = null }, swipeBack = !dirty) { DividerEditorPage(server, it, onDismiss = { editDivider = null }, onDirty = { d -> dirty = d }) }
    val t = tree
    if (t != null) {
        rowSheet?.let { k -> OrgRowSheet(server, t, cats, k, onDismiss = { rowSheet = null },
            onSettingsChannel = { editChannel = it }, onSettingsCategory = { editCategory = it }, onEditDivider = { editDivider = DividerEditTarget(it.container, null, it, calls = it.listKind == "calls") },
            onMove = { moveKey = it }, onAdd = { addSheet = it }, onDeleteChannel = { deleteCh = it }, onDeleteCategory = { deleteCat = it }, onDeleteDivider = { deleteDiv = it }) }
        // The one Add menu (CreateMenu.kt) — the same entries as the channel list's + buttons.
        addSheet?.let { where ->
            val w = if (where == "top" || where == "calls") where else "cat:" + where.substringAfter(':')
            val acts = TreeActions(
                createChannel = { cid -> createChannel = cid to "text" },
                createCategory = { createCategory = "" },
                createSub = { pid -> createCategory = pid },
                addDivider = { cid -> editDivider = DividerEditTarget(cid, cid?.let { id -> cats.firstOrNull { it.categoryId == id }?.name }, null) },
                editCategory = { c, _ -> editCategory = c }, editDivider = { d -> editDivider = DividerEditTarget(d.container, null, d, calls = d.listKind == "calls") },
                move = { moveKey = it }, delete = { deleteCat = it }, deleteDivider = { deleteDiv = it },
                createCallsChannel = { cid -> createChannel = cid to "huddle" },
                createCallsCategory = { createCallsCategory = true },
                addCallsDivider = { cid -> editDivider = DividerEditTarget(cid, cid?.let { id -> cats.firstOrNull { it.categoryId == id }?.name }, null, calls = true) },
            )
            CreateHereSheet(sid, w, if (where == "top") "Add to the list" else if (where == "calls") "Add to Calls" else "Add to ${treeKeyLabel(t, where).ifEmpty { cats.firstOrNull { it.categoryId == where.substringAfter(':') }?.name ?: "" }}", acts, onDismiss = { addSheet = null })
        }
        moveKey?.let { k -> if (callsRow(t, k) != null) CallsMoveSheet(sid, t, k, treeKeyLabel(t, k).ifEmpty { "divider" }) { moveKey = null } else MoveSheet(sid, k, treeKeyLabel(t, k)) { moveKey = null } }
    }
    deleteCat?.let { c -> CategoryDeleteSheet(sid, c, onOrganise = null) { deleteCat = null } }
    deleteDiv?.let { d -> FlowConfirmSheet(d.label?.let { "Delete the \"$it\" divider?" } ?: "Delete this divider?", "Only the divider goes; channels stay where they are.", "Delete divider", onConfirm = {
        flowWrite("Couldn't delete that divider. It's back in the list.") { Core.engine.deleteDivider(sid, d.dividerId) }
    }) { deleteDiv = null } }
    deleteCh?.let { c -> FlowConfirmSheet("Delete #${c.name}?", "This channel will be permanently removed, with its messages and pins.", "Delete channel", onConfirm = {
        flowWrite("Couldn't delete #${c.name}. It's back in the list.") { Core.engine.deleteChannel(sid, c.channelId); FlowSnack.show("Deleted #${c.name}") }
    }) { deleteCh = null } }

    val body: @Composable (Modifier) -> Unit = { m ->
        if (t == null) ClText("Loading channels…", Cl.Roles.caption, ClTone.Tertiary, modifier = m.padding(20.dp))
        else if (!t.canManage) ClText("You need Manage Channels to organise this server's channels.", Cl.Roles.bodySm, ClTone.Secondary, modifier = m.padding(20.dp))
        else OrganiseList(server, t, cats, onRow = { rowSheet = it }, onAdd = { addSheet = it }, onEditChannel = { editChannel = it }, modifier = m)
    }
    if (embedded) Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClButton("Add", { addSheet = "top" }, icon = ClIcons.Plus, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm)
        }
        body(Modifier.weight(1f))
    } else Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Organise channels", server.name, onBack = onDismiss, right = { ClButton("Done", onDismiss, variant = ClButtonVariant.Link) })
        Box(Modifier.weight(1f).fillMaxWidth()) { body(Modifier.fillMaxSize()) }
        Column(Modifier.fillMaxWidth().background(Cl.Colors.abyss).navigationBarsPadding().padding(horizontal = 14.dp, vertical = 10.dp)) {
            ClButton("Add", { addSheet = "top" }, Modifier.fillMaxWidth(), icon = ClIcons.Plus, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}


/** Why a drop was refused, in words (shown in the snackbar after a refused drop). */
private fun dropWords(t: ChannelTreeFfi, active: String, target: DropTarget?, ok: Boolean): String {
    val what = treeKeyLabel(t, active).ifEmpty { "it" }
    if (target == null) return "Drag $what onto a spot. Let go to drop it there."
    if (!ok) return when {
        active.startsWith("sub:") && (target.into || target.over.startsWith("sub:") || treeOwnersSub(t)[target.over] != null) -> "Sub-categories can't go inside other sub-categories (one level only)."
        active.startsWith("cat:") -> "Categories only move up and down."
        !t.layoutSupported && (target.into) -> "This server doesn't support sub-categories yet."
        else -> "It can't go there."
    }
    if (target.catOrder != null) return "Move the $what category here"
    val label = when {
        target.over == "end:top" -> "the top of the list"
        else -> treeKeyLabel(t, target.over).ifEmpty { "there" }
    }
    return if (target.into) "Into $label" else (if (target.after) "After " else "Before ") + label
}

/** key → the sub-category key that holds it (for "can't nest" wording). */
private fun treeOwnersSub(t: ChannelTreeFfi): Map<String, String> {
    val m = HashMap<String, String>()
    t.categories.forEach { c -> c.items.forEach { i -> i.sub?.let { s -> s.items.forEach { l -> m[l.key] = s.key } } } }
    return m
}

@Composable
private fun OrganiseList(server: ServerFfi, t: ChannelTreeFfi, cats: List<CategoryFfi>, onRow: (String) -> Unit, onAdd: (String) -> Unit, onEditChannel: (ChannelFfi) -> Unit, modifier: Modifier) {
    val sid = server.serverId
    val rows = remember(t, cats) { orgRows(t, cats) }
    val order = remember(rows) { rows.map { it.key } }
    val listState = rememberLazyListState()
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val haptics = androidx.compose.ui.platform.LocalHapticFeedback.current
    val density = androidx.compose.ui.platform.LocalDensity.current
    val still = LocalReduceMotion.current
    var dragKey by remember { mutableStateOf<String?>(null) }
    var dragY by remember { mutableStateOf(0f) }
    var target by remember { mutableStateOf<DropTarget?>(null) }
    var targetOk by remember { mutableStateOf(false) }
    var viewportH by remember { mutableStateOf(0f) }
    val tNow by rememberUpdatedState(t)
    val orderNow by rememberUpdatedState(order)
    fun itemAt(y: Float) = listState.layoutInfo.visibleItemsInfo.firstOrNull { y >= it.offset && y < it.offset + it.size }
    fun computeTarget(active: String, y: Float): DropTarget? {
        val tr = tNow
        val info = itemAt(y) ?: return null
        val raw = info.key as? String ?: return null
        val key = raw.removePrefix("empty:")
        val after = (y - info.offset) / info.size.coerceAtLeast(1) >= 0.5f
        if (active.startsWith("cat:")) {
            // A category moves in the top-level order (desktop /categories/reorder).
            val over = treeOwners(tr)[key] ?: return null
            val me = active.removePrefix("cat:")
            if (over == me) return null
            val tops = tr.categories.map { it.category.categoryId }
            val rest = tops.filter { it != me }.toMutableList()
            val placeAfter = if (key == "cat:$over") after else tops.indexOf(over) > tops.indexOf(me)
            rest.add(rest.indexOf(over) + if (placeAfter) 1 else 0, me)
            if (rest == tops) return null
            val next = rest.getOrNull(rest.indexOf(me) + 1)
            val lastText = orderNow.lastOrNull { draggable(it) } ?: return null
            return if (next != null) DropTarget("cat:$next", false, false, rest) else DropTarget(lastText, true, false, rest)
        }
        return when {
            raw == "top-zone" -> tr.top.firstOrNull()?.let { DropTarget(it.key, false, false) } ?: DropTarget("end:top", true, false, lineKey = "top-zone", lineAfter = true)
            raw.startsWith("empty:") -> DropTarget(raw.removePrefix("empty:"), true, true)
            key.startsWith("ch:") || key.startsWith("div:") -> DropTarget(key, after, false)
            key.startsWith("sub:") -> DropTarget(key, after, !active.startsWith("sub:"))
            key.startsWith("cat:") -> DropTarget(key, true, true)
            else -> null
        }
    }
    LaunchedEffect(target, dragKey) {
        val tg = target; val a = dragKey
        targetOk = if (tg == null || a == null) false else if (tg.catOrder != null) true else withContext(Dispatchers.IO) { Core.engine.layoutDropAllowed(sid, a, tg.over, tg.after) }
        if (targetOk) haptics.performHapticFeedback(androidx.compose.ui.hapticfeedback.HapticFeedbackType.SegmentTick)
    }
    fun drop() {
        val active = dragKey ?: return
        val tg = target; val ok = targetOk
        dragKey = null; target = null
        if (tg == null) return
        if (!ok) { haptics.performHapticFeedback(androidx.compose.ui.hapticfeedback.HapticFeedbackType.Reject); FlowSnack.show(dropWords(tNow, active, tg, false)); return }
        TreeWrites.launch {
            runCatching { if (tg.catOrder != null) { Core.engine.reorderTopCategories(sid, tg.catOrder); true } else Core.engine.applyLayoutDrop(sid, active, tg.over, tg.after) }
                .onSuccess { if (it) haptics.performHapticFeedback(androidx.compose.ui.hapticfeedback.HapticFeedbackType.Confirm) }
                .onFailure { FlowSnack.show(it.adminMessage("Couldn't move that. It's back where it was.")) }
        }
    }
    val edgePx = with(density) { 72.dp.toPx() }
    LaunchedEffect(dragKey) {
        val active = dragKey ?: return@LaunchedEffect
        while (dragKey == active) {
            val speed = when {
                dragY < edgePx -> -((edgePx - dragY) / edgePx).coerceIn(0f, 1f) * 18f
                dragY > viewportH - edgePx -> ((dragY - (viewportH - edgePx)) / edgePx).coerceIn(0f, 1f) * 18f
                else -> 0f
            }
            if (speed != 0f) { listState.scrollBy(with(density) { speed.dp.toPx() } / 2f); target = computeTarget(active, dragY) }
            delay(16)
        }
    }
    // TalkBack / one-hand: Move up / Move down straight from the row (the core's own targets).
    fun quickMove(key: String, up: Boolean) {
        if (key.startsWith("cat:")) {
            val tops = t.categories.map { it.category.categoryId }; val i = tops.indexOf(key.removePrefix("cat:")); val j = if (up) i - 1 else i + 1
            if (i < 0 || j !in tops.indices) return
            val ids = tops.toMutableList().also { val x = it[i]; it[i] = it[j]; it[j] = x }
            TreeWrites.launch { runCatching { Core.engine.reorderTopCategories(sid, ids) }.onFailure { FlowSnack.show(it.adminMessage("Couldn't move that category.")) } }
            return
        }
        TreeWrites.launch {
            val m = withContext(Dispatchers.IO) { Core.engine.layoutMoveTargets(sid, key) }.firstOrNull { it.label == if (up) "Move up" else "Move down" } ?: return@launch
            runCatching { Core.engine.applyLayoutDrop(sid, key, m.over, m.after) }.onFailure { FlowSnack.show(it.adminMessage("Couldn't move that. It's back where it was.")) }
        }
    }
    Box(modifier) {
        LazyColumn(state = listState, contentPadding = PaddingValues(bottom = 96.dp), userScrollEnabled = dragKey == null,
            modifier = Modifier.fillMaxSize().onGloballyPositioned { viewportH = it.size.height.toFloat() }) {
            // Owner question pending: keep this one-line helper? Off by default; flip ORGANISE_HELPER.
            if (ORGANISE_HELPER) item(key = "intro") {
                ClText(if (t.layoutSupported) "Drag ≡ to reorder. Drop a channel onto a sub-category to put it inside." else "Drag ≡ to reorder channels and categories.",
                    Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 2.dp))
            }
            rows.forEach { r ->
                item(key = r.key) {
                    val m = Modifier.orgDropMark(r.key, dragKey, if (targetOk) target else null)
                    when {
                        // The top of the list is only a label when something is there (or a drag could land there).
                        r.key == "top-zone" -> if (t.top.isNotEmpty() || dragKey != null) SectionLabel("Top of the list", m) else Box(m.fillMaxWidth().height(8.dp))
                        r.key == "calls-header" -> SectionLabel("Calls", m, ClIcons.Volume, onAdd = { onAdd("calls") })
                        r.key.startsWith("empty:") -> EmptyRow(r, m)
                        r.key.startsWith("call:") -> CallRow(r, m) { r.channel?.let(onEditChannel) }
                        r.key.startsWith("hcat:") || r.key.startsWith("cdiv:") -> CallsOrgRow(r, m, onTap = { onRow(r.key) }, onAdd = if (r.key.startsWith("hcat:")) ({ onAdd(r.key) }) else null)
                        else -> DragRow(r, t.layoutSupported, m, dragging = dragKey == r.key,
                            onTap = { onRow(r.key) }, onAdd = if (r.key.startsWith("cat:") || r.key.startsWith("sub:")) ({ onAdd(r.key) }) else null,
                            onMoveUp = { quickMove(r.key, true) }, onMoveDown = { quickMove(r.key, false) },
                            onDragStart = { localY ->
                                val info = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.key == r.key } ?: return@DragRow
                                dragKey = r.key; dragY = info.offset + localY; target = null
                                haptics.performHapticFeedback(androidx.compose.ui.hapticfeedback.HapticFeedbackType.LongPress)
                            },
                            onDrag = { dy -> dragY += dy; dragKey?.let { target = computeTarget(it, dragY) } },
                            onDragEnd = { drop() }, onDragCancel = { dragKey = null; target = null })
                    }
                }
            }
        }
        dragKey?.let { k ->
            DragGhost(treeKeyLabel(t, k), Modifier.align(Alignment.TopStart).offset { androidx.compose.ui.unit.IntOffset(with(density) { 20.dp.roundToPx() }, (dragY - with(density) { 104.dp.toPx() }).toInt()) }.shadow(10.dp, RoundedCornerShape(10.dp)))
        }
    }
}

/** Drop line / "into" highlight on the row a drag would land on; the row in your hand fades. */
private fun Modifier.orgDropMark(key: String, dragKey: String?, t: DropTarget?): Modifier {
    var m = this
    if (dragKey == key) m = m.graphicsLayer { alpha = 0.3f }
    if (t == null || dragKey == null) return m
    val intoKey = if (key.startsWith("empty:")) key.removePrefix("empty:") else key
    if (t.into && (t.over == key || (key.startsWith("empty:") && t.over == intoKey))) return m.padding(horizontal = 6.dp).background(Cl.Colors.lumeTint, RoundedCornerShape(12.dp)).border(2.dp, Cl.Colors.lume, RoundedCornerShape(12.dp))
    if (!t.into && t.lineKey == key) return m.drawWithContent {
        drawContent()
        val y = if (t.lineAfter) size.height - 2.dp.toPx() else 2.dp.toPx()
        drawCircle(Cl.Colors.lume, 5.dp.toPx(), Offset(12.dp.toPx(), y))
        drawLine(Cl.Colors.lume, Offset(12.dp.toPx(), y), Offset(size.width - 12.dp.toPx(), y), 3.dp.toPx(), cap = androidx.compose.ui.graphics.StrokeCap.Round)
    }
    return m
}

@Composable
private fun SectionLabel(text: String, m: Modifier, icon: ClIconData? = null, onAdd: (() -> Unit)? = null) {
    Row(m.fillMaxWidth().heightIn(min = 40.dp).padding(start = 16.dp, end = if (onAdd != null) 4.dp else 16.dp).padding(top = 12.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(Modifier.weight(1f).semantics(mergeDescendants = true) { heading() }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            icon?.let { ClIcon(it, 13.dp, Cl.Colors.faint) }
            ClText(text, CatLabel, ClTone.Tertiary, uppercase = true)
        }
        if (onAdd != null) Box(Modifier.size(48.dp).clip(CircleShape).clickable(onClickLabel = "Add to $text", onClick = onAdd).semantics { contentDescription = "Add to $text" }, contentAlignment = Alignment.Center) {
            ClIcon(ClIcons.Plus, 18.dp, Cl.Colors.muted)
        }
    }
}

@Composable
private fun EmptyRow(r: OrgRow, m: Modifier) {
    Box(m.fillMaxWidth().padding(start = (16 + r.depth * 20).dp, end = 16.dp, top = 2.dp, bottom = 6.dp)) {
        ClText("Empty — drag a channel here, or tap +", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.fillMaxWidth().border(1.dp, Cl.Colors.border, RoundedCornerShape(10.dp)).padding(horizontal = 12.dp, vertical = 12.dp))
    }
}

@Composable
private fun CallsOrgRow(r: OrgRow, m: Modifier, onTap: () -> Unit, onAdd: (() -> Unit)?) {
    val cat = r.category
    Row(m.fillMaxWidth().heightIn(min = 56.dp).then(if (cat != null) Modifier.background(Cl.Colors.deep) else Modifier)
        .semantics(mergeDescendants = true) { contentDescription = r.divider?.a11y ?: "${r.label}, Calls category" },
        verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).heightIn(min = 56.dp).clickable(onClickLabel = "Options", onClick = onTap).padding(start = 16.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            repeat(r.depth) { Box(Modifier.width(20.dp).height(40.dp)) { Box(Modifier.padding(start = 4.dp).width(1.dp).fillMaxHeight().background(Cl.Colors.border)) } }
            when {
                r.divider != null -> Box(Modifier.weight(1f)) { DividerVisual(r.divider.style, r.divider.label, null, r.divider.drawColor, compact = true) }
                cat?.headerStyle != null -> { ClIcon(ClIcons.Volume, 16.dp, Cl.Colors.faint); Box(Modifier.weight(1f)) { DividerVisual(cat.headerStyle!!, cat.name, null, cat.headerDrawColor, compact = true) } }
                else -> { ClIcon(channelIconOf(cat?.iconName) ?: ClIcons.Volume, 16.dp, Cl.Colors.faint); ClText(r.label, CatLabel, ClTone.Secondary, uppercase = true, maxLines = 2, modifier = Modifier.weight(1f)) }
            }
        }
        if (onAdd != null) Box(Modifier.size(48.dp).clip(CircleShape).clickable(onClickLabel = "Add to ${r.label}", onClick = onAdd).semantics { contentDescription = "Add to ${r.label}" }, contentAlignment = Alignment.Center) {
            ClIcon(ClIcons.Plus, 18.dp, Cl.Colors.lume)
        }
        Box(Modifier.width(16.dp))
    }
}

@Composable
private fun CallRow(r: OrgRow, m: Modifier, onClick: () -> Unit) {
    Row(m.fillMaxWidth().heightIn(min = 56.dp).clickable(onClickLabel = "Channel settings", onClick = onClick).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        ClIcon(channelIconOf(r.channel?.iconName) ?: ClIcons.Volume, 18.dp, Cl.Colors.faint)
        Column(Modifier.weight(1f)) {
            ClText(r.label, Cl.Roles.rowTitle, maxLines = 1)
            ClText(r.sub ?: "No category", Cl.Roles.rowSub, ClTone.Tertiary, maxLines = 1)
        }
        ClIcon(ClIcons.ChevronRight, 18.dp, Cl.Colors.faint)
    }
}

/** A draggable row: indent guide by depth, icon, label, "+" (containers), and the ≡ handle. */
@Composable
private fun DragRow(r: OrgRow, v2: Boolean, m: Modifier, dragging: Boolean, onTap: () -> Unit, onAdd: (() -> Unit)?, onMoveUp: () -> Unit, onMoveDown: () -> Unit,
                    onDragStart: (Float) -> Unit, onDrag: (Float) -> Unit, onDragEnd: () -> Unit, onDragCancel: () -> Unit) {
    val isCat = r.key.startsWith("cat:")
    val isSub = r.key.startsWith("sub:")
    val canDrag = v2 || r.key.startsWith("ch:") || isCat
    val kindWord = when { isCat -> "category"; isSub -> "sub-category"; r.divider != null -> "divider"; else -> "channel" }
    val desc = when { r.divider != null -> r.divider.a11y; isCat -> "${r.label}, category"; isSub -> "${r.label}, sub-category"; else -> "${r.label}, channel" }
    Row(
        m.fillMaxWidth().height(IntrinsicSize.Min).heightIn(min = 56.dp)
            .then(if (isCat) Modifier.background(Cl.Colors.deep) else Modifier)
            .semantics(mergeDescendants = true) {
                contentDescription = desc
                customActions = buildList {
                    add(CustomAccessibilityAction("Options") { onTap(); true })
                    if (canDrag) { add(CustomAccessibilityAction("Move up") { onMoveUp(); true }); add(CustomAccessibilityAction("Move down") { onMoveDown(); true }) }
                    if (onAdd != null) add(CustomAccessibilityAction("Add here") { onAdd(); true })
                }
            },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(Modifier.weight(1f).fillMaxHeight().clickable(onClickLabel = "Options", onClick = onTap).padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            // Indent guides: one rule per level (a sub-category's rows sit on two).
            repeat(r.depth) { Box(Modifier.width(20.dp).fillMaxHeight()) { Box(Modifier.padding(start = 4.dp).width(1.dp).fillMaxHeight().background(Cl.Colors.border)) } }
            Row(Modifier.weight(1f).padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                when {
                    isCat -> ClIcon(if (r.category?.kind == "huddle") ClIcons.Volume else ClIcons.Folder, 16.dp, Cl.Colors.faint)
                    isSub -> channelIconOf(r.category?.iconName)?.let { ClIcon(it, 18.dp, Cl.Colors.muted) } ?: r.category?.iconEmoji?.let { ClText(it, TextStyle(fontSize = 17.sp, lineHeight = 20.sp)) } ?: ClIcon(ClIcons.Folder, 18.dp, Cl.Colors.muted)
                    r.divider != null -> {}
                    else -> ClIcon(channelIconOf(r.channel?.iconName) ?: ClIcons.Hash, 18.dp, Cl.Colors.faint)
                }
                if (r.divider != null) Box(Modifier.weight(1f)) { DividerVisual(r.divider.style, r.divider.label, r.divider.emoji, r.divider.drawColor, compact = true) }
                else Column(Modifier.weight(1f)) {
                    when {
                        // A DIVIDER CATEGORY shows its divider look (desktop CategoryHeading).
                        isCat && r.category?.headerStyle != null -> DividerVisual(r.category.headerStyle!!, r.label, null, r.category.headerDrawColor, compact = true)
                        isCat -> ClText(r.label, CatLabel, ClTone.Secondary, uppercase = true, maxLines = 2)
                        isSub -> ClText(r.label, SubLabel, maxLines = 2)
                        else -> ClText(r.label, Cl.Roles.rowTitle, ClTone.Secondary, maxLines = 2)
                    }
                    if (isSub) ClText("Sub-category" + (r.sub?.let { " · $it" } ?: ""), Cl.Roles.rowSub, ClTone.Tertiary)
                }
            }
        }
        if (onAdd != null) Box(Modifier.size(48.dp).clip(CircleShape).clickable(onClickLabel = "Add to ${r.label}", onClick = onAdd).semantics { contentDescription = "Add to ${r.label}" }, contentAlignment = Alignment.Center) {
            ClIcon(ClIcons.Plus, 18.dp, Cl.Colors.lume)
        }
        if (canDrag) Box(
            Modifier.size(width = 52.dp, height = 56.dp).fillMaxHeight()
                .pointerInput(r.key) {
                    detectDragGestures(
                        onDragStart = { onDragStart(it.y) },
                        onDrag = { ch, amount -> ch.consume(); onDrag(amount.y) },
                        onDragEnd = onDragEnd, onDragCancel = onDragCancel,
                    )
                }
                .semantics { contentDescription = "Drag to move this $kindWord" },
            contentAlignment = Alignment.Center,
        ) { DragHandleGlyph(if (dragging) Cl.Colors.lume else Cl.Colors.faint) }
        else Box(Modifier.width(16.dp))
    }
}

/** ≡ — three short bars (no glyph in the icon set reads as a handle). */
@Composable
private fun DragHandleGlyph(color: androidx.compose.ui.graphics.Color) {
    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) { repeat(3) { Box(Modifier.size(width = 18.dp, height = 2.dp).background(color, RoundedCornerShape(1.dp))) } }
}

/** Tap on an Organise row: what you can do with it. */
@Composable
private fun OrgRowSheet(server: ServerFfi, t: ChannelTreeFfi, cats: List<CategoryFfi>, key: String, onDismiss: () -> Unit,
                        onSettingsChannel: (ChannelFfi) -> Unit, onSettingsCategory: (CategoryFfi) -> Unit, onEditDivider: (DividerFfi) -> Unit,
                        onMove: (String) -> Unit, onAdd: (String) -> Unit, onDeleteChannel: (ChannelFfi) -> Unit, onDeleteCategory: (CategoryFfi) -> Unit, onDeleteDivider: (DividerFfi) -> Unit) {
    val id = key.substringAfter(':')
    val v2 = t.layoutSupported
    val channel = if (key.startsWith("ch:")) channelsUnderAll(t).firstOrNull { it.channelId == id } else null
    val cat = if (key.startsWith("cat:") || key.startsWith("sub:") || key.startsWith("hcat:")) cats.firstOrNull { it.categoryId == id } else null
    val div = if (key.startsWith("div:") || key.startsWith("cdiv:")) (dividersAll(t) + t.callsRows.mapNotNull { it.divider }).firstOrNull { it.dividerId == id } else null
    val isSub = key.startsWith("sub:")
    chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) { closer ->
        fun go(f: () -> Unit) { closer.close(); f() }
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 14.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(treeKeyLabel(t, key), Cl.Roles.sectionLabel, ClTone.Tertiary, modifier = Modifier.padding(start = 6.dp))
            FlowGroup {
                when {
                    channel != null -> {
                        FlowItem("Channel settings", icon = ClIcons.Sliders, first = true) { go { onSettingsChannel(channel) } }
                        FlowItem("Move to…", icon = ClIcons.Expand) { go { onMove(key) } }
                        FlowItem("Delete channel", icon = ClIcons.Delete, danger = true, chevron = false) { go { onDeleteChannel(channel) } }
                    }
                    div != null -> {
                        FlowItem("Edit divider", icon = ClIcons.Edit, first = true) { go { onEditDivider(div) } }
                        FlowItem("Move to…", icon = ClIcons.Expand) { go { onMove(if (key.startsWith("cdiv:")) "div:$id" else key) } }
                        FlowItem("Delete divider", icon = ClIcons.Delete, danger = true, chevron = false) { go { onDeleteDivider(div) } }
                    }
                    cat != null -> {
                        FlowItem(if (isSub) "Sub-category settings" else "Category settings", icon = ClIcons.Sliders, first = true) { go { onSettingsCategory(cat) } }
                        FlowItem("Add here", icon = ClIcons.Plus) { go { onAdd(key) } }
                        if (isSub && v2) {
                            FlowItem("Move to…", icon = ClIcons.Expand) { go { onMove(key) } }
                            FlowItem("Make it a category", icon = ClIcons.Folder, chevron = false) {
                                go { flowWrite("Couldn't move ‘${cat.name}’. It's back where it was.") { Core.engine.moveSubcategoryToTop(server.serverId, cat.categoryId) } }
                            }
                        }
                        FlowItem("Delete ${if (isSub) "sub-category" else "category"}", icon = ClIcons.Delete, danger = true, chevron = false) { go { onDeleteCategory(cat) } }
                    }
                }
            }
        }
    }
}

internal fun channelsUnderAll(t: ChannelTreeFfi): List<ChannelFfi> =
    t.top.mapNotNull { it.channel } + t.categories.flatMap { c -> c.items.flatMap { i -> listOfNotNull(i.leaf?.channel) + i.sub?.items?.mapNotNull { it.channel }.orEmpty() } } + t.calls

internal fun dividersAll(t: ChannelTreeFfi): List<DividerFfi> =
    t.top.mapNotNull { it.divider } + t.categories.flatMap { c -> c.items.flatMap { i -> listOfNotNull(i.leaf?.divider) + i.sub?.items?.mapNotNull { it.divider }.orEmpty() } }
