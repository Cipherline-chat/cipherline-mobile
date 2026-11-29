package chat.cipherline.nativeapp.ui

import androidx.compose.ui.draw.alpha
import androidx.compose.foundation.interaction.collectIsPressedAsState
import chat.cipherline.nativeapp.design.lumeUi
import chat.cipherline.nativeapp.design.borderStrong
import chat.cipherline.nativeapp.design.clFocusRing
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.runtime.collectAsState
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.avatarColor
import chat.cipherline.nativeapp.design.clSpring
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
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.runtime.State
import androidx.compose.foundation.lazy.LazyColumn
import chat.cipherline.nativeapp.design.clAnimateItem
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.glowText
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ServerFfi
import uniffi.cl_ffi.ServerLayoutFfi

// The Servers space, as the mobile app laid it out (cipherline-mobile `space/RailColumn.tsx` +
// `ServerColumn.tsx`, from the prototype's `ServerSpace`): a 66 dp server rail on the left — the
// swaying mark, a sunken track of 46 dp tiles with ONE lume selection tile that springs between
// them, unread badges, a "+" to join — and the selected server's column on the right: the name
// (Fredoka 600 21) over its channel list (desktop `ServerChannelList.tsx`: collapsible
// categories, #/emoji channel rows, unread badges).

private val CategoryStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 11.sp, lineHeight = 14.sp, letterSpacing = 0.99.sp)
private val ChannelStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 15.sp, lineHeight = 20.sp)
private val ServerNameStyle = TextStyle(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(600), fontSize = 21.sp, lineHeight = 26.sp, letterSpacing = (-0.3).sp)
private val TileInitials = TextStyle(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(600), fontSize = 13.sp, lineHeight = 16.sp)
private val BadgeText = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 10.sp, lineHeight = 12.sp)

private fun initials(name: String) = name.split(' ', '-', '_').filter { it.isNotBlank() }.take(2).joinToString("") { it.first().uppercase() }.ifBlank { "?" }

private const val RAIL_WIDTH = 66
private const val TILE = 46
private const val TILE_GAP = 6
private const val TRACK_PAD = 6
private const val LAST_SERVER_KEY = "servers.last_selected"

@Composable
fun ServersScreen(sub: String?, bottom: Dp, onOpenChannel: (ServerFfi, ChannelFfi) -> Unit, onSettings: () -> Unit = {}) {
    chat.cipherline.nativeapp.core.RecompProbe("ServersScreen")
    // speed round: the first frame's servers / rail / last selection come from the launch prefetch (memory); a miss reads them on a worker below ("Loading your
    // servers…" is the existing null state). Nothing here calls the core from a `remember {}` initializer on the main thread any more.
    val seed = remember { chat.cipherline.nativeapp.core.LaunchPrefetch.peekHome() }
    var servers by remember { mutableStateOf(seed?.servers) }
    var failed by remember { mutableStateOf(false) }
    var selectedId by rememberSaveable { mutableStateOf(seed?.lastServer) }
    var joining by remember { mutableStateOf(false) }
    var creating by remember { mutableStateOf(false) }
    var plusMenu by remember { mutableStateOf(false) }
    var menuFor by remember { mutableStateOf<ServerFfi?>(null) }
    var folderFor by remember { mutableStateOf<String?>(null) }
    var rail by remember { mutableStateOf(seed?.rail ?: emptyList()) }
    LaunchedEffect(Unit) {
        if (seed == null) {
            val (s0, r0, last) = withContext(Dispatchers.IO) { Triple(runCatching { Core.engine.servers() }.getOrNull(), runCatching { Core.engine.railLayout() }.getOrDefault(emptyList()), runCatching { Core.engine.setting(LAST_SERVER_KEY) }.getOrNull()) }
            if (servers == null) servers = s0
            if (rail.isEmpty()) rail = r0
            if (selectedId == null) selectedId = last
        }
    }
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    // The collector starts FIRST: events fired while the first refresh is in flight (a re-sign-in opens the gateway at
    // the same moment) used to be missed, leaving the rail layout of the previous session (daily-fixes #1: 2 of 5 servers).
    // Badges ride on ServerFfi (core: desktop resolveBadge over the cached channel counts). perf-1: only while this page can be seen, <= 3x/s.
    RefreshOnEventsWhileVisible({ it is EngineEventFfi.ServersChanged || it is EngineEventFfi.ConversationsChanged }) {
        servers = withContext(Dispatchers.IO) { Core.engine.servers() }
        rail = withContext(Dispatchers.IO) { runCatching { Core.engine.railLayout() }.getOrDefault(rail) }
    }
    LaunchedEffect(Unit) {
        launch {
            Core.events.collect {
                // (The servers / rail re-read on ServersChanged / ConversationsChanged is RefreshOnEventsWhileVisible below, perf-1.)
                // Kicked / banned / deleted (desktop `server:removed` toast): say why; the core already cleaned up.
                if (it is EngineEventFfi.ServerRemoved) {
                    val what = when (it.reason) { "kick" -> "You were removed from ${it.serverName.ifBlank { "a server" }}"; "ban" -> "You were banned from ${it.serverName.ifBlank { "a server" }}"; "deleted" -> "${it.serverName.ifBlank { "A server" }} was deleted"; else -> "You were removed from ${it.serverName.ifBlank { "a server" }}" }
                    android.widget.Toast.makeText(ctx, what, android.widget.Toast.LENGTH_LONG).show()
                    if (selectedId == it.serverId) selectedId = null
                }
            }
        }
        runCatching { Core.engine.refreshServers() }.onSuccess { servers = it; failed = false; rail = withContext(Dispatchers.IO) { runCatching { Core.engine.railLayout() }.getOrDefault(rail) } }.onFailure { failed = servers == null }
        // Server unread / mention counts: what the server says is unread, once at start.
        runCatching { Core.engine.syncUnreadChannels() }
    }
    val list = servers.orEmpty()
    val selected = list.firstOrNull { it.serverId == selectedId } ?: list.firstOrNull()
    fun select(id: String) { selectedId = id; scope.launch(Dispatchers.IO) { runCatching { Core.engine.setSetting(LAST_SERVER_KEY, id) } } }
    // "Go to Server" (invite card / link) while this tab is already showing.
    val goTo by ChatNav.selectServer.collectAsState()
    LaunchedEffect(goTo) { goTo?.let { select(it); ChatNav.selectServer.value = null } }
    var membersFor by remember { mutableStateOf<ServerFfi?>(null) }
    var settingsFor by remember { mutableStateOf<ServerFfi?>(null) }
    var createRequest by remember { mutableStateOf(0) }
    menuFor?.let { s -> ServerMenuSheet(s, rail, onDismiss = { menuFor = null }, onLeft = { if (selectedId == s.serverId) selectedId = null }, onMembers = { membersFor = s }, onSettings = { settingsFor = s },
        onCreate = if (s.serverId == selected?.serverId) ({ createRequest++ }) else null) }
    // ui-3 #4 (owner 2026-11-17): the title bar's Server Options button opens JUST Server Options (desktop's
    // title-bar SlidersHorizontal → ServerMemberOptionsModal), not the rail's long-press menu (which stays as it is).
    var optionsFor by remember { mutableStateOf<ServerFfi?>(null) }
    optionsFor?.let { s -> ServerOptionsSheet(s, onDismiss = { optionsFor = null }, onGone = { optionsFor = null; if (selectedId == s.serverId) selectedId = null }) }
    // Server Settings from the menu sheet: a page in the stack (the sheet closes first).
    // srv-settings: no swipe-back while the settings landing has unsaved edits (it asks "Discard changes?" instead).
    var settingsDirty by remember { mutableStateOf(false) }
    chat.cipherline.nativeapp.design.PushPageOf({ settingsFor }, onBack = { settingsFor = null }, swipeBack = { !settingsDirty }) { s -> androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalCurrentServerId provides s.serverId) { ServerSettingsScreen(s, onDismiss = { settingsFor = null }, onDirty = { settingsDirty = it }) } }
    folderFor?.let { fid -> rail.firstOrNull { it.id == fid && it.kind == "folder" }?.let { FolderSheet(it, list, onDismiss = { folderFor = null }, onSelect = { id -> folderFor = null; select(id) }, onMenu = { s -> menuFor = s }) } ?: run { folderFor = null } }
    // Full-screen page (slides in, swipes back) — design/PageStack.kt.
    chat.cipherline.nativeapp.design.PushPageOf({ membersFor }, onBack = { membersFor = null }) { s -> androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalCurrentServerId provides s.serverId) { ServerMembersScreen(s.serverId, s.name) { membersFor = null } } }
    if (joining) JoinServerDialog(onDismiss = { joining = false }, onJoined = { id -> joining = false; if (id.isNotEmpty()) select(id) }, onCreate = { joining = false; creating = true })
    if (creating) CreateServerDialog(onDismiss = { creating = false }, onCreated = { id -> creating = false; select(id) })
    if (plusMenu) PlusSheet(onDismiss = { plusMenu = false }, onJoin = { plusMenu = false; joining = true }, onCreate = { plusMenu = false; creating = true })

    // rail-banner (owner 2026-11-16): the open server's banner spans the WHOLE width — over the rail
    // too, where it fades into the rail — and fills the header down behind the name. It is drawn
    // once, here, under both columns, at the header's measured height (status bar + masthead; 0
    // status bar when the app's top banner slot took it, so everything starts under the slot).
    val density = androidx.compose.ui.platform.LocalDensity.current
    val appCtx = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(Unit) { withContext(Dispatchers.IO) { Masthead.init(appCtx) } }
    // Geometry is MEASURED, in window coordinates, not derived from inset values: with the top
    // banner slot showing, a status-bar Spacer here and one in the header disagreed (the slot's
    // consumeWindowInsets), and the rail landed ~90 dp below the title row.
    var statusPx by remember { mutableStateOf(0) }
    var boxTop by remember { mutableStateOf(0f) }
    var mastTop by remember { mutableStateOf(-1f) }     // the masthead box (under the status bar), window px
    var mastBottom by remember { mutableStateOf(-1f) }
    val landscape = androidx.compose.ui.platform.LocalConfiguration.current.orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE
    val banner = selected?.takeIf { it.bannerAttachment != null }
    val m = Masthead.of(landscape)
    val measured = selected != null && mastTop >= 0f
    val statusDp = with(density) { if (measured) (mastTop - boxTop).coerceAtLeast(0f).toDp() else statusPx.toDp() }
    val headerDp = with(density) { if (measured) (mastBottom - boxTop).toDp() else 0.dp }.let { if (it > statusDp) it else statusDp + m.height }
    val headerPx = with(density) { headerDp.roundToPx() }
    // The rail's fade = the header's (same top, bottom, curve, colour); its first tile sits level
    // with the title row (the bottom 48 dp of the header) and emerges from under the fade.
    // ui-4: the fade starts at the very top of the banner (under the status bar), not at the masthead's top edge.
    val fadeTop = 0.dp
    val firstTile = (headerDp - 2.dp - 47.dp).coerceAtLeast(statusDp + 8.dp)
    // Every server has a masthead now: a banner, or (no banner) the drifting dots — same height, same fade.
    val railTop = if (selected != null) RailTop(fadeTop, headerDp, statusDp, firstTile, firstTile - 6.dp, banner = true)
        else RailTop(statusDp, statusDp, statusDp, statusDp + 8.dp, statusDp + 4.dp, banner = false)
    androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalCurrentServerId provides selected?.serverId) {
    Box(Modifier.fillMaxSize().onGloballyPositioned { boxTop = it.positionInWindow().y }) {
    androidx.compose.foundation.layout.Spacer(Modifier.windowInsetsTopHeight(WindowInsets.statusBars).onSizeChanged { statusPx = it.height })
    // Same horizontal insets as the columns: in landscape the strip beside a side cutout / nav bar
    // showed the banner with a hard bottom edge and no fade (nothing to fade into there).
    val mastMod = Modifier.windowInsetsPadding(androidx.compose.foundation.layout.WindowInsets.displayCutout.union(androidx.compose.foundation.layout.WindowInsets.navigationBars).only(androidx.compose.foundation.layout.WindowInsetsSides.Horizontal)).fillMaxWidth().height(with(density) { headerPx.toDp() })
    if (banner != null && headerPx > 0) MastheadBanner(banner, mastMod)
    // Owner 2026-11-16: no banner → "some sort of dots that kinda just float around up there".
    else if (selected != null && headerPx > 0) MastheadDots(selected.serverId, mastMod)
    Row(Modifier.fillMaxSize().windowInsetsPadding(androidx.compose.foundation.layout.WindowInsets.displayCutout.union(androidx.compose.foundation.layout.WindowInsets.navigationBars).only(androidx.compose.foundation.layout.WindowInsetsSides.Horizontal))) {
        ServerRailPane(list, rail, selected?.serverId, bottom, railTop, onSelect = ::select, onPlus = { plusMenu = true }, onMenu = { menuFor = it }, onFolder = { folderFor = it },
            onMenuCancel = { menuFor = null; folderFor = null },
            onChanged = { scope.launch { rail = withContext(Dispatchers.IO) { runCatching { Core.engine.railLayout() }.getOrDefault(rail) } } })
        Box(Modifier.weight(1f).fillMaxHeight()) {
            when {
                selected != null -> ServerColumn(selected, bottom, onSettings, onOpenServer = ::select, onOpenChannel = { onOpenChannel(selected, it) }, onMenu = { optionsFor = selected }, onMasthead = { t, b -> mastTop = t; mastBottom = b }, createRequest = createRequest)
                else -> Column(Modifier.fillMaxSize().statusBarsPadding()) {
                    Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 8.dp, top = 12.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                        ClText("Servers", ServerNameStyle, modifier = Modifier.weight(1f))
                    }
                    when {
                        servers == null && failed -> ClEmptyState("Couldn't load your servers", "We can't reach the server right now. We'll keep trying.")
                        servers == null -> ClText("Loading your servers…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(20.dp))
                        // usertest3: the empty state offers both actions itself (was "tap + in the rail": a dead end to read).
                        else -> ClEmptyState("No servers yet", "Join one with an invite link, or create your own.", action = {
                            Column(Modifier.widthIn(max = 280.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                chat.cipherline.nativeapp.design.ClButton("Create a server", { creating = true }, Modifier.fillMaxWidth(), fullWidth = true)
                                chat.cipherline.nativeapp.design.ClButton("Join with an invite", { joining = true }, Modifier.fillMaxWidth(), variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, fullWidth = true)
                            }
                        })
                    }
                }
            }
        }
    }
    }
    }
}

