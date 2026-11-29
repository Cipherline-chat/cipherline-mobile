package chat.cipherline.nativeapp.ui

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.AnimatedMedia
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAnimatedPicture
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ServerFfi

// Desktop ServerSettingsModal "identity card" (Banner + Icon): picking, checks, crop and remove — drawn by the
// Server Settings landing's hero (ServerSettingsHome.kt).

/** Desktop `validateImageUpload`: JPG / PNG / WEBP / GIF by the reported type, at most 10 MiB. Null = fine. */
internal fun imagePickProblem(context: android.content.Context, uri: Uri): String? {
    val mime = context.contentResolver.getType(uri) ?: ""
    if (mime !in setOf("image/jpeg", "image/png", "image/webp", "image/gif")) return "Unsupported file type “${mime.ifEmpty { "unknown" }}”. Use JPG, PNG, WEBP, or GIF."
    val size = runCatching { context.contentResolver.openAssetFileDescriptor(uri, "r")?.use { it.length } }.getOrNull() ?: -1L
    if (size > 10L * 1024 * 1024) return "File is ${"%.1f".format(size / 1048576.0)} MB. Maximum is 10 MB."
    return null
}

/** `image/webp` for the (animated) WebP the cropper returns, else a JPEG (desktop: `blob.type === 'image/webp' ? 'image/webp' : 'image/jpeg'`). */
internal fun imageMimeOf(bytes: ByteArray): String =
    if (bytes.size > 12 && String(bytes, 0, 4, Charsets.ISO_8859_1) == "RIFF" && String(bytes, 8, 4, Charsets.ISO_8859_1) == "WEBP") "image/webp" else "image/jpeg"

/**
 * The icon / banner editing kit the Server Settings landing uses (srv-settings #160 — was the Overview page's
 * media cards): [ServerMediaEditor.request] opens the photo picker when there is no picture yet, else a small sheet
 * (Upload new… / Remove). Picking runs the same checks (desktop `validateImageUpload`) and the same crop step
 * (`ImageCropDialog`, animated GIF / WebP kept animated); Remove confirms first. Free for everyone (desktop
 * `utils/animatedImage.ts`); the section itself is Manage Server only.
 */
@Stable
internal class ServerMediaEditor {
    internal var server: ServerFfi? = null
    internal var sheet by mutableStateOf<String?>(null)
    internal var launch: (String) -> Unit = {}
    fun request(kind: String) {
        val has = if (kind == "banner") server?.bannerAttachment else server?.iconAttachment
        if (has != null) sheet = kind else launch(kind)
    }
}

@Composable
internal fun rememberServerMediaEditor(server: ServerFfi, onUploaded: (kind: String, bytes: ByteArray) -> Unit, onRemove: (kind: String) -> Unit, onError: (String?) -> Unit): ServerMediaEditor {
    val context = LocalContext.current
    val ed = remember { ServerMediaEditor() }
    ed.server = server
    var crop by remember { mutableStateOf<Pair<String, Uri>?>(null) }
    var confirmRemove by remember { mutableStateOf<String?>(null) }
    fun picked(kind: String, uri: Uri) {
        val bad = imagePickProblem(context, uri)
        if (bad != null) { onError(bad); return }
        onError(null); crop = kind to uri
    }
    val pickIcon = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { it?.let { u -> picked("icon", u) } }
    val pickBanner = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { it?.let { u -> picked("banner", u) } }
    val image = PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)
    ed.launch = { kind -> if (kind == "banner") pickBanner.launch(image) else pickIcon.launch(image) }

    chat.cipherline.nativeapp.design.ClSheetFor(ed.sheet, onDismiss = { ed.sheet = null }) { kind, closer ->
        val banner = kind == "banner"
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 12.dp).padding(bottom = 12.dp)) {
            ClText(if (banner) "Server banner" else "Server icon", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 12.dp, bottom = 6.dp))
            MediaAction(if (banner) "Upload a new banner" else "Upload a new icon", ClIcons.Upload, false) { closer.then { ed.launch(kind) } }
            MediaAction(if (banner) "Remove banner" else "Remove icon", ClIcons.Trash, true) { closer.then { confirmRemove = kind } }
        }
    }
    crop?.let { (kind, uri) ->
        val banner = kind == "banner"
        ImageCropDialog(uri, circle = false, outW = if (banner) BANNER_W else AVATAR_W, outH = if (banner) BANNER_H else AVATAR_H,
            title = if (banner) "Position the server banner" else "Position the server icon",
            onDone = { bytes -> crop = null; onUploaded(kind, bytes) }, onCancel = { crop = null }, allowAnimated = true)
    }
    confirmRemove?.let { kind ->
        AdminConfirm(if (kind == "banner") "Remove the banner?" else "Remove the server icon?", if (kind == "banner") "The server header goes back to plain." else "The server shows its initials instead.", "Remove", onConfirm = { onRemove(kind) }, onDismiss = { confirmRemove = null })
    }
    return ed
}

@Composable
private fun MediaAction(label: String, icon: chat.cipherline.nativeapp.design.ClIconData, danger: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(10.dp)).clickable(onClick = onClick).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(12.dp),
    ) {
        ClIcon(icon, 18.dp, if (danger) Cl.Colors.flash else Cl.Colors.muted)
        ClText(label, Cl.Roles.bodyStrong, if (danger) ClTone.Careful else ClTone.Body)
    }
}
