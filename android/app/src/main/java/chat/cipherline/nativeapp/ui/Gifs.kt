package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.bright
import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.os.Build
import android.widget.ImageView
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.KlipyGifFfi
import uniffi.cl_ffi.KlipyItemFfi
import uniffi.cl_ffi.KlipyMediaFfi

/**
 * Picker timing trace (logcat tag GifPerf): composition of the GIF tab → the first [TILES] preview
 * tiles decoded and ready to paint. Cheap enough to leave on; it logs nothing but durations.
 */
object GifPerf {
    private const val TILES = 4   // the first screen of the picker shows 4 tiles on a 540x1200 phone
    private var t0 = 0L
    private val seen = HashSet<String>()
    private var reported = true
    fun open() { t0 = android.os.SystemClock.elapsedRealtime(); seen.clear(); reported = false; chat.cipherline.nativeapp.core.ClLog.i("GifPerf", "open requests=${runCatching { Core.engine.klipyRequestsMade() }.getOrDefault(-1)}") }
    fun marks(what: String) { if (!reported) chat.cipherline.nativeapp.core.ClLog.i("GifPerf", "$what +${android.os.SystemClock.elapsedRealtime() - t0}ms") }
    fun tile(url: String) {
        if (reported) return
        if (seen.add(url) && seen.size == TILES) { reported = true; chat.cipherline.nativeapp.core.ClLog.i("GifPerf", "first$TILES +${android.os.SystemClock.elapsedRealtime() - t0}ms requests=${runCatching { Core.engine.klipyRequestsMade() }.getOrDefault(-1)}") }
    }
}

/** GIFs play by themselves (Settings → Accessibility → Animated images = Play automatically, or the legacy switch until chosen). */
fun autoplayGifs(): Boolean = chat.cipherline.nativeapp.design.A11y.imageMode("gif") == "always"

/** gif-freeze: the small "GIF" tag on a GIF that is not moving (over the animation budget, or waiting for a free playing slot). */
@Composable
internal fun GifTag(modifier: Modifier = Modifier) {
    androidx.compose.material3.Text("GIF", modifier.clip(RoundedCornerShape(5.dp)).background(Color(0x99000000)).padding(horizontal = 5.dp, vertical = 2.dp), color = Color.White, style = Cl.Roles.badge, maxLines = 1)
}

/**
 * Holds one of the app-wide "moving GIF" slots ([chat.cipherline.nativeapp.core.AnimationGuard.MAX_PLAYING] at once across the chat) while [want];
 * returns whether this view may move. A tap ([force]) always plays. The rest keep their still + the "GIF" tag until another scrolls away.
 */
@Composable
internal fun rememberPlayingSlot(want: Boolean, force: Boolean = false): Boolean {
    var granted by remember { mutableStateOf(false) }
    androidx.compose.runtime.DisposableEffect(want, force) {
        var held = false
        if (want) { held = chat.cipherline.nativeapp.core.AnimationGuard.tryAcquirePlaying(force); granted = held }
        onDispose { if (held) chat.cipherline.nativeapp.core.AnimationGuard.releasePlaying(); granted = false }
    }
    return granted
}

/** At most two animation decodes at once, off the main thread (a thread full of GIFs must not start twenty together). */
@OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
internal val gifDecodeDispatcher = Dispatchers.Default.limitedParallelism(2)

/**
 * An animated GIF / WebP from bytes (`fit` = show the whole picture, letterboxed, instead of filling the box: stickers are never cropped); frozen on its first frame when `play` is false. With
 * `respectAutoplay` the Appearance toggle applies too (desktop GifPlayer): off = frozen until
 * tapped, a play badge (`badge`) marks it.
 *
 * gif-freeze: the header plan ([chat.cipherline.nativeapp.core.AnimationGuard]) decides on a worker thread whether the file may move at all (canvas, frames, bytes, work); the
 * frames are decoded only for a view that is TO MOVE (setting, foreground, a free slot when [limitPlaying]) and at the size it is drawn; the still is bounded to 1024 px.
 */
