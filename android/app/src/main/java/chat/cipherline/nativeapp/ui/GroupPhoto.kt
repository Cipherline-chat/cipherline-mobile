package chat.cipherline.nativeapp.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Desktop's group photo picker (CreateGroupModal / GroupSettingsModal): the current picture (or the
 * picked one before it is saved), "Set a group photo" through the system picker and the same
 * pan-and-zoom crop as profile pictures. `onPicked` gets the cropped JPEG/PNG bytes; the caller
 * uploads them (encrypted on this device) when the group is saved.
 */
@Composable
fun GroupPhotoPicker(conversationId: String?, title: String, pending: ByteArray?, onPicked: (ByteArray) -> Unit, onRemove: (() -> Unit)? = null, trailing: (@Composable androidx.compose.foundation.layout.RowScope.() -> Unit)? = null) {
    val context = LocalContext.current
    var crop by remember { mutableStateOf<android.net.Uri?>(null) }
    var note by remember { mutableStateOf<String?>(null) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { u ->
        if (u != null) {
            val mime = context.contentResolver.getType(u) ?: ""
            if (mime !in setOf("image/jpeg", "image/png", "image/webp", "image/gif")) note = "Unsupported file type. Use JPG, PNG, WEBP, or GIF." else { note = null; crop = u }
        }
    }
    val preview = remember(pending) { pending?.let { b -> chat.cipherline.nativeapp.core.ImageGuard.decode(b, 2048)?.asImageBitmap() } }
    androidx.compose.foundation.layout.Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        // profile-polish #8: the badge sits outside the circle's clip (it was clipped to a sliver).
        // profile-polish A2: with a removable photo a tap offers Upload new… / Remove (no separate Remove link).
        var menu by remember { mutableStateOf(false) }
        val removable = preview != null && onRemove != null
        AvatarPickerFrame(72.dp, if (removable) "Group photo. Change or remove" else "Set a group photo", { if (removable) menu = true else pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }, surface = Cl.Colors.abyss, badgeSize = 24.dp) {
            ProfileOverflowMenu(menu, { menu = false }, listOf(
                ProfileMenuItem("Upload new…", ClIcons.Upload) { pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
                ProfileMenuItem("Remove photo", ClIcons.Trash, danger = true, divider = true) { onRemove?.invoke() },
            ))
            if (preview != null) Image(preview, null, Modifier.size(72.dp), contentScale = ContentScale.Crop)
            else if (conversationId != null) ClAvatar(conversationId, title, 72.dp)
            else Box(Modifier.size(72.dp).background(Cl.Colors.surface, CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Camera, 24.dp, Cl.Colors.faint) }
        }
        // ui-3 #8 (owner 2026-11-17): no "Add photo" button or caption — the circle (with its camera badge)
        // IS the control; the group name field sits beside it.
        trailing?.invoke(this)
    }
    note?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
    }
    crop?.let { u -> ImageCropDialog(u, circle = true, outW = AVATAR_W, outH = AVATAR_H, title = "Position the group photo", onDone = { b -> crop = null; onPicked(b) }, onCancel = { crop = null }) }
}