/**
 * The masthead's geometry (rail-banner lane). [height]: banner area under the status bar on the
 * server column, the title row sitting in its lower fade (the rail's fade is the same one).
 * [railSolid] / [railFade] are unused (kept 0) since the rail shares the header's fade.
 */
internal data class Masthead(val height: Dp, val railSolid: Dp, val railFade: Dp) {
    companion object {
        // Header height under the status bar: 60 / 76 / 96 dp (the title row is the bottom 48).
        // Owner 2026-11-16 ("Amazing that looks great"): 60 dp. The switch stays as a DEBUG-ONLY
        // affordance (debuggable builds: hold the server name); release builds always use 60. The owner has not picked yet,
        // so it stays switchable — hold the server's name to cycle (persisted in the engine setting
        // `servers.masthead`); REMOVE the switch once he chooses. Default A (least dead space).
        var variant by androidx.compose.runtime.mutableIntStateOf(0)
        var debuggable = false
        fun init(ctx: android.content.Context) {
            debuggable = (ctx.applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE) != 0
            variant = if (debuggable) runCatching { Core.engine.setting("servers.masthead")?.toInt() }.getOrNull() ?: 0 else 0
        }
        fun cycle() { if (!debuggable) return; variant = (variant + 1) % HEIGHTS.size; runCatching { Core.engine.setSetting("servers.masthead", variant.toString()) } }
        fun of(landscape: Boolean): Masthead = if (landscape) Masthead(64.dp, 0.dp, 0.dp) else Masthead(HEIGHTS[variant.coerceIn(0, HEIGHTS.size - 1)].dp, 0.dp, 0.dp)
        /** Owner 2026-11-16: "the banner picture seems a little tall": a compact strip, at most the old A (96). */
        // Owner 2026-11-17: "I'd like the top banners to have more vertical space" (but not the first, tallest
        // round): 84 default; 76 / 92 compared; 60 = the previous height.
        // ui-3 #10 (owner 2026-11-17, phone feedback on 561f9bc): "still wants it taller" → 108 default
        // (the rail and the channel list follow the measured header); 84 = the previous default.
        val HEIGHTS = listOf(108, 84, 96, 60)
    }
}

/**
 * The open server's banner across the whole width (rail + column), cropped to fill (no status-bar
 * scrim since ui-3 #9: the status-bar icons adapt instead). The column's legibility treatment is the header's own (ServerColumn);
 * the rail's fade is the rail's background (ServerRailPane). Animated banners animate
 * (ClAnimatedPicture, priority: it is the open server's masthead).
 */
@Composable
private fun MastheadBanner(server: ServerFfi, modifier: Modifier) {
    // ui-3 #9 (owner 2026-11-17): NO scrim under the status bar. The clock and icons take the tone that reads on
    // the banner's own top strip instead (design/StatusBarTone.kt): a white banner gets dark icons. The strip is
    // what lands under the bar after the centre crop; 0 high (the top banner slot / call bar took the inset) = no ask.
    val att = server.bannerAttachment
    var bmp by remember(att) { mutableStateOf(ServerImages.cached(att)) }
    LaunchedEffect(att) { if ((bmp == null || chat.cipherline.nativeapp.design.AnimatedMedia.needsBytes(att)) && att != null) bmp = ServerImages.load(server.serverId, att, true) }
    var box by remember { mutableStateOf(androidx.compose.ui.unit.IntSize.Zero) }
    var strip by remember { mutableStateOf(0) }
    var lum by remember(att) { mutableStateOf<Float?>(null) }
    LaunchedEffect(att, bmp, box, strip) {
        val b = bmp ?: return@LaunchedEffect
        lum = chat.cipherline.nativeapp.design.StatusBarTone.topStripLuminance(att ?: server.serverId, b, box.width, box.height, strip)
    }
    chat.cipherline.nativeapp.design.StatusBarTone.Request(dark = lum?.let { chat.cipherline.nativeapp.design.StatusBarTone.wantsDarkIcons(it) } == true, active = strip > 0)
    Box(modifier.onSizeChanged { box = it }) {
        bmp?.let { chat.cipherline.nativeapp.design.ClAnimatedPicture(att, it, Modifier.matchParentSize(), priority = true, filterQuality = androidx.compose.ui.graphics.FilterQuality.High) }
        androidx.compose.foundation.layout.Spacer(Modifier.fillMaxWidth().windowInsetsTopHeight(WindowInsets.statusBars).onSizeChanged { strip = it.height })
    }
}

/**
 * The masthead of a server WITHOUT a banner: a handful of slow, low-contrast dots drifting where the
 * banner would be, tinted from the server's colour. One Canvas; still (static dots) under Reduce
 * Motion or when the app is in the background. The header's / rail's fade blends it into the surface.
 */
private const val DOTS_RUN_S = 15f

@Composable
private fun MastheadDots(serverId: String, modifier: Modifier) {
    val tint = chat.cipherline.nativeapp.design.avatarColor(serverId)
    val still = LocalReduceMotion.current
    val active = chat.cipherline.nativeapp.design.rememberAmbientActive()
    val seeds = remember(serverId) {
        val r = java.util.Random(serverId.hashCode().toLong())
        // Owner 2026-11-16 round 3: "too faint" — ~2.5x the opacity, a wider size range (about one dot in
        // four is a big one with a soft glow), same slow drift and tint.
        List(18) {
            val big = r.nextFloat() < 0.25f
            floatArrayOf(r.nextFloat(), r.nextFloat(), if (big) 3.2f + r.nextFloat() * 1.6f else 1.4f + r.nextFloat() * 1.6f,
                0.28f + r.nextFloat() * 0.40f, r.nextFloat() * 6.28f, 0.6f + r.nextFloat(), if (big) 1f else 0f)
        }
    }
    var t by remember { mutableStateOf(0f) }
    LaunchedEffect(still, active) {
        if (still || !active) return@LaunchedEffect
        val start = androidx.compose.runtime.withFrameNanos { it } - (t * 1e9f).toLong()
        // Decorative motion is BOUNDED (design/Ambient.kt): this clock used to run for as long as the page was visible, redrawing the whole
        // window every frame (and re-blurring the nav pill's glass under it) with nobody touching anything. gestures-perf: drift for
        // DOTS_RUN_S after the page appears, then hold still; coming back to the page (or the app) re-arms it.
        val until = t + DOTS_RUN_S
        while (t < until) { t = (androidx.compose.runtime.withFrameNanos { it } - start) / 1e9f }
    }
    Canvas(modifier) {
        val dp = 1.dp.toPx()
        for (sd in seeds) {
            val x0 = sd[0]; val y0 = sd[1]; val rad = sd[2]; val a = sd[3]; val ph = sd[4]; val sp = sd[5]
            val x = (x0 * size.width + kotlin.math.sin(t * 0.13f * sp + ph) * 22f * dp + t * 3f * sp * dp).mod(size.width)
            val y = y0 * size.height + kotlin.math.cos(t * 0.11f * sp + ph) * 10f * dp
            val tw = 0.75f + 0.25f * kotlin.math.sin(t * 0.5f * sp + ph)
            val c = if (sd[5] > 1.2f) tint else Cl.Colors.lume
            // The big ones carry a soft glow: two wider, fainter discs under the dot (no blur, no shader).
            if (sd[6] > 0f) { drawCircle(c, rad * 3.0f * dp, Offset(x, y), alpha = a * tw * 0.10f); drawCircle(c, rad * 1.9f * dp, Offset(x, y), alpha = a * tw * 0.20f) }
            drawCircle(c, rad * dp, Offset(x, y), alpha = (a * tw).coerceAtMost(1f))
        }
    }
}

