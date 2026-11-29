package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.HorizontalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClHere
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * A round 48 dp button floating over the profile banner (profile-polish #2 / #6): Close at the
 * start, Share (own profile) or More (⋮, someone else's) at the end. A near-opaque 40 dp disc so
 * it reads over any banner picture and over text once the page scrolls under it.
 */
@Composable
fun ProfileBarButton(icon: ClIconData, label: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier.size(48.dp).clip(CircleShape).semantics { contentDescription = label; role = Role.Button }.clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(40.dp).background(ClHere.Colors.abyss.copy(alpha = 0.82f), CircleShape).border(1.dp, Color.White.copy(alpha = 0.12f), CircleShape), contentAlignment = Alignment.Center) {
            ClIcon(icon, 18.dp, Color.White)
        }
    }
}

/** One entry of the profile's ⋮ menu; [divider] draws a separator ABOVE it. */
class ProfileMenuItem(val label: String, val icon: ClIconData, val danger: Boolean = false, val divider: Boolean = false, val onClick: () -> Unit)

/**
 * The profile's ⋮ menu (desktop ProfileModal `openMenu`): an anchored DROPDOWN under the button,
 * not a sheet. Rows are 48 dp; destructive rows are last, in the danger colour, behind a divider.
 */
@Composable
fun ProfileOverflowMenu(expanded: Boolean, onDismiss: () -> Unit, items: List<ProfileMenuItem>) {
    val shape = RoundedCornerShape(14.dp)
    DropdownMenu(
        expanded = expanded, onDismissRequest = onDismiss,
        offset = DpOffset((-6).dp, 0.dp),
        shape = shape, containerColor = ClHere.Colors.deep, tonalElevation = 0.dp, shadowElevation = 12.dp,
        border = BorderStroke(1.dp, ClHere.Colors.border),
        modifier = Modifier.widthIn(min = 220.dp),
    ) {
        items.forEach { it ->
            if (it.divider) HorizontalDivider(Modifier.padding(vertical = 4.dp), thickness = 1.dp, color = ClHere.Colors.border)
            val tint = if (it.danger) ClHere.Colors.flash else ClHere.Colors.text
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).semantics { role = Role.Button }
                    .clickable { onDismiss(); it.onClick() }.padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                ClIcon(it.icon, 18.dp, if (it.danger) ClHere.Colors.flash else ClHere.Colors.muted)
                ClText(it.label, Cl.Roles.body, color = tint, maxLines = 1)
            }
        }
    }
}

/**
 * Someone's picture, full size (desktop ProfileModal's avatar ImageLightbox): the house immersive
 * viewer — opaque stage, pinch / double-tap zoom, swipe down to close. The picture alone, as on
 * desktop (the decoration is a frame on the card, not part of the image); an animated picture plays.
 */
@Composable
fun AvatarViewer(userId: String, name: String, still: ImageBitmap?, onClose: () -> Unit) {
    var big by remember(userId) { mutableStateOf(still) }
    val key = "avatarview:$userId"
    LaunchedEffect(userId) {
        val bytes = withContext(Dispatchers.IO) { runCatching { Core.engine.avatar(userId, true) }.getOrNull() } ?: return@LaunchedEffect
        chat.cipherline.nativeapp.design.AnimatedMedia.offer(key, bytes)
        withContext(Dispatchers.Default) {
            (chat.cipherline.nativeapp.core.ImageGuard.decode(bytes, 2048)
                ?: chat.cipherline.nativeapp.design.AnimatedMedia.firstFrame(bytes, 2048))?.asImageBitmap()
        }?.let { big = it }
    }
    val b = big
    val aspect = b?.let { it.width.toFloat() / it.height.coerceAtLeast(1) } ?: 1f
    ImmersiveViewer(onClose = onClose, title = name, aspect = aspect, actions = {}) { t ->
        Box(Modifier.fillMaxWidth().aspectRatio(aspect).graphicsLayer { scaleX = t.scale; scaleY = t.scale; translationX = t.pan.x; translationY = t.pan.y }) {
            chat.cipherline.nativeapp.design.ClAnimatedPicture(key, b, Modifier.fillMaxWidth().aspectRatio(aspect), contentDescription = "$name's profile picture", priority = true)
        }
    }
}

/** A short-lived "Copied" style note for actions that have no other feedback. */
internal fun copyText(ctx: android.content.Context, label: String, text: String) {
    (ctx.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager).setPrimaryClip(android.content.ClipData.newPlainText(label, text))
}
