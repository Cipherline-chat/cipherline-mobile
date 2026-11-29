package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.AdminRoleFfi
import uniffi.cl_ffi.CategoryFfi
import uniffi.cl_ffi.OverrideFfi
import uniffi.cl_ffi.ServerFfi

// CREATE CHANNEL (docs/design/channel-flows.md §5.1): one page — type tiles, the name (focused, live
// desktop name rule), "Goes in" (where you came from), "Who can see it" (follows the category), and
// "More options" (icon, topic; Calls: limits, call names). Create rides above the keyboard; a text
// channel lands you IN it; the snackbar offers "Create another".

// ── placement (shared by create, channel settings and Organise) ────────────────────────────

/** A place a channel can go: a category, a sub-category ("Parent › 📐 Sub") or none. */
internal data class ChannelPlace(val id: String?, val label: String, val isSub: Boolean)

/** The places a [kind] channel can be filed in (desktop: categories of the same kind; text gets sub-categories). */
internal fun channelPlaces(all: List<CategoryFfi>, kind: String, keep: String? = null): List<ChannelPlace> {
    val wantCalls = kind != "text"
    val out = ArrayList<ChannelPlace>()
    out.add(ChannelPlace(null, "No category", false))
    topLevelCategories(all).forEach { c ->
        val callsCat = c.kind == "huddle"
        if (callsCat == wantCalls || c.categoryId == keep) out.add(ChannelPlace(c.categoryId, c.name, false))
        if (!wantCalls || keep != null) subcategoriesOf(all, c.categoryId).forEach { s -> if (!wantCalls || s.categoryId == keep) out.add(ChannelPlace(s.categoryId, categoryPickLabel(all, s), true)) }
    }
    return out
}

internal fun placeLabel(all: List<CategoryFfi>, id: String?): String =
    if (id == null) "No category" else all.firstOrNull { it.categoryId == id }?.let { categoryPickLabel(all, it) } ?: "No category"

/** The place picker: one tap picks and closes. Sub-categories sit indented under their parent. */
@Composable
internal fun PlacePickerSheet(places: List<ChannelPlace>, current: String?, title: String, onPick: (String?) -> Unit, onDismiss: () -> Unit) {
    chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) { closer ->
        val maxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.75f).dp
        Column(Modifier.fillMaxWidth().heightIn(max = maxH).verticalScroll(rememberScrollState()).padding(horizontal = 14.dp).padding(bottom = 16.dp)) {
            ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 6.dp, bottom = 8.dp))
            FlowGroup {
                places.forEachIndexed { i, p ->
                    Box(Modifier.padding(start = if (p.isSub) 18.dp else 0.dp)) {
                        FlowChoice(if (p.isSub) p.label.substringAfter(" › ") else p.label, if (p.isSub) "Sub-category of ${p.label.substringBefore(" › ")}" else null,
                            selected = current == p.id, first = i == 0, icon = if (p.id == null) ClIcons.Hash else if (p.isSub) ClIcons.ChevronRight else ClIcons.Folder) {
                            onPick(p.id); closer.close()
                        }
                    }
                }
            }
        }
    }
}

// ── access ("Who can see it") — shared by create and the settings hubs ─────────────────────

/** `sync` (follows the container / no overrides) | `public` | `private` | `readonly` | `staff` | `custom`. */
internal data class AccessChoice(val id: String, val roleIds: List<String> = emptyList())

internal fun accessLabel(a: AccessChoice?, kind: String, containerName: String?, roles: List<AdminRoleFfi>): String = when (a?.id) {
    null -> "…"
    "sync" -> if (containerName != null) "Same as $containerName" else "Everyone"
    "public" -> "Everyone"
    "private" -> "Private" + (a.roleIds.mapNotNull { r -> roles.firstOrNull { it.roleId == r }?.name }.takeIf { it.isNotEmpty() }?.let { " · ${it.joinToString(", ")}" } ?: "")
    "readonly" -> if (kind == "huddle") "Listen-only" else "Read-only"
    "staff" -> "Staff only"
    else -> "Custom"
}

