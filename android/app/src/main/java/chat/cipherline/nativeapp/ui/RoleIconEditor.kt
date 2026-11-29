package chat.cipherline.nativeapp.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.AdminRoleFfi

/** Pure wording for the editor: the same strings on both phones (desktop `RoleIconPicker`). */
internal object RoleIconText {
    const val HELP = "Shown next to member names in the member list and on profiles. Members show the icon of their highest role that has one."
    const val FOOTER = "PNG, JPEG, WebP or GIF up to 5 MB, cropped to a square. Free on every server."
    const val CUSTOM_EMOJI = "Pick a standard emoji, or upload an image for a custom icon."
}

/**
 * Server settings > Roles > a role: "Role icon" (desktop `RoleIconPicker`): a preview well, Upload image (the app's image
 * positioning step, then the core encrypts + uploads), Choose emoji (the emoji picker; standard emoji only), Remove (only
 * with an icon). The server enforces MANAGE_ROLES and the role hierarchy; [enabled] only mirrors it. A failure shows the
 * core's own wording (never the server's text), also on a server that has no role icons yet.
 */
@Composable
internal fun RoleIconGroup(serverId: String, role: AdminRoleFfi, enabled: Boolean) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var busy by remember(role.roleId) { mutableStateOf<String?>(null) }
    var error by remember(role.roleId) { mutableStateOf<String?>(null) }
    var crop by remember(role.roleId) { mutableStateOf<android.net.Uri?>(null) }
    var emojiPicker by remember(role.roleId) { mutableStateOf(false) }
    var confirmRemove by remember(role.roleId) { mutableStateOf(false) }
    val icon = role.icon
    val can = enabled && busy == null

    fun run(what: String, block: suspend () -> Unit) {
        scope.launch {
            error = null; busy = what
            runCatching { withContext(Dispatchers.IO) { block() } }.onFailure { error = it.message?.removePrefix("Failed: ") ?: "Could not update the role icon. Check your connection and try again." }
            busy = null
        }
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { u ->
        if (u != null) { val bad = imagePickProblem(context, u); if (bad != null) error = bad else { error = null; crop = u } }
    }

    FlowGroup("Role icon", footer = RoleIconText.FOOTER) {
        Column(Modifier.fillMaxWidth().padding(14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                Box(Modifier.size(56.dp).background(Cl.Colors.surface, RoundedCornerShape(16.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(16.dp)), contentAlignment = Alignment.Center) {
                    when {
                        busy == "upload" -> ClText("Uploading…", Cl.Roles.caption, ClTone.Tertiary)
                        icon != null -> RoleIconBadge(serverId, icon, 32.dp)
                        else -> ClText("None", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.semantics { contentDescription = "No role icon" })
                    }
                }
                ClText(RoleIconText.HELP, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.weight(1f))
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                ClButton("Upload image", { pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }, icon = ClIcons.Upload, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = can, loading = busy == "upload")
                ClButton("Choose emoji", { emojiPicker = true }, icon = ClIcons.Smile, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = can, loading = busy == "emoji")
                if (icon != null) ClButton("Remove", { confirmRemove = true }, icon = ClIcons.Close, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = can, loading = busy == "remove")
            }
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.semantics { contentDescription = "Role icon error: $it" }) }
        }
    }
    crop?.let { uri ->
        ImageCropDialog(uri, circle = false, outW = 256, outH = 256, title = "Position the role icon", allowAnimated = true,
            onDone = { bytes -> crop = null; run("upload") { Core.engine.setRoleIconImage(serverId, role.roleId, bytes, imageMimeOf(bytes)) } }, onCancel = { crop = null })
    }
    if (emojiPicker) EmojiPickerSheet(serverId = null, onDismiss = { emojiPicker = false }, allowGifs = false) { _, v ->
        emojiPicker = false
        // Unicode only: a custom / personal emoji is not a role icon (desktop: "upload the image instead").
        if (v.startsWith("<:")) error = RoleIconText.CUSTOM_EMOJI else run("emoji") { Core.engine.setRoleIconEmoji(serverId, role.roleId, v) }
    }
    if (confirmRemove) AdminConfirm("Remove the role icon?", "Members show the icon of their next role that has one, or none.", "Remove", onConfirm = { confirmRemove = false; run("remove") { Core.engine.clearRoleIcon(serverId, role.roleId) } }, onDismiss = { confirmRemove = false })
}
