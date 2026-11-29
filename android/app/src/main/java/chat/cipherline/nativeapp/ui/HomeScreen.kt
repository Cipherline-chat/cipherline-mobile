package chat.cipherline.nativeapp.ui

import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.ui.focus.focusProperties
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.verticalScroll
import androidx.compose.animation.core.animateFloat
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import androidx.compose.foundation.interaction.collectIsDraggedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.filter
import chat.cipherline.nativeapp.design.clAnimateItem
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerDefaults
import androidx.compose.foundation.pager.PagerState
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
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClListRow
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.LocalAxisGate
import chat.cipherline.nativeapp.design.RegisterTaker
import chat.cipherline.nativeapp.design.LocalPageVisible
import chat.cipherline.nativeapp.design.pagerTakeover
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.derivedStateOf
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.NavPages
import chat.cipherline.nativeapp.design.NavPill
import chat.cipherline.nativeapp.design.PILL_HEIGHT_DP
import chat.cipherline.nativeapp.design.easing
import dev.chrisbanes.haze.HazeState
import dev.chrisbanes.haze.hazeSource
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.EngineEventFfi

/** The four pages, in the pill's order (generated from the mobile app's `pages.ts`). */
val HOME_DEFAULT_PAGE = NavPages.indexOfFirst { it.id == chat.cipherline.nativeapp.design.NAV_DEFAULT_PAGE }

/**
 * Home: a horizontal pager over Servers · Messages · Group chats · Friends with the nav pill
 * floating over it (the mobile app's shell). The pager commits past halfway or on a flick —
 * the same rule as the pill's pop, so bubble and page change together.
 */
