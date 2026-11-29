package chat.cipherline.nativeapp.calls.annotation

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.calls.CallManager
import chat.cipherline.nativeapp.calls.CallRoom
import chat.cipherline.nativeapp.calls.MenuItem
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIconPath
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import io.livekit.android.room.track.Track
import io.livekit.android.room.track.VideoTrack
import kotlinx.coroutines.delay
import uniffi.cl_ffi.AnnotStateFfi
import uniffi.cl_ffi.annotContentRect
import uniffi.cl_ffi.annotPalette
import uniffi.cl_ffi.annotTrackKey

/** Glyphs for annotation (lucide PenLine / Hourglass / Users / UserMinus shapes, 24-unit grid). */
object AnnotIcons {
    val PenLine = ClIconData(listOf(
        ClIconPath("M12 20L21 20", false, true),
        ClIconPath("M16.5 3.5C17.33 2.67 18.67 2.67 19.5 3.5C20.33 4.33 20.33 5.67 19.5 6.5L7 19L3 20L4 16Z", false, true),
    ))
    val Hourglass = ClIconData(listOf(
        ClIconPath("M5 22L19 22M5 2L19 2", false, true),
        ClIconPath("M17 22L17 17.83C17 17.3 16.79 16.79 16.41 16.41L12 12L7.59 16.41C7.21 16.79 7 17.3 7 17.83L7 22", false, true),
        ClIconPath("M7 2L7 6.17C7 6.7 7.21 7.21 7.59 7.59L12 12L16.41 7.59C16.79 7.21 17 6.7 17 6.17L17 2", false, true),
    ))
    val UserMinus = ClIconData(listOf(
        ClIconPath("M16 21L16 19C16 16.79 14.21 15 12 15L6 15C3.79 15 2 16.79 2 19L2 21", false, true),
        ClIconPath("M13 7C13 9.21 11.21 11 9 11C6.79 11 5 9.21 5 7C5 4.79 6.79 3 9 3C11.21 3 13 4.79 13 7Z", false, true),
        ClIconPath("M22 11L16 11", false, true),
    ))
}

// ── geometry + drawing (desktop AnnotationOverlay) ──

/** A nearly still hand does not add points (normalized units), except to keep its own stroke alive. */
private const val MIN_STEP = 0.0015
private const val STROKE_IDLE_MS = 1500L
/** Desktop's graded glow: [width multiple of the core, opacity], widest and faintest first; then the core; then a white thread. */
private val GLOW_LAYERS = listOf(2.8f to 0.07f, 1.95f to 0.14f, 1.4f to 0.26f)
private const val HOT_CORE_WIDTH = 0.42f
private const val HOT_CORE_ALPHA = 0.55f

internal fun parseHex(c: String): Color =
    runCatching { Color(0xFF000000 or c.removePrefix("#").toLong(16)) }.getOrDefault(Color.White)

/** Which `identity|source` a track is, read off the room's publications. */
fun trackKeyOf(call: CallRoom, track: VideoTrack): String? {
    fun src(s: Track.Source) = when (s) { Track.Source.CAMERA -> AnnotationTransport.SOURCE_CAMERA; Track.Source.SCREEN_SHARE -> AnnotationTransport.SOURCE_SHARE; else -> null }
    val lp = call.room.localParticipant
    for (pub in lp.trackPublications.values) if (pub.track === track) return lp.identity?.value?.let { id -> src(pub.source)?.let { annotTrackKey(id, it) } }
    for (p in call.room.remoteParticipants.values) for (pub in p.trackPublications.values) {
        if (pub.track === track) return p.identity?.value?.let { id -> src(pub.source)?.let { annotTrackKey(id, it) } }
    }
    return null
}

/** Last decoded picture size per track, outliving any one tile's composition. */
internal object FrameSizeMemo {
    private val m = java.util.WeakHashMap<VideoTrack, IntSize>()
    @Synchronized fun get(t: VideoTrack): IntSize = m[t] ?: IntSize.Zero
    @Synchronized fun put(t: VideoTrack, w: Int, h: Int) { m[t] = IntSize(w, h) }
}

