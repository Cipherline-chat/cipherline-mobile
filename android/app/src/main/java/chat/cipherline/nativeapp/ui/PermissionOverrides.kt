@file:OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.ui.semantics.heading
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.PushPage
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.AdminRoleFfi
import uniffi.cl_ffi.OverrideFfi
import uniffi.cl_ffi.RosterMemberFfi
import uniffi.cl_ffi.ServerFfi

/** Tri-state of one bit in an override: Deny / Inherit / Allow (desktop `TriStateControl`). */
internal fun triOf(o: OverrideFfi?, bit: ULong): Int = if (o == null) 0 else if (o.allow and bit != 0uL) 1 else if (o.deny and bit != 0uL) -1 else 0

internal fun withTri(o: OverrideFfi, bit: ULong, state: Int): OverrideFfi {
    val allow = (o.allow and bit.inv()) or (if (state > 0) bit else 0uL)
    val deny = (o.deny and bit.inv()) or (if (state < 0) bit else 0uL)
    return o.copy(allow = allow, deny = deny)
}

/**
 * In-memory clipboard for permission overrides (desktop `permClipboard.ts`): session state only, shared
 * by every open channel / category editor, and bound to the server it was copied in (role ids mean
 * nothing elsewhere). Deliberately not the system clipboard.
 */
internal object PermClipboard {
    class Role(val serverId: String, val label: String, val allow: ULong, val deny: ULong)
    class Whole(val serverId: String, val label: String, val draft: List<OverrideFfi>)
    var role by mutableStateOf<Role?>(null)
    var whole by mutableStateOf<Whole?>(null)
}

/**
 * ADVANCED PERMISSIONS (the last permission layer, docs/design/channel-flows.md §5.2): desktop's
 * ChannelPermissionEditor rebuilt for a phone. Level 1 = this page: the roles and members that have
 * their own rules, each with a one-line summary, plus Preview as a member, Add a role / member,
 * Copy all / Paste all / Copy from…, Sync with the category. Level 2 = one target's page: every
 * permission as a 48 dp Deny · Inherit · Allow segment with the live result in words. All of it is a
 * DRAFT (several bits belong together; preview shows the draft before it is real); a sticky bar says
 * "N changes" with Undo and Save. The guard (locks, "you don't have this permission"), the live
 * result and preview-as-member come from the core (override_guard / override_editor_view).
 */