/** What a draft says, in the words of the access list ("sync" when nothing of this kind is overridden). */
internal fun accessOf(draft: List<OverrideFfi>, kind: String, roles: List<AdminRoleFfi>): AccessChoice? {
    val ev = roles.firstOrNull { it.isEveryone }?.roleId ?: return null
    val mask = uniffi.cl_ffi.overrideMask(kind)
    if (draft.none { (it.allow or it.deny) and mask != 0uL }) return AccessChoice("sync")
    val p = uniffi.cl_ffi.detectAccessPreset(draft, kind, ev, roles)
    // With no staff role on the server "Staff only" writes exactly what an empty "Private" writes; the
    // detector says private. Read it back as Staff only when the draft IS the staff preset (owner wording fix).
    if (p.id == "private" && p.roleIds.isEmpty() && p.memberIds.isEmpty()) {
        val staff = uniffi.cl_ffi.buildAccessPreset("staff", kind, ev, emptyList(), emptyList(), roles)
        fun norm(l: List<OverrideFfi>) = l.filter { (it.allow or it.deny) and mask != 0uL }.map { Triple(it.targetKind + ":" + it.targetId, it.allow and mask, it.deny and mask) }.toSet()
        if (norm(staff) == norm(draft)) return AccessChoice("staff")
    }
    return AccessChoice(p.id, p.roleIds)
}

/** The draft an access choice writes (sync = none; the rest = desktop's presets). */
internal fun draftFor(a: AccessChoice, kind: String, roles: List<AdminRoleFfi>): List<OverrideFfi>? {
    val ev = roles.firstOrNull { it.isEveryone }?.roleId ?: return null
    return if (a.id == "sync") emptyList() else uniffi.cl_ffi.buildAccessPreset(a.id, kind, ev, a.roleIds, emptyList(), roles)
}

private const val ADMINISTRATOR = 1uL

/** Roles a member can be granted a private channel through (not @everyone, not admin: admins see everything). */
internal fun pickableRoles(roles: List<AdminRoleFfi>) = roles.filter { !it.isEveryone && ((it.permissions.toULongOrNull() ?: 0uL) and ADMINISTRATOR) == 0uL }.sortedByDescending { it.position }

/** My own pickable roles: the default for "Private", so I never lock myself out. */
internal fun myPickableRoleIds(sid: String, roles: List<AdminRoleFfi>): List<String> {
    val me = Core.engine.userId() ?: return emptyList()
    val mine = Core.engine.rosterMembers(sid).firstOrNull { it.userId == me }?.roleIds.orEmpty()
    return pickableRoles(roles).map { it.roleId }.filter { it in mine }
}

/**
 * WHO CAN SEE IT, compact (owner 2026-11-16: "the permissions selector is very bulky"): one wrapping
 * row of single-line chips — Same as ‹container› · Everyone (only when it differs) · Private ·
 * Read-only · Staff only (· Custom, shown selected, when the rules match no preset). Private / Read-only
 * reveal the role chips right under it. One (i) on the label explains the two choices whose
 * consequence isn't obvious. Every tap calls [onPick] (the caller saves it, or keeps it as a draft).
 */
