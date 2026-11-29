package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.ui.semantics.selected
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.borderStrong
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClListRow
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.AdminRoleFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ServerFfi
import uniffi.cl_ffi.RosterMemberFfi

private val PRESET_COLORS = listOf("#25E0C8", "#FF6B5E", "#5865F2", "#23CF65", "#F5A623", "#A855F7", "#EC4899", "#64748B")

internal fun parseHex(hex: String?): Color? = hex?.removePrefix("#")?.toLongOrNull(16)?.let { Color(0xFF000000 or it) }

/**
 * Desktop Roles tab: the role list (highest position first, @everyone last) with "+ New", and per
 * role the Display (name, colour, "Allow @mention", "Display members separately"), Permissions
 * (every bit, own / via @everyone / effective) and Members editors. Toggles and colours fire at
 * once (rolled back on failure); the name and the permission set save with a button.
 */
@Composable
internal fun RolesPage(server: ServerFfi) {
    val sid = server.serverId
    val scope = rememberCoroutineScope()
    var roles by remember { mutableStateOf(emptyList<uniffi.cl_ffi.AdminRoleFfi>()) }
    var loaded by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf<String?>(null) }
    var selectedId by remember { mutableStateOf<String?>(null) }
    var newName by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val canManage = rememberIo(sid) { Core.engine.serverSettingsAccess(sid).roles } ?: false
    LaunchedEffect(sid) {
        roles = withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.adminRoles(sid) }
        loaded = roles.isNotEmpty()
        runCatching { Core.engine.refreshAdminRoles(sid) }.onSuccess { roles = it; failed = null }.onFailure { failed = it.adminMessage("Failed to load roles") }
        loaded = true
        Core.events.collect { if (it is EngineEventFfi.ServersChanged) roles = withContext(Dispatchers.IO) { Core.engine.adminRoles(sid) } }
    }
    val selected = roles.firstOrNull { it.roleId == selectedId }
    // G54: unsaved permission changes ask before the editor closes (swipe-back is off while dirty).
    var roleDirty by remember { mutableStateOf(false) }
    var askDiscard by remember { mutableStateOf(false) }
    val closeRole = { if (roleDirty) askDiscard = true else selectedId = null }
    // A role's editor is its own page over the list (slides in, swipes back). role-perms-look: it is a
    // FlowPage like the channel permission pages (top bar, card groups, sticky save bar).
    chat.cipherline.nativeapp.design.PushPage(selected, onBack = { selectedId = null }, swipeBack = !roleDirty) { r ->
        // Registered inside the page (after the page stack's own callback), like the channel pages' discard guard;
        // outside it, the stack's back guard absorbed system Back and nothing was asked.
        androidx.activity.compose.BackHandler(enabled = roleDirty) { askDiscard = true }
        RoleEditor(server, r, roles, canManage, onBack = closeRole, onDeleted = { roleDirty = false; selectedId = null }, onDirty = { roleDirty = it })
        // Inside the pushed page so the sheet draws over it (a bottom sheet, like the channel pages' discard ask).
        if (askDiscard) FlowConfirmSheet("Discard changes?", "You have unsaved permission changes. They will be lost if you leave.", "Discard", onConfirm = { askDiscard = false; roleDirty = false; selectedId = null }) { askDiscard = false }
    }
    var roleQuery by remember { mutableStateOf("") }
    AdminPage {
        if (failed != null) ClText(failed!!, Cl.Roles.bodySm, ClTone.Careful)
        if (!loaded) ClText("Loading roles…", Cl.Roles.caption, ClTone.Tertiary)
        ClText("Select a role to edit it", Cl.Roles.caption, ClTone.Tertiary)
        val draggable = roles.filter { !it.isEveryone }
        // Role search (RoleSearch.kt): over ROLE_SEARCH_THRESHOLD roles. Moving up / down stays on the whole list.
        if (showRoleSearch(roles.size)) RoleSearchField(roles.size, roleQuery, { roleQuery = it })
        val shownRoles = filterRoles(roles, roleQuery, { if (it.isEveryone) "@everyone" else it.name })
        if (shownRoles.isEmpty() && roles.isNotEmpty()) NoRolesMatch(roleQuery)
        shownRoles.forEach { r ->
            val idx = draggable.indexOfFirst { it.roleId == r.roleId }
            ClListRow(
                if (r.isEveryone) "@everyone" else r.name,
                subtitle = if (r.isEveryone) "Default role" else "Server role",
                leading = { RoleRowLeading(sid, r, reserve = roles.any { it.icon != null }) },
                trailing = if (canManage && !r.isEveryone) ({
                    Row {
                        ClButton(iconOnly = true, icon = ClIcons.ChevronUp, onClick = { scope.launch { runCatching { Core.engine.moveRole(sid, r.roleId, (idx - 1).toUInt()) }.onFailure { error = it.adminMessage("Failed to reorder role") } } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = idx > 0, contentDescription = "Move ${r.name} up")
                        ClButton(iconOnly = true, icon = ClIcons.ChevronDown, onClick = { scope.launch { runCatching { Core.engine.moveRole(sid, r.roleId, (idx + 1).toUInt()) }.onFailure { error = it.adminMessage("Failed to reorder role") } } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = idx < draggable.size - 1, contentDescription = "Move ${r.name} down")
                    }
                }) else null,
                chevron = true,
                onClick = { selectedId = r.roleId },
            )
        }
        if (canManage) {
            if (newName == null) ClButton("New", { newName = "" }, icon = ClIcons.Plus, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
            else {
                ClInput(newName!!, { newName = uniffi.cl_ffi.plainName(it).take(50) }, placeholder = "Role name…")
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Create", {
                        scope.launch {
                            runCatching { Core.engine.createRole(sid, newName!!) }.onSuccess { selectedId = it.roleId; newName = null; error = null }.onFailure { error = it.adminMessage("Failed to create role") }
                        }
                    }, size = ClButtonSize.Sm, enabled = newName!!.isNotBlank())
                    ClButton("Cancel", { newName = null }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
                }
            }
        } else ClText("You don't have permission to manage roles. Showing them read-only.", Cl.Roles.caption, ClTone.Tertiary)
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
    }
}

