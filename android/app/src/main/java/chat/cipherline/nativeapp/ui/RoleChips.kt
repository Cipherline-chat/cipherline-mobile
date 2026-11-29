package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import uniffi.cl_ffi.SrvRoleFfi

/** A member's roles for a compact chip row: [shown] and the count of the rest ([more]). */
internal data class RoleChipSet(val shown: List<SrvRoleFfi>, val more: Int)

/**
 * Desktop `memberRoleChips`: the roles the member holds, highest position first (the sort is stable, so equal positions keep list
 * order), @everyone never listed (the phones' role list already leaves it out), at most [max] shown with the rest counted.
 */
internal fun memberRoleChips(roles: List<SrvRoleFfi>, roleIds: List<String>, max: Int): RoleChipSet {
    if (roleIds.isEmpty()) return RoleChipSet(emptyList(), 0)
    val ids = roleIds.toSet()
    val held = roles.filter { it.roleId in ids }.sortedByDescending { it.position }
    val n = max.coerceAtLeast(0)
    return RoleChipSet(held.take(n), (held.size - n).coerceAtLeast(0))
}

/**
 * Desktop `MemberRoleChipRow` (Server settings > Members): small chips, each the role's colour dot, its OWN icon (11 px, decorative:
 * the name is beside it) and its name; "+N" for the rest.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun MemberRoleChips(serverId: String, roles: List<SrvRoleFfi>, roleIds: List<String>, max: Int = 3, modifier: Modifier = Modifier) {
    val set = memberRoleChips(roles, roleIds, max)
    if (set.shown.isEmpty()) return
    FlowRow(modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        set.shown.forEach { r ->
            Row(Modifier.widthIn(max = 160.dp).background(Cl.Colors.raise, CircleShape).border(1.dp, Cl.Colors.border, CircleShape).padding(horizontal = 7.dp, vertical = 3.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                val sw = parseHex(r.color)
                Box(Modifier.size(8.dp).then(if (sw != null) Modifier.background(roleSwatchBrush(sw, r.secondaryColor?.let(::parseHex)), CircleShape) else Modifier.background(Cl.Colors.faint, CircleShape)))
                r.icon?.let { RoleIconBadge(serverId, it, 11.dp, decorative = true) }
                ClText(r.name, Cl.Roles.caption, ClTone.Secondary, maxLines = 1)
            }
        }
        if (set.more > 0) ClText("+${set.more}", Cl.Roles.caption, ClTone.Tertiary)
    }
}
