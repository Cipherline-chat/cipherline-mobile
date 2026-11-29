package chat.cipherline.nativeapp.calls

import android.app.Activity
import chat.cipherline.nativeapp.calls.annotation.AnnotationFullscreenLayer
import android.content.Context
import android.content.ContextWrapper
import android.content.pm.ActivityInfo
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.animation.core.VectorConverter
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.collectAsState
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/*
 * Large calls, fullscreen and the self-view (owner 2026-11-14: "handle a lot of members, both
 * video members, screenshare and non video members… full screen… flipping, landscape").
 *
 * Small call (≤ 6 others): every remote gets a grid tile (CallTiles.GridStage).
 * Large call: video first — screen shares, then cameras — in a PAGED grid (2×2 portrait, 3×2
 * landscape; 1–2 videos stack / sit side by side), never shrunk below a readable size; everyone
 * without video collapses into one avatar strip under it ("+N" opens the participant list). No
 * video at all: a paged avatar grid (12 per page). The latest speaker is promoted onto the page you
 * are on, and anyone speaking off-screen shows in an "X is speaking" chip. Only the tiles on the
 * page receive video (CallRoom.setVisibleVideo); everything else is disabled on the SFU.
 */

/** How many others fit the plain grid before the call switches to the large layout. */
const val SMALL_CALL_MAX = 6

data class StagePlan(val videos: List<CallRoom.Tile>, val audio: List<CallRoom.Tile>)

/**
 * Shares first, then cameras in join order with the latest speaker promoted into [firstPage].
 * Your own tile (when [remotes] carries it — 2+ others): your camera takes the last slot of the
 * first page so you always see what you send; without a camera you lead the audio strip.
 */
fun planStage(remotes: List<CallRoom.Tile>, firstPage: Int): StagePlan {
    val me = remotes.firstOrNull { it.isLocal }
    val others = remotes.filter { !it.isLocal }
    val shares = others.filter { it.video != null && it.isShare }
    val cams = others.filter { it.video != null && !it.isShare }.toMutableList()
    val selfCam = me?.takeIf { it.video != null }
    // Slots on the first page left for cameras (your own takes one).
    val camSlots = (firstPage - shares.size - (if (selfCam != null) 1 else 0)).coerceAtLeast(1)
    val latest = cams.maxByOrNull { it.lastSpokeAt }?.takeIf { it.lastSpokeAt > 0 }
    val slot = camSlots - 1
    if (latest != null && cams.indexOf(latest) > slot) { cams.remove(latest); cams.add(slot.coerceAtMost(cams.size), latest) }
    val videos = (shares + cams).toMutableList()
    if (selfCam != null) videos.add((firstPage - 1).coerceIn(0, videos.size), selfCam)
    val audio = others.filter { it.video == null }.sortedByDescending { it.speaking }
    return StagePlan(videos, (if (me != null && selfCam == null) listOf(me) else emptyList()) + audio)
}

fun pageSize(landscape: Boolean) = if (landscape) 6 else 4

private val ChipText = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 12.sp, lineHeight = 16.sp)

/**
 * The large-call stage. [onVisible] reports which identities are on screen (they get video).
 */