@Composable
fun AnimatedBytes(bytes: ByteArray, description: String, modifier: Modifier = Modifier, play: Boolean = true, respectAutoplay: Boolean = false, badge: Boolean = false, category: String = "gif", onReady: (() -> Unit)? = null, preStill: android.graphics.Bitmap? = null, onStill: ((android.graphics.Bitmap) -> Unit)? = null, fit: Boolean = false, limitPlaying: Boolean = false) {
    var drawable by remember(bytes) { mutableStateOf<android.graphics.drawable.Drawable?>(null) }
    var still by remember(bytes) { mutableStateOf<android.graphics.Bitmap?>(preStill) }
    var verdict by remember(bytes) { mutableStateOf<chat.cipherline.nativeapp.core.AnimationGuard.Verdict?>(null) }
    var size by remember(bytes) { mutableStateOf(androidx.compose.ui.unit.IntSize.Zero) }
    // Accessibility → Animated images (desktop useImageMode): "Only when tapped" / "Never" keep the first frame until tapped.
    val auto = !respectAutoplay || chat.cipherline.nativeapp.design.A11y.imageMode(category) == "always"
    var tapped by remember(bytes) { mutableStateOf(false) }
    val ambient = chat.cipherline.nativeapp.design.rememberAmbientActive()
    val canMove = verdict?.plan == chat.cipherline.nativeapp.core.AnimationGuard.Plan.ANIMATE
    val want = play && (auto || tapped) && canMove && ambient
    val granted = rememberPlayingSlot(want && limitPlaying, tapped)
    val running = want && (!limitPlaying || granted)
    LaunchedEffect(bytes) {
        withContext(gifDecodeDispatcher) {
            val v = chat.cipherline.nativeapp.core.AnimationGuard.plan(bytes)
            verdict = v
            // A refused canvas is not even decoded for its first frame (the decoder would buffer the whole canvas).
            if (still == null && v.plan != chat.cipherline.nativeapp.core.AnimationGuard.Plan.REFUSE) { still = chat.cipherline.nativeapp.core.ImageGuard.decode(bytes, 1024); still?.let { onStill?.invoke(it) } }
        }
        onReady?.invoke()
    }
    LaunchedEffect(bytes, running, size) {
        if (!running || size.width <= 0) { drawable = null; return@LaunchedEffect }
        // P-04: never decoded at the file's declared size: AnimatedMedia caps it (plan + sane() + the DRAWN size as the target).
        drawable = withContext(gifDecodeDispatcher) { chat.cipherline.nativeapp.design.AnimatedMedia.decode(bytes, size.width, size.height) }
    }
    val paused = !running && play && !auto && badge && canMove
    Box(modifier.semantics { contentDescription = description }.onSizeChanged { size = it }.then(if (paused) Modifier.clickable(onClickLabel = "Play GIF") { tapped = true } else Modifier), contentAlignment = Alignment.Center) {
        val d = drawable
        if (d != null && running) AndroidView(
            factory = { ImageView(it).apply { scaleType = if (fit) ImageView.ScaleType.FIT_CENTER else ImageView.ScaleType.CENTER_CROP } },
            update = { v -> v.setImageDrawable(d); if (Build.VERSION.SDK_INT >= 28 && d is AnimatedImageDrawable) d.start() },
            modifier = Modifier.fillMaxSize(),
        ) else still?.let { Image(it.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = if (fit) ContentScale.Fit else ContentScale.Crop) }
        if (paused) PlayBadge()
        val v = verdict
        val over = v != null && (v.plan == chat.cipherline.nativeapp.core.AnimationGuard.Plan.STILL || v.plan == chat.cipherline.nativeapp.core.AnimationGuard.Plan.REFUSE)
        if (over && still == null && size.width > 80) ClText("Couldn’t show this GIF", Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.padding(8.dp))
        if (size.width > 60 && (over || (limitPlaying && want && !granted))) GifTag(Modifier.align(Alignment.BottomStart).padding(6.dp))
    }
}

/**
 * Display-only pool of the KLIPY media the picker / chat just showed: the encoded bytes AND the decoded first
 * frame, so reopening the picker or scrolling back paints from memory with no FFI hop and no re-decode.
 * Memory only (KLIPY forbids storing their files); bounded by bytes (24 MiB, least-recently-used first);
 * emptied when GIF search is off.
 */
