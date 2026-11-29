package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone

// ── The home pages' ONE top bar (ui-3 #13 / #15, owner 2026-11-17) ───────────────────────────
//
// Messages, Group chats and Friends share a single bar that does NOT slide with the pager: only the
// title (and its subtitle) cross-fades with the swipe, tied to the pager's position; the owner's
// avatar (Settings) stays put, and Friends' own actions (refresh, Add Friend) fade in with its title.
// The pages draw [HomeBarSpace] where their bar used to be, so the divider under the bar sits at
// exactly the same height on all three (#15 — Friends' two-line subtitle used to push it down).
// Going to Servers (which has its own masthead) the bar leaves with the Messages page.

/** The bar's fixed height under the status bar (= ClTopBar with the 48 dp avatar: 48 + 4 + 6, padding inside). */
private val BAR_H = 58.dp

/** Friends' header state, published by FriendsScreen for the shared bar. */
object FriendsBar {
    var summary by mutableStateOf(" ")
    var refreshing by mutableStateOf(false)
    var onRefresh: () -> Unit = {}
    var onAdd: () -> Unit = {}
}

/** What a home page draws in place of its own top bar: the same height as [HomeTopBar], then its divider line's space. */
@Composable
fun HomeBarSpace() {
    Column(Modifier.fillMaxWidth()) {
        Spacer(Modifier.statusBarsPadding().height(BAR_H))
        Spacer(Modifier.height(1.dp))
    }
}

/**
 * [pos]: the pager's position (currentPage + offset fraction), read in the draw phase only. [titles]:
 * page index → title; [sub]: the connection line (shown on every page while it is set).
 */
@Composable
fun HomeTopBar(pos: () -> Float, titles: Map<Int, String>, friendsIndex: Int, sub: String?, onSettings: () -> Unit, modifier: Modifier = Modifier) {
    chat.cipherline.nativeapp.core.RecompProbe("HomeTopBar")
    val first = titles.keys.minOrNull() ?: return
    val settled by remember { derivedStateOf { kotlin.math.round(pos()).toInt() } }
    val nearFriends = settled == friendsIndex
    var actionsW by remember { mutableIntStateOf(0) }
    val density = LocalDensity.current
    Column(
        modifier.fillMaxWidth()
            // Leaving for a page without this bar (Servers, before the first titled page): it goes with its page.
            .graphicsLayer { val p = pos(); translationX = if (p < first) (first - p) * size.width else 0f }
            .background(Cl.Colors.abyss),
    ) {
        Row(
            Modifier.statusBarsPadding().fillMaxWidth().height(BAR_H).padding(start = 6.dp, end = 8.dp, top = 4.dp, bottom = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                titles.forEach { (i, t) ->
                    val isFriends = i == friendsIndex
                    val subtitle = sub ?: if (isFriends) FriendsBar.summary.takeIf { it.isNotBlank() } else null
                    Column(
                        Modifier.fillMaxWidth().padding(start = 8.dp, end = if (isFriends) with(density) { actionsW.toDp() } + 8.dp else 0.dp)
                            .graphicsLayer { alpha = (1f - kotlin.math.abs(pos() - i)).coerceIn(0f, 1f) }
                            // Only the settled page's title is announced.
                            .then(if (settled == i) Modifier.semantics { heading() } else Modifier),
                    ) {
                        ClText(t, Cl.Roles.topBarTitle, ClTone.Body, maxLines = 1)
                        if (subtitle != null) ClText(subtitle, Cl.Roles.spaceSub, ClTone.Tertiary, maxLines = 1)
                    }
                }
                // Friends' actions fade in with its title; they take touches only while Friends is the page.
                Row(
                    Modifier.align(Alignment.CenterEnd).onSizeChanged { actionsW = it.width }
                        .graphicsLayer { alpha = (1f - kotlin.math.abs(pos() - friendsIndex)).coerceIn(0f, 1f) },
                    horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (nearFriends) {
                        ClButton(null, { FriendsBar.onRefresh() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Refresh, iconOnly = true, enabled = !FriendsBar.refreshing, contentDescription = "Refresh")
                        // usertest3: icon-only on a narrow phone / large font.
                        val narrowHead = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp / density.fontScale < 330f
                        if (narrowHead) ClButton(null, { FriendsBar.onAdd() }, size = ClButtonSize.Sm, icon = ClIcons.AddFriend, iconOnly = true, contentDescription = "Add Friend")
                        else ClButton("Add Friend", { FriendsBar.onAdd() }, size = ClButtonSize.Sm, icon = ClIcons.AddFriend)
                    }
                }
            }
            SettingsAvatarButton(onSettings)
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
    }
}
