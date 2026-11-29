package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.bright
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.util.LruCache
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.OptIn
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.PlayerView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.SharedFfi
import uniffi.cl_ffi.SharedItemFfi

// CHAT-131: desktop's SharedContentModal as a pushed page — a thumbnail grid for Media (photos
// and videos, decrypted lazily per item), a details list for Files (type icon, name, size, date,
// sender, Download, a "couldn't decrypt" marker), a link list for Links; "Show in chat" on every item.
// Same caps as desktop: the 60 most recent media, the 200 most recent files / links.

private const val MEDIA_CAP = 60
private const val LIST_CAP = 200

/** Decoded thumbnails, so scrolling back never re-decrypts. `null` in the map = tried and failed. */
internal object ThumbCache {
    val ok = object : LruCache<String, Bitmap>(chat.cipherline.nativeapp.core.DeviceClass.cacheBytes(24 * 1024 * 1024)) { override fun sizeOf(key: String, value: Bitmap) = value.byteCount }
    val failed = HashSet<String>()
    val gate = Semaphore(3)
}

internal fun decodeThumb(bytes: ByteArray, maxPx: Int): Bitmap? = chat.cipherline.nativeapp.core.ImageGuard.decode(bytes, maxPx)

private sealed interface Thumb {
    data object Loading : Thumb
    data class Ready(val bmp: Bitmap) : Thumb
    data object Failed : Thumb
}

private fun shortDate(iso: String): String? = runCatching {
    val d = java.time.Instant.parse(iso).atZone(java.time.ZoneId.systemDefault())
    val fmt = if (d.year != java.time.LocalDate.now().year) "MMM d, yyyy" else "MMM d"
    java.time.format.DateTimeFormatter.ofPattern(fmt).format(d)
}.getOrNull()

private fun kindIcon(mime: String, name: String): ClIconData {
    val ext = name.substringAfterLast('.', "").lowercase()
    return when {
        mime.startsWith("audio/") -> ClIcons.Mic
        mime.startsWith("video/") -> ClIcons.Video
        mime.startsWith("image/") -> ClIcons.Image
        mime == "application/pdf" || ext in setOf("doc", "docx", "txt", "md", "rtf", "odt") -> ClIcons.FileText
        ext in setOf("xls", "xlsx", "csv", "tsv", "ods") -> ClIcons.FileSpreadsheet
        else -> ClIcons.Folder
    }
}

private fun kindLabel(mime: String, name: String): String {
    val ext = name.substringAfterLast('.', "").uppercase().take(5)
    return ext.ifBlank { when { mime.startsWith("audio/") -> "Audio"; mime.startsWith("video/") -> "Video"; mime.startsWith("image/") -> "Image"; else -> "File" } }
}

