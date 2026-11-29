package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.draw.clip
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.ui.graphics.luminance
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.layout
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.Push
import chat.cipherline.nativeapp.design.ClDark as Cl
import chat.cipherline.nativeapp.design.ClHere   // app themes: a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClPresence
import chat.cipherline.nativeapp.design.ClSelect
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdOption
import chat.cipherline.nativeapp.design.rn
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.MutualsFfi
import uniffi.cl_ffi.UserProfileFfi

/** Open anyone's profile from anywhere: a tapped avatar, a mention, a sheet, chat info. */
object ProfileNav {
    val userId = MutableStateFlow<String?>(null)
    /** The server this profile was opened from (member list / sheet): enables role chips + nickname. */
    val serverId = MutableStateFlow<String?>(null)
    fun open(id: String?, serverId: String? = null) { if (!id.isNullOrBlank()) { this.serverId.value = serverId; userId.value = id } }
}

/**
 * Someone's profile — desktop's full profile (`ProfileFullView`) as one pushed page: the header
 * (banner with their theme / picture and profile effect, picture with presence, name and tag,
 * badges, custom status, then Message / friend / High five / Safety number / Block / Report — or
 * Edit profile on your own), a tab row that sticks under it, and the tabs:
 *   Overview · Achievements · Mutual friends · Mutual servers · Integrations
 * (which ones show follows desktop: see [ProfileTab]). A mutual friend opens THEIR profile on top
 * of this one (swipe back returns here); a mutual server closes the profile and opens the server.
 */