/** The decoded picture's size (rotation applied) — what normalized stroke coordinates are relative to. */
@Composable
private fun rememberFrameSize(track: VideoTrack): IntSize {
    // Seeded with the last size this track reported: a tile that is re-composed (rotation, focus, fullscreen) used to start at 0x0
    // and draw / accept no stroke until the next frame arrived, which for a nearly still share can take seconds.
    var size by remember(track) { mutableStateOf(FrameSizeMemo.get(track)) }
    DisposableEffect(track) {
        val main = android.os.Handler(android.os.Looper.getMainLooper())
        var lw = 0; var lh = 0
        val sink = livekit.org.webrtc.VideoSink { f ->
            val w = f.rotatedWidth; val h = f.rotatedHeight
            if (w != lw || h != lh) { lw = w; lh = h; FrameSizeMemo.put(track, w, h); main.post { size = IntSize(w, h) } }
        }
        track.addRenderer(sink)
        onDispose { track.removeRenderer(sink) }
    }
    return size
}

private fun DrawScope.drawStrokes(t: AnnotationTransport, key: String, onlyBy: String?, frame: IntSize, cover: Boolean, mirror: Boolean) {
    val r = annotContentRect(size.width.toDouble(), size.height.toDouble(), frame.width.toDouble(), frame.height.toDouble(), cover) ?: return
    // Width is authored at a 1920-wide frame in CSS px; scaled mildly with the tile like desktop (0.75×–2× of 960 dp).
    val scale = ((r.width / density) / 960.0).coerceIn(0.75, 2.0).toFloat() * density
    for (s in t.strokes(key, onlyBy)) {
        val pts = s.points
        if (pts.size < 2) continue
        val path = Path()
        fun px(i: Int): Offset {
            val x = pts[i].toDouble().let { if (mirror) 1.0 - it else it }
            return Offset((r.x + x * r.width).toFloat(), (r.y + pts[i + 1] * r.height).toFloat())
        }
        val first = px(0)
        path.moveTo(first.x, first.y)
        if (pts.size == 2) path.lineTo(first.x + 0.01f, first.y) else { var i = 2; while (i < pts.size) { val p = px(i); path.lineTo(p.x, p.y); i += 2 } }
        val w = (s.width.toFloat() * scale)
        val a = s.alpha.toFloat()
        val col = parseHex(s.color)
        for ((wm, am) in GLOW_LAYERS) drawPath(path, col, alpha = a * am, style = Stroke(w * wm, cap = StrokeCap.Round, join = StrokeJoin.Round))
        drawPath(path, col, alpha = a, style = Stroke(w, cap = StrokeCap.Round, join = StrokeJoin.Round))
        drawPath(path, Color.White, alpha = a * HOT_CORE_ALPHA, style = Stroke((w * HOT_CORE_WIDTH).coerceAtLeast(1f), cap = StrokeCap.Round, join = StrokeJoin.Round))
    }
}

/**
 * Strokes over one video (every tile renders them; desktop VideoTile + AnnotationOverlay). Drawing happens only on the
 * fullscreen surface ([AnnotationTransport.surfaceTrack]) for a track we are granted on and do not own, with draw mode on.
 * Call inside the same box as the picture: [fit] = letterboxed (else cropped to fill), [mirror] = the picture is shown mirrored.
 */