@Composable
fun SharedBrowserPage(
    title: String,
    initialTab: String,
    shared: SharedFfi?,
    onBack: () -> Unit,
    onJump: (String) -> Unit,
) {
    BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onBack)
    var tab by remember(initialTab) { mutableStateOf(initialTab) }
    val context = LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var lightbox by remember { mutableStateOf<Pair<SharedItemFfi, Bitmap>?>(null) }
    var video by remember { mutableStateOf<SharedItemFfi?>(null) }
    var saving by remember { mutableStateOf<SharedItemFfi?>(null) }
    var confirmExec by remember { mutableStateOf<SharedItemFfi?>(null) }
    var notice by remember { mutableStateOf<String?>(null) }
    var failedIds by remember { mutableStateOf(setOf<String>()) }
    val saveLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
        val it = saving ?: return@rememberLauncherForActivityResult
        saving = null
        val uri = res.data?.data ?: return@rememberLauncherForActivityResult
        scope.launch {
            notice = runCatching {
                val bytes = Core.engine.fetchMedia(it.messageId)
                withContext(Dispatchers.IO) { context.contentResolver.openOutputStream(uri)!!.use { o -> o.write(bytes) } }
                "Saved ${it.label}"
            }.getOrElse { e -> failedIds = failedIds + it.messageId; "Couldn’t decrypt ${it.label}. ${e.message?.removePrefix("Failed: ") ?: ""}".trim() }
        }
    }
    fun startSave(it: SharedItemFfi, confirmed: Boolean = false) {
        if (it.executable && !confirmed) { confirmExec = it; return }
        saving = it
        saveLauncher.launch(
            android.content.Intent(android.content.Intent.ACTION_CREATE_DOCUMENT).addCategory(android.content.Intent.CATEGORY_OPENABLE)
                .setType(it.mime.ifBlank { "application/octet-stream" }).putExtra(android.content.Intent.EXTRA_TITLE, it.label),
        )
    }
    // Newest first (desktop sorts by time descending); the core already reads newest first per tab.
    val media = shared?.media.orEmpty()
    val files = shared?.files.orEmpty()
    val links = shared?.links.orEmpty()

    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Shared in $title", "Media, files and links from this chat.", onBack = onBack)
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for ((key, label, n, icon) in listOf(
                TabSpec("media", "Media", media.size, ClIcons.Image), TabSpec("files", "Files", files.size, ClIcons.Folder), TabSpec("links", "Links", links.size, ClIcons.Link),
            )) {
                val on = tab == key
                val shape = RoundedCornerShape(11.dp)
                Row(
                    Modifier.weight(1f).height(44.dp).background(if (on) Cl.Colors.lume.copy(alpha = 0.14f) else Cl.Colors.surface, shape)
                        .border(1.dp, if (on) Cl.Colors.lume.copy(alpha = 0.5f) else Cl.Colors.border, shape)
                        .clickable { tab = key }.semantics { role = Role.Tab; contentDescription = "$label, $n" }.padding(horizontal = 8.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.Center,
                ) {
                    ClIcon(icon, 14.dp, if (on) Cl.Colors.lume else Cl.Colors.muted)
                    ClText(label, Cl.Roles.bodyStrong, if (on) ClTone.Accent else ClTone.Secondary, modifier = Modifier.padding(start = 6.dp))
                    ClText("$n", Cl.Roles.monoSm, ClTone.Tertiary, modifier = Modifier.padding(start = 5.dp))
                }
            }
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                shared == null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(24.dp))
                tab == "media" -> if (media.isEmpty()) EmptyTab("Nothing shared yet", "Photos and videos from this chat collect here — decrypted only on your devices.", ClIcons.Image)
                else LazyVerticalGrid(GridCells.Fixed(3), Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    items(media.take(MEDIA_CAP), key = { it.messageId }) { it ->
                        MediaCell(it, onOpenImage = { bmp -> lightbox = it to bmp }, onOpenVideo = { video = it }, onJump = { onJump(it.messageId) })
                    }
                    if (media.size > MEDIA_CAP) item(span = { GridItemSpan(3) }) {
                        ClText("Showing the $MEDIA_CAP most recent of ${media.size}.", Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp))
                    }
                    item(span = { GridItemSpan(3) }) { androidx.compose.foundation.layout.Spacer(Modifier.navigationBarsPadding()) }
                }
                tab == "files" -> if (files.isEmpty()) EmptyTab("No files yet", "Anything attached to this chat shows up here.", ClIcons.Folder)
                else LazyColumn(Modifier.fillMaxSize().navigationBarsPadding(), contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 4.dp)) {
                    items(files.take(LIST_CAP), key = { it.messageId }) { f -> FileRow(f, f.failed || f.messageId in failedIds, onJump = { onJump(f.messageId) }, onSave = { startSave(f) }) }
                    if (files.size > LIST_CAP) item { ClText("Showing the $LIST_CAP most recent of ${files.size}.", Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp)) }
                }
                else -> if (links.isEmpty()) EmptyTab("No links yet", "Links posted in this chat collect here.", ClIcons.Link)
                else LazyColumn(Modifier.fillMaxSize().navigationBarsPadding(), contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    items(links.take(LIST_CAP), key = { it.messageId + it.label }) { l -> LinkRow(l, onJump = { onJump(l.messageId) }) }
                    if (links.size > LIST_CAP) item { ClText("Showing the $LIST_CAP most recent of ${links.size}.", Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp)) }
                }
            }
            notice?.let { text ->
                LaunchedEffect(text) { kotlinx.coroutines.delay(2600); if (notice == text) notice = null }
                Box(Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(16.dp).swipeAwayNotice({ notice = null }, text).background(Cl.Colors.raise, RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(12.dp)).padding(horizontal = 14.dp, vertical = 10.dp)) {
                    ClText(text, Cl.Roles.caption)
                }
            }
        }
    }
    lightbox?.let { (it, bmp) -> ImageLightbox(bmp, it.messageId, it.label, onClose = { lightbox = null }, onSave = { startSave(it) }) }
    video?.let { VideoDialog(it, onClose = { video = null }, onSave = { v -> startSave(v) }) }
    confirmExec?.let { it ->
        ConfirmDialog(
            title = "Save “${it.label}”?",
            body = "This is a .${it.label.substringAfterLast('.', "").lowercase()} file: opening it can run a program on your device. Only save it if you trust the sender and were expecting it.",
            confirm = "Save anyway",
            onConfirm = { confirmExec = null; startSave(it, confirmed = true) },
            onDismiss = { confirmExec = null },
        )
    }
}

