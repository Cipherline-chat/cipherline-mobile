package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClListRow
import chat.cipherline.nativeapp.design.ClText
import uniffi.cl_ffi.AdminRoleFfi
import uniffi.cl_ffi.RoleIconFfi
import uniffi.cl_ffi.SrvMemberFfi
import uniffi.cl_ffi.SrvMemberGroupFfi
import uniffi.cl_ffi.SrvRoleFfi

/**
 * DEV builds only (src/devstack): role icons from canned data, because the shared dev API serves an old monorepo checkout without the
 * role-icon fields (docs/handoff/role-icons.md). `adb shell am start -n chat.cipherline.app/chat.cipherline.nativeapp.MainActivity
 * --es page roleicons --es screen members [--es theme light|dark|hc-light]`. screens: members | profile | roles | editor | editor-none
 */
private const val SID = "srv"

private fun png(argb: Int, shape: Int): ByteArray {
    val b = android.graphics.Bitmap.createBitmap(128, 128, android.graphics.Bitmap.Config.ARGB_8888)
    val c = android.graphics.Canvas(b); val p = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
    p.color = argb; c.drawRoundRect(8f, 8f, 120f, 120f, 28f, 28f, p)
    p.color = android.graphics.Color.WHITE
    if (shape == 0) c.drawCircle(64f, 64f, 30f, p) else { val path = android.graphics.Path(); path.moveTo(64f, 26f); path.lineTo(100f, 98f); path.lineTo(28f, 98f); path.close(); c.drawPath(path, p) }
    return java.io.ByteArrayOutputStream().also { b.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
}

private fun icon(role: String, name: String, emoji: String? = null, image: String? = null) = RoleIconFfi(roleId = role, roleName = name, emoji = emoji, imageId = image, label = "$name role icon")

private fun m(id: String, name: String, status: String, ic: RoleIconFfi?, game: String? = null, owner: Boolean = false) = SrvMemberFfi(
    userId = id, username = name.lowercase(), discriminator = null, nickname = null, displayName = name, roleIds = emptyList(), color = null, status = status, onMobile = false,
    game = game, isOwner = owner, isMe = false, mutedUntil = null, isMuted = false, icon = ic)

private fun srvRole(id: String, name: String, color: String?, ic: RoleIconFfi?) = SrvRoleFfi(roleId = id, name = name, color = color, position = 1000, hoisted = false, icon = ic)
private fun adminRole(id: String, name: String, color: String?, ic: RoleIconFfi?) = AdminRoleFfi(roleId = id, name = name, colorHex = color, position = 1000, permissions = "0", mentionable = false, hoisted = false, isEveryone = false, icon = ic)

@Composable
fun RoleIconsGallery(screen: String, theme: String? = null) {
    androidx.compose.runtime.SideEffect { if (theme != null) chat.cipherline.nativeapp.design.ClTheme.show(chat.cipherline.nativeapp.design.ClTheme.resolve(uniffi.cl_ffi.themeBuiltin(theme))) }
    remember { RoleIcons.seed(SID, "art", "img-art", png(0xFF7C3AED.toInt(), 0)); RoleIcons.seed(SID, "pro", "img-pro", png(0xFF0EA5A4.toInt(), 1)) }
    val mod = icon("mod", "Moderator", emoji = "🛡️"); val art = icon("art", "Artist", image = "img-art"); val pro = icon("pro", "Pro", image = "img-pro")
    val vip = icon("vip", "VIP", emoji = "💎")
    when (screen) {
        "members" -> {
            val groups = listOf(
                SrvMemberGroupFfi("role:mod", "Moderators — 2", listOf(m("1", "Aria Long Display Name For Truncation", "online", mod, owner = true), m("2", "Bo", "online", mod, game = "Hades"))),
                SrvMemberGroupFfi("role:art", "Artists — 1", listOf(m("3", "Cleo", "away", art))),
                SrvMemberGroupFfi("online", "Online — 2", listOf(m("4", "Dev", "online", null), m("5", "Eli", "dnd", vip))),
                SrvMemberGroupFfi("offline", "Offline — 2", listOf(m("6", "Fay", "offline", pro), m("7", "Gus", "offline", null))),
            )
            val r = remember { Roster(SID).also { it.publish(flattenRoster(groups), null, false, true, true) } }
            LazyColumn(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().padding(horizontal = 16.dp, vertical = 12.dp)) { rosterItems(r) { } }
        }
        "profile" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            // the member card's one-line chips and the profile's read-only pills: both live on a dark island in the app
            androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) {
                Column(Modifier.fillMaxWidth().background(chat.cipherline.nativeapp.design.ClDark.Colors.surface, androidx.compose.foundation.shape.RoundedCornerShape(14.dp)).padding(14.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    RoleLine(SID, listOf(srvRole("mod", "Moderator", "#25E0C8", mod), srvRole("art", "Artist", "#A855F7", art), srvRole("plain", "Member", null, null), srvRole("vip", "VIP", "#F5A623", vip)))
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        ProfileRoleChip(SID, srvRole("mod", "Moderator", "#25E0C8", mod)); ProfileRoleChip(SID, srvRole("art", "Artist", "#A855F7", art))
                        ProfileRoleChip(SID, srvRole("plain", "Member", null, null)); ProfileRoleChip(SID, srvRole("vip", "VIP", "#F5A623", vip)); ProfileRoleChip(SID, srvRole("pro", "Pro", "#0EA5A4", pro))
                    }
                }
            }
        }
        "chips" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            // Server settings > Members rows: up to 3 chips, highest role first, "+N" for the rest
            val all = listOf(srvRole("mod", "Moderator", "#25E0C8", mod).copy(position = 5000), srvRole("art", "Artist", "#A855F7", art).copy(position = 4000), srvRole("vip", "VIP", "#F5A623", vip).copy(position = 3000),
                srvRole("pro", "Pro", "#0EA5A4", pro).copy(position = 2000), srvRole("plain", "Member", null, null).copy(position = 1000))
            listOf("Aria" to listOf("mod", "art", "vip", "pro", "plain"), "Bo" to listOf("art", "plain"), "Cleo" to listOf("plain"), "Dev" to emptyList()).forEach { (n, ids) ->
                SrvCard { ClText(n, Cl.Roles.rowTitle); MemberRoleChips(SID, all, ids) }
            }
        }
        "roles" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf(adminRole("mod", "Moderator", "#25E0C8", mod), adminRole("art", "Artist", "#A855F7", art), adminRole("plain", "Member", null, null), adminRole("vip", "VIP", "#F5A623", vip)).forEach { r ->
                ClListRow(r.name, subtitle = "Server role", leading = { RoleRowLeading(SID, r, reserve = true) }, chevron = true, onClick = {})
            }
        }
        "editor", "editor-none", "editor-image" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            RoleIconGroup(SID, adminRole("mod", "Moderator", "#25E0C8", when (screen) { "editor" -> mod; "editor-image" -> art; else -> null }), enabled = true)
            RoleIconGroup(SID, adminRole("vip", "VIP", "#F5A623", vip), enabled = false)
        }
    }
}