@Composable
fun AnnotationTileLayer(call: CallRoom, track: VideoTrack, mirror: Boolean, fit: Boolean) {
    val t by AnnotationTransport.current.collectAsState()
    val tr = t?.takeIf { it.call === call } ?: return
    val v by tr.version.collectAsState()
    val surface by tr.surfaceTrack.collectAsState()
    val key = remember(track, v) { trackKeyOf(call, track) } ?: return
    val st = remember(v) { tr.state() }
    val me = st.me
    val owner = key.substringBefore('|')
    val drawing = surface == key && st.enabled && owner != me && me.isNotEmpty() && tr.session.isGranted(key, me)
    val has = key in st.tracksWithStrokes
    if (!has && !drawing) return
    val frame = rememberFrameSize(track)
    // A sharer whose overlay is captured into their share: draw only OUR strokes on it (the video already carries the rest).
    val onlyBy = if (key.endsWith("|${AnnotationTransport.SOURCE_SHARE}") && owner != me && tr.overlayCaptured(owner)) me else null
    var tick by remember { mutableLongStateOf(0L) }
    LaunchedEffect(has, drawing) { while (has || drawing) withFrameMillis { tick = it } }
    val reduce = LocalReduceMotion.current
    Canvas(
        Modifier.fillMaxSize().then(
            if (!drawing) Modifier else Modifier.pointerInput(key, frame, fit, mirror) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    val r = annotContentRect(size.width.toDouble(), size.height.toDouble(), frame.width.toDouble(), frame.height.toDouble(), !fit) ?: return@awaitEachGesture
                    fun norm(o: Offset): Pair<Double, Double> {
                        val x = (o.x - r.x) / r.width; val y = (o.y - r.y) / r.height
                        return (if (mirror) 1.0 - x else x) to y
                    }
                    val (x0, y0) = norm(down.position)
                    // Starting in a letterbox bar is not a stroke.
                    if (x0 !in 0.0..1.0 || y0 !in 0.0..1.0) return@awaitEachGesture
                    var id = tr.begin(key, x0, y0) ?: return@awaitEachGesture
                    down.consume()
                    tr.penDown.value = true
                    try {
                    var lx = x0; var ly = y0; var lastAt = System.currentTimeMillis()
                    while (true) {
                        val ev = awaitPointerEvent()
                        val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                        val positions = ch.historical.map { it.position } + ch.position
                        for (pos in positions) {
                            val (nx, ny) = norm(pos).let { it.first.coerceIn(0.0, 1.0) to it.second.coerceIn(0.0, 1.0) }
                            val now = System.currentTimeMillis()
                            // Half way to the watchdog even a tiny move is appended, so a slow hand keeps its mark alive everywhere.
                            val stale = now - lastAt >= STROKE_IDLE_MS / 2
                            val dx = nx - lx; val dy = ny - ly
                            if (!stale && dx * dx + dy * dy < MIN_STEP * MIN_STEP) continue
                            lx = nx; ly = ny; lastAt = now
                            if (!tr.append(key, id, nx, ny)) id = tr.begin(key, nx, ny) ?: break // closed under us: start a fresh one
                        }
                        ch.consume()
                        if (!ch.pressed) break
                    }
                    } finally {
                        // Also on a cancelled gesture (surface left mid-stroke), so the bar always comes back.
                        tr.penDown.value = false
                    }
                    tr.end(key, id)
                    if (reduce) tr.remove(key, id)
                }
            },
        ),
    ) {
        @Suppress("UNUSED_EXPRESSION") tick
        if (frame.width > 0 && frame.height > 0) drawStrokes(tr, key, onlyBy, frame, cover = !fit, mirror = mirror)
    }
}

// ── controls ──

private fun keyOfTile(tile: CallRoom.Tile, me: String): String =
    annotTrackKey(if (tile.isLocal) me else tile.identity, if (tile.isShare) AnnotationTransport.SOURCE_SHARE else AnnotationTransport.SOURCE_CAMERA)

private fun countdown(ms: Long): String { val s = ((ms + 999) / 1000).toInt(); return "${s / 60}:${(s % 60).toString().padStart(2, '0')}" }

@Composable
private fun Pill(icon: ClIconData, label: String, desc: String, tint: Color, enabled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.padding(horizontal = 2.dp).height(48.dp).clip(RoundedCornerShape(50)).then(if (enabled) Modifier.clickable(onClick = onClick) else Modifier)
            .semantics { contentDescription = desc; if (enabled) role = Role.Button else liveRegion = LiveRegionMode.Polite }
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(Modifier.background(Color.White.copy(alpha = 0.16f), RoundedCornerShape(50)).padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClIcon(icon, 16.dp, tint)
            ClText(label, Cl.Roles.labelSm, color = tint, maxLines = 1)
        }
    }
}

/**
 * The Annotate control in the fullscreen viewer's top bar (where the square "fill screen" button was). Someone else's video:
 * "Ask to draw" → "Asked to draw" → the pencil once granted (draw mode on / off), or "Ask again in 0:42" after a decline (desktop
 * AnnotationRequestButton + AnnotationToolbar). Your own video: who is asking / who can draw, once there is anyone (desktop
 * AnnotationRequestsMenu). Nothing when you may not ask (no ANNOTATE in this channel) or their app cannot show strokes.
 */
