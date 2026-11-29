package chat.cipherline.nativeapp.ui

import kotlinx.coroutines.launch
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.FailedReactionFfi

/**
 * Desktop shows a reaction that failed to send ON THE MESSAGE, as a red chip in the reaction row
 * (`bg-cl-flash/15 border-cl-flash/60`); tapping it opens Retry / Remove (ReactionFailurePopover)
 * instead of toggling. State is process-wide and updated by [WatchReactionFailures] so a message
 * row reads it without a signature change.
 */
object ReactionFailures {
    private var byConversation by mutableStateOf<Map<String, List<FailedReactionFfi>>>(emptyMap())
    fun clear() { byConversation = emptyMap() }
    fun forMessage(messageId: String): List<FailedReactionFfi> = byConversation.values.flatten().filter { it.messageId == messageId }
    private val io = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.IO)
    /** perf (small-ui): the read runs on IO (callers are event collectors / effects on the UI thread); Compose state is safe to set from there. */
    fun refresh(conversationId: String) {
        io.launch {
            val list = runCatching { Core.engine.failedReactions(conversationId) }.getOrDefault(emptyList())
            byConversation = byConversation + (conversationId to list)
        }
    }
}

@Composable
fun WatchReactionFailures(conversationId: String) {
    LaunchedEffect(conversationId) {
        ReactionFailures.refresh(conversationId)
        Core.events.collect { e -> if (e is EngineEventFfi.MessagesChanged && conversationId in e.conversationIds) ReactionFailures.refresh(conversationId) }
    }
}

/** The red chip of a failed reaction + its Retry / Remove card. */
@Composable
fun FailedReactionChip(conversationId: String, f: FailedReactionFfi, count: Int) {
    var open by remember { mutableStateOf(false) }
    val shape = CircleShape
    Row(
        Modifier.heightIn(min = 28.dp).widthIn(min = 48.dp)
            .background(Cl.Colors.flash.copy(alpha = 0.15f), shape).border(1.dp, Cl.Colors.flash.copy(alpha = 0.6f), shape)
            .semantics { contentDescription = "${f.title}: ${f.emoji} $count. Opens options." }
            .clickable { open = true }.padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterHorizontally),
    ) {
        EmojiGlyph(f.emoji, 20.dp, TextStyle(fontSize = 18.sp, lineHeight = 22.sp))
        ClText("$count", TextStyle(fontWeight = FontWeight(700), fontSize = 12.5.sp, lineHeight = 16.sp), color = Cl.Colors.flash)
    }
    if (open) Dialog(onDismissRequest = { open = false }) {
        val card = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, card).border(1.dp, Cl.Colors.border, card).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("${f.emoji}  ${f.title}", Cl.Roles.modalTitle, ClTone.Careful)
            if (f.reason.isNotBlank()) ClText(f.reason, Cl.Roles.body, ClTone.Secondary)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton("Retry", { runCatching { Core.engine.retryFailedReaction(f.messageId, f.emoji) }; open = false; ReactionFailures.refresh(conversationId) }, size = ClButtonSize.Sm)
                ClButton(if (f.add) "Remove" else "Keep", { Core.engine.discardFailedReaction(f.messageId, f.emoji); open = false; ReactionFailures.refresh(conversationId) }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
            }
        }
    }
}
