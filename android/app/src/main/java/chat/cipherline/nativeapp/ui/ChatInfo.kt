package chat.cipherline.nativeapp.ui

import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSelect
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.SdOption
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.MemberFfi
import uniffi.cl_ffi.SharedItemFfi

/**
 * The chat info page — desktop's right panel for a DM or group (Dashboard.tsx), as a full
 * screen: the profile / group card, Shared (Media · Files · Links), Members (groups), Local
 * storage with this chat's own "Keep for", and Options.
 */
@Composable
fun ChatInfoScreen(
    conversation: ConversationFfi,
    onBack: () -> Unit,
    onJump: (String) -> Unit,
    onGroupSettings: () -> Unit,
    onCloseOrLeave: () -> Unit,
    version: Int,
) {
    chat.cipherline.nativeapp.core.RecompProbe("ChatInfoScreen")
    BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onBack)
    val group = conversation.kind == "group"
    val title = conversationTitle(conversation)
    var shared by remember { mutableStateOf<uniffi.cl_ffi.SharedFfi?>(null) }
    var members by remember { mutableStateOf<List<MemberFfi>?>(null) }
    var browse by remember { mutableStateOf<String?>(null) }
    var confirmBlock by remember { mutableStateOf(false) }
    var search by remember { mutableStateOf("") }
    // Off the main thread: the core scans the chat's rows for this (hundreds of ms in a long chat), and it ran on every keystroke and version bump.
    val found = rememberIo(conversation.id, search, version) { if (search.isBlank()) emptyList() else Core.engine.searchMessages(conversation.id, search) }
    val hits = if (search.isBlank()) emptyList() else found.orEmpty()
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    LaunchedEffect(conversation.id, version) { shared = withContext(Dispatchers.IO) { Core.engine.shared(conversation.id) } }
    LaunchedEffect(conversation.id, version) { if (group) members = runCatching { Core.engine.groupMembers(conversation.id) }.getOrNull() }

    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar(if (group) "Group info" else "Chat info", onBack = onBack)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(20.dp)) {
            // Desktop: the panel starts with "Search in chat".
            run {
                val shape = RoundedCornerShape(11.dp)
                Row(Modifier.fillMaxWidth().padding(top = 8.dp).background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.Search, 15.dp, Cl.Colors.muted)
                    Box(Modifier.weight(1f)) {
                        if (search.isEmpty()) ClText("Search in chat", Cl.Roles.body, ClTone.Tertiary)
                        androidx.compose.foundation.text.BasicTextField(search, { search = it }, singleLine = true, textStyle = Cl.Roles.body.copy(color = Cl.Colors.text),
                            cursorBrush = androidx.compose.ui.graphics.SolidColor(Cl.Colors.lume), modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Search in chat" })
                    }
                    if (search.isNotEmpty()) ClIcon(ClIcons.Close, 14.dp, Cl.Colors.muted, modifier = Modifier.clickable { search = "" })
                }
            }
            if (search.isNotBlank()) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    SectionLabel(if (hits.isEmpty()) "No messages match" else "${hits.size} result${if (hits.size == 1) "" else "s"}")
                    hits.forEach { h ->
                        Column(Modifier.fillMaxWidth().clickable { onJump(h.messageId) }.padding(vertical = 8.dp)) {
                            ClText(listOfNotNull(h.authorName, shortDate(h.orderAt)).joinToString(" · "), Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                            ClText(h.snippet, Cl.Roles.body, maxLines = 2)
                        }
                    }
                }
                return@Column
            }
            // Profile card (DM: desktop's DmProfileCard — banner, decoration, effect, badges, presence, status, activity, bio, local time) / group card.
            val dmUser = conversation.otherUserId?.takeIf { !group && !conversation.isSelf }
            if (dmUser != null) androidx.compose.runtime.key(dmUser) { DmProfileCard(dmUser, title, Modifier.padding(top = 8.dp)) } else
            Column(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                ClAvatar(conversation.otherUserId ?: conversation.id, title, 72.dp, modifier = Modifier.clip(androidx.compose.foundation.shape.CircleShape)
                    .clickable(enabled = conversation.otherUserId != null) { ProfileNav.open(conversation.otherUserId) })
                ClText(title, Cl.Roles.title, maxLines = 2)
                ClText(
                    if (group) members?.let { ms -> val n = ms.size + (if (ms.none { it.userId == Core.me }) 1 else 0); "$n member${if (n == 1) "" else "s"}" } ?: "Group" else "Direct message",
                    Cl.Roles.caption, ClTone.Tertiary,
                )
            }

            // Shared · Media / Files / Links (desktop counts attachments by mime, links by URL).
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                SectionLabel("Shared")
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    val s = shared
                    SharedTile(ClIcons.Image, s?.media?.size, "Media", Modifier.weight(1f)) { browse = "media" }
                    SharedTile(ClIcons.Folder, s?.files?.size, "Files", Modifier.weight(1f)) { browse = "files" }
                    SharedTile(ClIcons.Link, s?.links?.size, "Links", Modifier.weight(1f)) { browse = "links" }
                }
            }

            PinnedSection(conversation.id, version, onJump)

            // UT-N: "I wanted to mute Mia from her chat info and there was no mute anywhere" - the
            // level lived only in the Messages-list long-press menu. Same three levels as that menu.
            if (!conversation.isSelf) Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                SectionLabel("Notifications")
                val loadedMode = rememberIo(conversation.id) { Core.engine.chatNotifMode(conversation.id) }
                var mode by remember(conversation.id, loadedMode) { mutableStateOf(loadedMode ?: "all") }
                // A live mute reads as "Muted" (the saved All / @Mentions level stays underneath it); the mute itself,
                // with the same durations as channels, is the rows below and follows the account to its other devices.
                var muteTick by remember(conversation.id) { mutableStateOf(0) }
                ClSelect(mode, { v -> runCatching { Core.engine.setChatNotifMode(conversation.id, v) }.onSuccess { mode = v; muteTick++ } },
                    buildList { add(SdOption("all", "All Messages")); add(SdOption("mentions", "@Mentions Only")); if (mode == "none") add(SdOption("none", "Muted")) },
                    "Notifications for this chat", Modifier.fillMaxWidth())
                FlowGroup {
                    MuteRows(conversation.id, if (group) "Group" else "Conversation", first = true, onChanged = { muteTick++; mode = runCatching { Core.engine.chatNotifMode(conversation.id) }.getOrDefault(mode) })
                }
            }

            if (group) Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                // UT-N: "Lake Crew · 2 members" when there are three of us — the roster leaves you out.
                val me = remember { Core.me }
                val withMe = members?.let { ms -> if (me != null && ms.none { it.userId == me }) ms.size + 1 else ms.size }
                SectionLabel("Members${withMe?.let { " · $it" } ?: ""}")
                when (val ms = members) {
                    null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary)
                    else -> {
                    if (me != null && ms.none { it.userId == me }) Row(Modifier.fillMaxWidth().clickable { ProfileNav.open(me) }.padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        ClAvatar(me, Core.engine.myTag()?.substringBefore('#') ?: "You", 32.dp)
                        ClText("${Core.engine.myTag()?.substringBefore('#') ?: "You"} (you)", Cl.Roles.rowTitle, maxLines = 1)
                    }
                    ms.forEach { m ->
                        Row(Modifier.fillMaxWidth().clickable { ProfileNav.open(m.userId) }.padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            ClAvatar(m.userId, m.username, 32.dp)
                            ClText(m.username, Cl.Roles.rowTitle, maxLines = 1)
                        }
                    }
                    }
                }
            }

            LocalStorageCard(conversation.id, version)

            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                SectionLabel("Options")
                if (group) OptionRow(ClIcons.Settings, "Group Settings", onClick = onGroupSettings)
                if (group) OptionRow(ClIcons.SignOut, "Leave group", danger = true, onClick = onCloseOrLeave)
                if (!group && conversation.otherUserId != null) OptionRow(ClIcons.Verified, "Verify safety number") { SafetyNav.open(conversation.otherUserId, title) }
                // Desktop's safety-code share: your own code into this DM, for them to compare.
                if (!group) OptionRow(ClIcons.Shield, "Share my safety code") {
                    scope.launch { runCatching { Core.engine.shareSafetyCode(conversation.id) }.onSuccess { onBack() } }
                }
                else OptionRow(ClIcons.Close, "Close conversation", onClick = onCloseOrLeave)
                if (!group && conversation.otherUserId != null) OptionRow(ClIcons.Block, "Block contact", danger = true) { confirmBlock = true }
            }
            Spacer(Modifier.height(24.dp))
        }
    }
    if (confirmBlock) androidx.compose.ui.window.Dialog(onDismissRequest = { confirmBlock = false }) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Block $title?", Cl.Roles.modalTitle)
            ClText("They won't be able to message you or send you friend requests, and they're removed from your friends.", Cl.Roles.body, ClTone.Secondary)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", { confirmBlock = false }, variant = ClButtonVariant.Ghost)
                ClButton("Block", {
                    confirmBlock = false
                    scope.launch { runCatching { Core.engine.setBlocked(conversation.otherUserId!!, true) } }
                }, variant = ClButtonVariant.Danger)
            }
        }
    }
    // CHAT-131: the Shared browser is a pushed page (thumbnail grid, file details, links), not a sheet.
    chat.cipherline.nativeapp.design.PushPage(browse, onBack = { browse = null }, placeholder = "media") { tab ->
        SharedBrowserPage(title, tab, shared, onBack = { browse = null }, onJump = { browse = null; onJump(it) })
    }
}