@Composable
fun AnnotateButton(call: CallRoom, tile: CallRoom.Tile?) {
    val t by AnnotationTransport.current.collectAsState()
    val tr = t?.takeIf { it.call === call } ?: return
    if (tile == null) return
    val v by tr.version.collectAsState()
    val st = remember(v) { tr.state() }
    if (st.me.isEmpty()) return
    val key = keyOfTile(tile, st.me)
    if (tile.isLocal) {
        val requests = remember(v) { tr.visibleRequests().filter { it.track == key } }
        val grants = st.grants.firstOrNull { it.track == key }?.identities.orEmpty()
        if (requests.isEmpty() && grants.isEmpty()) return
        var open by remember { mutableStateOf(false) }
        val n = if (requests.isNotEmpty()) requests.size else grants.size
        Pill(ClIcons.Users, "$n", if (requests.isNotEmpty()) "$n asking to draw" else "$n can draw", if (requests.isNotEmpty()) Cl.Colors.lume else Color.White, true) { open = true }
        if (open) AccessSheet(tr, key, tile.isShare) { open = false }
        return
    }
    if (!st.canRequest || !tile.canRenderAnnotations) return
    val granted = tr.session.isGranted(key, st.me)
    val asked = key in st.outgoing
    val coolIdx = st.cooldownTracks.indexOf(key)
    var left by remember(key, v) { mutableLongStateOf(if (coolIdx >= 0) st.cooldownLeftMs[coolIdx] else 0L) }
    LaunchedEffect(key, v) { while (left > 0) { delay(500); left = (left - 500).coerceAtLeast(0) } }
    when {
        granted -> {
            val on = st.enabled
            Box(
                Modifier.size(48.dp).clip(CircleShape).clickable { tr.setEnabled(!on) }
                    .semantics { contentDescription = if (on) "Stop drawing" else "Draw on this video"; role = Role.Button; selected = on },
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(38.dp).background(if (on) Cl.Colors.lume else Color.White.copy(alpha = 0.16f), CircleShape))
                ClIcon(if (on) ClIcons.Close else AnnotIcons.PenLine, 20.dp, if (on) Cl.Colors.onLume else Color.White)
            }
        }
        asked -> Pill(AnnotIcons.Hourglass, "Asked to draw", "Asked to draw. Waiting for ${tile.name}.", Color.White.copy(alpha = 0.7f), false) {}
        left > 0 -> Pill(ClIcons.Clock, "Ask again in ${countdown(left)}", "They declined for now. You can ask again in ${countdown(left)}.", Color.White.copy(alpha = 0.55f), false) {}
        else -> Pill(AnnotIcons.PenLine, "Ask to draw", "Ask to draw on this video", Color.White, true) { tr.requestAccess(key) }
    }
}

/**
 * Always present over the fullscreen viewer (not part of the auto-hiding chrome): marks this video as the drawing surface,
 * arms the pen when the owner just approved us (desktop useAnnotationAutoArm), and shows the colour toolbar while drawing
 * plus the owner's request dock.
 */
@Composable
fun BoxScope.AnnotationFullscreenLayer(call: CallRoom, tile: CallRoom.Tile?) {
    val t by AnnotationTransport.current.collectAsState()
    val tr = t?.takeIf { it.call === call } ?: return
    val v by tr.version.collectAsState()
    val st = remember(v) { tr.state() }
    val key = tile?.let { if (st.me.isEmpty()) null else keyOfTile(it, st.me) }
    DisposableEffect(tr, key) {
        tr.surfaceTrack.value = key
        // Leaving this video (or fullscreen) puts the pen down: drawing only exists here.
        onDispose { if (tr.surfaceTrack.value == key) tr.surfaceTrack.value = null; tr.setEnabled(false); tr.penDown.value = false }
    }
    val granted = key != null && tile?.isLocal == false && tr.session.isGranted(key, st.me)
    LaunchedEffect(key, v) {
        if (key != null && granted && tr.consumeApproval(key)) {
            tr.setEnabled(true)
            CallManager.announce("Drawing on ${tile?.name}'s ${if (tile?.isShare == true) "screen" else "video"} — tap ✕ to stop")
        }
    }
    // Leaving the grant (revoked) stops the pen.
    LaunchedEffect(granted) { if (!granted && st.enabled) tr.setEnabled(false) }
    Column(Modifier.align(Alignment.TopCenter).statusBarsPadding().displayCutoutPadding().padding(top = 64.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        AnnotationRequestsDock()
    }
    if (granted && st.enabled && tile != null) {
        // While a stroke is being drawn the bar fades out so it never covers what you are drawing on; it returns on release.
        val penDown by tr.penDown.collectAsState()
        val barAlpha by androidx.compose.animation.core.animateFloatAsState(if (penDown) 0f else 1f, androidx.compose.animation.core.tween(if (penDown) 90 else 180), label = "annotBar")
        Column(Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 56.dp).graphicsLayer { alpha = barAlpha }, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
            tr.overlayState(tile.identity)?.let { s ->
                ClText(if (s == "choose") "Waiting for them to pick a screen" else "Not shown on their screen — others in the call still see it",
                    Cl.Roles.caption, color = Color.White.copy(alpha = 0.85f),
                    modifier = Modifier.background(Color.Black.copy(alpha = 0.55f), RoundedCornerShape(50)).padding(horizontal = 12.dp, vertical = 6.dp))
            }
            AnnotationToolbar(tr, st)
        }
    }
}

