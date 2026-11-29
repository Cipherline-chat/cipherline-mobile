package chat.cipherline.nativeapp.ui

import android.graphics.Bitmap
import android.media.MediaMetadataRetriever
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.sync.withPermit
import uniffi.cl_ffi.PinnedFfi

/**
 * The body of one row in the Pinned Messages list, per message type (desktop PinnedMessagesPanel): text (and a reply, marked with the
 * reply glyph) as a 2-line snippet; an image or video as a thumbnail (decrypted on this phone; over the auto-download limit it stays a
 * file row, the same gate as the chat); voice / audio and other files as an icon + name + size; a KLIPY GIF through the chat's own
 * opt-in rules; a server invite as "Server invite · CODE"; anything else as an italic "Unsupported message".
 */
@Composable
internal fun PinPreview(p: PinnedFfi) {
    when {
        p.kind == "text" -> Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.Top) {
            if (p.isReply) ClIcon(ClIcons.Reply, 13.dp, Cl.Colors.muted, modifier = Modifier.padding(top = 3.dp).semantics { contentDescription = "Reply" })
            ClText(p.snippet, Cl.Roles.body, maxLines = 2)
        }
        p.kind == "attachment" -> AttachmentPin(p)
        p.kind == "klipy_gif" -> Box(Modifier.padding(top = 4.dp).widthIn(max = 200.dp)) { KlipyGifMessage(p.gif, {}) }
        p.kind == "server_invite" -> Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            ClIcon(ClIcons.Link, 14.dp, Cl.Colors.muted)
            ClText("Server invite" + (p.inviteCode?.takeIf { it.isNotBlank() }?.let { " · $it" } ?: ""), Cl.Roles.body, ClTone.Secondary, maxLines = 1)
        }
        else -> ClText("Unsupported message", Cl.Roles.body, ClTone.Tertiary, maxLines = 1)
    }
}

private fun pinIcon(mime: String): ClIconData = when {
    mime.startsWith("audio/") -> ClIcons.Mic
    mime.startsWith("video/") -> ClIcons.Video
    mime.startsWith("image/") -> ClIcons.Image
    mime == "application/pdf" || mime.startsWith("text/") -> ClIcons.FileText
    else -> ClIcons.Folder
}

@Composable
private fun AttachmentPin(p: PinnedFfi) {
    val isImage = p.mime.startsWith("image/")
    val isVideo = p.mime.startsWith("video/")
    val isVoice = p.mime.startsWith("audio/")
    val autoLimit = remember { chat.cipherline.nativeapp.core.LaunchPrefetch.autoDecryptLimit() }
    val canThumb = (isImage || isVideo) && !isGatedSize(p.byteSize.toLong(), autoLimit.toLong())
    val thumb by produceState<Bitmap?>(null, p.messageId, canThumb) {
        if (!canThumb) return@produceState
        ThumbCache.ok.get(p.messageId)?.let { value = it; return@produceState }
        if (p.messageId in ThumbCache.failed) return@produceState
        // speed round (lane C twin): the stored encrypted thumbnail first (no fetch, no decrypt of the picture); the fetch below only when there is none.
        withContext(Dispatchers.IO) { chat.cipherline.nativeapp.core.Thumbs.image(p.messageId, if (isVideo) 240 else 320) }?.let { ThumbCache.ok.put(p.messageId, it); value = it; return@produceState }
        val bmp = ThumbCache.gate.withPermit {
            withContext(Dispatchers.Default) {
                runCatching {
                    val bytes = Core.engine.fetchMedia(p.messageId)
                    if (isVideo) MediaMetadataRetriever().run { setDataSource(BytesSource(bytes)); val f = getFrameAtTime(0); release(); f?.let { Bitmap.createScaledBitmap(it, 240, (240f * it.height / it.width).toInt().coerceAtLeast(1), true) } }
                    else decodeThumb(bytes, 320)
                }.getOrNull()?.also { chat.cipherline.nativeapp.core.Thumbs.keep(p.messageId, if (isVideo) 240 else 320, it) }
            }
        }
        if (bmp != null) { ThumbCache.ok.put(p.messageId, bmp); value = bmp } else ThumbCache.failed.add(p.messageId)
    }
    val t = thumb
    if (t != null) {
        Box(Modifier.padding(top = 2.dp).clip(RoundedCornerShape(8.dp)).background(Cl.Colors.abyss).semantics { contentDescription = (if (isVideo) "Video " else "Photo ") + p.snippet }) {
            Image(t.asImageBitmap(), p.snippet, Modifier.heightIn(max = 128.dp).widthIn(max = 220.dp), contentScale = ContentScale.Fit)
            if (isVideo) Box(Modifier.align(Alignment.Center)) { PlayBadge() }
        }
    } else Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(32.dp).background(Cl.Colors.lume.copy(alpha = 0.10f), RoundedCornerShape(8.dp)), contentAlignment = Alignment.Center) { ClIcon(pinIcon(p.mime), 16.dp, Cl.Colors.lume) }
        Column {
            ClText(if (isVoice) "Voice message" else p.snippet, Cl.Roles.body, maxLines = 1)
            ClText(listOfNotNull(if (isVoice) p.snippet else null, p.byteSize.toLong().takeIf { it > 0 }?.let { formatBytes(it) }).joinToString(" · "), Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
        }
    }
}