/** App themes: the full profile is a dark island (desktop `.pfp`): profile themes are designed on navy. */
@Composable
fun ProfileScreen(userId: String, onClose: () -> Unit, onEditOwn: () -> Unit, onCloseAll: () -> Unit = onClose) =
    androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) { ProfileScreenBody(userId, onClose, onEditOwn, onCloseAll) }

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ProfileScreenBody(userId: String, onClose: () -> Unit, onEditOwn: () -> Unit, onCloseAll: () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("ProfileScreenBody")
    chat.cipherline.nativeapp.design.StatusBarTone.RequestLight()   // light-theme sweep: a dark island page keeps light status-bar icons
    BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onClose)
    val scope = rememberCoroutineScope()
    // SOC-058: a re-open paints from the session cache at once (stale-while-revalidate, see ProfileCache).
    var profile by remember(userId) { mutableStateOf<UserProfileFfi?>(ProfileCache.peek(userId)?.profile) }
    var mutuals by remember(userId) { mutableStateOf<TabLoad<MutualsFfi>>(TabLoad.Loading) }
    var failed by remember(userId) { mutableStateOf(false) }
    var banner by remember(userId) { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    var busy by remember { mutableStateOf(false) }
    var notice by remember { mutableStateOf<String?>(null) }
    var confirmBlock by remember { mutableStateOf(false) }
    var confirmUnfriend by remember { mutableStateOf(false) }
    var reporting by remember { mutableStateOf(false) }
    var extra by remember(userId) { mutableStateOf<org.json.JSONObject?>(ProfileCache.peek(userId)?.extra) }
    var myInterests by remember(userId) { mutableStateOf<List<String>>(emptyList()) }
    var unlocked by remember(userId) { mutableStateOf<TabLoad<List<Pair<String, String?>>>>(TabLoad.Loading) }
    var steam by remember(userId) { mutableStateOf<TabLoad<uniffi.cl_ffi.SteamCardFfi?>>(TabLoad.Loading) }
    var spotify by remember(userId) { mutableStateOf<TabLoad<List<uniffi.cl_ffi.SpotifyItemFfi>>>(TabLoad.Loading) }
    var mostPlayed by remember(userId) { mutableStateOf<List<uniffi.cl_ffi.PlayedGameFfi>>(emptyList()) }
    var anniv by remember(userId) { mutableStateOf(0) }
    var highFived by remember(userId) { mutableStateOf(false) }
    var highFives by remember(userId) { mutableStateOf(0) }
    // The server's 24 h window (`GET /auth/users/:id` → `high_fived_today` / `high_five_again_at`): survives closing and reopening the profile.
    var highFiveAgainAt by remember(userId) { mutableStateOf<Long?>(null) }
    var sharing by remember { mutableStateOf(false) }
    var addingToGroup by remember { mutableStateOf(false) }
    var invitingToServer by remember { mutableStateOf(false) }
    // A mutual friend's profile, pushed over this one.
    var nested by remember(userId) { mutableStateOf<String?>(null) }
    fun loadMutuals(isMe: Boolean) {
        if (isMe) return
        scope.launch {
            runCatching { Core.engine.mutuals(userId) }
                .onSuccess { mutuals = TabLoad.Ready(it) }
                .onFailure { if (mutuals !is TabLoad.Ready) mutuals = TabLoad.Failed(it.message ?: "") }
        }
    }
    fun loadAchievements(isMe: Boolean) {
        scope.launch {
            runCatching { Core.engine.userAchievements(userId).map { it.id to it.month } }.onSuccess { list ->
                var all = list
                // Your own card: what this phone's core knows (desktop unlocks synced in) shows at once, before the server has it.
                if (isMe) runCatching { org.json.JSONObject(Core.engine.achSnapshot()).optJSONArray("items") }.getOrNull()?.let { arr ->
                    val have = all.map { it.first }.toSet()
                    val extraIds = (0 until arr.length()).mapNotNull { arr.optJSONObject(it) }.filter { !it.isNull("unlocked_month") && it.optString("id") !in have }.map { it.optString("id") to it.optString("unlocked_month") as String? }
                    if (extraIds.isNotEmpty()) all = all + extraIds
                }
                unlocked = TabLoad.Ready(all)
            }.onFailure { if (unlocked !is TabLoad.Ready) unlocked = TabLoad.Failed(it.message ?: "") }
        }
    }
    fun loadIntegrations(isMe: Boolean) {
        scope.launch {
            runCatching { Core.engine.steamCard(userId, isMe) }.onSuccess { steam = TabLoad.Ready(it) }.onFailure { if (steam !is TabLoad.Ready) steam = TabLoad.Failed(it.message ?: "") }
        }
        scope.launch {
            runCatching { Core.engine.userIntegrations(userId) }.onSuccess { spotify = TabLoad.Ready(it) }.onFailure { if (spotify !is TabLoad.Ready) spotify = TabLoad.Failed(it.message ?: "") }
        }
    }
    fun load(force: Boolean = true) {
        failed = false
        scope.launch {
            val cached = ProfileCache.peek(userId)
            val fresh = !force && ProfileCache.fresh(cached) && cached?.extra != null
            // ui-4: one request for the profile and its card (was two), stored by the core for the next open.
            val got = if (fresh) cached else ProfileCache.fetch(userId)
            runCatching { got?.profile ?: error("profile") }.onSuccess { p ->
                profile = p
                p.bannerId?.let { id ->
                    banner = withContext(Dispatchers.Default) {
                        Core.engine.profileImage(id)?.let { b ->
                            chat.cipherline.nativeapp.design.AnimatedMedia.offer("pbanner:$id", b)
                            (chat.cipherline.nativeapp.core.ImageGuard.decodeBanner(b) ?: chat.cipherline.nativeapp.design.AnimatedMedia.firstFrame(b, 1024))?.asImageBitmap()
                        }
                    }
                }
                loadMutuals(p.isMe)
                loadAchievements(p.isMe)
                loadIntegrations(p.isMe)
                launch { runCatching { Core.engine.mostPlayed(userId) }.onSuccess { mostPlayed = it } }
                // Profile v2 extras: the raw card (badge icons/colours, cosmetics, links, games, showcase, level points).
                launch {
                    runCatching { got?.extra ?: apiObj("GET", "/auth/users/$userId") }.onSuccess { x -> extra = x; highFives = x.optInt("high_five_count", 0); if (x.optBoolean("high_fived_today", false)) { highFived = true; highFiveAgainAt = highFiveAgainMs(x.optString("high_five_again_at")) } }
                    if (!p.isMe) {
                        runCatching { apiObj("GET", "/auth/me") }.onSuccess { me -> myInterests = (0 until (me.optJSONArray("interests")?.length() ?: 0)).mapNotNull { me.optJSONArray("interests")?.optString(it) } }
                        runCatching { apiObj("GET", "/friends") }.onSuccess { f -> val acc = f.optJSONArray("accepted"); for (i in 0 until (acc?.length() ?: 0)) { val o = acc!!.optJSONObject(i); if (o?.optString("user_id") == userId) anniv = anniversaryYears(o.optString("friends_since")) } }
                    }
                }
            }.onFailure { failed = true }
        }
    }
    LaunchedEffect(userId) { load(force = false) }
    // Live refresh: a new picture, name or status for this person re-reads the card (at most every 8 s).
    LaunchedEffect(userId) {
        var last = 0L
        Core.events.collect { e ->
            if ((e is uniffi.cl_ffi.EngineEventFfi.FriendsChanged || e is uniffi.cl_ffi.EngineEventFfi.ConversationsChanged) && profile != null && System.currentTimeMillis() - last > 8_000) {
                last = System.currentTimeMillis(); delay(1_500); load()
            }
        }
    }

    val p = profile
    // ── Which tabs (desktop ProfileFullView) ──
    val steamId = remember(extra) { extra?.optJSONObject("steam")?.optString("steam_id")?.takeIf { it.isNotBlank() && it != "null" } }
    val connections = remember(p, steamId, steam) {
        buildList {
            if (steamId != null) add(ProfileConnection("steam", ((steam as? TabLoad.Ready)?.value?.personaName) ?: extra?.optJSONObject("steam")?.optString("persona_name")?.takeIf { it.isNotBlank() && it != "null" } ?: "Steam account", true, steamProfileUrl(steamId)))
            p?.links?.forEach { l -> add(ProfileConnection(l.platform, displayHandle(l.platform, l.handle).ifBlank { LINK_RULES[l.platform]?.label ?: l.platform }, false, profileLinkUrl(l.platform, l.handle))) }
        }
    }
    val unlockedList = (unlocked as? TabLoad.Ready)?.value
    val achN = p?.achievementCount?.toInt() ?: unlockedList?.size ?: 0
    val hasLevel = (p?.level?.toInt() ?: 0) > 0
    val hasExtras = steamId != null || ((spotify as? TabLoad.Ready)?.value?.isNotEmpty() == true)
    val tabs = if (p == null) listOf(ProfileTab.Overview) else buildList {
        add(ProfileTab.Overview)
        if (p.isMe || achN > 0 || hasLevel) add(ProfileTab.Achievements)
        if (!p.isMe) { add(ProfileTab.Friends); add(ProfileTab.Servers) }
        if (p.isMe || connections.isNotEmpty() || hasExtras) add(ProfileTab.Integrations)
    }
    val counts = buildMap {
        if (p != null) put(ProfileTab.Achievements, unlockedList?.size?.coerceAtLeast(achN) ?: achN)
        (mutuals as? TabLoad.Ready)?.value?.let { put(ProfileTab.Friends, it.friends.size); put(ProfileTab.Servers, it.servers.size) }
        if (connections.isNotEmpty()) put(ProfileTab.Integrations, connections.size)
    }
    val pager = androidx.compose.foundation.pager.rememberPagerState { tabs.size }
    var selected by remember(userId) { mutableStateOf(ProfileTab.Overview) }
    val tabsNow by androidx.compose.runtime.rememberUpdatedState(tabs)
    LaunchedEffect(pager) { androidx.compose.runtime.snapshotFlow { pager.currentPage }.collect { i -> tabsNow.getOrNull(i)?.let { selected = it } } }
    // A tab that appears later (Integrations after its reads) keeps the one you are on.
    LaunchedEffect(tabs) { val i = tabs.indexOf(selected); if (i >= 0 && i != pager.currentPage) pager.scrollToPage(i) }
    val reduce = chat.cipherline.nativeapp.design.LocalReduceMotion.current
    fun goTab(t: ProfileTab) {
        val i = tabs.indexOf(t); if (i < 0) return
        selected = t
        scope.launch { if (reduce) pager.scrollToPage(i) else pager.animateScrollToPage(i) }
    }
    var collapse by remember { mutableStateOf(0f) }
    // ui-3 #9: a boolean view of it, so the banner's status-bar tone does not recompose the header every scroll frame.
    val headerCollapsed by remember { androidx.compose.runtime.derivedStateOf { collapse >= 0.6f } }

    // profile-polish #5: the theme paints the whole page (desktop themeCardStyle), not just the banner.
    val themeLook = rememberProfileLook(p?.themePrimary, p?.themeAccent)
    var menuOpen by remember { mutableStateOf(false) }
    var viewingAvatar by remember(userId) { mutableStateOf(false) }
    val context = androidx.compose.ui.platform.LocalContext.current
    fun openDm(p: UserProfileFfi) {
        scope.launch {
            busy = true
            runCatching { Core.engine.openDm(userId) }
                .onSuccess { Push.openRequests.value = it.id; onCloseAll() }
                .onFailure { notice = it.message?.removePrefix("Failed: ") ?: "Couldn't open a chat." }
            busy = false
        }
    }
    // Desktop ProfileModal messageOrAdd: DMs need mutual friendship (server rule), so a non-friend gets
    // "Add friend"; sending to someone who already asked you accepts their request (FriendsService).
    fun addFriend(p: UserProfileFfi) {
        scope.launch {
            busy = true
            val tag = p.username + (p.discriminator?.let { "#" + it.toString().padStart(4, '0') } ?: "")
            runCatching { Core.engine.sendFriendRequest(tag) }
                .onSuccess { notice = "Friend request sent."; load() }
                .onFailure { notice = it.message?.removePrefix("Failed: ") ?: "Couldn't send the request." }
            busy = false
        }
    }
    fun call(p: UserProfileFfi) {
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { Core.engine.openDm(userId) } }
                .onSuccess { c -> chat.cipherline.nativeapp.calls.CallPermission.then(false) { chat.cipherline.nativeapp.calls.CallManager.start(c.id, p.username, video = false) } }
                .onFailure { notice = it.say("Couldn’t start a call.") }
        }
    }
    fun highFive() {
        // Pressed state stays tappable: it says when the window reopens (desktop tooltip `highFiveAgainLabel`).
        if (highFived) { notice = highFiveAgainLabel(highFiveAgainAt); return }
        scope.launch {
            runCatching { apiObj("POST", "/users/$userId/high-five") }
                .onSuccess { highFived = true; highFives += 1; highFiveAgainAt = System.currentTimeMillis() + 24L * 3600_000; notice = "High five sent." }
                .onFailure { e -> if (e.message?.contains("igh-fived", true) == true || e.message?.contains("already", true) == true) { highFived = true; notice = highFiveAgainLabel(highFiveAgainAt) } else notice = e.say("Couldn’t send the high five.") }
        }
    }
    // profile-polish #6: everything but High five lives in the ⋮ menu (desktop's menu order: talk first,
    // then group / server invites, then the destructive ones behind a divider). Built from the current
    // state each time, so there are no dead entries (a pending request offers nothing to press).
    fun menuItems(p: UserProfileFfi): List<ProfileMenuItem> = buildList {
        val friend = p.isFriend && !p.blocked
        when {
            p.blocked -> {}
            p.isFriend -> add(ProfileMenuItem("Message", ClIcons.Chat) { openDm(p) })
            !p.requestSent -> add(ProfileMenuItem("Add friend", ClIcons.AddFriend) { addFriend(p) })
        }
        if (friend) {
            add(ProfileMenuItem("Call", ClIcons.PhoneCall) { call(p) })
            add(ProfileMenuItem("Add to Group Chat", ClIcons.Group) { addingToGroup = true })
            add(ProfileMenuItem("Invite to Server", ClIcons.Servers) { invitingToServer = true })
        }
        add(ProfileMenuItem("Verify safety number", ClIcons.Shield) { SafetyNav.open(userId, p.username) })
        val tag = p.username + (p.discriminator?.let { "#" + it.toString().padStart(4, '0') } ?: "")
        add(ProfileMenuItem("Copy username", ClIcons.Copy) { copyText(context, "Username", tag); notice = "Copied $tag." })
        var first = true
        fun danger(label: String, icon: chat.cipherline.nativeapp.design.ClIconData, go: () -> Unit) { add(ProfileMenuItem(label, icon, danger = true, divider = first, onClick = go)); first = false }
        // UT-N: one stray tap unfriended someone; destructive actions confirm.
        if (friend) danger("Remove friend", ClIcons.RemoveFriend) { confirmUnfriend = true }
        if (p.blocked) danger("Unblock", ClIcons.Block) { scope.launch { runCatching { Core.engine.setBlocked(userId, false) }.onSuccess { notice = "Unblocked."; load() } } }
        else danger("Block", ClIcons.Block) { confirmBlock = true }
        danger("Report", ClIcons.Report) { reporting = true }
    }

    ProvideProfileLook(themeLook) {
    Box(Modifier.fillMaxSize().profileBackdrop(themeLook)) {
        val look = remember(extra) { CosmeticLook.of(extra) }
        // Live: a `user:cosmetics_updated` for anyone changes the store's generation; an open card re-reads its person's profile (which also covers a
        // cleared decoration and the effect, neither of which the event carries).
        val gen = AvatarDecorStore.generation.collectAsState().value
        androidx.compose.runtime.LaunchedEffect(gen) { if (gen > 0 && extra != null) load() }
        if (extra != null) androidx.compose.runtime.LaunchedEffect(look) { if (look.decoration != null) AvatarDecorStore.put(userId, look) else AvatarDecorStore.clear(userId) }
        val statusTop = androidx.compose.foundation.layout.WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
        ProfileTabsScaffold(
            pinnedTop = statusTop + 56.dp,
            onCollapse = { collapse = it },
            header = { Column(Modifier.fillMaxWidth()) {
                // Banner: their picture, else their theme's true colours, else the deep surface.
                val primary = p?.themePrimary?.let(::parseHex)
                val accent = p?.themeAccent?.let(::parseHex)
                // profile-polish #7: the banner runs up under the status bar and is BANNER_H below it
                // (was 150 dp): the floating buttons (56 dp band) still clear the avatar, with no empty band.
                val bannerH = statusTop + PROFILE_BANNER_H
                Box(Modifier.fillMaxWidth().background(
                    if (primary != null && accent != null) profileGradient(primary, accent)
                    else profileGradient(Cl.Colors.raise, Cl.Colors.deep),
                )) {
                    banner?.let { chat.cipherline.nativeapp.design.ClAnimatedPicture(p?.bannerId?.let { id -> "pbanner:$id" }, it, Modifier.matchParentSize(), priority = true, filterQuality = androidx.compose.ui.graphics.FilterQuality.High) }
                    // Desktop Banner fadeToColor: the picture melts into the page colour at its foot.
                    if (themeLook != null) Box(Modifier.matchParentSize().background(androidx.compose.ui.graphics.Brush.verticalGradient(0.55f to Color.Transparent, 1f to themeLook.from.copy(alpha = 0.85f))))
                    // ui-3 #9: no scrim under the status bar; the icons take the tone of the banner's own top strip
                    // (their picture, else their theme's top colour; design/StatusBarTone.kt).
                    var bannerBox by remember { mutableStateOf(androidx.compose.ui.unit.IntSize.Zero) }
                    var strip by remember { mutableStateOf(0) }
                    var lum by remember(p?.bannerId, primary, accent) { mutableStateOf<Float?>(null) }
                    androidx.compose.runtime.LaunchedEffect(banner, bannerBox, strip, primary, accent) {
                        val b = banner
                        lum = if (b != null) chat.cipherline.nativeapp.design.StatusBarTone.topStripLuminance("pbanner:" + (p?.bannerId ?: userId), b, bannerBox.width, bannerBox.height, strip)
                            else if (primary != null && accent != null) androidx.compose.ui.graphics.lerp(primary, accent, 0.2f).luminance()
                            else null
                    }
                    // Light-theme sweep: the profile is a dark island, so its status bar keeps light icons whatever the app theme (they
                    // were the theme's dark icons on the navy page in Light, and once the header collapsed); a light banner still asks for dark.
                    chat.cipherline.nativeapp.design.StatusBarTone.Request(dark = lum?.let { chat.cipherline.nativeapp.design.StatusBarTone.wantsDarkIcons(it) } == true, active = strip > 0 && !headerCollapsed)
                    Box(Modifier.matchParentSize().onSizeChanged { bannerBox = it }) {
                        androidx.compose.foundation.layout.Spacer(Modifier.fillMaxWidth().windowInsetsTopHeight(androidx.compose.foundation.layout.WindowInsets.statusBars).onSizeChanged { strip = it.height })
                    }
                    // Their animated profile effect, over the banner (effects only ever draw inside the card).
                    // The effect covers the card's top like desktop's card (banner + name + about, ~470 dp) and runs on below the banner,
                    // under the avatar and the header (drawn after it); it radiates from the avatar. It moves with the header.
                    ProfileEffectLayer(look.effect, look.effectOpts, look.tint,
                        Modifier.matchParentSize().wrapContentHeight(Alignment.Top, unbounded = true).height(bannerH + 320.dp),
                        anchor = FxAnchor(64f, bannerH.value + 4f, 44f, bannerH.value), keepsake = rememberKeepsakeImage(look.effect, look.effectOpts, profile?.avatarId))
                    Box(Modifier.fillMaxWidth().statusBarsPadding().height(PROFILE_BANNER_H))
                }
                // The identity block overlaps the banner by 44 dp (laid out, not just drawn, so no gap is left under it).
                Column(Modifier.padding(horizontal = 16.dp).layout { m, c ->
                    val pl = m.measure(c); val up = 44.dp.roundToPx()
                    layout(pl.width, (pl.height - up).coerceAtLeast(0)) { pl.place(0, -up) }
                }) {
                    // profile-polish #4: tapping the picture opens it full size (desktop onAvatarClick → ImageLightbox).
                    val hasPicture = p?.avatarId != null
                    // ui-4 (owner: "the status dot is drawn behind other UI"): the ring box no longer clips to a circle — that
                    // clip cut the dot off at the avatar's corner. Only the tap target (and its ripple) is circular now.
                    val ringColor = themeLook?.ring ?: Cl.Colors.abyss
                    Box(Modifier.size(96.dp).background(ringColor, CircleShape).padding(4.dp)) {
                        DecoratedAvatar(userId, p?.username ?: "", 88.dp, look, status = p?.status?.let(::presenceOf), ring = ringColor, onMobile = p?.onMobile == true)
                        if (hasPicture) Box(Modifier.size(88.dp).clip(CircleShape).semantics { contentDescription = "View ${p?.username ?: "their"} profile picture full size" }.clickable { viewingAvatar = true })
                    }
                    Spacer(Modifier.height(8.dp))
                    when {
                        failed -> Row(verticalAlignment = Alignment.CenterVertically) {
                            ClText("Couldn't load this profile. ", Cl.Roles.body, ClTone.Secondary)
                            ClButton("Try again", ::load, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
                        }
                        p == null -> ClText("Loading profile…", Cl.Roles.body, ClTone.Tertiary)
                        else -> ProfileIdentity(p, extra, onLevel = if (ProfileTab.Achievements in tabs) ({ goTab(ProfileTab.Achievements) }) else null, backing = ringColor)
                    }
                    notice?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary, modifier = Modifier.padding(top = 10.dp)) }
                    if (p != null) {
                        Spacer(Modifier.height(14.dp))
                        // profile-polish #1/#2: your own card has only Edit profile here (status is set in
                        // Settings › Profile › Status, which Edit profile opens); Share is the top-right icon.
                        if (p.isMe) ClButton("Edit profile", onEditOwn, icon = ClIcons.Edit)
                        // profile-polish #6: someone else's card keeps ONLY High five inline; the rest is in ⋮.
                        else if (!p.blocked) ClButton(if (highFived) "High-fived today" else if (highFives > 0) "High five · $highFives" else "High five", ::highFive,
                            variant = if (highFived) ClButtonVariant.Ghost else ClButtonVariant.Primary, icon = ClIcons.Hand, loading = busy)
                    }
                    Spacer(Modifier.height(16.dp))
                }
            } },
            tabRow = { if (p != null) ProfileTabRow(tabs, selected, counts, ::goTab) },
            body = {
                if (p != null) ProfileTabPager(pager) { i ->
                    when (tabs.getOrNull(i)) {
                        ProfileTab.Overview, null -> ProfilePanel {
                            ProfileOverview(p, extra, myInterests, anniv, highFives, mostPlayed, (steam as? TabLoad.Ready)?.value,
                                onAchievements = if (ProfileTab.Achievements in tabs) ({ goTab(ProfileTab.Achievements) }) else null,
                                onIntegrations = if (ProfileTab.Integrations in tabs) ({ goTab(ProfileTab.Integrations) }) else null)
                        }
                        ProfileTab.Achievements -> AchievementsPanel(
                            p.username, p.isMe, p.level?.toInt(), extra?.takeIf { it.has("level_points") && !it.isNull("level_points") }?.optInt("level_points"),
                            remember(extra) { readBadges(extra?.optJSONArray("badges")).firstOrNull { it.id == "egg-hunter" }?.count },
                            unlocked, onRetry = { unlocked = TabLoad.Loading; loadAchievements(p.isMe) },
                        )
                        ProfileTab.Friends -> MutualFriendsPanel(mutuals, onRetry = { mutuals = TabLoad.Loading; loadMutuals(false) }, onOpen = { nested = it })
                        ProfileTab.Servers -> MutualServersPanel(mutuals, onRetry = { mutuals = TabLoad.Loading; loadMutuals(false) }, onOpen = { sid ->
                            chat.cipherline.nativeapp.ui.ChatNav.openServer.value = sid; onCloseAll()
                        })
                        ProfileTab.Integrations -> IntegrationsPanel(p.isMe, connections, steam, spotify,
                            onRetry = { steam = TabLoad.Loading; spotify = TabLoad.Loading; loadIntegrations(p.isMe) }, onConnect = onEditOwn)
                    }
                }
            },
        )
        // When the header has scrolled away: a compact bar with the name between the floating buttons.
        if (collapse > 0.6f && p != null) {
            val a = ((collapse - 0.6f) / 0.4f).coerceIn(0f, 1f)
            Box(Modifier.fillMaxWidth().graphicsLayer { alpha = a }.profileBackdrop(themeLook)
                .statusBarsPadding().height(56.dp).padding(start = 60.dp, end = 60.dp), contentAlignment = Alignment.CenterStart) {
                ClText(p.username, Cl.Roles.rowTitle, maxLines = 1)
            }
        }
        // The floating bar: Close at the start; Share (own) or More ⋮ (someone else's) at the end.
        // 48 dp targets around 40 dp discs (usability2 touch-target sweep), 4 dp from the status bar.
        Row(Modifier.fillMaxWidth().statusBarsPadding().padding(horizontal = 4.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            ProfileBarButton(ClIcons.Close, "Close profile", onClose)
            Spacer(Modifier.weight(1f))
            if (p != null) {
                if (p.isMe) ProfileBarButton(ClIcons.Share, "Share your profile", { sharing = true })
                else Box {
                    ProfileBarButton(ClIcons.MoreVertical, "More actions", { menuOpen = true })
                    ProfileOverflowMenu(menuOpen, { menuOpen = false }, menuItems(p))
                }
            }
        }
    }
    }
    if (viewingAvatar) profile?.let { p -> AvatarViewer(userId, p.username, chat.cipherline.nativeapp.core.Avatars.cached(userId), onClose = { viewingAvatar = false }) }
    if (confirmUnfriend) profile?.let { p ->
        ConfirmDialog(
            "Remove ${p.username} as a friend?", "They stay in your chat history, but you stop being friends.", "Remove",
            onConfirm = { confirmUnfriend = false; scope.launch { runCatching { Core.engine.removeFriend(userId) }.onSuccess { notice = "Removed from your friends."; load() } } },
            onDismiss = { confirmUnfriend = false },
        )
    }
    if (confirmBlock) profile?.let { p ->
        androidx.compose.ui.window.Dialog(onDismissRequest = { confirmBlock = false }) {
            val shape = RoundedCornerShape(Cl.Radii.xl.dp)
            Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText("Block ${p.username}?", Cl.Roles.modalTitle)
                ClText("They won't be able to message you or send you friend requests, and they're removed from your friends.", Cl.Roles.body, ClTone.Secondary)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClButton("Cancel", { confirmBlock = false }, variant = ClButtonVariant.Ghost)
                    ClButton("Block", {
                        confirmBlock = false
                        scope.launch { runCatching { Core.engine.setBlocked(userId, true) }.onSuccess { notice = "Blocked."; load() } }
                    }, variant = ClButtonVariant.Danger)
                }
            }
        }
    }
    // Sheets from the profile are ordinary THEMED sheets: only the card is the island (its text tone leaked into them).
    androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides false) {
        if (sharing) profile?.let { p -> ShareProfileSheet(userId, p.username, p.discriminator, p.themePrimary, p.themeAccent, banner, onDone = { sharing = false }) }
        if (addingToGroup) profile?.let { p -> AddToGroupSheet(userId, p.username, onDismiss = { addingToGroup = false }) }
        if (invitingToServer) profile?.let { p -> InviteToServerSheet(userId, p.username, onDismiss = { invitingToServer = false }) }
        if (reporting) profile?.let { p -> ReportSheet(userId, p.username, onDone = { reporting = false }) }
    }
    // A mutual friend's profile, pushed over this one (swipe back / system back returns here).
    chat.cipherline.nativeapp.design.PushPage(nested, onBack = { nested = null }) { id ->
        androidx.compose.runtime.key(id) { ProfileScreen(id, onClose = { nested = null }, onEditOwn = onEditOwn, onCloseAll = onCloseAll) }
    }
}