/**
 * Desktop's collapsible "Pinned Messages" section (PinnedMessagesPanel.tsx): count, newest pin first, tap to jump,
 * a filter over the pins' text / file names ("No results"), and Unpin on every row. [canUnpin]: a DM / group pin is a
 * personal bookmark (always); a channel pin is shared server state gated on Manage Messages (the caller says).
 */
@Composable
internal fun PinnedSection(conversationId: String, version: Int, onJump: (String) -> Unit, serverId: String? = null, canUnpin: Boolean = true) {
    var local by remember(conversationId) { mutableStateOf(0) }
    val pins = rememberIo(conversationId, version, local) { Core.engine.pinnedMessages(conversationId) } ?: emptyList()
    var open by remember { mutableStateOf(false) }   // owner 2026-11-24: collapsed until tapped (desktop pinnedSidebarExpanded starts false)
    var filter by remember { mutableStateOf("") }
    var notice by remember { mutableStateOf<String?>(null) }
    // Desktop `if (pinnedSidebarExpanded) savesSync.syncSoon()`: the panel being open pulls the saves/pins slot (core keeps the 30 s gap).
    androidx.compose.runtime.LaunchedEffect(open) { if (open) ownSyncSurface("saves") }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val shown = remember(pins, filter) { if (filter.isBlank()) pins else pins.filter { it.snippet.contains(filter.trim(), ignoreCase = true) } }
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape)) {
        Row(
            Modifier.fillMaxWidth().clickable { open = !open }.padding(horizontal = 14.dp, vertical = 12.dp)
                .semantics { contentDescription = "Pinned Messages, ${pins.size}, ${if (open) "expanded" else "collapsed"}" },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ClIcon(ClIcons.Pin, 16.dp, Cl.Colors.lume)
            ClText("Pinned Messages", Cl.Roles.rowTitle, modifier = Modifier.weight(1f))
            ClText("${pins.size}", Cl.Roles.monoSm, ClTone.Tertiary)
            ClIcon(if (open) ClIcons.ChevronUp else ClIcons.ChevronDown, 16.dp, Cl.Colors.muted)
        }
        if (open) {
            if (pins.size > 1 || filter.isNotEmpty()) {
                val fieldShape = RoundedCornerShape(10.dp)
                Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 6.dp).background(Cl.Colors.abyss, fieldShape).border(1.dp, Cl.Colors.border, fieldShape).padding(horizontal = 10.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.Search, 14.dp, Cl.Colors.muted)
                    Box(Modifier.weight(1f)) {
                        if (filter.isEmpty()) ClText("Search pinned messages", Cl.Roles.body, ClTone.Tertiary)
                        androidx.compose.foundation.text.BasicTextField(filter, { filter = it }, singleLine = true, textStyle = Cl.Roles.body.copy(color = Cl.Colors.text),
                            cursorBrush = androidx.compose.ui.graphics.SolidColor(Cl.Colors.lume), modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Search pinned messages" })
                    }
                    if (filter.isNotEmpty()) ClIcon(ClIcons.Close, 14.dp, Cl.Colors.muted, modifier = Modifier.clickable { filter = "" }.semantics { contentDescription = "Clear search" })
                }
            }
            if (shown.isEmpty()) {
                Column(Modifier.fillMaxWidth().padding(bottom = 16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    ClText(if (filter.isNotBlank()) "No results" else "No pinned messages", Cl.Roles.bodyStrong, ClTone.Secondary)
                }
            }
            for (p in shown) {
                Row(Modifier.fillMaxWidth().clickable { onJump(p.messageId) }.padding(start = 14.dp, top = 4.dp, bottom = 4.dp, end = if (canUnpin) 2.dp else 14.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f).padding(vertical = 4.dp)) {
                        ClText(listOfNotNull(p.authorName, shortDate(p.orderAt)).joinToString(" · "), Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                        PinPreview(p)
                    }
                    if (canUnpin) Box(Modifier.size(48.dp).clickable {
                        scope.launch {
                            runCatching {
                                if (serverId != null) Core.engine.pinChannelMessage(conversationId, p.messageId, false)
                                else withContext(Dispatchers.IO) { Core.engine.setPinned(p.messageId, false) }
                            }.onSuccess { local++; notice = null }.onFailure { notice = it.message?.removePrefix("Failed: ") ?: "Couldn’t unpin that message." }
                        }
                    }.semantics { contentDescription = "Unpin message" }, contentAlignment = Alignment.Center) { ClIcon(ClIcons.Close, 16.dp, Cl.Colors.muted) }
                }
            }
            notice?.let { ClText(it, Cl.Roles.caption, ClTone.Warm, modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp)) }
        }
    }
}

