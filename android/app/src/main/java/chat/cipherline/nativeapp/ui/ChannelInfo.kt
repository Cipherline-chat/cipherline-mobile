package chat.cipherline.nativeapp.ui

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
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import kotlinx.coroutines.launch
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import uniffi.cl_ffi.ConversationFfi

/** `#rrggbb` to a Compose colour, or null. */
fun parseHexColor(hex: String?): Color? = hex?.let { runCatching { Color(android.graphics.Color.parseColor(it)) }.getOrNull() }

/**
 * Desktop's channel header topic: one truncated line under the channel name; tap opens the
 * full-text dialog (ChannelTopicDialog).
 */
@Composable
fun ChannelTopicDialog(channelName: String, topic: String, onClose: () -> Unit) {
    Dialog(onDismissRequest = onClose) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClIcon(ClIcons.Hash, 16.dp, Cl.Colors.lume)
                ClText(channelName, Cl.Roles.modalTitle, maxLines = 1)
            }
            androidx.compose.foundation.text.selection.SelectionContainer {
                androidx.compose.material3.Text(topic, color = Cl.Colors.text, style = Cl.Roles.body, modifier = Modifier.verticalScroll(rememberScrollState()))
            }
            ClButton("Close", onClose, variant = ClButtonVariant.Ghost)
        }
    }
}

/**
 * The channel's info page (desktop: ServerContextPanel + ChannelMessageSearch): topic, search in
 * channel (substring over the decrypted messages this device holds; tap a hit to jump), the
 * shared Pinned Messages list and the server's members (tap for a profile).
 */
@Composable
fun ChannelInfoScreen(conversation: ConversationFfi, serverId: String, serverName: String?, topic: String?, onBack: () -> Unit, onJump: (String) -> Unit, version: Int) {
    chat.cipherline.nativeapp.core.RecompProbe("ChannelInfoScreen")
    BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onBack)
    var search by remember { mutableStateOf("") }
    var topicOpen by remember { mutableStateOf(false) }
    // Desktop: search runs over what is loaded on this device; "Search older messages" pulls in the next older page.
    var olderBump by remember { mutableStateOf(0) }
    var loadingOlder by remember { mutableStateOf(false) }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    // Both off the main thread (search scans the channel's rows; reaches-start / gaps are two more queries): they ran on the main thread on every
    // keystroke, version bump and while this page was warm-composed.
    val found = rememberIo(conversation.id, search, version, olderBump) { if (search.isBlank()) emptyList() else Core.engine.searchMessages(conversation.id, search).take(8) }
    val hits = if (search.isBlank()) emptyList() else found.orEmpty()
    val coverage = rememberIo(conversation.id, version, olderBump) { Core.engine.channelReachesStart(conversation.id) to Core.engine.channelGaps(conversation.id).isEmpty() }
    val reachesStart = coverage?.first ?: true   // unknown yet: no "Search older messages" button flash
    val wholeChannel = coverage?.let { it.first && it.second } ?: false
    val title = conversationTitle(conversation)
    // ui-4: the members are a WINDOWED roster in a lazy list (MemberList.kt `rememberRoster`): fetched, grouped and
    // flattened off the main thread, the first screenful at once, more as you scroll. This page is pre-composed
    // (PageStack warm layer) before the swipe, and with a lazy list that is only the rows on screen.
    val roster = rememberRoster(serverId, conversation.id, "")
    var sheetFor by remember { mutableStateOf<String?>(null) }
    val listState = androidx.compose.foundation.lazy.rememberLazyListState()
    RosterPager(listState, roster)
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("# $title", serverName, onBack = onBack)
        androidx.compose.foundation.lazy.LazyColumn(Modifier.weight(1f).navigationBarsPadding(), state = listState,
            contentPadding = androidx.compose.foundation.layout.PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp)) {
            item(key = "search", contentType = "search") {
            val shape = RoundedCornerShape(11.dp)
            Row(Modifier.fillMaxWidth().padding(bottom = 20.dp).background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(horizontal = 12.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClIcon(ClIcons.Search, 15.dp, Cl.Colors.muted)
                Box(Modifier.weight(1f)) {
                    if (search.isEmpty()) ClText("Search in channel", Cl.Roles.body, ClTone.Tertiary)
                    BasicTextField(search, { search = it }, singleLine = true, textStyle = Cl.Roles.body.copy(color = Cl.Colors.text),
                        cursorBrush = SolidColor(Cl.Colors.lume), modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Search in channel" })
                }
                if (search.isNotEmpty()) ClIcon(ClIcons.Close, 14.dp, Cl.Colors.muted, modifier = Modifier.clickable { search = "" })
            }
            }
            if (search.isNotBlank()) {
                item(key = "hits", contentType = "hits") {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Row(Modifier.fillMaxWidth().padding(bottom = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClText(if (wholeChannel) "Searched the whole channel." else "Searching loaded messages only.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.weight(1f))
                        if (!reachesStart) {
                            ClButton(if (loadingOlder) "Loading\u2026" else "Search older messages", {
                                if (!loadingOlder) { loadingOlder = true; scope.launch { runCatching { Core.engine.syncChannelOlder(serverId, conversation.id) }; olderBump++; loadingOlder = false } }
                            }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !loadingOlder)
                        }
                    }
                    ClText(if (hits.isEmpty()) "No messages match" else "${hits.size} result${if (hits.size == 1) "" else "s"}", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
                    hits.forEach { h ->
                        Column(Modifier.fillMaxWidth().clickable { onJump(h.messageId) }.padding(vertical = 8.dp)) {
                            ClText(h.authorName ?: "", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                            ClText(h.snippet, Cl.Roles.body, maxLines = 2)
                        }
                    }
                }
                }
            } else {
            item(key = "topic", contentType = "topic") {
            Column(Modifier.padding(bottom = 20.dp).fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(12.dp))
                .then(if (!topic.isNullOrBlank()) Modifier.clickable { topicOpen = true } else Modifier).padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                ClText("Topic", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
                ClText(if (topic.isNullOrBlank()) "No topic set" else topic, Cl.Roles.body, if (topic.isNullOrBlank()) ClTone.Tertiary else ClTone.Body, maxLines = 4)
            }
            }
            // Desktop "rules in this channel": members are told when the server asks their app to blur / block explicit images here.
            Explicit.ruleLine(serverId, conversation.id)?.let { line ->
                item(key = "explicit-rule", contentType = "rule") {
                    Column(Modifier.padding(bottom = 20.dp).fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(12.dp)).padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        ClText("Rules in this channel", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
                        ClText(line, Cl.Roles.body, ClTone.Body)
                    }
                }
            }
            item(key = "pinned", contentType = "pinned") {
            Box(Modifier.padding(bottom = 20.dp)) {
                PinnedSection(conversation.id, version, onJump, serverId = serverId, canUnpin = remember(serverId, conversation.id) { (Core.engine.channelPermissions(serverId, conversation.id) and 262144uL) != 0uL })
            }
            }
            // The real member list (MemberList.kt): online by hoisted role, Online, Offline; a private channel lists only its viewers.
            rosterItems(roster) { sheetFor = it }
            }
        }
    }
    RosterMemberSheet(serverId, serverName ?: "this server", roster, sheetFor) { sheetFor = null }
    if (topicOpen && !topic.isNullOrBlank()) ChannelTopicDialog(title, topic) { topicOpen = false }
}