/** The last channel list / layout / access of each server, so switching to one draws at once and refreshes behind it (cleared with the account). */
internal object ServerPaneCache {
    val layouts = java.util.concurrent.ConcurrentHashMap<String, ServerLayoutFfi>()
    val lists = java.util.concurrent.ConcurrentHashMap<String, uniffi.cl_ffi.ChannelListFfi>()
    val trees = java.util.concurrent.ConcurrentHashMap<String, uniffi.cl_ffi.ChannelTreeFfi>()
    val access = java.util.concurrent.ConcurrentHashMap<String, uniffi.cl_ffi.SettingsAccessFfi>()
    /** speed round: the last batched `server_open` of each server (the launch prefetch fills the selected one), and the collapsed headers it was read with. */
    val opens = java.util.concurrent.ConcurrentHashMap<String, uniffi.cl_ffi.ServerOpenFfi>()
    val collapsed = java.util.concurrent.ConcurrentHashMap<String, Set<String>>()
    private val openedAt = java.util.concurrent.ConcurrentHashMap<String, Long>()
    /** True when [serverId]'s cached server_open is younger than [maxMs] (the pane then does not read it again: the launch prefetch just did). */
    fun fresh(serverId: String, maxMs: Long) = openedAt[serverId]?.let { android.os.SystemClock.elapsedRealtime() - it <= maxMs } == true
    fun clear() { layouts.clear(); lists.clear(); trees.clear(); access.clear(); opens.clear(); collapsed.clear(); openedAt.clear() }
    /** Remember one server_open (layout, tree, access + the rest) so the pane draws from it at once. */
    fun remember(serverId: String, o: uniffi.cl_ffi.ServerOpenFfi, collapsedIds: Set<String>) {
        opens[serverId] = o; collapsed[serverId] = collapsedIds; openedAt[serverId] = android.os.SystemClock.elapsedRealtime()
        o.layout?.let { layouts[serverId] = it }; o.tree?.let { trees[serverId] = it }; access[serverId] = o.access
    }
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun ServerColumn(server: ServerFfi, bottom: Dp, onSettings: () -> Unit, onOpenServer: (String) -> Unit = {}, onOpenChannel: (ChannelFfi) -> Unit, onMenu: () -> Unit = {}, onMasthead: (Float, Float) -> Unit = { _, _ -> }, createRequest: Int = 0) =
    ProvideMuteView(server.serverId) { ProvideRosterSnaps(server.serverId) { ServerColumnBody(server, bottom, onSettings, onOpenServer, onOpenChannel, onMenu, onMasthead, createRequest) } }

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun ServerColumnBody(server: ServerFfi, bottom: Dp, onSettings: () -> Unit, onOpenServer: (String) -> Unit = {}, onOpenChannel: (ChannelFfi) -> Unit, onMenu: () -> Unit = {}, onMasthead: (Float, Float) -> Unit = { _, _ -> }, createRequest: Int = 0) {
    chat.cipherline.nativeapp.core.RecompProbe("ServerColumnBody")
    // Everything the engine is asked for here is read on a background thread and remembered per server: a core
    // call on the UI thread waits for the store lock, which a sync holds for seconds (daily-fixes: 200 ms frames).
    var layout by remember(server.serverId) { mutableStateOf<ServerLayoutFfi?>(ServerPaneCache.layouts[server.serverId]) }
    // The list as a tree (sub-categories + dividers; subcategories lane, ChannelTree.kt): core `server_channel_tree`.
    var tree by remember(server.serverId) { mutableStateOf(ServerPaneCache.trees[server.serverId]) }
    // speed round (lane D twin): the pane's first read is ONE batched `server_open` (layout, tree, access, invite bit, unread anchors, collapsed rollups and the
    // per-channel "none" overrides: it was ~6 separate calls, one of them per text channel). `opened` is the last answer; the effects below take their values from it
    // when what they would read is exactly what it was made from, and only fall back to their own reads for a change made since (a channel menu, a collapse).
    var opened by remember(server.serverId) { mutableStateOf(ServerPaneCache.opens[server.serverId]) }
    var openedCollapsed by remember(server.serverId) { mutableStateOf(ServerPaneCache.collapsed[server.serverId]) }
    fun applyOpen(o: uniffi.cl_ffi.ServerOpenFfi, c: Set<String>) {
        ServerPaneCache.remember(server.serverId, o, c)
        opened = o; openedCollapsed = c
        o.layout?.let { layout = it }
        o.tree?.let { tree = it }
    }
    remember(server.serverId) { chat.cipherline.nativeapp.core.PerfMarks.launch("servers pane first composition layout=${layout != null} tree=${tree != null}") }
    LaunchedEffect(server.serverId, tree != null) { if (tree != null) { androidx.compose.runtime.withFrameNanos { }; chat.cipherline.nativeapp.core.PerfMarks.launch("servers pane first frame with channels") } }
    var failed by remember(server.serverId) { mutableStateOf(false) }
    // G41: collapse state persists per server across restarts (desktop `cipherline_category_collapsed_*`).
    // (Read / written on IO: the engine's settings lock can be held by a sync for seconds on a slow device.)
    var collapsed by remember(server.serverId) { mutableStateOf(ServerPaneCache.collapsed[server.serverId] ?: setOf<String>()) }
    val listState = androidx.compose.foundation.lazy.rememberLazyListState()
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    fun setCollapsed(next: Set<String>) { collapsed = next; scope.launch(Dispatchers.IO) { saveCollapsed(server.serverId, next) } }
    val still = LocalReduceMotion.current
    var access by remember(server.serverId) { mutableStateOf<uniffi.cl_ffi.SettingsAccessFfi?>(ServerPaneCache.access[server.serverId]) }
    var showSettings by remember(server.serverId) { mutableStateOf(false) }
    // Invite People in the title bar (desktop: canCreateInvite).
    var canInvite by remember(server.serverId) { mutableStateOf(false) }
    LaunchedEffect(server.serverId) {
        val c = withContext(Dispatchers.IO) { loadCollapsed(server.serverId) }
        collapsed = c
        // The launch prefetch (or a refresh a moment ago) already read this exact open: use it instead of reading again.
        val have = ServerPaneCache.opens[server.serverId]
        val o = if (have != null && ServerPaneCache.collapsed[server.serverId] == c && ServerPaneCache.fresh(server.serverId, 8_000)) have
            else withContext(Dispatchers.IO) { Core.engine.serverOpen(server.serverId, c.toList()) }
        if (o !== have || opened == null) applyOpen(o, c)
        access = o.access; canInvite = o.canCreateInvite
    }
    var inviting by remember(server.serverId) { mutableStateOf(false) }
    if (inviting) InvitePeopleSheet(server) { inviting = false }
    var editChannel by remember(server.serverId) { mutableStateOf<ChannelEditTarget?>(null) }
    // Server Settings (the header gear) and the channel editor are pages in the stack. smooth-android: their flags are read inside
    // PushPageOf / PushPageIf, so opening or closing one no longer recomposes this column and every visible channel row.
    var settingsDirty by remember(server.serverId) { mutableStateOf(false) }
    chat.cipherline.nativeapp.design.PushPageIf({ showSettings }, onBack = { showSettings = false }, swipeBack = { !settingsDirty }) { ServerSettingsScreen(server, onDismiss = { showSettings = false }, onDirty = { settingsDirty = it }) }
    var editDirty by remember(server.serverId) { mutableStateOf(false) }
    // Channel flows (docs/design/channel-flows.md): create / settings pages, Organise, and a failed-override fix-up.
    var organise by remember(server.serverId) { mutableStateOf(false) }
    var fixAccess by remember(server.serverId) { mutableStateOf<Pair<ChannelFfi, String>?>(null) }
    val organiseFor by ChannelFlowsNav.organise.collectAsState()
    LaunchedEffect(organiseFor) { if (organiseFor == server.serverId) { organise = true; ChannelFlowsNav.organise.value = null } }
    chat.cipherline.nativeapp.design.PushPageOf({ editChannel }, onBack = { editChannel = null }, swipeBack = { !editDirty }) {
        ChannelEditorDialog(server, it, onDismiss = { editChannel = null }, onDirty = { d -> editDirty = d }, onOpenChannel = onOpenChannel, onCreateAnother = { t -> editChannel = t }, onFixAccess = { ch, msg -> fixAccess = ch to msg })
    }
    chat.cipherline.nativeapp.design.PushPageOf({ fixAccess }, onBack = { fixAccess = null }) { (ch, msg) -> ChannelSettingsPage(server, ch, onDismiss = { fixAccess = null }, startOnAccess = msg) }
    chat.cipherline.nativeapp.design.PushPageIf({ organise }, onBack = { organise = false }) { OrganisePage(server, onDismiss = { organise = false }) }
    // Sub-categories + dividers (ChannelTree.kt): category / sub-category editor, divider editor, menus, Move…, deletes.
    var editCategory by remember(server.serverId) { mutableStateOf<CategoryEditTarget?>(null) }
    var catDirty by remember(server.serverId) { mutableStateOf(false) }
    chat.cipherline.nativeapp.design.PushPageOf({ editCategory }, onBack = { editCategory = null }, swipeBack = { !catDirty }) { CategoryEditorDialog(server, it, onDismiss = { editCategory = null }, onDirty = { d -> catDirty = d }, onOrganise = { organise = true }) }
    var editDivider by remember(server.serverId) { mutableStateOf<DividerEditTarget?>(null) }
    var divDirty by remember(server.serverId) { mutableStateOf(false) }
    chat.cipherline.nativeapp.design.PushPageOf({ editDivider }, onBack = { editDivider = null }, swipeBack = { !divDirty }) { DividerEditorPage(server, it, onDismiss = { editDivider = null }, onDirty = { d -> divDirty = d }) }
    var menuKey by remember(server.serverId) { mutableStateOf<String?>(null) }
    var moveKey by remember(server.serverId) { mutableStateOf<String?>(null) }
    var createMenu by remember(server.serverId) { mutableStateOf(false) }
    var addWhere by remember(server.serverId) { mutableStateOf<String?>(null) }
    // "Create…" moved from the title bar into the server menu (desktop: right-click on the list).
    LaunchedEffect(createRequest) { if (createRequest > 0 && tree?.canManage == true) createMenu = true }
    var deleteCat by remember(server.serverId) { mutableStateOf<uniffi.cl_ffi.CategoryFfi?>(null) }
    var deleteDiv by remember(server.serverId) { mutableStateOf<uniffi.cl_ffi.DividerFfi?>(null) }
    val treeActs = TreeActions(
        createChannel = { cid -> editChannel = ChannelEditTarget(null, cid, "text") },
        createCategory = { editCategory = CategoryEditTarget(null) },
        createSub = { pid -> editCategory = CategoryEditTarget(null, parentId = pid) },
        addDivider = { cid ->
            val callsCat = cid?.let { id -> tree?.callsRows?.firstOrNull { it.header?.categoryId == id }?.header }
            editDivider = if (callsCat != null) DividerEditTarget(cid, callsCat.name, null, calls = true)
            else DividerEditTarget(cid, cid?.let { id -> tree?.let { t -> treeKeyLabel(t, if (t.categories.any { it.category.categoryId == id }) "cat:$id" else "sub:$id") } }, null)
        },
        createCallsChannel = { cid -> editChannel = ChannelEditTarget(null, cid, "huddle") },
        createCallsCategory = { editCategory = CategoryEditTarget(null, calls = true) },
        addCallsDivider = { cid -> editDivider = DividerEditTarget(cid, cid?.let { id -> tree?.callsRows?.firstOrNull { it.header?.categoryId == id }?.header?.name }, null, calls = true) },
        editCategory = { c, perms -> editCategory = CategoryEditTarget(c, permissions = perms) },
        editDivider = { d -> editDivider = DividerEditTarget(d.container, null, d, calls = d.listKind == "calls") },
        move = { k -> moveKey = k },
        delete = { c -> deleteCat = c },
        deleteDivider = { d -> deleteDiv = d },
        organise = { organise = true },
    )
    tree?.let { t ->
        menuKey?.let { k ->
            val id = k.substringAfter(':')
            when {
                k.startsWith("ch:") && callsRow(t, k)?.channel != null -> callsRow(t, k)!!.channel!!.let { c ->
                    CallsChannelMenuSheet(server.serverId, c, t.canManage, movable = c.kind == "huddle" && t.layoutSupported, onEdit = { editChannel = ChannelEditTarget(c, null, c.kind) }, onMove = { moveKey = k }) { menuKey = null }
                }
                k.startsWith("hcat:") -> callsRow(t, k)?.header?.let { c -> CategoryMenuSheet(server.serverId, t, c, treeActs) { menuKey = null } } ?: run { menuKey = null }
                k.startsWith("div:") && callsRow(t, k)?.divider != null -> callsRow(t, k)!!.divider!!.takeIf { t.canManage }?.let { d -> DividerMenuSheet(d, treeActs) { menuKey = null } } ?: run { menuKey = null }
                k == "calls-block" -> if (t.canManage) CallsCreateSheet(server.serverId, treeActs) { menuKey = null } else run { menuKey = null }
                k.startsWith("ch:") -> treeChannel(t, id)?.let { c -> ChannelMenuSheet(c, onEdit = if (t.canManage) ({ editChannel = ChannelEditTarget(c, null, c.kind) }) else null, onMove = if (t.canManage) ({ moveKey = k }) else null) { menuKey = null } } ?: run { menuKey = null }
                k.startsWith("cat:") || k.startsWith("sub:") -> treeCategory(t, id)?.let { c -> CategoryMenuSheet(server.serverId, t, c, treeActs) { menuKey = null } } ?: run { menuKey = null }
                k.startsWith("div:") -> treeDivider(t, id)?.takeIf { t.canManage }?.let { d -> DividerMenuSheet(d, treeActs) { menuKey = null } } ?: run { menuKey = null }
                else -> menuKey = null
            }
        }
        moveKey?.let { k ->
            val cr = callsRow(t, k)
            if (cr != null) CallsMoveSheet(server.serverId, t, k, cr.channel?.name ?: cr.divider?.label?.let { "Divider · $it" } ?: "divider") { moveKey = null }
            else MoveSheet(server.serverId, k, treeKeyLabel(t, k)) { moveKey = null }
        }
        if (createMenu) CreateMenuSheet(t, server.serverId, treeActs) { createMenu = false }
        // A category's / Calls category's / the Calls header's + (CreateMenu.kt; one entry opens its form at once).
        addWhere?.let { w ->
            val title = when { w == "calls" -> "Add to Calls"; else -> "Add to " + (layout?.categories?.firstOrNull { "cat:" + it.categoryId == w }?.let { subName(it) } ?: "") }
            CreateHereSheet(server.serverId, w, title, treeActs, onDismiss = { addWhere = null })
        }
    }
    deleteCat?.let { c -> CategoryDeleteSheet(server.serverId, c, onOrganise = { organise = true }) { deleteCat = null } }
    deleteDiv?.let { d -> DividerDeleteSheet(server.serverId, d) { deleteDiv = null } }
    LaunchedEffect(server.serverId) {
        // (the first access / invite reads are in `server_open` above)
        runCatching { Core.engine.refreshServerPermissions(server.serverId) }
        access = withContext(Dispatchers.IO) { Core.engine.serverSettingsAccess(server.serverId) }.also { ServerPaneCache.access[server.serverId] = it }
        // `srvAccess` (member/role based) stays empty until something refreshes it: a member whose only grant is Create Invite never saw
        // the Invite button on a fresh install until they opened Members. Refresh it here too (iOS ServersView does the same).
        runCatching { withContext(Dispatchers.IO) { Core.engine.srvAccessRefresh(server.serverId) } }
        canInvite = withContext(Dispatchers.IO) { runCatching { Core.engine.srvAccess(server.serverId).canCreateInvite }.getOrDefault(false) }
        runCatching { Core.engine.refreshServerLayout(server.serverId) }.onSuccess { layout = it; failed = false }.onFailure { failed = layout == null }
        // Live calls of this server (voice + every Calls channel), like desktop on opening a server.
        launch { runCatching { Core.engine.serverCallsRefresh(server.serverId) } }
    }
    // perf-1: the layout / tree / access re-read per event only while this pane can be seen (<= 3x/s); see ui/EventGate.kt.
    RefreshOnEventsWhileVisible({ it is EngineEventFfi.ServersChanged || it is EngineEventFfi.ConversationsChanged }) {
        // layout + tree (a divider / sub-category edit leaves the layout record equal) + access, in one batched read.
        val c = collapsed
        val o = withContext(Dispatchers.IO) { Core.engine.serverOpen(server.serverId, c.toList()) }
        applyOpen(o, c)
        access = o.access
    }
    Column(Modifier.fillMaxSize()) {
        // The header. With a banner (rail-banner lane, owner 2026-11-16: "I don't like how much
        // grayspace is between the top of the server name and the banner"): the banner itself is
        // drawn by ServersScreen across the whole width; here the name block sits ON its lower part
        // over a legibility ramp (stepped bands of the list's colour, no gradient shader) that ends
        // fully opaque at the header's bottom edge — the short fade into the channel list. Without a
        // banner: no image, no ramp, the same tight spacing.
        val hasBanner = server.bannerAttachment != null
        val landscape = androidx.compose.ui.platform.LocalConfiguration.current.orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE
        // ui-4: the ramp covers the status-bar strip too (one long, eased fade from the top of the screen), so it is
        // drawn behind the whole header column, not just the masthead box under the status bar.
        Column(Modifier.fillMaxWidth().drawBehind { mastheadRamp() }) {
            androidx.compose.foundation.layout.Spacer(Modifier.windowInsetsTopHeight(androidx.compose.foundation.layout.WindowInsets.statusBars))
            Box(
                // Reported up (window px): the banner, the rail's fade and its first tile line up with this box.
                Modifier.fillMaxWidth().onGloballyPositioned { val b = it.boundsInWindow(); onMasthead(b.top, b.bottom) }
                    .heightIn(min = Masthead.of(landscape).height),
                contentAlignment = Alignment.BottomStart,
            ) {
            // The title bar (owner 2026-11-16: "match the desktop with a settings button, an options
            // button and invite button"; no chevron, no subtitle, the name is not a dropdown). Desktop
            // ServerChannelList: the name, then Invite People (UserPlus, lume-tinted — the one primary
            // action; Create Invite), Server Options (SlidersHorizontal; every member) and Manage Server
            // (Settings gear; canOpenServerSettings). Options opens Server Options only (ui-3 #4); the
            // full server menu stays on a long-press of the server in the rail.
            Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 4.dp, top = 0.dp, bottom = if (hasBanner) 2.dp else 0.dp), verticalAlignment = Alignment.CenterVertically) {
                // light-server-chrome (owner 2026-11-21: "don't like the shadow behind the server name"): no text shadow. On a
                // banner the name reads off the header's own ramp (mastheadRamp: the page colour, ~0.85-1 opaque where the glyphs
                // sit), which is desktop's legibility treatment too (its masthead gradient; desktop Light swaps the dark halo for a
                // light one and HC drops it). Twin of iOS ServersView.
                ClText(server.name, ServerNameStyle, maxLines = 1, color = Cl.Colors.text,
                    modifier = Modifier.weight(1f).semantics { heading() }
                        // TEMPORARY until the owner picks a header height (Masthead): hold to cycle A/B/C.
                        .pointerInput(Unit) { detectTapGestures(onLongPress = { Masthead.cycle() }) })
                // Desktop's header actions as ONE family (ServerHeaderAction): the same round themed chip for all three, Invite the
                // one tinted primary. No black discs on a banner (they read as grey blots in Light).
                if (canInvite) ServerHeaderAction(ClIcons.AddFriend, "Invite People", primary = true) { inviting = true }
                ServerHeaderAction(ClIcons.Sliders, "Server Options", onClick = onMenu)
                if (access?.canOpen == true) ServerHeaderAction(ClIcons.Settings, "Manage Server") { showSettings = true }
            }
            }
        }
        ServerStorageBanner(server.serverId, 0)
        val l = layout
        val tr = tree
        @Suppress("UNUSED_VARIABLE") val activeCall by chat.cipherline.nativeapp.calls.CallManager.state.collectAsState()
        when {
            l == null && failed -> ClEmptyState("Couldn't load channels", "We can't reach the server right now.")
            l == null || tr == null -> ClText("Loading channels…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(20.dp))
            else -> Box(Modifier.fillMaxSize()) {
            fun callsUi(t: uniffi.cl_ffi.ChannelTreeFfi) = CallsUi(
                serverId = server.serverId, tree = t, collapsed = collapsed, blockCollapsed = CALLS_KEY in collapsed,
                isMine = ::isMyCallChannel,
                onToggle = { id -> setCollapsed(if (id in collapsed) collapsed - id else collapsed + id) },
                onMenu = { k -> menuKey = k },
                row = { c, menu -> AnyChannelRow(server.serverId, c, onMenu = menu) { onOpenChannel(c) } },
                onAdd = { cid -> addWhere = "cat:$cid" },
            )
            // The item keys in on-screen order, and the unread entries riding on them (G29 offscreen pill).
            val order = ArrayList<String>().apply {
                add("happening-now")
                tr.top.forEach { add(it.key) }
                tr.categories.forEach { sec ->
                    add(sec.key)
                    if (sec.category.categoryId !in collapsed) sec.items.forEach { i ->
                        i.leaf?.let { add(it.key) }
                        i.sub?.let { sub -> add(sub.key); if (sub.category.categoryId !in collapsed) sub.items.forEach { add(it.key) } }
                    }
                }
                // The Calls block closes the list: its rows are never unread, but they ARE what's on
                // screen when the text channels have scrolled away.
                if (tr.callsRows.isNotEmpty()) {
                    add("calls-header")
                    addAll(callsOrderKeys(callsUi(tr)))
                }
            }
            // Unread anchors + collapsed-header rollups from the core (offscreenUnread.ts with sub-categories).
            var unread by remember(server.serverId) { mutableStateOf<List<uniffi.cl_ffi.UnreadEntryFfi>>(emptyList()) }
            var rollups by remember(server.serverId) { mutableStateOf<Map<String, uniffi.cl_ffi.HeaderRollupFfi>>(emptyMap()) }
            LaunchedEffect(tr, collapsed) {
                val o = opened
                if (o != null && tr == o.tree && collapsed == openedCollapsed) { unread = o.unread; rollups = o.rollups.associate { it.categoryId to it.rollup }; return@LaunchedEffect }
                withContext(Dispatchers.IO) {
                    unread = Core.engine.channelUnreadModel(server.serverId, collapsed.toList())
                    rollups = collapsed.mapNotNull { id -> Core.engine.categoryHeaderRollup(server.serverId, id)?.let { id to it } }.toMap()
                }
            }
            val subIds = remember(tr) { tr.categories.flatMap { c -> c.items.mapNotNull { it.sub?.category?.categoryId } }.toSet() }
            val entries = unread.map { e ->
                val k = if (e.key.startsWith("cat:") && e.key.removePrefix("cat:") in subIds) "sub:" + e.key.removePrefix("cat:") else e.key
                UnreadEntry(k, e.kind.toInt(), e.mentions.toInt(), e.expand)
            }
            // A State object, NOT read here: only UnreadPillsHost reads `.value`, so crossing an unread row while scrolling
            // recomposes that small host, not this whole column (masthead + list builder + every row scope).
            val pills = remember(entries, order) {
                androidx.compose.runtime.derivedStateOf {
                    val vis = listState.layoutInfo.visibleItemsInfo.mapNotNull { order.indexOf(it.key).takeIf { i -> i >= 0 } }
                    if (vis.isEmpty()) null else UnreadPills.of(entries, order, vis.min(), vis.max())
                }
            }
            // Arranging moved to Organise (ChannelOrganise.kt): here a hold opens the row's quick actions, never a drag.
            val ui = TreeUi(
                serverId = server.serverId, tree = tr, collapsed = collapsed, rollups = rollups, dragKey = null, target = null,
                onToggle = { id -> setCollapsed(if (id in collapsed) collapsed - id else collapsed + id) },
                onOpen = onOpenChannel,
                onCreateChannel = { cid -> addWhere = "cat:$cid" },
                onMenu = { k -> menuKey = k },
                onMove = { k -> moveKey = k },
                row = { c, menu, move -> AnyChannelRow(server.serverId, c, onEdit = null, onMenu = menu, onMove = move) { onOpenChannel(c) } },
            )
            // usability2 #5: the unread pills used to float over the list (top-centre / bottom-centre) and
            // sat on whatever row or header was there — the CALLS header, a channel name. Both now live in
            // the thumb zone just above the nav pill, where rows already pass under chrome, and the list
            // reserves their height at its end (constant while anything is unread, so it never jumps)
            // so the last rows can always scroll clear of them.
            val pillRoom = if (entries.isNotEmpty()) 52.dp else 0.dp
            // Live calls (owner 2026-11-16): with 3+ calls running, ONE summary row sits at the top of
            // the list (it does not scroll away) and the call cards go compact; a tap jumps to the Calls block.
            val callStats = rememberServerCallStats(tr.calls)
            val compactCalls = callStats.calls >= CALLS_SUMMARY_MIN
            var callsFlash by remember(server.serverId) { mutableStateOf(0) }
            // Channels whose own (legacy) level is "none": read ONCE per layout change / closed channel sheet on IO, instead
            // of one settings query + one IO launch per row as it scrolls into view.
            var notifNone by remember(server.serverId) { mutableStateOf(emptySet<String>()) }
            val menuSeen = remember(server.serverId) { booleanArrayOf(false) }
            LaunchedEffect(l, menuKey) {
                if (menuKey != null) menuSeen[0] = true
                val o = opened
                // Until a channel menu has been open, the overrides are exactly what server_open read for this layout.
                if (!menuSeen[0] && o != null && l == o.layout) { notifNone = o.notifNone.toSet(); return@LaunchedEffect }
                notifNone = withContext(Dispatchers.IO) {
                    l.channels.filter { it.kind == "text" && runCatching { Core.engine.channelNotifOverride(it.channelId) }.getOrNull() == "none" }.map { it.channelId }.toSet()
                }
            }
            Column(Modifier.fillMaxSize()) {
            androidx.compose.animation.AnimatedVisibility(compactCalls, enter = androidx.compose.animation.fadeIn() + androidx.compose.animation.expandVertically(), exit = androidx.compose.animation.fadeOut() + androidx.compose.animation.shrinkVertically()) {
                CallsSummaryRow(callStats) {
                    val idx = order.indexOf("calls-header").coerceAtLeast(0)
                    scope.launch { if (still) listState.scrollToItem(idx) else listState.animateScrollToItem(idx); callsFlash++ }
                }
            }
            androidx.compose.runtime.CompositionLocalProvider(LocalCompactCalls provides compactCalls, LocalCallsFlash provides callsFlash, LocalNotifNone provides notifNone) {
            LazyColumn(
                state = listState, contentPadding = PaddingValues(top = 2.dp, bottom = bottom + pillRoom),
                modifier = Modifier.weight(1f).fillMaxWidth(),
            ) {
                item(key = "happening-now", contentType = "happening") { Box(Modifier.dropMarkHappening(ui)) { HappeningNow(onOpenServer = onOpenServer, openServerId = server.serverId, summarised = compactCalls) } }
                // Owner 2026-11-14: every call channel (voice + Calls) sits in ONE block at the bottom,
                // whatever category the server filed it in (core `list_view`; desktop's Calls panel).
                channelTreeItems(ui)
                // SRV-019 (desktop ServerChannelList `isEmpty`): no channel and no category anywhere.
                if (tr.top.none { it.channel != null } && tr.categories.isEmpty() && tr.calls.isEmpty()) item(key = "empty-list") {
                    ClEmptyState(
                        "No channels yet",
                        if (tr.canManage) "Every channel is end-to-end encrypted. Raise the first one." else "Wait for an admin to add some — they’ll be encrypted like everything else.",
                        mark = { ClIcon(ClIcons.Hash, 34.dp, Cl.Colors.faint) },
                        action = if (tr.canManage) ({ chat.cipherline.nativeapp.design.ClButton("Create your first channel", { editChannel = ChannelEditTarget(null, null, "text") }, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm, icon = ClIcons.Plus) }) else null,
                    )
                }
                if (tr.callsRows.isNotEmpty() || (tr.canManage && tr.layoutSupported && tr.channelCount > 0u)) {
                    val callsCollapsed = CALLS_KEY in collapsed
                    item(key = "calls-header") {
                        // Managers: hold the header for desktop's Calls-panel create menu (channel / category / divider).
                        CategoryHeader("Calls", callsCollapsed, clAnimateItem(), icon = ClIcons.Volume, onAdd = if (tr.canManage) ({ addWhere = "calls" }) else null, onLongPress = if (tr.canManage) ({ menuKey = "calls-block" }) else null) { setCollapsed(if (callsCollapsed) collapsed - CALLS_KEY else collapsed + CALLS_KEY) }
                    }
                    // Calls categories (ordinary or divider look), Calls channels and Calls dividers, row by row.
                    // Collapsed still shows the channel you are in (desktop keeps your active call visible).
                    callsBlockItems(callsUi(tr))
                }
            }
            }
            }
            UnreadPillsHost(pills, bottom) { up, p ->
                val target = (if (up) p.aboveNearest else p.belowNearest) ?: return@UnreadPillsHost
                if (target.expandCat != null) setCollapsed(collapsed - target.expandCat)
                // Expanding a category inserts rows below its header: land on the header then.
                val idx = order.indexOf(target.key).coerceAtLeast(0)
                scope.launch { if (still) listState.scrollToItem(idx) else listState.animateScrollToItem(idx) }
            }
            }
        }
    }
}