/** Desktop AnnotationToolbar in a phone shape: six colours (48 dp targets) and Stop. One tool: the laser, it fades by itself. */
@Composable
fun AnnotationToolbar(tr: AnnotationTransport, st: AnnotStateFfi) {
    val palette = remember { annotPalette() }
    Row(
        Modifier.clip(RoundedCornerShape(50)).background(Color.Black.copy(alpha = 0.6f)).border(1.dp, Color.White.copy(alpha = 0.12f), RoundedCornerShape(50))
            .padding(horizontal = 6.dp).semantics { contentDescription = "Annotation colours" },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        for (c in palette) {
            val on = st.color.equals(c, ignoreCase = true)
            Box(
                Modifier.size(44.dp).clip(CircleShape).clickable { tr.setColor(c) }.semantics { contentDescription = "Colour $c"; role = Role.Button; selected = on },
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(if (on) 26.dp else 22.dp).border(if (on) 2.5.dp else 1.dp, if (on) Color.White else Color.Black.copy(alpha = 0.35f), CircleShape).padding(if (on) 3.dp else 0.dp).background(parseHex(c), CircleShape))
            }
        }
        Box(Modifier.padding(horizontal = 4.dp).width(1.dp).height(22.dp).background(Color.White.copy(alpha = 0.15f)))
        Box(Modifier.size(44.dp).clip(CircleShape).clickable { tr.setEnabled(false) }.semantics { contentDescription = "Stop drawing"; role = Role.Button }, contentAlignment = Alignment.Center) {
            Box(Modifier.size(34.dp).background(Cl.Colors.lume, CircleShape))
            ClIcon(ClIcons.Close, 18.dp, Cl.Colors.onLume)
        }
    }
}

/**
 * The owner's Allow / Decline, wherever they are in the call (desktop AnnotationRequestsDock): one row per person waiting on one
 * of OUR videos, oldest first, plus "N people want to draw". Nothing when nobody is asking. Decline = they can't ask again for a
 * minute (desktop copy).
 */
@Composable
fun AnnotationRequestsDock(modifier: Modifier = Modifier) {
    val t by AnnotationTransport.current.collectAsState()
    val tr = t ?: return
    val v by tr.version.collectAsState()
    var tick by remember { mutableLongStateOf(0L) }
    val rows = remember(v, tick) { tr.visibleRequests() }
    // Requests lapse on the clock (60 s): look again every few seconds while any are shown.
    LaunchedEffect(rows.isNotEmpty()) { while (rows.isNotEmpty()) { delay(2_000); tick++ } }
    if (rows.isEmpty()) return
    Column(modifier.padding(horizontal = 12.dp).semantics { liveRegion = LiveRegionMode.Polite; contentDescription = "Requests to draw on your video" }, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (rows.size > 1) ClText("${rows.size} people want to draw", Cl.Roles.labelSm, color = Cl.Colors.lume,
            modifier = Modifier.background(Cl.Colors.lume.copy(alpha = 0.18f), RoundedCornerShape(50)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.4f), RoundedCornerShape(50)).padding(horizontal = 12.dp, vertical = 5.dp))
        for (r in rows) {
            val name = tr.nameOf(r.identity)
            val what = if (r.track.endsWith("|${AnnotationTransport.SOURCE_SHARE}")) "your screen" else "your video"
            Row(
                Modifier.widthIn(max = 460.dp).fillMaxWidth().background(Cl.Colors.deep.copy(alpha = 0.96f), RoundedCornerShape(14.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.4f), RoundedCornerShape(14.dp))
                    .padding(start = 12.dp, end = 4.dp, top = 2.dp, bottom = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ClIcon(AnnotIcons.PenLine, 18.dp, Cl.Colors.lume)
                Spacer(Modifier.width(10.dp))
                ClText("$name wants to draw on $what", Cl.Roles.bodySm, maxLines = 2, modifier = Modifier.weight(1f))
                Box(Modifier.height(48.dp).clip(RoundedCornerShape(10.dp)).clickable { tr.grant(r.track, r.identity) }.semantics { contentDescription = "Allow $name to draw"; role = Role.Button }.padding(horizontal = 6.dp), contentAlignment = Alignment.Center) {
                    Row(Modifier.background(Cl.Colors.lume.copy(alpha = 0.15f), RoundedCornerShape(10.dp)).padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        ClIcon(ClIcons.Check, 15.dp, Cl.Colors.lume)
                        ClText("Allow", Cl.Roles.labelSm, color = Cl.Colors.lume)
                    }
                }
                Box(Modifier.size(48.dp).clip(CircleShape).clickable { tr.deny(r.track, r.identity) }.semantics { contentDescription = "Decline $name — they can't ask again for a minute"; role = Role.Button }, contentAlignment = Alignment.Center) {
                    ClIcon(ClIcons.Close, 18.dp, Color.White.copy(alpha = 0.75f))
                }
            }
        }
    }
}

