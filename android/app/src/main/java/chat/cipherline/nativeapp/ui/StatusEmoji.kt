package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * A custom-status emoji that is one of the user's "My Emojis" — desktop `utils/personalEmoji/statusEmoji.ts` +
 * `personalStatusEmoji.ts`. The server stores only the reference `cl:p_<32 hex>` (the id is the first 32 hex of the
 * image's SHA-256), never the picture. The bytes live on devices: the owner's own My Emojis library, and each
 * friend's received-emoji cache, filled by the owner's client (end-to-end encrypted, per-friend 30-day ledger — the
 * core's `share_personal_emoji_with_friends`, the same mechanism as the keepsake emoji). Showing one is a local
 * lookup only: a viewer without the bytes (not delivered yet, or not a friend) sees the status text and no emoji.
 * The raw reference is never shown.
 */
object StatusEmoji {
    /** The `p_<hex>` id inside a status emoji value, or null (unicode / empty / not personal). */
    fun personalId(v: String?): String? = v?.takeIf { it.startsWith("cl:p_") }?.removePrefix("cl:")?.takeIf { it.length == 34 && it.drop(2).all { c -> c in '0'..'9' || c in 'a'..'f' } }

    /** What a status may be made of in text: a real emoji only; `cl:` references never are. */
    fun unicodeOnly(v: String?): String? = v?.takeIf { it.isNotBlank() && !it.startsWith("cl:") }

    /** `cl:<id>` for a "My Emojis" picker token `<:name:p_…>`, or null when it is not one. */
    fun refOfToken(token: String): String? = PersonalEmojis.parseToken(token)?.second?.takeIf { it.startsWith("p_") }?.let { "cl:$it" }

    /** The text a screen reader / plain string should use for a status: unicode emoji + text, never a `cl:` reference. */
    fun plain(emoji: String?, text: String?): String? = listOfNotNull(unicodeOnly(emoji), text?.takeIf { it.isNotBlank() }).joinToString(" ").ifBlank { null }

    /** The statuses desktop's picker refuses for a personal emoji: only PNG / WebP / GIF may be a status. */
    val MIMES = setOf("image/webp", "image/png", "image/gif")

    /** Whether this device holds the image (mine or received). */
    @Composable
    fun rememberHas(id: String?): Boolean {
        PersonalEmojis.ensureWired()
        val v = PersonalEmojis.version.intValue
        val has by produceState(false, id, v) { value = id != null && withContext(Dispatchers.IO) { PersonalEmojis.image(id) != null } }
        return has
    }
}

/**
 * The one place a status is drawn (Friends list, conversation list, profile card…): the custom emoji + text, else
 * [fallback] ("Playing X", "Listening to X"…), else nothing. A personal emoji is its image before the text; one this
 * device does not hold is simply left out. [text] draws a string in the caller's own type style.
 */
@Composable
fun StatusLine(emoji: String?, text: String?, fallback: String?, size: Dp, modifier: Modifier = Modifier, draw: @Composable (String) -> Unit) {
    val pid = StatusEmoji.personalId(emoji)
    val has = StatusEmoji.rememberHas(pid)
    val body = StatusEmoji.plain(if (pid != null) null else emoji, text)
    val shown = body ?: fallback
    if (pid != null && has) Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        PersonalEmojiImage(pid, "status", size, Modifier.clearAndSetSemantics { })
        body?.let { draw(it) }
    } else if (shown != null) Row(modifier, verticalAlignment = Alignment.CenterVertically) { draw(shown) }
}
