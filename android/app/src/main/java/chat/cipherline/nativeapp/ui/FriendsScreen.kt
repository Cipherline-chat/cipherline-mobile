package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import chat.cipherline.nativeapp.design.clAnimateItem
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClOption
import chat.cipherline.nativeapp.design.ClSearchField
import chat.cipherline.nativeapp.design.ClSegmented
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.FriendsFfi
import uniffi.cl_ffi.PersonFfi
import java.time.Instant

// Desktop `components/FriendsPane.tsx` + AddFriendModal + FriendActionDialog: All friends (Online /
// Offline groups with presence), Pending (Incoming with Accept / Decline, Sent with "Waiting"),
// Blocked (Unblock), the header summary and actions, and desktop's copy throughout.

private enum class Tab { All, Activity, Pending, Blocked }

/** utils/userStatusModel.ts `statusDotColor`: the theme's dot colour (Light's darker shades), not Dark's hex everywhere. */
private fun statusColor(s: String) = chat.cipherline.nativeapp.design.clPresenceOf(s).color
private fun statusLabel(s: String) = when (s) { "online" -> "Online"; "away" -> "Idle"; "dnd" -> "Do Not Disturb"; else -> null }

/** utils/friendRequestTiming.ts. */
private const val DAY_MS = 86_400_000L
private fun daysAgo(iso: String?): String? {
    val t = iso?.let { runCatching { Instant.parse(it).toEpochMilli() }.getOrNull() } ?: return null
    val d = maxOf(0L, (System.currentTimeMillis() - t) / DAY_MS)
    return when (d) { 0L -> "today"; 1L -> "yesterday"; else -> "$d days ago" }
}
private fun expiry(iso: String?): String? {
    val t = iso?.let { runCatching { Instant.parse(it).toEpochMilli() }.getOrNull() } ?: return null
    val left = maxOf(0L, Math.ceilDiv(t + 30 * DAY_MS - System.currentTimeMillis(), DAY_MS))
    if (left > 7) return null
    return when (left) { 0L -> "Expires soon"; 1L -> "Expires tomorrow"; else -> "Expires in $left days" }
}

private val Name = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 14.5.sp, lineHeight = 18.sp)
private val Sub = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 12.sp, lineHeight = 15.sp)
private val GroupHead = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 11.sp, lineHeight = 14.sp, letterSpacing = 0.88.sp)