@OptIn(ExperimentalFoundationApi::class, kotlinx.coroutines.FlowPreview::class)
@Composable
fun HomeScreen(pager: PagerState, onOpenChannel: (uniffi.cl_ffi.ServerFfi, uniffi.cl_ffi.ChannelFfi) -> Unit = { _, _ -> }, onOpenSettings: () -> Unit = {}, onOpen: (ConversationFfi) -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("HomeScreen")
    val reduce = LocalReduceMotion.current
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    val haze = remember { HazeState() }
    // speed round: the first frame's list and friends come from the launch prefetch (memory, read on a worker while the activity was starting), not from
    // core calls in `remember {}` on the main thread. A miss (the worker was not done, a different account) falls back to the worker read below.
    val seed = remember { chat.cipherline.nativeapp.core.LaunchPrefetch.takeHome() }
    var list by remember { mutableStateOf(seed?.conversations ?: emptyList<ConversationFfi>()) }
    var friends by remember { mutableStateOf(seed?.friends) }
    var typing by remember { mutableStateOf(emptySet<String>()) }
    remember { chat.cipherline.nativeapp.core.PerfMarks.launch("home first composition rows=${list.size}") }
    LaunchedEffect(list.isNotEmpty()) { if (list.isNotEmpty()) { androidx.compose.runtime.withFrameNanos { }; chat.cipherline.nativeapp.core.PerfMarks.launch("home first frame with rows=${list.size}") } }
    // Bumped when a chat's notification level changes, so rows re-read it.
    var modeTick by remember { mutableStateOf(0) }
    val conn by Core.connection.collectAsState()
    // Busy accounts get several events a second; reloading + re-sorting per event made rows overlap
    // and blink mid-glide (ut-daily). Reload at most ~3x/s, always ending on the latest state.
    var dirty by remember { mutableStateOf(0) }
    var animateMoves by remember { mutableStateOf(true) }
    // perf-1: while a pushed page (an open chat) fully covers Home, nothing here is on screen: incoming messages used to re-read and
    // re-sort the whole conversation list under the chat (~3x/s); now it waits and refreshes once when Home is uncovered again.
    val coverState = LocalPageVisible.current
    // smooth-android: "uncovered" is true from the FIRST frame of a swipe-back / pop, so this reload (and the re-sort + recomposition of both
    // lists it caused) landed in the middle of the slide, on every swipe out of a chat. It now waits until nothing is stacked over Home any
    // more (the page has finished sliding away), and an unchanged list is not handed to the screen again.
    val settledState = chat.cipherline.nativeapp.design.LocalPageSettled.current
    LaunchedEffect(Unit) {
        // BATTERY: `Flow.sample(350)` runs a 350 ms ticker for as long as it is collected (~3 main-thread wake-ups a second for the life of
        // Home, idle or backgrounded, measured). conflate() + a trailing delay keeps the same "at most ~3 reloads a second, always ending
        // on the latest state" with ZERO wake-ups while nothing is dirty.
        androidx.compose.runtime.snapshotFlow { if (coverState?.value != false && settledState?.value != false) dirty else -1 }.conflate().filter { it >= 0 }.collect {
            val next = withContext(Dispatchers.IO) { Core.engine.conversations() }
            if (next != list) {
                // A big reshuffle (a first sync landing hundreds of messages) must not glide 20 rows over each
                // other: only a small move (a chat jumping to the top) animates.
                val prev = list.map { it.id }
                animateMoves = next.indices.count { prev.getOrNull(it) != next[it].id } <= 4
                list = next
            }
            kotlinx.coroutines.delay(350)
        }
    }
    LaunchedEffect(Unit) {
        // Collector first (see ServersScreen): an event landing while the first load runs must not be lost.
        launch {
            Core.events.collect { e ->
                when (e) {
                    is EngineEventFfi.ConversationsChanged, is EngineEventFfi.MessagesChanged -> {
                        dirty++
                        if (e is EngineEventFfi.ConversationsChanged) chat.cipherline.nativeapp.core.Avatars.refreshGroupsSoon()   // perf-1: coalesced (<= 1 request / 5 s)
                    }
                    is EngineEventFfi.FriendsChanged -> { friends = withContext(Dispatchers.IO) { Core.engine.friends() }; AvatarDecorStore.refreshFriends() }
                    is EngineEventFfi.Live -> onLive(e.name, e.dataJson)
                    is EngineEventFfi.Typing -> typing = withContext(Dispatchers.IO) { list.filter { Core.engine.typingLabel(it.id) != null }.map { it.id }.toSet() }
                    else -> {}
                }
            }
        }
        if (seed == null) { list = withContext(Dispatchers.IO) { Core.engine.conversations() }; friends = withContext(Dispatchers.IO) { Core.engine.friends() } }
        chat.cipherline.nativeapp.core.Avatars.refreshGroups()
        AvatarDecorStore.refreshOwn(); AvatarDecorStore.refreshFriends(); FriendActivity.seed()
    }
    // smooth-android: remembered, so a recomposition of Home that is not about the list (the pager's target page changing mid-swipe) hands both
    // lists the SAME instances and they skip; new lists every time re-ran both ConversationLists (titles, buckets, 120+ rows) mid-swipe.
    val dms = remember(list) { list.filter { it.kind != "group" } }
    val groups = remember(list) { list.filter { it.kind == "group" } }
    // Muted chats stay out of the badge totals unless something pings you (desktop unreadBadges).
    fun badge(l: List<ConversationFfi>) = l.sumOf { if (it.notifMode == "none" && it.mentionCount == 0u) 0 else it.unread.toInt() }
    val badges = remember(list, friends) { mapOf("direct" to badge(dms), "groups" to badge(groups), "friends" to (friends?.incoming?.size ?: 0)) }

    // The pill floats 18 pt off the bottom, or 8 pt clear of the gesture bar (chromeMetrics.ts).
    val navInset = with(density) { WindowInsets.navigationBars.getBottom(this).toDp() }
    val pillBottom = maxOf(18.dp, navInset + 8.dp)
    val listBottom = pillBottom + PILL_HEIGHT_DP.dp + 16.dp
    val dragged = pager.interactionSource.collectIsDraggedAsState()
    var sheet by remember { mutableStateOf<String?>(null) }
    val glide = remember { easing(Cl.Easings.glide) }
    // A tab tap already buzzes (the pill's VirtualKey): the page ticks stay quiet while its own animation runs.
    var pickMute by remember { mutableStateOf(false) }
    // A newer pick cancels the running one (the pager's scroll mutex): only the LAST pick's end lifts the mute, or the cancelled one's
    // `finally` un-muted the ticks under the newer animation (gestures #166: a scrub picks several pages in a row).
    val pickSeq = remember { intArrayOf(0) }
    fun pickTo(i: Int, ms: Int) {
        val n = ++pickSeq[0]
        scope.launch {
            pickMute = true
            try { if (reduce || ms == 0) pager.scrollToPage(i) else pager.animateScrollToPage(i, animationSpec = tween(ms, easing = glide)) }
            finally { if (pickSeq[0] == n) pickMute = false }
        }
    }
    fun onPick(i: Int) = pickTo(i, 470)
    // gestures #166: sliding a finger along the pill picks the page under it live; a short glide (a jump on low-end phones,
    // where the pager's neighbours are the expensive part) so the page keeps up with the finger.
    fun onScrub(i: Int) = pickTo(i, if (chat.cipherline.nativeapp.core.DeviceClass.lowEnd) 0 else 200)
    // A sideways swipe a vertical list claimed is driven by hand (design/AxisGate.kt); the pill treats that as a drag too.
    val gate = LocalAxisGate.current
    var takeover by remember { mutableStateOf(false) }
    val fling = PagerDefaults.flingBehavior(pager, snapPositionalThreshold = 0.5f)
    val outerVisible = LocalPageVisible.current
    val outerSettled = chat.cipherline.nativeapp.design.LocalPageSettled.current
    // Cold start (speed-pass): the first frame composes ONLY the page on screen. The Servers and Groups pages beside it were composed
    // before the first paint (a composition trace showed ServerColumn alone = 65 % of the first composition's work); they are composed
    // once the first frames are out and the app has been idle a moment, so a swipe to a neighbour right after launch still finds it ready.
    var neighboursWarm by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        repeat(3) { androidx.compose.runtime.withFrameNanos { } }
        kotlinx.coroutines.delay(400)
        neighboursWarm = true
    }
    gate?.RegisterTaker { dir -> if (dir < 0) pager.canScrollForward else pager.canScrollBackward }

    Box(Modifier.fillMaxSize().abyssSnow()) {
        HorizontalPager(
            state = pager,
            // smooth-android: once warm, ALL four pages stay composed (it was the one neighbour on each side): a swipe from Servers to
            // Messages composed the Group chats page in the middle of the slide (its rows: a 30 ms main-thread frame on the farm), and a pill
            // tap two pages away composed the target page during its own animation. Off-screen pages draw nothing and their ambient
            // motion / refreshes are already gated on being on screen (LocalPageVisible / LocalPageSettled).
            beyondViewportPageCount = if (neighboursWarm) NavPages.size - 1 else 0,
            flingBehavior = fling,
            // perf-1: no haze source on a low-end phone (the pill draws plain glass there, design/NavPill.kt): recording the whole pager into a layer
            // every frame for a blur nobody draws is pure cost.
            modifier = Modifier.fillMaxSize().then(if (!chat.cipherline.nativeapp.core.PerfTierMonitor.tier.liveBlur) Modifier else Modifier.hazeSource(haze)).pagerTakeover(pager, fling, gate) { takeover = it },
        ) { index ->
            // Ambient motion (design/Ambient.kt) runs only on a page you can see: a neighbour the pager keeps composed beside
            // the current one is NOT visible, however "uncovered" the page stack thinks it is.
            val onScreen = remember(index, outerVisible) { derivedStateOf { (outerVisible?.value ?: true) && kotlin.math.abs(pager.currentPage + pager.currentPageOffsetFraction - index) < 1f } }
            // smooth-android: settled = nothing stacked over Home AND the pager resting on this page (a refresh waits for the swipe to end).
            val pageSettled = remember(index, outerSettled) { derivedStateOf { (outerSettled?.value ?: true) && !pager.isScrollInProgress && pager.currentPage == index } }
            CompositionLocalProvider(LocalPageVisible provides onScreen, chat.cipherline.nativeapp.design.LocalPageSettled provides pageSettled) {
            val sub = connectionLabel(conn)
            // Only the page on screen may take focus: when a dialog's field lets go, Compose
            // hands focus to the first focusable in the window, and a neighbour page's search
            // field taking it scrolled the pager to that page.
            // focusProperties applies to the NEXT focus target in the chain, so it must come before
            // focusGroup(): the other way round it guarded the page's first child, not the page, and
            // a hardware/injected key (which leaves touch mode, and Android then hands the window's
            // first focusable focus — even behind a dialog or sheet) put focus on the previous
            // page's avatar and scrolled the pager one page (ux-polish #1).
            Box(Modifier.fillMaxSize().focusProperties { onEnter = { if (pager.currentPage != index) cancelFocusChange() } }.focusGroup()) {
            when (NavPages[index].id) {
                "direct" -> ConversationList("Messages", sub, dms, listBottom, groups = false, friends = friends, typing = typing, animateMoves = animateMoves, modeTick = modeTick, onModeChanged = { modeTick++; dirty++ }, onFriendsChanged = { friends = Core.engine.friends() }, onOpen = onOpen, onNew = { sheet = "dm" }, onSettings = onOpenSettings)
                "groups" -> ConversationList("Group chats", sub, groups, listBottom, groups = true, friends = friends, typing = typing, animateMoves = animateMoves, modeTick = modeTick, onModeChanged = { modeTick++; dirty++ }, onFriendsChanged = { friends = Core.engine.friends() }, onOpen = onOpen, onNew = { sheet = "group" }, onSettings = onOpenSettings)
                "servers" -> ServersScreen(sub, listBottom, onOpenChannel = onOpenChannel, onSettings = onOpenSettings)
                else -> FriendsScreen(sub, listBottom, onOpenChat = onOpen)
            }
            }
            }
        }
        // ui-3 #13: Messages / Group chats / Friends share ONE bar over the pager; only the title cross-fades.
        HomeTopBar(
            pos = { pager.currentPage + pager.currentPageOffsetFraction },
            titles = NavPages.mapIndexedNotNull { i, p -> when (p.id) { "direct" -> i to "Messages"; "groups" -> i to "Group chats"; "friends" -> i to "Friends"; else -> null } }.toMap(),
            friendsIndex = NavPages.indexOfFirst { it.id == "friends" },
            sub = connectionLabel(conn), onSettings = onOpenSettings, modifier = Modifier.align(Alignment.TopCenter),
        )
        // smooth-android: the pager's target page is read inside PillTarget, not here: it changes in the middle of every swipe and used to
        // recompose all of Home (both chat lists included) at that frame.
        PillTarget(pager) { selected ->
            NavPill(
                position = { pager.currentPage + pager.currentPageOffsetFraction },
                committed = { if (dragged.value || takeover) pager.settledPage else pager.targetPage },
                muteTicks = { pickMute },
                dragging = { dragged.value || takeover },
                selected = selected,
                badges = badges,
                onPick = ::onPick,
                onScrub = ::onScrub,
                hazeState = haze,
                modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = pillBottom),
            )
        }
    }
    when (sheet) {
        "dm" -> NewMessageSheet(onDismiss = { sheet = null }, onOpen = onOpen, onNewGroup = { sheet = "group" },
            onAddFriend = { sheet = null; ChatNav.addFriend.value = true; onPick(NavPages.indexOfFirst { it.id == "friends" }) })
        "group" -> CreateGroupSheet(onDismiss = { sheet = null }, onOpen = onOpen)
    }
}

