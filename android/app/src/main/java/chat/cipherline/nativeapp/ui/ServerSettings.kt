package chat.cipherline.nativeapp.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClListRow
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.ClIcon
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ServerFfi
import java.io.ByteArrayOutputStream

/**
 * Desktop ServerSettingsModal, as a full-screen page: a tab list (visibility =
 * `serverSettingsTabVisibility` — owner / Administrator see all; Overview = Manage Server; Roles =
 * Manage Roles; Members = Kick/Ban/Mute/Manage Nicknames/Manage Roles; Bans = Ban Members; Audit Log
 * = View Audit Log; Emojis = Manage Emojis; Invites = Manage Server), plus a "Channels" page (desktop
 * edits channels from the channel list's menus; on a phone there is no drag, so the page lists them
 * with move / edit / delete). Everything here is a UX mirror: the server enforces each action.
 *
 * Lane A owns this file. Members / Invites / Emojis / Bans / Audit Log are Lane B's `Server*Tab`
 * composables (`ServerSettingsLaneB.kt`).
 */
@Composable
fun ServerSettingsScreen(server: ServerFfi, onDismiss: () -> Unit, onDirty: (Boolean) -> Unit = {}) {
    var page by remember { mutableStateOf<String?>(null) }
    var accessOrNull by remember { mutableStateOf<uniffi.cl_ffi.SettingsAccessFfi?>(null) }
    LaunchedEffect(server.serverId) {
        accessOrNull = withContext(Dispatchers.IO) { Core.engine.serverSettingsAccess(server.serverId) }
        runCatching { withContext(Dispatchers.IO) { Core.engine.refreshServerPermissions(server.serverId) } }
        accessOrNull = withContext(Dispatchers.IO) { Core.engine.serverSettingsAccess(server.serverId) }
        Core.events.collect { if (it is EngineEventFfi.ServersChanged) accessOrNull = withContext(Dispatchers.IO) { Core.engine.serverSettingsAccess(server.serverId) } }
    }
    val access = accessOrNull ?: run { Box(Modifier.fillMaxSize().background(Cl.Colors.abyss)); return }
    // srv-settings #160: Overview is the landing screen itself (ServerSettingsHome); every other section is a tile in
    // its menu and opens as a pushed page, gated exactly as before. Losing the right to the open page (a role
    // changed live) returns to the landing screen.
    val violet = androidx.compose.ui.graphics.Color(0xFF9D8CFF)
    val tabs = listOf(
        SettingsTab("storage", "Storage", ClIcons.Storage, access.storage, Cl.Colors.lume),
        SettingsTab("roles", "Roles", ClIcons.Shield, access.roles, Cl.Colors.glow),
        SettingsTab("channels", "Channels", ClIcons.Hash, access.canManageChannels, Cl.Colors.lume),
        SettingsTab("members", "Members", ClIcons.Group, access.members, violet),
        SettingsTab("invites", "Invites", ClIcons.Link, access.invites, Cl.Colors.lume),
        SettingsTab("emojis", "Emojis", ClIcons.Emoji, access.emojis, Cl.Colors.glow),
        // Stickers: the same permission as emojis (desktop "Manage Emojis & Stickers").
        SettingsTab("stickers", "Stickers", StickerIcon, access.emojis, Cl.Colors.glow),
        SettingsTab("bans", "Bans", ClIcons.Ban, access.bans, Cl.Colors.flash),
        SettingsTab("audit", "Audit Log", ClIcons.Document, access.audit, violet),
    ).filter { it.visible }
    val current = tabs.firstOrNull { it.id == page }
    LaunchedEffect(current) { if (page != null && current == null) page = null }
    ServerSettingsHome(server, access, tabs, onOpen = { page = it }, onDismiss = onDismiss, onDirty = onDirty)
    chat.cipherline.nativeapp.design.PushPage(current, onBack = { page = null }) { t ->
        Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).imePadding()) {
            ClTopBar(t.title, server.name, onBack = { page = null })
            Box(Modifier.weight(1f).fillMaxWidth()) {
                when (t.id) {
                    "roles" -> RolesPage(server)
                    "channels" -> ChannelsAdminPage(server)
                    "members" -> ServerMembersTab(server.serverId)
                    "invites" -> ServerInvitesTab(server.serverId)
                    "storage" -> ServerStorageTab(server, onOpenEmojis = { page = "emojis" })
                    "emojis" -> ServerEmojisTab(server.serverId)
                    "stickers" -> ServerStickersTab(server.serverId)
                    "bans" -> ServerBansTab(server.serverId)
                    "audit" -> ServerAuditLogTab(server.serverId)
                }
            }
        }
    }
}


/** The API's message for a failed call (the transport suffix is already stripped by the core). */
internal fun Throwable.adminMessage(fallback: String): String = message?.takeIf { it.isNotBlank() } ?: fallback

/** A titled card, like the desktop settings cards. */
@Composable
internal fun AdminCard(title: String? = null, modifier: Modifier = Modifier, info: String? = null, content: @Composable () -> Unit) {
    Column(modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(14.dp)).padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        // settings-clean: an explanation sits behind an (i) beside the title, never as a paragraph.
        if (title != null) Row(verticalAlignment = Alignment.CenterVertically) {
            ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            if (info != null) chat.cipherline.nativeapp.design.SdInfoButton(title, info)
        }
        content()
    }
}

@Composable
internal fun AdminPage(content: @Composable () -> Unit) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 14.dp, vertical = 10.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp)) { content() }
}

@Composable
internal fun AdminConfirm(title: String, message: String, confirm: String, onConfirm: () -> Unit, onDismiss: () -> Unit) {
    Dialog(onDismissRequest = onDismiss) {
        Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(18.dp)).padding(18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(title, Cl.Roles.modalTitle)
            ClText(message, Cl.Roles.bodySm, ClTone.Secondary)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                ClButton(confirm, { onConfirm(); onDismiss() }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
            }
        }
    }
}

/** Centre-crop to the target aspect, scale down to the output size, JPEG q85 (desktop `imageCrop`). */
internal fun croppedJpeg(context: android.content.Context, uri: Uri, out: Pair<Int, Int>): ByteArray {
    val bmp = chat.cipherline.nativeapp.core.ImageGuard.decodeStream({ context.contentResolver.openInputStream(uri) }, 4096) ?: error("Couldn't read that image")
    val (w, h) = out
    val target = w.toFloat() / h
    val src = bmp.width.toFloat() / bmp.height
    val (cw, ch) = if (src > target) (bmp.height * target).toInt() to bmp.height else bmp.width to (bmp.width / target).toInt()
    val cropped = Bitmap.createBitmap(bmp, (bmp.width - cw) / 2, (bmp.height - ch) / 2, cw.coerceAtLeast(1), ch.coerceAtLeast(1))
    val scaled = Bitmap.createScaledBitmap(cropped, w, h, true)
    return ByteArrayOutputStream().also { scaled.compress(Bitmap.CompressFormat.JPEG, 85, it) }.toByteArray()
}
