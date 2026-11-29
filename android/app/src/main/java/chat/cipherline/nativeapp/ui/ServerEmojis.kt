package chat.cipherline.nativeapp.ui

import android.util.LruCache
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The server whose emoji list a `<:name:id>` token resolves against: the open channel's server (null in a DM). */
val LocalEmojiServerId = compositionLocalOf<String?> { null }

/**
 * Custom SERVER emojis (desktop `EmojiImage.tsx`, `useServerEmojiUrl`, `emojiGlyphState`). The core
 * owns the list, the encrypted image download and the cache; this file draws the image, the
 * loading pulse and the "unavailable" glyph, and offers Save to My Emojis.
 */
object ServerEmojis {
    private val bytes = LruCache<String, ByteArray>(chat.cipherline.nativeapp.core.DeviceClass.cacheBytes(6 * 1024 * 1024))
    fun clear() { bytes.evictAll() }

    /**
     * Ids are UUIDs and an emoji's image never changes under its id, so a cached image is never stale. An image that cannot load YET (offline, a
     * blip, resume from sleep) is unknown, never deleted: it retries on the core's back-off (2s, 8s, 20s, 60s, then every 120s) for as long as the
     * emoji is on screen (the caller's coroutine is cancelled when it leaves). `serverId` null (a DM, a quote) resolves from the archive.
     */
    suspend fun image(serverId: String?, id: String): ByteArray? {
        val key = "${serverId ?: "-"}/$id"
        bytes.get(key)?.let { return it }
        var attempt = 0
        while (true) {
            val b = withContext(Dispatchers.IO) { runCatching { Core.engine.serverEmojiImage(serverId, id) }.getOrNull() }?.bytes
            if (b != null) { bytes.put(key, b); return b }
            delay(Core.engine.emojiRetryDelayMs(attempt++.toUInt()).toLong())
        }
    }

    /** `loading` | `resolved` | `unavailable` (see core `server_emoji_state`). A failed call is unknown, never "unavailable". */
    fun state(serverId: String?, id: String): String = runCatching { Core.engine.serverEmojiState(serverId, id) }.getOrDefault("loading")
}

/** Desktop `EmojiPlaceholder`: a gentle pulse while the emoji loads. */
@Composable
fun EmojiPulse(size: Dp, modifier: Modifier = Modifier) {
    val reduce = LocalReduceMotion.current
    // Bounded + only while visible (design/Ambient.kt): an emoji that never resolves must not keep the window drawing.
    val pulse = chat.cipherline.nativeapp.design.rememberAmbientLoop(900, reverse = true, cycles = 6)
    Box(modifier.size(size).graphicsLayer { alpha = if (reduce) 0.6f else 0.4f + 0.5f * pulse.value }.background(Cl.Colors.surface, RoundedCornerShape(size / 5)), contentAlignment = Alignment.Center) {
        ClIcon(ClIcons.Smile, size * 0.6f, Cl.Colors.faint)
    }
}

/**
 * Desktop `MissingEmojiPlaceholder`, but the message's own `:name:` is shown as muted text (the owner's fallback): only reached when the id was
 * never seen on this phone and is not in the loaded list. A removed emoji this phone has seen still draws its image.
 */
@Composable
fun EmojiMissing(name: String, noServer: Boolean, size: Dp, modifier: Modifier = Modifier) {
    val tip = if (noServer) ":$name: — emoji unavailable here" else ":$name: — emoji no longer available"
    Box(modifier.size(size).semantics { contentDescription = tip }, contentAlignment = Alignment.Center) {
        Text(":$name:", color = Cl.Colors.faint, fontSize = (size.value * 0.36f).coerceIn(8f, 14f).sp, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
    }
}

/**
 * One server emoji by id: pulse while the list or the image loads, the image when resolved, the
 * muted glyph when the list loaded and the id is not in it. Long-press (when `saveable`) offers
 * "Save to My Emojis".
 */
@Composable
fun ServerEmojiImage(serverId: String?, id: String, name: String, size: Dp, modifier: Modifier = Modifier, saveable: Boolean = false) {
    PersonalEmojis.ensureWired()
    // scroll-perf: once resolved it stops listening to the version (bumped by every message event): no core call and no recomposition per arrival for each emoji on screen.
    val settled = remember(serverId, id) { booleanArrayOf(false) }
    val v = if (settled[0]) 0 else PersonalEmojis.version.intValue
    val state = remember(serverId, id, v) { ServerEmojis.state(serverId, id).also { if (it == "resolved") settled[0] = true } }
    // A token seen before its list loaded: ask for the list (single-flight per server, retried on the core's back-off).
    LaunchedEffect(serverId, state) { if (serverId != null && state == "loading") runCatching { withContext(Dispatchers.IO) { Core.engine.ensureServerEmojis(serverId) } } }
    val img by produceState<ByteArray?>(null, serverId, id, state) { value = if (state == "resolved") ServerEmojis.image(serverId, id) else null }
    val reduce = LocalReduceMotion.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var menu by remember { mutableStateOf(false) }
    Box(modifier.size(size).then(if (saveable) Modifier.pointerInput(Unit) { detectTapGestures(onLongPress = { menu = true }) } else Modifier), contentAlignment = Alignment.Center) {
        when {
            img != null -> AnimatedBytes(img!!, ":$name:", Modifier.fillMaxSize(), play = !reduce, respectAutoplay = true, category = "emoji")
            state == "unavailable" -> EmojiMissing(name, serverId == null, size)
            else -> EmojiPulse(size)
        }
        if (menu) SaveEmojiMenu(id, serverId, name, onDismiss = { menu = false }, context = context, scope = scope)
    }
}

/** Desktop `saveToMyEmojisItem`: "Save to My Emojis", or a disabled "In My Emojis". */
@Composable
fun SaveEmojiMenu(id: String, serverId: String?, name: String, onDismiss: () -> Unit, context: android.content.Context, scope: kotlinx.coroutines.CoroutineScope) {
    val inLibrary = remember(id) { runCatching { Core.engine.myEmojis().any { it.id == id } }.getOrDefault(false) }
    // member-card lane: the app's popup surface (deep + hairline, radius 14) — the Material default was a near-white menu.
    DropdownMenu(expanded = true, onDismissRequest = onDismiss, shape = RoundedCornerShape(14.dp), containerColor = Cl.Colors.deep, tonalElevation = 0.dp, shadowElevation = 12.dp,
        border = androidx.compose.foundation.BorderStroke(1.dp, Cl.Colors.border)) {
        if (inLibrary) DropdownMenuItem(text = { Text("In My Emojis", color = Cl.Colors.faint) }, onClick = onDismiss, enabled = false)
        else DropdownMenuItem(text = { Text("Save to My Emojis", color = Cl.Colors.text) }, onClick = {
            onDismiss()
            scope.launch {
                val r = withContext(Dispatchers.IO) { runCatching { Core.engine.saveToMyEmojis(id, serverId, name) }.getOrNull() }
                android.widget.Toast.makeText(context, r?.message ?: "That emoji could not be saved.", android.widget.Toast.LENGTH_SHORT).show()
            }
        })
    }
}
