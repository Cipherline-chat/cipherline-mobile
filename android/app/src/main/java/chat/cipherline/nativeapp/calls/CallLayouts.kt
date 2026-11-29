package chat.cipherline.nativeapp.calls

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.calls.StageLayout.Kind
import chat.cipherline.nativeapp.calls.StageLayout.Mode
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/*
 * call-layouts (docs/design/call-layouts.md): the stage of the call screen, drawn from the pure
 * decision in StageLayout.
 *  - Roster: nobody on camera, no share -> the people list IS the call screen.
 *  - Grid: video items in a paged adaptive grid (1 / 2 / 2×2 / 2×3, 3×2 in landscape, 6 a page),
 *    everyone without video in one audio row under it.
 *  - Focus: one item big (a watched share, the tapped item, or the active speaker) and a filmstrip
 *    of every other camera / share / person beside (landscape) or under (portrait) it.
 * Every frame it also tells CallRoom what each tile should receive (setVideoPlan): high for the one
 * focused item, low for thumbnails and dense grids, nothing for what is off screen.
 */

private val RowName = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 15.sp, lineHeight = 20.sp)
private val RowSub = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 12.sp, lineHeight = 16.sp)
private val Small = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 12.sp, lineHeight = 16.sp)

/** Layout state the call page keeps (the header switch + what was tapped). */
class StageChoice {
    var userMode by mutableStateOf(StageLayout.UserMode.Auto)
    /** An item key the person tapped (Focus on it) — cleared by the Grid switch / when it goes away. */
    var focusKey by mutableStateOf<String?>(null)
    var lastWatched by mutableStateOf<String?>(null)
    /** The plan the stage drew last (header switch + PiP read it). */
    var plan by mutableStateOf<StageLayout.Plan?>(null)
    /** Kept here (not in the stage's own remember) so rotating — which rebuilds the stage in another layout — keeps the
     *  order, the speaker and the page you were on. */
    val order = StableOrder()
    val pick = SpeakerPick()
    var page by mutableStateOf(0)
}

/** The person as the layout sees them. */
fun CallRoom.Tile.person() = StageLayout.Person(identity, isLocal, camera = camera != null, shareWatched = screen != null, shareUnwatched = shareGate && screen == null)

/** A tile showing one ITEM of a person: their camera, or their share. */
fun CallRoom.Tile.forItem(kind: Kind): CallRoom.Tile = when (kind) {
    // The viewer badge belongs to the share item; the sharer's camera tile does not repeat it.
    Kind.Camera -> copy(video = camera, isShare = false, shareGate = false, videoAspect = if (video === camera) videoAspect else null, viewers = if (screen != null || shareGate) emptyList() else viewers)
    Kind.Share -> copy(video = screen, isShare = true, shareGate = false, mirror = false)
    Kind.ShareGate -> copy(video = null, isShare = false)
}

/** calls-ux-2 (B2): how long PiP keeps the rest of the stage at the low layer. */
const val PIP_GRACE_MS = 20_000L

