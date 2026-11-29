package chat.cipherline.nativeapp.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.pm.ActivityInfo
import android.graphics.Bitmap
import android.media.MediaMetadataRetriever
import android.util.LruCache
import android.view.LayoutInflater
import androidx.annotation.OptIn
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsIgnoringVisibility
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.VideoSize
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.AttachmentFfi
import uniffi.cl_ffi.MessageFfi
import kotlin.math.abs

// ── what the tile knows about a video before (and after) its player exists ─────────────────

/** Display size (rotation applied), duration and a poster frame — everything the tile needs to lay out with no jump. */
internal class VideoFacts(val width: Int, val height: Int, val durationMs: Long, val poster: Bitmap?) {
    val landscape get() = width >= height
}

internal object VideoMemory {
    /** Posters are scaled to ≤ 960 px a side, so a handful of entries stay cheap; memory only. */
    val facts = LruCache<String, VideoFacts>(48)
    /** Where a tile's player was when it left the screen (a scroll or leaving the chat), so Play resumes there. */
    val resume = HashMap<String, Long>()
    /** The tile that is playing now; starting another pauses it (one video at a time). */
    var current: java.lang.ref.WeakReference<VideoUi>? = null
    /** Sessions whose row left the list while fullscreen; the row that composes for the same message adopts it. */
    val parked = SessionHolder<VideoUi>(2) { it.release() }
    private val handler = android.os.Handler(android.os.Looper.getMainLooper())
    /**
     * A row leaves the list. Fullscreen open (a rotation shrank the composed window): the session keeps its play state
     * and the viewer keeps drawing it. Otherwise (scrolled away / chat left): it pauses where it is. Either way it is
     * parked, not released, so the row that composes for the same message again adopts the SAME player.
     */
    private fun log(m: String) = chat.cipherline.nativeapp.core.ClLog.i("VideoSession", m)
    private val lastClosed = HashMap<String, Long>()
    fun rowLeft(id: String, ui: VideoUi, fullscreen: Boolean, conversationId: String) {
        log("rowLeft ${id.take(6)} fullscreen=$fullscreen playing=${ui.player.isPlaying} pos=${ui.player.currentPosition}")
        if (!ui.ended) resume[id] = ui.player.currentPosition
        // A row that drops out right after the viewer closed is the rotation re-anchoring the list, not the user scrolling away:
        // keep the play state and bring the row back.
        val returning = fullscreen || android.os.SystemClock.uptimeMillis() - (lastClosed[id] ?: 0L) < 4_000
        if (!returning) ui.player.pause()
        parked.park(id, ui)
        scheduleFree(id, ui)
        if (returning && !fullscreen) askRowBack(id, ui, conversationId)
    }
    /** The viewer closed. The row is normally back within a frame or two of the orientation restoring; if nobody adopts the session the thread is asked to scroll to it. */
    fun viewerClosed(id: String, ui: VideoUi, conversationId: String) {
        lastClosed[id] = android.os.SystemClock.uptimeMillis()
        log("viewerClosed ${id.take(6)} parked=${parked.isParked(id, ui)} playing=${ui.player.isPlaying}")
        if (parked.isParked(id, ui)) askRowBack(id, ui, conversationId)
        scheduleFree(id, ui)
    }
    /** Scroll the thread back to [id] (the request a notification tap uses): the row composes and adopts the parked session. Gives up (pauses) after 3 s. */
    private fun askRowBack(id: String, ui: VideoUi, conversationId: String) {
        handler.postDelayed({
            if (!parked.isParked(id, ui)) { log("adopted by a row"); return@postDelayed }
            log("not adopted: asking the thread to scroll back to ${id.take(6)}")
            chat.cipherline.nativeapp.core.Push.jumpRequest.value = conversationId to id
            handler.postDelayed({
                if (parked.isParked(id, ui)) { log("still not adopted: pausing"); ui.player.pause(); resume[id] = ui.player.currentPosition }
                else log("adopted after the jump playing=${ui.player.isPlaying}")
            }, 3_000)
        }, 700)
    }
    private fun scheduleFree(id: String, ui: VideoUi) { handler.postDelayed({ parked.releaseIfParked(id, ui) }, 60_000) }
    private var callWatch: kotlinx.coroutines.Job? = null
    /** A call ringing, connecting or live pauses whatever video is playing (the ring does not take audio focus itself). */
    private fun watchCalls() {
        if (callWatch != null) return
        callWatch = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.Dispatchers.Main).launch {
            chat.cipherline.nativeapp.calls.CallManager.state.collect { st ->
                if (st !is chat.cipherline.nativeapp.calls.CallManager.State.Idle) { log("call state $st: pausing video"); current?.get()?.player?.pause() }
            }
        }
    }
    fun claim(u: VideoUi) {
        watchCalls()
        current?.get()?.takeIf { it !== u }?.let { old ->
            // Not just paused: a paused player keeps its decoder, and a second one makes some devices blank the first one's frame.
            old.dropped = true
            old.player.pause(); old.release()
        }
        current = java.lang.ref.WeakReference(u)
    }
}

