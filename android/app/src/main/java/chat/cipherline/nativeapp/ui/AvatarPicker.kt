package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons

/**
 * The picture picker every "add / change a picture" spot uses (profile-polish #8): the picture,
 * clipped to [shape] inside an optional [ring] of the surrounding colour, and the small camera
 * badge on its lower-right edge. The badge is a SIBLING of the clipped picture, drawn in the
 * frame's own (unclipped) bounds — it used to sit inside the circle's clip and lost its outer
 * half. It straddles the edge like a status dot, with a 2 dp ring of [surface] so it reads on any
 * picture. The whole frame is the tap target (≥ 48 dp at every size it is used at).
 */
@Composable
fun AvatarPickerFrame(
    size: Dp,
    description: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    shape: Shape = CircleShape,
    ring: Dp = 0.dp,
    surface: Color = Cl.Colors.deep,
    enabled: Boolean = true,
    badge: ClIconData? = ClIcons.Camera,
    badgeSize: Dp = 26.dp,
    content: @Composable BoxScope.() -> Unit,
) {
    Box(
        modifier.size(size).semantics { contentDescription = description; role = Role.Button }
            .clickable(enabled = enabled, onClick = onClick),
    ) {
        Box(
            Modifier.fillMaxSize().let { if (ring > 0.dp) it.background(surface, shape).padding(ring) else it }.clip(shape),
            contentAlignment = Alignment.Center, content = content,
        )
        if (badge != null) {
            // On a circle the edge at 45° sits 14.6 % in from the corner: centre the badge there; a rounded
            // square's corner is further in, so it simply tucks into the corner.
            val out = if (shape == CircleShape) (badgeSize / 2 - size * 0.146f).coerceIn(0.dp, 4.dp) else 4.dp
            Box(
                Modifier.align(Alignment.BottomEnd).offset(x = out, y = out)
                    .size(badgeSize).background(Cl.Colors.lume, CircleShape).border(2.dp, surface, CircleShape),
                contentAlignment = Alignment.Center,
            ) { ClIcon(badge, badgeSize * 0.5f, Cl.Colors.onLume) }
        }
    }
}