@Composable
internal fun AdvancedPermissionsPage(server: ServerFfi, scope: String, id: String, kind: String, title: String, categoryId: String?, onDismiss: () -> Unit, onDirty: (Boolean) -> Unit = {},
                                     draftOf: List<OverrideFfi>? = null, onDraftDone: ((List<OverrideFfi>) -> Unit)? = null) {
    // DRAFT MODE (channel-create lane): the channel / category does not exist yet. The page edits the create
    // form's draft (baseline = nothing) and "Done" hands it back; the create applies it.
    val unsaved = draftOf != null
    val oid: String? = if (unsaved) null else id
    val sid = server.serverId
    val co = rememberCoroutineScope()
    var roles by remember { mutableStateOf<List<AdminRoleFfi>>(Core.engine.adminRoles(sid)) }
    var members by remember { mutableStateOf<List<RosterMemberFfi>>(Core.engine.rosterMembers(sid)) }
    var baseline by remember { mutableStateOf<List<OverrideFfi>?>(null) }
    var draft by remember { mutableStateOf<List<OverrideFfi>>(emptyList()) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var saveError by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    var syncName by remember { mutableStateOf<String?>(null) }
    var ctxReady by remember { mutableStateOf(false) }
    var previewUser by remember { mutableStateOf<String?>(null) }
    var openTarget by remember { mutableStateOf<String?>(null) }
    var sheet by remember { mutableStateOf<String?>(null) }
    val history = remember { mutableStateListOf<Pair<String, List<OverrideFfi>>>() }
    LaunchedEffect(id) {
        runCatching { roles = Core.engine.refreshAdminRoles(sid) }
        runCatching { Core.engine.refreshRoster(sid); members = withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.rosterMembers(sid) } }
        syncName = runCatching { Core.engine.overrideEditorOpen(sid, scope, oid, categoryId) }.getOrNull()
        ctxReady = true
        if (unsaved) { baseline = emptyList(); draft = draftOf.orEmpty() }
        else runCatching { Core.engine.listOverrides(sid, scope, id) }.onSuccess { baseline = it; draft = it }.onFailure { loadError = it.adminMessage("Couldn't load permissions") }
    }
    val base = baseline
    val mask = remember(kind) { uniffi.cl_ffi.overrideMask(kind) }
    fun key(o: OverrideFfi) = "${o.targetKind}:${o.targetId}"
    fun nameOf(kindOf: String, tid: String): String = if (kindOf == "role") roles.firstOrNull { it.roleId == tid }?.let { if (it.isEveryone) "@everyone" else it.name } ?: "Role"
        else members.firstOrNull { it.userId == tid }?.let { it.nickname ?: it.username } ?: "Member"
    fun nameOf(o: OverrideFfi) = nameOf(o.targetKind, o.targetId)
    fun commit(next: List<OverrideFfi>, label: String) {
        if (next.toSet() == draft.toSet()) return
        history.add(label to draft); if (history.size > 40) history.removeAt(0)
        draft = next; saveError = null
    }
    val changes = remember(draft, base) {
        if (base == null) 0 else {
            val b = base.associateBy { key(it) }; val d = draft.associateBy { key(it) }
            (b.keys + d.keys).count { k -> val x = b[k]; val y = d[k]; (x?.allow ?: 0uL) != (y?.allow ?: 0uL) || (x?.deny ?: 0uL) != (y?.deny ?: 0uL) || (x == null) != (y == null) }
        }
    }
    val dirty = if (unsaved) draft.toSet() != draftOf.orEmpty().toSet() else changes > 0
    val leave = rememberDiscardGuard(dirty, onDirty, onDismiss)
    // The guard + the live result of the UNSAVED draft for the open target (or the previewed member).
    var view by remember { mutableStateOf<uniffi.cl_ffi.OverrideEditorViewFfi?>(null) }
    LaunchedEffect(ctxReady, draft, base, openTarget, previewUser, kind) {
        if (!ctxReady || base == null) return@LaunchedEffect
        val sel = openTarget?.split(":", limit = 2)
        view = withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.overrideEditorView(sid, scope, oid, kind, base, draft, sel?.getOrNull(0) ?: "", sel?.getOrNull(1) ?: "", previewUser) }.getOrNull() }
    }
    val noManage = view?.let { !it.canManageHere } ?: false
    val scopeLabel = if (scope == "category") "this category" else "this channel"
    fun save() {
        val b = base ?: return
        if (unsaved) { onDirty(false); onDraftDone?.invoke(draft); return }
        co.launch {
            saving = true; saveError = null
            runCatching { Core.engine.saveOverrides(sid, scope, id, b, draft) }.onSuccess { failures ->
                val fresh = runCatching { Core.engine.listOverrides(sid, scope, id) }.getOrDefault(draft)
                baseline = fresh
                if (failures.isNotEmpty()) saveError = "${failures.size} change${if (failures.size == 1) " wasn’t" else "s weren’t"} saved: ${failures.first()}"
                else { draft = fresh; history.clear(); FlowSnack.show("Permissions saved") }
            }.onFailure { saveError = it.adminMessage("Couldn't save permissions") }
            saving = false
        }
    }
    val bar: @Composable () -> Unit = {
        PermSaveBar(changes, saveError, if (view?.selfLockout == true) "With these settings you won’t be able to see $scopeLabel yourself." else null,
            "Undo", history.isNotEmpty() && !saving, { history.removeLastOrNull()?.let { (_, prev) -> draft = prev } }, saving, if (unsaved) "Done" else "Save") { save() }
    }

    // ── level 2: one role's / member's rules ──
    PushPage(openTarget, onBack = { openTarget = null }) { k ->
        val (tk, tid) = k.split(":", limit = 2).let { it[0] to it[1] }
        val o = draft.firstOrNull { key(it) == k } ?: OverrideFfi(tk, tid, 0uL, 0uL)
        TargetPermissionsPage(sid, kind, scopeLabel, nameOf(tk, tid), o, view, noManage, previewName = previewUser?.let { p -> members.firstOrNull { it.userId == p }?.let { it.nickname ?: it.username } },
            bottomBar = if (dirty) bar else null, onBack = { openTarget = null },
            onCommit = { next, label -> commit(next, label) }, draft = draft, mask = mask,
            onRemove = { commit(draft.filter { key(it) != k }, "Remove ${nameOf(tk, tid)}"); openTarget = null })
    }
    when (sheet) {
        "role" -> PickSheet("Add a role", roles.filter { r -> draft.none { it.targetKind == "role" && it.targetId == r.roleId } }.sortedByDescending { it.position }.map { (if (it.isEveryone) "@everyone" else it.name) to it.roleId }, search = false, roles = true,
            onPick = { rid -> commit(draft + OverrideFfi("role", rid, 0uL, 0uL), "Add ${nameOf("role", rid)}"); openTarget = "role:$rid" }) { sheet = null }
        "member" -> PickSheet("Add a member", members.filter { m -> draft.none { it.targetKind == "member" && it.targetId == m.userId } }.map { (it.nickname ?: it.username) to it.userId }, search = true,
            onPick = { uid -> commit(draft + OverrideFfi("member", uid, 0uL, 0uL), "Add ${nameOf("member", uid)}"); openTarget = "member:$uid" }) { sheet = null }
        "preview" -> PickSheet("Preview as a member", listOf("No preview" to "") + members.take(300).map { (it.nickname ?: it.username) to it.userId }, search = true,
            onPick = { uid -> previewUser = uid.ifEmpty { null } }) { sheet = null }
        "copyfrom" -> {
            val sources = remember(sid, scope, id) {
                val l = Core.engine.serverLayout(sid)
                l?.categories.orEmpty().filter { !(scope == "category" && it.categoryId == id) }.map { c -> (if (c.parentCategoryId != null) "Sub-category · ${categoryPickLabel(l?.categories.orEmpty(), c)}" else "Category · ${c.name}") to "category:${c.categoryId}" } +
                    l?.channels.orEmpty().filter { !(scope == "channel" && it.channelId == id) && (it.kind == kind || (kind == "text") == (it.kind != "huddle")) }.map { (if (it.kind == "text") "#${it.name}" else "Calls · ${it.name}") to "channel:${it.channelId}" }
            }
            PickSheet("Copy rules from…", sources, search = sources.size > 8, onPick = { v ->
                val (sk, sid2) = v.split(":", limit = 2).let { it[0] to it[1] }
                val label = sources.firstOrNull { it.second == v }?.first ?: "there"
                co.launch {
                    runCatching { Core.engine.listOverrides(sid, sk, sid2) }
                        .onSuccess { commit(uniffi.cl_ffi.overrideReplaceAll(draft, it, mask), "Copy from $label"); FlowSnack.show("Copied rules from $label — Save to apply") }
                        .onFailure { FlowSnack.show("Couldn’t load $label’s permissions") }
                }
            }) { sheet = null }
        }
    }

    FlowPage("Advanced permissions", title, onBack = leave, bottomBar = if (dirty) bar else null) {
        loadError?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        if (base == null) { if (loadError == null) ClText("Loading permissions…", Cl.Roles.caption, ClTone.Tertiary); return@FlowPage }
        if (noManage) ClText("You need View Channel and Manage Channels in $scopeLabel to change these — everything here is read-only.", Cl.Roles.bodySm, ClTone.Warm, modifier = Modifier.padding(horizontal = 6.dp))
        val previewName = previewUser?.let { p -> members.firstOrNull { it.userId == p }?.let { it.nickname ?: it.username } }
        FlowGroup {
            FlowItem("Preview as a member", previewName ?: "Off", icon = ClIcons.Eye, first = true) { sheet = "preview" }
        }
        val targets = draft.sortedWith(compareBy({ it.targetKind != "role" }, { o -> -(roles.firstOrNull { it.roleId == o.targetId }?.position ?: 0L) }, { nameOf(it) }))
        FlowGroup("Rules", footer = if (targets.isEmpty()) "No rules yet." else null) {
            targets.forEachIndexed { i, o ->
                val k = key(o)
                val allowed = java.lang.Long.bitCount((o.allow and mask).toLong()); val denied = java.lang.Long.bitCount((o.deny and mask).toLong())
                val locked = view?.locked?.firstOrNull { it.key == k }?.reason
                FlowItem(nameOf(o), value = listOfNotNull(if (allowed > 0) "$allowed ✓" else null, if (denied > 0) "$denied ✕" else null).joinToString("  ").ifEmpty { null },
                    icon = if (locked != null) ClIcons.Lock else if (o.targetKind == "member") ClIcons.Users else ClIcons.Shield, first = i == 0) { openTarget = k }
            }
            if (!noManage) {
                FlowItem("Add a role", icon = ClIcons.Plus, first = targets.isEmpty(), chevron = false) { sheet = "role" }
                FlowItem("Add a member", icon = ClIcons.Plus, chevron = false) { sheet = "member" }
            }
        }
        if (!noManage) {
            val clipWhole = PermClipboard.whole?.takeIf { it.serverId == sid }
            FlowGroup("Copy & sync") {
                syncName?.let { cat -> FlowItem("Sync with ‘$cat’", icon = ClIcons.Link, first = true, chevron = false, enabled = draft.any { (it.allow or it.deny) and mask != 0uL }) { commit(uniffi.cl_ffi.overrideReplaceAll(draft, emptyList(), mask), "Sync with ‘$cat’"); FlowSnack.show("Following ‘$cat’ — Save to apply") } }
                FlowItem("Copy all rules", icon = ClIcons.Copy, first = syncName == null, chevron = false) { PermClipboard.whole = PermClipboard.Whole(sid, title, draft); FlowSnack.show("Copied all rules from $title") }
                FlowItem("Paste all rules", value = clipWhole?.label, icon = ClIcons.Clip, chevron = false, enabled = clipWhole != null) { clipWhole?.let { commit(uniffi.cl_ffi.overrideReplaceAll(draft, it.draft, mask), "Paste from ${it.label}") } }
                FlowItem("Copy rules from…", icon = ClIcons.Download) { sheet = "copyfrom" }
            }
        }
        FlowEndSpace()
    }
}