object KlipyPool {
    class Entry(val bytes: ByteArray, var still: android.graphics.Bitmap?)
    private val cache = object : android.util.LruCache<String, Entry>(chat.cipherline.nativeapp.core.DeviceClass.cacheBytes(24 * 1024 * 1024)) {
        override fun sizeOf(key: String, value: Entry) = value.bytes.size + (value.still?.byteCount ?: 0)
    }
    @Synchronized fun get(url: String): Entry? = cache.get(url)
    @Synchronized fun put(url: String, bytes: ByteArray): Entry = Entry(bytes, null).also { cache.put(url, it) }
    @Synchronized fun setStill(url: String, bmp: android.graphics.Bitmap) { cache.get(url)?.let { it.still = bmp; cache.put(url, it) } }   // re-put: the size changed
    @Synchronized fun clear() = cache.evictAll()
}

/** A KLIPY media tile: loads from KLIPY (only when allowed), animated unless reduced motion. */
@Composable
fun KlipyMediaView(media: KlipyMediaFfi, description: String, modifier: Modifier, force: Boolean = false, inMessage: Boolean = false, onFailed: (() -> Unit)? = null) {
    // Pool first (only while allowed: opted in, or this one tapped); a hit needs no request and no decode.
    val allowed = force || Core.engine.klipyEnabled()
    val pooled = remember(media.url, force) { if (allowed) KlipyPool.get(media.url) else null }
    var bytes by remember(media.url, force) { mutableStateOf(pooled?.bytes) }
    var failed by remember(media.url, force) { mutableStateOf(false) }
    LaunchedEffect(media.url, force) {
        if (bytes != null) return@LaunchedEffect
        runCatching { Core.engine.klipyMedia(media.url, force) }
            .onSuccess { KlipyPool.put(media.url, it); bytes = it }
            .onFailure { failed = true; onFailed?.invoke() }
    }
    Box(modifier.background(Cl.Colors.bright.copy(alpha = 0.04f)), contentAlignment = Alignment.Center) {
        val b = bytes
        when {
            b != null -> AnimatedBytes(b, description, Modifier.fillMaxSize(), play = inMessage || !LocalReduceMotion.current, respectAutoplay = inMessage, badge = inMessage, onReady = if (inMessage) null else { { GifPerf.tile(media.url) } },
                preStill = pooled?.still, onStill = { KlipyPool.setStill(media.url, it) }, limitPlaying = inMessage)
            failed -> ClText("Couldn’t load this GIF from KLIPY.", Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.padding(8.dp))
        }
    }
}

/**
 * The GIF tab of the media picker — desktop GifPicker: Saved (your saved GIFs) and KLIPY
 * (opt-in notice, "Search KLIPY", trending / search in pages of 24, star to save,
 * "Powered by KLIPY"). `onSend(gif)`.
 */