/** One cheap pass over the (already decrypted, in-memory) bytes: size, rotation, duration, first frame. Null = not decodable here. */
internal fun loadVideoFacts(bytes: ByteArray): VideoFacts? = runCatching {
    val r = MediaMetadataRetriever()
    try {
        r.setDataSource(BytesSource(bytes))
        var w = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)?.toIntOrNull() ?: 0
        var h = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)?.toIntOrNull() ?: 0
        val rot = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION)?.toIntOrNull() ?: 0
        if (rot == 90 || rot == 270) { val t = w; w = h; h = t }
        val dur = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull() ?: 0L
        // M-4: the declared size can be absurd; refuse it, and have the platform scale the frame down while decoding it.
        if (w > 0 && h > 0 && !chat.cipherline.nativeapp.core.ImageGuard.acceptable(w, h)) return@runCatching null
        val frame = (if (android.os.Build.VERSION.SDK_INT >= 27) r.getScaledFrameAtTime(0, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, 960, 960) else r.getFrameAtTime(0)) ?: return@runCatching null
        if (w <= 0 || h <= 0) { w = frame.width; h = frame.height }
        val k = 960f / maxOf(frame.width, frame.height)
        val poster = if (k < 1f) Bitmap.createScaledBitmap(frame, (frame.width * k).toInt().coerceAtLeast(1), (frame.height * k).toInt().coerceAtLeast(1), true) else frame
        VideoFacts(w, h, dur, poster)
    } finally { r.release() }
}.getOrNull()

internal fun clockMs(ms: Long): String {
    val s = (ms / 1000).coerceAtLeast(0)
    return if (s >= 3600) "%d:%02d:%02d".format(s / 3600, (s / 60) % 60, s % 60) else "%d:%02d".format(s / 60, s % 60)
}

// ── the player, as Compose state ───────────────────────────────────────────────────────────

/** An ExoPlayer plus the bits of its state the UI draws; one instance is shared by the inline tile and the fullscreen viewer. */
@Stable
internal class VideoUi(val player: ExoPlayer) {
    var playing by mutableStateOf(false)
    var state by mutableIntStateOf(Player.STATE_IDLE)
    var error by mutableStateOf<PlaybackException?>(null)
    var volume by mutableFloatStateOf(1f)
    var speed by mutableFloatStateOf(1f)
    var posMs by mutableLongStateOf(0L)
    var durMs by mutableLongStateOf(0L)
    var bufMs by mutableLongStateOf(0L)
    var size by mutableStateOf<VideoSize?>(null)
    /** Another video took over (one at a time): this session is freed, its row goes back to the poster and Play resumes where it was. */
    var dropped by mutableStateOf(false)
    private val listener = object : Player.Listener {
        override fun onIsPlayingChanged(isPlaying: Boolean) { playing = isPlaying }
        override fun onPlaybackStateChanged(s: Int) { state = s; if (s == Player.STATE_ENDED) { playing = false; poll() } }
        override fun onPlayerError(e: PlaybackException) { error = e; playing = false }
        override fun onVolumeChanged(v: Float) { volume = v }
        override fun onVideoSizeChanged(v: VideoSize) { size = v }
        override fun onPlaybackParametersChanged(p: androidx.media3.common.PlaybackParameters) { speed = p.speed }
    }
    init { player.addListener(listener); volume = player.volume; state = player.playbackState; playing = player.isPlaying; poll() }
    fun poll() {
        posMs = player.currentPosition
        durMs = player.duration.takeIf { it > 0 } ?: durMs
        bufMs = player.bufferedPosition
    }
    val ended get() = state == Player.STATE_ENDED
    fun toggle() {
        if (ended) { player.seekTo(0); player.play() }
        else if (player.isPlaying) player.pause()
        else { VideoMemory.claim(this); player.play() }
    }
    fun seekBy(deltaMs: Long) {
        val d = if (durMs > 0) durMs else Long.MAX_VALUE
        player.seekTo((player.currentPosition + deltaMs).coerceIn(0, d)); poll()
    }
    fun release() { player.removeListener(listener); player.release() }
}

