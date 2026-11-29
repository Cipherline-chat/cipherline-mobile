package chat.cipherline.nativeapp.ui

import android.util.LruCache
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.bright
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.RoleIconFfi

/**
 * Role icons (desktop `RoleIconBadge`, `utils/roleStyle.ts`). The core decides WHICH icon a member / role shows
 * (`SrvMemberFfi.icon`, `SrvRoleFfi.icon`, `AdminRoleFfi.icon`); this draws it and loads an image icon through the core
 * (server-emoji route, encrypted on-disk cache). Owner decision (desktop 2026-11-22): member list, profile / member-card role
 * chips, role list and editor; never next to message author names.
 */
object RoleIcons {
    private val bytes = LruCache<String, ByteArray>(chat.cipherline.nativeapp.core.DeviceClass.cacheBytes(2 * 1024 * 1024))
    fun clear() { bytes.evictAll() }
    /** DEV gallery only: put an image in the cache so a fixture icon draws without the core. */
    internal fun seed(serverId: String, roleId: String, imageId: String, data: ByteArray) { bytes.put("$serverId/$roleId/$imageId", data) }
    private val RETRY_MS = longArrayOf(2_000, 8_000, 20_000)

    /** The image id is the attachment id: it changes when the icon changes, so a cached image is never stale. */
    suspend fun image(serverId: String, roleId: String, imageId: String): ByteArray? {
        val key = "$serverId/$roleId/$imageId"
        bytes.get(key)?.let { return it }
        var attempt = 0
        while (true) {
            val b = withContext(Dispatchers.IO) { runCatching { Core.engine.roleIconImage(serverId, roleId) }.getOrNull() }?.bytes
            if (b != null) { bytes.put(key, b); return b }
            if (attempt >= RETRY_MS.size) return null
            delay(RETRY_MS[attempt++])
        }
    }
}

/**
 * One role icon at a square [size] that SCALES WITH THE SYSTEM FONT SIZE (like the name beside it; capped at 2x).
 * Emoji: the glyph. Image: a same-size neutral placeholder until it loads, then the picture (animated ones honour Reduce
 * Motion and Accessibility > Animated images, like server emoji). [decorative] where the role name is right next to it
 * (the label is then not announced twice).
 */
@Composable
fun RoleIconBadge(serverId: String, icon: RoleIconFfi, size: Dp, modifier: Modifier = Modifier, decorative: Boolean = false) {
    val density = LocalDensity.current
    val box = size * density.fontScale.coerceIn(1f, 2f)
    val a11y = if (decorative) Modifier.clearAndSetSemantics { } else Modifier.semantics { contentDescription = icon.label; role = Role.Image }
    val emoji = icon.emoji
    if (emoji != null) {
        val px: TextUnit = with(density) { (box * 0.8f).toSp() }
        Box(modifier.size(box).then(a11y), contentAlignment = Alignment.Center) {
            Text(emoji, style = TextStyle(fontSize = px, lineHeight = px * 1.2f, platformStyle = PlatformTextStyle(includeFontPadding = false)), maxLines = 1, softWrap = false)
        }
        return
    }
    val imageId = icon.imageId
    val img by produceState<ByteArray?>(null, serverId, icon.roleId, imageId) { value = if (imageId != null) RoleIcons.image(serverId, icon.roleId, imageId) else null }
    val reduce = LocalReduceMotion.current
    Box(modifier.size(box).then(a11y).clip(RoundedCornerShape(4.dp)), contentAlignment = Alignment.Center) {
        val b = img
        if (b == null) Box(Modifier.fillMaxSize().background(Cl.Colors.bright.copy(alpha = 0.08f)))
        else AnimatedBytes(b, "", Modifier.fillMaxSize(), play = !reduce, respectAutoplay = true, category = "emoji")
    }
}