@Composable
fun BigStage(
    call: CallRoom,
    plan: StagePlan,
    extras: (CallRoom.Tile) -> TileExtras,
    landscape: Boolean,
    onTap: (CallRoom.Tile) -> Unit,
    onLongPress: (CallRoom.Tile) -> Unit,
    onFullscreen: (CallRoom.Tile) -> Unit,
    onPeople: () -> Unit,
    onVisible: (Set<String>) -> Unit,
) {
    val videoMode = plan.videos.isNotEmpty()
    val items = if (videoMode) plan.videos else plan.audio
    val per = if (videoMode) pageSize(landscape) else 12
    val pages = ((items.size + per - 1) / per).coerceAtLeast(1)
    val pager = rememberPagerState { pages }
    val onPage = items.drop(pager.currentPage * per).take(per)
    val stripFits = remember(landscape) { if (landscape) 12 else 6 }
    LaunchedEffect(onPage.map { it.identity }, videoMode) { onVisible(if (videoMode) onPage.map { it.identity }.toSet() else emptySet()) }
    val visibleIds = onPage.map { it.identity }.toSet() + if (videoMode) plan.audio.take(stripFits).map { it.identity } else emptyList()
    val offscreenSpeakers = (plan.videos + plan.audio).filter { it.speaking && !it.micMuted && it.identity !in visibleIds }
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.weight(1f).fillMaxWidth()) {
            HorizontalPager(pager, modifier = Modifier.fillMaxSize(), pageSpacing = 8.dp, key = { it }) { page ->
                val slice = items.drop(page * per).take(per)
                if (videoMode) VideoPage(call, slice, extras, landscape, onTap, onLongPress, onFullscreen)
                else AvatarPage(slice, extras, landscape, onLongPress)
            }
            // Landscape has no row to spare: the chip floats top-centre, clear of the tiles' corner
            // chrome (pin / encryption top corners, name pill / fullscreen bottom corners).
            if (landscape && offscreenSpeakers.isNotEmpty()) Box(Modifier.align(Alignment.TopCenter).padding(top = 6.dp)) { SpeakingChip(offscreenSpeakers.map { it.name }) { onPeople() } }
        }
        // Portrait: one fixed row under the stage for the page dots, which the "X is speaking" chip
        // takes over while someone off-page talks (it used to float over the bottom tiles' name
        // pills and fullscreen buttons). Fixed height, so a speaker starting never resizes the grid.
        if (!landscape) Box(Modifier.fillMaxWidth().height(30.dp), contentAlignment = Alignment.Center) {
            if (offscreenSpeakers.isNotEmpty()) SpeakingChip(offscreenSpeakers.map { it.name }) { onPeople() }
            else if (pages > 1) PageDots(pages, pager.currentPage)
        } else if (pages > 1) PageDots(pages, pager.currentPage)
        if (videoMode && plan.audio.isNotEmpty()) AudioStrip(plan.audio, extras, stripFits, onPeople, compact = landscape)
    }
}

