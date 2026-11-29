package chat.cipherline.nativeapp.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.ChannelIcons
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClListRow
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import uniffi.cl_ffi.CallNamingFfi
import kotlinx.coroutines.launch
import uniffi.cl_ffi.CategoryFfi
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.ServerFfi

// Entry points + helpers of the channel flows. The pages themselves live in ChannelCreate.kt,
// ChannelSettings.kt, CategorySettings.kt, ChannelOrganise.kt, PermissionOverrides.kt
// (docs/design/channel-flows.md). The desktop-shaped ChannelEditorDialog / CategoryEditorDialog forms
// and the ▲▼ Channels admin page were REPLACED by them; the names below are kept as thin shims so
// other lanes' call sites (e.g. the empty channel list's "Create channel") keep compiling.

/** Server Settings → Channels: the Organise list in place (one place to arrange the list). */
@Composable
internal fun ChannelsAdminPage(server: ServerFfi) = OrganisePage(server, onDismiss = {}, embedded = true)

/** [channel] null = create (in [categoryId], of [kind]); else that channel's settings. */
internal data class ChannelEditTarget(val channel: ChannelFfi?, val categoryId: String?, val kind: String)
/** [parentId] = create a SUB-category of it; [permissions] = open on "Who can see it". */
internal data class CategoryEditTarget(val category: CategoryFfi?, val parentId: String? = null, val permissions: Boolean = false, val calls: Boolean = false)

/**
 * Shim (stable entry point): create → [ChannelCreatePage] (a text channel lands you in it via
 * [onOpenChannel]); edit → [ChannelSettingsPage].
 */
@Composable
internal fun ChannelEditorDialog(server: ServerFfi, target: ChannelEditTarget, onDismiss: () -> Unit, onDirty: (Boolean) -> Unit = {}, onOpenChannel: (ChannelFfi) -> Unit = {}, onCreateAnother: (ChannelEditTarget) -> Unit = {}, onFixAccess: ((ChannelFfi, String) -> Unit)? = null) {
    val ch = target.channel
    if (ch != null) ChannelSettingsPage(server, ch, onDismiss)
    else ChannelCreatePage(server, target.categoryId, target.kind, onDismiss, onDirty) { made -> afterChannelCreated(server, made, onDismiss, onOpenChannel, onCreateAnother, onFixAccess) }
}

/** What happens after a create: text → open it; Calls → back to the list; snackbar with "Create another". A failed override → its access page. */
internal fun afterChannelCreated(server: ServerFfi, made: ChannelCreated, onDismiss: () -> Unit, onOpenChannel: (ChannelFfi) -> Unit, onCreateAnother: (ChannelEditTarget) -> Unit, onFixAccess: ((ChannelFfi, String) -> Unit)? = null) {
    onDismiss()
    TreeWrites.launch {
        runCatching { chat.cipherline.nativeapp.core.Core.engine.refreshServerLayout(server.serverId) }
        val ch = chat.cipherline.nativeapp.core.Core.engine.serverLayout(server.serverId)?.channels?.firstOrNull { it.channelId == made.id }
        if (made.needsAccess != null && ch != null && onFixAccess != null) { onFixAccess(ch, made.needsAccess); return@launch }
        if (made.needsAccess != null) FlowSnack.show(made.needsAccess)
        else FlowSnack.show("Created ${if (made.kind == "text") "#" else ""}${made.name}", "Create another") { onCreateAnother(ChannelEditTarget(null, made.categoryId, made.kind)) }
        if (ch != null && made.kind == "text") onOpenChannel(ch)
    }
}

/** Shim: create → [CategoryCreatePage]; edit → [CategorySettingsPage] (on "Who can see it" for [CategoryEditTarget.permissions]). */
@Composable
internal fun CategoryEditorDialog(server: ServerFfi, target: CategoryEditTarget, onDismiss: () -> Unit, onDirty: (Boolean) -> Unit = {}, onOrganise: () -> Unit = {}) {
    val c = target.category
    if (c != null) CategorySettingsPage(server, c, onDismiss, onOrganise, startOn = if (target.permissions) "access" else null)
    else CategoryCreatePage(server, target.parentId, chat.cipherline.nativeapp.core.Core.engine.serverChannelTree(server.serverId)?.layoutSupported == true, onDismiss, onDirty, startCalls = target.calls)
}

/** Top-level categories in order (a sub-category's parent is always one of these). */
internal fun topLevelCategories(all: List<CategoryFfi>): List<CategoryFfi> =
    all.filter { c -> c.parentCategoryId == null || c.parentCategoryId == c.categoryId || all.none { it.categoryId == c.parentCategoryId } }

/** A top-level category's sub-categories, in order. */
internal fun subcategoriesOf(all: List<CategoryFfi>, parentId: String): List<CategoryFfi> =
    all.filter { it.parentCategoryId == parentId && it.categoryId != parentId }

/** Desktop picker label: "Parent › emoji Sub" for a sub-category. */
internal fun categoryPickLabel(all: List<CategoryFfi>, c: CategoryFfi): String {
    val own = (c.iconEmoji?.let { "$it " } ?: "") + c.name
    val parent = c.parentCategoryId?.takeIf { it != c.categoryId }?.let { p -> all.firstOrNull { it.categoryId == p } }
    return if (parent != null) "${parent.name} › $own" else own
}

/**
 * Unsaved-change guard (desktop editors confirm before closing a dirty form). Returns the "leave"
 * action to wire to the top bar's Back: it asks "Discard changes?" while [dirty]. System Back is
 * caught too; the caller turns the page's swipe-back off while dirty (see [onDirty]).
 */
@Composable
internal fun rememberDiscardGuard(dirty: Boolean, onDirty: (Boolean) -> Unit, onLeave: () -> Unit): () -> Unit {
    var ask by remember { mutableStateOf(false) }
    LaunchedEffect(dirty) { onDirty(dirty) }
    androidx.compose.runtime.DisposableEffect(Unit) { onDispose { onDirty(false) } }
    BackHandler(enabled = dirty) { ask = true }
    if (ask) FlowConfirmSheet("Discard changes?", "You have unsaved changes. They will be lost if you leave.", "Discard", onConfirm = { onDirty(false); onLeave() }) { ask = false }
    return { if (dirty) ask = true else onLeave() }
}

/** The icon shown for a channel `icon_name` (desktop lucide set); null when unknown. */
internal fun channelIconOf(name: String?) = name?.let { ChannelIcons.all[it] }

/** Desktop ChannelIconDropdown as a bottom sheet: search, grouped grid, "Default". One tap picks. */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun ChannelIconSheet(value: String?, onPick: (String?) -> Unit, onDismiss: () -> Unit) {
    var q by remember { mutableStateOf("") }
    val groups = remember(q) {
        val t = q.trim().lowercase()
        ChannelIcons.groups.map { (label, keys) -> label to keys.filter { t.isEmpty() || it.lowercase().contains(t) || label.lowercase().contains(t) } }.filter { it.second.isNotEmpty() }
    }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.weight(1f)) { chat.cipherline.nativeapp.design.ClSearchField(q, { q = it }, "Search icons…") }
                ClButton("Default", { onPick(null) }, size = ClButtonSize.Sm, variant = if (value == null) ClButtonVariant.Primary else ClButtonVariant.Ghost)
            }
            Column(Modifier.heightIn(max = 380.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                if (groups.isEmpty()) ClText("No icons match that search.", Cl.Roles.caption, ClTone.Tertiary)
                groups.forEach { (label, keys) ->
                    ClText(label, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(top = 6.dp))
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        keys.forEach { k ->
                            val on = value == k
                            Box(
                                Modifier.size(48.dp).background(if (on) Cl.Colors.lumeTint else androidx.compose.ui.graphics.Color.Transparent, RoundedCornerShape(12.dp))
                                    .border(if (on) 1.5.dp else 0.dp, if (on) Cl.Colors.lume else androidx.compose.ui.graphics.Color.Transparent, RoundedCornerShape(12.dp))
                                    .clickable { onPick(k) }
                                    .semantics { contentDescription = "$k icon" + if (on) ", selected" else "" },
                                contentAlignment = Alignment.Center,
                            ) { ChannelIcons.all[k]?.let { ClIcon(it, 22.dp, if (on) Cl.Colors.lume else Cl.Colors.muted) } }
                        }
                    }
                }
            }
        }
    }
}