@Composable
private fun RoleEditor(server: ServerFfi, role: AdminRoleFfi, all: List<AdminRoleFfi>, canManage: Boolean, onBack: () -> Unit, onDeleted: () -> Unit, onDirty: (Boolean) -> Unit = {}) {
    val sid = server.serverId
    val scope = rememberCoroutineScope()
    val readOnlyDisplay = !canManage || role.isEveryone
    var name by remember(role.roleId) { mutableStateOf(role.name) }
    var hex by remember(role.roleId) { mutableStateOf(role.colorHex ?: "") }
    var bits by remember(role.roleId, role.permissions) { mutableStateOf(role.permissions.toULong()) }
    var error by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    var confirmDelete by remember { mutableStateOf(false) }
    var meanings by remember { mutableStateOf(false) }
    val everyoneBits = remember(all) { all.firstOrNull { it.isEveryone }?.permissions?.toULong() ?: 0uL }
    val ownBits = role.permissions.toULong()
    val permsDirty = bits != ownBits
    LaunchedEffect(permsDirty) { onDirty(permsDirty) }
    androidx.compose.runtime.DisposableEffect(Unit) { onDispose { onDirty(false) } }
    val nameDirty = name.trim() != role.name && name.trim().isNotEmpty()
    val groups = remember { uniffi.cl_ffi.permissionGroups() }
    val color = parseHex(role.colorHex)

    fun patch(block: suspend () -> Unit) { scope.launch { error = null; runCatching { block() }.onFailure { error = it.adminMessage("Failed to update role") } } }

    if (confirmDelete) FlowConfirmSheet("Delete \"${role.name}\"?", "This role will be permanently removed and unassigned from all members.", "Delete Role", onConfirm = {
        scope.launch { runCatching { Core.engine.deleteRole(sid, role.roleId) }.onSuccess { onDeleted() }.onFailure { error = it.adminMessage("Failed to delete role") } }
    }) { confirmDelete = false }
    if (meanings) PermissionMeaningsSheet(groups, null) { meanings = false }

    // The sticky save bar of the channel permission pages: count · Reset · Save, above the gesture bar.
    val changes = java.lang.Long.bitCount((bits xor ownBits).toLong())
    val bar: (@Composable () -> Unit)? = if (permsDirty && canManage) ({
        PermSaveBar(changes, error, null, "Reset", !saving, { bits = ownBits }, saving) {
            scope.launch { saving = true; error = null; runCatching { Core.engine.updateRole(sid, role.roleId, null, null, bits, null, null) }.onFailure { error = it.adminMessage("Failed to save permissions") }; saving = false }
        }
    }) else null

    FlowPage(role.name, server.name, onBack = onBack, bottomBar = bar) {
        if (!canManage) Row(Modifier.padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            chat.cipherline.nativeapp.design.ClIcon(ClIcons.Lock, 14.dp, Cl.Colors.glow); ClText("You don't have permission to manage roles. Showing them read-only.", Cl.Roles.bodySm, ClTone.Warm)
        }
        FlowHeaderCard(role.name.let { if (it.startsWith("@")) it else "@$it" }, if (role.isEveryone) "Default role" else "Server role") {
            // Desktop role hero: the role's icon beside its name; with none, the role's shield in its colour.
            val heroIcon = role.icon
            if (heroIcon != null) RoleIconBadge(sid, heroIcon, 28.dp) else chat.cipherline.nativeapp.design.ClIcon(ClIcons.Shield, 24.dp, color ?: Cl.Colors.lume)
        }
        FlowGroup("Role Name", footer = if (role.isEveryone) "@everyone is the default role and cannot be renamed." else null) {
            Column(Modifier.fillMaxWidth().padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClInput(name, { name = uniffi.cl_ffi.plainName(it).take(50) }, enabled = !readOnlyDisplay, placeholder = "role name")
                if (nameDirty && !readOnlyDisplay) ClButton("Save name", { patch { Core.engine.updateRole(sid, role.roleId, name.trim(), null, null, null, null) } }, size = ClButtonSize.Sm)
            }
        }
        if (!role.isEveryone) FlowGroup("Role Color", footer = if (role.colorHex != null) "Selected: ${role.colorHex} · member names use the highest role's color" else "No color") {
            Column(Modifier.fillMaxWidth().padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(Modifier.size(30.dp).border(2.dp, if (role.colorHex == null) Cl.Colors.text else Cl.Colors.borderStrong, CircleShape).clickable(enabled = !readOnlyDisplay) { hex = ""; patch { Core.engine.updateRole(sid, role.roleId, null, "", null, null, null) } }, contentAlignment = Alignment.Center) { ClText("∅", Cl.Roles.caption, ClTone.Tertiary) }
                    PRESET_COLORS.forEach { c ->
                        val active = role.colorHex.equals(c, ignoreCase = true)
                        Box(Modifier.size(30.dp).background(parseHex(c)!!, CircleShape).border(2.dp, if (active) Cl.Colors.text else Color.Transparent, CircleShape).clickable(enabled = !readOnlyDisplay) { hex = c.lowercase(); patch { Core.engine.updateRole(sid, role.roleId, null, c, null, null, null) } })
                    }
                }
                ClInput(hex, { hex = it.take(7) }, label = "Custom colour (#rrggbb)", placeholder = "#25e0c8", enabled = !readOnlyDisplay)
                val valid = Regex("^#?[0-9a-fA-F]{6}$").matches(hex.trim())
                if (!readOnlyDisplay && hex.isNotBlank() && !hex.equals(role.colorHex, true)) ClButton("Use this colour", { patch { Core.engine.updateRole(sid, role.roleId, null, hex.trim(), null, null, null) } }, size = ClButtonSize.Sm, enabled = valid)
            }
        }
        // Gradient role colours (desktop RoleDisplayEditor "Gradient" card, hidden for @everyone): a second colour the names fade into.
        if (!role.isEveryone) RoleGradientGroup(sid, role, enabled = !readOnlyDisplay) { block -> patch(block) }
        // Desktop: the icon picker is hidden for @everyone (it cannot have one).
        if (!role.isEveryone) RoleIconGroup(sid, role, enabled = !readOnlyDisplay)
        FlowGroup("Options") {
            FlowItem("Allow anyone to @mention this role", first = true, enabled = !readOnlyDisplay, chevron = false, trailing = {
                ClToggle(role.mentionable, { v -> patch { Core.engine.updateRole(sid, role.roleId, null, null, null, v, null) } }, enabled = !readOnlyDisplay, modifier = Modifier.semantics { contentDescription = "Allow anyone to @mention this role" })
            })
            FlowItem("Show members separately in the member list", enabled = !readOnlyDisplay, chevron = false, trailing = {
                ClToggle(role.hoisted, { v -> patch { Core.engine.updateRole(sid, role.roleId, null, null, null, null, v) } }, enabled = !readOnlyDisplay, modifier = Modifier.semantics { contentDescription = "Show members separately in the member list" })
            })
        }
        // ── Permissions ──
        if (bits and 1uL == 1uL) FlowGroup(danger = true) {
            Column(Modifier.fillMaxWidth().padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                ClText("Administrator bypasses every other permission.", Cl.Roles.rowTitle, ClTone.Careful)
                ClText("Members in this role can do anything in the server. Grant carefully.", Cl.Roles.caption, ClTone.Secondary)
            }
        }
        // dividers-roles (owner 2026-11-19: "Roles don't do a good job of showing you what they inherit
        // from other roles below it"). Computed by the core with the server's resolver
        // (cl_sync::role_inheritance): a role inherits ONLY from @everyone; roles below pass nothing
        // up; a member with several roles gets them all combined — previewable below. (The "What this role
        // builds on" ladder card was removed by the owner on 2026-11-19; the captions carry the source.)
        var preview by remember(role.roleId) { mutableStateOf(setOf<String>()) }
        val lines = remember(bits, preview, all) { Core.engine.rolePermissionLines(sid, role.roleId, bits, preview.toList()).associateBy { it.bit } }
        val others = all.filter { !it.isEveryone && it.roleId != role.roleId }.sortedByDescending { it.position }
        if (!role.isEveryone && others.isNotEmpty()) Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            FlowLabel("Preview a member who also has")
            var previewQuery by remember(role.roleId) { mutableStateOf("") }
            if (showRoleSearch(others.size)) RoleSearchField(others.size, previewQuery, { previewQuery = it })
            val shownOthers = filterRoles(others, previewQuery, { it.name }, keep = { it.roleId in preview })
            if (shownOthers.isEmpty()) NoRolesMatch(previewQuery)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                shownOthers.forEach { o ->
                    val on = o.roleId in preview
                    val tint = parseHex(o.colorHex) ?: Cl.Colors.muted
                    // The channel screens' chip (48 dp touch, 18 dp radius, label type) carrying the role's own colour.
                    Box(Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).clickable { preview = if (on) preview - o.roleId else preview + o.roleId }
                        .semantics(mergeDescendants = true) { stateDescription = if (on) "Included" else "Not included" }, contentAlignment = Alignment.Center) {
                        Row(Modifier.background(if (on) tint.copy(alpha = 0.16f) else Cl.Colors.surface, RoundedCornerShape(18.dp))
                            .border(if (on) 1.5.dp else 1.dp, if (on) tint else Cl.Colors.border, RoundedCornerShape(18.dp)).padding(horizontal = 12.dp, vertical = 7.dp),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            if (on) chat.cipherline.nativeapp.design.ClIcon(ClIcons.Check, 13.dp, tint, strokeWidth = 3f) else Box(Modifier.size(8.dp).background(tint, CircleShape))
                            ClText("@" + o.name, Cl.Roles.label, if (on) ClTone.Body else ClTone.Secondary, maxLines = 1)
                        }
                    }
                }
            }
            ClText(if (preview.isEmpty()) "Pick roles to see what someone holding them as well would get." else "Showing a member with @${role.name}" + others.filter { it.roleId in preview }.joinToString("") { " + @${it.name}" } + ".", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 6.dp))
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            ClButton("What do these mean?", { meanings = true }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
        }
        groups.forEach { g ->
            val own = g.rows.count { uniffi.cl_ffi.chipState(bits, everyoneBits, it.bit, role.isEveryone).own }
            val inherited = g.rows.count { lines[it.bit]?.let { l -> l.effective && !l.own } == true }
            Column(Modifier.fillMaxWidth()) {
                PermSectionHeaderNote(g.title, "$own on here" + if (inherited > 0) " · $inherited inherited" else "")
                FlowGroup {
                    g.rows.forEachIndexed { i, row ->
                        val st = uniffi.cl_ffi.chipState(bits, everyoneBits, row.bit, role.isEveryone)
                        val line = lines[row.bit]
                        // Row anatomy of the channel permission pages: title, then the result in words (the
                        // danger warning stays on screen; where an ON permission comes from), the control right.
                        PermRow(row.label, first = i == 0, danger = row.danger, locked = !canManage, captions = {
                            if (row.danger) ClText(row.description, Cl.Roles.caption, ClTone.Careful)
                            line?.let { SourceLine(it) }
                        }) {
                            OnOffSegment(st.own, canManage, row.label) { bits = uniffi.cl_ffi.togglePermissionBit(bits, row.bit) }
                        }
                    }
                }
            }
        }
        RoleMembers(sid, role, canManage) { error = it }
        if (canManage && !role.isEveryone) FlowGroup(danger = true) { FlowItem("Delete Role", icon = ClIcons.Delete, first = true, danger = true, chevron = false) { confirmDelete = true } }
        if (bar == null) error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(horizontal = 6.dp)) }
        FlowEndSpace()
    }
}

