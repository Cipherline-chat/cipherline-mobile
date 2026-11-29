package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi

/** Desktop's late-night idle placeholder (03:00-04:59 local, one line per night), else null. */
fun lateNightPlaceholder(): String? {
    val now = java.time.LocalDateTime.now()
    return Core.engine.composerLateNightLine(now.hour.toUInt(), now.toLocalDate().toEpochDay())
}

/**
 * Desktop's key-wait composer state (A18, `ChatPane.tsx:2500-2502`): while a server channel's key is not
 * here yet (and the member may send) the composer is greyed with "Waiting for channel keys — they arrive
 * automatically…" and a `?` that explains why. The core decides (`channelKeyWait().waiting`, which reads
 * the same facts desktop does, including the jittered mint of the open never-keyed channel); this only
 * observes it: on every change event, and every 1 s while waiting (a holder's envelope can land with no
 * message event) so it opens the moment the key lands. A channel that holds its key never reads true,
 * and the first value is read synchronously, so a keyed channel never flashes the gate on open.
 */
@Composable
fun rememberChannelKeyWaiting(conversationId: String, isChannel: Boolean): Boolean {
    var waiting by remember(conversationId) { mutableStateOf(isChannel && Core.engine.channelKeyWait(conversationId).waiting) }
    if (!isChannel) return false
    WhileStarted(conversationId) {
        while (true) {
            waiting = withContext(Dispatchers.IO) { Core.engine.channelKeyWait(conversationId).waiting }
            delay(if (waiting) 1_000 else 10_000)
        }
    }
    LaunchedEffect(conversationId) {
        Core.events.collect { e ->
            val hit = when (e) {
                is EngineEventFfi.MessagesChanged -> conversationId in e.conversationIds
                is EngineEventFfi.ChannelKeysChanged -> conversationId in e.channelIds
                is EngineEventFfi.ServersChanged -> true
                else -> false
            }
            if (hit) waiting = withContext(Dispatchers.IO) { Core.engine.channelKeyWait(conversationId).waiting }
        }
    }
    return waiting
}

@Composable
fun KeyWaitComposer(conversationId: String, draft: String = "") {
    val k = remember(conversationId) { Core.engine.channelKeyWait(conversationId) }
    var help by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(22.dp)
    Row(
        Modifier.fillMaxWidth().background(Cl.Colors.abyss).navigationBarsPadding().padding(horizontal = 10.dp, vertical = 8.dp)
            // Desktop's greyed look (`ChatPane.tsx:8956`, `9096-9101`): the deep fill, dimmed to 70%.
            .alpha(0.7f).background(Cl.Colors.deep, shape).border(1.5.dp, Cl.Colors.border, shape).padding(start = 16.dp, top = 4.dp, bottom = 4.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        ClIcon(ClIcons.Lock, 15.dp, Cl.Colors.faint)
        // Text already typed stays (the draft is the thread's, untouched) and shows in the greyed box, as on desktop.
        if (draft.isNotBlank()) ClText(draft, Cl.Roles.fieldInput, ClTone.Tertiary, modifier = Modifier.weight(1f), maxLines = 2)
        else ClText(k.placeholder, Cl.Roles.fieldInput.copy(fontStyle = FontStyle.Italic), ClTone.Tertiary, modifier = Modifier.weight(1f))
        Column(Modifier.size(40.dp).clip(CircleShape).semantics { contentDescription = "Why can't I send yet?" }.clickable { help = true }, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
            ClText("?", Cl.Roles.bodyStrong, ClTone.Secondary)
        }
    }
    if (help) Dialog(onDismissRequest = { help = false }) {
        val card = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.raise, card).border(1.dp, Cl.Colors.border, card).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                ClIcon(ClIcons.Lock, 14.dp, Cl.Colors.lume)
                ClText(k.title, Cl.Roles.bodyStrong)
            }
            ClText(k.body, Cl.Roles.caption, ClTone.Secondary)
            ClText(k.note, Cl.Roles.caption, ClTone.Secondary)
        }
    }
}