/** How tall the banner is below the status bar (profile-polish #7: was 150 dp). */
internal val PROFILE_BANNER_H = 112.dp

/** Name and tag, presence, badges (the level opens Achievements, like desktop's level medallion), custom status. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ProfileIdentity(p: UserProfileFfi, x: org.json.JSONObject?, onLevel: (() -> Unit)?, backing: Color = Cl.Colors.abyss) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText(p.username, Cl.Roles.display, maxLines = 1, modifier = Modifier.weight(1f, fill = false).semantics { heading() })
            p.discriminator?.let { ClText("#" + it.toString().padStart(4, '0'), Cl.Roles.monoStrong, ClTone.Tertiary) }
        }
        // Desktop ProfilePresence: shaped dot + bold coloured label, or "Last seen …" when offline.
        chat.cipherline.nativeapp.design.ClPresenceLine(presenceOf(p.status), p.onMobile, presenceLastSeen(p), backing)
        val rich = remember(x) { readBadges(x?.optJSONArray("badges")) }
        val lvl = p.level?.takeIf { it > 0u }
        val plain = if (rich.isEmpty()) p.badges else emptyList()
        // profile-polish #3: every badge is the same pill (icon + label, one fixed height), so Pro, the
        // level and admin badges line up — Pro used to be a text-only chip, shorter than its neighbours.
        // ui-3 #1 (owner 2026-11-17): small badge icons only; a tap says what each one is.
        BadgeMedallionRow(lvl?.toInt(), p.isPro, p.proSince, plain, rich, Modifier.padding(top = 2.dp).offset(x = (-7).dp), onLevel = onLevel)
        if (p.customStatusText != null || p.customStatusEmoji != null) {
            Row(Modifier.padding(top = 8.dp).fillMaxWidth().background(profileCard(), RoundedCornerShape(12.dp)).padding(12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                // A "My Emojis" status draws its image when this device holds it; the raw `cl:p_…` reference is never shown.
                StatusLine(p.customStatusEmoji, p.customStatusText, null, 20.dp) { ClText(it, Cl.Roles.body) }
            }
        }
    }
}

/**
 * The Overview tab (desktop `pfp-overview`): About me and the owner's showcase (Steam, interests,
 * games, links, top achievements, most played), then the rail — what they are doing right now,
 * the facts, server context (nickname, roles), your private note, and the safety-number tick.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ProfileOverview(
    p: UserProfileFfi, x: org.json.JSONObject?, myInterests: List<String>, anniv: Int, highFives: Int,
    mostPlayed: List<uniffi.cl_ffi.PlayedGameFfi>, steam: uniffi.cl_ffi.SteamCardFfi?,
    onAchievements: (() -> Unit)?, onIntegrations: (() -> Unit)?,
) {
    // SOC-037: Playing (presence game, else verified Steam), Listening to / Watching — art, logo, progress, link.
    RightNowRows(p.userId, p.status == "offline", steam?.activity?.nowPlaying) { rows -> Section("Right now") { rows() } }
    var shown = 0
    p.bio?.let { shown++; Section("About me", locked = "bio" in p.friendsOnly) { ClText(it, Cl.Roles.body) } }
    steam?.activity?.let { a -> if (a.highlightTitle != null) { shown++; Section("Steam", locked = "links" in p.friendsOnly) { SteamHighlightRow(a, onIntegrations) } } }
    val shared = p.interests.filter { it in myInterests }
    if (p.interests.isNotEmpty()) { shown++; Section("Interests") {
        if (!p.isMe && shared.isNotEmpty()) ClText("You both like: " + shared.map(::interestLabel).let { if (it.size == 1) it[0] else it.dropLast(1).joinToString(", ") + " and " + it.last() }, Cl.Roles.caption, ClTone.Accent)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) { p.interests.forEach { Chip(interestLabel(it), accent = it in shared) } }
    } }
    val games = remember(x) { (0 until (x?.optJSONObject("widgets")?.optJSONArray("games")?.length() ?: 0)).mapNotNull { x?.optJSONObject("widgets")?.optJSONArray("games")?.optString(it) } }
    if (games.isNotEmpty()) { shown++; Section("Favorite games", locked = "widgets" in p.friendsOnly) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) { games.forEach { g -> Chip(g) } }
    } }
    val steamId = x?.optJSONObject("steam")?.optString("steam_id")?.takeIf { it.isNotBlank() && it != "null" }
    if (p.links.isNotEmpty() || steamId != null) { shown++; Section("Links", locked = "links" in p.friendsOnly) {
        LinkChips(p.links.map { it.platform to it.handle }, steamId)
        ClText("Ownership of these accounts isn’t verified.", Cl.Roles.caption, ClTone.Tertiary)
    } }
    val top = remember(x) { (0 until (x?.optJSONObject("showcase")?.optJSONArray("top_achievements")?.length() ?: 0)).mapNotNull { x?.optJSONObject("showcase")?.optJSONArray("top_achievements")?.optString(it) } }
    if (top.isNotEmpty()) { shown++; Section("Top achievements") {
        top.mapNotNull { achievementById(it) }.forEach { AchievementMedal(it, true) }
        if (onAchievements != null) ClButton("View all achievements", onAchievements, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
    } }
    if (mostPlayed.isNotEmpty()) { shown++; MostPlayedSection(mostPlayed) }
    if (shown == 0) ClText(if (p.isMe) "Your showcase is empty. Add games, links and achievements in Settings > Profile." else "Nothing in this showcase yet.", Cl.Roles.body, ClTone.Tertiary)

    // The rail: facts, server context, your note, the safety-number tick.
    val facts = buildList {
        p.timeZone?.let { tz -> runCatching { java.time.ZonedDateTime.now(java.time.ZoneId.of(tz)) }.getOrNull()?.let {
            add(ClIcons.Clock to "${chat.cipherline.nativeapp.design.A11y.clockText(it)} local time")
        } }
        p.friendsSince?.let { add(ClIcons.Friends to "Friends since ${monthLabel(it)}") }
        if (p.isMe && highFives > 0) add(ClIcons.Hand to "$highFives high-five${if (highFives == 1) "" else "s"} received")
    }
    if (anniv > 0) Row(Modifier.fillMaxWidth().background(Cl.Colors.glow.copy(alpha = .12f), RoundedCornerShape(12.dp)).padding(12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        LucideIcon("cake", 18.dp, Cl.Colors.glow); ClText(if (anniv == 1) "One year of friendship today" else "$anniv years of friendship today", Cl.Roles.body)
    }
    if (facts.isNotEmpty()) Section("About") {
        facts.forEach { (icon, text) ->
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClIcon(icon, 14.dp, Cl.Colors.muted); ClText(text, Cl.Roles.body, ClTone.Secondary)
            }
        }
    }
    ProfileNav.serverId.collectAsState().value?.let { sid -> ProfileServerContext(sid, p.userId, p.username, p.isMe) }
    if (!p.isMe) ProfileNoteField(p.userId)
    // Desktop ProfileCardVerified: read locally (never sent anywhere).
    if (!p.isMe && remember(p.userId, p.username) { runCatching { Core.engine.contactTrust(p.userId, p.username).level == "verified" }.getOrDefault(false) }) {
        Row(Modifier.fillMaxWidth().background(Cl.Colors.ok.copy(alpha = .10f), RoundedCornerShape(12.dp)).padding(12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            ClIcon(ClIcons.Verified, 18.dp, Cl.Colors.ok); ClText("You verified their safety number", Cl.Roles.body)
        }
    }
}

@Composable
private fun Section(title: String, locked: Boolean = false, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            if (locked) ClIcon(ClIcons.Lock, 11.dp, Cl.Colors.faint)
        }
        content()
    }
}

@Composable
private fun Chip(text: String, accent: Boolean = false, onClick: (() -> Unit)? = null, label: String? = null) {
    val shape = RoundedCornerShape(999.dp)
    Box(Modifier.background(if (accent) Cl.Colors.lume.copy(alpha = 0.14f) else profileCard(), shape)
        .border(1.dp, if (accent) Cl.Colors.lume.copy(alpha = 0.35f) else profileBorder(), shape).clip(shape)
        .let { m -> if (onClick != null) m.clickable(onClick = onClick).semantics { label?.let { contentDescription = it } } else m }
        .padding(horizontal = 10.dp, vertical = if (onClick != null) 6.dp else 4.dp)) {
        ClText(text, Cl.Roles.caption, if (accent) ClTone.Accent else ClTone.Secondary)
    }
}

private fun presenceOf(s: String): ClPresence = chat.cipherline.nativeapp.design.clPresenceOf(s)

/** "Last seen …" for an offline profile, else null (the presence line shows the shaped dot + label). */
private fun presenceLastSeen(p: UserProfileFfi): String? = if (p.status in setOf("online", "away", "dnd")) null else p.lastSeenAt?.let { lastSeen(it) }