@Composable
private fun SectionLabel(text: String) = ClText(text, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 2.dp))

@Composable
private fun SharedTile(icon: ClIconData, n: Int?, label: String, modifier: Modifier, onClick: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(
        modifier.background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape)
            .semantics { contentDescription = "Browse shared ${label.lowercase()}, ${n ?: 0}" }
            .clickable(onClick = onClick).padding(vertical = 12.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        ClIcon(icon, 17.dp, Cl.Colors.lume)
        ClText(n?.toString() ?: "…", Cl.Roles.monoStrong)
        ClText(label, Cl.Roles.caption, ClTone.Secondary)
    }
}

@Composable
private fun OptionRow(icon: ClIconData, label: String, danger: Boolean = false, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(onClick = onClick).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ClIcon(icon, 16.dp, if (danger) Cl.Colors.flash else Cl.Colors.muted)
        ClText(label, Cl.Roles.bodyStrong, if (danger) ClTone.Careful else ClTone.Body)
    }
}

/**
 * Desktop ConvRetentionSection: "Local storage", space used, Messages and Attachments each with
 * "Keep for", Reset when the chat has its own windows, and the shorten confirm
 * ("Going Forward" / "Purge Now").
 */
@Composable
private fun LocalStorageCard(conversationId: String, outerVersion: Int) {
    var version by remember { mutableStateOf(0) }
    val ret = rememberIo(conversationId, version, outerVersion) { Core.engine.chatRetention(conversationId) }
    val stats = rememberIo(conversationId, version, outerVersion) { Core.engine.chatStorage(conversationId) }
    if (ret == null || stats == null) { Box(Modifier.fillMaxWidth().height(96.dp)); return }
    var confirm by remember { mutableStateOf<Pair<Pair<String, String>, String>?>(null) }
    val msgOpts = uniffi.cl_ffi.retentionChoices(false).map { SdOption(it, uniffi.cl_ffi.retentionLabel(it)) }
    val attOpts = uniffi.cl_ffi.retentionChoices(true).map { SdOption(it, uniffi.cl_ffi.retentionLabel(it)) }
    fun propose(message: String, attachment: String, changedLabel: String, shorter: Boolean) {
        if (shorter) confirm = (message to attachment) to changedLabel
        else { runCatching { Core.engine.setChatRetention(conversationId, message, attachment) }; version++ }
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            SectionLabel("Local storage")
            Box(Modifier.weight(1f))
            if (ret.isOverride) ClButton("Reset", { confirm = null; runCatching { Core.engine.setChatRetention(conversationId, null, null) }; version++ }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Refresh)
            ClText("${formatBytes((stats.messageBytes + stats.attachmentBytes).toLong())} used", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.padding(start = 8.dp))
        }
        val shape = RoundedCornerShape(14.dp)
        Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            StorageEntry(ClIcons.Chat, "Messages", "%,d · %s".format(stats.messageCount.toLong(), formatBytes(stats.messageBytes.toLong()))) {
                ClSelect(ret.message, { v ->
                    val order = uniffi.cl_ffi.retentionChoices(false)
                    propose(v, ret.attachment, uniffi.cl_ffi.retentionLabel(v), order.indexOf(v) > order.indexOf(ret.message))
                }, msgOpts, "Keep messages for", Modifier.weight(1f))
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
            StorageEntry(ClIcons.Folder, "Attachments", "%,d · %s".format(stats.attachmentCount.toLong(), formatBytes(stats.attachmentBytes.toLong()))) {
                ClSelect(ret.attachment, { v ->
                    val order = uniffi.cl_ffi.retentionChoices(true)
                    propose(ret.message, v, uniffi.cl_ffi.retentionLabel(v), order.indexOf(v) > order.indexOf(ret.attachment))
                }, attOpts, "Keep attachments for", Modifier.weight(1f))
            }
        }
        confirm?.let { (windows, label) ->
            val shape2 = RoundedCornerShape(12.dp)
            Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, shape2).border(1.dp, Cl.Colors.border, shape2).padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.Clock, 14.dp, Cl.Colors.lume)
                    ClText("Shortening to $label", Cl.Roles.bodyStrong)
                }
                ClText("Existing messages outside this window will be removed on the next sweep, or now.", Cl.Roles.caption, ClTone.Secondary)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Going Forward", {
                        runCatching { Core.engine.setChatRetention(conversationId, windows.first, windows.second) }; confirm = null; version++
                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    ClButton("Purge Now", {
                        runCatching { Core.engine.setChatRetention(conversationId, windows.first, windows.second); Core.engine.sweepRetention(conversationId) }; confirm = null; version++
                    }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
                }
                ClButton("Cancel", { confirm = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
        }
    }
}

