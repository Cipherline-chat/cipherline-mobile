package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontStyle
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/**
 * Unsent composer drafts (desktop composerDrafts.ts): saved 400 ms after the last keystroke, a blank
 * draft (or a send) removes it at once, and whatever is in the box is flushed on leaving. While an
 * edit is open the draft that was in the box BEFORE the edit is what is kept.
 */
@Composable
fun DraftPersistence(conversationId: String, draft: String, editing: Boolean, draftBefore: String, ready: Boolean = true) {
    val kept = if (editing) draftBefore else draft
    val latest by rememberUpdatedState(kept)
    val isReady by rememberUpdatedState(ready)
    LaunchedEffect(conversationId, kept, ready) {
        // `ready` = the saved draft has been read (a seeded open has it at once): writing the still-empty box first would erase it.
        if (!ready) return@LaunchedEffect
        if (kept.isBlank()) withContext(Dispatchers.IO) { Core.engine.draftSet(conversationId, "") }
        else { delay(400); withContext(Dispatchers.IO) { Core.engine.draftSet(conversationId, kept) } }
    }
    DisposableEffect(conversationId) { onDispose { if (isReady) Core.engine.draftSet(conversationId, latest); ThreadPrefetch.invalidate(conversationId); DraftsVersion.bump() } }
}

/** The chat list stays composed under an open thread, so it re-reads draft previews when this changes. */
object DraftsVersion {
    var v by androidx.compose.runtime.mutableIntStateOf(0)
        private set
    fun bump() { v++ }
}

/** conversation id → one-line draft preview, read when the list is composed (the open chat is not on screen then). */
@Composable
fun rememberDraftPreviews(): Map<String, String> {
    // speed round: the first value is the launch prefetch's (memory); every re-read is on a worker (it was a core call in composition, on the main thread).
    val first = remember { if (DraftsVersion.v == 0) chat.cipherline.nativeapp.core.LaunchPrefetch.peekHome()?.drafts else null }
    val v = DraftsVersion.v
    val state = androidx.compose.runtime.produceState(first ?: emptyMap(), v) {
        if (v == 0 && first != null) return@produceState
        value = withContext(Dispatchers.IO) { runCatching { Core.engine.draftPreviews().associate { it.conversationId to it.text } }.getOrDefault(emptyMap()) }
    }
    return state.value
}

/** A list row's second line: italic "Draft: …" when there is a draft, else the normal preview. */
@Composable
fun PreviewOrDraft(draft: String?, preview: String, role: TextStyle, color: androidx.compose.ui.graphics.Color) {
    if (draft == null) { ClText(preview, role, color = color, maxLines = 1); return }
    Row {
        ClText("Draft: ", role.copy(fontStyle = FontStyle.Italic), ClTone.Warm, maxLines = 1)
        ClText(draft, role.copy(fontStyle = FontStyle.Italic), color = color, maxLines = 1, modifier = Modifier)
    }
}