@Composable
fun CallStage(
    call: CallRoom,
    tiles: List<CallRoom.Tile>,
    choice: StageChoice,
    extras: (CallRoom.Tile) -> TileExtras,
    landscape: Boolean,
    inPip: Boolean,
    onItemTap: (CallRoom.Tile, Kind) -> Unit,
    onMenu: (CallRoom.Tile) -> Unit,
    onFullscreen: (CallRoom.Tile, Kind) -> Unit,
    onPeople: () -> Unit,
    /** A tap on the focused item / empty stage: show or hide the call chrome. */
    onChrome: () -> Unit,
) {
    // Hysteresis needs time to pass, not only events: while someone talks, re-plan every second so a held speaker is promoted
    // (tiles only change when someone STARTS or STOPS talking — seen live: a speaker held for 9 s was never promoted).
    var tick by remember { androidx.compose.runtime.mutableIntStateOf(0) }
    val anyoneTalking = tiles.any { !it.isLocal && it.speaking }
    LaunchedEffect(anyoneTalking) { while (anyoneTalking) { delay(1_000); tick++ } }
    @Suppress("UNUSED_EXPRESSION") tick
    val byId = tiles.associateBy { it.identity }
    val people = tiles.map { it.person() }
    val order = choice.order
    val pick = choice.pick
    val now = System.currentTimeMillis()
    val speaking = tiles.filter { it.speaking && !it.isLocal }.map { it.identity }.toSet()
    val natural = StageLayout.plan(people)
    val selfKey = tiles.firstOrNull { it.isLocal }?.let { StageLayout.key(it.identity, Kind.Camera) }
    val stable = order.update(natural.items, speaking, tiles.associate { it.identity to it.lastSpokeAt }, now, selfKey = selfKey)
    val cams = natural.items.filter { it.kind == Kind.Camera && byId[it.id]?.isLocal != true }.map { it.id }.toSet()
    val speaker = pick.update(speaking, cams, now)
    // A focused item that went away (camera off, share ended, they left) falls back to the automatic choice.
    val focusKey = choice.focusKey?.takeIf { k -> natural.items.any { it.key == k } }
    val plan = StageLayout.plan(people, choice.userMode, focusKey, speaker, stable, choice.lastWatched)
    androidx.compose.runtime.SideEffect { choice.plan = plan; if (focusKey == null && choice.focusKey != null) choice.focusKey = null }

    // What each tile receives. Pager page / strip scroll feed in below; PiP keeps only its own item.
    var page by choice::page
    var stripVisible by remember { mutableStateOf<Set<String>?>(null) }
    // android-call-2: in PiP the window's own choice (Pip.pick / PipSelector) is what keeps receiving; on the call page the stage's
    // main item is what PiP would grow out of.
    val pipChoice by Pip.currentKey.collectAsState()
    val pipKey = if (inPip) pipChoice?.takeIf { it.endsWith("|Camera") || it.endsWith("|Share") } else pipItem(plan, tiles)
    // calls-ux-2 (B2): the first 20 s in PiP keep what was on the stage flowing at the low layer, so coming back from PiP (or from
    // home, which enters PiP) shows every picture at once instead of waiting for paused layers to resume. Then PiP's own item only.
    var pipGraceOver by remember { mutableStateOf(false) }
    LaunchedEffect(inPip) { pipGraceOver = false; if (inPip) { delay(PIP_GRACE_MS); pipGraceOver = true } }
    val wants = if (inPip && !pipGraceOver) StageLayout.pipGrace(StageLayout.quality(plan, page = page, stripVisible = null), pipKey) // the whole strip: in the PiP window only ~1 strip tile is "visible" (seen live)
        else StageLayout.quality(plan, page = page, stripVisible = stripVisible, background = inPip, pip = pipKey)
    LaunchedEffect(wants) { call.setVideoPlan(wants) }
    LaunchedEffect(pipKey) { call.stageMain.value = pipKey }

    when (plan.mode) {
        Mode.Roster -> RosterStage(call, tiles, extras, landscape, onMenu)
        Mode.Grid -> GridStage2(call, plan, byId, extras, landscape, onItemTap, onMenu, onFullscreen, onPeople, onPage = { page = it }, initialPage = page)
        Mode.Focus -> FocusStage2(call, plan, byId, extras, landscape, onItemTap, onMenu, onFullscreen, onChrome, onStripVisible = { stripVisible = it })
    }
}

/** The stage's main video item (CallRoom.stageMain). PiP itself chooses with Pip.pick / PipSelector, not from this. */
private fun pipItem(plan: StageLayout.Plan, @Suppress("UNUSED_PARAMETER") tiles: List<CallRoom.Tile>): String? {
    plan.main?.takeIf { it.isVideo }?.let { return it.key }
    plan.items.firstOrNull { it.kind == Kind.Share }?.let { return it.key }
    return null
}

// ── Roster (audio only) ─────────────────────────────────────────────────────────────

/**
 * Nobody on camera and nothing shared: the call screen is the list of people (Discord voice / Meet
 * people panel). Stable order — you first, then by name — so a row never moves under your finger
 * while people talk; whoever talks gets a thin ring in place (no words, no glow), and someone talking out
 * of view shows in a chip at the top that scrolls to them. Short calls get roomy rows.
 */
