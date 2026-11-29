package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import uniffi.cl_ffi.OverrideFfi

// ONE CHANNEL SETTINGS FORM (owner 2026-11-20: "Why when creating a channel do I not have all the same
// options as editing one"). Create and edit draw the SAME sections, in the same order, with the same
// titles and wording — create is this form on an unsaved channel (a draft + a Create button), edit is
// it on the live channel (each change applies on tap, with Undo). Only what cannot exist before the
// channel does differs: create has the Text | Calls switch on top (the type is fixed afterwards) and
// inline Name / Topic fields (the quick path); edit has the header card, Copy ID and Delete.
//
//   OVERVIEW            Name · Topic (text) · Icon
//   PLACEMENT           Category
//   WHO CAN SEE IT      Same as ‹category› · Everyone · Private · Read-only/Listen-only · Staff only (+ roles)
//                       Advanced permissions (every role / member rule)
//   CALLS (Calls)       People per call · Calls at once · End call when the starter leaves · Call names
//   YOUR NOTIFICATIONS  Notify me (text)

/** OVERVIEW. [fields] (create) = the inline Name / Topic fields; edit passes [onName] / [onTopic] rows instead. */
@Composable
internal fun ChannelOverviewSection(calls: Boolean, name: String, topic: String?, icon: String?, onName: (() -> Unit)?, onTopic: (() -> Unit)?, onIcon: () -> Unit, fields: (@Composable () -> Unit)? = null) {
    val iconRow: @Composable (Boolean) -> Unit = { first ->
        FlowItem("Icon", if (icon == null) "Default" else null, first = first, leading = { ClIcon(channelIconOf(icon) ?: if (calls) ClIcons.Volume else ClIcons.Hash, 20.dp, if (icon != null) Cl.Colors.lume else Cl.Colors.muted) }) { onIcon() }
    }
    if (fields != null) Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        FlowLabel("Overview")
        fields()
        FlowGroup { iconRow(true) }
    } else FlowGroup("Overview") {
        FlowItem("Name", name, icon = ClIcons.Edit, first = true) { onName?.invoke() }
        if (!calls) FlowItem("Topic", topic?.takeIf { it.isNotBlank() } ?: "None", icon = ClIcons.Info) { onTopic?.invoke() }
        iconRow(false)
    }
}

/** PLACEMENT: the category it sits in. */
@Composable
internal fun ChannelPlacementSection(label: String, onPick: () -> Unit) = FlowGroup("Placement") {
    FlowItem("Category", label, icon = ClIcons.Folder, first = true) { onPick() }
}

/** The "Advanced permissions" row under the access chips (rule count). */
@Composable
internal fun AdvancedPermissionsRow(rules: Int?, onOpen: () -> Unit) = FlowGroup {
    FlowItem("Advanced permissions", rules?.let { if (it == 0) "None" else "$it rule${if (it == 1) "" else "s"}" }, icon = ClIcons.Sliders, first = true) { onOpen() }
}

/** YOUR NOTIFICATIONS (text channels): this person's own level for the channel. */
@Composable
internal fun ChannelNotifySection(notif: String?, onPick: () -> Unit) = FlowGroup("Your notifications") {
    FlowItem("Notify me", notifLabel(notif), icon = ClIcons.Bell, first = true) { onPick() }
}

/** Rules in a draft, counted like the edit page counts the stored ones. */
internal fun ruleCount(d: List<OverrideFfi>, kind: String): Int = uniffi.cl_ffi.overrideCount(d, uniffi.cl_ffi.overrideMask(kind)).toInt()

/** Does a preset write only bits the creator may set here ([editable] from the core guard)? */
internal fun presetWritable(a: AccessChoice, kind: String, roles: List<uniffi.cl_ffi.AdminRoleFfi>, editable: ULong?): Boolean {
    if (editable == null || editable == ULong.MAX_VALUE) return true
    val d = draftFor(a, kind, roles) ?: return true
    val mask = uniffi.cl_ffi.overrideMask(kind)
    return d.all { ((it.allow or it.deny) and mask and editable.inv()) == 0uL }
}

/**
 * Roles a non-owner / non-admin cannot write a rule for: at or above their own highest role (server
 * OVERRIDE_HIERARCHY; desktop rolePickerModel `actorHighestPosition`). [privileged] = the core guard's verdict
 * (owner / admin); null (not known yet) locks nothing. Seen live: a Manage-Channels moderator offered their own
 * role for "Private" got the create rolled back by the server — now the chip is not tappable.
 */
internal fun rolesAboveMe(sid: String, roles: List<uniffi.cl_ffi.AdminRoleFfi>, privileged: Boolean?): Set<String> {
    if (privileged != false) return emptySet()
    val me = chat.cipherline.nativeapp.core.Core.engine.userId() ?: return emptySet()
    val mine = chat.cipherline.nativeapp.core.Core.engine.rosterMembers(sid).firstOrNull { it.userId == me }?.roleIds.orEmpty()
    val top = roles.filter { it.roleId in mine && !it.isEveryone }.maxOfOrNull { it.position } ?: Long.MIN_VALUE
    return roles.filter { !it.isEveryone && it.position >= top }.map { it.roleId }.toSet()
}