/** One role's / member's rules: bulk row, then sections of permissions with a 3-way segment each. */
@Composable
private fun TargetPermissionsPage(
    sid: String, kind: String, scopeLabel: String, name: String, o: OverrideFfi, view: uniffi.cl_ffi.OverrideEditorViewFfi?, noManage: Boolean, previewName: String?,
    bottomBar: (@Composable () -> Unit)?, onBack: () -> Unit, onCommit: (List<OverrideFfi>, String) -> Unit, draft: List<OverrideFfi>, mask: ULong, onRemove: () -> Unit,
) {
    val sections = remember(kind) { uniffi.cl_ffi.channelPermissionSections(kind) }
    val k = "${o.targetKind}:${o.targetId}"
    val locked = view?.locked?.firstOrNull { it.key == k }?.reason
    val frozen = locked != null || noManage
    val editable = view?.editable ?: ULong.MAX_VALUE
    val clipRole = PermClipboard.role?.takeIf { it.serverId == sid }
    fun update(next: OverrideFfi, label: String) = onCommit(draft.filter { "${it.targetKind}:${it.targetId}" != k } + next, label)
    FlowPage(name, if (o.targetKind == "member") "Member · $scopeLabel" else "Role · $scopeLabel", onBack = onBack, bottomBar = bottomBar) {
        if (locked != null) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClIcon(ClIcons.Lock, 14.dp, Cl.Colors.glow); ClText("Read-only for you — $locked", Cl.Roles.bodySm, ClTone.Warm)
        }
        var meanings by remember { mutableStateOf(false) }
        if (meanings) PermissionMeaningsSheet(sections, "✓ Allow · — Inherit (from the roles and the category) · ✕ Deny") { meanings = false }
        Row(verticalAlignment = Alignment.CenterVertically) {
            ClText(previewName?.let { "Showing $it’s result" } ?: "", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1, modifier = Modifier.weight(1f).padding(start = 6.dp))
            ClButton("What do these mean?", { meanings = true }, variant = ClButtonVariant.Link, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm)
        }
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            FlowChip("Allow all", false, enabled = !frozen) { onCommit(uniffi.cl_ffi.overrideSetMask(draft, o.targetKind, o.targetId, mask, 1), "Allow all for $name") }
            FlowChip("Deny all", false, enabled = !frozen) { onCommit(uniffi.cl_ffi.overrideSetMask(draft, o.targetKind, o.targetId, mask, -1), "Deny all for $name") }
            FlowChip("Reset", false, enabled = !frozen) { onCommit(uniffi.cl_ffi.overrideSetMask(draft, o.targetKind, o.targetId, mask, 0), "Clear $name") }
            FlowChip("Copy", false) { PermClipboard.role = PermClipboard.Role(sid, "$name in $scopeLabel", o.allow and mask, o.deny and mask); FlowSnack.show("Copied $name’s rules") }
            if (clipRole != null) FlowChip("Paste", false, enabled = !frozen) { onCommit(uniffi.cl_ffi.overridePasteTarget(draft, o.targetKind, o.targetId, clipRole.allow, clipRole.deny, mask), "Paste onto $name") }
        }
        sections.forEach { sec ->
            val secMask = sec.rows.fold(0uL) { m, r -> m or r.bit }
            val secLocked = frozen || (secMask and editable) == 0uL
            val cur = sec.rows.map { triOf(o, it.bit) }.distinct().singleOrNull()
            // Small section header carrying the whole-section control; rows: title + one-line result + a compact ✕ / ✓ switch.
            Column(Modifier.fillMaxWidth()) {
                PermSectionHeader(sec.title) {
                    TriSegment(cur, !secLocked, "${sec.title}, whole section", compact = true) { s -> onCommit(uniffi.cl_ffi.overrideSetMask(draft, o.targetKind, o.targetId, secMask, s), "${triWord(s)} all in ${sec.title} for $name") }
                }
                FlowGroup {
                    sec.rows.forEachIndexed { i, row ->
                        val st = triOf(o, row.bit)
                        val bv = view?.rows?.firstOrNull { it.bit == row.bit }
                        val cantChange = frozen || (bv?.cantChange ?: ((row.bit and editable.inv()) != 0uL))
                        PermRow(row.label, first = i == 0, danger = row.danger, locked = cantChange, captions = {
                            bv?.let { b ->
                                ClText((if (b.allowed) "✓ " else "✕ ") + b.why, Cl.Roles.caption, if (b.allowed) ClTone.Ok else ClTone.Careful, maxLines = 1)
                            }
                        }) {
                            TriSegment(st, !cantChange, row.label, compact = true) { s -> update(withTri(o, row.bit, s), "Set ${row.label} for $name") }
                        }
                    }
                }
                if (secLocked && !frozen) ClText("You don’t hold these here, so you can’t change them.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 6.dp, top = 4.dp))
            }
        }
        if (!frozen) FlowGroup(danger = true) { FlowItem("Remove ${if (o.targetKind == "member") "this member’s" else "this role’s"} rules", icon = ClIcons.Delete, first = true, danger = true, chevron = false) { onRemove() } }
        FlowEndSpace()
    }
}