/** Desktop formatLastSeen, short form. */
private fun lastSeen(iso: String): String {
    val t = runCatching { java.time.Instant.parse(iso) }.getOrNull() ?: return "Offline"
    val mins = java.time.Duration.between(t, java.time.Instant.now()).toMinutes()
    return when {
        mins < 1 -> "Last seen just now"
        mins < 60 -> "Last seen ${mins}m ago"
        mins < 24 * 60 -> "Last seen ${mins / 60}h ago"
        mins < 7 * 24 * 60 -> "Last seen ${mins / (24 * 60)}d ago"
        else -> "Last seen " + java.time.format.DateTimeFormatter.ofPattern("MMM d").format(t.atZone(java.time.ZoneId.systemDefault()))
    }
}

private fun monthLabel(ym: String): String = runCatching {
    java.time.YearMonth.parse(ym).format(java.time.format.DateTimeFormatter.ofPattern("MMM yyyy"))
}.getOrDefault(ym)

private fun parseHex(h: String): Color? = runCatching { Color(android.graphics.Color.parseColor(h)) }.getOrNull()

/** One screenshot picked for a report: its bytes (kept in memory only until sent) and a small preview. */
private class ReportShot(val name: String, val bytes: ByteArray, val thumb: android.graphics.Bitmap?)