@Composable
private fun VideoPage(call: CallRoom, slice: List<CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, landscape: Boolean, onTap: (CallRoom.Tile) -> Unit, onLongPress: (CallRoom.Tile) -> Unit, onFullscreen: (CallRoom.Tile) -> Unit) {
    val cols = when { slice.size <= 1 -> 1; !landscape && slice.size == 2 -> 1; landscape -> minOf(3, slice.size).coerceAtLeast(if (slice.size == 4) 2 else 1); else -> 2 }
    val rows = (slice.size + cols - 1) / cols
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (r in 0 until rows) {
            Row(Modifier.weight(1f).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val row = slice.drop(r * cols).take(cols)
                row.forEach { t ->
                    ParticipantTile(call, t, extras(t), large = slice.size <= 2, focused = false, modifier = Modifier.weight(1f).fillMaxSize(),
                        onTap = { onTap(t) }, onLongPress = { onLongPress(t) }, onFullscreen = { onFullscreen(t) })
                }
                // Portrait: a lone last tile spans the row (3 → 2 + 1 wide). Landscape keeps equal widths.
                if (landscape) repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

@Composable
private fun AvatarPage(slice: List<CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, landscape: Boolean, onLongPress: (CallRoom.Tile) -> Unit) {
    val cols = if (landscape) 6 else 3
    val rows = (slice.size + cols - 1) / cols
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically)) {
        for (r in 0 until rows) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                val row = slice.drop(r * cols).take(cols)
                row.forEach { t -> AvatarCell(t, extras(t), Modifier.weight(1f)) { onLongPress(t) } }
                repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

/** A compact audio-only person: avatar in the speaking ring, mute badge, name (role colour). */
@Composable
fun AvatarCell(t: CallRoom.Tile, x: TileExtras, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val m = x.member
    val muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
    val deaf = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
    val speaking = t.speaking && !muted && !deaf
    Column(
        modifier.clip(RoundedCornerShape(14.dp)).background(Cl.Colors.deep).clickable(onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = (if (t.isLocal) "You" else t.name) + (if (speaking) ", speaking" else "") + (if (deaf) ", deafened" else if (muted) ", muted" else "") }
            .padding(vertical = 10.dp, horizontal = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box {
            SpeakingAvatar(t.identity, t.name, 52.dp, speaking, dimmed = muted || deaf, glow = 6.dp)
            if (muted || deaf) Box(
                Modifier.align(Alignment.BottomEnd).size(18.dp).background(if (m?.serverMuted == true || m?.serverDeafened == true || t.serverMutedAudio || t.serverDeafened) CallLook.serverRed else Cl.Colors.flash, CircleShape).border(2.dp, Cl.Colors.abyss, CircleShape),
                contentAlignment = Alignment.Center,
            ) { ClIcon(if (deaf) ClIcons.HeadphonesOff else ClIcons.MicOff, 9.dp, Color.White) }
        }
        ClText(if (t.isLocal) "You" else t.name, ChipText, color = x.nameColor ?: CallLook.cardText, maxLines = 1)
    }
}

/** Everyone without video under a video stage — desktop AudioOnlyStrip, with "+N" for the rest. */
@Composable
private fun AudioStrip(audio: List<CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, fits: Int, onPeople: () -> Unit, compact: Boolean = false) {
    val av = if (compact) 28.dp else 36.dp
    val shown = if (audio.size <= fits) audio else audio.take(fits - 1)
    val more = audio.size - shown.size
    Row(
        Modifier.fillMaxWidth().heightIn(min = if (compact) 48.dp else 56.dp).clip(RoundedCornerShape(14.dp)).background(Cl.Colors.deep).clickable(onClick = onPeople)
            .semantics(mergeDescendants = true) { contentDescription = "${audio.size} without video. Show everyone"; role = Role.Button }
            .padding(horizontal = 10.dp, vertical = if (compact) 4.dp else 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        shown.forEach { t ->
            val m = extras(t).member
            val muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
            SpeakingAvatar(t.identity, t.name, av, t.speaking && !muted, dimmed = muted, glow = 4.dp)
        }
        if (more > 0) Box(Modifier.size(av).background(Color.White.copy(alpha = 0.10f), CircleShape), contentAlignment = Alignment.Center) {
            ClText("+$more", ChipText, color = Cl.Colors.muted)
        }
        Spacer(Modifier.weight(1f))
        ClIcon(ClIcons.Users, 16.dp, Cl.Colors.faint)
    }
}

@Composable
private fun SpeakingChip(names: List<String>, onClick: () -> Unit) {
    val text = when (names.size) { 1 -> "${names[0]} is speaking"; 2 -> "${names[0]} and ${names[1]} are speaking"; else -> "${names[0]} and ${names.size - 1} others are speaking" }
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Row(
            Modifier.clip(RoundedCornerShape(50)).background(Cl.Colors.speakingRing.copy(alpha = 0.14f)).border(1.dp, Cl.Colors.speakingRing.copy(alpha = 0.4f), RoundedCornerShape(50))
                .clickable(onClick = onClick).semantics(mergeDescendants = true) { contentDescription = text }.padding(horizontal = 12.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Box(Modifier.size(7.dp).background(Cl.Colors.speakingRing, CircleShape))
            ClText(text, ChipText, color = Cl.Colors.text, maxLines = 1)
        }
    }
}

@Composable
private fun PageDots(pages: Int, current: Int) {
    Row(Modifier.fillMaxWidth().semantics { contentDescription = "Page ${current + 1} of $pages, swipe for more" }, horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally)) {
        repeat(pages) { i -> Box(Modifier.size(if (i == current) 8.dp else 6.dp).background(if (i == current) Cl.Colors.lume else Color.White.copy(alpha = 0.25f), CircleShape)) }
    }
}

/** Everyone in the call (desktop roster): speaking ring, role colour, mute / deafen / camera / share. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ParticipantListSheet(tiles: List<CallRoom.Tile>, extras: (CallRoom.Tile) -> TileExtras, onPick: (CallRoom.Tile) -> Unit, call: CallRoom? = null, onDismiss: () -> Unit) {
    // CALL-028: desktop's roster shows the local user's ping + signal bars (server calls only, "—" until the first sample).
    var pingMs by remember { mutableStateOf<Double?>(null) }
    if (call != null) androidx.compose.runtime.LaunchedEffect(call) {
        while (true) {
            runCatching { call.statsSample() }.getOrNull()?.let { pingMs = it.rttMs }
            kotlinx.coroutines.delay(2_000)
        }
    }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss, skipPartiallyExpanded = false)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        ClText("In this call · ${tiles.size}", Cl.Roles.title, modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp))
        // Stable order (call-layouts): you first, then by name - rows no longer jump while people talk.
        val sorted = rosterOrder(tiles)
        LazyColumn(Modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 12.dp)) {
            items(sorted, key = { it.identity }) { t ->
                val x = extras(t); val m = x.member
                val muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
                val deaf = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable { onDismiss(); onPick(t) }.padding(horizontal = 20.dp, vertical = 6.dp)
                        .semantics(mergeDescendants = true) { contentDescription = t.name + (if (t.isLocal) " (you)" else "") + (if (t.speaking && !muted) ", speaking" else "") + (if (deaf) ", deafened" else if (muted) ", muted" else "") + (if (t.isShare) ", sharing screen" else if (t.video != null) ", camera on" else "") },
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    SpeakingAvatar(t.identity, t.name, 36.dp, t.speaking && !muted && !deaf, dimmed = muted || deaf, glow = 4.dp)
                    ClText(t.name + if (t.isLocal) " (you)" else "", Cl.Roles.rowTitle, color = x.nameColor, maxLines = 1, modifier = Modifier.weight(1f))
                    if (t.isLocal && call != null) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        SignalBars(t.quality, 14.dp)
                        ClText(pingMs?.let { "${it.toInt()}ms" } ?: "—", CallLook.timer, color = pingColor(pingMs), modifier = Modifier.semantics { contentDescription = pingMs?.let { "Ping ${it.toInt()} milliseconds" } ?: "Ping not measured yet" })
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        // Live room state for media (what you actually receive); the roster adds moderation.
                        val serverMod = m?.serverMuted == true || m?.serverDeafened == true || t.serverMutedAudio || t.serverDeafened
                        if (deaf) ClIcon(ClIcons.HeadphonesOff, 14.dp, if (serverMod) CallLook.serverRed else CallLook.selfRed)
                        else if (muted) ClIcon(ClIcons.MicOff, 14.dp, if (serverMod) CallLook.serverRed else CallLook.selfRed)
                        if (t.moderated) ClIcon(ClIcons.Shield, 14.dp, CallLook.serverRed)
                        if (t.sharing && t.viewers.isNotEmpty()) { ClIcon(ClIcons.Eye, 14.dp, Cl.Colors.glow); ClText("${t.viewers.size}", ChipText, color = Cl.Colors.glow) }
                        if (t.sharing || t.isShare) ClIcon(ClIcons.ScreenShare, 14.dp, if (t.shareGate) Cl.Colors.lume else Cl.Colors.muted)
                        if (t.hasCamera && !t.isShare || t.video != null && !t.isShare) ClIcon(ClIcons.Video, 14.dp, Cl.Colors.muted)
                    }
                }
            }
        }
    }
}

/** Flip your camera, on your own picture (self-view or your tile). 48 dp target, 28 dp disc. */
@Composable
fun FlipButton(call: CallRoom, modifier: Modifier = Modifier) {
    Box(
        modifier.size(48.dp).clickable { call.flipCamera() }.semantics { contentDescription = "Switch between front and back camera"; role = Role.Button },
        contentAlignment = Alignment.Center,
    ) { Box(Modifier.size(30.dp).background(Color.Black.copy(alpha = 0.45f), CircleShape), contentAlignment = Alignment.Center) { ClIcon(CallIcons.SwitchCamera, 16.dp, Color.White) } }
}

/** The renderer box shared by self-view and fullscreen (through the per-call renderer cache). */
@Composable
fun VideoBox(call: CallRoom, track: io.livekit.android.room.track.VideoTrack, mirror: Boolean, fit: Boolean) = CallVideo(call, track, mirror, fit)

fun Context.findActivity(): Activity? = when (this) { is Activity -> this; is ContextWrapper -> baseContext.findActivity(); else -> null }

/**
 * Fullscreen viewer (desktop FullscreenOverlay): one video or screen share fills the screen in
 * its own window (like the photo viewer), so it covers the call page's bars and controls whatever
 * window flags the call page carries. During a call the farm emulator still force-shows the status
 * bar (`forciblyShownTypes=statusBars`, a device policy) — the navigation bar hides. Pinch to
 * zoom + drag to pan, double-tap toggles 2.5× at the finger, swipe sideways between sources (when
 * not zoomed). The chrome — Close, the person's name with their mic / speaking state, Fill / Fit
 * (desktop "Fill Entire Screen"), the person's options (desktop's tile menu: pin, volume, mute for
 * me, hide video, profile, moderation) and Rotate — hides after a few seconds and comes back on a
 * tap; the name pill stays. Back and Close leave fullscreen. A screen share turns the phone to
 * landscape; rotating keeps the same person fullscreen ([onCurrent] follows the pager).
 */
@Composable
fun FullscreenViewer(
    call: CallRoom,
    sources: List<CallRoom.Tile>,
    startId: String,
    extras: (CallRoom.Tile) -> TileExtras = { TileExtras(null, null, false) },
    onCurrent: (String) -> Unit = {},
    onOptions: (CallRoom.Tile) -> Unit = {},
    /** call-layouts: a person's camera and their share are separate sources — key them apart. */
    keyOf: (CallRoom.Tile) -> String = { it.identity },
    /**
     * calls-3 (#7): the call controls (the call page's console: mic, audio, camera, share, ⋮, leave), shown with the chrome on a
     * tap — along the bottom in portrait, stacked on the right in landscape ([vertical] = true). Null = none (the viewer alone).
     */
    callControls: (@Composable (vertical: Boolean) -> Unit)? = null,
    /**
     * calls-3 (#7) — ANNOTATION SLOT, for the annotation lane: drawn in the top bar, in the place the old "Fill entire screen" square
     * button had, for someone ELSE's picture only (camera or screen share; never your own). It gets the tile on screen (its
     * `identity`, `isShare`, `video`). Keep it to one 48 dp control (e.g. `FsButton`-sized) so the bar still fits at 360 dp.
     * Default: nothing.
     */
    annotateSlot: @Composable (CallRoom.Tile) -> Unit = {},
    /** calls-3 (#5): the last frame of the tile that was tapped, shown at once until the fullscreen renderer draws its own. */
    peek: Pair<String, androidx.compose.ui.graphics.ImageBitmap>? = null,
    // Swipe DOWN (not zoomed) leaves full screen back to the call page ONLY (owner, build 3c1964b3: it must not minimise the call;
    // minimising is the call page's own swipe in Focus / Grid, CallGestures.kt).
    onExit: () -> Unit,
) {
    val ctx = LocalContext.current
    val activity = remember(ctx) { ctx.findActivity() }
    val start = sources.indexOfFirst { keyOf(it) == startId }.coerceAtLeast(0)
    val pager = rememberPagerState(initialPage = start) { sources.size }
    var controls by remember { mutableStateOf(true) }
    var zoomed by remember { mutableStateOf(false) }
    var fill by rememberSaveable { mutableStateOf(false) }
    var touch by remember { mutableIntStateOf(0) }
    val inPip by Pip.inPip.collectAsState()
    val a11y = remember(ctx) { (ctx.getSystemService(Context.ACCESSIBILITY_SERVICE) as? android.view.accessibility.AccessibilityManager)?.isTouchExplorationEnabled == true }
    val current = sources.getOrNull(pager.currentPage)
    // TalkBack users keep the chrome: a control that vanishes on a timer can't be found by touch.
    LaunchedEffect(controls, touch, a11y) { if (controls && !a11y) { delay(4_000); controls = false } }
    LaunchedEffect(pager.currentPage) { sources.getOrNull(pager.currentPage)?.let { onCurrent(keyOf(it)) } }
    // A source joining / leaving reorders the list: stay on the same person.
    LaunchedEffect(sources.map { keyOf(it) }) {
        val want = sources.indexOfFirst { keyOf(it) == startId }
        if (want >= 0 && want != pager.currentPage) pager.scrollToPage(want)
    }
    // A screen share reads best sideways: turn to landscape when one is opened; restore on the way out.
    DisposableEffect(activity) {
        val token = Any()
        if (sources.getOrNull(start)?.isShare == true) chat.cipherline.nativeapp.design.OrientationLock.hold(activity, token, ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE)
        onDispose { chat.cipherline.nativeapp.design.OrientationLock.release(activity, token) }
    }
    androidx.compose.ui.window.Dialog(
        onDismissRequest = onExit,
        properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        val view = LocalView.current
        val window = (view.parent as? androidx.compose.ui.window.DialogWindowProvider)?.window
        val chrome = controls && !inPip
        DisposableEffect(window, chrome) {
            if (window != null) {
                window.setWindowAnimations(0) // calls-3 (#5): no dialog fade/scale-in — the picture is there the frame the window is
                window.setDimAmount(0f)
                window.setLayout(android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.MATCH_PARENT)
                WindowCompat.setDecorFitsSystemWindows(window, false)
                if (android.os.Build.VERSION.SDK_INT >= 28) window.attributes = window.attributes.also { it.layoutInDisplayCutoutMode = android.view.WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES }
                val c = WindowInsetsControllerCompat(window, view)
                c.isAppearanceLightStatusBars = false; c.isAppearanceLightNavigationBars = false
                c.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                if (chrome) c.show(WindowInsetsCompat.Type.systemBars()) else c.hide(WindowInsetsCompat.Type.systemBars())
            }
            onDispose {}
        }
        // calls-ux-2 (owner L8): swipe DOWN (not zoomed in) takes the video out of full screen; it follows the finger and fades.
        val drop = remember { Animatable(0f) }
        val dropScope = rememberCoroutineScope()
        val dropAt = with(LocalDensity.current) { 140.dp.toPx() }
        val reduceDrop = LocalReduceMotion.current
        Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 1f - (drop.value / (dropAt * 3f)).coerceIn(0f, 0.6f)))
            .pointerInput(zoomed) {
                if (zoomed) return@pointerInput
                detectVerticalDragGestures(
                    onDragEnd = { if (drop.value > dropAt) onExit() else dropScope.launch { if (reduceDrop) drop.snapTo(0f) else drop.animateTo(0f, tween(Cl.Timings.viewEnter.toInt())) } },
                    onDragCancel = { dropScope.launch { drop.snapTo(0f) } },
                ) { ch, dy -> ch.consume(); dropScope.launch { drop.snapTo((drop.value + dy).coerceAtLeast(0f)) } }
            }
            .graphicsLayer { translationY = drop.value }) {
            HorizontalPager(pager, modifier = Modifier.fillMaxSize(), userScrollEnabled = !zoomed, key = { sources.getOrNull(it)?.let(keyOf) ?: it }) { page ->
                val t = sources.getOrNull(page) ?: return@HorizontalPager
                ZoomableVideo(call, t, active = page == pager.currentPage, fill = fill, onZoomed = { if (page == pager.currentPage) zoomed = it }, onTap = { controls = !controls; touch++ },
                    peek = peek?.takeIf { it.first == keyOf(t) }?.second)
            }
            AnnotationFullscreenLayer(call, current) // lane annotation: pen, toolbar, request dock
            val wide = androidx.compose.ui.platform.LocalConfiguration.current.orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE
            // The name pill stays when the chrome hides (desktop keeps the name on a fullscreen video); with the controls up (portrait:
            // along the bottom) the top bar names the person instead.
            if (current != null && !inPip && !(chrome && callControls != null && !wide)) FsNamePill(current, extras(current), Modifier.align(Alignment.BottomStart).navigationBarsPadding().displayCutoutPadding().padding(12.dp))
            AnimatedVisibility(chrome, enter = fadeIn(tween(Cl.Timings.press.toInt())), exit = fadeOut(tween(Cl.Timings.plainExit.toInt()))) {
                Box(Modifier.fillMaxSize()) {
                    // calls-3 (#7): the call's own controls — bottom in portrait, a rail on the right in landscape. A touch on them keeps
                    // the chrome up (the 4 s timer restarts) without taking the tap away from the button.
                    if (callControls != null) Box(
                        (if (wide) Modifier.align(Alignment.CenterEnd).fillMaxHeight().statusBarsPadding().navigationBarsPadding().displayCutoutPadding()
                        else Modifier.align(Alignment.BottomCenter).fillMaxWidth().navigationBarsPadding())
                            .background(if (wide) androidx.compose.ui.graphics.Brush.horizontalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = 0.55f))) else androidx.compose.ui.graphics.Brush.verticalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = 0.6f))))
                            .pointerInput(Unit) { awaitEachGesture { awaitFirstDown(requireUnconsumed = false, pass = androidx.compose.ui.input.pointer.PointerEventPass.Initial); touch++ } },
                        contentAlignment = Alignment.Center,
                    ) { callControls(wide) }
                    Row(
                        Modifier.fillMaxWidth().background(androidx.compose.ui.graphics.Brush.verticalGradient(listOf(Color.Black.copy(alpha = 0.7f), Color.Black.copy(alpha = 0.35f), Color.Transparent)))
                            .statusBarsPadding().displayCutoutPadding().padding(start = 4.dp, end = if (callControls != null && wide) 72.dp else 4.dp, top = 4.dp, bottom = 20.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        FsButton(ClIcons.Close, "Exit full screen", filled = true) { onExit() }
                        Spacer(Modifier.width(6.dp))
                        Column(Modifier.weight(1f)) {
                            ClText(current?.let { if (it.isLocal) "You" else it.name } ?: "", Cl.Roles.rowTitle, color = Color.White, maxLines = 1)
                            ClText((if (current?.isShare == true) "Screen share" else "Camera") + if (sources.size > 1) " · ${pager.currentPage + 1} of ${sources.size}" else "", Cl.Roles.caption, color = Color.White.copy(alpha = 0.75f), maxLines = 1)
                        }
                        // calls-3 (#7/#8): no "fill the screen" square (pinch to zoom fills). Someone else's picture: the annotation slot
                        // in its place. Your own camera: nothing from the front camera; the back one gets the torch (if it has one).
                        // Annotate sits where the square "fill screen" button was (lane annotation), for any watched picture.
                        chat.cipherline.nativeapp.calls.annotation.AnnotateButton(call, current)
                        if (current != null && current.isLocal && !current.isShare) {
                            val front by call.cameraFront.collectAsState()
                            val camOn by call.cameraOn.collectAsState()
                            val torch by call.torchOn.collectAsState()
                            // call-popups-dark: the control follows the camera you selected at once (TorchControl); "ready" is the running
                            // capture having reopened on the back camera, checked every 100 ms after a flip (it used to be asked once, at the
                            // flip, while the front session was still open — so the button only appeared when the chrome was re-shown).
                            val backFlash = remember { CameraTorch.backHasFlash(ctx) }
                            val sendingBack by androidx.compose.runtime.produceState(false, front, camOn, backFlash) {
                                value = false
                                if (front || !camOn || !backFlash) return@produceState
                                repeat(80) { if (call.torchAvailable()) { value = true; return@produceState }; kotlinx.coroutines.delay(100) }
                            }
                            val control = TorchControl.of(front, camOn, backFlash, sendingBack)
                            val lit = TorchControl.lit(control, torch)
                            if (control != TorchControl.Hidden) FsButton(
                                if (lit) ClIcons.Flashlight else ClIcons.FlashlightOff,
                                if (lit) "Turn flashlight off" else "Turn flashlight on", filled = lit, enabled = control == TorchControl.Ready,
                            ) {
                                touch++
                                if (!call.setTorch(!torch)) android.widget.Toast.makeText(ctx, "The flashlight isn't available right now", android.widget.Toast.LENGTH_SHORT).show()
                            }
                            FsButton(CallIcons.SwitchCamera, "Switch between front and back camera") { touch++; call.flipCamera() }
                        }
                        if (current != null) FsButton(ClIcons.MoreVertical, "Options for ${if (current.isLocal) "you" else current.name}") { touch++; onOptions(current) }
                    }
                    if (sources.size > 1) Row(Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = if (callControls != null && !wide) 92.dp else 22.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        repeat(sources.size) { i -> Box(Modifier.size(if (i == pager.currentPage) 8.dp else 6.dp).background(if (i == pager.currentPage) Cl.Colors.lume else Color.White.copy(alpha = 0.35f), CircleShape)) }
                    }
                    if (zoomed) ClText("Double-tap to zoom out", Cl.Roles.caption, color = Color.White.copy(alpha = 0.85f), modifier = Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = if (callControls != null && !wide) 110.dp else 40.dp).background(Color.Black.copy(alpha = 0.5f), RoundedCornerShape(50)).padding(horizontal = 12.dp, vertical = 6.dp))
                }
            }
        }
    }
}