/**
 * The header's legibility ramp over the banner: clear for the top third, then the list's colour
 * (abyss — the ONE surface of the server column; owner 2026-11-16: "I don't like the channel list
 * being a different color than the background behind the server name". It used to end in `deep`
 * #131A30 while the list sits on the page's abyss #0B0F1E: a visible band) in stepped bands, linear, reaching fully opaque at the bottom edge — the name (with desktop's
 * text shadow) sits where it is ~0.6 opaque (contrast in docs/handoff/rail-banner.md).
 */
private fun androidx.compose.ui.graphics.drawscope.DrawScope.mastheadRamp() =
    drawMastheadFade(size.height * MASTHEAD_RAMP_START, size.height, Cl.Colors.abyss, fillBelow = false)

/** Where the masthead fade starts, as a share of the header's height under the status bar. */
internal const val MASTHEAD_RAMP_START = 0f // a short strip fades over its whole height (soft, no hard bar)

/**
 * One of the server header's actions (light-server-chrome, owner 2026-11-21: "I don't like the way the buttons look").
 * Desktop's header actions are quiet `msgbar-btn`s: muted glyphs, Invite the one with a lume tint at rest, a lume wash +
 * lume-text glyph on hover. On the phone they take the chat header's icon-button shape (a round 40 dp chip with a hairline
 * ring) so the family matches: every chip is the theme's `surface` with its `border` ring (High contrast: the strong edge),
 * so it reads the same over a banner (the header ramp sits under it) and on a plain page, in every theme. Invite adds the
 * lume tint + lume ring + accent glyph (ClIcon maps lume to lume-ui on light grounds). Pressed: lume wash, lume ring, accent
 * glyph, a small dip (none with Reduce Motion). 48 dp target, TalkBack label kept. Twin of iOS `ServerHeaderAction`.
 */
