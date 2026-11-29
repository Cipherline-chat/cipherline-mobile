package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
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
import uniffi.cl_ffi.AdminRoleFfi
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.OverrideFfi
import uniffi.cl_ffi.ServerFfi

// CHANNEL SETTINGS (docs/design/channel-flows.md §5.2): a settings hub, not a form. Every row shows its
// value and opens one small thing. Choices apply on tap with Undo; text gets a focused editor; the
// permission matrix is a draft (PermissionOverrides.kt).

/** Writes that outlive the page that started them (the snackbar's Undo runs after it closed). */
internal fun flowWrite(fallback: String, block: suspend () -> Unit) {
    TreeWrites.launch { runCatching { block() }.onFailure { FlowSnack.show(it.adminMessage(fallback)) } }
}

/** The live channel record (refreshes on server events). */
@Composable
private fun rememberLiveChannel(sid: String, initial: ChannelFfi): ChannelFfi? {
    var ch by remember(initial.channelId) { mutableStateOf<ChannelFfi?>(initial) }
    LaunchedEffect(initial.channelId) {
        Core.events.collect { e ->
            if (e is EngineEventFfi.ServersChanged || e is EngineEventFfi.ConversationsChanged)
                ch = withContext(Dispatchers.IO) { Core.engine.serverLayout(sid)?.channels?.firstOrNull { it.channelId == initial.channelId } }
        }
    }
    return ch
}