@OptIn(FlowPreview::class)
@Composable
fun GifTab(onSend: (KlipyGifFfi) -> Unit, onSendFile: ((ByteArray, String, String) -> Unit)? = null) {
    val engine = Core.engine
    remember { GifPerf.open() }
    var enabled by remember { mutableStateOf(engine.klipyEnabled()) }
    var tab by remember { mutableStateOf(if (engine.klipyEnabled() || !engine.klipyNoticeDismissed()) "klipy" else "saved") }
    var saved by remember { mutableStateOf(engine.savedGifs()) }
    // Saved GIF FILES (desktop's local favorites; synced in the gif_library slot).
    var files by remember { mutableStateOf(engine.savedGifFiles()) }
    var importing by remember { mutableStateOf(false) }
    var savedNotice by remember { mutableStateOf<String?>(null) }
    val context = androidx.compose.ui.platform.LocalContext.current
    // Desktop GifPicker `useEffect(() => syncNow())`: opening the picker pulls the GIF library slot.
    LaunchedEffect(Unit) { ownSyncSurface("gifs") }
    LaunchedEffect(Unit) {
        Core.events.collect { e ->
            if (e is uniffi.cl_ffi.EngineEventFfi.OwnDataChanged && e.slot == "gif_library") { files = engine.savedGifFiles(); saved = engine.savedGifs() }
        }
    }
    var query by remember { mutableStateOf("") }
    // A page the core already holds (the picker's pre-warm, or the last visit) is on screen in the FIRST frame.
    val seed = remember { if (enabled && engine.klipyAvailable()) runCatching { engine.klipyPeek("", 1u) }.getOrNull() else null }
    val results = remember { mutableStateListOf<KlipyItemFfi>().also { l -> seed?.let { l.addAll(it.items) } } }
    var page by remember { mutableStateOf(1u) }
    var hasNext by remember { mutableStateOf(seed?.hasNext ?: false) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val grid = rememberLazyGridState()

    suspend fun load(q: String, p: UInt) {
        if (p == 1u) engine.klipyPeek(q, 1u)?.let { c ->
            // Cached page (a recent query, or trending): shown at once; a fresh one needs no request at all.
            if (results.map { it.gif.slug } != c.items.map { it.gif.slug }) { results.clear(); results.addAll(c.items) }
            hasNext = c.hasNext; page = 1u; error = null
            GifPerf.marks("cached page painted")
            if (c.fresh) { loading = false; return }
        }
        loading = true; error = null
        try {
            runCatching { engine.klipySearch(q, p) }
                .onSuccess { r ->
                    // Same page as the cached one → leave the grid alone (no flicker); otherwise replace / append.
                    if (p == 1u) { if (results.map { it.gif.slug } != r.items.map { it.gif.slug }) { results.clear(); results.addAll(r.items) } } else results.addAll(r.items)
                    hasNext = r.hasNext; page = p
                    GifPerf.marks("page ready")
                }
                .onFailure { if (it is kotlinx.coroutines.CancellationException) throw it; error = it.message?.removePrefix("Failed: ") ?: "Couldn't reach KLIPY." }
        } finally { loading = false }
    }
    // Opening (or opting in) loads page 1 at once; only a TYPED query is debounced 400 ms (desktop) — the old
    // debounce also delayed the very first trending request by 400 ms. A newer query cancels the older one.
    LaunchedEffect(enabled, tab) {
        if (!(enabled && tab == "klipy" && engine.klipyAvailable())) { if (!enabled) KlipyPool.clear(); return@LaunchedEffect }
        snapshotFlow { query }.distinctUntilChanged().collectLatest { q -> if (q.isNotBlank()) kotlinx.coroutines.delay(400); load(q, 1u) }
    }
    // More on reaching the end.
    LaunchedEffect(grid, tab) {
        snapshotFlow { grid.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 }.collect { last ->
            if (tab == "klipy" && hasNext && !loading && last >= results.size - 4) load(query, page + 1u)
        }
    }
    fun toggleSave(g: KlipyGifFfi, now: Boolean) {
        runCatching { engine.setGifSaved(g, now) }
        saved = engine.savedGifs()
        val i = results.indexOfFirst { it.gif.slug == g.slug }
        if (i >= 0) results[i] = results[i].copy(saved = now)
    }

    // Desktop "Add GIF" (GIF images).
    val importer = androidx.activity.compose.rememberLauncherForActivityResult(androidx.activity.result.contract.ActivityResultContracts.GetContent()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            importing = true; savedNotice = null
            runCatching {
                val (bytes, label) = withContext(Dispatchers.IO) {
                    val b = context.contentResolver.openInputStream(uri)!!.use { it.readBytes() }
                    val name = context.contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                        if (c.moveToFirst()) c.getString(0) else null
                    }
                    b to (name ?: "animation.gif")
                }
                withContext(Dispatchers.IO) { engine.addSavedGifFile(bytes, label) }
            }.onSuccess { files = engine.savedGifFiles() }.onFailure { savedNotice = it.message?.removePrefix("Failed: ") ?: "Could not add that GIF." }
            importing = false
        }
    }
    fun sendFile(f: uniffi.cl_ffi.SavedGifFileFfi) {
        val send = onSendFile ?: return
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { engine.savedGifBytes(f.id) } }
                .onSuccess { send(it.bytes, f.label ?: (if (f.mime == "image/gif") "animation.gif" else "image." + f.mime.substringAfter('/')), f.mime) }
                .onFailure { savedNotice = "Could not load that GIF. It may be missing or corrupted." }
        }
    }

    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            for ((id, label) in listOf("saved" to "Saved", "klipy" to "KLIPY")) {
                val on = tab == id
                Box(Modifier.background(if (on) Cl.Colors.lume.copy(alpha = 0.14f) else Cl.Colors.surface, RoundedCornerShape(999.dp))
                    .border(1.dp, if (on) Cl.Colors.lume.copy(alpha = 0.35f) else Cl.Colors.border, RoundedCornerShape(999.dp))
                    .semantics { contentDescription = "$label GIFs" }
                    .clickable { tab = id }.padding(horizontal = 14.dp, vertical = 6.dp)) { ClText(label, Cl.Roles.caption, if (on) ClTone.Accent else ClTone.Secondary) }
            }
            if (tab == "saved" && onSendFile != null) {
                androidx.compose.foundation.layout.Spacer(Modifier.weight(1f))
                Box(Modifier.size(32.dp).clip(CircleShape).background(Cl.Colors.surface).border(1.dp, Cl.Colors.border, CircleShape)
                    .semantics { contentDescription = "Add GIF from file" }
                    .clickable(enabled = !importing) { importer.launch("image/gif") }, contentAlignment = Alignment.Center) {
                    ClIcon(ClIcons.Plus, 15.dp, if (importing) Cl.Colors.faint else Cl.Colors.muted)
                }
            }
        }
        savedNotice?.takeIf { tab == "saved" }?.let { ClText(it, Cl.Roles.caption, ClTone.Careful, modifier = Modifier.padding(horizontal = 16.dp)) }
        when {
            tab == "saved" -> {
                val shownFiles = if (onSendFile != null) files else emptyList()
                if (saved.isEmpty() && shownFiles.isEmpty()) Message("🎞️",
                    if (onSendFile != null) "No favorite GIFs yet. Tap + to add a GIF from your device${if (engine.klipyAvailable()) ", or favorite one from KLIPY" else ""}."
                    else "No favorite GIFs yet. Star one on the KLIPY tab to keep it here.")
                else LazyVerticalGrid(GridCells.Fixed(2), modifier = Modifier.weight(1f).padding(horizontal = 8.dp)) {
                    items(shownFiles, key = { "file:" + it.id }) { f ->
                        SavedFileTile(f, onSend = { sendFile(f) }, onRemove = { runCatching { engine.removeSavedGif(f.id) }; files = engine.savedGifFiles() })
                    }
                    items(saved, key = { it.slug }) { g -> SavedTile(g, enabled, onSend = { onSend(g) }, onUnsave = { toggleSave(g, false) }) }
                }
            }
            !engine.klipyAvailable() -> Message("🎞️", uniffi.cl_ffi.klipyUnavailableText())
            !enabled -> Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                ClText(uniffi.cl_ffi.klipyNoticeText(), Cl.Roles.body, ClTone.Secondary)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Turn on", { engine.setKlipyEnabled(true); engine.dismissKlipyNotice(); enabled = true }, size = ClButtonSize.Sm)
                    ClButton("Not now", { engine.dismissKlipyNotice(); tab = "saved" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
            }
            else -> {
                val shape = RoundedCornerShape(12.dp)
                Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp).background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.Search, 16.dp, Cl.Colors.muted)
                    Box(Modifier.weight(1f)) {
                        // KLIPY requires this placeholder.
                        if (query.isEmpty()) ClText("Search KLIPY", Cl.Roles.body, ClTone.Tertiary)
                        BasicTextField(query, { query = it }, singleLine = true, textStyle = Cl.Roles.body.copy(color = Cl.Colors.text), cursorBrush = SolidColor(Cl.Colors.lume),
                            modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Search KLIPY" })
                    }
                }
                error?.let { e -> Row(Modifier.padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                    ClText(e, Cl.Roles.caption, ClTone.Careful, modifier = Modifier.weight(1f))
                    ClButton("Retry", { scope.launch { load(query, 1u) } }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
                } }
                LazyVerticalGrid(GridCells.Fixed(2), state = grid, modifier = Modifier.weight(1f).padding(horizontal = 8.dp)) {
                    items(results, key = { it.gif.slug }) { it -> KlipyTile(it, onSend = { onSend(it.gif) }, onSave = { toggleSave(it.gif, !it.saved) }) }
                    // First page still on its way: placeholder tiles (the grid's real shape) so nothing jumps when it lands.
                    if (loading && results.isEmpty() && error == null) items(6) { i -> Box(Modifier.padding(3.dp).clip(RoundedCornerShape(8.dp)).aspectRatio(if (i % 3 == 0) 0.85f else 1.1f).background(Cl.Colors.bright.copy(alpha = 0.05f))) }
                    else if (loading) item(span = { GridItemSpan(2) }) { ClText("Loading GIFs…", Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.padding(12.dp)) }
                }
                ClText("Powered by KLIPY", Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(4.dp))
            }
        }
    }
}