private fun Context.activity(): Activity? { var c = this; while (c is ContextWrapper) { if (c is Activity) return c; c = c.baseContext }; return null }

/** A PlayerView that renders to a TextureView (clips to the tile's rounded corners; no hole-punch gap), no built-in controller. */
@OptIn(UnstableApi::class)
private fun newPlayerView(context: Context): PlayerView =
    (LayoutInflater.from(context).inflate(R.layout.cl_player_texture, null) as PlayerView)

// ── the inline tile ────────────────────────────────────────────────────────────────────────

/**
 * Inline video (desktop `<video controls>`, ≤ 400 × 320, radius 12): poster + duration badge, then the
 * player on the first tap (the bytes are already decrypted in memory — the data source is
 * [androidx.media3.datasource.ByteArrayDataSource], nothing is written to storage). Tap the picture
 * again while it plays = FULLSCREEN, continuing from the same position on the SAME ExoPlayer (no second
 * decoder, no re-buffer); the bar's expand button does the same.
 */
@androidx.annotation.OptIn(UnstableApi::class)
@kotlin.OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun VideoTile(m: MessageFfi, a: AttachmentFfi, bytes: ByteArray, onLongPress: () -> Unit, onSave: () -> Unit) {
    val context = LocalContext.current
    var facts by remember(m.id) { mutableStateOf(VideoMemory.facts.get(m.id)) }
    var unplayable by remember(m.id) { mutableStateOf(false) }
    // A session parked by a row that left the list while its fullscreen viewer was open is adopted here (same player).
    var ui by remember(m.id) { mutableStateOf(VideoMemory.parked.adopt(m.id)) }
    val fullscreen = VideoFullscreen.openFor == m.id
    LaunchedEffect(m.id) {
        if (facts != null) return@LaunchedEffect
        val f = withContext(Dispatchers.Default) { loadVideoFacts(bytes) }
        if (f == null) { unplayable = true; return@LaunchedEffect }
        VideoMemory.facts.put(m.id, f); facts = f
        if (a.width == null) Core.engine.setMediaDims(m.id, f.width.toLong(), f.height.toLong())
    }
    fun start() {
        val u = VideoUi(playerFor(context, m.id, bytes))
        VideoMemory.resume.remove(m.id)?.takeIf { it > 0 }?.let { u.player.seekTo(it) }
        VideoMemory.claim(u)
        u.player.playWhenReady = true
        ui = u
    }
    // Leaving the screen (scroll, leaving the chat) stops playback and frees the decoder; Play picks up where it was.
    // While the fullscreen viewer has the player, the viewer owns it (a landscape rotation can scroll this row out of
    // the list's composed window): it is released when the viewer closes instead.
    val life = remember(m.id) { TileLife() }
    DisposableEffect(m.id) {
        onDispose {
            life.alive = false
            ui?.let { u -> VideoMemory.rowLeft(m.id, u, fullscreen = VideoFullscreen.openFor == m.id, conversationId = m.conversationId) }
        }
    }
    val activity = remember(context) { context.activity() }
    // The app going to the background pauses (no audio continuing behind the user's back).
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle, ui) {
        val o = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_STOP) ui?.player?.pause() }
        lifecycle.addObserver(o); onDispose { lifecycle.removeObserver(o) }
    }
    val u = ui
    if (u != null) WhileStarted(u) { while (true) { u.poll(); delay(if (u.playing) 250 else 600) } }
    // Another video took over: back to the poster, remembering where this one was.
    LaunchedEffect(u?.dropped) { if (u?.dropped == true) { if (!u.ended) VideoMemory.resume[m.id] = u.posMs; ui = null } }

    if (unplayable && u == null) { GenericRow(a, "Can’t play this format here — download to watch", onSave); return }
    BoxWithConstraints {
        val w = minOf(maxWidth, 400.dp)
        // Known up front (the sender's dims, else the cache, else one quick metadata pass) so the tile never jumps.
        val fw = (a.width?.toInt() ?: facts?.width)?.takeIf { it > 0 }
        val fh = (a.height?.toInt() ?: facts?.height)?.takeIf { it > 0 }
        val ratio = if (fw != null && fh != null) fw.toFloat() / fh else 16f / 9f
        val h = minOf(w / ratio, 320.dp)
        val tileW = minOf(w, h * ratio)
        Box(
            Modifier.size(tileW, h).clip(RoundedCornerShape(12.dp)).background(Color.Black)
                .semantics { contentDescription = "Video ${a.filename}" }
                .combinedClickable(
                    onClick = {
                        val p = ui
                        when {
                            p == null -> start()
                            p.error != null -> {}
                            p.ended -> p.toggle()
                            p.playing -> p.toggle()      // tap = pause (iOS parity); full screen is the bar's expand button only
                            else -> p.toggle()
                        }
                    },
                    onLongClick = onLongPress,
                ),
            contentAlignment = Alignment.Center,
        ) {
            facts?.poster?.let { Image(it.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit) }
            if (u == null) {
                PlayBadge()
                facts?.durationMs?.takeIf { it > 0 }?.let { DurationBadge(it, Modifier.align(Alignment.BottomEnd).padding(8.dp)) }
            } else {
                // The surface is the viewer's while fullscreen; this view lets go and takes it back on return.
                AndroidView(
                    factory = { newPlayerView(it) },
                    update = { v -> v.player = if (fullscreen) null else u.player },
                    onRelease = { v -> v.player = null },
                    modifier = Modifier.fillMaxSize(),
                )
                val err = u.error
                when {
                    err != null -> VideoError(onRetry = {
                        val at = u.player.currentPosition
                        u.release(); VideoMemory.resume[m.id] = at; ui = null; start()
                    }, onSave = onSave)
                    u.state == Player.STATE_BUFFERING || u.state == Player.STATE_IDLE -> Spinner()
                    u.ended || !u.playing -> if (!fullscreen) Box(Modifier.size(44.dp).background(Color.Black.copy(alpha = 0.5f), CircleShape).semantics { contentDescription = if (u.ended) "Replay" else "Play" }, contentAlignment = Alignment.Center) {
                        ClIcon(if (u.ended) ClIcons.Refresh else ClIcons.Play, 20.dp, Color.White)
                    }
                }
                if (err == null) InlineBar(u, onFullscreen = { VideoFullscreen.openFor = m.id }, modifier = Modifier.align(Alignment.BottomCenter))
            }
        }
    }
    // The viewer lives in its own ComposeView on the activity, not under this row, so it survives the row leaving the list.
    LaunchedEffect(fullscreen) {
        val p = ui
        if (fullscreen && p != null && activity != null) VideoFullscreen.open(activity, m.id, m.conversationId, p, facts, a.filename, a.mime, bytes, onSave)
    }
}