@OptIn(ExperimentalLayoutApi::class, androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
internal fun AccessChips(current: AccessChoice?, kind: String, containerName: String?, roles: List<AdminRoleFfi>, defaultRoles: List<String>, enabled: Boolean = true,
                         writable: (AccessChoice) -> Boolean = { true }, lockedRoleIds: Set<String> = emptySet(), onPick: (AccessChoice) -> Unit) {
    val calls = kind == "huddle"
    val publicDraftEmpty = remember(roles, kind) { draftFor(AccessChoice("public"), kind, roles)?.isEmpty() == true }
    val pickable = remember(roles) { pickableRoles(roles) }
    var roleQuery by remember { mutableStateOf("") }
    val ro = if (calls) "Listen-only" else "Read-only"
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        FlowLabel("Who can see it") {
            InfoDot("Who can see it", (if (calls) "Listen-only: everyone can join and listen; only the roles you pick can talk, show video or share."
                else "Read-only: everyone can read; only the roles you pick can post.") + " Staff only: moderation roles and admins only.")
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            // A preset that would write a permission you don't hold here is not offered as tappable (the server would refuse it).
            fun can(a: AccessChoice) = enabled && (current?.id == a.id || writable(a))
            FlowChip(if (containerName != null) "Same as $containerName" else "Everyone", current?.id == "sync", can(AccessChoice("sync")), if (containerName != null) ClIcons.Link else ClIcons.Users, radio = true) { onPick(AccessChoice("sync")) }
            if (containerName != null && !publicDraftEmpty) FlowChip("Everyone", current?.id == "public", can(AccessChoice("public")), ClIcons.Users, radio = true) { onPick(AccessChoice("public")) }
            val pv = AccessChoice("private", current?.takeIf { it.id == "private" }?.roleIds ?: defaultRoles)
            FlowChip("Private", current?.id == "private", can(pv), ClIcons.Lock, radio = true) { onPick(pv) }
            val rv = AccessChoice("readonly", current?.takeIf { it.id == "readonly" }?.roleIds ?: defaultRoles)
            FlowChip(ro, current?.id == "readonly", can(rv), ClIcons.Eye, radio = true) { onPick(rv) }
            FlowChip("Staff only", current?.id == "staff", can(AccessChoice("staff")), ClIcons.Shield, radio = true) { onPick(AccessChoice("staff")) }
            if (current?.id == "custom") FlowChip("Custom", true, false, ClIcons.Sliders, radio = true) {}
        }
        if (current?.id == "private" || current?.id == "readonly") {
            FlowLabel(if (current.id == "private") "Roles that can see it" else "Roles that can ${if (calls) "talk" else "post"}")
            if (pickable.isEmpty()) ClText("No roles yet — only admins. Add roles in Server Settings → Roles.", Cl.Roles.caption, ClTone.Warm, modifier = Modifier.padding(start = 6.dp))
            else {
                // Over ROLE_SEARCH_THRESHOLD roles: a search; picked roles stay in the list (checked) while filtering.
                if (showRoleSearch(pickable.size)) RoleSearchField(pickable.size, roleQuery, { roleQuery = it })
                val shown = filterRoles(pickable, roleQuery, { it.name }, keep = { it.roleId in current.roleIds })
                // Typing scrolls the results into view above the keyboard (they sat under it).
                val bring = remember { androidx.compose.foundation.relocation.BringIntoViewRequester() }
                LaunchedEffect(roleQuery) { if (roleQuery.isNotEmpty()) { kotlinx.coroutines.delay(120); runCatching { bring.bringIntoView() } } }
                if (shown.isEmpty()) NoRolesMatch(roleQuery, Modifier.bringIntoViewRequester(bring))
                FlowRow(Modifier.then(if (shown.isEmpty()) Modifier else Modifier.bringIntoViewRequester(bring)), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    shown.forEach { r -> val on = r.roleId in current.roleIds; FlowChip(r.name, on, enabled && (on || r.roleId !in lockedRoleIds)) { onPick(AccessChoice(current.id, if (on) current.roleIds - r.roleId else current.roleIds + r.roleId)) } }
                }
            }
        }
    }
}

// ── the create page ────────────────────────────────────────────────────────────────────────