@Composable
private fun StorageEntry(icon: ClIconData, title: String, sub: String, select: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(11.dp)) {
            Box(Modifier.size(30.dp).background(Cl.Colors.lume.copy(alpha = 0.12f), RoundedCornerShape(9.dp)), contentAlignment = Alignment.Center) { ClIcon(icon, 15.dp, Cl.Colors.lume) }
            Column {
                ClText(title, Cl.Roles.rowTitle)
                ClText(sub, Cl.Roles.monoSm, ClTone.Tertiary)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("Keep for", Cl.Roles.caption, ClTone.Tertiary)
            select()
        }
    }
}

private fun shortDate(iso: String): String? = runCatching {
    java.time.format.DateTimeFormatter.ofPattern("MMM d, yyyy").format(java.time.Instant.parse(iso).atZone(java.time.ZoneId.systemDefault()))
}.getOrNull()

/**
 * Desktop openExternalLink (external-link-warning): the single validated way out of the app. A CONTENT link (message text,
 * a masked link's `label`, embeds, the shared-links list, profiles, presence: all peer-controlled) is https / mailto only and goes
 * through the core's leaving-Cipherline check: trusted (cipherline.chat + the account's Trusted websites) opens now; anything else
 * raises "You're leaving Cipherline" ([LeavingCipherlineHost]) unless Settings → Privacy turned the warning down. `app = true` is
 * ONLY for destinations Cipherline's own code wrote (an OAuth sign-in the user just started, a checkout our server returned):
 * scheme-checked, no dialog — never pass it anything from a message, embed, profile or presence.
 */
fun openExternalLink(context: android.content.Context, url: String, app: Boolean = false, label: String? = null) {
    val u = runCatching { Uri.parse(url) }.getOrNull() ?: return
    if (app) {
        if (u.scheme?.lowercase() !in setOf("http", "https") || u.host.isNullOrEmpty()) return
        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, u).addCategory(Intent.CATEGORY_BROWSABLE)) }
        return
    }
    val m = runCatching { chat.cipherline.nativeapp.core.Core.engine.leaveLinkCheck(LinkGuard.stripHidden(url), label?.takeIf { it.isNotBlank() && it != url }) }.getOrNull()
    if (m == null) {
        // Desktop: only https / mailto leave the app (plain http was removed: a downgrade anyone on the network can rewrite).
        if (u.scheme?.lowercase() == "http") android.widget.Toast.makeText(context, "Only secure (https) links open from Cipherline.", android.widget.Toast.LENGTH_SHORT).show()
        return
    }
    if (m.ask) LeavingCipherline.pending.value = m else sendToShell(context, m.href)
}