private class TileLife { var alive = true }

/** Hosts [VideoViewer] in a ComposeView laid over the activity (independent of whichever list row started it). */
internal object VideoFullscreen {
    /** The message whose video is fullscreen now (rows read it to detach / re-attach their inline surface). */
    var openFor by mutableStateOf<String?>(null)
    private var host: android.view.View? = null
    fun open(activity: Activity, messageId: String, conversationId: String, ui: VideoUi, facts: VideoFacts?, title: String, mime: String, bytes: ByteArray, onSave: () -> Unit) {
        if (host != null) return
        openFor = messageId
        val root = activity.window.decorView as android.view.ViewGroup
        val host = androidx.compose.ui.platform.ComposeView(activity)
        host.setViewCompositionStrategy(androidx.compose.ui.platform.ViewCompositionStrategy.DisposeOnDetachedFromWindow)
        host.setContent {
            VideoViewer(ui = ui, facts = facts, title = title, bytes = bytes, mime = mime, onSave = onSave, onClose = {
                root.post { root.removeView(host); this.host = null; openFor = null; VideoMemory.viewerClosed(messageId, ui, conversationId) }
            })
        }
        this.host = host
        root.addView(host, android.view.ViewGroup.LayoutParams(android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.MATCH_PARENT))
    }
}

@Composable
private fun DurationBadge(ms: Long, modifier: Modifier) {
    ClText(clockMs(ms), Cl.Roles.monoSm, color = Color.White, modifier = modifier.background(Color.Black.copy(alpha = 0.6f), RoundedCornerShape(6.dp)).padding(horizontal = 6.dp, vertical = 2.dp))
}

@Composable
private fun Spinner() {
    val reduce = LocalReduceMotion.current
    val spin = chat.cipherline.nativeapp.design.rememberAmbientLoop(900, androidx.compose.animation.core.LinearEasing)
    androidx.compose.foundation.Canvas(Modifier.size(28.dp).graphicsLayer { rotationZ = if (reduce) 0f else 360f * spin.value }) {
        val sw = 3.dp.toPx()
        drawArc(Color.White.copy(alpha = 0.25f), 0f, 360f, false, topLeft = Offset(sw / 2, sw / 2), size = androidx.compose.ui.geometry.Size(size.width - sw, size.height - sw), style = androidx.compose.ui.graphics.drawscope.Stroke(sw))
        drawArc(Color.White, -90f, 90f, false, topLeft = Offset(sw / 2, sw / 2), size = androidx.compose.ui.geometry.Size(size.width - sw, size.height - sw), style = androidx.compose.ui.graphics.drawscope.Stroke(sw))
    }
}

