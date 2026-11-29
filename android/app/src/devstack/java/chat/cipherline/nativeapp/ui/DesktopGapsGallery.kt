package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClListRow
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.readableNameColor
import kotlinx.coroutines.delay
import uniffi.cl_ffi.AdminRoleFfi
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.ChannelModerationFfi
import uniffi.cl_ffi.SrvMemberFfi
import uniffi.cl_ffi.SrvMemberGroupFfi
import uniffi.cl_ffi.SrvRoleFfi

/**
 * DEV builds only (src/devstack): slowmode, age-restricted channels and gradient role colours from canned data, because the
 * shared dev API serves an old monorepo checkout without these fields (docs/handoff/desktop-gaps.md).
 * `adb shell am start -n chat.cipherline.app/chat.cipherline.nativeapp.MainActivity --es page desktopgaps --es screen thread
 * [--es theme light|dark|hc-light]`. screens: thread | rejected | gate | gate-error | list | settings | picker | members | profile | editor | roles
 * The thread/composer here is a MOCK-UP built from the real pieces (top bar + ModerationChips, RoleNameText, SlowmodeStrip,
 * SlowmodeSendChip, UndeliveredDisc); the real ThreadScreen needs a signed-in engine.
 */
private const val SID = "srv"
private val NameStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 14.sp, lineHeight = 17.5.sp)
private const val TEAL = "#25e0c8"; private const val PURPLE = "#a855f7"; private const val ORANGE = "#f5a623"; private const val PINK = "#ec4899"; private const val RED = "#ff6b5e"

private val MOD = ChannelModerationFfi(slowmodeSeconds = 30u, effectiveSeconds = 30u, exempt = false, chip = "30s", chipTitle = "Slowmode: 30 seconds between messages", ageRestricted = true, ageGated = false)

private fun chan(id: String, name: String, slow: UInt = 0u, age: Boolean = false, unread: UInt = 0u) =
    ChannelFfi(id, SID, "text", name, null, null, null, null, 1u, unread, 0u, unread, false, 0uL, slowmodeSeconds = slow, ageRestricted = age, ageGated = age)

private fun m(id: String, name: String, status: String, color: String?, sec: String?, owner: Boolean = false) = SrvMemberFfi(
    userId = id, username = name.lowercase(), discriminator = null, nickname = null, displayName = name, roleIds = emptyList(), color = color, status = status, onMobile = false,
    game = null, isOwner = owner, isMe = false, mutedUntil = null, isMuted = false, icon = null, secondaryColor = sec)

private fun srvRole(id: String, name: String, color: String?, sec: String?) = SrvRoleFfi(roleId = id, name = name, color = color, position = 1000, hoisted = false, icon = null, secondaryColor = sec)
private fun adminRole(id: String, name: String, color: String?, sec: String?) = AdminRoleFfi(roleId = id, name = name, colorHex = color, position = 1000, permissions = "0", mentionable = false, hoisted = false, isEveryone = false, icon = null, secondaryHex = sec)

@Composable
private fun MessageLine(name: String, primary: String?, secondary: String?, body: String, time: String = "Today at 9:41") {
    Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        ClAvatar(name, name, 36.dp)
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val p = primary?.let(::parseHexColor)
                RoleNameText(name, NameStyle, readableNameColor(p) ?: Cl.Colors.text, p, secondary?.let(::parseHexColor), modifier = Modifier.weight(1f, fill = false))
                ClText(time, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
            }
            ClText(body, Cl.Roles.body)
        }
    }
}

@Composable
private fun MockThread(left: Long, failed: Boolean = false) {
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("# after-dark", "Native Test Server", onBack = {}, titleTrailing = { ModerationChips(MOD) })
        Column(Modifier.weight(1f).fillMaxWidth().background(Cl.Colors.deep), verticalArrangement = Arrangement.Bottom) {
            MessageLine("Aria", TEAL, PURPLE, "Gradient role: teal fading into purple.")
            MessageLine("Bo", RED, null, "Solid role colour, exactly as before.")
            MessageLine("Cleo", ORANGE, PINK, "Another gradient role (orange → pink).")
            MessageLine("Dev", null, null, "No role colour.")
            Row(Modifier.fillMaxWidth().padding(end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) { MessageLine("You", null, null, "hey all") }
                if (failed) UndeliveredDisc({}, {}, reason = "Slowmode: wait 0:23", preview = "hey all", copyText = "hey all", initiallyOpen = true)
            }
            Spacer(Modifier.height(8.dp))
        }
        SlowmodeStrip(left)
        // Composer mock: the field keeps the draft ("Keep typing"); the countdown replaces Send.
        val shape = RoundedCornerShape(22.dp)
        Row(Modifier.fillMaxWidth().background(Cl.Colors.abyss).navigationBarsPadding().padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(Modifier.size(44.dp), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Plus, 20.dp, Cl.Colors.muted) }
            Box(Modifier.weight(1f).background(Cl.Colors.surface, shape).border(1.5.dp, Cl.Colors.border, shape).padding(horizontal = 16.dp, vertical = 12.dp)) {
                ClText("brb, one more thing", Cl.Roles.fieldInput, maxLines = 1)
            }
            Box(Modifier.size(44.dp), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Emoji, 20.dp, Cl.Colors.muted) }
            SlowmodeSendChip(left)
        }
    }
}