@Composable
internal fun ChannelSettingsPage(server: ServerFfi, initial: ChannelFfi, onDismiss: () -> Unit, startOnAccess: String? = null) {
    val sid = server.serverId
    val live = rememberLiveChannel(sid, initial)
    val c = live ?: initial
    val gone = live == null
    val calls = c.kind != "text"
    val cats = remember(c) { Core.engine.serverLayout(sid)?.categories.orEmpty() }
    val tree = remember(c) { Core.engine.serverChannelTree(sid) }
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    var roles by remember { mutableStateOf<List<AdminRoleFfi>>(Core.engine.adminRoles(sid)) }
    var overrides by remember { mutableStateOf<List<OverrideFfi>?>(null) }
    var callCfg by remember(c) { mutableStateOf(Core.engine.channelCallSettings(sid, c.channelId)) }
    var notif by remember(c.channelId) { mutableStateOf(runCatching { Core.engine.channelNotifOverride(c.channelId) }.getOrNull()) }
    var page by remember { mutableStateOf<String?>(null) }
    var sheet by remember { mutableStateOf<String?>(null) }
    var dirty by remember { mutableStateOf(false) }
    suspend fun reloadOverrides() { overrides = runCatching { Core.engine.listOverrides(sid, "channel", c.channelId) }.getOrNull() ?: overrides }
    LaunchedEffect(c.channelId, page) {
        if (page == null) { runCatching { roles = Core.engine.refreshAdminRoles(sid) }; reloadOverrides() }
    }
    LaunchedEffect(gone) { if (gone) { FlowSnack.show("#${initial.name} was deleted."); onDismiss() } }
    val container = c.categoryId?.let { id -> cats.firstOrNull { it.categoryId == id } }
    val containerName = container?.let { if (it.parentCategoryId != null) subName(it) else it.name }
    val access = overrides?.let { accessOf(it, c.kind, roles) }
    val ruleCount = overrides?.let { uniffi.cl_ffi.overrideCount(it, uniffi.cl_ffi.overrideMask(c.kind)).toInt() }

    // ── sub-pages ──
    PushPage(page == "name", onBack = { page = null }, swipeBack = !dirty) {
        FlowTextEditPage("Channel name", "#${c.name}", c.name, if (calls) "voice-lounge" else "general", onDismiss = { page = null }, onDirty = { dirty = it }, prefix = if (calls) null else "#",
            transform = { uniffi.cl_ffi.plainName(it) }, noteFor = { raw, kept -> if (kept.length < raw.take(50).length) "Only letters, numbers, spaces and - _ . ' can be used." else null }) { v ->
            runCatching { Core.engine.updateChannel(sid, c.channelId, v, null, null) }.fold({ FlowSnack.show("Renamed to #$v"); null }, { it.adminMessage("Couldn't rename the channel") })
        }
    }
    PushPage(page == "topic", onBack = { page = null }, swipeBack = !dirty) {
        FlowTextEditPage("Topic", "#${c.name}", c.topic ?: "", "What this channel is about — shown in the channel header.", onDismiss = { page = null }, onDirty = { dirty = it },
            multiline = true, maxLen = 500, allowEmpty = true, helper = "Shown under the channel name in its header.") { v ->
            runCatching { Core.engine.updateChannel(sid, c.channelId, null, v, null) }.fold({ FlowSnack.show(if (v.isEmpty()) "Topic removed" else "Topic saved"); null }, { it.adminMessage("Couldn't save the topic") })
        }
    }
    PushPage(page == "advanced", onBack = { page = null }, swipeBack = !dirty) {
        AdvancedPermissionsPage(server, "channel", c.channelId, c.kind, "#${c.name}", c.categoryId, onDismiss = { page = null }, onDirty = { dirty = it })
    }
    PushPage(page == "names", onBack = { page = null }, swipeBack = !dirty) { CallNamesPage(server, c, onDismiss = { page = null }, onDirty = { dirty = it }) }
    when (sheet) {
        "icon" -> ChannelIconSheet(c.iconName, { picked ->
            sheet = null
            val before = c.iconName
            if (picked != before) flowWrite("Couldn't change the icon") {
                Core.engine.patchChannelExtras(sid, c.channelId, picked ?: "", null)
                FlowSnack.show("Icon changed", "Undo") { flowWrite("Couldn't undo") { Core.engine.patchChannelExtras(sid, c.channelId, before ?: "", null) } }
            }
        }, { sheet = null })
        "place" -> PlacePickerSheet(channelPlaces(cats, c.kind, keep = c.categoryId), c.categoryId, "Category", { to ->
            val before = c.categoryId
            if (to != before) flowWrite("Couldn't move the channel") {
                Core.engine.updateChannel(sid, c.channelId, null, null, to ?: "")
                FlowSnack.show("Moved to ${placeLabel(cats, to)}", "Undo") { flowWrite("Couldn't undo") { Core.engine.updateChannel(sid, c.channelId, null, null, before ?: "") } }
            }
        }, { sheet = null })
        "slowmode" -> SlowmodeSheet(c.slowmodeSeconds, { v ->
            val before = c.slowmodeSeconds
            if (v != before) flowWrite("Couldn't change the slowmode") {
                Core.engine.setChannelModeration(sid, c.channelId, v, null)
                FlowSnack.show(if (v == 0u) "Slowmode turned off" else "Slowmode set to ${uniffi.cl_ffi.slowmodeLabel(v).lowercase()}", "Undo") { flowWrite("Couldn't undo") { Core.engine.setChannelModeration(sid, c.channelId, before, null) } }
            }
        }) { sheet = null }
        "notif" -> NotifSheet(notif, { v -> runCatching { Core.engine.setChannelNotifOverride(c.channelId, v) }; notif = v }, muteId = c.channelId) { sheet = null }
        "delete" -> FlowConfirmSheet("Delete #${c.name}?", "This channel will be permanently removed, with its messages and pins." + if (calls) " A call running in it ends." else "", "Delete channel", onConfirm = {
            flowWrite("Couldn't delete #${c.name}. It's back in the list.") { Core.engine.deleteChannel(sid, c.channelId); FlowSnack.show("Deleted #${c.name}") }
            onDismiss()
        }) { sheet = null }
    }

    FlowPage(if (calls) c.name else "#${c.name}", if (calls) "Calls channel settings" else "Channel settings", onBack = onDismiss) {
        FlowHeaderCard(c.name, (if (calls) "Calls channel" else "Text channel") + (containerName?.let { " · in $it" } ?: "")) {
            ClIcon(channelIconOf(c.iconName) ?: if (calls) ClIcons.Volume else ClIcons.Hash, 24.dp, Cl.Colors.lume)
        }
        // The same sections, order and wording as the create page (ChannelForm.kt).
        ChannelOverviewSection(calls, c.name, c.topic, c.iconName, onName = { page = "name" }, onTopic = { page = "topic" }, onIcon = { sheet = "icon" })
        ChannelPlacementSection(placeLabel(cats, c.categoryId)) { sheet = "place" }
        AccessInline(server, "channel", c.channelId, c.kind, "#${c.name}", containerName, banner = startOnAccess, refresh = page) { page = "advanced" }
        if (calls) {
            val cfg = callCfg
            fun save(ml: Int?, mc: Int?, end: Boolean) {
                val before = cfg
                callCfg = cfg.copy(memberLimit = ml?.toUInt(), maxCalls = mc?.toUInt(), endCallWhenStarterLeaves = end)
                flowWrite("Couldn't save the call settings") {
                    Core.engine.updateCallsChannel(sid, c.channelId, null, null, ml?.toUInt() ?: 0u, mc?.toUInt() ?: 0u, end)
                    FlowSnack.show("Saved", "Undo") { callCfg = before; flowWrite("Couldn't undo") { Core.engine.updateCallsChannel(sid, c.channelId, null, null, before.memberLimit ?: 0u, before.maxCalls ?: 0u, before.endCallWhenStarterLeaves) } }
                }
            }
            CallLimitsGroup(cfg.memberLimit?.toInt(), cfg.maxCalls?.toInt(), cfg.endCallWhenStarterLeaves,
                { save(it, cfg.maxCalls?.toInt(), cfg.endCallWhenStarterLeaves) }, { save(cfg.memberLimit?.toInt(), it, cfg.endCallWhenStarterLeaves) }, { save(cfg.memberLimit?.toInt(), cfg.maxCalls?.toInt(), it) },
                onNames = { page = "names" }, namesValue = remember(c) { uniffi.cl_ffi.callNamingPreview(Core.engine.channelCallNaming(sid, c.channelId), "Alex", c.name, "Elden Ring").start })
        } else {
            // Desktop ChannelModerationSection (text channels): slowmode + age-restricted, saved on change with Undo.
            ChannelModerationGroup(c.slowmodeSeconds, c.ageRestricted, enabled = !gone, onSlowmode = { sheet = "slowmode" }) { v ->
                flowWrite("Couldn't change the age restriction") {
                    Core.engine.setChannelModeration(sid, c.channelId, null, v)
                    FlowSnack.show(if (v) "Channel marked age-restricted (18+)" else "Channel is no longer age-restricted", "Undo") { flowWrite("Couldn't undo") { Core.engine.setChannelModeration(sid, c.channelId, null, !v) } }
                }
            }
            ChannelNotifySection(notif) { sheet = "notif" }
        }
        FlowGroup {
            FlowItem("Copy channel ID", icon = ClIcons.Copy, first = true, chevron = false) { clipboard.setText(androidx.compose.ui.text.AnnotatedString(c.channelId)); FlowSnack.show("Channel ID copied") }
        }
        FlowGroup(danger = true) {
            FlowItem("Delete channel", icon = ClIcons.Delete, first = true, danger = true, chevron = false) { sheet = "delete" }
        }
        if (tree?.layoutSupported == true || tree != null) FlowEndSpace()
    }
}