private fun triWord(s: Int) = when { s < 0 -> "Deny"; s > 0 -> "Allow"; else -> "Inherit" }

/**
 * Deny · Inherit · Allow as one segmented control (each segment a 48 dp radio). [state] null = mixed
 * (a section whose rows differ). Colours: Deny = flash, Inherit = neutral, Allow = ok.
 */
@Composable
internal fun TriSegment(state: Int?, enabled: Boolean, label: String, compact: Boolean = false, onChange: (Int) -> Unit) =
    PermSegment(TRI_OPTIONS, state, enabled, label, compact, onChange)

/**
 * role-perms-look: a ROLE permission is on / off (no inherit, no deny), so its control is the same
 * segmented control as [TriSegment] with two segments: — (not granted by this role, neutral like
 * Inherit) and ✓ (granted, ok like Allow). Never a fake third state.
 */
@Composable
internal fun OnOffSegment(on: Boolean, enabled: Boolean, label: String, onChange: (Boolean) -> Unit) =
    PermSegment(ON_OFF_OPTIONS, if (on) 1 else 0, enabled, label, compact = true) { onChange(it > 0) }

/** One segment: its value, its spoken word, the glyph of the wide form, the icon of the compact form. */
internal class SegOption(val value: Int, val word: String, val glyph: String, val icon: chat.cipherline.nativeapp.design.ClIconData)

