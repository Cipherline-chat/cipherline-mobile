package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ServerFfi

/**
 * Desktop "Invite to Server" submenu (`Dashboard.tsx buildInviteToServerItems`) as a bottom sheet: pick one of your servers
 * and the friend is DMed an invite to it (end-to-end encrypted, the same `server_invite` message the member list sends).
 * Only offered for an accepted friend; only servers you may invite people to are listed (the server enforces it too).
 */
@Composable
fun InviteToServerSheet(userId: String, name: String, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var servers by remember { mutableStateOf<List<ServerFfi>?>(null) }
    var busy by remember { mutableStateOf<String?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    var sent by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        servers = withContext(Dispatchers.IO) { (Core.engine.servers() ?: emptyList()).filter { runCatching { Core.engine.srvAccess(it.serverId).canCreateInvite }.getOrDefault(false) } }
    }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
            ClText("Invite $name to a server", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 8.dp, bottom = 6.dp))
            message?.let { ClText(it, Cl.Roles.bodySm, if (sent) ClTone.Ok else ClTone.Careful, modifier = Modifier.padding(start = 8.dp, bottom = 6.dp)) }
            val list = servers
            when {
                list == null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(8.dp))
                list.isEmpty() -> ClEmptyState("No servers to invite to", "You can’t invite people to any of your servers.")
                else -> LazyColumn(Modifier.heightIn(max = 420.dp)) {
                    items(list, key = { it.serverId }) { sv ->
                        Row(
                            Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(enabled = busy == null && !sent) {
                                busy = sv.serverId; message = null
                                scope.launch {
                                    runCatching { withContext(Dispatchers.IO) { val inv = Core.engine.reusableInvite(sv.serverId) ?: Core.engine.createInviteWith(sv.serverId, 604800L, null); Core.engine.sendInviteToFriend(userId, inv.url) } }
                                        .onSuccess { sent = true; message = "Invite to ${sv.name} sent to $name." }
                                        .onFailure { message = it.srvCopy() }
                                    busy = null
                                    if (sent) { delay(1200); onDismiss() }
                                }
                            }.padding(horizontal = 8.dp),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            ServerIconImage(sv.serverId, sv.name, sv.iconAttachment, 36.dp)
                            ClText(sv.name, Cl.Roles.actionItem, maxLines = 1, modifier = Modifier.weight(1f))
                            if (busy == sv.serverId) ClText("Sending…", Cl.Roles.caption, ClTone.Tertiary)
                        }
                    }
                }
            }
        }
    }
}