/** Who may draw on one of OUR videos (desktop AnnotationRequestsMenu): Asking (Allow / Decline) and Can draw (Stop). */
@Composable
private fun AccessSheet(tr: AnnotationTransport, key: String, isShare: Boolean, onDismiss: () -> Unit) {
    val v by tr.version.collectAsState()
    val requests = remember(v) { tr.visibleRequests().filter { it.track == key } }
    val grants = remember(v) { tr.state().grants.firstOrNull { it.track == key }?.identities.orEmpty() }
    chat.cipherline.nativeapp.design.ClSheet(onDismiss = onDismiss) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 12.dp)) {
            ClText(if (isShare) "Drawing on your screen" else "Drawing on your video", Cl.Roles.modalTitle, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
            if (requests.isEmpty() && grants.isEmpty()) ClText("Nobody can draw here right now.", Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
            if (requests.isNotEmpty()) ClText("ASKING TO DRAW", Cl.Roles.sectionLabel, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
            for (r in requests) {
                val name = tr.nameOf(r.identity)
                MenuItem(ClIcons.Check, "Allow $name") { tr.grant(key, r.identity) }
                MenuItem(ClIcons.Close, "Decline $name — they can't ask again for a minute") { tr.deny(key, r.identity) }
            }
            if (grants.isNotEmpty()) ClText("CAN DRAW", Cl.Roles.sectionLabel, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
            for (id in grants) MenuItem(AnnotIcons.UserMinus, "Stop ${tr.nameOf(id)} drawing", danger = true) { tr.revoke(key, id) }
        }
    }
}

/**
 * "Allow Annotating" / "Stop Annotating" in a person's call menu (desktop PopoverMenu / ServerContextPanel): grants on our screen
 * share if we publish one, else our camera; stop takes it off every surface we own. Exactly one of the two, or neither.
 */
@Composable
fun AnnotationMenuItems(identity: String, onDismiss: () -> Unit) {
    val t by AnnotationTransport.current.collectAsState()
    val tr = t ?: return
    val v by tr.version.collectAsState()
    val canRevoke = remember(v, identity) { tr.session.canRevoke(identity) }
    val canGrant = remember(v, identity) { tr.session.canGrant(identity) }
    val target = remember(v) { tr.session.grantTarget() }
    if (canRevoke) MenuItem(AnnotIcons.UserMinus, "Stop Annotating", danger = true) { tr.revokeAllFrom(identity); onDismiss() }
    else if (canGrant) MenuItem(AnnotIcons.PenLine, if (target?.endsWith("|${AnnotationTransport.SOURCE_SHARE}") == true) "Allow Annotating on Screen" else "Allow Annotating") { tr.grantOnOwnedSurface(identity); onDismiss() }
}

/** The pencil beside a name while that person holds an explicit grant somewhere in this call (desktop AnnotationGrantBadge). */
@Composable
fun AnnotationGrantBadge(identity: String, size: androidx.compose.ui.unit.Dp = 12.dp) {
    val t by AnnotationTransport.current.collectAsState()
    val tr = t ?: return
    val v by tr.version.collectAsState()
    val on = remember(v, identity) { tr.session.canAnnotate(identity) }
    if (!on) return
    Box(Modifier.padding(start = 4.dp).semantics { contentDescription = "Can annotate shared video" }) { ClIcon(AnnotIcons.PenLine, size, Cl.Colors.lume) }
}