private val TRI_OPTIONS = listOf(SegOption(-1, "Deny", "✕", ClIcons.Close), SegOption(0, "Inherit", "/", ClIcons.Minimize), SegOption(1, "Allow", "✓", ClIcons.Check))
private val ON_OFF_OPTIONS = listOf(SegOption(0, "Off", "—", ClIcons.Minimize), SegOption(1, "On", "✓", ClIcons.Check))

/** The permission screens' segmented control (shared by channel overrides and role permissions). */
@Composable
private fun PermSegment(options: List<SegOption>, state: Int?, enabled: Boolean, label: String, compact: Boolean, onChange: (Int) -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(Modifier.then(if (compact) Modifier else Modifier.fillMaxWidth()).clip(shape).background(Cl.Colors.surface).border(1.dp, Cl.Colors.border, shape)) {
        for (o in options) {
            val s = o.value
            val on = state == s
            val bg = if (!on) androidx.compose.ui.graphics.Color.Transparent else when (s) { -1 -> Cl.Colors.flash.copy(alpha = 0.22f); 1 -> Cl.Colors.ok.copy(alpha = 0.22f); else -> Cl.Colors.raise }
            val fg = if (!enabled) ClTone.Tertiary else if (!on) ClTone.Secondary else when (s) { -1 -> ClTone.Careful; 1 -> ClTone.Ok; else -> ClTone.Body }
            Box(
                Modifier.then(if (compact) Modifier.size(width = 44.dp, height = 48.dp) else Modifier.weight(1f).heightIn(min = 48.dp)).background(bg)
                    .then(if (enabled) Modifier.clickable { onChange(s) } else Modifier)
                    .semantics(mergeDescendants = true) { role = Role.RadioButton; selected = on; contentDescription = "$label: ${o.word}" },
                contentAlignment = Alignment.Center,
            ) {
                if (compact) ClIcon(o.icon, 16.dp, fg.color, strokeWidth = if (on) 3f else 2.2f)
                else ClText("${o.glyph}  ${o.word}", Cl.Roles.label, fg, modifier = Modifier.padding(horizontal = 6.dp))
            }
        }
    }
}