@Composable
internal fun ServerHeaderAction(
    icon: chat.cipherline.nativeapp.design.ClIconData, label: String, primary: Boolean = false,
    /** A visible word beside the glyph (light-server-settings: the Server Settings "Banner" / "Add banner" pill). */
    text: String? = null, enabled: Boolean = true, modifier: Modifier = Modifier, onClick: () -> Unit,
) {
    val interactions = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }
    val held by interactions.collectIsPressedAsState()
    val still = LocalReduceMotion.current
    val scale by animateFloatAsState(if (held && !still) 0.94f else 1f, if (still) snap() else clSpring(), label = "headerAction")
    val hc = chat.cipherline.nativeapp.design.ClTheme.palette.highContrast
    val ring = when {
        held -> Cl.Colors.lume
        primary -> if (hc) Cl.Colors.lumeUi else Cl.Colors.lume.copy(alpha = 0.35f)
        hc -> Cl.Colors.borderStrong
        else -> Cl.Colors.border
    }
    val glyph = if (primary || held) Cl.Colors.lume else Cl.Colors.muted
    Box(
        modifier.then(if (text == null) Modifier.size(48.dp) else Modifier.heightIn(min = 48.dp))
            .graphicsLayer { alpha = if (enabled) 1f else 0.5f }
            .semantics { contentDescription = label }
            .clickable(interactions, null, enabled = enabled, role = androidx.compose.ui.semantics.Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        // The labelled pill grows with the font size (never clips its word); the round chip stays 40.
        val chip = (if (text == null) Modifier.height(40.dp) else Modifier.heightIn(min = 40.dp)).graphicsLayer { scaleX = scale; scaleY = scale }.clip(CircleShape)
            .background(Cl.Colors.surface)
            .then(if (primary) Modifier.background(Cl.Colors.lumeTint) else Modifier)
            .then(if (held) Modifier.background(Cl.Colors.lume.copy(alpha = 0.14f)) else Modifier)
            .border(if (held || hc) 1.5.dp else 1.dp, ring, CircleShape)
            .clFocusRing(20.dp)
        if (text == null) Box(chip.width(40.dp), contentAlignment = Alignment.Center) { ClIcon(icon, 18.dp, glyph) }
        else androidx.compose.foundation.layout.Row(
            chip.padding(start = 12.dp, end = 14.dp, top = 6.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            ClIcon(icon, 16.dp, glyph)
            ClText(text, Cl.Roles.labelSm, color = Cl.Colors.text, maxLines = 1)
        }
    }
}

/** The drop line under "Happening now" = the end of an empty top of the list. */
private fun Modifier.dropMarkHappening(ui: TreeUi): Modifier {
    val t = ui.target ?: return this
    if (ui.dragKey == null || t.lineKey != "happening-now") return this
    return this.drawBehind { drawLine(Cl.Colors.lume, Offset(8.dp.toPx(), size.height - 1.5.dp.toPx()), Offset(size.width - 8.dp.toPx(), size.height - 1.5.dp.toPx()), 3.dp.toPx()) }
}

private fun treeChannel(t: uniffi.cl_ffi.ChannelTreeFfi, id: String): ChannelFfi? =
    (t.top.mapNotNull { it.channel } + t.categories.flatMap { c -> c.items.flatMap { i -> listOfNotNull(i.leaf?.channel) + i.sub?.items?.mapNotNull { it.channel }.orEmpty() } }).firstOrNull { it.channelId == id }
private fun treeCategory(t: uniffi.cl_ffi.ChannelTreeFfi, id: String): uniffi.cl_ffi.CategoryFfi? =
    t.categories.firstOrNull { it.category.categoryId == id }?.category ?: t.categories.flatMap { c -> c.items.mapNotNull { it.sub?.category } }.firstOrNull { it.categoryId == id }
private fun treeDivider(t: uniffi.cl_ffi.ChannelTreeFfi, id: String): uniffi.cl_ffi.DividerFfi? =
    (t.top.mapNotNull { it.divider } + t.categories.flatMap { c -> c.items.flatMap { i -> listOfNotNull(i.leaf?.divider) + i.sub?.items?.mapNotNull { it.divider }.orEmpty() } }).firstOrNull { it.dividerId == id }

private const val CALLS_KEY = "\u0000calls"

private fun collapseKey(serverId: String) = "cat_collapsed.$serverId"
internal fun loadCollapsed(serverId: String): Set<String> =
    runCatching { Core.engine.setting(collapseKey(serverId)) }.getOrNull().orEmpty().split(',').filter { it.isNotBlank() }.map { if (it == "@calls") CALLS_KEY else it }.toSet()
private fun saveCollapsed(serverId: String, v: Set<String>) {
    runCatching { Core.engine.setSetting(collapseKey(serverId), v.map { if (it == CALLS_KEY) "@calls" else it }.sorted().joinToString(",").ifEmpty { null }) }
}

/** The server's banner, decrypted (desktop masthead image); nothing drawn until it loads. */
@Composable
private fun ServerBannerImage(server: ServerFfi, modifier: Modifier) {
    val att = server.bannerAttachment
    var bmp by remember(att) { mutableStateOf(ServerImages.cached(att)) }
    LaunchedEffect(att) { if ((bmp == null || chat.cipherline.nativeapp.design.AnimatedMedia.needsBytes(att)) && att != null) bmp = ServerImages.load(server.serverId, att, true) }
    // An animated banner plays here: this is the open server's masthead (desktop animates it too).
    bmp?.let { chat.cipherline.nativeapp.design.ClAnimatedPicture(att, it, modifier, priority = true) }
}

// ── Offscreen-unread pill (desktop offscreenUnread.ts, G29) ──
/** kind: 0 quiet, 1 unread, 2 mention. [expandCat] set = a collapsed category stands in for its channels. */
internal data class UnreadEntry(val key: String, val kind: Int, val mentions: Int, val expandCat: String?)
internal data class PillSummary(val kind: Int, val count: Int, val mentions: Int)
// A DATA class on purpose: `pills` is a derivedStateOf over the list's layoutInfo. With identity equality every re-derivation
// looked "changed": while flinging it recomposed the whole list scope and every visible row (server-view-2), and at rest it
// re-composed the server column, which re-measured the list, which re-derived... an endless recompose/layout loop at frame
// rate (the app-wide idle redraw, ~480 frames per 10 s on Messages) whenever a server column was composed and any channel
// was unread (gestures-perf).
internal data class UnreadPills(val above: PillSummary?, val below: PillSummary?, val aboveNearest: UnreadEntry?, val belowNearest: UnreadEntry?) {
    companion object {
        fun of(entries: List<UnreadEntry>, order: List<String>, firstVisible: Int, lastVisible: Int): UnreadPills {
            val idx = entries.associateWith { order.indexOf(it.key) }.filterValues { it >= 0 }
            val up = idx.filterValues { it < firstVisible }.entries.sortedByDescending { it.value }.map { it.key }
            val down = idx.filterValues { it > lastVisible }.entries.sortedBy { it.value }.map { it.key }
            fun sum(l: List<UnreadEntry>) = if (l.isEmpty()) null else PillSummary(l.maxOf { it.kind }, l.size, l.filter { it.kind == 2 }.sumOf { it.mentions })
            return UnreadPills(sum(up), sum(down), up.firstOrNull(), down.firstOrNull())
        }
    }
}
internal fun pillLabel(s: PillSummary): String = if (s.kind != 2) "New unreads" else "${if (s.mentions > 99) "99+" else s.mentions.toString()} ${if (s.mentions == 1) "mention" else "mentions"}"

/** What a channel row's badge shows: mention > unread > quiet (muted/none = nothing). */
private fun channelKind(c: ChannelFfi): Int? = when { c.mentions > 0u -> 2; c.badgeCount > 0u -> if (c.badgeQuiet) 0 else 1; else -> null }

@Composable
private fun UnreadPill(s: PillSummary, up: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val (bg, fg, edge) = when (s.kind) {
        2 -> Triple(Cl.Colors.flash, Cl.Colors.onFlash, Color.White.copy(alpha = 0.22f))
        1 -> Triple(Cl.Colors.deep, Cl.Colors.lume, Cl.Colors.lume.copy(alpha = 0.55f))
        else -> Triple(Cl.Colors.surface, Cl.Colors.muted, Cl.Colors.border)
    }
    // A 48dp touch target around a 36dp capsule.
    Box(
        modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).clickable(onClick = onClick)
            .semantics { contentDescription = "Jump to next unread channel ${if (up) "above" else "below"}" + if (s.kind == 2) ", ${pillLabel(s)}" else "" },
        contentAlignment = Alignment.Center,
    ) {
        Row(Modifier.height(36.dp).background(bg, RoundedCornerShape(18.dp)).border(1.dp, edge, RoundedCornerShape(18.dp)).padding(start = 10.dp, end = 14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            ClIcon(if (up) ClIcons.ChevronUp else ClIcons.ChevronDown, 14.dp, fg)
            ClText(pillLabel(s), BadgeText, color = fg)
        }
    }
}

/** True while this device is in a call under that channel (voice channel or a Calls-channel call). */
private fun isMyCallChannel(channelId: String): Boolean = when (val s = chat.cipherline.nativeapp.calls.CallManager.activeSource()) {
    is chat.cipherline.nativeapp.calls.CallManager.Source.Huddle -> s.huddleId == channelId
    is chat.cipherline.nativeapp.calls.CallManager.Source.Voice -> s.channelId == channelId
    else -> false
}

/** A category header (and the "Calls" block's): uppercase faint label + a chevron that turns. */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun CategoryHeader(name: String, isCollapsed: Boolean, modifier: Modifier, icon: chat.cipherline.nativeapp.design.ClIconData? = null, onAdd: (() -> Unit)? = null, onLongPress: (() -> Unit)? = null, onToggle: () -> Unit) {
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.Bottom) {
        Row(
            Modifier.weight(1f).heightIn(min = 40.dp).combinedClickable(onClick = onToggle, onLongClick = onLongPress)
                .semantics(mergeDescendants = true) { contentDescription = "$name, ${if (isCollapsed) "collapsed" else "expanded"}" }
                .padding(start = 14.dp, end = 14.dp, top = 14.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            icon?.let { ClIcon(it, 12.dp, Cl.Colors.faint) }
            ClText(name, CategoryStyle, ClTone.Tertiary, uppercase = true, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
            val turn by animateFloatAsState(if (isCollapsed) -90f else 0f, clSpring(Cl.Springs.Snappy.stiffness, Cl.Springs.Snappy.damping), label = "chevron")
            ClIcon(ClIcons.ChevronDown, 12.dp, Cl.Colors.faint, modifier = Modifier.graphicsLayer { rotationZ = turn })
        }
        if (onAdd != null) Box(
            Modifier.padding(end = 6.dp).size(40.dp).clip(CircleShape).clickable(onClickLabel = "Add to $name", onClick = onAdd)
                .semantics { contentDescription = "Add to $name" },
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Plus, 16.dp, Cl.Colors.muted) }
    }
}

/** Calls channels and voice channels open the call UI, never a text thread (srv-calls). [onMenu] set = the
 *  list's hold gesture owns the menu (tree rows, ChannelTree.kt); TalkBack still gets it as a long-press action. */
@Composable
private fun AnyChannelRow(serverId: String, c: ChannelFfi, onEdit: (() -> Unit)? = null, onMenu: (() -> Unit)? = null, onMove: (() -> Unit)? = null, onOpenText: () -> Unit) = when (c.kind) {
    "huddle" -> CallsChannelRow(serverId, c, onMenu)
    "voice" -> VoiceChannelRow(serverId, c, onMenu)
    else -> ChannelRow(c, onEdit, onMenu, onMove, serverId = serverId, onClick = onOpenText)
}

/** Hold a channel: Mark as Read, Copy ID, your notifications for it; managers: its settings and Move to…
 *  (desktop's channel context menu + the notif-settings lane's per-channel level). */
@Composable
internal fun ChannelMenuSheet(c: ChannelFfi, onEdit: (() -> Unit)?, onMove: (() -> Unit)?, onDismiss: () -> Unit) {
    val voice = c.kind != "text"
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    var own by remember(c.channelId) { mutableStateOf(runCatching { Core.engine.channelNotifOverride(c.channelId) }.getOrNull()) }
    QuickSheet((if (voice) "" else "#") + c.name, onDismiss) { go ->
        FlowGroup {
            FlowItem("Mark as Read", icon = ClIcons.Check, first = true, chevron = false, enabled = c.unread > 0u || c.mentions > 0u) { go { Core.engine.markChannelRead(c.channelId) } }
            FlowItem("Copy channel ID", icon = ClIcons.Copy, chevron = false) { go { clipboard.setText(androidx.compose.ui.text.AnnotatedString(c.channelId)); FlowSnack.show("Channel ID copied") } }
        }
        if (!voice) FlowGroup("Notify me") {
            // The phone's own levels (desktop has none per channel); "Mute channel" is now the timed mute below.
            listOf<Triple<String?, String, chat.cipherline.nativeapp.design.ClIconData>>(Triple(null, "Server default", ClIcons.Hash), Triple("all", "All messages", ClIcons.Bell), Triple("mentions", "@mentions only", ClIcons.Mention))
                .forEachIndexed { i, (value, label, icon) -> FlowChoice(label, null, own == value, first = i == 0, icon = icon) { runCatching { Core.engine.setChannelNotifOverride(c.channelId, value) }; own = value } }
        }
        // Desktop "Mute Channel" ▸ 15 minutes / 1 hour / 8 hours / 24 hours / until I turn it back on; "Unmute Channel" + "Muted until 3:45 PM".
        FlowGroup { MuteRows(c.channelId, "Channel", first = true) }
        if (onEdit != null || onMove != null) FlowGroup {
            if (onEdit != null) FlowItem(if (voice) "Calls channel settings" else "Channel settings", icon = ClIcons.Sliders, first = true) { go(onEdit) }
            if (onMove != null) FlowItem("Move to…", icon = ClIcons.Expand, first = onEdit == null) { go(onMove) }
        }
    }
}

@Composable
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class, androidx.compose.material3.ExperimentalMaterial3Api::class)
internal fun ChannelRow(c: ChannelFfi, onEdit: (() -> Unit)? = null, onMenu: (() -> Unit)? = null, onMove: (() -> Unit)? = null, serverId: String? = null, onClick: () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("ChannelRow")
    val unread = c.badgeCount.toInt()
    val voice = c.kind != "text"
    var menu by remember { mutableStateOf(false) }
    if (menu) ChannelMenuSheet(c, onEdit, onMove) { menu = false }
    // SRV-021: a channel muted on its own is dimmed (desktop `opacity .55`); a server-level mute is not (needs the server mode here).
    // Perf (server-view-2): remembered per channel across rows scrolling in and out (was an IO launch + a
    // second composition for EVERY row that entered the viewport).
    // Timed mute (own, category's or server's, from the server's mute view) or the older permanent level.
    val mutedByTimer = rememberChannelMuted(c.channelId)
    val mutedLevel = c.channelId in LocalNotifNone.current
    val mutedOwn = mutedByTimer || mutedLevel
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 6.dp).heightIn(min = 48.dp).clip(RoundedCornerShape(Cl.Radii.row.dp)).then(if (mutedOwn && c.mentions == 0u) Modifier.alpha(0.55f) else Modifier)   // a11y baseline: 48 dp target
            .then(if (serverId != null && c.kind == "text") Modifier.warmOnPress(c.channelId, serverId) else Modifier)   // speed round: touch-down starts the channel's first-window read
            .combinedClickable(onClick = onClick, onLongClickLabel = "Channel options", onLongClick = { if (onMenu != null) onMenu() else menu = true })
            .semantics(mergeDescendants = true) {
                contentDescription = "${c.name}${if (c.ageRestricted) ", age-restricted" else ""}${if (unread > 0) ", $unread unread" else ""}"
                if (onMove != null) customActions = listOf(androidx.compose.ui.semantics.CustomAccessibilityAction("Move…") { onMove(); true })
            }
            .padding(horizontal = 14.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.width(30.dp), contentAlignment = Alignment.Center) {
            when {
                channelIconOf(c.iconName) != null -> ClIcon(channelIconOf(c.iconName)!!, 18.dp, Cl.Colors.faint)
                c.iconEmoji != null -> ClText(c.iconEmoji!!, TextStyle(fontSize = 17.sp, lineHeight = 20.sp))
                voice -> ClIcon(ClIcons.Volume, 18.dp, Cl.Colors.faint)
                else -> ClIcon(ClIcons.Hash, 18.dp, Cl.Colors.faint)
            }
        }
        ClText(c.name, ChannelStyle.copy(fontWeight = FontWeight(if (unread > 0) 800 else 600)), color = if (unread > 0) Cl.Colors.text else Cl.Colors.muted, maxLines = 1, modifier = Modifier.weight(1f))
        // Desktop ServerChannelList: an age-restricted channel carries a shield after its name.
        if (c.ageRestricted) ClIcon(ClIcons.ShieldAlert, 14.dp, Cl.Colors.glowText.copy(alpha = 0.8f), modifier = Modifier.semantics { contentDescription = "Age-restricted channel" })
        if (mutedByTimer) MutedGlyph(13)
        if (unread > 0) {
            // SRV-022 (desktop unreadBadges): a mention is always the red badge, plain unread is lume, mentions-only is grey.
            val mention = c.mentions > 0u
            Box(Modifier.heightIn(min = 18.dp).widthIn(min = 18.dp).background(if (mention) Cl.Colors.flash else if (c.badgeQuiet) Cl.Colors.faint else Cl.Colors.lume, CircleShape).padding(horizontal = 4.dp), contentAlignment = Alignment.Center) {
                ClText(if (unread > 99) "99+" else "$unread", BadgeText, color = if (mention) Cl.Colors.onFlash else if (c.badgeQuiet) Cl.Colors.text else Cl.Colors.onLume)
            }
        }
    }
}

