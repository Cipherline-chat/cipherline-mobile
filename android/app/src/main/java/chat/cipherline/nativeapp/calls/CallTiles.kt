package chat.cipherline.nativeapp.calls

import androidx.compose.ui.layout.onSizeChanged

import androidx.compose.ui.graphics.asImageBitmap

import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import io.livekit.android.renderer.TextureViewRenderer
import io.livekit.android.room.track.VideoTrack
import uniffi.cl_ffi.VoiceMemberFfi

/*
 * The in-call stage (desktop SidebarConference grid + fullscreenCallLayout stage/strip +
 * ParticipantCard / VideoTile), adapted to a phone:
 *  - Grid: 1 = one big tile; 2 = stacked (side by side in landscape); 3–4 = 2×2 (a lone last
 *    tile spans the row); 5–6 = 2×3 (3×2 landscape); more scroll at a readable tile height.
 *  - Focus: one big tile (focused, pinned, or the active speaker in Speaker view) with the others
 *    in a strip — under it in portrait, beside it in landscape. People without video in the strip
 *    are the desktop AudioOnlyStrip.
 */

private val TileName = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 13.sp, lineHeight = 17.sp)
private val TileNote = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 11.sp, lineHeight = 14.sp)

/** Everything a tile needs besides the LiveKit tile: server roster state + display extras. */
@androidx.compose.runtime.Immutable
data class TileExtras(val member: VoiceMemberFfi?, val nameColor: Color?, val pinned: Boolean)

/** Grid columns for [n] tiles. */
fun gridColumns(n: Int, landscape: Boolean): Int = if (!landscape) when {
    n <= 2 -> 1
    else -> 2
} else when {
    n <= 1 -> 1
    n == 2 -> 2
    n == 3 -> 3
    n == 4 -> 2
    n <= 6 -> 3
    else -> 4
}

@Composable
fun GridStage(
    call: CallRoom,
    tiles: List<CallRoom.Tile>,
    extras: (CallRoom.Tile) -> TileExtras,
    landscape: Boolean,
    onTap: (CallRoom.Tile) -> Unit,
    onLongPress: (CallRoom.Tile) -> Unit,
    onFullscreen: (CallRoom.Tile) -> Unit = {},
) {
    val n = tiles.size
    val cols = gridColumns(n, landscape)
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val rows = (n + cols - 1) / cols
        val gap = 8.dp
        val fit = (maxHeight - gap * (rows - 1)) / rows.coerceAtLeast(1)
        // Fill the stage while it reads well; past that the grid scrolls at a fixed height.
        val minH = if (landscape) 84.dp else 150.dp
        val h = fit.coerceAtLeast(minH)
        val scrolls = fit < minH
        LazyVerticalGrid(
            columns = GridCells.Fixed(cols),
            verticalArrangement = Arrangement.spacedBy(gap, if (scrolls) Alignment.Top else Alignment.CenterVertically),
            horizontalArrangement = Arrangement.spacedBy(gap),
            modifier = Modifier.fillMaxSize(),
        ) {
            itemsIndexed(
                tiles, key = { _, t -> t.identity },
                // A lone tile on the last row spans it (3 → 2 + 1 wide), so nothing floats half-width.
                span = { i, _ -> GridItemSpan(if (cols > 1 && i == n - 1 && n % cols == 1 && n > 1) cols else 1) },
            ) { _, t ->
                // No lazy-item animateItem here: it draws the item through a layer, and a camera tile's
                // TextureView created inside it stayed black (live, emulator) until re-parented.
                ParticipantTile(call, t, extras(t), large = cols == 1 || n <= 2, focused = false, modifier = Modifier.fillMaxWidth().height(h), onTap = { onTap(t) }, onLongPress = { onLongPress(t) }, onFullscreen = { onFullscreen(t) })
            }
        }
    }
}

@Composable
fun FocusStage(
    call: CallRoom,
    stage: CallRoom.Tile,
    rest: List<CallRoom.Tile>,
    extras: (CallRoom.Tile) -> TileExtras,
    landscape: Boolean,
    onTapStage: () -> Unit,
    onTap: (CallRoom.Tile) -> Unit,
    onLongPress: (CallRoom.Tile) -> Unit,
    onFullscreen: (CallRoom.Tile) -> Unit = {},
    /** Which identities are on screen (stage + the strip items in view) — they get video. */
    onVisible: (Set<String>) -> Unit = {},
) {
    val gap = 8.dp
    val col = androidx.compose.foundation.lazy.rememberLazyListState()
    val row = androidx.compose.foundation.lazy.rememberLazyListState()
    val strip = if (landscape) col else row
    val shownKeys = strip.layoutInfo.visibleItemsInfo.mapNotNull { it.key as? String }
    androidx.compose.runtime.LaunchedEffect(stage.identity, shownKeys) { onVisible(setOf(stage.identity) + shownKeys) }
    if (landscape) {
        Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(gap)) {
            ParticipantTile(call, stage, extras(stage), large = true, focused = true, modifier = Modifier.weight(1f).fillMaxHeight(), onTap = onTapStage, onLongPress = { onLongPress(stage) }, onFullscreen = { onFullscreen(stage) })
            if (rest.isNotEmpty()) LazyColumn(state = col, verticalArrangement = Arrangement.spacedBy(gap), modifier = Modifier.width(168.dp).fillMaxHeight()) {
                items(rest, key = { it.identity }) { t -> ParticipantTile(call, t, extras(t), large = false, focused = false, modifier = Modifier.fillMaxWidth().height(100.dp), onTap = { onTap(t) }, onLongPress = { onLongPress(t) }, onFullscreen = { onFullscreen(t) }) }
            }
        }
    } else {
        Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(gap)) {
            ParticipantTile(call, stage, extras(stage), large = true, focused = true, modifier = Modifier.weight(1f).fillMaxWidth(), onTap = onTapStage, onLongPress = { onLongPress(stage) }, onFullscreen = { onFullscreen(stage) })
            if (rest.isNotEmpty()) LazyRow(state = row, horizontalArrangement = Arrangement.spacedBy(gap), modifier = Modifier.fillMaxWidth().height(116.dp)) {
                items(rest, key = { it.identity }) { t -> ParticipantTile(call, t, extras(t), large = false, focused = false, modifier = Modifier.width(132.dp).fillMaxHeight(), onTap = { onTap(t) }, onLongPress = { onLongPress(t) }, onFullscreen = { onFullscreen(t) }) }
            }
        }
    }
}

