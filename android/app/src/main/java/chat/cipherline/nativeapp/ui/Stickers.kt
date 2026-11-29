package chat.cipherline.nativeapp.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.util.LruCache
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIconPath
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.SdCard
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.MyStickerFfi
import uniffi.cl_ffi.StickerFfi
import uniffi.cl_ffi.StickerTileFfi

/** A sticker glyph (a folded-corner square with a smile), drawn on the 24-unit grid like the other app icons. */
val StickerIcon = ClIconData(listOf(
    ClIconPath("M5 3L15.5 3L21 8.5L21 19C21 20.105 20.105 21 19 21L5 21C3.895 21 3 20.105 3 19L3 5C3 3.895 3.895 3 5 3Z", false, true),
    ClIconPath("M15 3L15 7C15 8.105 15.895 9 17 9L21 9", false, true),
    ClIconPath("M8 13L8.01 13M16 13L16.01 13", false, true),
    ClIconPath("M10 16C10 16 10.8 17 12 17C13.3 17 14 16 14 16", false, true),
))

/**
 * Stickers (desktop `components/stickers`, `utils/stickers`; spec docs/specs/stickers-mobile.md). The core owns the wire format, My
 * stickers, the server lists, the encrypted images and sending; this file draws images, the picker tab, the message, the viewer sheet, the
 * settings card and the server page, and shrinks pictures on the phone (fit inside 320 px, never cropped, never enlarged, under 512 KB).
 */
object Stickers {
    const val LIBRARY_MAX = 100
    const val MAX_BYTES = 512 * 1024
    const val FIT_PX = 320
    private const val INPUT_MAX_BYTES = 25 * 1024 * 1024

    /** Bumped when a sticker image may have arrived (re-resolve missing ones). */
    val version = mutableIntStateOf(0)
    /** Bumped when My stickers or a server's list changed (re-read the picker). */
    val listVersion = mutableIntStateOf(0)
    /** When the cross-server index was last read this session (0 = never). */
    @Volatile var allLoadedAt = 0L
    private val bytes = LruCache<String, ByteArray>(chat.cipherline.nativeapp.core.DeviceClass.cacheBytes(8 * 1024 * 1024))
    private var wired = false
    fun clear() { bytes.evictAll(); allLoadedAt = 0L; version.intValue++; listVersion.intValue++ }

    fun ensureWired() {
        if (wired) return
        wired = true
        CoroutineScope(SupervisorJob() + Dispatchers.Default).launch {
            Core.events.collect { e ->
                if (e is EngineEventFfi.OwnDataChanged) { listVersion.intValue++; version.intValue++ }
                else if (e is EngineEventFfi.MessagesChanged) version.intValue++
            }
        }
    }

    /**
     * Ids are content hashes / UUIDs and a sticker's image never changes under its id, so a cached image is never stale. A server sticker that
     * cannot load YET (offline, a blip, resume from sleep) is unknown, never "not available": it retries on the core's back-off (2s, 8s, 20s,
     * 60s, then every 120s) while it is on screen (the caller's coroutine is cancelled when it leaves). A personal one is on this phone or it is not.
     */
    suspend fun image(source: String, id: String, serverId: String?): ByteArray? {
        val key = "$source/$id"
        bytes.get(key)?.let { return it }
        var attempt = 0
        while (true) {
            val b = withContext(Dispatchers.IO) { runCatching { Core.engine.stickerImage(source, id, serverId) }.getOrNull() }?.bytes
            if (b != null) { bytes.put(key, b); return b }
            if (source == "personal") return null
            delay(Core.engine.emojiRetryDelayMs(attempt++.toUInt()).toLong())
        }
    }

    class Processed(val bytes: ByteArray, val animated: Boolean, val framesLost: Boolean)

    private fun animatedSource(b: ByteArray): Boolean {
        if (b.size > 6 && b[0] == 'G'.code.toByte() && b[1] == 'I'.code.toByte() && b[2] == 'F'.code.toByte()) {
            var ext = 0
            for (i in 0 until b.size - 1) if (b[i] == 0x21.toByte() && b[i + 1] == 0xF9.toByte()) { if (++ext > 1) return true }
            return false
        }
        return b.size > 20 && b[0] == 'R'.code.toByte() && b[8] == 'W'.code.toByte() && b[12] == 'V'.code.toByte() && b[13] == 'P'.code.toByte() &&
            b[14] == '8'.code.toByte() && b[15] == 'X'.code.toByte() && (b[20].toInt() and 0x02) != 0
    }