/** Result of a create: the new channel's id + kind; [needsAccess] = what was NOT applied, in words (open its settings with it). */
internal data class ChannelCreated(val id: String, val name: String, val kind: String, val categoryId: String?, val needsAccess: String? = null)

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ChannelCreatePage(server: ServerFfi, initialCategoryId: String?, initialKind: String, onDismiss: () -> Unit, onDirty: (Boolean) -> Unit = {}, onCreated: (ChannelCreated) -> Unit) {
    val sid = server.serverId
    val scope = rememberCoroutineScope()
    val layout = remember { Core.engine.serverLayout(sid) }
    val cats = layout?.categories.orEmpty()
    var kind by remember { mutableStateOf(if (initialKind == "huddle") "huddle" else "text") }
    var name by remember { mutableStateOf("") }
    var note by remember { mutableStateOf<String?>(null) }
    var place by remember { mutableStateOf(initialCategoryId?.takeIf { id -> cats.any { it.categoryId == id } }) }
    var roles by remember { mutableStateOf(Core.engine.adminRoles(sid)) }
    // WHO CAN SEE IT + Advanced permissions edit ONE draft of override rows (desktop: both tabs edit one draft).
    var overrides by remember { mutableStateOf<List<OverrideFfi>>(emptyList()) }
    var myRoles by remember { mutableStateOf<List<String>>(emptyList()) }
    var icon by remember { mutableStateOf<String?>(null) }
    var topic by remember { mutableStateOf("") }
    var memberLimit by remember { mutableStateOf<Int?>(null) }
    var maxCalls by remember { mutableStateOf<Int?>(null) }
    var endOnLeave by remember { mutableStateOf(false) }
    var notif by remember { mutableStateOf<String?>(null) }
    val namingBase = remember { uniffi.cl_ffi.callNamingDefault() }
    var naming by remember { mutableStateOf(namingBase) }
    var pickPlace by remember { mutableStateOf(false) }
    var pickIcon by remember { mutableStateOf(false) }
    var pickNotif by remember { mutableStateOf(false) }
    // Desktop ChannelModerationSection on the create form (text channels): sent only when switched on.
    var slowmode by remember { mutableStateOf(0u) }
    var ageRestricted by remember { mutableStateOf(false) }
    var pickSlowmode by remember { mutableStateOf(false) }
    var namesPage by remember { mutableStateOf(false) }
    var advanced by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var askLockout by remember { mutableStateOf(false) }
    var eggSeq by remember { mutableStateOf(0) }
    var eggFor by remember { mutableStateOf("") }
    var ctxSeq by remember { mutableStateOf(0) }
    var view by remember { mutableStateOf<uniffi.cl_ffi.OverrideEditorViewFfi?>(null) }
    LaunchedEffect(sid) {
        runCatching { roles = Core.engine.refreshAdminRoles(sid) }
        runCatching { Core.engine.refreshRoster(sid) }
        myRoles = withContext(Dispatchers.IO) { myPickableRoleIds(sid, roles) }
    }
    // The guard for an unsaved channel in [place]: what I may write here, and whether the draft would hide it from me.
    LaunchedEffect(sid, place) { runCatching { Core.engine.overrideEditorOpen(sid, "channel", null, place) }; ctxSeq++ }
    LaunchedEffect(ctxSeq, overrides, kind) { if (ctxSeq > 0) view = withContext(Dispatchers.IO) { runCatching { Core.engine.overrideEditorView(sid, "channel", null, kind, emptyList(), overrides, "", "", null) }.getOrNull() } }
    val access = accessOf(overrides, kind, roles) ?: AccessChoice("sync")
    // A place must suit the type (a Calls channel goes in a Calls category; text in a text one).
    fun fitPlace(k: String) {
        val ok = channelPlaces(cats, k).map { it.id }
        if (place !in ok || (k == "huddle" && place == null)) place = if (k == "huddle") cats.firstOrNull { it.kind == "huddle" && it.parentCategoryId == null }?.categoryId else null
    }
    val containerName = place?.let { id -> cats.firstOrNull { it.categoryId == id }?.let { if (it.parentCategoryId != null) subName(it) else it.name } }
    val trimmed = name.trim()
    val calls = kind == "huddle"
    val touched = name.isNotBlank() || topic.isNotBlank() || icon != null || overrides.isNotEmpty() || notif != null || slowmode != 0u || ageRestricted || memberLimit != null || maxCalls != null || endOnLeave || !uniffi.cl_ffi.callNamingEqual(naming, namingBase)
    val leave = rememberDiscardGuard(touched && !saving, onDirty, onDismiss)
    val word = if (calls) "Calls channel" else "channel"
    if (pickPlace) PlacePickerSheet(channelPlaces(cats, kind), place, "Category", { place = it }, { pickPlace = false })
    if (pickIcon) ChannelIconSheet(icon, { icon = it; pickIcon = false }, { pickIcon = false })
    if (pickNotif) NotifSheet(notif, { notif = it }) { pickNotif = false }
    if (pickSlowmode) SlowmodeSheet(slowmode, { slowmode = it }) { pickSlowmode = false }
    chat.cipherline.nativeapp.design.PushPage(namesPage, onBack = { namesPage = false }) {
        FlowPage("Call names", trimmed.ifEmpty { "New Calls channel" }, onBack = { namesPage = false }) { CallNamingCard(naming, trimmed, { naming = it }) }
    }
    chat.cipherline.nativeapp.design.PushPage(advanced, onBack = { advanced = false }) {
        AdvancedPermissionsPage(server, "channel", "", kind, if (calls) trimmed.ifEmpty { "New Calls channel" } else "#" + trimmed.ifEmpty { "new-channel" }, place,
            onDismiss = { advanced = false }, draftOf = overrides, onDraftDone = { overrides = it; advanced = false })
    }
    fun create(confirmed: Boolean = false) {
        if (trimmed.isEmpty() || saving) return
        if (!confirmed && view?.selfLockout == true) { askLockout = true; return }
        scope.launch {
            saving = true; error = null
            runCatching {
                val hadGeneral = trimmed.lowercase() == "general" && layout?.channels?.any { it.name.trim().lowercase() == "general" } == true
                val namingSent = calls && !uniffi.cl_ffi.callNamingEqual(naming, namingBase)
                // One submit: create → (restricted: hide it at once) → the rest; a failed restriction rolls the create back (core create_channel_full).
                val out = Core.engine.createChannelFull(sid, uniffi.cl_ffi.NewChannelFfi(
                    trimmed, kind, place, topic.trim().takeIf { !calls && it.isNotEmpty() }, icon,
                    memberLimit?.toUInt(), maxCalls?.toUInt(), endOnLeave, if (namingSent) naming else null, overrides,
                    slowmodeSeconds = if (calls) 0u else slowmode, ageRestricted = !calls && ageRestricted,
                ))
                // Your own notification level is a per-person setting: it can only follow the create.
                val notApplied = out.notApplied.toMutableList()
                if (!calls && notif != null) runCatching { Core.engine.setChannelNotifOverride(out.id, notif) }.onFailure { notApplied += "your notification level" }
                if (hadGeneral && notApplied.isEmpty()) Moments.request("double-general")
                onDirty(false)
                val label = if (calls) trimmed else "#$trimmed"
                val problem = when {
                    out.exposed -> "Created $label, but it could NOT be made private and is visible to every member right now. Fix who can see it here."
                    notApplied.isNotEmpty() -> "Created $label without: ${notApplied.joinToString("; ")}. Fix it here."
                    else -> null
                }
                onCreated(ChannelCreated(out.id, trimmed, kind, place, problem))
            }.onFailure { error = it.adminMessage("Couldn't create the channel") }
            saving = false
        }
    }
    if (askLockout) FlowConfirmSheet("You won't see it any more", "With these permissions you won't be able to see this $word yourself after it is created. Add one of your roles, or create it anyway.", "Create anyway",
        onConfirm = { askLockout = false; create(true) }) { askLockout = false }
    FlowPage("New $word", server.name, onBack = leave, bottomBar = {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            ClButton(if (saving) "Creating…" else "Create $word", { create() }, Modifier.fillMaxWidth(), enabled = trimmed.isNotEmpty() && !saving, loading = saving, fullWidth = true)
        }
    }) {
        // Type: one compact two-way switch (fixed once created).
        TypeSwitch(kind) { k ->
            if (k == kind) return@TypeSwitch
            // A preset follows the type (its bits differ per type); custom rules stay as written.
            val pre = accessOf(overrides, kind, roles)
            kind = k; fitPlace(k)
            if (pre != null && pre.id != "custom") overrides = draftFor(pre, k, roles).orEmpty()
        }
        ChannelOverviewSection(calls, trimmed, topic, icon, null, null, onIcon = { pickIcon = true }, fields = {
            FlowField(
                name, { raw ->
                    val kept = uniffi.cl_ffi.plainName(raw).take(50)
                    note = if (kept.length < raw.take(50).length) "Only letters, numbers, spaces and - _ . ' can be used." else null
                    name = kept; error = null
                    if (DelightPools.channelNameEgg(kept, 0) != null && kept != eggFor) { eggFor = kept; eggSeq++ }
                },
                if (calls) "voice-lounge" else "general", label = "Name", prefix = if (calls) null else "#",
                note = note, helper = DelightPools.channelNameEgg(name, eggSeq - 1), counter = "${name.length}/50", autoFocus = true, onDone = { create() },
            )
            if (!calls) FlowField(topic, { topic = it.take(500) }, "What this channel is about — shown in the channel header.", label = "Topic", counter = "${topic.length}/500", multiline = true)
        })
        ChannelPlacementSection(placeLabel(cats, place)) { pickPlace = true }
        // WHO CAN SEE IT: inline chips (same component and wording as the settings page) + Advanced permissions.
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (view?.canManageHere == false) ClText("You need View Channel and Manage Channels in this category to set who can see it.", Cl.Roles.bodySm, ClTone.Warm, modifier = Modifier.padding(horizontal = 6.dp))
            else {
                AccessChips(access, kind, containerName, roles, myRoles - rolesAboveMe(sid, roles, view?.privileged), enabled = !saving,
                    writable = { a -> presetWritable(a, kind, roles, view?.editable) },
                    lockedRoleIds = view?.locked?.filter { it.key.startsWith("role:") }?.map { it.key.removePrefix("role:") }?.toSet().orEmpty() + rolesAboveMe(sid, roles, view?.privileged)) { a ->
                    overrides = draftFor(a, kind, roles).orEmpty()
                }
                if (view?.selfLockout == true) ClText("With these settings you won’t be able to see this $word yourself.", Cl.Roles.caption, ClTone.Warm, modifier = Modifier.padding(horizontal = 6.dp))
                AdvancedPermissionsRow(ruleCount(overrides, kind)) { advanced = true }
            }
        }
        if (calls) CallLimitsGroup(memberLimit, maxCalls, endOnLeave, { memberLimit = it }, { maxCalls = it }, { endOnLeave = it }, onNames = { namesPage = true },
            namesValue = uniffi.cl_ffi.callNamingPreview(naming, "Alex", trimmed.ifEmpty { "General" }, "Elden Ring").start)
        else {
            ChannelModerationGroup(slowmode, ageRestricted, enabled = !saving, onSlowmode = { pickSlowmode = true }) { ageRestricted = it }
            ChannelNotifySection(notif) { pickNotif = true }
        }
        FlowEndSpace()
    }
}