@Composable
fun RosterStage(call: CallRoom, tiles: List<CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, landscape: Boolean, onMenu: (CallRoom.Tile) -> Unit) {
    // Dev-only design variant (docs/design/call-layouts.md §4, rejected): speaking people first.
    val sorted = if (devVariant() == "roster_speaking_first") tiles.sortedWith(compareByDescending<CallRoom.Tile> { it.isLocal }.thenByDescending { it.speaking }.thenBy { it.name.lowercase() }) else rosterOrder(tiles)
    val roomy = sorted.size <= 3 && !landscape
    val state = rememberLazyListState()
    val shown by remember { derivedStateOf { state.layoutInfo.visibleItemsInfo.filter { it.offset >= 0 && it.offset + it.size <= state.layoutInfo.viewportEndOffset }.mapNotNull { it.key as? String }.toSet() } }
    val hiddenSpeakers = sorted.filter { it.speaking && !it.micMuted && it.identity !in shown && shown.isNotEmpty() }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    Box(Modifier.fillMaxSize()) {
        if (landscape) {
            LazyVerticalGrid(GridCells.Fixed(2), Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                items(sorted, key = { it.identity }) { t -> RosterRow(call, t, extras(t), roomy = false) { onMenu(t) } }
            }
        } else LazyColumn(
            state = state, modifier = Modifier.fillMaxSize(),
            verticalArrangement = if (roomy) Arrangement.spacedBy(10.dp, Alignment.CenterVertically) else Arrangement.spacedBy(6.dp),
            contentPadding = PaddingValues(bottom = 8.dp),
        ) {
            items(sorted, key = { it.identity }) { t -> RosterRow(call, t, extras(t), roomy) { onMenu(t) } }
        }
        // Someone talking out of view: a chip FLOATS over the top of the list (it used to be a row that pushed the list down
        // by 36 dp each time — the list jumped). Tap scrolls to them.
        if (hiddenSpeakers.isNotEmpty()) Box(Modifier.align(Alignment.TopCenter).padding(top = 6.dp)) {
            SpeakingChip2(hiddenSpeakers.map { it.name }, solid = true) {
                val i = sorted.indexOfFirst { it.identity == hiddenSpeakers.first().identity }
                if (i >= 0) scope.launch { state.animateScrollToItem(i) }
            }
        }
    }
}

/** You first, then everyone by name (case-insensitive) — stable while people talk. */
fun rosterOrder(tiles: List<CallRoom.Tile>) = tiles.sortedWith(compareByDescending<CallRoom.Tile> { it.isLocal }.thenBy { it.name.lowercase() }.thenBy { it.identity })

/** One person in the call: avatar in the speaking ring, name in role colour, what they are doing, mute / deafen / moderator / share / camera marks. */
@Composable
fun RosterRow(call: CallRoom?, t: CallRoom.Tile, x: TileExtras, roomy: Boolean, onClick: () -> Unit) {
    val m = x.member
    val muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
    val deaf = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
    val serverMod = m?.serverMuted == true || m?.serverDeafened == true || t.serverMutedAudio || t.serverDeafened
    val speaking = t.speaking && !muted && !deaf
    // calls-ux-2 (owner L1): no "Speaking" / "Muted" words and no row tint — speaking is the avatar's thin ring, mute / deafen
    // are the red badge (a moderator's in the server-red colour + the shield). Only facts with no icon keep a line.
    val status = when {
        t.sharing && !t.isLocal -> "Sharing their screen"
        t.isLocal && t.sharing -> "Sharing your screen"
        t.videoHidden -> "Video hidden"
        else -> null
    }
    val name = if (t.isLocal) "${t.name} (you)" else t.name
    Row(
        Modifier.fillMaxWidth().heightIn(min = if (roomy) 88.dp else 64.dp).clip(RoundedCornerShape(16.dp))
            .background(Cl.Colors.deep)
            .clickable(onClickLabel = "Options for $name", onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = name + (if (speaking) ", speaking" else "") + (if (deaf) (if (serverMod) ", deafened by a moderator" else ", deafened") else if (muted) (if (serverMod) ", muted by a moderator" else ", muted") else "") + (status?.let { ", $it" } ?: "") + (if (t.hasCamera && !t.isShare) ", camera on" else "") }
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Box {
            SpeakingAvatar(t.identity, t.name, if (roomy) 64.dp else 44.dp, speaking, dimmed = muted || deaf, glow = if (roomy) 8.dp else 5.dp)
            if (muted || deaf) Box(
                Modifier.align(Alignment.BottomEnd).size(if (roomy) 22.dp else 18.dp).background(if (serverMod) CallLook.serverRed else Cl.Colors.flash, CircleShape).border(2.dp, Cl.Colors.abyss, CircleShape),
                contentAlignment = Alignment.Center,
            ) { ClIcon(if (deaf) ClIcons.HeadphonesOff else ClIcons.MicOff, if (roomy) 11.dp else 9.dp, Color.White) }
        }
        Column(Modifier.weight(1f)) {
            ClText(name, RowName, color = x.nameColor ?: Cl.Colors.text, maxLines = 1)
            if (status != null) ClText(status, RowSub, color = Cl.Colors.muted, maxLines = 1)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            chat.cipherline.nativeapp.calls.annotation.AnnotationGrantBadge(t.identity, 14.dp) // lane annotation
            if (t.moderated) ClIcon(ClIcons.Shield, 15.dp, CallLook.serverRed)
            if (t.sharing && t.viewers.isNotEmpty()) { ClIcon(ClIcons.Eye, 14.dp, Cl.Colors.glow); ClText("${t.viewers.size}", Small, color = Cl.Colors.glow) }
            if (t.sharing) ClIcon(ClIcons.ScreenShare, 15.dp, if (t.shareGate) Cl.Colors.lume else Cl.Colors.muted)
            if (t.isLocal && call != null) LocalPing(call, t)
        }
    }
}