    /**
     * Shrink a picture to fit inside 320 px (aspect kept, never cropped, never enlarged), re-encoded as WebP (which drops all metadata) at
     * the best quality that stays under 512 KB. An animated GIF/WebP that already fits 512 KB is kept as it is (this phone has no
     * animation encoder); a bigger one keeps only its first frame.
     */
    fun process(context: Context, uri: Uri): Result<Processed> = runCatching {
        val src = context.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: error("Something went wrong processing that picture.")
        if (src.size > INPUT_MAX_BYTES) error("That file is bigger than 25 MB.")
        val animated = animatedSource(src)
        if (animated && src.size <= MAX_BYTES) return@runCatching Processed(src, true, false)
        val bmp = decodeFit(src) ?: error("Something went wrong processing that picture.")
        var best: ByteArray? = null
        for (q in intArrayOf(92, 82, 70, 55, 40)) {
            val out = java.io.ByteArrayOutputStream()
            @Suppress("DEPRECATION")
            bmp.compress(if (Build.VERSION.SDK_INT >= 30) Bitmap.CompressFormat.WEBP_LOSSY else Bitmap.CompressFormat.WEBP, q, out)
            val b = out.toByteArray()
            if (best == null || b.size < best.size) best = b
            if (b.size <= MAX_BYTES) return@runCatching Processed(b, false, animated)
        }
        error("That picture is too big to shrink into a sticker.")
    }

    private fun decodeFit(src: ByteArray): Bitmap? {
        if (Build.VERSION.SDK_INT >= 28) {
            runCatching {
                return ImageDecoder.decodeBitmap(ImageDecoder.createSource(java.nio.ByteBuffer.wrap(src))) { d, info, _ ->
                    val s = info.size
                    val scale = minOf(1f, FIT_PX.toFloat() / maxOf(s.width, s.height))
                    d.setTargetSize(maxOf(1, (s.width * scale).toInt()), maxOf(1, (s.height * scale).toInt()))
                    d.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                }
            }
        }
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(src, 0, src.size, bounds)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= FIT_PX) sample *= 2
        val b = BitmapFactory.decodeByteArray(src, 0, src.size, BitmapFactory.Options().apply { inSampleSize = sample }) ?: return null
        val scale = minOf(1f, FIT_PX.toFloat() / maxOf(b.width, b.height))
        return if (scale < 1f) Bitmap.createScaledBitmap(b, maxOf(1, (b.width * scale).toInt()), maxOf(1, (b.height * scale).toInt()), true) else b
    }

    fun suggestName(raw: String): String = PersonalEmojis.suggestName(raw).let { if (it.endsWith("_emoji")) it.removeSuffix("_emoji").ifEmpty { "sticker" }.let { s -> if (s.length < 2) "sticker" else s } else it }
}

/**
 * One sticker image (desktop `StickerImage`): a gentle pulse while it loads, the image when resolved, and a labelled dashed placeholder
 * when it is gone (deleted from its server, or never received on this device): never a broken image. Animated ones obey the
 * accessibility "Animated images" setting and reduced motion.
 */
@Composable
fun StickerImage(source: String, id: String, serverId: String?, name: String, modifier: Modifier = Modifier, glyph: Dp = 40.dp, tapToRetry: Boolean = true) {
    Stickers.ensureWired()
    // scroll-perf: once resolved it stops listening to the version (bumped by message events): no core call per arrival for every sticker on screen.
    val settled = remember(source, id) { booleanArrayOf(false) }
    val v = if (settled[0]) 0 else Stickers.version.intValue
    val state = remember(source, id, serverId, v) { runCatching { Core.engine.stickerState(source, id, serverId) }.getOrDefault("loading").also { if (it == "resolved") settled[0] = true } }
    // A reference seen before its server's list loaded: ask for the list (idempotent, cached, and quiet on a server without stickers).
    LaunchedEffect(serverId, state) { if (source == "server" && serverId != null && state == "loading") runCatching { withContext(Dispatchers.IO) { Core.engine.ensureServerStickers(serverId) } } }
    var retry by remember(source, id) { mutableIntStateOf(0) }
    var done by remember(source, id, retry) { mutableStateOf(false) }
    val img by produceState<ByteArray?>(null, source, id, serverId, state, retry) {
        value = if (state == "resolved") Stickers.image(source, id, serverId) else null
        done = true
    }
    val reduce = LocalReduceMotion.current
    Box(modifier, contentAlignment = Alignment.Center) {
        when {
            img != null -> AnimatedBytes(img!!, "Sticker: $name", Modifier.fillMaxSize(), play = !reduce, respectAutoplay = true, category = "sticker", fit = true)
            state == "unavailable" || (state == "resolved" && done && source == "personal") -> StickerMissing(name, glyph, Modifier.fillMaxSize().then(if (tapToRetry && state == "resolved") Modifier.clickable { retry++ } else Modifier))
            else -> {
                val pulse = chat.cipherline.nativeapp.design.rememberAmbientLoop(900, reverse = true, cycles = 6)
                Box(Modifier.fillMaxSize().graphicsAlpha(if (reduce) 0.6f else 0.4f + 0.5f * pulse.value).background(Cl.Colors.surface, RoundedCornerShape(14.dp)), contentAlignment = Alignment.Center) {
                    ClIcon(StickerIcon, glyph, Cl.Colors.faint)
                }
            }
        }
    }
}