/** Channels muted by their own legacy level (SRV-021), snapshotted once per server column (see `notifNone`). */
internal val LocalNotifNone = androidx.compose.runtime.compositionLocalOf<Set<String>> { emptySet() }

/** The offscreen-unread pills. The only reader of [pills], so scrolling recomposes just this. */
@Composable
private fun BoxScope.UnreadPillsHost(pills: State<UnreadPills?>, bottom: Dp, onJump: (up: Boolean, p: UnreadPills) -> Unit) {
    val p = pills.value ?: return
    if (p.above == null && p.below == null) return
    Row(
        Modifier.align(Alignment.BottomCenter).padding(bottom = (bottom - 14.dp).coerceAtLeast(0.dp)),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        p.above?.let { UnreadPill(it, true, Modifier) { onJump(true, p) } }
        p.below?.let { UnreadPill(it, false, Modifier) { onJump(false, p) } }
    }
}

/**
 * Desktop's server context menu (right-click on the rail tile), as a long-press sheet:
 * Notifications, Mark as Read, Invite People, Server Options, rail order / folders, Copy Server ID,
 * Leave Server (the owner sees "Owner — cannot leave").
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun ServerMenuSheet(server: ServerFfi, rail: List<uniffi.cl_ffi.RailItemFfi>, onDismiss: () -> Unit, onLeft: () -> Unit, onMembers: () -> Unit = {}, onSettings: () -> Unit = {}, onCreate: (() -> Unit)? = null) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    var access by remember(server.serverId) { mutableStateOf(Core.engine.srvAccess(server.serverId)) }
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    var mode by remember { mutableStateOf(server.notifMode) }
    var adminAccess by remember(server.serverId) { mutableStateOf(Core.engine.serverSettingsAccess(server.serverId)) }
    // The cached bits can be stale (just joined, role edited elsewhere): refresh once when the sheet opens.
    LaunchedEffect(server.serverId) {
        runCatching { Core.engine.refreshServerPermissions(server.serverId) }
        runCatching { Core.engine.srvAccessRefresh(server.serverId) }
        access = Core.engine.srvAccess(server.serverId); adminAccess = Core.engine.serverSettingsAccess(server.serverId)
    }
    var sub by remember { mutableStateOf<String?>(null) }
    var invite by remember { mutableStateOf(false) }
    var options by remember { mutableStateOf(false) }
    var ownerTab by remember { mutableStateOf(false) }
    var leave by remember { mutableStateOf(false) }
    val owner = remember(server.serverId) { Core.engine.isServerOwner(server.serverId) }
    val raw = remember(server.serverId, server.badgeCount) { Core.engine.serverLayout(server.serverId)?.channels.orEmpty().filter { it.kind == "text" } }
    // Raw unread, not the badge: a muted server's badge is hidden and must not disable this.
    val hasCounts = raw.any { it.unread > 0u || it.mentions > 0u }
    val folder = rail.firstOrNull { it.kind == "folder" && server.serverId in it.serverIds }
    val folders = rail.filter { it.kind == "folder" }
    val others = rail.flatMap { if (it.kind == "folder") it.serverIds else listOf(it.id) }.filter { it != server.serverId }
    // Desktop: the rail item right below this server, when it is a server (for "New folder with …").
    val nextServer = remember(rail, server.serverId) {
        val at = rail.indexOfFirst { it.kind != "folder" && it.id == server.serverId }
        rail.getOrNull(at + 1)?.takeIf { at >= 0 && it.kind != "folder" }?.let { n -> Core.engine.servers()?.firstOrNull { it.serverId == n.id } }
    }
    fun move(d: Int) { runCatching { if (folder != null) Core.engine.railMoveInFolder(folder.id, server.serverId, d) else Core.engine.railMoveBy("srv:" + server.serverId, d) } }
    if (invite) InvitePeopleSheet(server) { invite = false; onDismiss() }
    if (options) ServerOptionsSheet(server, onDismiss = { options = false; onDismiss() }, onGone = { options = false; onLeft(); onDismiss() }, startTab = if (ownerTab) 3 else 0)
    if (leave) LeaveServerDialog(server, onDismiss = { leave = false }, onLeft = { leave = false; onLeft(); onDismiss() })
    // usertest3: Invite People / Server Options REPLACE the menu instead of stacking a second sheet on
    // top of it (the menu's title and rows showed above the invite sheet).
    if (!invite && !options) chat.cipherline.nativeapp.design.ClSheet(sheet) {
        // Capped below the status bar: dragged fully open, the title ran under the clock (UT-N).
        val maxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.85f).dp
        Column(Modifier.fillMaxWidth().heightIn(max = maxH).navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText(server.name, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 8.dp, bottom = 4.dp))
            when (sub) {
                "group" -> {
                    ClText("Group “${server.name}” with…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 8.dp))
                    others.forEach { id ->
                        val s = Core.engine.servers()?.firstOrNull { it.serverId == id } ?: return@forEach
                        MenuItem(ClIcons.DsFolder, s.name) { runCatching { Core.engine.railGroup(id, server.serverId) }; onDismiss() }
                    }
                    MenuItem(ClIcons.Back, "Back") { sub = null }
                }
                "folder" -> {
                    // Desktop's "Add to folder" submenu: the folders, then "New folder with <the server below>".
                    ClText("Add to folder", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 8.dp))
                    folders.forEach { f -> MenuItem(ClIcons.DsFolder, f.name) { runCatching { Core.engine.railAddToFolder(f.id, server.serverId) }; onDismiss() } }
                    nextServer?.let { n ->
                        if (folders.isNotEmpty()) MenuDivider()
                        MenuItem(ClIcons.DsFolder, "New folder with ${n.name}") { runCatching { Core.engine.railGroup(n.serverId, server.serverId) }; onDismiss() }
                    }
                    MenuItem(ClIcons.Back, "Back") { sub = null }
                }
                else -> {
                    // Desktop's hover roster on the rail's live-call badge (S11), as a long-press peek: who is in a call here.
                    val inCall = remember(server.serverId) { Core.engine.serverCallPresence().firstOrNull { it.serverId == server.serverId }?.userIds.orEmpty() }
                    if (inCall.isNotEmpty()) {
                        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp).semantics(mergeDescendants = true) { contentDescription = "In a call now: " + inCall.joinToString { Core.engine.userName(it) ?: "Someone" } }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Box(Modifier.size(8.dp).background(Cl.Colors.speakingRing, CircleShape))
                            ClText("In a call now", Cl.Roles.caption, ClTone.Tertiary)
                            Row(horizontalArrangement = Arrangement.spacedBy((-6).dp)) { inCall.take(6).forEach { u -> chat.cipherline.nativeapp.design.ClAvatar(u, Core.engine.userName(u) ?: "?", 26.dp) } }
                            if (inCall.size > 6) ClText("+${inCall.size - 6}", Cl.Roles.caption, ClTone.Tertiary)
                        }
                        ClText(inCall.take(6).joinToString(", ") { Core.engine.userName(it) ?: "Someone" }, Cl.Roles.caption, ClTone.Secondary, maxLines = 2, modifier = Modifier.padding(horizontal = 8.dp))
                    }
                    // Owner 2026-11-17: "long pressing on a server should give you the same options it does on
                    // the desktop". Desktop's rail context menu (Dashboard.tsx openServerRailMenu), in its order
                    // and groups: Notifications ▸ · Mark as Read · Remove from <folder> | Add to folder ▸ ·
                    // ── · Invite people · Server Settings · Copy Server ID · ── · Leave Server. Submenus are
                    // inline (notifications) or a second page (folders). Then the phone's own extras (desktop
                    // keeps these in other places: the member panel, the title bar's Options modal, the channel
                    // list's right-click, drag) and Leave last. The same sheet is the title bar's Options.
                    ClText("Notifications", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 8.dp, top = 4.dp))
                    for ((id, label, icon) in listOf(Triple("all", "All Messages", ClIcons.Bell), Triple("mentions", "@Mentions Only", ClIcons.Bell), Triple("none", "Mute", ClIcons.BellOff))) {
                        MenuItem(icon, label, checked = mode == id) {
                            mode = id
                            runCatching { Core.engine.setServerNotifMode(server.serverId, id) }
                        }
                    }
                    // Desktop: "Mute Server" ▸ durations, or "Unmute Server" + "Muted until 3:45 PM" (buildMuteItems).
                    MuteRowsCore(server.serverId, "Server") { icon, label, enabled, click -> MenuItem(icon, label, enabled = enabled, onClick = click) }
                    MenuItem(ClIcons.Check, "Mark as Read", enabled = hasCounts) { Core.engine.markServerRead(server.serverId); onDismiss() }
                    if (folder != null) MenuItem(ClIcons.DsFolder, "Remove from ${folder.name}") { runCatching { Core.engine.railRemoveFromFolder(server.serverId) }; onDismiss() }
                    else if (folders.isNotEmpty() || nextServer != null) MenuItem(ClIcons.DsFolder, "Add to folder…") { sub = "folder" }
                    MenuDivider()
                    if (access.canCreateInvite) MenuItem(ClIcons.AddFriend, "Invite people") { invite = true }
                    if (adminAccess.canOpen) MenuItem(ClIcons.Settings, "Server Settings") { onSettings(); onDismiss() }
                    MenuItem(ClIcons.Copy, "Copy Server ID") { clipboard.setText(androidx.compose.ui.text.AnnotatedString(server.serverId)); onDismiss() }
                    MenuDivider()
                    // The phone's extras (no right panel / right-click / title-bar modal here).
                    MenuItem(ClIcons.Users, "Members") { onDismiss(); onMembers() }
                    MenuItem(ClIcons.Sliders, "Server Options") { ownerTab = false; options = true }
                    if (onCreate != null && adminAccess.canManageChannels) MenuItem(ClIcons.Plus, "Create Channel or Category") { onDismiss(); onCreate() }
                    if (adminAccess.canManageChannels) MenuItem(ClIcons.Expand, "Organise Channels") { ChannelFlowsNav.organise.value = server.serverId; onDismiss() }
                    MenuItem(ClIcons.ChevronUp, "Move up in the rail") { move(-1) }
                    MenuItem(ClIcons.ChevronDown, "Move down in the rail") { move(1) }
                    MenuDivider()
                    // Desktop shows "Owner — cannot leave" greyed out; here it is not a dead end: it opens the
                    // owner's tab (transfer ownership / delete server).
                    if (owner) MenuItem(ClIcons.SignOut, "Owner — cannot leave · transfer or delete…") { ownerTab = true; options = true }
                    else MenuItem(ClIcons.SignOut, "Leave Server", careful = true) { leave = true }
                }
            }
        }
    }
}

@Composable
private fun MenuDivider() = Box(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp).height(1.dp).background(Cl.Colors.border))

/** The "+" in the rail: Join a Server | Create a Server (desktop's two entries). */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun PlusSheet(onDismiss: () -> Unit, onJoin: () -> Unit, onCreate: () -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            MenuItem(ClIcons.Link, "Join a Server", onClick = onJoin)
            MenuItem(ClIcons.Plus, "Create a Server", onClick = onCreate)
        }
    }
}

