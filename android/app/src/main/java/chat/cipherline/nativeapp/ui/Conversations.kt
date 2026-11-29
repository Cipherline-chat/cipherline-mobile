package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ConversationFfi

fun conversationTitle(c: ConversationFfi): String =
    c.title ?: c.displayName.takeIf { it.isNotBlank() } ?: c.otherUserId?.let { Core.engine.userName(it) } ?: if (c.kind == "group") "Group" else "Direct message"

/**
 * offline-banner: the line a header shows for the judged connection state; null = nothing to say. Only `Reconnecting` means "you cannot reach
 * Cipherline": `Paused` (the socket was closed on purpose, a backgrounded phone is woken by push) and `Stopped` (no socket task: launch,
 * sign-out, a gate screen owns the reason) used to read "Offline" over an app that was syncing fine over HTTP.
 */
fun connectionLabel(state: String): String? = when {
    state.startsWith("Reconnecting") -> "Reconnecting…"
    state == "Connecting" -> "Connecting…"
    else -> null
}

/** Settings > Diagnostics: the state in words (that screen may say "Paused" / "Not connected"). */
fun connectionRawLabel(state: String): String = when {
    state.startsWith("Reconnecting") -> "Reconnecting…"
    state == "Open" -> "Connected"
    state == "Connecting" -> "Connecting…"
    state == "Paused" -> "Paused (app in the background)"
    state == "Stopped" -> "Not connected"
    else -> state
}

/** Only a socket that waits to redial is an outage (the "Queued — waiting for connection" caption). */
fun connectionIsOutage(state: String): Boolean = state.startsWith("Reconnecting")

/**
 * Desktop AddToGroupModal as a bottom sheet: pick one of your group chats to add [userId] to
 * (`POST /conversations/:id/invite`; the server enforces mutual friendship and membership).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AddToGroupSheet(userId: String, name: String, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var groups by remember { mutableStateOf<List<ConversationFfi>?>(null) }
    var busy by remember { mutableStateOf<String?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    var added by remember { mutableStateOf(false) }
    androidx.compose.runtime.LaunchedEffect(Unit) { groups = withContext(Dispatchers.IO) { Core.engine.conversations().filter { it.kind == "group" } } }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
            ClText("Add $name to a group chat", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 8.dp, bottom = 6.dp))
            message?.let { ClText(it, Cl.Roles.bodySm, if (added) ClTone.Ok else ClTone.Careful, modifier = Modifier.padding(start = 8.dp, bottom = 6.dp)) }
            val g = groups
            when {
                g == null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(8.dp))
                g.isEmpty() -> ClEmptyState("No group chats", "Create a group from Messages, then add people to it.")
                else -> LazyColumn(Modifier.heightIn(max = 420.dp)) {
                    items(g, key = { it.id }) { c ->
                        Row(
                            Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(enabled = busy == null && !added) {
                                busy = c.id; message = null
                                scope.launch {
                                    runCatching { Core.engine.addGroupMember(c.id, userId) }
                                        .onSuccess { added = true; message = "$name was added to ${conversationTitle(c)}" }
                                        .onFailure { message = it.message?.removePrefix("Failed: ")?.ifBlank { null } ?: "Couldn’t add $name" }
                                    busy = null
                                    if (added) { kotlinx.coroutines.delay(1200); onDismiss() }
                                }
                            }.padding(horizontal = 8.dp),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(12.dp),
                        ) {
                            ClAvatar(c.id, conversationTitle(c), 36.dp)
                            ClText(conversationTitle(c), Cl.Roles.actionItem, maxLines = 1, modifier = Modifier.weight(1f))
                            if (busy == c.id) ClText("Adding…", Cl.Roles.caption, ClTone.Tertiary)
                        }
                    }
                }
            }
        }
    }
}