/**
 * The sticky bar of the permission pages: "N changes", a secondary action (Undo / Reset) and Save. At large
 * text sizes the count gets its own line above the buttons instead of breaking letter by letter.
 */
@Composable
internal fun PermSaveBar(changes: Int, error: String?, warning: String?, secondary: String, secondaryEnabled: Boolean, onSecondary: () -> Unit, saving: Boolean, saveLabel: String = "Save", onSave: () -> Unit) {
    val big = androidx.compose.ui.platform.LocalDensity.current.fontScale > 1.3f
    val count: @Composable (Modifier) -> Unit = { m -> ClText("$changes change${if (changes == 1) "" else "s"}", Cl.Roles.bodySm, ClTone.Secondary, modifier = m) }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
        warning?.let { ClText(it, Cl.Roles.caption, ClTone.Warm) }
        if (big) count(Modifier)
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (big) Box(Modifier.weight(1f)) else count(Modifier.weight(1f))
            ClButton(secondary, onSecondary, variant = ClButtonVariant.Ghost, enabled = secondaryEnabled)
            ClButton(if (saving) "Saving…" else saveLabel, onSave, enabled = !saving, loading = saving)
        }
    }
}

/**
 * A section header whose trailing part is a note (the role page's counts): the title is never squeezed —
 * at large text sizes the note wraps under it.
 */