/** Reads [pager]'s target page in its own recompose scope (smooth-android), so a change re-runs only [content]. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun PillTarget(pager: PagerState, content: @Composable (Int) -> Unit) = content(pager.targetPage)

/** Desktop `chatBucket` / `chatBucketLabel` (utils/chatListDividers.ts). */
private fun bucketOf(ms: Long, now: java.time.ZonedDateTime): Int {
    val today = now.toLocalDate().atStartOfDay(now.zone).toInstant().toEpochMilli()
    val day = 86_400_000L
    return when {
        ms >= today -> 0
        ms >= today - day -> 1
        ms >= today - 6 * day -> 2
        ms >= today - 29 * day -> 3
        ms >= today - 364 * day -> 4
        else -> 5
    }
}
private val ANCIENT = listOf("Over a year ago", "Way back when", "Long, long ago", "Ancient history")
private fun bucketLabel(b: Int, now: java.time.ZonedDateTime) = when (b) {
    0 -> "Today"; 1 -> "Yesterday"; 2 -> "This week"; 3 -> "This month"; 4 -> "Months ago"
    else -> ANCIENT[(now.toLocalDate().toEpochDay() % ANCIENT.size).toInt()]
}
private fun isoMs(s: String) = runCatching { java.time.Instant.parse(s).toEpochMilli() }.getOrDefault(0L)