/** Desktop RoleMembersEditor: members with the role (remove), then add from the rest (search). */
@Composable
private fun RoleMembers(sid: String, role: AdminRoleFfi, canManage: Boolean, onError: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    var members by remember(role.roleId) { mutableStateOf<List<RosterMemberFfi>>(Core.engine.rosterMembers(sid)) }
    var query by remember { mutableStateOf("") }
    LaunchedEffect(role.roleId) {
        runCatching { Core.engine.refreshRoster(sid) }
        members = withContext(Dispatchers.IO) { Core.engine.rosterMembers(sid) }
        Core.events.collect { if (it is EngineEventFfi.ServersChanged) members = withContext(Dispatchers.IO) { Core.engine.rosterMembers(sid) } }
    }
    fun label(m: RosterMemberFfi) = m.nickname ?: m.username
    if (role.isEveryone) { FlowGroup("Members") { FlowItem("All members have @everyone", first = true, chevron = false) }; return }
    val with = members.filter { role.roleId in it.roleIds }
    val without = members.filter { role.roleId !in it.roleIds }.filter { query.isBlank() || label(it).contains(query, true) || it.username.contains(query, true) }
    if (with.isEmpty()) FlowLabel("Members with this role · 0")
    else FlowGroup("Members with this role · ${with.size}") {
        with.forEachIndexed { i, m ->
            FlowItem(label(m), first = i == 0, chevron = false, trailing = if (canManage) ({ ClButton("Remove", { scope.launch { runCatching { Core.engine.assignRole(sid, m.userId, role.roleId, false) }.onFailure { onError(it.adminMessage("Failed to remove role")) } } }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm) }) else null)
        }
    }
    if (canManage) Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        chat.cipherline.nativeapp.design.ClSearchField(query, { query = it }, "Search members…")
        if (without.isEmpty()) ClText(if (query.isNotBlank()) "No members match that search." else "All members already have this role.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 6.dp))
        else FlowGroup {
            without.take(40).forEachIndexed { i, m ->
                FlowItem(label(m), first = i == 0, chevron = false, trailing = { ClButton("Add", { scope.launch { runCatching { Core.engine.assignRole(sid, m.userId, role.roleId, true) }.onFailure { onError(it.adminMessage("Failed to assign role")) } } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) })
            }
        }
    }
}

/**
 * Under a permission: where it is ON from when this role doesn't set it itself — the channel page's caption
 * (same type, same green, one line) in the channel page's words (core `describe_reason`): "Allowed by
 * @everyone", "Allowed by @Helper role", "Allowed by Administrator" (owner 2026-11-19). Nothing when this role sets it
 * (the control shows it) or when it is off.
 */
internal fun roleSourceCaption(l: uniffi.cl_ffi.RolePermLineFfi): String? {
    if (l.own || !l.effective) return null
    fun at(n: String) = if (n.startsWith("@")) n else "@$n"
    return when (l.source) {
        "everyone" -> "Allowed by @everyone"
        "role" -> l.sourceName?.let { "Allowed by ${at(it)} role" }
        "admin" -> "Allowed by Administrator"
        else -> null
    }
}

@Composable
private fun SourceLine(l: uniffi.cl_ffi.RolePermLineFfi) {
    val text = roleSourceCaption(l) ?: return
    ClText("✓ $text", Cl.Roles.caption, ClTone.Ok, maxLines = 1)
}

/**
 * The role list row's leading mark: the colour dot, then (desktop role dropdown) the role's own icon at 14 px; decorative, the name is the
 * row title. [reserve]: some role in the list has an icon, so a role without one keeps the slot and every title lines up.
 */
@Composable
internal fun RoleRowLeading(serverId: String, r: AdminRoleFfi, reserve: Boolean = false) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        val sw = parseHex(r.colorHex)
        Box(Modifier.size(14.dp).then(if (sw != null) Modifier.background(roleSwatchBrush(sw, r.secondaryHex?.let(::parseHex)), CircleShape) else Modifier.background(Cl.Colors.faint, CircleShape)))
        val ic = r.icon
        if (ic != null) RoleIconBadge(serverId, ic, 14.dp, decorative = true)
        else if (reserve) androidx.compose.foundation.layout.Spacer(Modifier.size(14.dp * androidx.compose.ui.platform.LocalDensity.current.fontScale.coerceIn(1f, 2f)))
    }
}