private data class TabSpec(val key: String, val label: String, val n: Int, val icon: ClIconData)

@Composable
private fun EmptyTab(title: String, sub: String, icon: ClIconData) {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        ClEmptyState(title, sub, mark = { ClIcon(icon, 34.dp, Cl.Colors.faint) })
    }
}

/** One square media cell: a decrypted thumbnail (video: a poster frame + play badge), "Unavailable" when it will not decode. */
@Composable
private fun MediaCell(item: SharedItemFfi, onOpenImage: (Bitmap) -> Unit, onOpenVideo: () -> Unit, onJump: () -> Unit) {
    val isVideo = item.mime.startsWith("video/")
    val autoLimit = remember { chat.cipherline.nativeapp.core.LaunchPrefetch.autoDecryptLimit() }
    val tooBig = isGatedSize(item.byteSize.toLong(), autoLimit.toLong())
    val thumb by produceState<Thumb>(Thumb.Loading, item.messageId) {
        ThumbCache.ok.get(item.messageId)?.let { value = Thumb.Ready(it); return@produceState }
        if (item.failed || item.messageId in ThumbCache.failed || tooBig) { value = Thumb.Failed; return@produceState }
        // speed round (lane C twin): the stored encrypted thumbnail first (no fetch, no decrypt of the picture); the fetch below only when there is none.
        withContext(Dispatchers.IO) { chat.cipherline.nativeapp.core.Thumbs.image(item.messageId, if (isVideo) 240 else 320) }?.let { ThumbCache.ok.put(item.messageId, it); value = Thumb.Ready(it); return@produceState }
        val bmp = ThumbCache.gate.withPermit {
            withContext(Dispatchers.Default) {
                runCatching {
                    val bytes = Core.engine.fetchMedia(item.messageId)
                    if (isVideo) MediaMetadataRetriever().run { setDataSource(BytesSource(bytes)); val f = getFrameAtTime(0); release(); f?.let { Bitmap.createScaledBitmap(it, 240, (240f * it.height / it.width).toInt().coerceAtLeast(1), true) } }
                    else decodeThumb(bytes, 320)
                }.getOrNull()?.also { chat.cipherline.nativeapp.core.Thumbs.keep(item.messageId, if (isVideo) 240 else 320, it) }
            }
        }
        if (bmp != null) { ThumbCache.ok.put(item.messageId, bmp); value = Thumb.Ready(bmp) } else { ThumbCache.failed.add(item.messageId); value = Thumb.Failed }
    }
    val shape = RoundedCornerShape(8.dp)
    Box(
        Modifier.fillMaxWidth().aspectRatio(1f).clip(shape).background(Cl.Colors.bright.copy(alpha = 0.04f))
            .clickable {
                val t = thumb
                if (isVideo) onOpenVideo() else if (t is Thumb.Ready) onOpenImage(t.bmp) else onJump()
            }
            .semantics { contentDescription = (if (isVideo) "Video " else "Photo ") + item.label },
        contentAlignment = Alignment.Center,
    ) {
        when (val t = thumb) {
            Thumb.Loading -> Box(Modifier.fillMaxSize().alpha(0.5f).background(Cl.Colors.bright.copy(alpha = 0.04f)))
            is Thumb.Ready -> Image(t.bmp.asImageBitmap(), item.label, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
            Thumb.Failed -> Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                ClIcon(if (isVideo) ClIcons.Video else ClIcons.Image, 18.dp, Cl.Colors.faint)
                ClText(if (tooBig) formatBytes(item.byteSize) else if (isVideo) "No preview" else "Unavailable", Cl.Roles.caption, ClTone.Tertiary)
            }
        }
        if (isVideo && thumb is Thumb.Ready) PlayBadge()
        // Show in chat (desktop's hover corner button): always visible on touch, 44 dp hit area.
        Box(Modifier.align(Alignment.TopEnd).size(44.dp).clickable(onClickLabel = "Show in chat") { onJump() }.semantics { contentDescription = "Show in chat" }, contentAlignment = Alignment.Center) {
            Box(Modifier.size(26.dp).background(Color(0xB8050812), CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Chat, 13.dp, Cl.Colors.muted) }
        }
    }
}