/**
 * One participant. No video: desktop ParticipantCard — the round avatar in the speaking ring
 * (grows 5 % while talking; not under Reduce Motion), dimmed when muted / deafened, a red badge
 * for mute / deafen, the name pill (role colour in servers) under it. Video: the picture fills the
 * tile, the name rides in a corner pill, the speaking ring is the tile's rim. Corner chrome: a pin
 * when pinned, the signal bars when the link is poor, and the per-person encryption state while it
 * is not settled ("Securing…" amber, "Can't decrypt" red — never a plaintext fallback).
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ParticipantTile(
    call: CallRoom,
    t: CallRoom.Tile,
    x: TileExtras,
    large: Boolean,
    focused: Boolean,
    modifier: Modifier,
    onTap: () -> Unit,
    onLongPress: () -> Unit,
    /** Video / share tiles: the fullscreen button and double-tap. */
    onFullscreen: (() -> Unit)? = null,
) {
    if (CallRx.log) androidx.compose.runtime.SideEffect { CallRx.tileCompositions++ } // dev measuring only
    val shape = RoundedCornerShape(16.dp)
    val m = x.member
    val name = if (t.isLocal) "You" else t.name
    val deafened = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
    val muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
    val speaking = t.speaking && !muted && !deafened
    val v = t.video
    // Your own tile has no fullscreen (you are not a source to watch); it carries Flip instead.
    @Suppress("NAME_SHADOWING") val onFullscreen = if (t.isLocal) null else onFullscreen
    val reduce = LocalReduceMotion.current
    val rim by animateFloatAsState(if (speaking) 1f else 0f, if (reduce) tween(0) else tween(Cl.Timings.viewEnter.toInt()), label = "rim")
    androidx.compose.runtime.LaunchedEffect(t.identity) { CallPersonalization.request(listOf(t.identity)) }
    val tileRing = CallPersonalization.ringColor(t.identity)
    Box(
        modifier.clip(shape).background(Cl.Colors.deep)
            .border(1.dp, Color.White.copy(alpha = 0.06f), shape)
            // calls-3 (#5): no double-tap here — it made EVERY tap wait out the double-tap timeout (~300 ms) before anything happened.
            .combinedClickable(onClick = onTap, onLongClick = onLongPress, onLongClickLabel = "Options for $name")
            .semantics(mergeDescendants = true) {
                contentDescription = buildString {
                    append(name)
                    if (speaking) append(", speaking")
                    if (deafened) append(", deafened") else if (muted) append(", muted")
                    if (t.isShare) append(", sharing screen")
                    if (t.videoHidden) append(", video hidden")
                    when (t.e2ee) { CallRoom.E2ee.Pending -> append(", securing"); CallRoom.E2ee.Failed -> append(", media can't be decrypted"); else -> {} }
                    if (t.quality == CallRoom.Quality.Poor || t.quality == CallRoom.Quality.Lost) append(", poor connection")
                    if (x.pinned) append(", pinned")
                    append(if (focused) ", focused, tap to return to the grid" else ", tap to focus")
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        if (v != null) {
            // Owner rule: cameras FIT, never fill (letterbox on the tile background) in the grid, in focus and on your own tile; only the
            // person's explicit "Fill tile" choice (t.fill == true) crops. Shares already fit.
            val fitMode = t.fill?.not() ?: true
            // call-layouts: the person's avatar under a camera that has not drawn its first frame yet (a tile paged in, a
            // resumed layer) — the video covers it as soon as it arrives, instead of an empty dark tile. Fill only: a fitted
            // picture is letterboxed and the avatar would peek out of the bars.
            // calls-ux-2 (B2): fitted cameras too, but only until the first frame is drawn (then the bars stay clean).
            val cache = LocalRendererCache.current
            if (!t.isShare && (!fitMode || cache?.showsPicture(v) != true)) SpeakingAvatar(t.identity, t.name, 48.dp, false, dimmed = true)
            CallVideo(call, v, mirror = t.mirror, fit = fitMode)
            Row(
                Modifier.align(Alignment.BottomStart).padding(8.dp).background(Color.Black.copy(alpha = 0.45f), RoundedCornerShape(50)).padding(horizontal = 10.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (deafened) { ClIcon(ClIcons.HeadphonesOff, 12.dp, CallLook.selfRed); Spacer(Modifier.width(4.dp)) }
                else if (muted) { ClIcon(ClIcons.MicOff, 12.dp, CallLook.selfRed); Spacer(Modifier.width(4.dp)) }
                if (t.isShare) { ClIcon(ClIcons.ScreenShare, 12.dp, Cl.Colors.muted); Spacer(Modifier.width(4.dp)) }
                ClText(name, TileName, color = x.nameColor ?: CallLook.cardText, maxLines = 1, modifier = Modifier.widthIn(max = 180.dp))
                chat.cipherline.nativeapp.calls.annotation.AnnotationGrantBadge(t.identity) // lane annotation: pencil while they hold a grant
            }
        } else {
            val grow = 1f // calls-ux-2: no pulsing avatar while talking (the thin ring says it)
            BoxWithConstraints(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                // Avatar scales with the tile so a strip / 6-up tile never clips it.
                val avatar: Dp = (minOf(maxWidth, maxHeight) * 0.42f).coerceIn(36.dp, if (large) 112.dp else 72.dp).let { if (t.shareGate) minOf(it, 52.dp) else it }
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(if (avatar > 64.dp) 12.dp else 6.dp), modifier = Modifier.padding(8.dp)) {
                    Box {
                        SpeakingAvatar(t.identity, t.name, avatar, speaking, dimmed = muted || deafened, glow = if (avatar > 64.dp) 16.dp else 8.dp, modifier = Modifier.graphicsLayer { scaleX = grow; scaleY = grow })
                        if (deafened || muted) Box(
                            Modifier.align(Alignment.BottomEnd).size(if (avatar > 64.dp) 28.dp else 20.dp)
                                .background(if (m?.serverMuted == true || m?.serverDeafened == true || t.serverMutedAudio || t.serverDeafened) CallLook.serverRed else Cl.Colors.flash, CircleShape)
                                .border(2.dp, Cl.Colors.abyss, CircleShape),
                            contentAlignment = Alignment.Center,
                        ) { ClIcon(if (deafened) ClIcons.HeadphonesOff else ClIcons.MicOff, if (avatar > 64.dp) 14.dp else 10.dp, Color.White) }
                    }
                    Row(Modifier.background(Color.White.copy(alpha = 0.05f), RoundedCornerShape(50)).padding(horizontal = 10.dp, vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
                        ClText(name, TileName, color = x.nameColor ?: CallLook.cardText, maxLines = 1)
                        chat.cipherline.nativeapp.calls.annotation.AnnotationGrantBadge(t.identity) // lane annotation
                    }
                    if (t.videoHidden) ClText("Video hidden", TileNote, color = Cl.Colors.faint)
                    // Desktop ScreenShareGate: a share is opt-in to VIEW.
                    if (t.shareGate) WatchGate(t, call, big = this@BoxWithConstraints.maxHeight > 260.dp)
                }
            }
        }
        // A person on camera who is ALSO sharing: the share is still behind its Watch gate.
        if (t.shareGate && v != null) Box(Modifier.align(Alignment.BottomCenter).padding(bottom = 8.dp)) { WatchGate(t, call, big = false, compact = true) }
        // Corner chrome: pin (top-left), then the states that need attention (top-right).
        if (v != null && onFullscreen != null) Box(
            Modifier.align(Alignment.BottomEnd).size(48.dp).clip(RoundedCornerShape(12.dp)).clickable(onClick = onFullscreen)
                .semantics { contentDescription = "Full screen" + if (t.isShare) " (screen share)" else "" },
            contentAlignment = Alignment.Center,
        ) {
            // A share offers fullscreen prominently (reading a screen needs it); a camera discreetly.
            if (t.isShare && large) Row(
                Modifier.background(Cl.Colors.lume, RoundedCornerShape(50)).padding(horizontal = 10.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) { ClIcon(ClIcons.Expand, 13.dp, Cl.Colors.onLume) }
            else Box(Modifier.size(30.dp).background(Color.Black.copy(alpha = 0.45f), CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Expand, 14.dp, Color.White) }
        }
        // Video tiles: the speaking ring is the rim (desktop VideoTile), drawn OVER the picture —
        // drawn behind it (as it was) the video covered it and nobody on camera ever lit up.
        if (v != null && rim > 0f) Box(Modifier.matchParentSize().drawBehind {
            val w = 2.dp.toPx()
            drawRoundRect(tileRing.copy(alpha = rim * 0.85f), topLeft = Offset(w / 2, w / 2), size = Size(size.width - w, size.height - w), cornerRadius = CornerRadius(16.dp.toPx() - w / 2), style = Stroke(w))
        })
        if (t.isLocal && v != null && !t.isShare) FlipButton(call, Modifier.align(Alignment.BottomEnd))
        if (x.pinned) Box(
            Modifier.align(Alignment.TopStart).padding(8.dp).size(24.dp).background(Color.Black.copy(alpha = 0.45f), CircleShape),
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Pin, 13.dp, Cl.Colors.lume) }
        // Who is watching this share (desktop ViewerCountBadge) + the moderated mark (desktop red badge).
        if (t.sharing && t.viewers.isNotEmpty()) Row(
            Modifier.align(Alignment.TopStart).padding(start = if (x.pinned) 40.dp else 8.dp, top = 8.dp)
                .background(Color.Black.copy(alpha = 0.5f), RoundedCornerShape(50)).padding(horizontal = 8.dp, vertical = 4.dp)
                .semantics(mergeDescendants = true) { contentDescription = "${t.viewers.size} watching: ${t.viewerNames.joinToString(", ")}" },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) { ClIcon(ClIcons.Eye, 12.dp, Cl.Colors.glow); ClText("${t.viewers.size}", TileNote, color = Cl.Colors.glow) }
        else if (t.isLocal && t.sharing) Row(
            Modifier.align(Alignment.TopStart).padding(start = if (x.pinned) 40.dp else 8.dp, top = 8.dp)
                .background(Color.Black.copy(alpha = 0.5f), RoundedCornerShape(50)).padding(horizontal = 8.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) { ClIcon(ClIcons.ScreenShare, 12.dp, Cl.Colors.lume); ClText("Sharing", TileNote, color = Cl.Colors.lume) }
        Row(Modifier.align(Alignment.TopEnd).padding(8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            if (t.moderated) TileChip(ClIcons.Shield, null, CallLook.serverRed)
            when (t.e2ee) {
                CallRoom.E2ee.Pending -> TileChip(ClIcons.Lock, if (large) "Securing…" else null, Cl.Colors.glow)
                CallRoom.E2ee.Failed -> TileChip(ClIcons.ShieldAlert, if (large) "Can't decrypt" else null, Cl.Colors.danger)
                else -> {}
            }
            if (!t.isLocal && (t.quality == CallRoom.Quality.Poor || t.quality == CallRoom.Quality.Lost)) Box(
                Modifier.background(Color.Black.copy(alpha = 0.45f), RoundedCornerShape(8.dp)).padding(horizontal = 6.dp, vertical = 5.dp),
            ) { SignalBars(t.quality, 14.dp) }
        }
    }
}

/** Desktop ScreenShareGate: "X is sharing their screen" + Watch (the share is not received until chosen). */
@Composable
private fun WatchGate(t: CallRoom.Tile, call: CallRoom, big: Boolean, compact: Boolean = false) {
    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (!compact && big) ClText("is sharing their screen", TileNote, color = Cl.Colors.muted)
        Row(
            Modifier.heightIn(min = 36.dp).clip(RoundedCornerShape(50)).background(Cl.Colors.lume)
                .clickable(onClickLabel = "Watch ${t.name}'s screen share") { call.watchShare(t.identity) }
                .padding(horizontal = 14.dp, vertical = 6.dp).semantics { role = Role.Button; contentDescription = "Watch ${t.name}'s screen share" },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) { ClIcon(ClIcons.Eye, 14.dp, Cl.Colors.onLume); ClText(if (compact) "Watch screen" else "Watch", TileNote, color = Cl.Colors.onLume, maxLines = 1) }
    }
}

@Composable
private fun TileChip(icon: chat.cipherline.nativeapp.design.ClIconData, label: String?, tint: Color) {
    Row(
        Modifier.background(Color.Black.copy(alpha = 0.5f), RoundedCornerShape(50)).padding(horizontal = 8.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        ClIcon(icon, 12.dp, tint)
        if (label != null) ClText(label, TileNote, color = tint, maxLines = 1)
    }
}

/** Four rising bars coloured by LiveKit's ConnectionQuality (desktop ping colours). */
@Composable
fun SignalBars(q: CallRoom.Quality, size: Dp, modifier: Modifier = Modifier) {
    val (lit, color) = when (q) {
        CallRoom.Quality.Excellent -> 4 to Cl.Colors.ok
        CallRoom.Quality.Good -> 3 to Cl.Colors.ok
        CallRoom.Quality.Poor -> 2 to Cl.Colors.glow
        CallRoom.Quality.Lost -> 1 to Cl.Colors.danger
        CallRoom.Quality.Unknown -> 0 to Cl.Colors.faint
    }
    Box(modifier.size(size).drawBehind {
        val w = this.size.width / 7f
        for (i in 0 until 4) {
            val h = this.size.height * (i + 1) / 4f
            drawRoundRect(
                if (i < lit) color else Color.White.copy(alpha = 0.18f),
                topLeft = Offset(i * w * 2f, this.size.height - h), size = Size(w, h), cornerRadius = CornerRadius(w / 2f),
            )
        }
    })
}

fun qualityLabel(q: CallRoom.Quality) = when (q) {
    CallRoom.Quality.Excellent -> "Excellent"
    CallRoom.Quality.Good -> "Good"
    CallRoom.Quality.Poor -> "Poor"
    CallRoom.Quality.Lost -> "Connection lost"
    CallRoom.Quality.Unknown -> "Measuring…"
}

/**
 * Outgoing DM call with nobody in yet — desktop JoiningCallView RingingTile: the callee's avatar
 * with soft waves and "Calling…" (static under Reduce Motion).
 */
@Composable
fun RingingTile(userId: String, name: String, modifier: Modifier = Modifier) {
    val reduce = LocalReduceMotion.current
    val wave = if (reduce) 0f else {
        val tr = rememberInfiniteTransition(label = "ring")
        tr.animateFloat(0f, 1f, infiniteRepeatable(tween(1800), RepeatMode.Restart), label = "wave").value
    }
    Box(modifier.clip(RoundedCornerShape(16.dp)).background(Cl.Colors.deep).border(1.dp, Color.White.copy(alpha = 0.06f), RoundedCornerShape(16.dp))
        .semantics(mergeDescendants = true) { contentDescription = "Calling $name" }, contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Box(Modifier.size(112.dp).drawBehind {
                val r = this.size.minDimension / 2
                for (k in 0 until 2) {
                    val p = if (reduce) 0.5f else (wave + k * 0.5f) % 1f
                    drawCircle(Cl.Colors.lume.copy(alpha = 0.35f * (1f - p)), radius = r + 26.dp.toPx() * p, style = Stroke(2.dp.toPx()))
                }
            }, contentAlignment = Alignment.Center) { ClAvatar(userId, name, size = 96.dp) }
            ClText(name, Cl.Roles.title, maxLines = 1, align = TextAlign.Center)
            ClText("Calling…", Cl.Roles.caption, color = Cl.Colors.faint)
        }
    }
}

/**
 * One renderer view per video track for the whole call page, so moving a tile between the grid,
 * the stage and the strip only re-parents the view. Re-creating it meant detaching the track's
 * last renderer: adaptive stream paused the subscription and the new view stayed black until the
 * next keyframe (seen live: ~20–30 s on the emulator after Pin / Focus).
 */
class RendererCache(private val call: CallRoom) {
    private val views = HashMap<VideoTrack, Pair<TextureViewRenderer, Boolean>>()
    /** Tracks whose renderer has drawn at least one frame (first-frame watchdog, [CallVideo]). */
    private val drawn = java.util.concurrent.ConcurrentHashMap.newKeySet<VideoTrack>()

    fun hasFrame(track: VideoTrack) = track in drawn
    /** Observable twin of [hasFrame] for the UI: the avatar stays under a camera until its first frame is ON screen (never a black tile). */
    private val shownState = androidx.compose.runtime.mutableStateMapOf<VideoTrack, Boolean>()
    fun showsPicture(track: VideoTrack): Boolean = shownState[track] == true
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    /** Dev: what the renderer of [track] looks like (why it draws nothing). */
    fun debug(track: VideoTrack): String = views[track]?.first?.let { r -> "attached=${r.isAttachedToWindow} ${r.width}x${r.height} avail=${r.isAvailable} shown=${r.isShown} sinks_ok=${track.rtcTrack.enabled()} state=${runCatching { track.rtcTrack.state() }.getOrNull()}" } ?: "no renderer"

    /** Last time each track's renderer drew a frame, refreshed by [drawingSince]'s probe (EglRenderer frame listeners are one-shot). */
    private val lastDrawn = java.util.concurrent.ConcurrentHashMap<VideoTrack, Long>()
    private val probeStart = java.util.concurrent.ConcurrentHashMap<VideoTrack, Long>()
    /** True when this track's renderer drew within [ms]; also arms the next one-shot probe. */
    fun drawingSince(track: VideoTrack, ms: Long): Boolean {
        val r = views[track]?.first ?: return true
        if (!r.isAttachedToWindow) return true
        runCatching { r.addFrameListener({ _ -> lastDrawn[track] = System.currentTimeMillis() }, 0f) }
        val now = System.currentTimeMillis()
        val since = lastDrawn[track] ?: probeStart.getOrPut(track) { now } // never drew since probing began: count from the first probe
        return now - since < ms
    }

    /** One-shot draw probe pending per track (so a stuck renderer, whose probe never fires, does not pile up listeners). */
    private val probing = java.util.concurrent.ConcurrentHashMap.newKeySet<VideoTrack>()
    private val watches = HashMap<VideoTrack, RenderWatch>()

    /**
     * Render self-heal tick (render-view-blank): called once a second per visible remote tile. Looks at the renderer and
     * the receive stats and carries out what [RenderWatch] decides; every repair is logged as a call event (rx_render_rebind)
     * so a report proves it. [host] is this tile's container (where an orphaned view is moved to).
     */
    fun healTick(call: CallRoom, track: VideoTrack, host: android.view.ViewGroup?, now: Long = System.currentTimeMillis()): RenderWatch.Action {
        val r = views[track]?.first
        if (r != null && r.isAttachedToWindow && probing.add(track)) {
            runCatching { r.addFrameListener({ _ -> lastDrawn[track] = System.currentTimeMillis(); probing.remove(track) }, 0f) }.onFailure { probing.remove(track) }
        }
        val since = lastDrawn[track] ?: probeStart.getOrPut(track) { now }
        val watch = watches.getOrPut(track) { RenderWatch() }
        val fps = call.decodingFps(track)
        val act = watch.observe(now, hasView = r != null, attached = r?.isAttachedToWindow == true, decodingFps = fps, sinceDrawMs = now - since)
        if (act == RenderWatch.Action.None) return act
        val share = ShareTracks.isShare(track)
        RxVideoDiag.event("rx_render_rebind", mapOf("step" to act.name.lowercase(), "k" to if (share) "share" else "cam", "dec_fps" to fps.toInt(), "n" to watch.repairs,
            "view" to (r?.let { "att=${it.isAttachedToWindow} ${it.width}x${it.height} avail=${it.isAvailable}" } ?: "none")))
        chat.cipherline.nativeapp.core.ClLog.i("CallVideo", "render heal ${act.name}: decoding $fps fps, drawn ${now - since} ms ago ${debug(track)}")
        when (act) {
            RenderWatch.Action.Reclaim -> reclaim(track, host)
            RenderWatch.Action.Rebind -> rebind(track)
            RenderWatch.Action.Recreate -> { watches[track] = watch; recreate(track) }
            RenderWatch.Action.None -> {}
        }
        return act
    }

    /** Put the cached view into [host] when it lives in a host that is gone (never steals it from a host that is on screen). */
    private fun reclaim(track: VideoTrack, host: android.view.ViewGroup?) {
        val r = views[track]?.first ?: return
        if (host != null && r.parent !== host && !r.isAttachedToWindow) {
            (r.parent as? android.view.ViewGroup)?.removeView(r)
            host.addView(r, android.widget.FrameLayout.LayoutParams(-2, -2, android.view.Gravity.CENTER))
        }
        rebind(track)
    }

    /** Re-register the renderer as a sink: remove + add back to back on the main thread (LiveKit keys sinks by renderer, so the
     *  add-new-before-remove-old order does not apply to one view), then the new registration re-measures adaptive stream. */
    private fun rebind(track: VideoTrack) {
        val r = views[track]?.first ?: return
        track.removeRenderer(r); track.addTileRenderer(r)
        r.requestLayout()
    }

    /** Renderer generation per track: bumped by [recreate], which makes [CallVideo] build a fresh view. */
    private val gens = androidx.compose.runtime.mutableStateMapOf<VideoTrack, Int>()
    fun generation(track: VideoTrack): Int = gens[track] ?: 0
    fun recreate(track: VideoTrack) {
        views.remove(track)?.first?.let { r -> track.removeRenderer(r); (r.parent as? android.view.ViewGroup)?.removeView(r); r.release() }
        drawn.remove(track); lastDrawn.remove(track); probeStart.remove(track); shownState.remove(track); probing.remove(track)
        gens[track] = generation(track) + 1
    }

    /** Re-add the renderer to its track while it is on screen and laid out, so LiveKit's adaptive
     *  stream measures the real view again (what opening fullscreen did by accident, seen live
     *  after a network-drop reconnect: tiles black until a tile went fullscreen). */
    fun reattach(track: VideoTrack) {
        val r = views[track]?.first ?: return
        if (!r.isAttachedToWindow) return
        track.removeRenderer(r); track.addTileRenderer(r)
    }

    /** Take the renderer off the track (LiveKit's adaptive stream then tells the SFU "not visible"), and put it back later:
     *  the SFU resumes the layer with a keyframe. [CallRoom.nudgeVideo] spaces the two by a moment so the pair is not coalesced. */
    fun pause(track: VideoTrack) { views[track]?.first?.let { track.removeRenderer(it) } }
    fun resume(track: VideoTrack) { val r = views[track]?.first ?: return; if (r.isAttachedToWindow) track.addTileRenderer(r) }

    fun view(host: android.view.ViewGroup, track: VideoTrack, mirror: Boolean, fit: Boolean): TextureViewRenderer {
        val have = views[track]
        val r = have?.first ?: TextureViewRenderer(host.context).also { v ->
            call.initRenderer(v)
            // One-shot (EglRenderer drops a listener after its first call); scale 0 = no bitmap.
            val born = android.os.SystemClock.elapsedRealtime()
            v.addFrameListener({ _ -> drawn.add(track); main.post { shownState[track] = true }; if (CallRx.log) chat.cipherline.nativeapp.core.ClLog.i("CallRx", "first_frame ${track.sid} ${android.os.SystemClock.elapsedRealtime() - born}ms") }, 0f)
            // calls-polish: LiveKit's adaptive stream sizes the subscription from the renderer view
            // as it is when the renderer is ADDED. Added while still detached (here, before the host
            // takes it) the SFU was told "nothing visible": with dynacast publishers (desktop runs
            // dynacast) every layer stayed paused and camera tiles stayed black until the view
            // happened to be re-parented (fullscreen). Add it once the view is in a window, and
            // again after every move, so the visibility is measured on the real view.
            track.addRendererWhenAttached(v)
        }
        // Only move it when it really lives elsewhere: detaching a TextureView drops its surface,
        // and doing that on every recomposition left tiles black (seen live, Ben's tile).
        if (r.parent !== host) (r.parent as? android.view.ViewGroup)?.removeView(r)
        r.setMirror(mirror)
        // A share is shown whole (letterboxed); a camera fills the tile.
        r.setScalingType(if (fit) livekit.org.webrtc.RendererCommon.ScalingType.SCALE_ASPECT_FIT else livekit.org.webrtc.RendererCommon.ScalingType.SCALE_ASPECT_FILL)
        views[track] = r to true
        return r
    }

    /** calls-3 (#5): the picture the tile shows right now (its TextureView content), for the fullscreen viewer to show at once. */
    fun snapshot(track: VideoTrack): androidx.compose.ui.graphics.ImageBitmap? = runCatching {
        val r = views[track]?.first?.takeIf { it.isAvailable && it.width > 0 && track in drawn } ?: return null
        // Half size is plenty for the ~100 ms it is on screen, and halves the read-back.
        r.getBitmap((r.width / 2).coerceAtLeast(1), (r.height / 2).coerceAtLeast(1))?.asImageBitmap()
    }.getOrNull()

    /** calls-3 (#5): suspends until the renderer of [track] draws its next frame (at most [timeoutMs]). */
    suspend fun awaitNextFrame(track: VideoTrack, timeoutMs: Long) {
        val r = views[track]?.first ?: return
        kotlinx.coroutines.withTimeoutOrNull(timeoutMs) {
            kotlinx.coroutines.suspendCancellableCoroutine<Unit> { c ->
                runCatching { r.addFrameListener({ _ -> if (c.isActive) c.resumeWith(Result.success(Unit)) }, 0f) }.onFailure { if (c.isActive) c.resumeWith(Result.success(Unit)) }
            }
        }
    }

    /** Drop views whose track is gone. */
    fun retain(live: Set<VideoTrack>) {
        views.keys.filter { it !in live }.forEach { t -> drawn.remove(t); shownState.remove(t); lastDrawn.remove(t); probeStart.remove(t); probing.remove(t); watches.remove(t); views.remove(t)?.first?.let { t.removeRenderer(it); it.release() } }
    }

    fun releaseAll() { retain(emptySet()) }
}

/**
 * Add [r] to this track once the view is in a window, and again after every move. LiveKit's
 * adaptive stream measures the renderer view when it is added; added while detached, the SFU is
 * told nothing is visible and a dynacast publisher (desktop) never sends a layer — black tile.
 */
fun VideoTrack.addRendererWhenAttached(r: TextureViewRenderer) {
    val track = this
    r.addOnAttachStateChangeListener(object : android.view.View.OnAttachStateChangeListener {
        override fun onViewAttachedToWindow(x: android.view.View) { track.removeRenderer(r); track.addTileRenderer(r) }
        override fun onViewDetachedFromWindow(x: android.view.View) {}
    })
}

val LocalRendererCache = androidx.compose.runtime.staticCompositionLocalOf<RendererCache?> { null }

/**
 * The picture, or — when its decoder has stalled (RxVideoWatch: bytes arrive, nothing decodes, or frames
 * are dropped as fast as shown) — an honest notice in its place. A frozen last frame, or one decoded
 * from partly undecryptable data, is never left on screen.
 */
@Composable
fun CallVideo(call: CallRoom, track: VideoTrack, mirror: Boolean, fit: Boolean) {
    val rx by call.rxStates.collectAsState()
    val state = if (track is io.livekit.android.room.track.LocalVideoTrack) RxVideoWatch.State.Ok else track.sid?.let { rx[it] } ?: RxVideoWatch.State.Ok
    // calls-4: a share reports how big its picture is on screen, so the layer asked of the SFU fits it (CallRoom.reportShareSize).
    val isRemoteShare = track !is io.livekit.android.room.track.LocalVideoTrack && ShareTracks.isShare(track)
    Box(Modifier.fillMaxSize().then(if (isRemoteShare) Modifier.onSizeChanged { call.reportShareSize(track.sid, it.width, it.height) } else Modifier)) {
        CallVideoPicture(call, track, mirror, fit)
        chat.cipherline.nativeapp.calls.annotation.AnnotationTileLayer(call, track, mirror, fit) // lane annotation: strokes (+ drawing in fullscreen)
        if (state != RxVideoWatch.State.Ok) {
            Box(Modifier.fillMaxSize().background(Cl.Colors.abyss), contentAlignment = Alignment.Center) {
                Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.padding(16.dp)) {
                    // call-layouts: the same watchdog covers cameras too (seen live: a stalled camera tile said "…the share…").
                    val share = ShareTracks.isShare(track)
                    ClText(if (state == RxVideoWatch.State.Recovering) (if (share) "Reconnecting to the share…" else "Reconnecting to the video…") else (if (share) "This share can't be shown on this device" else "This video can't be shown on this device"), Cl.Roles.bodyStrong, ClTone.Secondary)
                    if (state == RxVideoWatch.State.Unsupported) ClText(if (share) "Ask them to restart their share." else "Ask them to turn their camera off and on.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 4.dp))
                }
            }
        }
    }
}

@Composable
private fun CallVideoPicture(call: CallRoom, track: VideoTrack, mirror: Boolean, fit: Boolean) {
    // The call is over (left, ended, taken by another device): never make a renderer on its released EGL context.
    val phase by call.phase.collectAsState()
    if (phase == CallRoom.Phase.Ended) return
    val cache = LocalRendererCache.current
    if (cache != null) {
        // First-frame watchdog: a remote video that has drawn nothing after a few seconds gets its
        // subscription nudged (CallRoom.nudgeVideo), twice at most.
        androidx.compose.runtime.LaunchedEffect(track) {
            if (track is io.livekit.android.room.track.LocalVideoTrack) return@LaunchedEffect
            call.renderOps.collect { (t, attach) -> if (t === track) { if (attach) cache.resume(track) else cache.pause(track) } }
        }
        val gen = cache.generation(track)
        // calls-3 follow-up: your OWN preview. A published camera whose preview renderer stopped drawing looks dead to you even while
        // it sends (e.g. the view was moved between the page, fullscreen and PiP windows). While the capturer delivers frames and this
        // renderer has drawn none for 3 s, re-add it to the track; a second miss builds a new renderer.
        if (track is io.livekit.android.room.track.LocalVideoTrack) androidx.compose.runtime.LaunchedEffect(track, gen) {
            var misses = 0
            while (true) {
                kotlinx.coroutines.delay(3_000)
                if (!call.cameraFramesFresh()) { misses = 0; continue }
                // A one-shot frame probe can miss a slow frame on a loaded phone (seen on the emulator at load 60): act only on
                // two misses in a row (~6 s of nothing drawn), re-add first, new renderer if it is still nothing.
                if (cache.drawingSince(track, 5_000)) { misses = 0; continue }
                misses++
                if (misses % 2 == 1) continue
                chat.cipherline.nativeapp.core.ClLog.i("CallVideo", "own preview drew nothing for ~6 s while the camera sends: ${if (misses == 2) "re-adding the renderer" else "new renderer"} ${cache.debug(track)}")
                RxVideoDiag.event("self_preview_stall", mapOf("step" to misses / 2))
                if (misses == 2) cache.reattach(track) else { cache.recreate(track); return@LaunchedEffect }
            }
        }
        androidx.compose.runtime.LaunchedEffect(track, gen) {
            if (track is io.livekit.android.room.track.LocalVideoTrack) return@LaunchedEffect
            // calls-ux-2 (B2): seen live after a reconnect — the track decoding 12 fps, the renderer attached, laid out (504x692) with
            // its surface available, and still no frame for 2 s until the renderer was re-added to the track (then 0.8 s). So: at
            // 1 s re-add it (local only, no SFU round-trip); the first subscription nudge follows at 2 s, not 4.
            kotlinx.coroutines.delay(1_000)
            if (!cache.hasFrame(track)) cache.reattach(track)
            repeat(3) { i -> kotlinx.coroutines.delay(if (i == 0) 1_000 else 4_000); if (cache.hasFrame(track)) return@LaunchedEffect; if (CallRx.log) chat.cipherline.nativeapp.core.ClLog.i("CallRx", "no_frame ${track.sid} gen=$gen decoding=${call.decodingFps(track)} ${cache.debug(track)}"); cache.reattach(track); call.nudgeVideo(track) }
            // call-layouts: still nothing drawn after three nudges, while the track may well be decoding (seen live: 15 fps decoded,
            // a blank tile, fullscreen blank too — the renderer's surface was dead). Throw this renderer away and make a new one.
            if (!cache.hasFrame(track) && (gen < 2 || call.decodingFps(track) > 2.0)) { chat.cipherline.nativeapp.core.ClLog.i("CallVideo", "no frame after 3 nudges: new renderer"); cache.recreate(track); return@LaunchedEffect }
        }
        // render-view-blank: while the track decodes but its renderer draws nothing (or its view was left in a host that is gone), repair
        // it — uncapped, logged as call event rx_render_rebind (RenderWatch / RendererCache.healTick).
        val hostHolder = remember(track) { arrayOfNulls<android.view.ViewGroup>(1) }
        if (track !is io.livekit.android.room.track.LocalVideoTrack) androidx.compose.runtime.LaunchedEffect(track) {
            while (true) { kotlinx.coroutines.delay(1_000); cache.healTick(call, track, hostHolder[0]) }
        }
        // calls-ux-2 (B2): a remote picture is invisible until its first frame is drawn — an EGL surface clears to black, which
        // covered the avatar placeholder (seen live: a black letterboxed rectangle for ~1-2 s after joining / coming back).
        val shown = track is io.livekit.android.room.track.LocalVideoTrack || cache.showsPicture(track)
        androidx.compose.runtime.key(track, gen) {
            AndroidView(factory = { ctx -> android.widget.FrameLayout(ctx) }, modifier = Modifier.fillMaxSize().graphicsLayer { alpha = if (shown) 1f else 0f }, update = { host ->
                hostHolder[0] = host
                val v = cache.view(host, track, mirror, fit)
                // WRAP + centre: the renderer measures itself to the video aspect for FIT (letterbox); FILL still covers the host.
                if (v.parent !== host) host.addView(v, android.widget.FrameLayout.LayoutParams(if (fit) -2 else -1, if (fit) -2 else -1, android.view.Gravity.CENTER))
                else (v.layoutParams as? android.widget.FrameLayout.LayoutParams)?.let { lp -> val want = if (fit) -2 else -1; if (lp.width != want) { lp.width = want; lp.height = want; v.layoutParams = lp } }
            })
        }
        return
    }
    val holder = remember(track) { arrayOfNulls<TextureViewRenderer>(1) }
    androidx.compose.runtime.key(track) {
        AndroidView(
            factory = { ctx ->
                TextureViewRenderer(ctx).also { r ->
                    call.initRenderer(r); r.setMirror(mirror)
                    r.setScalingType(if (fit) livekit.org.webrtc.RendererCommon.ScalingType.SCALE_ASPECT_FIT else livekit.org.webrtc.RendererCommon.ScalingType.SCALE_ASPECT_FILL)
                    track.addRendererWhenAttached(r); holder[0] = r
                }
            },
            modifier = Modifier.fillMaxSize(),
        )
    }
    DisposableEffect(track) {
        onDispose { holder[0]?.let { track.removeRenderer(it); it.release() } }
    }
}