/** Text | Calls as one 48 dp segmented switch (icon + title; the old tiles carried a description each). */
@Composable
private fun TypeSwitch(kind: String, onPick: (String) -> Unit) {
    val shape = RoundedCornerShape(14.dp)
    Row(Modifier.fillMaxWidth().clip(shape).background(Cl.Colors.deep).border(1.dp, Cl.Colors.border, shape).padding(3.dp), horizontalArrangement = Arrangement.spacedBy(3.dp)) {
        for ((k, title, icon) in listOf(Triple("text", "Text", ClIcons.Hash), Triple("huddle", "Calls", ClIcons.Volume))) {
            val on = kind == k
            Row(
                Modifier.weight(1f).heightIn(min = 44.dp).clip(RoundedCornerShape(11.dp)).background(if (on) Cl.Colors.lumeTint else Color.Transparent)
                    .then(if (on) Modifier.border(1.5.dp, Cl.Colors.lume, RoundedCornerShape(11.dp)) else Modifier)
                    .clickable { onPick(k) }.semantics(mergeDescendants = true) { role = Role.RadioButton; selected = on },
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.Center,
            ) {
                ClIcon(icon, 18.dp, if (on) Cl.Colors.lume else Cl.Colors.muted)
                ClText(title, Cl.Roles.rowTitle, if (on) ClTone.Accent else ClTone.Secondary, modifier = Modifier.padding(start = 8.dp))
            }
        }
    }
}