/**
 * Desktop "Gradient" card: a toggle (off without a role colour), then the end colour (presets + custom hex), the
 * `#primary → #secondary` line and the role name drawn in the gradient. Turning it on starts from the palette colour after
 * the primary (core `gradient_start`); off sends -1. A note when this theme had to adjust a stop for readability.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RoleGradientGroup(sid: String, role: AdminRoleFfi, enabled: Boolean, patch: (suspend () -> Unit) -> Unit) {
    val copy = remember { uniffi.cl_ffi.moderationCopy() }
    val primary = role.colorHex
    val on = primary != null && role.secondaryHex != null
    var custom by remember(role.roleId) { mutableStateOf(role.secondaryHex ?: "") }
    FlowGroup {
        FlowItem("Gradient", sub = if (primary != null) copy.gradientHintOn else copy.gradientHintNoPrimary, first = true, enabled = enabled && primary != null, chevron = false, trailing = {
            ClToggle(on, { v ->
                patch {
                    val end = if (v) uniffi.cl_ffi.gradientStart(primary ?: return@patch, PRESET_COLORS.toList()) else null
                    if (v && end == null) return@patch
                    custom = end ?: ""
                    Core.engine.setRoleSecondaryColor(sid, role.roleId, end)
                }
            }, enabled = enabled && primary != null, modifier = Modifier.semantics { contentDescription = "Gradient" })
        })
        if (on && primary != null) Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp).padding(bottom = 14.dp, top = 4.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Gradient end color", Cl.Roles.caption, ClTone.Tertiary)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                PRESET_COLORS.forEach { c ->
                    val active = role.secondaryHex.equals(c, ignoreCase = true)
                    Box(Modifier.size(30.dp).background(parseHex(c)!!, CircleShape).border(2.dp, if (active) Cl.Colors.text else Color.Transparent, CircleShape)
                        .semantics { contentDescription = "Gradient end color $c"; selected = active }
                        .clickable(enabled = enabled) { custom = c.lowercase(); patch { Core.engine.setRoleSecondaryColor(sid, role.roleId, c) } })
                }
            }
            ClInput(custom, { custom = it.take(7) }, label = "Custom end colour (#rrggbb)", placeholder = "#9b59b6", enabled = enabled)
            val valid = Regex("^#?[0-9a-fA-F]{6}$").matches(custom.trim())
            if (enabled && custom.isNotBlank() && !custom.trim().removePrefix("#").equals(role.secondaryHex?.removePrefix("#"), true))
                ClButton("Use this colour", { patch { Core.engine.setRoleSecondaryColor(sid, role.roleId, "#" + custom.trim().removePrefix("#")) } }, size = ClButtonSize.Sm, enabled = valid)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText("$primary → ${role.secondaryHex}", Cl.Roles.monoSm, ClTone.Secondary, maxLines = 1)
                RoleNameText(role.name, Cl.Roles.rowTitle, Cl.Colors.text, parseHex(primary), parseHex(role.secondaryHex), modifier = Modifier.weight(1f, fill = false))
            }
            // Desktop: "Shown slightly adjusted on this theme so names stay readable." when either stop moved.
            val p = parseHex(primary); val sc = parseHex(role.secondaryHex)
            if (p != null && sc != null && chat.cipherline.nativeapp.design.ClTheme.palette.nameMinContrast > 1f &&
                (chat.cipherline.nativeapp.design.readableNameColor(p) != p || chat.cipherline.nativeapp.design.readableNameColor(sc) != sc))
                ClText("Shown slightly adjusted on this theme so names stay readable.", Cl.Roles.caption, ClTone.Tertiary)
        }
    }
}