@Composable
internal fun PermSectionHeaderNote(title: String, note: String) {
    androidx.compose.foundation.layout.FlowRow(Modifier.fillMaxWidth().padding(start = 6.dp, end = 6.dp, bottom = 4.dp), horizontalArrangement = Arrangement.SpaceBetween, verticalArrangement = Arrangement.Center) {
        ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(end = 8.dp).semantics { heading() })
        ClText(note, Cl.Roles.caption, ClTone.Tertiary)
    }
}

/** A permission section's header: the small uppercase title, then an optional trailing control or note. */
@Composable
internal fun PermSectionHeader(title: String, trailing: (@Composable () -> Unit)? = null) {
    Row(Modifier.fillMaxWidth().padding(start = 6.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.weight(1f).semantics { heading() })
        trailing?.invoke()
    }
}

/**
 * One permission inside a [FlowGroup]: inset hairline above (unless [first]), the title (warm when
 * dangerous, tertiary when you can't change it), caption lines under it, the control on the right. 56 dp min.
 */
@Composable
internal fun PermRow(title: String, first: Boolean, danger: Boolean, locked: Boolean, captions: @Composable ColumnScope.() -> Unit = {}, control: @Composable () -> Unit) {
    if (!first) Box(Modifier.padding(start = 14.dp).fillMaxWidth().background(Cl.Colors.border.copy(alpha = 0.6f)).heightIn(min = 1.dp, max = 1.dp))
    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 14.dp, end = 8.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Column(Modifier.weight(1f)) {
            ClText(title, Cl.Roles.rowTitle, if (danger) ClTone.Warm else if (locked) ClTone.Tertiary else ClTone.Body, maxLines = 2)
            captions()
        }
        control()
    }
}

/** A sheet that lists [items] (label to value) with an optional search; one tap picks and closes. */
@Composable
internal fun PickSheet(title: String, items: List<Pair<String, String>>, search: Boolean, roles: Boolean = false, onPick: (String) -> Unit, onDismiss: () -> Unit) {
    var q by remember { mutableStateOf("") }
    chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) { closer ->
        val maxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.7f).dp
        Column(Modifier.fillMaxWidth().imePadding().padding(horizontal = 14.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 6.dp))
            // Roles: the desktop rule (search only above ROLE_SEARCH_THRESHOLD). Members: always searchable.
            if (roles) { if (showRoleSearch(items.size)) RoleSearchField(items.size, q, { q = it }) }
            else if (search) chat.cipherline.nativeapp.design.ClSearchField(q, { q = it }, "Search…")
            val shown = filterRoles(items, q, { it.first })
            Column(Modifier.fillMaxWidth().heightIn(max = maxH).verticalScroll(rememberScrollState())) {
                if (shown.isEmpty()) { if (items.isEmpty()) ClText("Nothing left to add.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(8.dp)) else if (roles) NoRolesMatch(q) else ClText("No matches.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(8.dp)) }
                FlowGroup {
                    shown.take(200).forEachIndexed { i, (label, v) -> FlowItem(label, first = i == 0, chevron = false) { onPick(v); closer.close() } }
                }
            }
        }
    }
}

/** "What do these mean?": every permission of this kind with desktop's description, in one sheet. */
@Composable
internal fun PermissionMeaningsSheet(sections: List<uniffi.cl_ffi.PermGroupFfi>, legend: String?, onDismiss: () -> Unit) {
    chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) {
        val maxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.8f).dp
        Column(Modifier.fillMaxWidth().heightIn(max = maxH).verticalScroll(rememberScrollState()).padding(horizontal = 18.dp).padding(bottom = 18.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText("What these permissions mean", Cl.Roles.modalTitle)
            legend?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
            sections.forEach { sec ->
                ClText(sec.title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(top = 8.dp))
                sec.rows.forEach { r ->
                    Column(Modifier.fillMaxWidth().padding(vertical = 4.dp).semantics(mergeDescendants = true) {}) {
                        ClText(r.label, Cl.Roles.rowTitle)
                        if (r.description.isNotEmpty()) ClText(r.description, Cl.Roles.caption, ClTone.Secondary)
                    }
                }
            }
        }
    }
}