private val LIMIT_PEOPLE = listOf(null, 2, 5, 10, 25, 50)
private val LIMIT_CALLS = listOf(null, 1, 2, 3, 5, 10)

/** Desktop's call-limit chips (∞ / presets / Custom), the end-on-leave switch and the Call names row. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun CallLimitsGroup(memberLimit: Int?, maxCalls: Int?, endOnLeave: Boolean, onMember: (Int?) -> Unit, onCalls: (Int?) -> Unit, onEnd: (Boolean) -> Unit, onNames: () -> Unit, namesValue: String) {
    var custom by remember { mutableStateOf<String?>(null) }
    custom?.let { which ->
        val max = if (which == "people") 99 else 50
        CustomNumberDialog(if (which == "people") "People per call" else "Calls at once", max, if (which == "people") memberLimit else maxCalls, { v -> if (which == "people") onMember(v) else onCalls(v); custom = null }) { custom = null }
    }
    FlowGroup("Calls") {
        LimitRow("People per call", memberLimit, LIMIT_PEOPLE, true, onMember) { custom = "people" }
        LimitRow("Calls at once", maxCalls, LIMIT_CALLS, false, onCalls) { custom = "calls" }
        Box(Modifier.padding(horizontal = 14.dp, vertical = 4.dp)) {
            ClToggle(endOnLeave, onEnd, label = "End call when the starter leaves")
        }
        FlowItem("Call names", namesValue, icon = ClIcons.Edit) { onNames() }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LimitRow(title: String, value: Int?, presets: List<Int?>, first: Boolean, onPick: (Int?) -> Unit, onCustom: () -> Unit) {
    if (!first) Box(Modifier.padding(start = 14.dp).fillMaxWidth().background(Cl.Colors.border.copy(alpha = 0.6f)).heightIn(min = 1.dp, max = 1.dp))
    Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        ClText(title, Cl.Roles.rowTitle)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            presets.forEach { p -> FlowChip(p?.toString() ?: "∞", value == p) { onPick(p) } }
            val isCustom = value != null && value !in presets
            FlowChip(if (isCustom) "$value" else "Custom…", isCustom) { onCustom() }
        }
    }
}

@Composable
private fun CustomNumberDialog(title: String, max: Int, initial: Int?, onPick: (Int?) -> Unit, onDismiss: () -> Unit) {
    var v by remember { mutableStateOf(initial?.toString() ?: "") }
    val n = v.toIntOrNull()
    val ok = n != null && n in 1..max
    androidx.compose.ui.window.Dialog(onDismissRequest = onDismiss) {
        Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(18.dp)).padding(18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(title, Cl.Roles.modalTitle)
            chat.cipherline.nativeapp.design.ClInput(v, { s -> v = s.filter(Char::isDigit).take(2) }, placeholder = "1–$max", keyboard = androidx.compose.ui.text.input.KeyboardType.Number, helper = "A number from 1 to $max", error = if (v.isNotEmpty() && !ok) "Use a number from 1 to $max" else null)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
                ClButton("Cancel", onDismiss, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm)
                ClButton("Use $v", { if (ok) onPick(n) }, enabled = ok, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm)
            }
        }
    }
}