/** A folder opened: its servers, plus rename / colour / Mark folder as read / Ungroup. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun FolderSheet(f: uniffi.cl_ffi.RailItemFfi, servers: List<ServerFfi>, onDismiss: () -> Unit, onSelect: (String) -> Unit, onMenu: (ServerFfi) -> Unit) {
    var name by remember(f.id) { mutableStateOf(f.name) }
    val byId = servers.associateBy { it.serverId }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            chat.cipherline.nativeapp.design.ClInput(name, { name = it.take(32) }, label = "Folder name", helper = "${name.length}/32")
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                chat.cipherline.nativeapp.design.ClButton("Save name", { runCatching { Core.engine.railRenameFolder(f.id, name) } }, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm, enabled = name.trim() != f.name)
                for (c in listOf("lume", "glow", "flash", "ok", "slate")) {
                    Box(Modifier.size(28.dp).background(railFolderTint(c), CircleShape).border(if (f.color == c) 2.dp else 0.dp, Cl.Colors.text, CircleShape).clickable { runCatching { Core.engine.railSetFolderColor(f.id, if (f.color == c) null else c) } }.semantics { contentDescription = "Folder colour $c" })
                }
            }
            f.serverIds.forEach { id -> byId[id]?.let { s ->
                Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).combinedClickableCompat(onClick = { onSelect(id) }, onLong = { onMenu(s) }), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    ServerIconImage(s.serverId, s.name, s.iconAttachment, 36.dp, 10.dp)
                    ClText(s.name, Cl.Roles.rowTitle, maxLines = 1, modifier = Modifier.weight(1f))
                    if (s.badgeCount > 0u) ClText(s.badgeCount.toString(), BadgeText, if (s.badgeQuiet) ClTone.Tertiary else ClTone.Careful)
                }
            } }
            MenuItem(ClIcons.Check, "Mark folder as read", enabled = f.badgeCount > 0u) { Core.engine.markFolderRead(f.id); onDismiss() }
            MenuItem(ClIcons.ChevronUp, "Move folder up") { runCatching { Core.engine.railMoveBy(f.key, -1) } }
            MenuItem(ClIcons.ChevronDown, "Move folder down") { runCatching { Core.engine.railMoveBy(f.key, 1) } }
            MenuItem(ClIcons.Close, "Ungroup") { runCatching { Core.engine.railUngroup(f.id) }; onDismiss() }
            ClText("Long-press a server for its menu (move, remove from folder, leave).", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 8.dp))
        }
    }
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
private fun Modifier.combinedClickableCompat(onClick: () -> Unit, onLong: () -> Unit) = this.combinedClickable(onClick = onClick, onLongClick = onLong)

@Composable
private fun MenuItem(icon: chat.cipherline.nativeapp.design.ClIconData, label: String, checked: Boolean = false, enabled: Boolean = true, careful: Boolean = false, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = Cl.Geometry.ActionItem.minHeight.dp).then(if (enabled) Modifier.clickable(onClick = onClick) else Modifier).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        ClIcon(icon, 20.dp, if (!enabled) Cl.Colors.faint else if (careful) Cl.Colors.danger else Cl.Colors.muted)
        ClText(label, Cl.Roles.actionItem, if (!enabled) ClTone.Tertiary else if (careful) ClTone.Careful else ClTone.Body, modifier = Modifier.weight(1f))
        if (checked) ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume)
    }
}

/**
 * Desktop JoinServerModal: "Join a Server — Paste an invite link or code". ui-4 (owner 2026-11-17: "feels too small"):
 * the same bottom sheet as Create a Server (ServerLifecycle `CreateServerDialog`) — title, line, a labelled field with
 * a helper, one full-width primary button — so the two read as one family.
 */