private sealed interface Confirm {
    data class Block(val p: PersonFfi) : Confirm
    data class Unfriend(val p: PersonFfi) : Confirm
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FriendsScreen(sub: String?, bottom: Dp, onOpenChat: (ConversationFfi) -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("FriendsScreen")
    val scope = rememberCoroutineScope()
    var friends by remember { mutableStateOf<FriendsFfi?>(Core.engine.friends()) }
    var error by remember { mutableStateOf(false) }
    var refreshing by remember { mutableStateOf(false) }
    var tab by remember { mutableStateOf(Tab.All) }
    var search by remember { mutableStateOf("") }
    var adding by remember { mutableStateOf(false) }
    // UT-N: "Add a friend" in the New message sheet landed here and needed a second tap.
    val addAsked by ChatNav.addFriend.collectAsState()
    LaunchedEffect(addAsked) { if (addAsked) { ChatNav.addFriend.value = false; adding = true } }
    var menuFor by remember { mutableStateOf<PersonFfi?>(null) }
    var confirm by remember { mutableStateOf<Confirm?>(null) }
    var busy by remember { mutableStateOf(setOf<String>()) }
    var notice by remember { mutableStateOf<String?>(null) }
    var addToGroupFor by remember { mutableStateOf<PersonFfi?>(null) }
    var inviteFor by remember { mutableStateOf<PersonFfi?>(null) }

    fun call(p: PersonFfi) {
        chat.cipherline.nativeapp.calls.CallPermission.then(false) {
            scope.launch {
                runCatching { Core.engine.openDm(p.userId) }
                    .onSuccess { chat.cipherline.nativeapp.calls.CallManager.start(it.id, p.username, video = false) }
                    .onFailure { notice = "Call Failed: ${it.message?.removePrefix("Failed: ")}" }
            }
        }
    }

    fun refresh() {
        scope.launch {
            refreshing = true
            runCatching { Core.engine.refreshFriends() }.onSuccess { friends = it; error = false }.onFailure { error = true }
            refreshing = false
        }
    }
    fun act(id: String, failTitle: String, block: suspend () -> Unit) {
        scope.launch {
            busy = busy + id
            runCatching { block() }.onFailure { notice = "$failTitle: ${it.message?.removePrefix("Failed: ") ?: ""}".trimEnd(':', ' ') }
            friends = Core.engine.friends()
            busy = busy - id
        }
    }
    fun message(p: PersonFfi) {
        scope.launch { runCatching { Core.engine.openDm(p.userId) }.onSuccess(onOpenChat).onFailure { notice = "DM Failed: ${it.message?.removePrefix("Failed: ")}" } }
    }

    // Revalidate on open; friend and presence events re-read the cache.
    LaunchedEffect(Unit) {
        launch { Core.events.collect { if (it is EngineEventFfi.FriendsChanged) friends = withContext(Dispatchers.IO) { Core.engine.friends() } } }
        refresh()
    }

    val f = friends
    val accepted = f?.accepted.orEmpty().sortedBy { it.username.lowercase() }
    val online = accepted.filter { it.status != "offline" }
    val summary = when {
        f == null -> " "
        accepted.isEmpty() -> "No friends yet"
        online.isEmpty() -> "${accepted.size} friend${if (accepted.size != 1) "s" else ""}, nobody online right now"
        else -> "${online.size} online of ${accepted.size} friend${if (accepted.size != 1) "s" else ""}"
    }

    Column(Modifier.fillMaxSize()) {
        // ui-3 #13/#15: the title, summary, refresh and Add Friend live in the home pages' shared bar (HomeTopBar),
        // which stays put while the pager moves; this page only reserves its height, so the divider matches Messages.
        androidx.compose.runtime.SideEffect { FriendsBar.summary = summary; FriendsBar.refreshing = refreshing; FriendsBar.onRefresh = ::refresh; FriendsBar.onAdd = { adding = true } }
        HomeBarSpace()
        val incoming = f?.incoming?.size ?: 0
        val activeCount = rememberFriendActivity()?.activeCount?.toInt() ?: 0
        ClSegmented(
            tab, { tab = it },
            listOf(
                ClOption(Tab.All, "All", count = accepted.size.takeIf { it > 0 }),
                // SOC-079: desktop's Friends activity panel, as a tab on the phone.
                ClOption(Tab.Activity, "Activity", count = activeCount.takeIf { it > 0 }),
                ClOption(Tab.Pending, "Pending", count = (incoming + (f?.outgoing?.size ?: 0)).takeIf { it > 0 }, attention = incoming > 0),
                ClOption(Tab.Blocked, "Blocked", count = f?.blocked?.size?.takeIf { it > 0 }),
            ),
            // ui-3 #15: the same 12 dp under the bar as the Messages / Group chats search row (was 10).
            Modifier.padding(start = 12.dp, end = 12.dp, top = 12.dp, bottom = 10.dp),
        )
        if (tab == Tab.All && accepted.isNotEmpty()) ClSearchField(search, { search = it }, "Search friends", Modifier.padding(start = 12.dp, end = 12.dp, bottom = 8.dp))

        when {
            tab == Tab.Activity && !(f == null && error) -> FriendsActivityList(bottom, friendsLoaded = f != null, onAdd = { adding = true })
            f == null && error -> ClEmptyState("Couldn't load your friends", "We can't reach the server right now. Your friends are fine - we'll keep trying.",
                action = { ClButton("Try again", ::refresh, size = ClButtonSize.Sm, icon = ClIcons.Refresh, enabled = !refreshing) })
            f == null -> ClText("Loading your friends…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(20.dp))
            else -> LazyColumn(contentPadding = PaddingValues(start = 8.dp, end = 8.dp, bottom = bottom)) {
                if (error) item {
                    ClText("Couldn’t refresh your friends - showing the last list we have. Retrying…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(8.dp))
                }
                when (tab) {
                    Tab.All -> allTab(f, accepted, search, onReview = { tab = Tab.Pending }, onAdd = { adding = true }, onClear = { search = "" },
                        onMessage = ::message, onCall = ::call, onProfile = { scope.launch { ProfileCache.prefetch(it.userId, immediate = true) }; ProfileNav.open(it.userId) }, onMore = { menuFor = it; scope.launch { ProfileCache.prefetch(it.userId) } })
                    Tab.Pending -> pendingTab(f, busy, onAdd = { adding = true },
                        onAccept = { p -> act(p.friendTableId, "Accept Failed") { Core.engine.acceptFriend(p.friendTableId) } },
                        onDecline = { p -> act(p.friendTableId, "Request Failed") { Core.engine.removeFriend(p.userId) } })
                    Tab.Blocked -> blockedTab(f, busy, onUnblock = { p -> act(p.userId, "Unblock Failed") { Core.engine.setBlocked(p.userId, false) } })
                    Tab.Activity -> {}
                }
            }
        }
    }

    // usability2 #4: every item sets menuFor = null; ClSheetFor slides the sheet away instead of dropping it.
    chat.cipherline.nativeapp.design.ClSheetFor(menuFor, onDismiss = { menuFor = null }) { p, _ ->
        run {
            Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
                ClText(p.tag, Cl.Roles.sectionLabel, ClTone.Tertiary, modifier = Modifier.padding(start = 8.dp, bottom = 6.dp))
                MenuItem(ClIcons.You, "Profile") { menuFor = null; ProfileNav.open(p.userId) }
                MenuItem(ClIcons.Chat, "Message") { menuFor = null; message(p) }
                MenuItem(ClIcons.PhoneCall, "Call") { menuFor = null; call(p) }
                MenuItem(ClIcons.Group, "Add to Group Chat") { menuFor = null; addToGroupFor = p }
                MenuItem(ClIcons.AddFriend, "Invite to Server") { menuFor = null; inviteFor = p }
                MenuItem(ClIcons.RemoveFriend, "Remove Friend", careful = true) { menuFor = null; confirm = Confirm.Unfriend(p) }
                MenuItem(ClIcons.Block, "Block", careful = true) { menuFor = null; confirm = Confirm.Block(p) }
            }
        }
    }
    confirm?.let { c ->
        val (p, block) = when (c) { is Confirm.Block -> c.p to true; is Confirm.Unfriend -> c.p to false }
        FriendActionDialog(p.tag, block, onDismiss = { confirm = null }) {
            confirm = null
            if (block) act(p.userId, "Block Failed") { Core.engine.setBlocked(p.userId, true) }
            else act(p.userId, "Remove Failed") { Core.engine.removeFriend(p.userId) }
        }
    }
    addToGroupFor?.let { p -> AddToGroupSheet(p.userId, p.username, onDismiss = { addToGroupFor = null }) }
    inviteFor?.let { p -> InviteToServerSheet(p.userId, p.username, onDismiss = { inviteFor = null }) }
    if (adding) AddFriendDialog(onDismiss = { adding = false; refresh() })
    notice?.let { n ->
        val ctx = androidx.compose.ui.platform.LocalContext.current
        LaunchedEffect(n) { chat.cipherline.nativeapp.design.A11y.noticeDelay(ctx, 3000); if (notice == n) notice = null }
        Box(Modifier.fillMaxSize().padding(bottom = bottom), contentAlignment = Alignment.BottomCenter) {
            ClText(n, Cl.Roles.rowSub, modifier = Modifier.swipeAwayNotice({ notice = null }, n).background(Cl.Colors.raise, RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(12.dp)).padding(horizontal = 14.dp, vertical = 10.dp))
        }
    }
}

private fun LazyListScope.group(title: String, count: Int, hint: String? = null) {
    item(key = "g-$title") {
        Row(Modifier.padding(start = 8.dp, end = 8.dp, top = 14.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText(title, GroupHead, ClTone.Tertiary, uppercase = true)
            ClText("$count", Cl.Roles.monoSm, ClTone.Tertiary)
            hint?.let { ClText("· $it", Sub, ClTone.Tertiary, maxLines = 1) }
        }
    }
}

private fun LazyListScope.allTab(
    f: FriendsFfi, accepted: List<PersonFfi>, search: String, onReview: () -> Unit, onAdd: () -> Unit, onClear: () -> Unit,
    onMessage: (PersonFfi) -> Unit, onCall: (PersonFfi) -> Unit, onProfile: (PersonFfi) -> Unit, onMore: (PersonFfi) -> Unit,
) {
    val incoming = f.incoming
    if (incoming.isNotEmpty() && search.isEmpty()) item(key = "callout") {
        val names = incoming.map { it.username }
        val who = when (names.size) {
            1 -> "${names[0]} wants to be friends"
            2 -> "${names[0]} and ${names[1]} want to be friends"
            else -> "${names[0]}, ${names[1]} and ${names.size - 2} more want to be friends"
        }
        Row(
            Modifier.fillMaxWidth().padding(vertical = 6.dp).background(Cl.Colors.lumeTint, RoundedCornerShape(14.dp)).padding(12.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            ClIcon(ClIcons.AddFriend, 17.dp, Cl.Colors.lume)
            Column(Modifier.weight(1f)) {
                ClText(if (incoming.size == 1) "1 friend request" else "${incoming.size} friend requests", Name)
                ClText(who, Sub, ClTone.Secondary, maxLines = 2)
            }
            ClButton("Review", onReview, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
    }
    val shown = accepted.filter { it.username.contains(search, ignoreCase = true) }
    when {
        accepted.isEmpty() -> item {
            ClEmptyState("Your circle is quiet for now", "Add people you trust. Every message is end-to-end encrypted — just you and them.",
                action = { ClButton("Add a Friend", onAdd, size = ClButtonSize.Sm, icon = ClIcons.AddFriend) })
        }
        shown.isEmpty() -> item {
            ClEmptyState("No friends match “$search”", "Search looks at usernames.", action = { ClButton("Clear search", onClear, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) })
        }
        else -> {
            val on = shown.filter { it.status != "offline" }
            val off = shown.filter { it.status == "offline" }
            if (on.isNotEmpty()) { group("Online", on.size); items(on, key = { "a-" + it.friendTableId }) { Box(clAnimateItem()) { FriendRow(it, onMessage, onCall, onProfile, onMore) } } }
            if (off.isNotEmpty()) { group("Offline", off.size); items(off, key = { "a-" + it.friendTableId }) { Box(clAnimateItem()) { FriendRow(it, onMessage, onCall, onProfile, onMore) } } }
        }
    }
}

private fun LazyListScope.pendingTab(f: FriendsFfi, busy: Set<String>, onAdd: () -> Unit, onAccept: (PersonFfi) -> Unit, onDecline: (PersonFfi) -> Unit) {
    if (f.incoming.isNotEmpty()) {
        group("Incoming", f.incoming.size)
        items(f.incoming, key = { "i-" + it.friendTableId }) { p ->
            RequestRow(p, (daysAgo(p.at)?.let { "Sent you a request $it" } ?: "Sent you a friend request"), expiry(p.at)) {
                // Desktop's compact width: the labels collapse to icons (with spoken labels).
                ClButton(null, { onAccept(p) }, variant = ClButtonVariant.Ok, size = ClButtonSize.Sm, icon = ClIcons.Check, iconOnly = true, loading = p.friendTableId in busy, contentDescription = "Accept")
                ClButton(null, { onDecline(p) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Close, iconOnly = true, enabled = p.friendTableId !in busy, contentDescription = "Decline")
            }
        }
    }
    if (f.outgoing.isNotEmpty()) {
        group("Sent", f.outgoing.size, "Requests expire after 30 days")
        items(f.outgoing, key = { "o-" + it.friendTableId }) { p ->
            RequestRow(p, daysAgo(p.at)?.let { "Request sent $it" } ?: "Waiting for a reply", expiry(p.at)) {
                Row(Modifier.semantics { contentDescription = "Waiting for a reply" }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    ClIcon(ClIcons.Clock, 13.dp, Cl.Colors.faint)
                    ClText("Waiting", Sub, ClTone.Tertiary)
                }
            }
        }
    }
    if (f.incoming.isEmpty() && f.outgoing.isEmpty()) item {
        ClEmptyState("No pending requests", "Requests you send or receive wait here for up to 30 days.",
            action = { ClButton("Add Friend", onAdd, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.AddFriend) })
    }
}

private fun LazyListScope.blockedTab(f: FriendsFfi, busy: Set<String>, onUnblock: (PersonFfi) -> Unit) {
    if (f.blocked.isEmpty()) {
        item { ClEmptyState("You haven't blocked anyone", "Blocked people can't message you or send you friend requests, and they aren't told.") }
        return
    }
    group("Blocked", f.blocked.size, "They can't message you or send you requests")
    items(f.blocked, key = { "b-" + it.friendTableId }) { p ->
        RequestRow(p, daysAgo(p.at)?.let { "Blocked $it" } ?: "Blocked", null, dim = true) {
            ClButton("Unblock", { onUnblock(p) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, loading = p.userId in busy)
        }
    }
}

@Composable
private fun PresenceAvatar(p: PersonFfi, showStatus: Boolean, dim: Boolean = false) {
    Box(Modifier.size(40.dp)) {
        Box(Modifier.size(40.dp).then(if (dim) Modifier.background(Color.Transparent) else Modifier)) { ClAvatar(p.userId, p.username, 40.dp) }
        // avatar-rings: a list, so it follows ClPresenceStyle (default NoRings): no backing ring, nothing for offline.
        val style = chat.cipherline.nativeapp.design.LocalPresenceStyle.current
        if (showStatus && (p.status != "offline" || style.showOffline)) {
            // Desktop MobileStatusGlyph on mobile: the round ring becomes a pill around the taller phone.
            val mobile = p.onMobile && p.status != "offline"
            val g = chat.cipherline.nativeapp.design.ClMobileGlyphGeometry.of(10f)
            Box(
                Modifier.align(Alignment.BottomEnd).offset(2.dp, 2.dp)
                    .size(if (mobile) (g.w + 6).dp else 16.dp, if (mobile) (g.h + 6).dp else 16.dp)
                    .then(if (style.halo) Modifier.background(Cl.Colors.abyss, androidx.compose.foundation.shape.RoundedCornerShape(50)) else Modifier),
                contentAlignment = Alignment.Center,
            ) {
                if (mobile) chat.cipherline.nativeapp.design.ClMobileGlyph(presenceOfStatus(p.status), 10.dp)
                else chat.cipherline.nativeapp.design.ClStatusDot(presenceOfStatus(p.status), 10.dp, backing = Cl.Colors.abyss)
            }
        }
        if (dim) Box(Modifier.align(Alignment.BottomEnd).offset(2.dp, 2.dp).size(16.dp).background(Cl.Colors.abyss, CircleShape), contentAlignment = Alignment.Center) {
            ClIcon(ClIcons.Block, 10.dp, Cl.Colors.flash, strokeWidth = 2.5f)
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun FriendRow(p: PersonFfi, onMessage: (PersonFfi) -> Unit, onCall: (PersonFfi) -> Unit, onProfile: (PersonFfi) -> Unit, onMore: (PersonFfi) -> Unit) {
    val quiet = when {
        p.status == "offline" -> null
        p.onMobile -> "On mobile"
        else -> statusLabel(p.status)
    }
    // A "My Emojis" status draws its image (SOC-064); the raw `cl:p_…` reference is never shown.
    // Desktop StatusLine: a custom status wins; else the game (controller mark); else listening/watching (platform mark).
    val hasCustom = !p.customEmoji.isNullOrBlank() || !p.customText.isNullOrBlank()
    val playing = p.game?.takeIf { !hasCustom && !p.onMobile && p.status != "offline" }
    val heard = FriendActivity.observe(p.userId)?.takeIf { !hasCustom && playing == null && p.status != "offline" }
    val fallbackLine = playing?.let { "Playing $it" } ?: heard?.line ?: quiet
    val line = StatusEmoji.plain(p.customEmoji, p.customText) ?: fallbackLine
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp))
            .combinedClickable(onClick = { onMore(p) }, onLongClick = { onMore(p) })
            .semantics(mergeDescendants = true) { contentDescription = listOfNotNull(p.tag, line).joinToString(", ") }
            .padding(horizontal = 10.dp, vertical = 8.dp)
            .then(if (p.status == "offline") Modifier.background(Color.Transparent) else Modifier),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // No clip here: a decoration (desktop shows it on this row) draws outside the avatar's circle.
        Box(Modifier.clickable(interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }, indication = null, onClickLabel = "Open profile") { onProfile(p) }) { PresenceAvatar(p, showStatus = true) }
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClText(p.username, Name, color = if (p.status == "offline") Cl.Colors.muted else Cl.Colors.text, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                // SOC-035 (desktop `ProfileBadgeRow size="sm"` on the friend row).
                FriendBadgeRow(p.badges)
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                if (playing != null) ControllerGlyph(12.dp, Cl.Colors.faint)
                else heard?.let { h -> ActivitySourceIcon(h.kind, h.source, 11.dp, Cl.Colors.faint) }
                StatusLine(p.customEmoji, p.customText, fallbackLine, 14.dp) { ClText(it, Sub, ClTone.Tertiary, maxLines = 1) }
            }
        }
        // usertest3: on a narrow phone / large font the three buttons left the NAME as "ut3…";
        // Call is also in the row's menu, so it steps aside there.
        val narrow = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp / androidx.compose.ui.platform.LocalDensity.current.fontScale < 330f
        Row(horizontalArrangement = Arrangement.spacedBy(0.dp)) {
            RowAction(ClIcons.Chat, "Message") { onMessage(p) }
            if (!narrow) RowAction(ClIcons.PhoneCall, "Call") { onCall(p) }
            RowAction(ClIcons.MoreVertical, "More") { onMore(p) }
        }
    }
}

@Composable
private fun RowAction(icon: ClIconData, label: String, onClick: () -> Unit) {
    // usertest3: a 48 dp target around the 38 dp disc (was 38: under the touch-target minimum).
    Box(
        Modifier.size(48.dp).clip(CircleShape).semantics { contentDescription = label }.clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { Box(Modifier.size(38.dp).background(Cl.Colors.surface, CircleShape), contentAlignment = Alignment.Center) { ClIcon(icon, 16.dp, Cl.Colors.muted) } }
}

@Composable
private fun RequestRow(p: PersonFfi, subtitle: String, expiry: String?, dim: Boolean = false, actions: @Composable () -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        PresenceAvatar(p, showStatus = false, dim = dim)
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                ClText(p.username, Name, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                if (p.tag != p.username) ClText("#" + p.tag.substringAfterLast('#'), Sub, ClTone.Tertiary)
            }
            ClText(subtitle, Sub, ClTone.Tertiary, maxLines = 1)
            expiry?.let {
                Row(Modifier.padding(top = 2.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                    ClIcon(ClIcons.Clock, 11.dp, Cl.Colors.glow)
                    ClText(it, Sub.copy(fontSize = 11.sp), ClTone.Warm)
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) { actions() }
    }
}

@Composable
private fun MenuItem(icon: ClIconData, label: String, careful: Boolean = false, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = Cl.Geometry.ActionItem.minHeight.dp).clickable(onClick = onClick).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        ClIcon(icon, 20.dp, if (careful) Cl.Colors.flash else Cl.Colors.muted)
        ClText(label, Cl.Roles.actionItem, if (careful) ClTone.Careful else ClTone.Body)
    }
}

/** Desktop FriendActionDialog: title, subtitle, three consequences, hint; Cancel before the danger button. */
@Composable
internal fun FriendActionDialog(name: String, block: Boolean, onDismiss: () -> Unit, onConfirm: () -> Unit) {
    val title = if (block) "Block $name?" else "Remove $name as a friend?"
    val subtitle = if (block) "They are removed from your friends and cut off from you." else "They stay in your chat history, but you stop being friends."
    val lines = if (block) listOf(
        ClIcons.RemoveFriend to "Removed from your friends",
        ClIcons.Block to "Can’t message you or send friend requests, even in shared groups",
        ClIcons.Hide to "They aren’t notified that you blocked them",
    ) else listOf(
        ClIcons.RemoveFriend to "Removed from your friends list",
        ClIcons.Block to "You’ll no longer be able to send messages",
        ClIcons.Clock to "Your chat history stays visible",
    )
    Dialog(onDismissRequest = onDismiss) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(title, Cl.Roles.modalTitle)
            ClText(subtitle, Cl.Roles.body, ClTone.Secondary)
            lines.forEach { (icon, text) ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClIcon(icon, 15.dp, Cl.Colors.muted)
                    ClText(text, Cl.Roles.bodySm, ClTone.Body)
                }
            }
            ClText(if (block) "Unblock in Friends → Blocked" else "You can send a new request later", Cl.Roles.caption, ClTone.Tertiary)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost)
                ClButton(if (block) "Block" else "Remove", onConfirm, variant = ClButtonVariant.Danger)
            }
        }
    }
}

/** Desktop AddFriendModal: "Their tag", Username#1234, desktop's errors, success then close. */
@Composable
private fun AddFriendDialog(onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var tag by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var success by remember { mutableStateOf<String?>(null) }
    var selfTries by remember { mutableStateOf(0) }
    fun send() {
        val input = tag.trim()
        scope.launch {
            // Your own tag is never sent (desktop AddFriendModal): the error slot says so, and the full-screen moment is the joke.
            val own = Regex("^(.+)#(\\d{1,4})$").find(input)
            if (own != null) {
                val me = runCatching { Core.engine.profile(Core.me ?: "") }.getOrNull()
                if (me != null && me.username == own.groupValues[1] && me.discriminator?.toInt() == own.groupValues[2].toInt()) {
                    val lines = uniffi.cl_ffi.eggPool("self_friend")
                    error = lines.getOrNull(selfTries++ % maxOf(1, lines.size)) ?: "That’s your own tag. Request not sent."
                    Moments.request("self-friend")
                    return@launch
                }
            }
            sending = true; error = null
            runCatching { Core.engine.sendFriendRequest(input) }
                .onSuccess { success = "Friend request sent to $input!"; tag = ""; delay(1500); onDismiss() }
                .onFailure { error = it.message?.removePrefix("Failed: ")?.ifBlank { null } ?: "Failed to send friend request" }
            sending = false
        }
    }
    Dialog(onDismissRequest = onDismiss) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.widthIn(max = 440.dp).background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClIcon(if (success != null) ClIcons.Success else ClIcons.AddFriend, 19.dp, if (success != null) Cl.Colors.ok else Cl.Colors.lume)
                Column {
                    ClText("Add a friend", Cl.Roles.modalTitle)
                    ClText("Send a request using their full tag.", Cl.Roles.bodySm, ClTone.Secondary)
                }
            }
            ClInput(tag, { tag = it; error = null }, label = "Their tag", placeholder = "Username#1234", note = "Looks like Username#1234", enabled = !sending && success == null)
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            success?.let { ClText(it, Cl.Roles.bodySm, ClTone.Ok) }
            // UT-N: on a phone-width card the note squeezed into three lines beside the buttons.
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                ClIcon(ClIcons.Bell, 13.dp, Cl.Colors.faint)
                ClText("They’ll be notified", Cl.Roles.caption, ClTone.Tertiary)
            }
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.End) {
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !sending)
                ClButton("Send request", ::send, size = ClButtonSize.Sm, enabled = !sending && tag.isNotBlank() && success == null, loading = sending, modifier = Modifier.padding(start = 8.dp))
            }
        }
    }
}