@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
fun DesktopGapsGallery(screen: String, theme: String? = null) {
    androidx.compose.runtime.SideEffect { if (theme != null) chat.cipherline.nativeapp.design.ClTheme.show(chat.cipherline.nativeapp.design.ClTheme.resolve(uniffi.cl_ffi.themeBuiltin(theme))) }
    when (screen) {
        "thread" -> MockThread(23_000)
        "rejected" -> MockThread(23_000, failed = true)
        "gate" -> AgeGateScreen("after-dark", onBack = {}, confirm = { delay(Long.MAX_VALUE) })
        "gate-error" -> AgeGateScreen("after-dark", onBack = {}, confirm = { delay(400); throw IllegalStateException("Couldn’t save that. Check your connection and try again.") })
        "list" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().padding(vertical = 12.dp)) {
            ClText("Text channels", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
            ChannelRow(chan("c1", "general", unread = 2u)) {}
            ChannelRow(chan("c2", "after-dark", age = true)) {}
            ChannelRow(chan("c3", "slow-lane", slow = 30u)) {}
            ChannelRow(chan("c4", "a-very-long-age-restricted-channel-name-that-truncates", age = true, unread = 5u)) {}
        }
        "settings", "picker" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            ClTopBar("#after-dark", "Channel settings", onBack = {})
            ChannelModerationGroup(30u, true, enabled = true, onSlowmode = {}) {}
            ChannelModerationGroup(0u, false, enabled = false, onSlowmode = {}) {}
            if (screen == "picker") SlowmodeSheet(30u, {}) {}
        }
        "members" -> {
            val groups = listOf(
                SrvMemberGroupFfi("role:mod", "Moderators — 2", listOf(m("1", "Aria Long Display Name For Truncation", "online", TEAL, PURPLE, owner = true), m("2", "Bo", "online", RED, null))),
                SrvMemberGroupFfi("online", "Online — 2", listOf(m("3", "Cleo", "away", ORANGE, PINK), m("4", "Dev", "online", null, null))),
                SrvMemberGroupFfi("offline", "Offline — 1", listOf(m("5", "Fay", "offline", TEAL, PURPLE))),
            )
            val r = remember { Roster(SID).also { it.publish(flattenRoster(groups), null, false, true, true) } }
            LazyColumn(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().padding(horizontal = 16.dp, vertical = 12.dp)) { rosterItems(r) { } }
        }
        "profile" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) {
                Column(Modifier.fillMaxWidth().background(chat.cipherline.nativeapp.design.ClDark.Colors.surface, RoundedCornerShape(14.dp)).padding(14.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    RoleLine(SID, listOf(srvRole("mod", "Moderator", TEAL, PURPLE), srvRole("art", "Artist", ORANGE, PINK), srvRole("plain", "Member", RED, null)))
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        ProfileRoleChip(SID, srvRole("mod", "Moderator", TEAL, PURPLE)); ProfileRoleChip(SID, srvRole("art", "Artist", ORANGE, PINK)); ProfileRoleChip(SID, srvRole("plain", "Member", RED, null))
                    }
                }
            }
            SrvCard { ClText("Aria", Cl.Roles.rowTitle); MemberRoleChips(SID, listOf(srvRole("mod", "Moderator", TEAL, PURPLE).copy(position = 3000), srvRole("art", "Artist", ORANGE, PINK).copy(position = 2000), srvRole("plain", "Member", RED, null)), listOf("mod", "art", "plain")) }
        }
        "roles" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf(adminRole("mod", "Moderator", TEAL, PURPLE), adminRole("art", "Artist", ORANGE, PINK), adminRole("plain", "Member", RED, null)).forEach { r ->
                ClListRow(r.name, subtitle = "Server role", leading = { RoleRowLeading(SID, r) }, chevron = true, onClick = {})
            }
        }
        "editor" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            RoleGradientGroup(SID, adminRole("mod", "Moderator", TEAL, PURPLE), enabled = true) {}
            RoleGradientGroup(SID, adminRole("plain", "Member", RED, null), enabled = true) {}
            RoleGradientGroup(SID, adminRole("none", "No colour", null, null), enabled = true) {}
        }
    }
}