@Composable
private fun JoinServerDialog(onDismiss: () -> Unit, onJoined: (String) -> Unit, onCreate: () -> Unit) {
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var code by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss, canDismiss = { !busy })
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText("Join a Server", Cl.Roles.modalTitle)
            ClText("Paste an invite link or code", Cl.Roles.bodySm, ClTone.Secondary)
            chat.cipherline.nativeapp.design.ClInput(code, { code = it; error = null }, label = "Invite link or code", placeholder = "https://cipherline.chat/invite/AbCd1234",
                helper = "Invites look like cipherline.chat/invite/AbCd1234 or just AbCd1234", error = error)
            chat.cipherline.nativeapp.design.ClButton("Join server", {
                scope.launch {
                    busy = true; error = null
                    runCatching { Core.engine.joinServer(code) }.onSuccess(onJoined).onFailure { error = it.message?.removePrefix("Failed: ") ?: "Invalid invite code" }
                    busy = false
                }
            }, enabled = code.isNotBlank() && !busy, loading = busy, fullWidth = true)
            // Same shape as Create a Server's "or / Import…" foot: the way across to the other path.
            ClText("or", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.align(Alignment.CenterHorizontally))
            chat.cipherline.nativeapp.design.ClButton("Create a server instead", onCreate, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, icon = ClIcons.Plus, enabled = !busy, fullWidth = true)
        }
    }
}