/** Desktop CallNamingSection: "Call names" policy of a Calls channel (a page of its own in the flows). */
@Composable
internal fun CallNamingCard(value: CallNamingFfi, channelName: String, onChange: (CallNamingFfi) -> Unit) {
    val error = remember(value) { uniffi.cl_ffi.callNamingFormError(value) }
    val channel = channelName.trim().ifEmpty { "General" }
    val preview = remember(value, channel) { uniffi.cl_ffi.callNamingPreview(value, "Alex", channel, "Elden Ring") }
    FlowGroup(footer = if (error == null) "Example: ${preview.start}" + (preview.whilePlaying?.let { " → $it while playing Elden Ring" } ?: if (value.locked) " — never changes" else " — stays the same while playing") else null) {
        Box(Modifier.padding(horizontal = 14.dp, vertical = 8.dp)) { ClToggle(value.locked, { onChange(value.copy(locked = it)) }, label = "Never change call names", description = "Calls keep the name they start with: no game names, no renaming.") }
    }
    FlowGroup("Name new calls") {
        for ((i, t) in listOf(Triple("host", "Starter’s name", "“Alex’s Call”"), Triple("numbered", "Channel name + number", "“$channel 2”"), Triple("fixed", "Always the same name", null), Triple("template", "Custom pattern", null)).withIndex()) {
            val (id, label, sub) = t
            FlowChoice(label, sub, value.style == id, first = i == 0) { onChange(value.copy(style = id)) }
        }
    }
    if (value.style == "fixed") ClInput(value.fixedName, { onChange(value.copy(fixedName = it.take(60))) }, placeholder = "$channel (leave empty to use the channel name)")
    if (value.style == "template") {
        ClInput(value.template, { onChange(value.copy(template = it.take(60))) }, placeholder = "{channel} {n}", helper = "starter · channel · lowest free number")
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText("Insert", Cl.Roles.caption, ClTone.Tertiary)
            for (t in listOf("{host}", "{channel}", "{n}")) FlowChip(t, false) { onChange(value.copy(template = (value.template + t).take(60))) }
        }
    }
    FlowGroup("While people play") {
        Box(Modifier.padding(horizontal = 14.dp, vertical = 8.dp)) {
            ClToggle(value.gameReplace && !value.locked, { onChange(value.copy(gameReplace = it)) }, enabled = !value.locked, label = "Show the game being played",
                description = if (value.locked) "Off while “Never change call names” is on." else "The call is titled with the game while at least half of it plays the same one.")
        }
        Box(Modifier.padding(horizontal = 14.dp, vertical = 8.dp)) {
            ClToggle(value.starterCanRename && !value.locked, { onChange(value.copy(starterCanRename = it)) }, enabled = !value.locked, label = "Call starters can rename their call",
                description = if (value.locked) "Off while “Never change call names” is on." else "Off: only people who can manage this channel rename calls.")
        }
    }
    if (error != null) ClText(error, Cl.Roles.bodySm, ClTone.Careful)
}

