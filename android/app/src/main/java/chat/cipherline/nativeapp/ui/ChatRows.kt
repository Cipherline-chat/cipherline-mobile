package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.bright
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.MessageFfi

/** `mm:ss` / `h:mm:ss` (the core's `format_call_duration`). */
private fun fmtSecs(s: Long): String {
    val x = s.coerceAtLeast(0)
    val h = x / 3600; val m = (x % 3600) / 60; val sec = x % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, sec) else "%02d:%02d".format(m, sec)
}

/** Desktop's call bar (`CP:7474-7520`): a full-width pill, green + ticking while active, grey when ended. */
@Composable
fun CallBarRow(m: MessageFfi) {
    val call = m.call
    val active = call?.state == "active"
    val started = call?.startedAtMs
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    WhileStarted(active) { while (active) { delay(1000); now = System.currentTimeMillis() } }
    val name = m.authorName ?: if (m.isMine) "You" else "Unknown User"
    val dur: String? = when {
        active && started != null -> fmtSecs((now - started) / 1000)
        active -> call?.durationLabel
        call?.state == "ended" -> call.durationLabel?.takeIf { it.isNotBlank() } ?: "00:00"
        else -> null
    }
    val text = if (call?.state == "ended") "Call ended" else "$name started a call"
    val tint = if (active) Cl.Colors.ok else Cl.Colors.faint
    Row(Modifier.fillMaxWidth().padding(vertical = 8.dp, horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(Modifier.weight(1f).height(1.dp).background(Cl.Colors.bright.copy(alpha = 0.05f)))
        Row(
            Modifier.background(if (active) Cl.Colors.ok.copy(alpha = 0.08f) else Cl.Colors.bright.copy(alpha = 0.03f), CircleShape)
                .border(1.dp, if (active) Cl.Colors.ok.copy(alpha = 0.2f) else Cl.Colors.bright.copy(alpha = 0.06f), CircleShape)
                .padding(horizontal = 12.dp, vertical = 5.dp)
                .semantics(mergeDescendants = true) { contentDescription = text + (dur?.let { ", $it" } ?: "") },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ClIcon(ClIcons.PhoneCall, 12.dp, tint)
            ClText(text, Cl.Roles.rowMeta, color = tint)
            if (dur != null) {
                ClText("·", Cl.Roles.rowMeta, color = tint.copy(alpha = 0.5f))
                ClText(dur, Cl.Roles.rowMeta.copy(fontFamily = FontFamily.Monospace), color = tint)
            }
        }
        if (active) CallBarJoin(m.conversationId)
        Box(Modifier.weight(1f).height(1.dp).background(Cl.Colors.bright.copy(alpha = 0.05f)))
    }
}

/**
 * The live call bar's action (desktop ChatPane call bar "Join Call" / return when in it): Join
 * merges into the running call (CallManager.start joins a live call instead of ringing again).
 */
@Composable
private fun CallBarJoin(conversationId: String) {
    val st by chat.cipherline.nativeapp.calls.CallManager.state.collectAsState()
    val inIt = (st as? chat.cipherline.nativeapp.calls.CallManager.State.InCall)?.source.let { it is chat.cipherline.nativeapp.calls.CallManager.Source.Dm && it.conversationId == conversationId }
    // One row, off the main thread (this used to read the WHOLE conversation list, ~8 statements per chat, on the main thread for every live call row).
    val title = rememberIo(conversationId) { Core.engine.conversation(conversationId)?.title } ?: "Call"
    ClButton(
        if (inIt) "Return" else "Join",
        {
            if (inIt) chat.cipherline.nativeapp.calls.CallManager.minimized.value = false
            else chat.cipherline.nativeapp.calls.CallPermission.then(false) { chat.cipherline.nativeapp.calls.CallManager.start(conversationId, title, video = false) }
        },
        variant = if (inIt) ClButtonVariant.Ghost else ClButtonVariant.Primary, size = ClButtonSize.Sm, icon = ClIcons.PhoneCall,
        contentDescription = if (inIt) "Return to call" else "Join call",
    )
}

/** Refresh the thread's call bars when it opens and about every 30 s while an active one is on screen. */
@Composable
fun CallRowsRefresher(conversationId: String, hasActive: Boolean) {
    LaunchedEffect(conversationId) { runCatching { Core.engine.callRowsRefresh(conversationId) } }
    WhileStarted(hasActive) {
        while (hasActive) { delay(30_000); runCatching { Core.engine.callRowsRefresh(conversationId) } }
    }
}

/** A system row (member event or legacy text): a centred quiet pill; long-press offers Delete (moderators, stored rows) or "Remove from my view" (client-only lines). */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun SystemRow(m: MessageFfi) {
    val text = m.systemText ?: return
    var menu by remember { mutableStateOf(false) }
    // `server` = a stored member-event row (delete for everyone, needs MANAGE_MESSAGES); `local` = hide here; `none` = no control.
    val mode = remember(m.id, m.orderAt) { runCatching { Core.engine.systemRowDeleteMode(m.id) }.getOrDefault("none") }
    val tint = when (m.systemTint) { "join" -> Cl.Colors.ok; "leave" -> Cl.Colors.flash; else -> Cl.Colors.faint }
    Box(Modifier.fillMaxWidth().padding(vertical = 6.dp), contentAlignment = Alignment.Center) {
        Row(
            Modifier.background(Cl.Colors.bright.copy(alpha = 0.03f), CircleShape).border(1.dp, Cl.Colors.bright.copy(alpha = 0.06f), CircleShape)
                .combinedClickable(onClick = {}, onLongClick = { if (mode != "none") menu = true })
                .padding(horizontal = 12.dp, vertical = 5.dp).semantics(mergeDescendants = true) { contentDescription = text },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            when (m.systemTint) {
                "join" -> ClIcon(ClIcons.Plus, 12.dp, tint)
                "leave" -> ClIcon(ClIcons.Close, 12.dp, tint)
            }
            ClText(text, chat.cipherline.nativeapp.design.A11y.messageSized(Cl.Roles.rowMeta), ClTone.Tertiary, align = TextAlign.Center)   // follows Message text size (desktop: system rows)
        }
    }
    if (menu) Dialog(onDismissRequest = { menu = false }) {
        Column(Modifier.background(Cl.Colors.surface, RoundedCornerShape(16.dp)).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(text, Cl.Roles.caption, ClTone.Secondary)
            // Desktop buildDeleteConfirmCopy: stored row = "Delete this message as a moderator?", client-only line = "Remove this message from your view?".
            ClText(if (mode == "server") "Delete this message as a moderator?" else "Remove this message from your view?", Cl.Roles.body)
            if (mode == "server") ClText("It is removed for everyone in this channel.", Cl.Roles.bodySm, ClTone.Tertiary)
            ClButton(if (mode == "server") "Delete" else "Remove", { runCatching { Core.engine.deleteSystemRow(m.id) }; menu = false }, variant = ClButtonVariant.Danger, icon = ClIcons.Trash, modifier = Modifier.fillMaxWidth())
            ClButton("Cancel", { menu = false }, variant = ClButtonVariant.Ghost, modifier = Modifier.fillMaxWidth())
        }
    }
}

/** A placeholder row. `run` = how many consecutive "waiting on the channel key" rows it stands for (≥ 2) or 1. */
@Composable
fun PlaceholderRow(m: MessageFfi, run: Int, inChannel: Boolean) {
    val reason = runCatching { org.json.JSONObject(m.contentJson).optString("reason") }.getOrDefault("")
    val text = if (run >= 2) uniffi.cl_ffi.keyRunLabel(run.toUInt()) else uniffi.cl_ffi.placeholderLabel(reason, inChannel)
    Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
        Row(
            Modifier.background(Cl.Colors.glow.copy(alpha = 0.10f), CircleShape).border(1.dp, Cl.Colors.glow.copy(alpha = 0.3f), CircleShape).padding(horizontal = 12.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            ClIcon(ClIcons.Encrypted, 13.dp, Cl.Colors.glow)
            ClText(text, Cl.Roles.rowMeta, ClTone.Warm)
        }
    }
}

/** "This is the beginning of #name." once a channel is loaded to its start (desktop `CP:7062`). */
@Composable
fun StartOfChatNote(title: String?) {
    ClText(
        "This is the beginning of ${title?.takeIf { it.isNotBlank() }?.let { if (it.startsWith("#")) it else "#$it" } ?: "this channel"}.",
        Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(top = 4.dp, bottom = 14.dp),
    )
}

/** Desktop's floating "Jump to latest" pill. */
@Composable
fun JumpToLatest(modifier: Modifier, onClick: () -> Unit) {
    Row(
        modifier.background(Cl.Colors.raise, CircleShape).border(1.5.dp, Cl.Colors.border, CircleShape)
            .semantics { contentDescription = "Jump to latest" }.clickable(onClick = onClick).padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        ClIcon(ClIcons.ChevronDown, 16.dp, Cl.Colors.text)
        ClText("Jump to latest", Cl.Roles.caption, ClTone.Body)
    }
}

/** The invite flow for a link tapped in text: the invite card in a dialog. */
@Composable
fun InviteDialog(code: String, onClose: () -> Unit) {
    Dialog(onDismissRequest = onClose) {
        Column(Modifier.background(Cl.Colors.surface, RoundedCornerShape(16.dp)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            InviteCard(code)
            ClButton("Close", onClose, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, modifier = Modifier.fillMaxWidth())
        }
    }
}

/**
 * A hole between two stretches of a server channel's loaded history (desktop `HistoryGapRow`,
 * variant `missing`): says messages are missing and offers "Load". It also fills itself the
 * moment it is composed (the lazy list only composes it near the viewport, the equivalent of
 * desktop's 600 px IntersectionObserver margin). A failed fill stalls it until tapped.
 */
@Composable
fun HistoryGapRow(serverId: String, channelId: String, gap: uniffi.cl_ffi.HistoryGapFfi) {
    var loading by remember(gap.key) { mutableStateOf(false) }
    var stalled by remember(gap.key) { mutableStateOf(false) }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    fun fill() {
        if (loading) return
        loading = true
        scope.launch {
            val moved = withContext(Dispatchers.IO) { runCatching { Core.engine.fillChannelGap(serverId, channelId, gap.key, false) }.getOrNull() }
            stalled = moved == null
            loading = false
        }
    }
    LaunchedEffect(gap.key) { fill() }
    Row(Modifier.fillMaxWidth().padding(vertical = 8.dp).semantics(mergeDescendants = true) { contentDescription = if (loading) "Loading messages" else "Some messages here aren\u2019t loaded" },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.Center) {
        if (loading) {
            androidx.compose.material3.CircularProgressIndicator(Modifier.size(14.dp), color = Cl.Colors.lume, strokeWidth = 2.dp)
            ClText("  Loading messages\u2026", Cl.Roles.caption, ClTone.Tertiary)
        } else {
            ClText("Some messages here aren\u2019t loaded  ", Cl.Roles.caption, ClTone.Tertiary)
            ClButton(if (stalled) "Couldn\u2019t load \u2014 retry" else "Load", { stalled = false; fill() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
    }
}