/** Desktop `pickReportImages` for one picked file: the shot, or why it was refused. */
private fun readReportShot(context: android.content.Context, uri: android.net.Uri, existing: Int): Pair<ReportShot?, String?> {
    val name = runCatching {
        context.contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c -> if (c.moveToFirst()) c.getString(0) else null }
    }.getOrNull() ?: "That file"
    val max = 8 * 1024 * 1024
    if (existing >= 4) return null to "You can attach up to 4 images; $name was not added."
    val bytes = runCatching {
        context.contentResolver.openInputStream(uri)?.use { ins ->
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(64 * 1024)
            while (true) { val n = ins.read(buf); if (n < 0) break; out.write(buf, 0, n); if (out.size() > max) return null to "$name is larger than 8 MB." }
            out.toByteArray()
        }
    }.getOrNull() ?: return null to "$name could not be read."
    if (Core.engine.reportImageKind(bytes.copyOf(minOf(bytes.size, 16))).isEmpty()) return null to "$name is not a PNG, JPEG or WebP image."
    val thumb = runCatching {
        chat.cipherline.nativeapp.core.ImageGuard.decode(bytes, 256)
    }.getOrNull()
    return ReportShot(name, bytes, thumb) to null
}

/**
 * Desktop ReportModal for a person: Reason (required), Description, the verified message (with
 * "Also send the image"), an excerpt when it cannot be verified, and up to 4 screenshots. A
 * child-safety (CSAM) report takes NO images: the sheet says so and never offers the picker.
 * Everything sent was chosen by the reporter on this device.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ReportSheet(userId: String, username: String, snippet: String? = null, messageId: String? = null, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current
    var type by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var excerpt by remember { mutableStateOf(snippet ?: "") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var sent by remember { mutableStateOf(false) }
    var sentNote by remember { mutableStateOf<String?>(null) }
    val shots = remember { androidx.compose.runtime.mutableStateListOf<ReportShot>() }
    var shotProblems by remember { mutableStateOf<List<String>>(emptyList()) }
    var includeFile by remember { mutableStateOf(true) }
    val isCsam = type == "csam"
    // Message franking: can this message go as a VERIFIED report (desktop buildFrankedReport)?
    val proof = remember(messageId) { messageId?.let { runCatching { Core.engine.reportProof(it) }.getOrNull() } }
    val verified = proof?.verified == true
    // Stickers / custom emoji in the reported message that go with the report (desktop ReportEmojiList): the verified body, or the
    // excerpt as edited. Local read; the picture of a personal one is uploaded after the report exists.
    val sentText = if (verified) proof!!.preview else excerpt
    val emojiItems by produceState(emptyList<uniffi.cl_ffi.ReportEmojiItemFfi>(), messageId, sentText) {
        value = if (messageId == null) emptyList() else withContext(Dispatchers.Default) { runCatching { Core.engine.reportEmojiItems(messageId, sentText) }.getOrDefault(emptyList()) }
    }
    // The verified message's own file: "ok" = the image can go too, "type"/"size" = only its name, type and size reach the team.
    val fileState = remember(messageId, verified) { if (verified && messageId != null) runCatching { Core.engine.reportFileState(messageId) }.getOrDefault("") else "" }
    val picker = androidx.activity.compose.rememberLauncherForActivityResult(androidx.activity.result.contract.ActivityResultContracts.PickMultipleVisualMedia(4)) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        scope.launch {
            val problems = mutableListOf<String>()
            for (u in uris) {
                val (shot, why) = withContext(Dispatchers.IO) { readReportShot(context, u, shots.size) }
                if (shot != null) shots.add(shot) else if (why != null) problems.add(why)
            }
            shotProblems = problems
        }
    }
    val options = listOf(SdOption("", "Select a reason…")) + uniffi.cl_ffi.reportTypes().map { SdOption(it.value, it.label) }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDone)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDone: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            if (sent) {
                ClText("Report sent", Cl.Roles.modalTitle)
                ClText("Thank you for helping keep Cipherline safe.", Cl.Roles.body, ClTone.Secondary)
                ClText("Your report has been received. Our team will review it and take appropriate action.", Cl.Roles.body, ClTone.Secondary)
                sentNote?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary) }
                ClButton("Done", onDone)
                return@Column
            }
            ClText("Report $username", Cl.Roles.modalTitle)
            ClText("Tell our team what happened.", Cl.Roles.body, ClTone.Secondary)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
                ClIcon(ClIcons.ShieldCheck, 15.dp, ClHere.Colors.muted, modifier = Modifier.padding(top = 2.dp))
                ClText("Because messages are end-to-end encrypted, only you can see their content. The information you include here is what our team will have to review. False reports may result in action against your account.", Cl.Roles.bodySm, ClTone.Secondary)
            }
            SubLabel("Reason · Required")
            ClSelect(type, { type = it; error = null }, options, "Reason", Modifier.fillMaxWidth())
            ClInput(description, { description = it.take(2000) }, label = "Description · Optional", placeholder = "Briefly describe the violation…")
            if (verified) {
                // A verified message replaces the typed excerpt (which is not trusted).
                SubLabel("The message · Verified")
                ClText("This message is sent with a cryptographic proof that $username sent exactly this, so it cannot be changed or faked. Our team sees it as verified.", Cl.Roles.bodySm, ClTone.Secondary)
                ClText(proof!!.preview, Cl.Roles.body, modifier = Modifier.fillMaxWidth().background(Color.White.copy(alpha = 0.04f), RoundedCornerShape(8.dp)).padding(horizontal = 10.dp, vertical = 8.dp).heightIn(max = 120.dp))
                if (fileState == "ok" && !isCsam) {
                    chat.cipherline.nativeapp.design.ClCheckbox(includeFile, { includeFile = it }, label = "Also send the image from this message (checked against what was sent)")
                }
                if ((fileState == "type" || fileState == "size") && !isCsam) {
                    ClText(
                        (if (fileState == "size") "This image is too large to send with a report (over 8 MB), so our team will see only its name, type and size."
                        else "This file can’t be sent with a report, so our team will see only its name, type and size.") + " Add a screenshot below if it helps show what’s in it.",
                        Cl.Roles.bodySm, ClTone.Secondary,
                    )
                }
            } else {
                if (proof != null) ClText(proof.why, Cl.Roles.bodySm, ClTone.Careful)
                ClInput(excerpt, { excerpt = it.take(4000) }, label = "Content excerpt · " + (if (proof != null) "Unverified" else "Optional — paste what you saw"), placeholder = "Paste a message or describe content you received…")
            }
            if (emojiItems.isNotEmpty()) {
                SubLabel("Stickers and emoji in this message")
                for (item in emojiItems) {
                    Column(Modifier.fillMaxWidth()) {
                        ClText(":${item.name}:", Cl.Roles.body)
                        ClText(reportEmojiNote(item.source, item.state, isCsam), Cl.Roles.bodySm, ClTone.Secondary)
                    }
                }
            }
            if (isCsam) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
                    ClIcon(ClIcons.ShieldAlert, 15.dp, ClHere.Colors.flash, modifier = Modifier.padding(top = 2.dp))
                    ClText("Do not capture or upload images for a child-safety report. Our team gets what it needs from the report itself.", Cl.Roles.bodySm, ClTone.Careful)
                }
            } else {
                SubLabel("Screenshots · Optional — up to 4")
                if (shots.isNotEmpty()) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        shots.forEach { sh ->
                            Box(Modifier.size(76.dp)) {
                                val bmp = sh.thumb
                                if (bmp != null) Image(bmp.asImageBitmap(), sh.name, Modifier.size(72.dp).clip(RoundedCornerShape(8.dp)), contentScale = ContentScale.Crop)
                                else Box(Modifier.size(72.dp).clip(RoundedCornerShape(8.dp)).background(ClHere.Colors.surface))
                                Box(
                                    Modifier.align(Alignment.TopEnd).size(28.dp).clip(CircleShape).background(ClHere.Colors.abyss).border(1.dp, ClHere.Colors.border, CircleShape)
                                        .clickable { shots.remove(sh); shotProblems = emptyList() }.semantics { contentDescription = "Remove ${sh.name}" },
                                    contentAlignment = Alignment.Center,
                                ) { ClIcon(ClIcons.Close, 12.dp, ClHere.Colors.text) }
                            }
                        }
                    }
                }
                ClButton("Add a screenshot", {
                    picker.launch(androidx.activity.result.PickVisualMediaRequest(androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia.ImageOnly))
                }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = shots.size < 4 && !busy)
                shotProblems.forEach { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            }
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText(if (busy) "Sending…" else "Only what you include is sent", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.weight(1f))
                ClButton("Cancel", onDone, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !busy)
                ClButton(if (busy) "Submitting…" else "Submit report", {
                    if (type.isEmpty()) { error = "Please select a reason for the report."; return@ClButton }
                    scope.launch {
                        busy = true
                        error = null
                        runCatching {
                            if (messageId != null) Core.engine.reportMessage(userId, type, description.ifBlank { null }, messageId, excerpt.ifBlank { null })
                            else Core.engine.reportUser(userId, type, description.ifBlank { null }, excerpt.ifBlank { null })
                        }
                            .onSuccess { v ->
                                // Images go up AFTER the report exists; a failure never undoes the report.
                                var failed = 0
                                var total = 0
                                var emojiNote: String? = null
                                val rid = v.reportId
                                if (rid != null && !isCsam) {
                                    for (sh in shots.toList()) { total++; if (!Core.engine.reportAttachScreenshot(rid, sh.bytes)) failed++ }
                                    // The reported message's personal sticker / emoji pictures (only this device has their bytes; the
                                    // API checks each against its content-addressed id). Never undoes the report.
                                    if (messageId != null && emojiItems.any { it.state == "included" }) {
                                        val r = Core.engine.reportAttachEmoji(rid, messageId, sentText)
                                        val bad = r.failed.toInt()
                                        val n = (r.attached + r.failed).toInt()
                                        if (bad > 0) emojiNote = "$bad of $n sticker or emoji picture${if (n == 1) "" else "s"} could not be attached; our team will see ${if (bad == 1) "its name" else "their names"}."
                                    }
                                    if (fileState == "ok" && includeFile && messageId != null && v.evidence == "verified") {
                                        total++
                                        if (!Core.engine.reportAttachMessageFile(rid, messageId)) failed++
                                    }
                                }
                                val notes = mutableListOf<String>()
                                if (verified && v.evidence == "unverified") notes.add("The message could not be verified by the server, so it was filed as unverified text.")
                                if (failed > 0) notes.add("$failed of $total image${if (total == 1) "" else "s"} could not be attached.")
                                emojiNote?.let { notes.add(it) }
                                sentNote = notes.joinToString(" ").ifEmpty { null }
                                shots.clear()
                                sent = true
                            }
                            .onFailure { error = it.message?.removePrefix("Failed: ") ?: "Failed to submit report. Please try again." }
                        busy = false
                    }
                }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, enabled = !busy, modifier = Modifier.padding(start = 8.dp))
            }
        }
    }
}


private const val NOTE_MAX = 256

/**
 * Desktop ProfileNoteField: "Add a private note" → a note only you can see, saved when the field
 * loses focus (or the profile closes), encrypted and synced between your own devices.
 */