private val RowTitle = androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = androidx.compose.ui.text.font.FontWeight(800), fontSize = 14.sp, lineHeight = 17.5.sp)
private val RowPreview = androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = androidx.compose.ui.text.font.FontWeight(600), fontSize = 12.sp, lineHeight = 15.sp)
private val DividerStyle = androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = androidx.compose.ui.text.font.FontWeight(800), fontSize = 10.5.sp, lineHeight = 13.sp, letterSpacing = 0.84.sp)

/**
 * Desktop's pane 2 (Dashboard.tsx ~15095): search + a 38 pt "+" tile, rows sorted by last
 * activity with time-bucket dividers (a leading "Today" suppressed), the preview line in
 * desktop's wording, and the flash unread pill. Long-press = desktop's row context menu.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun ConversationList(
    title: String,
    sub: String?,
    items: List<ConversationFfi>,
    bottom: androidx.compose.ui.unit.Dp,
    groups: Boolean,
    friends: uniffi.cl_ffi.FriendsFfi?,
    typing: Set<String>,
    animateMoves: Boolean,
    modeTick: Int,
    onModeChanged: () -> Unit,
    onFriendsChanged: () -> Unit,
    onOpen: (ConversationFfi) -> Unit,
    onNew: () -> Unit,
    onSettings: () -> Unit = {},
) {
    chat.cipherline.nativeapp.core.RecompProbe("ConversationList")
    val scope = rememberCoroutineScope()
    val me = remember { Core.me }
    val people = remember(friends) { friends?.accepted.orEmpty().associateBy { it.userId } }
    var addToGroupFor by remember { mutableStateOf<ConversationFfi?>(null) }
    var inviteFor by remember { mutableStateOf<ConversationFfi?>(null) }
    var confirm by remember { mutableStateOf<Pair<ConversationFfi, Boolean>?>(null) } // chat to block (true) / unfriend (false)
    var reportFor by remember { mutableStateOf<ConversationFfi?>(null) }
    var notice by remember { mutableStateOf<String?>(null) }
    var query by remember { mutableStateOf("") }
    var menuFor by remember { mutableStateOf<ConversationFfi?>(null) }
    var settingsFor by remember { mutableStateOf<ConversationFfi?>(null) }
    var closeFor by remember { mutableStateOf<ConversationFfi?>(null) }
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    val now = remember { java.time.ZonedDateTime.now() }
    val shown = items.map { it to conversationTitle(it) }.filter { (_, name) -> query.isBlank() || name.contains(query.trim(), ignoreCase = true) }
    // "Message yourself" (desktop selfMatchesQuery): offered while searching for your own name,
    // until the self chat exists; it is never listed otherwise.
    val myNameState = androidx.compose.runtime.produceState<String?>(null, me) { value = me?.let { withContext(Dispatchers.IO) { Core.engine.userName(it) } } }   // (speed round: a worker read, only the search offer needs it)
    val myName = myNameState.value
    val selfOffer = !groups && me != null && !myName.isNullOrBlank() && query.isNotBlank() &&
        myName.contains(query.trim(), ignoreCase = true) && items.none { it.isSelf }
    Column(Modifier.fillMaxSize()) {
        HomeBarSpace()   // ui-3 #13: the shared bar (HomeTopBar) is drawn by HomeScreen and does not slide
        androidx.compose.foundation.layout.Row(Modifier.padding(start = 12.dp, end = 12.dp, top = 12.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp)) {
            chat.cipherline.nativeapp.design.ClSearchField(query, { query = it }, if (groups) "Search groups" else "Search DMs", Modifier.weight(1f))
            Box(
                Modifier.size(38.dp).background(Cl.Colors.surface, androidx.compose.foundation.shape.RoundedCornerShape(12.dp))
                    .border(1.5.dp, Cl.Colors.border, androidx.compose.foundation.shape.RoundedCornerShape(12.dp))
                    .clip(androidx.compose.foundation.shape.RoundedCornerShape(12.dp))
                    .semantics { contentDescription = if (groups) "Create Group Chat" else "New Direct Message" }
                    .clickable(onClick = onNew),
                contentAlignment = Alignment.Center,
            ) { chat.cipherline.nativeapp.design.ClIcon(chat.cipherline.nativeapp.design.ClIcons.Plus, 16.dp, Cl.Colors.lume, strokeWidth = 2.4f) }
        }
        // "Finish setting up" (desktop OnboardingChecklist), for a freshly onboarded account.
        if (!groups) chat.cipherline.nativeapp.ui.onboarding.FinishSettingUpCard()
        if (selfOffer) {
            Box(Modifier.padding(horizontal = 8.dp)) { ConversationRowShell(
                onClick = { scope.launch { runCatching { Core.engine.openDm(me!!) }.onSuccess { query = ""; onOpen(it) }.onFailure { notice = "DM Failed: ${it.message?.removePrefix("Failed: ")}" } } },
                onLongClick = {},
                description = "Message yourself",
            ) {
                ClAvatar(me!!, myName!!, 36.dp)
                Column(Modifier.weight(1f)) {
                    ClText("$myName (You)", RowTitle, color = Cl.Colors.muted, maxLines = 1)
                    ClText("Message yourself", RowPreview, color = Cl.Colors.faint, maxLines = 1)
                }
            } }
        }
        if (shown.isEmpty() && !selfOffer) {
            ClEmptyState(
                if (groups) "No group chats" else "No direct messages",
                if (groups) "Create or join a group from Friends." else "Add a friend to start messaging. It’s all encrypted before it leaves this phone.",
                action = { chat.cipherline.nativeapp.design.ClButton(if (groups) "New group" else "New message", onNew, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm) },
            )
        }
        val drafts = rememberDraftPreviews()
        // speed round: once Home has been idle a moment, the newest rows' chats are read too (12 kept; 6 per list so Messages + Groups fit together).
        val warmIds = shown.take(6).map { it.first.id }
        LaunchedEffect(warmIds) { delay(1_200); for (id in warmIds) { ThreadPrefetch.warm(id); delay(40) } }
        // Opening a chat from a search result must drop the search field's keyboard (ut-daily: it stayed up over the thread).
        val searchFocus = androidx.compose.ui.platform.LocalFocusManager.current
        // A LazyColumn anchors the first visible ITEM by key: a chat that jumps to the top inserts above it and the viewport
        // stays on the old first row, so the newest chats sat off-screen above (ut-daily: "no reordering" — the pixels showed the
        // old order while the tree already had the new one; a collapsed 1 px row was the new top chat). Near the top, follow the data.
        val listState = androidx.compose.foundation.lazy.rememberLazyListState()
        val order = shown.map { it.first.id }
        LaunchedEffect(order) {
            if (!listState.isScrollInProgress && listState.firstVisibleItemIndex in 1..4) listState.scrollToItem(0)
        }
        LazyColumn(state = listState, contentPadding = PaddingValues(start = 8.dp, end = 8.dp, top = 2.dp, bottom = bottom)) {
            itemsIndexed(shown, key = { _, it -> it.first.id }) { i, (c, name) ->
                val b = bucketOf(isoMs(c.activityAt), now)
                val prev = if (i > 0) bucketOf(isoMs(shown[i - 1].first.activityAt), now) else null
                // A chat that gets a message glides to the top; new chats fade in, closed ones out.
                // speed round: touch-down on a row starts reading its chat (ThreadPrefetch), so the page opens already filled.
                Column(Modifier.warmOnPress(c.id)) {
                    if (b != prev && !(i == 0 && b == 0)) {
                        // Egg (desktop EggSeen): the "ancient" divider scrolled into the chat list.
                        if (b == 5) androidx.compose.runtime.LaunchedEffect(Unit) { Eggs.found("ancient-chats") }
                        ClText(bucketLabel(b, now), DividerStyle, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 6.dp, end = 6.dp, top = 10.dp, bottom = 4.dp))
                    }
                    val mode = c.notifMode   // read with the list, never per row through the FFI
                    ConversationRow(c, name, drafts[c.id], person = c.otherUserId?.let { people[it] }, typing = c.id in typing, muted = mode == "none", onClick = { searchFocus.clearFocus(); chat.cipherline.nativeapp.core.PerfMarks.tap(c.id); onOpen(c) }, onLongClick = { menuFor = c })
                }
            }
        }
    }
    // usability2 #4: every item sets menuFor = null; ClSheetFor slides the sheet away instead of dropping it.
    chat.cipherline.nativeapp.design.ClSheetFor(menuFor, onDismiss = { menuFor = null }) { c, _ ->
        val isDm = c.kind != "group" && c.otherUserId != null
        val other = c.otherUserId.takeIf { isDm && !c.isSelf }
        val isFriend = other != null && other in people
        val isBlocked = other != null && friends?.blocked.orEmpty().any { it.userId == other }
        val icons = chat.cipherline.nativeapp.design.ClIcons
        run {
            Column(Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(androidx.compose.foundation.rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
                ClText(conversationTitle(c), Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 8.dp, bottom = 6.dp))
                if (other != null) ListMenuItem(icons.You, "View Profile") { ProfileNav.open(other); menuFor = null }
                if (other != null) ListMenuItem(icons.Group, "Add to Group Chat") { addToGroupFor = c; menuFor = null }
                if (isFriend) ListMenuItem(icons.AddFriend, "Invite to Server") { inviteFor = c; menuFor = null }
                ListMenuItem(icons.Check, "Mark as Read", enabled = c.unread > 0u || c.mentionCount > 0u) { Core.engine.markRead(c.id); menuFor = null }
                ListMenuItem(icons.Link, "Copy ID") { clipboard.setText(androidx.compose.ui.text.AnnotatedString(c.id)); menuFor = null }
                // Per-chat notification level (desktop: All Messages / @Mentions Only / Mute); hidden for the self chat.
                if (!c.isSelf) {
                    var mode by remember(c.id) { mutableStateOf(Core.engine.chatNotifMode(c.id)) }
                    ClText("Notifications", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 8.dp, top = 10.dp, bottom = 2.dp))
                    for ((value, label) in listOf("all" to "All Messages", "mentions" to "@Mentions Only")) {
                        ListMenuItem(if (mode == value) icons.Check else if (value == "mentions") icons.Mention else icons.Bell, label, selected = mode == value) {
                            // Picking a level while muted also ends the mute (the saved level was kept underneath it).
                            runCatching { Core.engine.setChatNotifMode(c.id, value) }; mode = value; onModeChanged()
                        }
                    }
                    // Timed mute: the same durations and wording as channels, one shared record that follows the account
                    // to the other devices (docs/specs/mute-sync.md). Muted -> "Unmute <noun>" + "Muted until 3:45 PM".
                    MuteRowsCore(c.id, if (c.kind == "group") "Group" else "Conversation", onChanged = { onModeChanged(); menuFor = null }) { icon, label, enabled, click ->
                        ListMenuItem(icon, label, enabled) { click() }
                    }
                }
                if (c.kind == "group") ListMenuItem(icons.Settings, "Manage Group") { settingsFor = c; menuFor = null }
                if (isFriend) ListMenuItem(icons.RemoveFriend, "Remove Friend", careful = true) { confirm = c to false; menuFor = null }
                if (other != null && !isBlocked) ListMenuItem(icons.Block, "Block", careful = true) { confirm = c to true; menuFor = null }
                if (other != null && isBlocked) ListMenuItem(icons.Block, "Unblock") {
                    menuFor = null
                    scope.launch { runCatching { Core.engine.setBlocked(other, false) }.onFailure { notice = "Unblock Failed: ${it.message?.removePrefix("Failed: ")}" }; onFriendsChanged() }
                }
                if (other != null) ListMenuItem(icons.Report, "Report User", careful = true) { reportFor = c; menuFor = null }
                ListMenuItem(if (c.kind == "group") icons.SignOut else icons.Trash,
                    if (c.kind == "group") "Leave Group" else "Close / Delete", careful = true) { closeFor = c; menuFor = null }
            }
        }
    }
    addToGroupFor?.let { c -> AddToGroupSheet(c.otherUserId!!, conversationTitle(c), onDismiss = { addToGroupFor = null }) }
    inviteFor?.let { c -> InviteToServerSheet(c.otherUserId!!, conversationTitle(c), onDismiss = { inviteFor = null }) }
    reportFor?.let { c -> ReportSheet(c.otherUserId!!, conversationTitle(c), onDone = { reportFor = null }) }
    confirm?.let { (c, block) ->
        val uid = c.otherUserId!!
        FriendActionDialog(conversationTitle(c), block, onDismiss = { confirm = null }) {
            confirm = null
            scope.launch {
                runCatching { if (block) Core.engine.setBlocked(uid, true) else Core.engine.removeFriend(uid) }
                    .onFailure { notice = (if (block) "Block Failed: " else "Remove Failed: ") + it.message?.removePrefix("Failed: ").orEmpty() }
                onFriendsChanged()
            }
        }
    }
    notice?.let { n ->
        val ctx = androidx.compose.ui.platform.LocalContext.current
        LaunchedEffect(n) { chat.cipherline.nativeapp.design.A11y.noticeDelay(ctx, 3000); if (notice == n) notice = null }
        Box(Modifier.fillMaxSize().padding(bottom = bottom), contentAlignment = Alignment.BottomCenter) {
            ClText(n, Cl.Roles.rowSub, modifier = Modifier.swipeAwayNotice({ notice = null }, n).background(Cl.Colors.raise, androidx.compose.foundation.shape.RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.border, androidx.compose.foundation.shape.RoundedCornerShape(12.dp)).padding(horizontal = 14.dp, vertical = 10.dp))
        }
    }
    ConversationDialogs(settingsFor, closeFor, onSettingsDone = { settingsFor = null }, onClose = { closeFor = it })
}

@Composable
private fun ConversationDialogs(settingsFor: ConversationFfi?, closeFor: ConversationFfi?, onSettingsDone: () -> Unit, onClose: (ConversationFfi?) -> Unit) {
    settingsFor?.let { GroupSettingsSheet(it, onDismiss = onSettingsDone, onLeave = { onSettingsDone(); onClose(it) }) }
    closeFor?.let { CloseChatDialog(it, onDismiss = { onClose(null) }, onDone = { onClose(null) }) }
}

@Composable
private fun ListMenuItem(icon: chat.cipherline.nativeapp.design.ClIconData, label: String, enabled: Boolean = true, careful: Boolean = false, selected: Boolean = false, onClick: () -> Unit) {
    androidx.compose.foundation.layout.Row(
        Modifier.fillMaxWidth().heightIn(min = Cl.Geometry.ActionItem.minHeight.dp).clickable(enabled = enabled, onClick = onClick).padding(horizontal = 8.dp)
            .graphicsLayer { alpha = if (enabled) 1f else 0.4f },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(14.dp),
    ) {
        chat.cipherline.nativeapp.design.ClIcon(icon, 20.dp, if (careful) Cl.Colors.flash else if (selected) Cl.Colors.lume else Cl.Colors.muted)
        ClText(label, Cl.Roles.actionItem, if (careful) ClTone.Careful else ClTone.Body)
    }
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun ConversationRowShell(onClick: () -> Unit, onLongClick: () -> Unit, description: String, content: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit) {
    androidx.compose.foundation.layout.Row(
        Modifier.fillMaxWidth().padding(vertical = 1.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(12.dp))
            .combinedClickable(onClick = onClick, onLongClick = onLongClick)
            .semantics(mergeDescendants = true) { contentDescription = description }
            .padding(horizontal = 10.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(11.dp),
        content = content,
    )
}

private fun presenceOf(status: String) = chat.cipherline.nativeapp.design.clPresenceOf(status)

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun ConversationRow(c: ConversationFfi, name: String, draft: String?, person: uniffi.cl_ffi.PersonFfi?, typing: Boolean, muted: Boolean, onClick: () -> Unit, onLongClick: () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("ConversationRow")
    val unread = c.unread.toInt()
    val mentions = c.mentionCount.toInt()
    // A muted chat shows no count; a ping still shows the @ badge (desktop: cMode !== 'none').
    val showCount = unread > 0 && !muted && mentions == 0
    val bright = (unread > 0 && !muted) || mentions > 0
    val isDm = c.kind != "group" && c.otherUserId != null && !c.isSelf
    // Desktop StatusLine: custom emoji + text, else "Playing X", else "Listening to X"; never for the self chat.
    val heard = FriendActivity.observe(c.otherUserId?.takeIf { isDm })
    val statusLine = person?.takeIf { isDm }?.let { p ->
        StatusEmoji.plain(p.customEmoji, p.customText)
            ?: p.game?.takeIf { !p.onMobile && p.status != "offline" }?.let { "Playing $it" }
            ?: heard?.takeIf { p.status != "offline" }?.line
    }
    ConversationRowShell(
        onClick = onClick, onLongClick = onLongClick,
        description = buildString {
            append(name)
            if (c.unverified) append(", identity key unverified")
            statusLine?.let { append(", "); append(it) }
            if (c.lastStatus == "failed") append(". Last message not delivered") else if (c.lastStatus == "pending") append(". Last message sending")
            if (typing) append(". Typing") else (draft ?: c.preview)?.let { append(". "); append(if (draft != null) "Draft: $it" else it) }
            if (mentions > 0) append(". You were mentioned") else if (unread > 0 && !muted) append(". $unread unread")
        },
    ) {
        // No rings in the DM list (ClPresenceStyle.NoRings, the default for every list); profiles keep them.
        ClAvatar(c.otherUserId ?: c.id, name.removeSuffix(" (You)"), 36.dp, status = if (isDm) presenceOf(person?.status ?: "offline") else null, surface = Cl.Colors.abyss, onMobile = isDm && person?.onMobile == true, playing = isDm && person?.game != null && person.status != "offline")
        Column(Modifier.weight(1f).padding(end = 4.dp)) {
            androidx.compose.foundation.layout.Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(4.dp)) {
                ClText(name, RowTitle, color = Cl.Colors.muted, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                if (person != null && isDm) StatusLine(person.customEmoji, person.customText, statusLine, 13.dp, Modifier.weight(1f, fill = false).widthIn(max = 120.dp)) {
                    ClText(it, androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = androidx.compose.ui.text.font.FontWeight(600), fontSize = 11.sp, lineHeight = 14.sp), color = Cl.Colors.faint, maxLines = 1)
                }
                if (c.unverified) chat.cipherline.nativeapp.design.ClIcon(chat.cipherline.nativeapp.design.ClIcons.Warning, 12.dp, Cl.Colors.flash, strokeWidth = 2.5f)
            }
            if (typing) {
                val pulse = chat.cipherline.nativeapp.design.rememberAmbientLoop(900, reverse = true)   // runs only while this row is visible
                ClText("Typing...", RowPreview.copy(fontStyle = androidx.compose.ui.text.font.FontStyle.Italic), color = Cl.Colors.lume, maxLines = 1, modifier = Modifier.graphicsLayer { alpha = 1f - 0.55f * pulse.value })
            } else {
                if (c.lastStatus == "failed" && draft == null) androidx.compose.foundation.layout.Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(5.dp)) {
                    // Desktop's red "!" for a message that never went out, here on the row so it is seen without opening the chat.
                    Box(Modifier.size(14.dp).background(Cl.Colors.flash, androidx.compose.foundation.shape.CircleShape), contentAlignment = Alignment.Center) {
                        ClText("!", androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = androidx.compose.ui.text.font.FontWeight(900), fontSize = 10.sp, lineHeight = 10.sp), color = Cl.Colors.onFlash)
                    }
                    ClText("Not delivered", RowPreview, color = Cl.Colors.flash, maxLines = 1)
                } else PreviewOrDraft(draft, c.preview ?: if (c.kind == "group") "Group Chat" else if (c.isSelf) "Message yourself" else "Direct Message", RowPreview, if (bright) Cl.Colors.muted else Cl.Colors.faint)
            }
        }
        if (mentions > 0) {
            Box(Modifier.size(20.dp).background(Cl.Colors.glow, androidx.compose.foundation.shape.CircleShape), contentAlignment = Alignment.Center) {
                chat.cipherline.nativeapp.design.ClIcon(chat.cipherline.nativeapp.design.ClIcons.Mention, 11.dp, Cl.Colors.onGlow, strokeWidth = 2.6f)
            }
        } else if (showCount) {
            Box(Modifier.heightIn(min = 19.dp).widthIn(min = 19.dp).background(Cl.Colors.flash, androidx.compose.foundation.shape.CircleShape).padding(horizontal = 5.dp), contentAlignment = Alignment.Center) {
                ClText(if (unread > 99) "99+" else "$unread", androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = androidx.compose.ui.text.font.FontWeight(800), fontSize = 10.5.sp, lineHeight = 13.sp), color = Cl.Colors.onFlash)
            }
        }
    }
}


/** Gateway events the core only relays (cosmetics, friend activity); the client gate owns announcements / suspension. */
private suspend fun onLive(name: String, json: String) {
    val d = runCatching { org.json.JSONObject(json) }.getOrNull() ?: return
    when (name) {
        "user:cosmetics_updated" -> {
            val id = d.optString("user_id"); if (id.isBlank()) return
            chat.cipherline.nativeapp.calls.CallPersonalization.invalidate(id) // re-read their ring / sound next time they show in a call
            if (d.optString("avatar_decoration").let { it.isBlank() || it == "null" }) AvatarDecorStore.clear(id) else AvatarDecorStore.put(id, CosmeticLook.of(d))
        }
        "friend:listening", "friend:watching" -> FriendActivity.onEvent(name, d)
    }
}