@Composable
private fun VideoError(onRetry: () -> Unit, onSave: () -> Unit) {
    Column(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.75f)).padding(12.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
        ClText("Couldn’t play this video.", Cl.Roles.caption, color = Color.White)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.padding(top = 8.dp)) {
            ClButton("Retry", onRetry, size = ClButtonSize.Sm)
            ClButton("Download", onSave, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
    }
}

/** The inline control bar: play / pause, a thin scrubber, elapsed / total, mute, fullscreen. Always shown (like desktop's controls). */
@Composable
private fun InlineBar(u: VideoUi, onFullscreen: () -> Unit, modifier: Modifier) {
    Row(
        modifier.fillMaxWidth().background(Brush.verticalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = 0.7f)))).padding(start = 4.dp, end = 4.dp, top = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BarButton(if (u.playing) ClIcons.Pause else ClIcons.Play, if (u.playing) "Pause" else "Play") { u.toggle() }
        Scrubber(u.posMs, u.durMs, u.bufMs, Modifier.weight(1f).height(32.dp),
            onSeek = { u.player.seekTo(it); u.posMs = it })
        ClText("${clockMs(u.posMs)} / ${clockMs(u.durMs)}", Cl.Roles.monoSm, color = Color.White, modifier = Modifier.padding(horizontal = 6.dp))
        BarButton(if (u.volume > 0f) ClIcons.Volume else ClIcons.VolumeOff, if (u.volume > 0f) "Mute" else "Unmute") { u.player.volume = if (u.volume > 0f) 0f else 1f }
        BarButton(ClIcons.Expand, "Full screen") { onFullscreen() }
    }
}

@Composable
private fun BarButton(icon: chat.cipherline.nativeapp.design.ClIconData, label: String, size: androidx.compose.ui.unit.Dp = 36.dp, onClick: () -> Unit) {
    Box(Modifier.size(size).clip(CircleShape).clickable(onClick = onClick).semantics { contentDescription = label }, contentAlignment = Alignment.Center) { ClIcon(icon, 18.dp, Color.White) }
}

/** Track with the buffered range behind the played range; tap or drag to seek ([onSeek] fires live while dragging). */
@Composable
private fun Scrubber(pos: Long, dur: Long, buffered: Long, modifier: Modifier, onSeekStart: () -> Unit = {}, onSeek: (Long) -> Unit, onSeekEnd: () -> Unit = {}) {
    var dragFrac by remember { mutableStateOf<Float?>(null) }
    BoxWithConstraints(
        modifier.pointerInput(dur) {
            detectTapGestures { o -> if (dur > 0) onSeek((o.x / size.width * dur).toLong().coerceIn(0, dur)) }
        }.pointerInput(dur) {
            detectDragGestures(
                onDragStart = { o -> onSeekStart(); dragFrac = (o.x / size.width).coerceIn(0f, 1f) },
                onDragEnd = { dragFrac?.let { if (dur > 0) onSeek((it * dur).toLong()) }; dragFrac = null; onSeekEnd() },
                onDragCancel = { dragFrac = null; onSeekEnd() },
            ) { change, _ -> change.consume(); dragFrac = (change.position.x / size.width).coerceIn(0f, 1f); if (dur > 0) onSeek((dragFrac!! * dur).toLong()) }
        },
        contentAlignment = Alignment.CenterStart,
    ) {
        val frac = dragFrac ?: if (dur > 0) (pos.toFloat() / dur).coerceIn(0f, 1f) else 0f
        val buf = if (dur > 0) (buffered.toFloat() / dur).coerceIn(0f, 1f) else 0f
        Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(Color.White.copy(alpha = 0.2f))) {
            Box(Modifier.fillMaxWidth(buf).fillMaxHeight().background(Color.White.copy(alpha = 0.35f)))
            Box(Modifier.fillMaxWidth(frac).fillMaxHeight().background(Cl.Colors.lume))
        }
        Box(Modifier.offset(x = (maxWidth * frac) - 6.dp).size(12.dp).background(Cl.Colors.lume, CircleShape))
    }
}

// ── the fullscreen viewer ──────────────────────────────────────────────────────────────────

private val SPEEDS = listOf(0.5f, 0.75f, 1f, 1.25f, 1.5f, 2f)
private fun speedLabel(s: Float) = (if (s == s.toInt().toFloat()) "${s.toInt()}" else "$s") + "×"