@Composable
private fun ProfileNoteField(userId: String) {
    var saved by remember(userId) { mutableStateOf(Core.engine.note(userId)) }
    var draft by remember(userId) { mutableStateOf(saved) }
    var open by remember(userId) { mutableStateOf(false) }
    var focused by remember { mutableStateOf(false) }
    val focus = remember { androidx.compose.ui.focus.FocusRequester() }
    // Follow the stored note when another device syncs a change (unless it is being edited).
    LaunchedEffect(userId) {
        Core.events.collect { e ->
            if (e is uniffi.cl_ffi.EngineEventFfi.OwnDataChanged && e.slot == "profile_notes") {
                val now = Core.engine.note(userId)
                if (now != saved) { if (!focused || draft == saved) draft = now; saved = now }
            }
        }
    }
    fun commit() {
        if (draft == saved) return
        val ok = runCatching { Core.engine.setNote(userId, draft) }.getOrDefault(false)
        if (ok) saved = Core.engine.note(userId).also { draft = it } else draft = saved
    }
    val latestCommit by androidx.compose.runtime.rememberUpdatedState(::commit)
    androidx.compose.runtime.DisposableEffect(userId) { onDispose { latestCommit() } }

    if (!open && saved.isEmpty()) {
        val shape = RoundedCornerShape(9.dp)
        Row(Modifier.border(1.dp, Cl.Colors.border, shape).clickable { open = true }
            .padding(horizontal = 10.dp, vertical = 6.dp).semantics { contentDescription = "Add a private note" },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClIcon(ClIcons.Edit, 13.dp, Cl.Colors.muted)
            ClText("Add a private note", Cl.Roles.caption, ClTone.Secondary)
        }
        return
    }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText("Private note", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            ClIcon(ClIcons.Lock, 11.dp, Cl.Colors.faint)
        }
        val shape = RoundedCornerShape(10.dp)
        Box(Modifier.fillMaxWidth().heightIn(min = 72.dp).background(profileCard(), shape)
            .border(1.dp, if (focused) Cl.Colors.lume else profileBorder(), shape).padding(horizontal = 10.dp, vertical = 8.dp)) {
            if (draft.isEmpty()) ClText("Only you can see this", Cl.Roles.body, ClTone.Tertiary)
            androidx.compose.foundation.text.BasicTextField(
                draft, { draft = it.take(NOTE_MAX) },
                textStyle = Cl.Roles.body.rn().copy(color = Cl.Colors.text),
                cursorBrush = androidx.compose.ui.graphics.SolidColor(Cl.Colors.lume),
                modifier = Modifier.fillMaxWidth().focusRequester(focus)
                    .onFocusChanged { val was = focused; focused = it.isFocused; if (was && !it.isFocused) commit() }
                    .semantics { contentDescription = "Private note. Only you can see this." },
            )
        }
        ClText("${draft.length}/$NOTE_MAX · encrypted on your devices, never on our servers", Cl.Roles.caption, ClTone.Tertiary)
    }
    LaunchedEffect(open) { if (open && saved.isEmpty()) runCatching { focus.requestFocus() } }
}