@Composable
private fun Message(glyph: String, text: String) {
    Column(Modifier.fillMaxWidth().padding(28.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        ClText(glyph, Cl.Roles.title)
        ClText(text, Cl.Roles.body, ClTone.Tertiary, align = TextAlign.Center)
    }
}

@Composable
private fun KlipyTile(item: KlipyItemFfi, onSend: () -> Unit, onSave: () -> Unit) {
    val label = item.gif.title ?: "GIF"
    val ratio = (item.preview.width.toFloat() / item.preview.height.toFloat()).coerceIn(0.6f, 1.8f)
    Box(Modifier.padding(3.dp).clip(RoundedCornerShape(8.dp)).aspectRatio(ratio).clickable(onClick = onSend).semantics { contentDescription = "Send $label" }) {
        KlipyMediaView(item.preview, label, Modifier.fillMaxSize())
        StarButton(item.saved, onSave, Modifier.align(Alignment.TopEnd))
    }
}

@Composable
private fun SavedTile(g: KlipyGifFfi, enabled: Boolean, onSend: () -> Unit, onUnsave: () -> Unit) {
    val label = g.title ?: "GIF"
    val ratio = (g.media.width.toFloat() / g.media.height.toFloat()).coerceIn(0.6f, 1.8f)
    Box(Modifier.padding(3.dp).clip(RoundedCornerShape(8.dp)).aspectRatio(ratio).clickable(onClick = onSend).semantics { contentDescription = "Send $label" }) {
        // Not opted in: a still tile ("KLIPY" + title) — nothing is requested (contract §7).
        if (enabled) KlipyMediaView(g.media, label, Modifier.fillMaxSize())
        else Column(Modifier.fillMaxSize().background(Cl.Colors.surface).padding(10.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
            ClText("KLIPY", Cl.Roles.sectionLabel, ClTone.Tertiary); ClText(label, Cl.Roles.caption, ClTone.Secondary, maxLines = 2, align = TextAlign.Center)
        }
        StarButton(true, onUnsave, Modifier.align(Alignment.TopEnd))
    }
}

/** A saved GIF file (desktop SavedLocalThumb): decrypted on demand, animated unless reduced motion. */
@Composable
private fun SavedFileTile(f: uniffi.cl_ffi.SavedGifFileFfi, onSend: () -> Unit, onRemove: () -> Unit) {
    val label = f.label ?: "GIF"
    var bytes by remember(f.id) { mutableStateOf<ByteArray?>(null) }
    var failed by remember(f.id) { mutableStateOf(false) }
    LaunchedEffect(f.id) {
        runCatching { withContext(Dispatchers.IO) { Core.engine.savedGifBytes(f.id).bytes } }.onSuccess { bytes = it }.onFailure { failed = true }
    }
    Box(Modifier.padding(3.dp).clip(RoundedCornerShape(8.dp)).aspectRatio(1f).background(Cl.Colors.bright.copy(alpha = 0.04f))
        .clickable(onClick = onSend).semantics { contentDescription = "Send $label" }, contentAlignment = Alignment.Center) {
        val b = bytes
        when {
            b != null -> AnimatedBytes(b, label, Modifier.fillMaxSize(), play = !LocalReduceMotion.current)
            failed -> ClText("Couldn’t load this GIF.", Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.padding(8.dp))
        }
        StarButton(true, onRemove, Modifier.align(Alignment.TopEnd))
    }
}

@Composable
internal fun StarButton(saved: Boolean, onClick: () -> Unit, modifier: Modifier) {
    Box(modifier.padding(4.dp).size(30.dp).background(Color.Black.copy(alpha = 0.45f), CircleShape)
        .semantics { contentDescription = if (saved) "Remove from favorites" else "Add to favorites" }.clickable(onClick = onClick), contentAlignment = Alignment.Center) {
        ClIcon(ClIcons.Star, 15.dp, if (saved) Cl.Colors.glow else Color.White)
    }
}

/** Desktop's 300×300 box, keeping the aspect ratio, never upscaled. */
private fun gifBox(w: UInt, h: UInt): Pair<Dp, Dp> {
    val s = minOf(1f, 300f / w.toFloat(), 300f / h.toFloat())
    return (w.toFloat() * s).dp to (h.toFloat() * s).dp
}

/**
 * A `klipy_gif` message (contract §6): invalid → "This GIF couldn’t be shown." (nothing loads);
 * opted in → load; not opted in → "GIF from KLIPY — tap to load" + "Always load KLIPY GIFs".
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun KlipyGifMessage(gif: KlipyGifFfi?, onLongPress: () -> Unit) {
    if (gif == null) { ClText("This GIF couldn’t be shown.", Cl.Roles.body, ClTone.Tertiary); return }
    var enabled by remember { mutableStateOf(Core.engine.klipyEnabled()) }
    var tapped by remember(gif.slug) { mutableStateOf(false) }
    var retry by remember { mutableStateOf(0) }
    // A KLIPY LINK in a message's text (desktop KlipyLinkEmbed): a 240 × 110 tap card, and the GIF inside 300 × 300 at its own shape once
    // loaded; a `klipy_gif` message keeps the chat GIF box.
    val link = gif.slug == "link"
    val (w, h) = if (link) { val mw = gif.media.width.toFloat().coerceAtLeast(1f); val mh = gif.media.height.toFloat().coerceAtLeast(1f); val k = minOf(1f, 300f / mw, 300f / mh); (mw * k).dp to (mh * k).dp } else gifBox(gif.media.width, gif.media.height)
    if (!enabled && !tapped) {
        Column(Modifier.then(if (link) Modifier.size(240.dp, 110.dp) else Modifier.size(w, h)).clip(RoundedCornerShape(12.dp)).background(Cl.Colors.surface)
            .combinedClickable(onClick = { tapped = true }, onLongClick = onLongPress).padding(12.dp),
            verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
            ClText("GIF from KLIPY — tap to load", Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
            ClButton("Always load KLIPY GIFs", { Core.engine.setKlipyEnabled(true); enabled = true }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
        }
        return
    }
    var failed by remember(gif.slug, retry) { mutableStateOf(false) }
    var viewer by remember(gif.slug) { mutableStateOf(false) }
    // A stored `klipy_gif` can be favourited (desktop bookmark); a KLIPY link in text cannot.
    val favouritable = gif.slug != "link"
    var fav by remember(gif.slug) { mutableStateOf(favouritable && runCatching { Core.engine.isGifSaved(gif.slug) }.getOrDefault(false)) }
    Box(Modifier.size(w, h).clip(RoundedCornerShape(12.dp)).combinedClickable(onClick = { if (failed) retry++ else viewer = true }, onLongClick = onLongPress)) {
        androidx.compose.runtime.key(retry) {
            KlipyMediaView(gif.media, gif.title ?: "GIF", Modifier.fillMaxSize(), force = !enabled, inMessage = true) { failed = true }
        }
        if (favouritable && !failed) StarButton(fav, { fav = !fav; runCatching { Core.engine.setGifSaved(gif, fav) } }, Modifier.align(Alignment.TopEnd))
        if (failed) ClText("Retry", Cl.Roles.caption, ClTone.Accent, modifier = Modifier.align(Alignment.BottomCenter).padding(8.dp))
    }
    if (viewer) MediaLightbox(onClose = { viewer = false }, favourite = if (favouritable) fav else null, onFavourite = { fav = !fav; runCatching { Core.engine.setGifSaved(gif, fav) } }) {
        KlipyMediaView(gif.media, gif.title ?: "GIF", Modifier.fillMaxWidth(0.95f).aspectRatio(gif.media.width.toFloat() / gif.media.height.toFloat()).clip(RoundedCornerShape(10.dp)), force = !enabled, inMessage = false)
    }
}