internal fun notifLabel(v: String?) = when (v) { "all" -> "All messages"; "mentions" -> "@mentions only"; "none" -> "Muted"; else -> "Server default" }

/** The channel's own notification level (notif-settings lane): applies on tap. */
@Composable
internal fun NotifSheet(current: String?, onPick: (String?) -> Unit, muteId: String? = null, onDismiss: () -> Unit) {
    chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("Notify me", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 6.dp))
            FlowGroup {
                listOf<Triple<String?, String, String?>>(Triple(null, "Server default", null), Triple("all", "All messages", null), Triple("mentions", "@mentions only", null))
                    .forEachIndexed { i, (v, t, s) -> FlowChoice(t, s, current == v, first = i == 0, icon = when (v) { "all" -> ClIcons.Bell; "mentions" -> ClIcons.Mention; "none" -> ClIcons.BellOff; else -> ClIcons.Hash }) { onPick(v); closer.close() } }
            }
            // Timed mute (desktop "Mute Channel"): its own durations, "Unmute Channel" and "Muted until …".
            if (muteId != null) FlowGroup { MuteRows(muteId, "Channel", first = true) }
        }
    }
}

/** Desktop CallNamingSection on its own page: a small draft (several fields belong together) with Save. */
@Composable
private fun CallNamesPage(server: ServerFfi, c: ChannelFfi, onDismiss: () -> Unit, onDirty: (Boolean) -> Unit) {
    val base = remember { Core.engine.channelCallNaming(server.serverId, c.channelId) }
    var v by remember { mutableStateOf(base) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val dirty = !uniffi.cl_ffi.callNamingEqual(v, base)
    val leave = rememberDiscardGuard(dirty, onDirty, onDismiss)
    FlowPage("Call names", "#${c.name}", onBack = leave, bottomBar = {
        ClButton(if (saving) "Saving…" else "Save", {
            scope.launch {
                saving = true
                runCatching { Core.engine.patchChannelExtras(server.serverId, c.channelId, null, v) }.onSuccess { onDirty(false); FlowSnack.show("Call names saved"); onDismiss() }.onFailure { error = it.adminMessage("Couldn't save call names") }
                saving = false
            }
        }, Modifier.fillMaxWidth(), enabled = dirty && !saving && uniffi.cl_ffi.callNamingFormError(v) == null, loading = saving, fullWidth = true)
    }) {
        CallNamingCard(v, c.name, { v = it })
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
    }
}

/**
 * WHO CAN SEE IT — the first permission layer, for a channel or a (sub-)category, INLINE in its settings
 * hub (channel-flows-2: no separate tall page). Compact chips; a tap saves with Undo; warns before a
 * choice that would hide it from you; the Advanced permissions row sits right under it. [refresh]
 * re-reads the server's rules (e.g. after returning from Advanced permissions).
 */
@Composable
internal fun AccessInline(server: ServerFfi, scope: String, id: String, kind: String, name: String, containerName: String?, banner: String? = null, refresh: Any? = null, onAdvanced: () -> Unit) {
    val sid = server.serverId
    var roles by remember { mutableStateOf(Core.engine.adminRoles(sid)) }
    var baseline by remember { mutableStateOf<List<OverrideFfi>?>(null) }
    var error by remember { mutableStateOf(banner) }
    var busy by remember { mutableStateOf(false) }
    var myRoles by remember { mutableStateOf<List<String>>(emptyList()) }
    var confirm by remember { mutableStateOf<Pair<AccessChoice, List<OverrideFfi>>?>(null) }
    var guardView by remember { mutableStateOf<uniffi.cl_ffi.OverrideEditorViewFfi?>(null) }
    val co = rememberCoroutineScope()
    val categoryId = if (scope == "channel") Core.engine.serverLayout(sid)?.channels?.firstOrNull { it.channelId == id }?.categoryId else null
    LaunchedEffect(id, refresh) {
        runCatching { roles = Core.engine.refreshAdminRoles(sid) }
        runCatching { Core.engine.refreshRoster(sid) }
        runCatching { Core.engine.overrideEditorOpen(sid, scope, id, categoryId) }
        myRoles = withContext(Dispatchers.IO) { myPickableRoleIds(sid, roles) }
        baseline = runCatching { Core.engine.listOverrides(sid, scope, id) }.onFailure { error = it.adminMessage("Couldn't load who can see this") }.getOrNull()
        guardView = baseline?.let { b -> withContext(Dispatchers.IO) { runCatching { Core.engine.overrideEditorView(sid, scope, id, kind, b, b, "", "", null) }.getOrNull() } }
    }
    val current = baseline?.let { accessOf(it, kind, roles) }
    fun apply(a: AccessChoice, draft: List<OverrideFfi>) {
        val before = baseline ?: return
        co.launch {
            busy = true; error = null
            runCatching { Core.engine.saveOverrides(sid, scope, id, before, draft) }
                .onSuccess { failures ->
                    baseline = runCatching { Core.engine.listOverrides(sid, scope, id) }.getOrDefault(draft)
                    if (failures.isNotEmpty()) error = "${failures.size} change${if (failures.size == 1) " wasn’t" else "s weren’t"} saved: ${failures.first()}"
                    else FlowSnack.show("$name: ${accessLabel(a, kind, containerName, roles)}", "Undo") {
                        val now = baseline ?: return@show
                        flowWrite("Couldn't undo") {
                            val f = Core.engine.saveOverrides(sid, scope, id, now, before)
                            baseline = Core.engine.listOverrides(sid, scope, id)
                            FlowSnack.show(if (f.isEmpty()) "Undone" else "Couldn't undo everything: ${f.first()}")
                        }
                    }
                }.onFailure { error = it.adminMessage("Couldn't change who can see it") }
            busy = false
        }
    }
    fun pick(a: AccessChoice) {
        val draft = draftFor(a, kind, roles) ?: return
        val before = baseline ?: return
        val view = runCatching { Core.engine.overrideEditorView(sid, scope, id, kind, before, draft, "", "", null) }.getOrNull()
        if (view?.selfLockout == true) confirm = a to draft else apply(a, draft)
    }
    confirm?.let { (a, d) ->
        FlowConfirmSheet("You won't see it any more", "With “${accessLabel(a, kind, containerName, roles)}” you won't be able to see $name yourself. Add one of your roles, or continue anyway.", "Continue anyway",
            onConfirm = { apply(a, d) }) { confirm = null }
    }
    val rules = baseline?.let { uniffi.cl_ffi.overrideCount(it, uniffi.cl_ffi.overrideMask(kind)).toInt() }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(horizontal = 6.dp)) }
        if (baseline == null) { FlowLabel("Who can see it"); ClText(if (error == null) "Loading…" else "", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 6.dp)) }
        else {
            val above = rolesAboveMe(sid, roles, guardView?.privileged)
            AccessChips(current, kind, containerName, roles, myRoles - above, enabled = !busy,
                writable = { a -> presetWritable(a, kind, roles, guardView?.editable) }, lockedRoleIds = above) { a -> if (!busy) pick(a) }
        }
        AdvancedPermissionsRow(rules) { onAdvanced() }
    }
}
