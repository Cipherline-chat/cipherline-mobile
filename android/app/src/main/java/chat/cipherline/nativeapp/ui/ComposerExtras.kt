package chat.cipherline.nativeapp.ui

import android.content.Context
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.content.MediaType
import androidx.compose.foundation.content.ReceiveContentListener
import androidx.compose.foundation.content.TransferableContent
import androidx.compose.foundation.content.contentReceiver
import androidx.compose.foundation.content.hasMediaType
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import java.io.File

/** Paperclip menu: desktop has one "Attach File"; a phone adds the camera. A bottom sheet, like every other menu here. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun AttachMenu(onFiles: () -> Unit, onCamera: () -> Unit, onDismiss: () -> Unit, onPasteImage: (() -> Unit)? = null, onMedia: (() -> Unit)? = null) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().androidx_navPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText("Attach", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 8.dp, bottom = 4.dp))
            // usertest3: photos come from the system photo picker (what a phone user expects, no storage
            // permission); "Photo or file" used to open the Files app on Downloads/Documents.
            if (onMedia != null) ClButton("Photo or video", { onDismiss(); onMedia() }, variant = ClButtonVariant.Ghost, icon = ClIcons.Image, modifier = Modifier.fillMaxWidth())
            ClButton(if (onMedia != null) "File" else "Photo or file", { onDismiss(); onFiles() }, variant = ClButtonVariant.Ghost, icon = ClIcons.Attach, modifier = Modifier.fillMaxWidth())
            ClButton("Take photo", { onDismiss(); onCamera() }, variant = ClButtonVariant.Ghost, icon = ClIcons.Camera, modifier = Modifier.fillMaxWidth())
            if (onPasteImage != null) ClButton("Paste image from clipboard", { onDismiss(); onPasteImage() }, variant = ClButtonVariant.Ghost, icon = ClIcons.Copy, modifier = Modifier.fillMaxWidth())
        }
    }
}

private fun Modifier.androidx_navPadding(): Modifier = this.then(Modifier.navigationBarsPadding())

/**
 * Pasting (or a keyboard inserting) an image into the composer stages it like a picked file
 * (desktop `handlePaste`). The bytes are copied into the app cache at once: the granted read
 * permission only lasts for the callback.
 */
@OptIn(ExperimentalFoundationApi::class)
fun Modifier.pasteImages(context: Context, onFiles: (List<Uri>) -> Unit): Modifier = contentReceiver(object : ReceiveContentListener {
    override fun onReceive(transferableContent: TransferableContent): TransferableContent? {
        if (!transferableContent.hasMediaType(MediaType.Image)) return transferableContent
        val out = copyClipImages(context, transferableContent.clipEntry.clipData)
        if (out.isNotEmpty()) onFiles(out)
        return null
    }
})

/**
 * Copy the image items of a clip into the app cache (the read grant is short-lived); returns app-owned Uris.
 * Security review A-02: a clip is whatever the app in front put there, so it gets the same intake as the share sheet: `content://` only
 * (never `file://`, never this app's own authority), the descriptor it opens must not be one of this app's private files (staging
 * folders are NOT exempt), the type must be an image (no default), and the REAL bytes are capped per image and per paste.
 */
fun copyClipImages(context: Context, clip: android.content.ClipData): List<Uri> {
    val out = ArrayList<Uri>()
    val dir = SharePolicy.pastedDir(context).apply { mkdirs() }
    var total = 0L
    for (i in 0 until minOf(clip.itemCount, SharePolicy.MAX_PASTE_COUNT)) {
        val src = clip.getItemAt(i).uri ?: continue
        if (!SharePolicy.acceptable(src.scheme, src.authority, context.packageName)) continue
        val mime = runCatching { context.contentResolver.getType(src) }.getOrNull() ?: continue
        if (!mime.startsWith("image/")) continue
        val ext = android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(mime) ?: "png"
        val f = File(dir, "pasted-${System.currentTimeMillis()}-$i.$ext")
        val n = runCatching {
            context.contentResolver.openFileDescriptor(src, "r")?.use { pfd ->
                if (SharePolicy.opensPrivateFile(context, pfd, exemptStaging = false)) return@use -1L
                java.io.FileInputStream(pfd.fileDescriptor).use { ins -> f.outputStream().use { SharePolicy.copyCapped(ins, it, minOf(SharePolicy.MAX_PASTE_BYTES, SharePolicy.MAX_PASTE_TOTAL - total)) } }
            } ?: -1L
        }.getOrDefault(-1L)
        if (n <= 0) { f.delete(); continue }
        total += n
        out += FileProvider.getUriForFile(context, "${context.packageName}.files", f)
    }
    return out
}

/**
 * Whether the clipboard holds an image. The composer is a Compose text field: it cannot advertise
 * image types to the keyboard (Gboard says "does not support pasting here") and the text-selection
 * menu offers Paste for text only, so the paperclip sheet carries a "Paste image" row instead.
 */
fun clipboardHasImage(context: Context): Boolean =
    runCatching { (context.getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager).primaryClipDescription?.hasMimeType("image/*") == true }.getOrDefault(false)

fun clipboardImages(context: Context): List<Uri> =
    runCatching { (context.getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager).primaryClip?.let { copyClipImages(context, it) } ?: emptyList() }.getOrDefault(emptyList())