private fun Modifier.graphicsAlpha(a: Float): Modifier = this.then(Modifier.graphicsLayer { alpha = a })

/** Desktop `StickerUnavailable`: a dashed box with the sticker's name. */
@Composable
fun StickerMissing(name: String, glyph: Dp, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(14.dp)
    Column(
        modifier.border(1.dp, Cl.Colors.border, shape).semantics { contentDescription = "Sticker \"$name\" is not available" }.padding(4.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
    ) {
        ClIcon(StickerIcon, glyph, Cl.Colors.faint)
        if (glyph >= 32.dp) ClText(name, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1, align = TextAlign.Center)
    }
}

/** A sticker message in the feed (desktop `StickerMessage`): the image at 160, no text and no card. Tap opens the sticker sheet. */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun StickerMessage(sticker: StickerFfi, onLongPress: () -> Unit, modifier: Modifier = Modifier) {
    var sheet by remember(sticker.id) { mutableStateOf(false) }
    StickerImage(
        sticker.source, sticker.id, sticker.serverId, sticker.name,
        modifier.size(160.dp).semantics { contentDescription = "Sticker: ${sticker.name}" }.combinedClickable(onClick = { sheet = true }, onLongClick = onLongPress),
        glyph = 48.dp, tapToRetry = false,
    )
    if (sheet) StickerSheet(sticker) { sheet = false }
}

/**
 * Tap on a sticker: a large preview, its name, and "Add to My stickers" (desktop's message-menu item, here on the sticker itself too).
 * A phone has no right-click, so the same action is reachable by tap and by the long-press menu.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun StickerSheet(sticker: StickerFfi, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var mine by remember(sticker.id) { mutableStateOf(runCatching { Core.engine.isMySticker(sticker.id) }.getOrDefault(false)) }
    var busy by remember { mutableStateOf(false) }
    var note by remember { mutableStateOf<String?>(null) }
    ClSheet(onDismiss = onDismiss) { closer ->
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 16.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
            StickerImage(sticker.source, sticker.id, sticker.serverId, sticker.name, Modifier.size(240.dp).semantics { contentDescription = "Sticker: ${sticker.name}" }, glyph = 64.dp)
            ClText(sticker.name, Cl.Roles.modalTitle, maxLines = 1)
            ClText(if (sticker.source == "server") "A server sticker" else "A sticker", Cl.Roles.caption, ClTone.Tertiary)
            note?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center) }
            // At a large font size the two buttons stack instead of squeezing a label.
            FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton(if (mine) "In My stickers" else "Add to My stickers", {
                    busy = true
                    scope.launch {
                        val r = withContext(Dispatchers.IO) { Core.engine.saveToMyStickers(sticker.source, sticker.id, sticker.serverId, sticker.name) }
                        note = r.message; if (r.saved) mine = true
                        android.widget.Toast.makeText(context, r.message, android.widget.Toast.LENGTH_SHORT).show()
                        busy = false
                    }
                }, enabled = !mine && !busy, loading = busy, icon = if (mine) null else ClIcons.Plus)
                ClButton("Close", { closer.act { } }, variant = ClButtonVariant.Ghost)
            }
        }
    }
}

// ── the picker tab ────────────────────────────────────────────────────────────────────────

/**
 * The sticker picker (desktop `StickerPicker`): Recent, this server, My stickers, then every other server you are in; search by name,
 * description or tag; "+ Add" puts a picture in My stickers; one tap sends. Loading, error with Retry, empty, and a quiet line
 * on a Cipherline server that has no server stickers yet (My stickers still work: they live on this phone).
 */
@Composable
fun StickersTab(serverId: String?, onPick: (StickerTileFfi) -> Unit) {
    Stickers.ensureWired()
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var query by remember { mutableStateOf("") }
    val lv = Stickers.listVersion.intValue
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val sections = remember(query, serverId, lv) { Core.engine.stickerSections(query, serverId) }
    val available = remember(lv, error, loading) { Core.engine.stickersAvailable() }
    val mineCount = remember(lv) { Core.engine.myStickers().size }
    fun load() {
        scope.launch {
            loading = true; error = null
            runCatching { withContext(Dispatchers.IO) { Core.engine.refreshAllStickers() } }
                .onSuccess { Stickers.allLoadedAt = System.currentTimeMillis() }.onFailure { error = it.say("Couldn't load server stickers.") }
            loading = false
        }
    }
    LaunchedEffect(Unit) { if (System.currentTimeMillis() - Stickers.allLoadedAt > 60_000) load() }
    var pickError by remember { mutableStateOf("") }
    var pending by remember { mutableStateOf<Uri?>(null) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        pickError = ""
        if (uri != null) PersonalEmojis.fileProblem(context, uri)?.let { pickError = it } ?: run { pending = uri }
    }
    val full = mineCount >= Stickers.LIBRARY_MAX
    fun addPicture() { if (full) android.widget.Toast.makeText(context, "My stickers is full (${Stickers.LIBRARY_MAX}). Remove one to add another.", android.widget.Toast.LENGTH_LONG).show() else picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val shape = RoundedCornerShape(12.dp)
            Row(Modifier.weight(1f).background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(horizontal = 12.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClIcon(ClIcons.Search, 16.dp, Cl.Colors.muted)
                Box(Modifier.weight(1f)) {
                    if (query.isEmpty()) ClText("Search stickers", Cl.Roles.body, ClTone.Tertiary)
                    BasicTextField(query, { query = it.take(64) }, singleLine = true, textStyle = Cl.Roles.body.copy(color = Cl.Colors.text), cursorBrush = SolidColor(Cl.Colors.lume),
                        modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Search stickers" })
                }
            }
            ClButton("Add", { addPicture() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Plus, contentDescription = "Add a sticker to My stickers")
        }
        if (pickError.isNotEmpty()) ClText(pickError, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
        LazyVerticalGrid(GridCells.Fixed(4), modifier = Modifier.weight(1f).padding(horizontal = 8.dp)) {
            for (sec in sections) {
                item(span = { GridItemSpan(4) }, key = "h" + sec.id) {
                    ClText(sec.title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 4.dp, top = 10.dp, bottom = 4.dp))
                }
                if (sec.tiles.isEmpty() && sec.empty != null) item(span = { GridItemSpan(4) }, key = "e" + sec.id) {
                    Column(Modifier.padding(horizontal = 8.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClText(sec.empty!!, Cl.Roles.caption, ClTone.Tertiary)
                        if (sec.id == "mine") ClButton("Add a sticker", { addPicture() }, size = ClButtonSize.Sm, icon = ClIcons.Plus)
                    }
                }
                items(sec.tiles, key = { sec.id + "/" + it.kind + it.id }) { t ->
                    Box(
                        Modifier.aspectRatio(1f).padding(3.dp).semantics { contentDescription = "Send sticker ${t.hint}" }.clickable { onPick(t) },
                        contentAlignment = Alignment.Center,
                    ) { StickerImage(t.kind, t.id, t.serverId, t.name, Modifier.fillMaxSize().padding(2.dp), glyph = 28.dp, tapToRetry = false) }
                }
            }
            if (loading && Stickers.allLoadedAt == 0L) item(span = { GridItemSpan(4) }, key = "loading") {
                ClText("Loading server stickers…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(12.dp))
            }
            error?.let { msg ->
                item(span = { GridItemSpan(4) }, key = "error") {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        ClText(msg, Cl.Roles.bodySm, ClTone.Careful)
                        ClButton("Retry", { load() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Refresh)
                    }
                }
            }
            if (!available && error == null) item(span = { GridItemSpan(4) }, key = "unavailable") {
                ClText(Core.engine.stickerUnavailableMessage(), Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(12.dp))
            }
            if (query.isNotBlank() && sections.isEmpty() && !loading) item(span = { GridItemSpan(4) }, key = "none") {
                ClText("No stickers match “${query.trim()}”.", Cl.Roles.body, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(24.dp))
            }
        }
    }
    pending?.let { uri -> AddStickerDialog(uri, onClose = { pending = null }) { pending = null } }
}

/** Desktop `AddStickerDialog`: preview, name, Add sticker. Shrunk to fit 320 px on this phone (never cropped). */
@Composable
fun AddStickerDialog(uri: Uri, onClose: () -> Unit, onAdded: (MyStickerFfi) -> Unit) {
    val context = LocalContext.current
    val library = remember { runCatching { Core.engine.myStickers() }.getOrDefault(emptyList()) }
    var name by remember { mutableStateOf(Stickers.suggestName(PersonalEmojis.displayName(context, uri))) }
    var result by remember { mutableStateOf<Result<Stickers.Processed>?>(null) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    LaunchedEffect(uri) { result = withContext(Dispatchers.Default) { Stickers.process(context, uri) } }
    val ready = result?.getOrNull()
    val nameProblem = when {
        !PersonalEmojis.isValidName(name) -> "Names are 2 to 32 characters: lowercase letters, numbers and underscores."
        library.any { it.name == name } -> "You already have a sticker with that name."
        else -> null
    }
    Dialog(onDismissRequest = { if (!saving) onClose() }) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText("Add a sticker", Cl.Roles.modalTitle)
            ClText("Shrunk to fit 320 px on this phone, nothing cropped. Metadata is removed.", Cl.Roles.bodySm, ClTone.Secondary)
            Box(Modifier.fillMaxWidth().height(160.dp).background(Cl.Colors.surface, RoundedCornerShape(14.dp)), contentAlignment = Alignment.Center) {
                if (ready != null) AnimatedBytes(ready.bytes, "Sticker preview", Modifier.size(144.dp), fit = true)
                else if (result == null) ClText("Working on it...", Cl.Roles.caption, ClTone.Tertiary)
            }
            result?.exceptionOrNull()?.let { ClText(it.message ?: "Something went wrong processing that picture.", Cl.Roles.bodySm, ClTone.Careful) }
            if (ready?.framesLost == true) ClText("This picture is animated, but this phone could not keep its frames, so only the first one was kept.", Cl.Roles.caption, ClTone.Tertiary)
            ClInput(name, { name = PersonalEmojis.sanitizeName(it); error = "" }, label = "Name", error = nameProblem ?: error.ifEmpty { null })
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", onClose, variant = ClButtonVariant.Ghost, enabled = !saving)
                ClButton("Add sticker", {
                    val r = ready ?: return@ClButton
                    saving = true
                    runCatching { Core.engine.addMySticker(name, r.bytes) }.onSuccess { onAdded(it) }.onFailure { error = it.say("That sticker could not be saved. Try again.") }
                    saving = false
                }, enabled = ready != null && nameProblem == null && !saving, loading = saving)
            }
        }
    }
}

// ── Settings → Activity & Style → My stickers ─────────────────────────────────────────────

private val CARD_TILE = 72.dp

/** Desktop "My stickers" card: up to 100, add (one or several pictures), rename, reorder, remove. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun MyStickersCard() {
    Stickers.ensureWired()
    val context = LocalContext.current
    val v = Stickers.listVersion.intValue
    var entries by remember { mutableStateOf<List<MyStickerFfi>>(emptyList()) }
    LaunchedEffect(v) { entries = withContext(Dispatchers.IO) { runCatching { Core.engine.myStickers() }.getOrDefault(emptyList()) } }
    var selectedId by remember { mutableStateOf<String?>(null) }
    var renaming by remember { mutableStateOf<String?>(null) }
    var renameValue by remember { mutableStateOf("") }
    var actionError by remember { mutableStateOf("") }
    var pickError by remember { mutableStateOf("") }
    var pending by remember { mutableStateOf<Uri?>(null) }
    var bulk by remember { mutableStateOf<List<Uri>?>(null) }
    var confirmDelete by remember { mutableStateOf<String?>(null) }
    var expanded by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    fun refresh() { scope.launch { entries = withContext(Dispatchers.IO) { runCatching { Core.engine.myStickers() }.getOrDefault(emptyList()) } } }
    val full = entries.size >= Stickers.LIBRARY_MAX
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia()) { uris ->
        pickError = ""
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        if (uris.size > 1) {
            val plan = uniffi.cl_ffi.bulkEmojiPlan(uris.size.toUInt(), (Stickers.LIBRARY_MAX - entries.size).coerceAtLeast(0).toUInt(), false)
            pickError = (plan.message ?: "").replace("emojis", "stickers").replace("emoji", "sticker")
            if (plan.accept > 0u) bulk = uris.take(plan.accept.toInt())
            return@rememberLauncherForActivityResult
        }
        val problem = PersonalEmojis.fileProblem(context, uris[0])
        if (problem != null) pickError = problem else pending = uris[0]
    }
    bulk?.let { picked ->
        BulkEmojiDialog(
            uris = picked, existingNames = entries.map { it.name }, sanitize = { PersonalEmojis.sanitizeName(it) },
            prepare = { u -> withContext(Dispatchers.Default) { PersonalEmojis.fileProblem(context, u)?.let { Result.failure(IllegalStateException(it)) } ?: Stickers.process(context, u).map { it.bytes } } },
            commit = { n, b -> Core.engine.addMySticker(n, b) },
            errorText = { it.say("That sticker could not be saved. Try again.") },
            onClose = { bulk = null; refresh() }, noun = "sticker",
        )
    }
    val selected = entries.firstOrNull { it.id == selectedId }
    SdCard("My stickers", info = "Up to ${Stickers.LIBRARY_MAX}. Send one in any chat from the sticker tab of the emoji picker. They sync to your other devices, encrypted. Pick several pictures at once to add them in one go.", footer = if (entries.isEmpty()) null else "${entries.size} of ${Stickers.LIBRARY_MAX}") {
        ClButton("Add sticker", { picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }, enabled = !full, size = ClButtonSize.Sm, icon = StickerIcon)
        if (full) ClText("Full. Remove a sticker to add another.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 6.dp))
        if (pickError.isNotEmpty()) ClText(pickError, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(top = 6.dp))
        if (entries.isEmpty()) {
            ClText("No stickers yet. Add a picture, or open a sticker someone sent and choose Add to My stickers.", Cl.Roles.bodySm, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(vertical = 20.dp))
        } else {
            val shown = if (expanded || entries.size <= 8) entries else entries.take(8)
            FlowRow(Modifier.fillMaxWidth().padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                shown.forEachIndexed { i, e ->
                    val sel = e.id == selectedId
                    Column(
                        Modifier.width(CARD_TILE + 8.dp).background(if (sel) Cl.Colors.lume.copy(alpha = 0.1f) else Cl.Colors.deep, RoundedCornerShape(12.dp))
                            .border(1.dp, if (sel) Cl.Colors.lume else Cl.Colors.deep, RoundedCornerShape(12.dp))
                            .semantics { contentDescription = "Sticker ${e.name}${if (e.animated) ", animated" else ""}, position ${i + 1} of ${entries.size}" }
                            .clickable { selectedId = if (sel) null else e.id; renaming = null; actionError = "" }
                            .padding(vertical = 8.dp, horizontal = 4.dp),
                        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        StickerImage("personal", e.id, null, e.name, Modifier.size(CARD_TILE), glyph = 28.dp, tapToRetry = false)
                        ClText(e.name, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                    }
                }
            }
            if (entries.size > 8) ClButton(if (expanded) "Show less" else "Show all", { expanded = !expanded }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, modifier = Modifier.padding(top = 6.dp))
            if (selected != null) {
                Column(Modifier.fillMaxWidth().padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (renaming == selected.id) {
                        ClInput(renameValue, { renameValue = PersonalEmojis.sanitizeName(it); actionError = "" }, label = "Sticker name",
                            error = if (PersonalEmojis.isValidName(renameValue)) null else "Names are 2 to 32 characters: lowercase letters, numbers and underscores.")
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            ClButton("Save", {
                                runCatching { Core.engine.renameMySticker(selected.id, renameValue) }
                                    .onSuccess { renaming = null; refresh() }.onFailure { actionError = it.say("That sticker could not be saved. Try again.") }
                            }, size = ClButtonSize.Sm, enabled = PersonalEmojis.isValidName(renameValue))
                            ClButton("Cancel", { renaming = null; actionError = "" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                        }
                    } else {
                        ClText("${selected.name}${if (selected.animated) " (animated)" else ""}", Cl.Roles.body, maxLines = 1)
                        val idx = entries.indexOfFirst { it.id == selected.id }
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            ClButton("Rename", { renaming = selected.id; renameValue = selected.name; actionError = "" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Edit)
                            ClButton("Earlier", { runCatching { Core.engine.moveMySticker(selected.id, (idx - 1).toUInt()) }.onSuccess { refresh() } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = idx > 0)
                            ClButton("Later", { runCatching { Core.engine.moveMySticker(selected.id, (idx + 1).toUInt()) }.onSuccess { refresh() } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = idx in 0 until entries.size - 1)
                            ClButton("Remove", { confirmDelete = selected.id }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, icon = ClIcons.Trash)
                        }
                    }
                    if (actionError.isNotEmpty()) ClText(actionError, Cl.Roles.bodySm, ClTone.Careful)
                }
            }
        }
    }
    pending?.let { uri -> AddStickerDialog(uri, onClose = { pending = null }) { added -> pending = null; selectedId = added.id; refresh() } }
    confirmDelete?.let { id ->
        Dialog(onDismissRequest = { confirmDelete = null }) {
            val shape = RoundedCornerShape(Cl.Radii.xl.dp)
            Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText("Remove this sticker?", Cl.Roles.modalTitle)
                ClText("It disappears from your picker and your other devices. Messages that already used it keep showing it for the people who got them.", Cl.Roles.body, ClTone.Secondary)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClButton("Cancel", { confirmDelete = null }, variant = ClButtonVariant.Ghost)
                    ClButton("Remove", {
                        runCatching { Core.engine.removeMySticker(id) }.onFailure { actionError = it.say("That sticker is gone.") }
                        confirmDelete = null; selectedId = null; refresh()
                    }, variant = ClButtonVariant.Danger)
                }
            }
        }
    }
}

// ── Server settings → Stickers ────────────────────────────────────────────────────────────

/**
 * Desktop `ServerStickersTab`: upload one sticker with a name, description and tags (or several at once), edit, delete, count and server
 * storage. Same permission as Emojis (the tab shows only to people who may manage them; the server enforces). A server without sticker
 * routes says so quietly.
 */
@Composable
fun ServerStickersTab(serverId: String) {
    Stickers.ensureWired()
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var version by remember { mutableIntStateOf(0) }
    var accessLoaded by remember { mutableStateOf<uniffi.cl_ffi.ServerAccessFfi?>(null) }
    LaunchedEffect(serverId) { accessLoaded = withContext(Dispatchers.IO) { runCatching { Core.engine.srvAccess(serverId) }.getOrNull() } }
    var quota by remember { mutableStateOf<uniffi.cl_ffi.StickerQuotaFfi?>(null) }
    var loaded by remember { mutableStateOf(false) }
    var pending by remember { mutableStateOf<Pair<ByteArray, String>?>(null) }
    var name by remember { mutableStateOf("") }
    var description by remember { mutableStateOf("") }
    var tags by remember { mutableStateOf("") }
    var uploading by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf<String?>(null) }
    var confirmDelete by remember { mutableStateOf<uniffi.cl_ffi.ServerStickerFfi?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val lv = Stickers.listVersion.intValue
    val list = remember(serverId, version, lv) { Core.engine.serverStickers(serverId) }
    val available = remember(version, lv, loaded) { Core.engine.stickersAvailable() }
    val limits = remember { uniffi.cl_ffi.stickerLimits() }
    fun loadQuota() { scope.launch { quota = withContext(Dispatchers.IO) { runCatching { Core.engine.stickerQuota(serverId) }.getOrNull() } } }
    LaunchedEffect(serverId) {
        runCatching { withContext(Dispatchers.IO) { Core.engine.refreshServerStickers(serverId); accessLoaded = Core.engine.srvAccessRefresh(serverId) } }
        loaded = true; version++; loadQuota()
    }
    var bulk by remember { mutableStateOf<List<Uri>?>(null) }
    val maxServer = limits.getOrNull(1)?.toInt() ?: 250
    val slotsLeft = (maxServer - list.size).coerceAtLeast(0)
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia()) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        if (uris.size > 1) {
            val plan = uniffi.cl_ffi.bulkEmojiPlan(uris.size.toUInt(), slotsLeft.toUInt(), true)
            error = plan.message?.replace("custom emojis", "stickers")?.replace("emojis", "stickers")?.replace("emoji", "sticker")
            if (plan.accept > 0u) bulk = uris.take(plan.accept.toInt())
            return@rememberLauncherForActivityResult
        }
        val uri = uris[0]
        val bytes = runCatching { context.contentResolver.openInputStream(uri)?.use { it.readBytes() }?.let { uniffi.cl_ffi.cleanImageBytes(it) } }.getOrNull()
        val problem = if (bytes == null) "Couldn't read that file." else uniffi.cl_ffi.srvEmojiCheck(bytes, "sticker", emptyList())?.replace("An emoji", "A sticker")
        if (problem != null) { error = problem; return@rememberLauncherForActivityResult }
        error = null; pending = bytes!! to PersonalEmojis.displayName(context, uri); name = Stickers.suggestName(PersonalEmojis.displayName(context, uri)); description = ""; tags = ""
    }
    bulk?.let { picked ->
        BulkEmojiDialog(
            uris = picked, existingNames = list.map { it.name }, sanitize = { uniffi.cl_ffi.srvSanitizeEmojiName(it) },
            prepare = { u -> withContext(Dispatchers.IO) { runCatching {
                val b = context.contentResolver.openInputStream(u)?.use { it.readBytes() }?.let { uniffi.cl_ffi.cleanImageBytes(it) } ?: error("Couldn't read that file.")
                uniffi.cl_ffi.srvEmojiCheck(b, "sticker", emptyList())?.let { error(it.replace("An emoji", "A sticker")) }
                b
            } } },
            commit = { n, b -> Core.engine.stickerUpload(serverId, n, "", emptyList(), b) },
            errorText = { it.srvCopy() },
            onClose = { bulk = null; version++; loadQuota() }, noun = "sticker",
        )
    }
    val canManage = accessLoaded?.tabEmojis ?: false
    val tagState = remember(tags) { uniffi.cl_ffi.stickerParseTags(tags) }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (!available) {
            ClText(Core.engine.stickerUnavailableMessage(), Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp), align = TextAlign.Center)
            return@Column
        }
        if (canManage) SrvCard {
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText("Add a sticker", Cl.Roles.rowTitle)
                chat.cipherline.nativeapp.design.SdInfoButton("adding a sticker", "JPG, PNG, WEBP or GIF (animated too), up to 5 MB. Shrunk to fit 320 px (never cropped) and stored under 512 KB. Stickers count toward server storage, like emojis. Pick several pictures at once to add them in one go.")
            }
            val q = quota
            val atLimit = list.size >= maxServer
            ClButton("Upload", { picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Upload, enabled = !(q?.full ?: false) && !atLimit && !uploading)
            q?.let { ClText(it.line, Cl.Roles.caption, ClTone.Secondary); if (it.full) ClText(it.fullMessage, Cl.Roles.caption, ClTone.Careful) }
            if (atLimit) ClText("This server has reached the maximum of $maxServer stickers. Remove one to add another.", Cl.Roles.caption, ClTone.Careful)
            pending?.let { p ->
                val dName = if (PersonalEmojis.isValidName(name)) null else "Names are 2 to 32 characters: lowercase letters, numbers and underscores."
                ClInput(name, { name = PersonalEmojis.sanitizeName(it) }, label = "Name", error = dName)
                ClInput(description, { description = it.take(limits.getOrNull(2)?.toInt() ?: 100) }, label = "Description (optional)", placeholder = "Shown in the picker and searched")
                ClInput(tags, { tags = it }, label = "Tags (optional)", placeholder = "up to 5, like wave hi", error = when {
                    tagState.bad.isNotEmpty() -> "Tags use letters, numbers and underscores only: ${tagState.bad.joinToString(", ")}"
                    tagState.tags.size > (limits.getOrNull(3)?.toInt() ?: 5) -> "Up to 5 tags."
                    else -> null
                })
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton(if (uploading) "Uploading…" else "Add", {
                        uploading = true; error = null
                        scope.launch {
                            runCatching { withContext(Dispatchers.IO) { Core.engine.stickerUpload(serverId, name, description, tagState.tags, p.first) } }.onSuccess { pending = null }.onFailure { error = it.srvCopy() }
                            uploading = false; version++; loadQuota()
                        }
                    }, size = ClButtonSize.Sm, enabled = !uploading && dName == null && tagState.bad.isEmpty() && tagState.tags.size <= 5, loading = uploading)
                    ClButton("Cancel", { pending = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !uploading)
                }
            }
        }
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        when {
            !loaded && list.isEmpty() -> SrvSpinner()
            list.isEmpty() -> ClText("No stickers yet.", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp), align = TextAlign.Center)
            else -> list.forEach { s ->
                SrvCard {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            StickerImage("server", s.stickerId, serverId, s.name, Modifier.size(64.dp), glyph = 28.dp, tapToRetry = false)
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                ClText(s.name, Cl.Roles.rowTitle, maxLines = 1)
                                s.description?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary, maxLines = 2) }
                                if (s.tags.isNotEmpty()) ClText(s.tags.joinToString("  ") { "#$it" }, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                            }
                            if (canManage && editing != s.stickerId) {
                                ClButton(null, { editing = s.stickerId; name = s.name; description = s.description ?: ""; tags = s.tags.joinToString(" ") }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Edit, iconOnly = true, contentDescription = "Edit ${s.name}")
                                ClButton(null, { confirmDelete = s }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Trash, iconOnly = true, contentDescription = "Delete ${s.name}")
                            }
                        }
                        if (editing == s.stickerId) {
                            ClInput(name, { name = PersonalEmojis.sanitizeName(it) }, label = "Name")
                            ClInput(description, { description = it.take(limits.getOrNull(2)?.toInt() ?: 100) }, label = "Description")
                            ClInput(tags, { tags = it }, label = "Tags", error = if (tagState.bad.isNotEmpty()) "Tags use letters, numbers and underscores only: ${tagState.bad.joinToString(", ")}" else null)
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                ClButton("Save", {
                                    scope.launch {
                                        runCatching { withContext(Dispatchers.IO) { Core.engine.stickerUpdate(serverId, s.stickerId, name, description, tagState.tags) } }
                                            .onSuccess { editing = null; error = null; version++ }.onFailure { error = it.srvCopy() }
                                    }
                                }, size = ClButtonSize.Sm, enabled = PersonalEmojis.isValidName(name) && tagState.bad.isEmpty() && tagState.tags.size <= 5)
                                ClButton("Cancel", { editing = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                            }
                        }
                    }
                }
            }
        }
    }
    confirmDelete?.let { s ->
        Dialog(onDismissRequest = { confirmDelete = null }) {
            val shape = RoundedCornerShape(Cl.Radii.xl.dp)
            Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText("Delete “${s.name}”?", Cl.Roles.modalTitle)
                ClText("It is removed for everyone on this server. Messages that used it show a “not available” box.", Cl.Roles.body, ClTone.Secondary)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClButton("Cancel", { confirmDelete = null }, variant = ClButtonVariant.Ghost)
                    ClButton("Delete", {
                        confirmDelete = null
                        scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.stickerDelete(serverId, s.stickerId) } }.onSuccess { version++; loadQuota() }.onFailure { error = it.srvCopy() } }
                    }, variant = ClButtonVariant.Danger)
                }
            }
        }
    }
}