@Composable
private fun FileRow(f: SharedItemFfi, failed: Boolean, onJump: () -> Unit, onSave: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable { onJump() }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.size(38.dp).background(Cl.Colors.lume.copy(alpha = 0.10f), RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) { ClIcon(kindIcon(f.mime, f.label), 17.dp, Cl.Colors.lume) }
        Column(Modifier.weight(1f)) {
            Row {
                ClText(f.label, Cl.Roles.rowTitle, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                if (failed) ClText(" — couldn’t decrypt", Cl.Roles.caption, ClTone.Warm)
            }
            ClText(listOfNotNull(kindLabel(f.mime, f.label), formatBytes(f.byteSize).takeIf { f.byteSize > 0 }, shortDate(f.orderAt), f.authorName?.let { "from $it" }).joinToString(" · "), Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
        }
        Box(Modifier.size(48.dp).clickable { onSave() }.semantics { contentDescription = "Download ${f.label}" }, contentAlignment = Alignment.Center) { ClIcon(ClIcons.Download, 18.dp, Cl.Colors.muted) }
    }
}

@Composable
private fun LinkRow(l: SharedItemFfi, onJump: () -> Unit) {
    val context = LocalContext.current
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).clickable { openExternalLink(context, l.label) }.padding(start = 12.dp, top = 8.dp, bottom = 8.dp, end = 2.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(36.dp).background(Cl.Colors.lume.copy(alpha = 0.10f), RoundedCornerShape(9.dp)), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Link, 15.dp, Cl.Colors.lume) }
        Column(Modifier.weight(1f)) {
            ClText(l.label.replace(Regex("^https?://", RegexOption.IGNORE_CASE), ""), Cl.Roles.rowTitle, maxLines = 1)
            ClText(listOfNotNull(shortDate(l.orderAt), l.authorName?.let { "from $it" }).joinToString(" · "), Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
        }
        Box(Modifier.size(48.dp).clickable { onJump() }.semantics { contentDescription = "Show in chat" }, contentAlignment = Alignment.Center) { ClIcon(ClIcons.Chat, 16.dp, Cl.Colors.muted) }
    }
}

/** Desktop opens a shared video in a lightbox: a full-screen player over the page. */
@OptIn(UnstableApi::class)
@Composable
private fun VideoDialog(item: SharedItemFfi, onClose: () -> Unit, onSave: (SharedItemFfi) -> Unit) {
    val context = LocalContext.current
    var player by remember(item.messageId) { mutableStateOf<ExoPlayer?>(null) }
    var failed by remember(item.messageId) { mutableStateOf(false) }
    LaunchedEffect(item.messageId) {
        val bytes = runCatching { Core.engine.fetchMedia(item.messageId) }.getOrNull()
        if (bytes == null) { failed = true; return@LaunchedEffect }
        player = playerFor(context, item.messageId, bytes).also { it.playWhenReady = true }
    }
    androidx.compose.runtime.DisposableEffect(item.messageId) { onDispose { player?.release() } }
    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.94f)), contentAlignment = Alignment.Center) {
            val p = player
            when {
                p != null -> AndroidView(factory = { PlayerView(it).apply { this.player = p; useController = true } }, modifier = Modifier.fillMaxWidth().aspectRatio(16f / 9f))
                failed -> ClText("Couldn’t decrypt this video.", Cl.Roles.body, ClTone.Warm)
                else -> ClText("Decrypting…", Cl.Roles.caption, ClTone.Tertiary)
            }
            Row(Modifier.align(Alignment.TopEnd).statusBarsPadding().padding(top = 8.dp, end = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                chat.cipherline.nativeapp.design.ClButton(null, { onSave(item) }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, icon = ClIcons.Download, iconOnly = true, contentDescription = "Save video")
                chat.cipherline.nativeapp.design.ClButton(null, onClose, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, icon = ClIcons.Close, iconOnly = true, contentDescription = "Close")
            }
        }
    }
}