/** Your own connection on your row (CALL-028): signal bars + ping, polled while the roster is on screen. */
@Composable
private fun LocalPing(call: CallRoom, t: CallRoom.Tile) {
    var pingMs by remember { mutableStateOf<Double?>(null) }
    LaunchedEffect(call) { while (true) { runCatching { call.statsSample() }.getOrNull()?.let { pingMs = it.rttMs }; delay(2_000) } }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        SignalBars(t.quality, 14.dp)
        ClText(pingMs?.let { "${it.toInt()}ms" } ?: "—", CallLook.timer, color = pingColor(pingMs), modifier = Modifier.semantics { contentDescription = pingMs?.let { "Ping ${it.toInt()} milliseconds" } ?: "Ping not measured yet" })
    }
}

// ── Grid ───────────────────────────────────────────────────────────────────────────

@Composable
private fun GridStage2(
    call: CallRoom, plan: StageLayout.Plan, byId: Map<String, CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, landscape: Boolean,
    onItemTap: (CallRoom.Tile, Kind) -> Unit, onMenu: (CallRoom.Tile) -> Unit, onFullscreen: (CallRoom.Tile, Kind) -> Unit, onPeople: () -> Unit, onPage: (Int) -> Unit,
    initialPage: Int = 0,
) {
    val pages = plan.pages
    val pager = rememberPagerState(initialPage = initialPage.coerceIn(0, pages - 1)) { pages }
    LaunchedEffect(pager.settledPage, pages) { onPage(pager.settledPage.coerceAtMost(pages - 1)) }
    val onPage = plan.page(pager.currentPage.coerceAtMost(pages - 1)).map { it.id }.toSet()
    val audioTiles = plan.audio.mapNotNull { byId[it] }
    val offscreenSpeakers = (plan.items.map { it.id }.distinct().mapNotNull { byId[it] } + audioTiles).filter { it.speaking && !it.micMuted && it.identity !in onPage && it.identity !in plan.audio.take(8) }
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        HorizontalPager(pager, modifier = Modifier.weight(1f).fillMaxWidth(), pageSpacing = 12.dp, beyondViewportPageCount = 0, key = { it }) { p ->
            GridPage(call, plan.page(p), byId, extras, landscape, onItemTap, onMenu, onFullscreen)
        }
        // One fixed-height row: page position (dots + "2 of 3"), or who is speaking off this page. Fixed, so nothing resizes.
        if (pages > 1 || offscreenSpeakers.isNotEmpty()) Box(Modifier.fillMaxWidth().height(28.dp), contentAlignment = Alignment.Center) {
            if (offscreenSpeakers.isNotEmpty() && pages > 1) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                PageDots2(pages, pager.currentPage); SpeakingChip2(offscreenSpeakers.map { it.name }, compact = true) { onPeople() }
            } else if (offscreenSpeakers.isNotEmpty()) SpeakingChip2(offscreenSpeakers.map { it.name }) { onPeople() }
            else PageDots2(pages, pager.currentPage)
        }
        if (audioTiles.isNotEmpty()) AudioRow(audioTiles, extras, compact = landscape, onPeople = onPeople, onMenu = onMenu)
    }
}