/** Name + mic / speaking state on a fullscreen video (desktop's fullscreen name pill). */
@Composable
private fun FsNamePill(t: CallRoom.Tile, x: TileExtras, modifier: Modifier) {
    val m = x.member
    val deaf = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
    val muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
    val speaking = t.speaking && !muted && !deaf
    val ring = CallPersonalization.ringColor(t.identity)
    Row(
        modifier.clip(RoundedCornerShape(50)).background(Color.Black.copy(alpha = 0.55f))
            .border(1.5.dp, if (speaking) ring else Color.Transparent, RoundedCornerShape(50))
            .semantics(mergeDescendants = true) { contentDescription = (if (t.isLocal) "You" else t.name) + (if (speaking) ", speaking" else "") + (if (deaf) ", deafened" else if (muted) ", muted" else "") }
            .padding(horizontal = 12.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        when {
            deaf -> ClIcon(ClIcons.HeadphonesOff, 13.dp, CallLook.selfRed)
            muted -> ClIcon(ClIcons.MicOff, 13.dp, CallLook.selfRed)
            speaking -> Box(Modifier.size(8.dp).background(ring, CircleShape))
            else -> ClIcon(ClIcons.Mic, 13.dp, Color.White.copy(alpha = 0.7f))
        }
        ClText(if (t.isLocal) "You" else t.name, ChipText.copy(fontSize = 13.sp), color = x.nameColor ?: Color.White, maxLines = 1, modifier = Modifier.widthIn(max = 220.dp))
    }
}

@Composable
private fun FsButton(icon: ClIconData, label: String, filled: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    Box(Modifier.size(48.dp).clip(CircleShape).clickable(enabled = enabled, onClick = onClick).semantics { contentDescription = label; role = Role.Button }, contentAlignment = Alignment.Center) {
        if (filled) Box(Modifier.size(38.dp).background(Color.White.copy(alpha = 0.16f), CircleShape))
        ClIcon(icon, 20.dp, Color.White.copy(alpha = if (enabled) 1f else 0.4f))
    }
}

/** Pinch-zoom (1×–5×) + pan, clamped so the picture never leaves the screen; double-tap 1× ⇄ 2.5×. */
@Composable
private fun ZoomableVideo(call: CallRoom, t: CallRoom.Tile, active: Boolean, fill: Boolean = false, onZoomed: (Boolean) -> Unit, onTap: () -> Unit, peek: androidx.compose.ui.graphics.ImageBitmap? = null) {
    var scale by remember { mutableFloatStateOf(1f) }
    var off by remember { mutableStateOf(Offset.Zero) }
    LaunchedEffect(active) { if (!active) { scale = 1f; off = Offset.Zero } }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wPx = constraints.maxWidth.toFloat(); val hPx = constraints.maxHeight.toFloat()
        fun clamp(o: Offset, s: Float) = Offset(o.x.coerceIn(-wPx * (s - 1) / 2, wPx * (s - 1) / 2), o.y.coerceIn(-hPx * (s - 1) / 2, hPx * (s - 1) / 2))
        Box(
            Modifier.fillMaxSize()
                .pointerInput(t.identity) {
                    detectTapGestures(
                        onTap = { onTap() },
                        onDoubleTap = { p ->
                            if (scale > 1.05f) { scale = 1f; off = Offset.Zero } else {
                                scale = 2.5f
                                off = clamp(Offset((wPx / 2 - p.x) * 1.5f, (hPx / 2 - p.y) * 1.5f), scale)
                            }
                            onZoomed(scale > 1.05f)
                        },
                    )
                }
                .pointerInput(t.identity) {
                    // Two fingers zoom; one finger pans only while zoomed in — at 1× it is left
                    // unconsumed so the pager can swipe to the next source.
                    awaitEachGesture {
                        awaitFirstDown(requireUnconsumed = false)
                        do {
                            val ev = awaitPointerEvent()
                            val pressed = ev.changes.count { it.pressed }
                            if (pressed >= 2 || scale > 1.01f) {
                                val zoom = ev.calculateZoom(); val pan = ev.calculatePan()
                                val s = (scale * zoom).coerceIn(1f, 5f)
                                scale = s; off = clamp(off + pan * s, s)
                                onZoomed(s > 1.05f)
                                ev.changes.forEach { if (it.positionChanged()) it.consume() }
                            }
                        } while (ev.changes.any { it.pressed })
                    }
                }
                .graphicsLayer { scaleX = scale; scaleY = scale; translationX = off.x; translationY = off.y }
                .semantics { contentDescription = (if (t.isShare) "${t.name}'s screen" else "${t.name}'s camera") + if (scale > 1.05f) ", zoomed ${"%.1f".format(scale)} times" else "" },
            contentAlignment = Alignment.Center,
        ) {
            val v = t.video
            // calls-3 (#5): the frame the tile showed when it was tapped is on screen at once; the live renderer (re-parented into
            // this window, it needs a fresh surface + its next decoded frame — a still screen share can send one a second) covers it
            // the moment it draws. The quality steps up in place (StageLayout asks for the high layer for this item).
            val cache = LocalRendererCache.current
            var peekOn by remember(v) { mutableStateOf(peek != null) }
            if (v != null && peekOn) LaunchedEffect(v) { val t0 = android.os.SystemClock.elapsedRealtime(); cache?.awaitNextFrame(v, 2_500); peekOn = false
                if (CallRx.log) chat.cipherline.nativeapp.core.ClLog.i("CallRx", "fs_live_frame +${android.os.SystemClock.elapsedRealtime() - t0}ms t=${android.os.SystemClock.elapsedRealtime()}") }
            // Dev measuring (no peek, e.g. before this fix or a tile with no frame yet): when the fullscreen renderer first draws.
            if (v != null && peek == null && active && CallRx.log) LaunchedEffect(v) { cache?.awaitNextFrame(v, 5_000); chat.cipherline.nativeapp.core.ClLog.i("CallRx", "fs_first_frame t=${android.os.SystemClock.elapsedRealtime()}") }
            if (v != null) CallVideo(call, v, t.mirror, fit = !fill)
            else SpeakingAvatar(t.identity, t.name, 120.dp, t.speaking)
            // Over the renderer: a new EGL surface clears to black before its first frame.
            if (v != null && peekOn && peek != null) androidx.compose.foundation.Image(peek, contentDescription = null, contentScale = androidx.compose.ui.layout.ContentScale.Fit, modifier = Modifier.fillMaxSize().background(Color.Black))
        }
    }
}