/**
 * Fullscreen video: opaque black, system bars hidden (a tap brings them and the controls back; the
 * controls leave again after ~3 s of playing), rotates to landscape for a landscape video (a portrait
 * one stays portrait) and restores the previous orientation on the way out. Double-tap the left / right
 * side = −10 / +10 s, the middle = play / pause; pinch out = fill the screen, pinch in = fit; swipe
 * down closes; Back closes. The screen stays awake while it plays; audio focus lives on the player
 * (pause on a call, duck for a notification). It draws the SAME [ui] player as the inline tile.
 */
@androidx.annotation.OptIn(UnstableApi::class)
@kotlin.OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun VideoViewer(ui: VideoUi, facts: VideoFacts?, title: String, bytes: ByteArray, mime: String, onSave: () -> Unit, onClose: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val reduce = LocalReduceMotion.current
    var chrome by remember { mutableStateOf(true) }
    var bars by remember { mutableStateOf(false) }
    var fill by remember { mutableStateOf(false) }
    var scrubbing by remember { mutableStateOf(false) }
    var speedOpen by remember { mutableStateOf(false) }
    var touch by remember { mutableLongStateOf(0L) }
    var flash by remember { mutableStateOf<Pair<Int, Long>?>(null) }   // −1 / +1 side, and when
    var dragY by remember { mutableFloatStateOf(0f) }
    var closing by remember { mutableStateOf(false) }
    // Opaque from the first frame (a video viewer, not a photo lightbox): a fade-in let the chat show through while the window rotated.
    val enter = remember { Animatable(1f) }
    fun close() { if (closing) return; closing = true; scope.launch { if (!reduce) enter.animateTo(0f, tween(Cl.Timings.modalExit.toInt())); onClose() } }
    fun poke() { touch = System.nanoTime(); chrome = true }

    // Landscape video → landscape (sensor decides which way up); portrait stays portrait. Restored on exit.
    val activity = remember(context) { context.activity() }
    val landscape = (ui.size?.let { it.width * it.pixelWidthHeightRatio >= it.height } ?: facts?.landscape) ?: false
    DisposableEffect(activity, landscape) {
        val token = Any()
        chat.cipherline.nativeapp.design.OrientationLock.hold(activity, token, if (landscape) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_PORTRAIT)
        onDispose { chat.cipherline.nativeapp.design.OrientationLock.release(activity, token) }
    }
    // The app going to the background pauses fullscreen playback too (the row's own observer may be gone with the row).
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle) {
        val o = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_STOP) ui.player.pause() }
        lifecycle.addObserver(o); onDispose { lifecycle.removeObserver(o) }
    }
    // Keep the screen on only while it is actually playing.
    val view0 = LocalView.current
    DisposableEffect(ui.playing) { val v = view0; v.keepScreenOn = ui.playing; chat.cipherline.nativeapp.core.ClLog.i("VideoSession", "keepScreenOn=${ui.playing}"); onDispose { v.keepScreenOn = false; chat.cipherline.nativeapp.core.ClLog.i("VideoSession", "keepScreenOn=false (released)") } }
    // Controls leave after ~3 s of uninterrupted playback.
    LaunchedEffect(touch, chrome, ui.playing, scrubbing, speedOpen) {
        if (chrome && ui.playing && !scrubbing && !speedOpen) { delay(3000); chrome = false; bars = false }
    }
    WhileStarted(ui) { while (true) { ui.poll(); delay(if (ui.playing) 200 else 500) } }
    LaunchedEffect(flash) { if (flash != null) { delay(650); flash = null } }

    Dialog(onDismissRequest = { close() }, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        val view = LocalView.current
        val window = (view.parent as? DialogWindowProvider)?.window
        DisposableEffect(window, bars) {
            if (window != null) {
                window.setDimAmount(0f)
                // An opaque window: until the first frame reaches this window's own texture the chat must not show through.
                window.setBackgroundDrawable(android.graphics.drawable.ColorDrawable(android.graphics.Color.BLACK))
                WindowCompat.setDecorFitsSystemWindows(window, false)
                val c = WindowInsetsControllerCompat(window, view)
                c.isAppearanceLightStatusBars = false; c.isAppearanceLightNavigationBars = false
                c.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                if (bars) c.show(WindowInsetsCompat.Type.systemBars()) else c.hide(WindowInsetsCompat.Type.systemBars())
            }
            onDispose {}
        }
        val slop = LocalViewConfiguration.current.touchSlop
        val progress = (abs(dragY) / 600f).coerceIn(0f, 1f)
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val wPx = constraints.maxWidth.toFloat()
            Box(Modifier.fillMaxSize().graphicsLayer { alpha = enter.value.coerceIn(0f, 1f) * (1f - 0.7f * progress) }.background(Color.Black))
            // The picture and its gestures.
            Box(
                Modifier.fillMaxSize()
                    .pointerInput(Unit) {
                        detectTapGestures(
                            onTap = { if (chrome) { chrome = false; bars = false } else { chrome = true; bars = true; touch = System.nanoTime() } },
                            onDoubleTap = { p ->
                                when {
                                    p.x < wPx * 0.4f -> { ui.seekBy(-10_000); flash = -1 to System.nanoTime() }
                                    p.x > wPx * 0.6f -> { ui.seekBy(10_000); flash = 1 to System.nanoTime() }
                                    else -> ui.toggle()
                                }
                                poke()
                            },
                        )
                    }
                    .pointerInput(Unit) {
                        awaitEachGesture {
                            awaitFirstDown(requireUnconsumed = false)
                            var tx = 0f; var ty = 0f; var dragging = false; var multi = false; var zoom = 1f
                            val startFill = fill
                            while (true) {
                                val ev = awaitPointerEvent()
                                val down = ev.changes.count { it.pressed }
                                if (down == 0) break
                                if (down >= 2) { multi = true; zoom *= ev.calculateZoom(); ev.changes.forEach { it.consume() } }
                                else if (!multi) {
                                    val d = ev.changes.first { it.pressed }.positionChange()
                                    tx += d.x; ty += d.y
                                    if (!dragging && abs(ty) > slop && abs(ty) > abs(tx) && VideoRules.canStartDismiss(startFill, multi, scrubbing)) dragging = true
                                    if (dragging) { dragY += d.y; ev.changes.forEach { it.consume() } }
                                }
                            }
                            if (multi) fill = VideoRules.fillAfterPinch(zoom, fill)
                            if (dragY != 0f) {
                                if (VideoRules.closeOnRelease(dragY, cancelled = multi)) close()
                                else if (reduce) dragY = 0f
                                else { val from = dragY; scope.launch { androidx.compose.animation.core.animate(from, 0f, animationSpec = tween(180)) { v, _ -> dragY = v } } }
                            }
                        }
                    },
            ) {
                AndroidView(
                    // An opaque black view behind the texture: until the first frame lands on THIS surface the texture is transparent,
                    // and the chat showed through the viewer for a couple of seconds on a slow device.
                    factory = { newPlayerView(it).also { v -> v.setBackgroundColor(android.graphics.Color.BLACK); v.player = ui.player } },
                    update = { v -> if (v.player !== ui.player) v.player = ui.player; v.resizeMode = if (fill) AspectRatioFrameLayout.RESIZE_MODE_ZOOM else AspectRatioFrameLayout.RESIZE_MODE_FIT },
                    onRelease = { v -> v.player = null },
                    modifier = Modifier.fillMaxSize().graphicsLayer {
                        translationY = dragY
                        val s = 1f - 0.15f * progress
                        scaleX = s; scaleY = s
                        alpha = enter.value.coerceIn(0f, 1f)
                    },
                )
            }
            if (ui.state == Player.STATE_BUFFERING && ui.error == null) Box(Modifier.align(Alignment.Center)) { Spinner() }
            ui.error?.let { Box(Modifier.align(Alignment.Center).padding(24.dp)) { VideoError(onRetry = { ui.player.prepare(); ui.error = null; ui.player.play() }, onSave = onSave) } }
            // ±10 s feedback.
            flash?.let { (side, _) ->
                Box(Modifier.align(if (side < 0) Alignment.CenterStart else Alignment.CenterEnd).padding(horizontal = 48.dp)) {
                    ClText(if (side < 0) "−10 s" else "+10 s", Cl.Roles.rowTitle, color = Color.White,
                        modifier = Modifier.background(Color.Black.copy(alpha = 0.55f), RoundedCornerShape(20.dp)).padding(horizontal = 14.dp, vertical = 8.dp))
                }
            }
            val insets = WindowInsets.systemBarsIgnoringVisibility.union(WindowInsets.displayCutout)
            if (chrome && !closing) {
                // Top: close, name, save / share.
                Row(
                    Modifier.fillMaxWidth().align(Alignment.TopCenter)
                        .graphicsLayer { alpha = enter.value.coerceIn(0f, 1f) * (1f - progress) }
                        .background(Brush.verticalGradient(listOf(Color.Black.copy(alpha = 0.7f), Color.Transparent)))
                        .windowInsetsPadding(insets.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
                        .padding(start = 8.dp, end = 8.dp, top = 4.dp, bottom = 16.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    ClButton(null, { close() }, variant = ClButtonVariant.Ghost, icon = ClIcons.Close, iconOnly = true, contentDescription = "Close")
                    Box(Modifier.weight(1f).padding(horizontal = 4.dp)) { ClText(title, Cl.Roles.rowTitle, color = Color.White, maxLines = 1) }
                    ClButton(null, onSave, variant = ClButtonVariant.Ghost, icon = ClIcons.Download, iconOnly = true, contentDescription = "Save video")
                    ClButton(null, { shareVideo(context, scope, bytes, title, mime) }, variant = ClButtonVariant.Ghost, icon = ClIcons.Share, iconOnly = true, contentDescription = "Share video")
                }
                // Centre: big play / pause.
                Box(
                    Modifier.align(Alignment.Center).size(64.dp).background(Color.Black.copy(alpha = 0.5f), CircleShape)
                        .clickable { ui.toggle(); poke() }.semantics { contentDescription = if (ui.playing) "Pause" else if (ui.ended) "Replay" else "Play" },
                    contentAlignment = Alignment.Center,
                ) { ClIcon(if (ui.ended) ClIcons.Refresh else if (ui.playing) ClIcons.Pause else ClIcons.Play, 30.dp, Color.White) }
                // Bottom: scrubber with buffered range, elapsed / total, mute, speed.
                Column(
                    Modifier.fillMaxWidth().align(Alignment.BottomCenter)
                        .graphicsLayer { alpha = enter.value.coerceIn(0f, 1f) * (1f - progress) }
                        .background(Brush.verticalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = 0.75f))))
                        .windowInsetsPadding(insets.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal))
                        .padding(horizontal = 12.dp).padding(top = 24.dp, bottom = 8.dp),
                ) {
                    if (speedOpen) Row(Modifier.align(Alignment.End).padding(bottom = 6.dp).background(Color.Black.copy(alpha = 0.8f), RoundedCornerShape(20.dp)).padding(4.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                        for (s in SPEEDS) {
                            val on = ui.speed == s
                            ClText(speedLabel(s), Cl.Roles.caption, color = if (on) Cl.Colors.onLume else Color.White,
                                modifier = Modifier.clip(RoundedCornerShape(16.dp)).background(if (on) Cl.Colors.lume else Color.Transparent).clickable { ui.player.setPlaybackSpeed(s); speedOpen = false; poke() }
                                    .semantics { contentDescription = "Speed ${speedLabel(s)}" }.padding(horizontal = 10.dp, vertical = 8.dp))
                        }
                    }
                    Scrubber(ui.posMs, ui.durMs, ui.bufMs, Modifier.fillMaxWidth().height(36.dp),
                        onSeekStart = { scrubbing = true }, onSeek = { ui.player.seekTo(it); ui.posMs = it; touch = System.nanoTime() }, onSeekEnd = { scrubbing = false; poke() })
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        ClText("${clockMs(ui.posMs)} / ${clockMs(ui.durMs)}", Cl.Roles.monoSm, color = Color.White, modifier = Modifier.weight(1f))
                        ClText(speedLabel(ui.speed), Cl.Roles.caption, color = Color.White,
                            modifier = Modifier.clip(RoundedCornerShape(16.dp)).clickable { speedOpen = !speedOpen; poke() }.semantics { contentDescription = "Playback speed" }.padding(horizontal = 12.dp, vertical = 10.dp))
                        BarButton(if (ui.volume > 0f) ClIcons.Volume else ClIcons.VolumeOff, if (ui.volume > 0f) "Mute" else "Unmute", 44.dp) { ui.player.volume = if (ui.volume > 0f) 0f else 1f; poke() }
                    }
                }
            }
        }
    }
}

/** Shares the video the viewer is already holding in memory (no second decrypt: a 98 MB file does not fit twice in the heap). The copy lives in cache/shared/out/<uuid>/ (SharedCache) until the app returns to the foreground, goes to the background, or restarts. */
private fun shareVideo(context: Context, scope: kotlinx.coroutines.CoroutineScope, bytes: ByteArray, filename: String, mime: String) {
    scope.launch {
        runCatching {
            val uri = withContext(Dispatchers.IO) { shareUri(context, filename, bytes) }
            val send = android.content.Intent(android.content.Intent.ACTION_SEND).setType(mime.ifBlank { "video/*" })
                .putExtra(android.content.Intent.EXTRA_STREAM, uri).addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
            context.startActivity(android.content.Intent.createChooser(send, null))
        }.onFailure { chat.cipherline.nativeapp.core.ClLog.w("VideoSession", "share failed: ${it.javaClass.simpleName}"); android.widget.Toast.makeText(context, "Couldn’t share the video.", android.widget.Toast.LENGTH_SHORT).show() }
    }
}