@Composable
private fun GridPage(
    call: CallRoom, slice: List<StageLayout.Item>, byId: Map<String, CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, landscape: Boolean,
    onItemTap: (CallRoom.Tile, Kind) -> Unit, onMenu: (CallRoom.Tile) -> Unit, onFullscreen: (CallRoom.Tile, Kind) -> Unit,
) {
    val (cols, rows) = StageLayout.gridShape(slice.size, landscape)
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (r in 0 until rows) {
            val row = slice.drop(r * cols).take(cols)
            if (row.isEmpty()) continue
            Row(Modifier.weight(1f).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { item -> ItemTile(call, item, byId, extras, large = slice.size <= 2, focused = false, Modifier.weight(1f).fillMaxHeight(), onItemTap, onMenu, onFullscreen) }
                // Portrait 3-up: the lone last tile spans the row; landscape keeps equal widths.
                if (landscape) repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

/** One stage item: a camera / share tile, or a share you have not opened yet (the Watch card). */
@Composable
private fun ItemTile(
    call: CallRoom, item: StageLayout.Item, byId: Map<String, CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, large: Boolean, focused: Boolean, modifier: Modifier,
    onItemTap: (CallRoom.Tile, Kind) -> Unit, onMenu: (CallRoom.Tile) -> Unit, onFullscreen: (CallRoom.Tile, Kind) -> Unit, onTapOverride: (() -> Unit)? = null,
) {
    val base = byId[item.id] ?: return
    if (item.kind == Kind.ShareGate) { ShareGateCard(call, base, large, modifier) { onMenu(base) }; return }
    val t = remember(base, item.kind) { base.forItem(item.kind) }
    // The PiP window grows out of the tile it will show (PictureInPictureParams.sourceRectHint).
    val pipHint = Modifier.onGloballyPositioned { c ->
        if (Pip.currentKey.value == item.key) c.boundsInWindow().let { b -> Pip.hint = android.graphics.Rect(b.left.toInt(), b.top.toInt(), b.right.toInt(), b.bottom.toInt()) }
    }
    ParticipantTile(call, t, extras(base), large = large, focused = focused, modifier = modifier.then(pipHint),
        onTap = onTapOverride ?: { onItemTap(base, item.kind) }, onLongPress = { onMenu(base) }, onFullscreen = { onFullscreen(base, item.kind) })
}

/**
 * Desktop ScreenShareGate as a stage card: "<name> is sharing their screen" + a big Watch button.
 * Shares are opt-in to receive (bandwidth + privacy of attention), but starting to watch must be one
 * obvious tap — it used to be a small pill over a camera, or nothing at all in a big call.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ShareGateCard(call: CallRoom, t: CallRoom.Tile, large: Boolean, modifier: Modifier, onLongPress: () -> Unit) {
    Box(
        modifier.clip(RoundedCornerShape(16.dp)).background(Cl.Colors.deep).border(1.5.dp, Cl.Colors.lume.copy(alpha = 0.45f), RoundedCornerShape(16.dp))
            .combinedClickable(onClickLabel = "Watch ${t.name}'s screen", onClick = { call.watchShare(t.identity) }, onLongClick = onLongPress)
            .semantics(mergeDescendants = true) { contentDescription = "${t.name} is sharing their screen. Watch"; role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        BoxWithConstraints(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            val tiny = maxHeight < 110.dp || maxWidth < 120.dp
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(if (tiny) 4.dp else 10.dp), modifier = Modifier.padding(8.dp)) {
                if (!tiny) ClIcon(ClIcons.ScreenShare, if (large) 34.dp else 24.dp, Cl.Colors.lume)
                ClText(if (tiny) t.name else "${t.name} is sharing their screen", Small, color = Cl.Colors.text, maxLines = 2)
                Row(
                    Modifier.heightIn(min = if (tiny) 32.dp else 44.dp).clip(RoundedCornerShape(50)).background(Cl.Colors.lume).padding(horizontal = if (tiny) 12.dp else 20.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) { ClIcon(ClIcons.Eye, 15.dp, Cl.Colors.onLume); ClText("Watch", Small, color = Cl.Colors.onLume) }
                if (!tiny && t.viewers.isNotEmpty()) ClText("${t.viewers.size} watching", Small, color = Cl.Colors.faint)
            }
        }
    }
}

// ── Focus ──────────────────────────────────────────────────────────────────────────

@Composable
private fun FocusStage2(
    call: CallRoom, plan: StageLayout.Plan, byId: Map<String, CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, landscape: Boolean,
    onItemTap: (CallRoom.Tile, Kind) -> Unit, onMenu: (CallRoom.Tile) -> Unit, onFullscreen: (CallRoom.Tile, Kind) -> Unit, onChrome: () -> Unit,
    onStripVisible: (Set<String>) -> Unit,
) {
    val main = plan.main ?: return
    val strip = plan.strip
    val audio = plan.audio.mapNotNull { byId[it] }
    val state = rememberLazyListState()
    val visible by remember { derivedStateOf { state.layoutInfo.visibleItemsInfo.mapNotNull { it.key as? String }.toSet() } }
    LaunchedEffect(visible, landscape) { if (landscape || visible.isNotEmpty()) onStripVisible(visible) }
    val gap = 8.dp
    val mainTile = @Composable { m: Modifier -> ItemTile(call, main, byId, extras, large = true, focused = true, m, onItemTap, onMenu, onFullscreen, onTapOverride = onChrome) }
    // Dev-only design variant (rejected, §4): the share on the top half, the other cameras in a grid under it.
    if (devVariant() == "share_split" && !landscape) {
        LaunchedEffect(Unit) { onStripVisible(strip.map { it.key }.toSet()) }
        Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(gap)) {
            mainTile(Modifier.weight(1f).fillMaxWidth())
            Box(Modifier.weight(1f).fillMaxWidth()) { GridPage(call, strip.take(4), byId, extras, false, onItemTap, onMenu, onFullscreen) }
        }
        return
    }
    if (landscape) Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(gap)) {
        mainTile(Modifier.weight(1f).fillMaxHeight())
        if (strip.isNotEmpty() || audio.isNotEmpty()) LazyColumn(state = state, verticalArrangement = Arrangement.spacedBy(gap), modifier = Modifier.width(156.dp).fillMaxHeight()) {
            stripItems(call, strip, audio, byId, extras, vertical = true, onItemTap, onMenu, onFullscreen)
        }
    } else BoxWithConstraints(Modifier.fillMaxSize()) {
        // Portrait: the focused item takes the height its picture needs (a 16:9 share on a 360 dp phone is ~200 dp tall), not
        // the whole stage with letterbox bars. When that leaves room, the rest of the call is a 2-column grid under it (the
        // "split" variant's strength) instead of a thin strip; a tall picture (a phone's screen, a portrait camera) keeps the
        // stage and the one-row filmstrip.
        val aspect = byId[main.id]?.let { if (main.kind == Kind.Share) it.forItem(Kind.Share).videoAspect ?: (16f / 9f) else null }
        val hasRest = strip.isNotEmpty() || audio.isNotEmpty()
        val natural = if (aspect != null && aspect > 0f) maxWidth / aspect + 8.dp else maxHeight
        val leftover = maxHeight - natural - gap
        val gridBelow = hasRest && leftover >= 200.dp
        val gridState = androidx.compose.foundation.lazy.grid.rememberLazyGridState()
        val gridVisible by remember { derivedStateOf { gridState.layoutInfo.visibleItemsInfo.mapNotNull { it.key as? String }.toSet() } }
        if (gridBelow) LaunchedEffect(gridVisible) { onStripVisible(gridVisible) }
        Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(gap)) {
            mainTile(if (gridBelow) Modifier.fillMaxWidth().height(natural) else Modifier.weight(1f).fillMaxWidth())
            if (gridBelow) LazyVerticalGrid(
                GridCells.Fixed(2), state = gridState, modifier = Modifier.fillMaxWidth().weight(1f),
                horizontalArrangement = Arrangement.spacedBy(gap), verticalArrangement = Arrangement.spacedBy(gap),
            ) {
                val rowH = ((leftover - gap) / 2).coerceIn(96.dp, 170.dp)
                items(strip, key = { it.key }) { item -> ItemTile(call, item, byId, extras, large = false, focused = false, Modifier.fillMaxWidth().height(rowH), onItemTap, onMenu, onFullscreen) }
                items(audio, key = { "a|" + it.identity }) { t -> StripPerson(t, extras(t), vertical = true, Modifier.fillMaxWidth().height(64.dp)) { onMenu(t) } }
            }
            else if (hasRest) LazyRow(state = state, horizontalArrangement = Arrangement.spacedBy(gap), modifier = Modifier.fillMaxWidth().height(104.dp)) {
                stripItems(call, strip, audio, byId, extras, vertical = false, onItemTap, onMenu, onFullscreen)
            }
        }
    }
}

private fun androidx.compose.foundation.lazy.LazyListScope.stripItems(
    call: CallRoom, strip: List<StageLayout.Item>, audio: List<CallRoom.Tile>, byId: Map<String, CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, vertical: Boolean,
    onItemTap: (CallRoom.Tile, Kind) -> Unit, onMenu: (CallRoom.Tile) -> Unit, onFullscreen: (CallRoom.Tile, Kind) -> Unit,
) {
    items(strip, key = { it.key }) { item ->
        val m = if (vertical) Modifier.fillMaxWidth().height(96.dp) else Modifier.width(140.dp).fillMaxHeight()
        ItemTile(call, item, byId, extras, large = false, focused = false, m, onItemTap, onMenu, onFullscreen)
    }
    items(audio, key = { "a|" + it.identity }) { t ->
        val m = if (vertical) Modifier.fillMaxWidth().height(64.dp) else Modifier.width(76.dp).fillMaxHeight()
        StripPerson(t, extras(t), vertical, m) { onMenu(t) }
    }
}

/** Someone without video in the filmstrip: their avatar in the speaking ring + name. */
@Composable
private fun StripPerson(t: CallRoom.Tile, x: TileExtras, vertical: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val m = x.member
    val muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
    val deaf = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
    val speaking = t.speaking && !muted && !deaf
    val name = if (t.isLocal) "You" else t.name
    val content: @Composable () -> Unit = {
        Box {
            SpeakingAvatar(t.identity, t.name, 40.dp, speaking, dimmed = muted || deaf, glow = 4.dp)
            if (muted || deaf) Box(Modifier.align(Alignment.BottomEnd).size(16.dp).background(Cl.Colors.flash, CircleShape).border(2.dp, Cl.Colors.abyss, CircleShape), contentAlignment = Alignment.Center) {
                ClIcon(if (deaf) ClIcons.HeadphonesOff else ClIcons.MicOff, 8.dp, Color.White)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            ClText(name, Small, color = x.nameColor ?: CallLook.cardText, maxLines = 1)
            chat.cipherline.nativeapp.calls.annotation.AnnotationGrantBadge(t.identity, 11.dp) // lane annotation
        }
    }
    val mod = modifier.clip(RoundedCornerShape(14.dp)).background(Cl.Colors.deep).clickable(onClickLabel = "Options for $name", onClick = onClick)
        .semantics(mergeDescendants = true) { contentDescription = name + (if (speaking) ", speaking" else "") + (if (deaf) ", deafened" else if (muted) ", muted" else "") }
        .padding(6.dp)
    if (vertical) Row(mod, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) { content() }
    else Column(mod, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically)) { content() }
}

/** DEV builds only: `cl_dev_setting dev.call_layout_variant=<name>` renders a rejected design alternative for the design doc. */
private fun devVariant(): String? = if (chat.cipherline.nativeapp.BuildConfig.IS_DEV) MainSafeSettings.get("dev.call_layout_variant")?.takeIf { it.isNotBlank() && it != "none" } else null

// ── shared bits ────────────────────────────────────────────────────────────────────

/** Everyone without video under the grid (desktop AudioOnlyStrip): scrolls sideways; the people button opens the full list. */
@Composable
private fun AudioRow(audio: List<CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, compact: Boolean, onPeople: () -> Unit, onMenu: (CallRoom.Tile) -> Unit) {
    val av = if (compact) 32.dp else 40.dp
    Row(
        Modifier.fillMaxWidth().height(if (compact) 52.dp else 64.dp).clip(RoundedCornerShape(14.dp)).background(Cl.Colors.deep).padding(start = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        LazyRow(Modifier.weight(1f).fillMaxHeight(), horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.CenterVertically) {
            items(audio, key = { it.identity }) { t ->
                val m = extras(t).member
                val muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
                val deaf = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
                Box(
                    Modifier.size(av + 12.dp).clip(CircleShape).clickable(onClickLabel = "Options for ${if (t.isLocal) "you" else t.name}") { onMenu(t) }
                        .semantics(mergeDescendants = true) { contentDescription = (if (t.isLocal) "You" else t.name) + (if (t.speaking && !muted) ", speaking" else "") + (if (deaf) ", deafened" else if (muted) ", muted" else "") },
                    contentAlignment = Alignment.Center,
                ) {
                    SpeakingAvatar(t.identity, t.name, av, t.speaking && !muted && !deaf, dimmed = muted || deaf, glow = 4.dp)
                    if (muted || deaf) Box(Modifier.align(Alignment.BottomEnd).padding(4.dp).size(15.dp).background(Cl.Colors.flash, CircleShape).border(1.5.dp, Cl.Colors.abyss, CircleShape), contentAlignment = Alignment.Center) {
                        ClIcon(if (deaf) ClIcons.HeadphonesOff else ClIcons.MicOff, 8.dp, Color.White)
                    }
                }
            }
        }
        Box(
            Modifier.size(48.dp).clip(CircleShape).clickable(onClick = onPeople).semantics { contentDescription = "${audio.size} without video. Show everyone"; role = Role.Button },
            contentAlignment = Alignment.Center,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) { ClIcon(ClIcons.Users, 15.dp, Cl.Colors.muted); Spacer(Modifier.width(3.dp)); ClText("${audio.size}", Small, color = Cl.Colors.muted) }
        }
    }
}

@Composable
fun SpeakingChip2(names: List<String>, compact: Boolean = false, solid: Boolean = false, onClick: () -> Unit) {
    val text = when (names.size) { 1 -> "${names[0]} is speaking"; 2 -> if (compact) "${names[0]} +1 speaking" else "${names[0]} and ${names[1]} are speaking"; else -> "${names[0]} and ${names.size - 1} others are speaking" }
    Row(
        // calls-ux-2: neutral chip (no green wash / border); the small dot is the only colour.
        Modifier.clip(RoundedCornerShape(50)).background(if (solid) Cl.Colors.raise else Color.White.copy(alpha = 0.08f)).border(1.dp, Color.White.copy(alpha = 0.10f), RoundedCornerShape(50))
            .clickable(onClick = onClick).semantics(mergeDescendants = true) { contentDescription = text }.padding(horizontal = 12.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(Modifier.size(7.dp).background(Cl.Colors.speakingRing, CircleShape))
        ClText(text, Small, color = Cl.Colors.text, maxLines = 1, modifier = Modifier.widthIn(max = 220.dp))
    }
}

@Composable
private fun PageDots2(pages: Int, current: Int) {
    Row(
        Modifier.semantics { contentDescription = "Page ${current + 1} of $pages. Swipe for more" },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        repeat(pages) { i -> Box(Modifier.size(if (i == current) 8.dp else 6.dp).background(if (i == current) Cl.Colors.lume else Color.White.copy(alpha = 0.3f), CircleShape)) }
        ClText("${current + 1} / $pages", Small, color = Cl.Colors.muted)
    }
}

/**
 * The visible layout switch on the call page itself (it was buried in More): Grid | Focus.
 * Shown whenever there is video to arrange; the selected side reflects what is on screen.
 */
@Composable
fun LayoutSwitch(mode: Mode, onGrid: () -> Unit, onFocus: () -> Unit, vertical: Boolean = false) {
    val seg = @Composable { icon: ClIconData, label: String, on: Boolean, click: () -> Unit ->
        Box(
            Modifier.size(48.dp).clip(CircleShape).background(if (on) Color.White.copy(alpha = 0.16f) else Color.Transparent)
                .clickable(onClick = click).semantics { contentDescription = label; role = Role.Tab; selected = on },
            contentAlignment = Alignment.Center,
        ) { ClIcon(icon, 18.dp, if (on) Cl.Colors.text else Cl.Colors.muted) }
    }
    val mod = Modifier.clip(RoundedCornerShape(50)).background(Color.White.copy(alpha = 0.06f)).padding(2.dp)
    if (vertical) Column(mod) { seg(ClIcons.Grid, "Grid layout", mode == Mode.Grid, onGrid); seg(ClIcons.Expand, "Focus layout", mode == Mode.Focus, onFocus) }
    else Row(mod) { seg(ClIcons.Grid, "Grid layout", mode == Mode.Grid, onGrid); seg(ClIcons.Expand, "Focus layout", mode == Mode.Focus, onFocus) }
}