/**
 * Server context on a profile opened from a server — desktop `ProfileModal` with `roleCtx`: the
 * server nickname (editable by MANAGE_NICKNAMES, or by yourself with CHANGE_NICKNAME; blank = their
 * username) and the roles. Managers (MANAGE_ROLES) toggle role chips; everyone else sees them
 * read-only. The server enforces role hierarchy; a refusal puts the chip back and says why.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ProfileServerContext(serverId: String, userId: String, username: String, isMe: Boolean) {
    val scope = rememberCoroutineScope()
    val serverName = remember(serverId) { Core.engine.servers()?.firstOrNull { it.serverId == serverId }?.name ?: "this server" }
    val access = remember(serverId) { Core.engine.srvAccess(serverId) }
    val roles = remember(serverId) { Core.engine.srvRoles(serverId) }
    val member = remember(serverId, userId) { Core.engine.srvMembersFlat(serverId, "").firstOrNull { it.userId == userId } } ?: return
    var mine by remember(userId, member.roleIds) { mutableStateOf(member.roleIds.toSet()) }
    var error by remember { mutableStateOf<String?>(null) }
    var nickname by remember(userId, member.nickname) { mutableStateOf(member.nickname) }
    var editing by remember { mutableStateOf(false) }
    var draft by remember { mutableStateOf("") }
    var saving by remember { mutableStateOf(false) }
    var nickError by remember { mutableStateOf<String?>(null) }
    val nickFocus = remember { androidx.compose.ui.focus.FocusRequester() }
    val canNick = if (isMe) access.canChangeOwnNickname else access.canManageNicknames
    val held = roles.filter { it.roleId in mine }
    Column(Modifier.fillMaxWidth().background(profileCard(), RoundedCornerShape(14.dp)).padding(14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        ClText(serverName, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText("Server nickname", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            if (editing) {
                ClInput(draft, { draft = it.take(32) }, Modifier.fillMaxWidth().focusRequester(nickFocus).semantics { contentDescription = "Server nickname" }, placeholder = username)
                LaunchedEffect(Unit) { runCatching { nickFocus.requestFocus() } }
                nickError?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
                ClText("Leave blank to use their username.", Cl.Roles.caption, ClTone.Tertiary)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Cancel", { editing = false; nickError = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !saving)
                    ClButton("Save", {
                        scope.launch {
                            saving = true; nickError = null
                            val t = draft.trim()
                            runCatching { withContext(Dispatchers.IO) { Core.engine.srvSetNickname(serverId, userId, t) } }
                                .onSuccess { nickname = t.ifEmpty { null }; editing = false }
                                .onFailure { nickError = it.message?.removePrefix("Failed: ") ?: "Failed to update nickname" }
                            saving = false
                        }
                    }, size = ClButtonSize.Sm, loading = saving)
                }
            } else Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClText(nickname ?: "None", Cl.Roles.body, if (nickname == null) ClTone.Tertiary else ClTone.Secondary, modifier = Modifier.weight(1f))
                if (canNick) Box(Modifier.size(48.dp).clip(CircleShape).clickable { draft = nickname ?: ""; nickError = null; editing = true }
                    .semantics { contentDescription = "Edit nickname" }, contentAlignment = Alignment.Center) { ClIcon(ClIcons.Edit, 16.dp, Cl.Colors.muted) }
            }
        }
        if (roles.isNotEmpty() && (held.isNotEmpty() || access.canManageRoles)) Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText(if (access.canManageRoles) "Roles in $serverName" else "Roles · ${held.size}", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            // Role search (RoleSearch.kt): assigning, over ROLE_SEARCH_THRESHOLD roles; held roles stay listed.
            var roleQuery by remember { mutableStateOf("") }
            if (access.canManageRoles && showRoleSearch(roles.size)) RoleSearchField(roles.size, roleQuery, { roleQuery = it })
            val pickRoles = if (access.canManageRoles) filterRoles(roles, roleQuery, { it.name }, keep = { it.roleId in mine }) else roles
            if (access.canManageRoles && pickRoles.isEmpty()) NoRolesMatch(roleQuery)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                if (access.canManageRoles) pickRoles.forEach { r ->
                    val on = r.roleId in mine
                    chat.cipherline.nativeapp.design.ClChip(r.name, chat.cipherline.nativeapp.design.ClChipTone.Neutral, selected = on, leading = r.icon?.let { ic -> { RoleIconBadge(serverId, ic, 13.dp, decorative = true) } }, onClick = {
                        val prev = mine; mine = if (on) mine - r.roleId else mine + r.roleId; error = null
                        scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.srvSetRole(serverId, userId, r.roleId, !on) } }.onFailure { mine = prev; error = it.message?.removePrefix("Failed: ") ?: "Couldn't change that role." } }
                    })
                } else held.forEach { r -> ProfileRoleChip(serverId, r) }
            }
            error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
        }
    }
}

/** Desktop `pcd-role` pill (read-only profile): the role's colour as a dot and a tint, its own icon (13 px) between the dot and the name. */
@Composable
internal fun ProfileRoleChip(serverId: String, r: uniffi.cl_ffi.SrvRoleFfi) {
    val c = r.color?.let(::parseHex)
    val shape = RoundedCornerShape(999.dp)
    Row(Modifier.background((c ?: Color.White).copy(alpha = if (c != null) .12f else .06f), shape).padding(horizontal = 10.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        // Gradient roles: the dot is the 135° gradient (desktop roleSwatchBackground).
        Box(Modifier.size(8.dp).then(if (c != null) Modifier.background(roleSwatchBrush(c, r.secondaryColor?.let(::parseHex)), CircleShape) else Modifier.background(Color.White.copy(alpha = .35f), CircleShape)))
        r.icon?.let { RoleIconBadge(serverId, it, 13.dp, decorative = true) }
        ClText(r.name, Cl.Roles.caption, color = c ?: Cl.Colors.text.copy(alpha = .8f))
    }
}
