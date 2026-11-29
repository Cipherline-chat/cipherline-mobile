package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.bright
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.graphics.pdf.PdfRenderer
import android.media.MediaDataSource
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.util.LruCache
import android.widget.ImageView
import androidx.annotation.OptIn
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.ByteArrayDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import androidx.media3.ui.PlayerView
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.fadeInOnce
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.AttachmentFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.FileKindFfi
import uniffi.cl_ffi.MessageFfi
import uniffi.cl_ffi.PreviewFfi
import java.io.File

// Desktop renders attachments in two layers — ChatPane's wrapper states (A3 progress card with
// Cancel, A4 red failure card, A6 "Large file encrypted") around FileViewer.tsx's per-kind rows.
// This file is both, with desktop's measurements; the decrypted bytes stay in memory (desktop's
// object URLs) except a PDF, whose renderer needs a file descriptor: it is written to the cache,
// opened, and unlinked at once.

/** Decoded inline images, so scrolling back never re-decodes (desktop keeps its object URLs). */
internal object MediaMemory {
    fun clear() { bitmaps.evictAll() }
    val bitmaps = object : LruCache<String, Bitmap>(chat.cipherline.nativeapp.core.DeviceClass.cacheBytes(48 * 1024 * 1024)) {
        override fun sizeOf(key: String, value: Bitmap) = value.byteCount
    }
}

/** scroll-fix-2: how long a picture row must stay composed while the feed is moving before it starts a download (the GIF decode dwell is the same idea). */
internal const val MEDIA_DWELL_MS = 150L

/** True while the thread's list is scrolling (drag or fling); provided by ThreadScreen. Null elsewhere = no dwell. */
internal val LocalFeedScrolling = androidx.compose.runtime.staticCompositionLocalOf<androidx.compose.runtime.State<Boolean>?> { null }

private sealed interface Load {
    data object Decrypting : Load
    data class Progress(val fraction: Float) : Load
    data class Failed(val reason: String) : Load
    data object Manual : Load
    data class Ready(val bytes: ByteArray) : Load
}

private fun Throwable.reason(): String = (message ?: "").removePrefix("Failed: ").ifBlank { "Something went wrong decrypting this file." }

fun formatBytes(n: Long): String = when {
    n < 1024 -> "$n B"
    n < 1024 * 1024 -> "%.1f KB".format(n / 1024.0)
    n < 1024L * 1024 * 1024 -> "%.1f MB".format(n / 1_048_576.0)
    else -> "%.2f GB".format(n / 1_073_741_824.0)
}

private val WHITE = Color.White
private val SmallLabel = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 12.sp, lineHeight = 15.sp)

/**
 * The body of an attachment message. [onLongPress] opens the message sheet — the image and
 * video surfaces take their own taps (lightbox, play), so they forward the long press.
 */
@Composable
fun AttachmentBody(
    m: MessageFfi,
    a: AttachmentFfi,
    onLongPress: () -> Unit,
    onSave: () -> Unit,
    onOpenImage: (Bitmap) -> Unit,
    onDiscard: () -> Unit,
) {
    val needsBytes = a.kind !is FileKindFfi.Generic && a.kind !is FileKindFfi.Excel && a.kind !is FileKindFfi.Word &&
        a.kind !is FileKindFfi.Csv && a.kind !is FileKindFfi.Text
    val autoLimit = remember { chat.cipherline.nativeapp.core.LaunchPrefetch.autoDecryptLimit() }   // speed round: one cached value, not a core call per row
    var load by remember(m.id) {
        mutableStateOf<Load>(
            when {
                // A persisted failure is retried once on open (a dropped network is the usual cause);
                // a failure now shows the red card with Retry.
                // A missing / zero / negative declared size is "unknown": gated like a large file (security P-06).
                isGatedSize(a.byteSize, autoLimit) && a.state != "uploading" -> Load.Manual
                // scroll-perf: a picture already decoded (scrolled back to, or warmed ahead of the viewport) is Ready on the FIRST frame. It used to show the
                // small "Decrypting…" row for one frame and swap to the full-size picture on the next: a height change under the finger on every re-entry.
                needsBytes && a.state != "uploading" && a.kind is FileKindFfi.Image && MediaMemory.bitmaps.get(m.id) != null -> Load.Ready(ByteArray(0))
                else -> Load.Decrypting
            },
        )
    }
    remember(m.id) { if (a.kind is FileKindFfi.Image) chat.cipherline.nativeapp.core.PerfMarks.after("img.${m.id.takeLast(8)}", "first body ready=${load is Load.Ready}") }
    var upload by remember(m.id) { mutableFloatStateOf(0f) }
    var attempt by remember(m.id) { mutableIntStateOf(0) }

    // Progress for this message (uploads and downloads both report through the engine).
    LaunchedEffect(m.id) {
        Core.events.filter { it is EngineEventFfi.Media && it.messageId == m.id }.collect { e ->
            e as EngineEventFfi.Media
            when (e.state) {
                "uploading" -> upload = e.progress
                // Only rows that wait on the bytes show download progress; a document card's
                // preview fetch reports here too and must not hijack the card.
                "downloading" -> if (needsBytes && (load is Load.Decrypting || load is Load.Progress)) load = Load.Progress(e.progress)
            }
        }
    }
    // Fetch → decrypt; not for an Office / CSV / text card (the core builds those previews) or a generic row.
    val feedScrolling = LocalFeedScrolling.current
    val density = LocalDensity.current.density
    LaunchedEffect(m.id, attempt, a.state) {
        if (!needsBytes || a.state == "uploading" || load is Load.Manual || load is Load.Failed || load is Load.Ready) return@LaunchedEffect
        if (a.kind is FileKindFfi.Image && MediaMemory.bitmaps.get(m.id) != null) { load = Load.Ready(ByteArray(0)); return@LaunchedEffect }
        // speed round (lane C twin): a picture whose encrypted thumbnail is already stored draws from THAT -- a ~10-100 KB read and decode on a worker, no fetch,
        // no file decrypt -- at the size the row shows it (the full picture is only for the viewer). No wait, no dwell: it is a local read.
        if (a.kind is FileKindFfi.Image && attempt == 0) {
            val px = chat.cipherline.nativeapp.core.Thumbs.inlinePx(density)
            val t = withContext(Dispatchers.IO) { chat.cipherline.nativeapp.core.Thumbs.image(m.id, px) }
            if (t != null) { MediaMemory.bitmaps.put(m.id, t); load = Load.Ready(ByteArray(0)); return@LaunchedEffect }
        }
        // scroll-fix-2: while the list is MOVING, a row has to stay composed (in or just beside the viewport) for a beat before it asks for its bytes; a row
        // flung past leaves composition inside that beat, this effect is cancelled, and nothing is requested. At rest (opening a chat, an arrival at the
        // bottom, Retry) there is no wait. The core queues what does start (few at once, newest first) and backs off a 429 (media_gate.rs).
        if (feedScrolling?.value == true) delay(MEDIA_DWELL_MS)
        // scroll-perf: on IO. Called from this (main) coroutine, the generated binding lifted the whole decrypted file (a 3 MB GIF = 3 copies) on the MAIN thread when the download finished.
        load = runCatching { Load.Ready(withContext(Dispatchers.IO) { Core.engine.fetchMedia(m.id) }) }.getOrElse { Load.Failed(it.reason()) }
    }

    if (a.state == "uploading") {
        // Desktop shows its upload bar on the staged chip; the native client posts the row at once
        // (optimistic), so the bar rides here in desktop's progress-card shape. Cancel discards it.
        val uploadLabel = remember(m.id) { DelightPools.nextUploadLabel(a.filename) }   // CHAT-077: desktop's "Encrypting…" / streak pools, stable per upload
        ProgressCard(a.filename, upload, label = if (upload <= 0f) uploadLabel else null, onCancel = onDiscard)
        return
    }
    when (val l = load) {
        is Load.Failed -> FailureCard(a.filename, l.reason) { load = Load.Decrypting; attempt++ }
        Load.Manual -> ManualCard(a.filename) { load = Load.Decrypting; attempt++ }
        is Load.Progress -> ProgressCard(a.filename, l.fraction) { load = Load.Manual }
        Load.Decrypting -> if (needsBytes) { if (a.kind is FileKindFfi.Image || a.kind is FileKindFfi.Gif) DecryptingBox(a) else DecryptingRow(a.filename) } else KindBody(m, a, null, onLongPress, onSave, onOpenImage)
        is Load.Ready -> KindBody(m, a, l.bytes, onLongPress, onSave, onOpenImage)
    }
}

@Composable
private fun KindBody(m: MessageFfi, a: AttachmentFfi, bytes: ByteArray?, onLongPress: () -> Unit, onSave: () -> Unit, onOpenImage: (Bitmap) -> Unit) {
    when (val k = a.kind) {
        FileKindFfi.Image -> ImageAttachment(m, a, bytes, onLongPress, onOpenImage)
        FileKindFfi.Gif -> GifAttachment(m, a, bytes!!, onLongPress, onOpenImage)
        FileKindFfi.Video -> VideoAttachment(m, a, bytes!!, onLongPress, onSave)
        FileKindFfi.Audio -> AudioAttachment(m, bytes!!, onSave)
        FileKindFfi.Pdf -> PdfCard(m, a, bytes!!, onSave)
        FileKindFfi.Excel -> DocCard(m, a, "Excel", Color(0xFF1D6F42), ClIcons.FileSpreadsheet, 0.7f, onSave)
        FileKindFfi.Word -> DocCard(m, a, "Word", Color(0xFF2B5EB8), ClIcons.FileText, 0.7f, onSave)
        FileKindFfi.Csv -> DocCard(m, a, if (a.filename.lowercase().endsWith(".tsv")) "TSV" else "CSV", Color(0xFF27AE60), ClIcons.FileSpreadsheet, 0.6f, onSave, iconTint = null)
        is FileKindFfi.Text -> DocCard(m, a, k.lang, Color(0xFF25E0C8), ClIcons.FileCode, 0.6f, onSave, iconTint = null, mono = true)
        FileKindFfi.Generic -> GenericRow(a, null, onSave)
    }
}

// ── wrapper states (ChatPane.tsx 5560-5620, FileViewer.tsx 410) ─────────────────────────

/** "Decrypting <filename>…": 16 px ring spinner, 0.9 rem at 70 %, on white 5 %, radius 12, pad 10. */
@Composable
private fun DecryptingRow(filename: String) {
    val reduce = LocalReduceMotion.current
    val spin = chat.cipherline.nativeapp.design.rememberAmbientLoop(1000, LinearEasing)   // only while visible (design/Ambient.kt)
    Row(
        Modifier.background(Cl.Colors.bright.copy(alpha = 0.05f), RoundedCornerShape(12.dp)).padding(10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Canvas(Modifier.size(16.dp).graphicsLayer { rotationZ = if (reduce) 0f else 360f * spin.value }) {
            val w = 2.dp.toPx()
            drawArc(Cl.Colors.border, 0f, 360f, false, topLeft = Offset(w / 2, w / 2), size = Size(size.width - w, size.height - w), style = Stroke(w))
            drawArc(Cl.Colors.lume, -90f, 90f, false, topLeft = Offset(w / 2, w / 2), size = Size(size.width - w, size.height - w), style = Stroke(w))
        }
        ClText("Decrypting $filename…", TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 14.4.sp, lineHeight = 19.sp), color = Cl.Colors.text.copy(alpha = 0.7f), maxLines = 1)
    }
}

/**
 * scroll-perf: while a picture / GIF decrypts, hold the room it will take (its stored size, or the 240 x 180 the picture itself uses when the size is not known
 * yet) instead of a one-line row, so the message does not change height when the picture lands (a height change under the finger moves every row above it).
 */
@Composable
private fun DecryptingBox(a: AttachmentFfi) {
    val box = fitBox(a.width, a.height) ?: (240.dp to 180.dp)
    Box(Modifier.size(box.first, box.second).clip(RoundedCornerShape(12.dp)).background(Cl.Colors.bright.copy(alpha = 0.04f)), contentAlignment = Alignment.Center) {
        DecryptingRow(a.filename)
    }
}

/** Clock (pulsing) + filename + 4 px lume bar + Cancel; white 5 %, radius 12, pad 12, min 260 wide. */
@Composable
private fun ProgressCard(filename: String, fraction: Float, label: String? = null, onCancel: () -> Unit) {
    val reduce = LocalReduceMotion.current
    val pulse = chat.cipherline.nativeapp.design.rememberAmbientLoop(1000, reverse = true)   // only while visible (design/Ambient.kt)
    Row(
        Modifier.widthIn(min = 260.dp).background(Cl.Colors.bright.copy(alpha = 0.05f), RoundedCornerShape(12.dp)).padding(12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.graphicsLayer { alpha = if (reduce) 1f else 1f - 0.5f * pulse.value }) { ClIcon(ClIcons.Clock, 20.dp, Cl.Colors.muted) }
        Column(Modifier.weight(1f, fill = false).widthIn(min = 160.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText(filename, SmallLabel, color = Cl.Colors.text.copy(alpha = 0.9f), maxLines = 1)
            if (label != null) ClText(label, Cl.Roles.caption, ClTone.Tertiary)
            Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(Cl.Colors.bright.copy(alpha = 0.10f))) {
                Box(Modifier.fillMaxWidth(fraction.coerceIn(0f, 1f)).height(4.dp).background(Cl.Colors.lume))
            }
        }
        ClButton(null, onCancel, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Close, iconOnly = true, contentDescription = "Cancel")
    }
}

/** Red card: 28 px warning tile, "Couldn't decrypt <filename>", the reason in flash 70 %, Retry. */
@Composable
private fun FailureCard(filename: String, reason: String, onRetry: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.widthIn(min = 260.dp, max = 360.dp).background(Cl.Colors.flash.copy(alpha = 0.08f), shape).border(1.dp, Cl.Colors.flash.copy(alpha = 0.25f), shape).padding(14.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            Modifier.padding(top = 2.dp).size(28.dp).background(Cl.Colors.flash.copy(alpha = 0.15f), RoundedCornerShape(8.dp)).border(1.dp, Cl.Colors.flash.copy(alpha = 0.25f), RoundedCornerShape(8.dp)),
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Warning, 14.dp, Cl.Colors.flash) }
        Column(Modifier.weight(1f)) {
            ClText("Couldn’t decrypt $filename", TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 12.sp, lineHeight = 15.sp), maxLines = 1)
            ClText(reason, TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 11.sp, lineHeight = 15.sp), color = Cl.Colors.flash.copy(alpha = 0.7f), modifier = Modifier.padding(top = 2.dp))
            Box(Modifier.padding(top = 8.dp)) { ClButton("Retry", onRetry, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Refresh) }
        }
    }
}

/** Over the auto-decrypt limit: lock, filename, "Large file encrypted", full-width "Decrypt & View". */
@Composable
private fun ManualCard(filename: String, onDecrypt: () -> Unit) {
    Column(Modifier.widthIn(max = 340.dp).background(Cl.Colors.bright.copy(alpha = 0.05f), RoundedCornerShape(12.dp)).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ClIcon(ClIcons.Lock, 24.dp, Cl.Colors.lume)
            Column {
                ClText(filename, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 13.sp, lineHeight = 17.sp), maxLines = 1)
                ClText("Large file encrypted", TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 11.sp, lineHeight = 15.sp), color = Cl.Colors.text.copy(alpha = 0.5f))
            }
        }
        ClButton("Decrypt & View", onDecrypt, size = ClButtonSize.Sm, fullWidth = true)
    }
}

// ── image / GIF ────────────────────────────────────────────────────────────────────────

/** Fit inside 320 × 320 (desktop `maxWidth/maxHeight: 320px`), never upscaled. */
private fun fitBox(w: Long?, h: Long?, max: Float = 320f): Pair<Dp, Dp>? {
    if (w == null || h == null || w <= 0 || h <= 0) return null
    val s = minOf(1f, max / w, max / h)
    return (w * s).dp to (h * s).dp
}

/** True when a stored [w] x [h] is the width/height-swapped twin of the decoded (upright) [bmp]: written by a build that drew camera photos sideways. */
internal fun sidewaysDims(w: Long?, h: Long?, bmp: Bitmap): Boolean = sidewaysDims(w, h, bmp.width, bmp.height)
internal fun sidewaysDims(w: Long?, h: Long?, bw: Int, bh: Int): Boolean {
    if (w == null || h == null || w <= 0 || h <= 0 || bw <= 0 || bh <= 0) return false
    val stored = w.toDouble() / h; val real = bw.toDouble() / bh
    return Math.abs(stored * real - 1.0) < 0.06 && Math.abs(real - 1.0) > 0.06   // the two are reciprocals, and the picture is not (nearly) square
}

private fun decodeSampled(bytes: ByteArray, maxPx: Int): Bitmap? = chat.cipherline.nativeapp.core.ImageGuard.decode(bytes, maxPx)

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ImageAttachment(m: MessageFfi, a: AttachmentFfi, bytes: ByteArray?, onLongPress: () -> Unit, onOpenImage: (Bitmap) -> Unit) {
    val density = LocalDensity.current
    var bmp by remember(m.id) { mutableStateOf(MediaMemory.bitmaps.get(m.id)) }
    LaunchedEffect(m.id, bytes) {
        if (bmp != null || bytes == null || bytes.isEmpty()) return@LaunchedEffect
        val maxPx = with(density) { 320.dp.roundToPx() }
        val decoded = withContext(Dispatchers.Default) { decodeSampled(bytes, maxPx) }
        if (decoded != null) {
            MediaMemory.bitmaps.put(m.id, decoded)
            bmp = decoded
            // speed round: hand the downsample back so the next open (and every later one) draws from the encrypted thumbnail, never from the full picture.
            withContext(Dispatchers.IO) {
                if (a.width == null || sidewaysDims(a.width, a.height, decoded)) Core.engine.setMediaDims(m.id, decoded.width.toLong(), decoded.height.toLong())
                chat.cipherline.nativeapp.core.Thumbs.keep(m.id, chat.cipherline.nativeapp.core.Thumbs.inlinePx(density.density), decoded)
            }
        }
    }
    // photo-orient: a size stored by an older build is the SIDEWAYS one for a camera photo; the upright decode wins over it.
    val box = (if (bmp != null && sidewaysDims(a.width, a.height, bmp)) fitBox(bmp.width.toLong(), bmp.height.toLong()) else null)
        ?: fitBox(a.width ?: bmp?.width?.toLong(), a.height ?: bmp?.height?.toLong()) ?: (240.dp to 180.dp)
    Box(
        Modifier.size(box.first, box.second).clip(RoundedCornerShape(12.dp)).background(Cl.Colors.bright.copy(alpha = 0.04f))
            .semantics { contentDescription = "Image ${a.filename}" }
            .combinedClickable(onClick = { bmp?.let(onOpenImage) }, onLongClick = onLongPress),
    ) {
        bmp?.let { Image(it.asImageBitmap(), a.filename, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }   // (speed round: no fade-in; the box was reserved from the stored size)
    }
}

/**
 * Animated GIF; under reduced motion it stays on the first frame with a play badge (desktop GifPlayer).
 * gif-freeze: the header plan (`AnimationGuard`: canvas, frame count, bytes, canvas x frames work) runs on a worker before any decoder; the frames are
 * decoded ONLY for a GIF that is to move (setting, foreground, a free slot of `AnimationGuard.MAX_PLAYING` across the chat) at the size it is drawn;
 * one that is over budget keeps its first frame (or, for a bomb canvas, a placeholder) with a "GIF" tag.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun GifAttachment(m: MessageFfi, a: AttachmentFfi, bytes: ByteArray, onLongPress: () -> Unit, onOpenImage: (Bitmap) -> Unit) {
    val reduce = LocalReduceMotion.current
    var drawable by remember(m.id) { mutableStateOf<android.graphics.drawable.Drawable?>(null) }
    var still by remember(m.id) { mutableStateOf<Bitmap?>(null) }
    var verdict by remember(m.id) { mutableStateOf<chat.cipherline.nativeapp.core.AnimationGuard.Verdict?>(null) }
    val autoplay = remember { autoplayGifs() }
    var playing by remember(m.id) { mutableStateOf(!reduce && autoplay) }
    var tapped by remember(m.id) { mutableStateOf(false) }
    val density = LocalDensity.current
    val ambient = chat.cipherline.nativeapp.design.rememberAmbientActive()
    val canMove = verdict?.plan == chat.cipherline.nativeapp.core.AnimationGuard.Plan.ANIMATE
    val want = playing && canMove && ambient
    val granted = rememberPlayingSlot(want, tapped)
    val (bw, bh) = fitBox(a.width, a.height)?.let { with(density) { it.first.roundToPx() to it.second.roundToPx() } } ?: (with(density) { 320.dp.roundToPx() }.let { it to it })
    LaunchedEffect(m.id) {
        withContext(chat.cipherline.nativeapp.ui.gifDecodeDispatcher) {
            val v = chat.cipherline.nativeapp.core.AnimationGuard.plan(bytes)
            verdict = v
            // A bomb canvas is not even decoded for its first frame (the decoder would buffer the whole canvas); everything else gets a 1024 px still.
            if (v.plan != chat.cipherline.nativeapp.core.AnimationGuard.Plan.REFUSE) still = decodeSampled(bytes, 1024)   // (also what the lightbox opens)
            // The size row is the file's real canvas (header), not the downsampled still's.
            if (a.width == null) {
                val (rw, rh) = if (v.width > 0 && v.height > 0) v.width to v.height else (still?.width ?: 0) to (still?.height ?: 0)
                if (rw > 0 && rh > 0) withContext(Dispatchers.IO) { Core.engine.setMediaDims(m.id, rw.toLong(), rh.toLong()) }   // scroll-perf: a store write, off the main thread
            }
        }
    }
    LaunchedEffect(m.id, want && granted) {
        if (!(want && granted)) { drawable = null; return@LaunchedEffect }
        // scroll-perf: the animation is decoded only for a row that STAYS on screen (this effect is cancelled when the row leaves). A GIF that flies past in a
        // fling used to be decoded in full, frames and all, for nothing; the still above is already on screen, so the animation starts a beat later at most.
        kotlinx.coroutines.delay(150)
        // perf-1: decoded at the size it is DRAWN (the 320 dp box, never upscaled), not at the upload's full resolution.
        drawable = withContext(chat.cipherline.nativeapp.ui.gifDecodeDispatcher) { chat.cipherline.nativeapp.design.AnimatedMedia.decode(bytes, bw, bh) }
    }
    val over = verdict?.plan.let { it == chat.cipherline.nativeapp.core.AnimationGuard.Plan.STILL || it == chat.cipherline.nativeapp.core.AnimationGuard.Plan.REFUSE }
    // A GIF that gave no picture at all (over budget / undecodable) gets a placeholder the text fits in, whatever tiny size it declares.
    val box = if (over && still == null) (200.dp to 120.dp) else fitBox(a.width ?: still?.width?.toLong(), a.height ?: still?.height?.toLong()) ?: (240.dp to 180.dp)
    Box(
        Modifier.size(box.first, box.second).clip(RoundedCornerShape(12.dp)).background(Cl.Colors.bright.copy(alpha = 0.04f))
            .semantics { contentDescription = "GIF ${a.filename}" }
            .combinedClickable(onClick = { if (!playing && canMove) { playing = true; tapped = true } else still?.let(onOpenImage) }, onLongClick = onLongPress),
        contentAlignment = Alignment.Center,
    ) {
        val d = drawable
        if (d != null && want && granted) {
            AndroidView(
                factory = { ImageView(it).apply { scaleType = ImageView.ScaleType.CENTER_CROP } },
                update = { v -> v.setImageDrawable(d); if (Build.VERSION.SDK_INT >= 28 && d is AnimatedImageDrawable) d.start() },
                modifier = Modifier.fillMaxSize(),
            )
        } else {
            still?.let { Image(it.asImageBitmap(), a.filename, Modifier.fillMaxSize().fadeInOnce(), contentScale = ContentScale.Crop) }
            if (!over && (!playing || d == null)) PlayBadge()
            if (over && still == null) ClText("Couldn’t show this GIF", Cl.Roles.caption, ClTone.Tertiary, align = androidx.compose.ui.text.style.TextAlign.Center, modifier = Modifier.padding(8.dp))
        }
        if (over || (want && !granted)) GifTag(Modifier.align(Alignment.BottomStart).padding(6.dp))
    }
}

@Composable
internal fun PlayBadge() {
    Box(Modifier.size(36.dp).background(Color.Black.copy(alpha = 0.45f), CircleShape), contentAlignment = Alignment.Center) {
        ClIcon(ClIcons.Play, 16.dp, WHITE)
    }
}

/**
 * Full-screen photo viewer (desktop ImageLightbox.tsx, as a phone viewer — ux-polish #3): opaque
 * black, pinch / double-tap zoom, swipe down to close, the bars and chrome toggle on a tap, and
 * desktop's actions — Save (download) and Share (desktop's "Copy image"; the share sheet copies too).
 */
@Composable
fun ImageLightbox(preview: Bitmap, messageId: String, filename: String, onClose: () -> Unit, onSave: () -> Unit, mime: String = "image/*") {
    val context = LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    // Opens on the inline bitmap at once, then swaps in a full-resolution decode (≤ 4096 px).
    var bitmap by remember { mutableStateOf(preview) }
    LaunchedEffect(messageId) {
        runCatching { Core.engine.fetchMedia(messageId) }.getOrNull()?.let { bytes ->
            withContext(Dispatchers.Default) { decodeSampled(bytes, 4096) }?.let { bitmap = it }
        }
    }
    fun share() {
        scope.launch {
            runCatching {
                val bytes = Core.engine.fetchMedia(messageId)
                val uri = withContext(Dispatchers.IO) { shareUri(context, filename, bytes) }
                val send = android.content.Intent(android.content.Intent.ACTION_SEND).setType(mime.ifBlank { "image/*" })
                    .putExtra(android.content.Intent.EXTRA_STREAM, uri).addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
                context.startActivity(android.content.Intent.createChooser(send, null))
            }.onFailure { android.widget.Toast.makeText(context, "Couldn’t share the image.", android.widget.Toast.LENGTH_SHORT).show() }
        }
    }
    ImmersiveViewer(
        onClose = onClose,
        title = filename,
        aspect = bitmap.width.toFloat() / bitmap.height.coerceAtLeast(1),
        actions = {
            ClButton(null, onSave, variant = ClButtonVariant.Ghost, icon = ClIcons.Download, iconOnly = true, contentDescription = "Save image")
            ClButton(null, ::share, variant = ClButtonVariant.Ghost, icon = ClIcons.Share, iconOnly = true, contentDescription = "Share image")
        },
    ) { t ->
        Image(
            bitmap.asImageBitmap(), filename,
            Modifier.fillMaxSize().graphicsLayer { scaleX = t.scale; scaleY = t.scale; translationX = t.pan.x; translationY = t.pan.y },
            contentScale = ContentScale.Fit,
        )
    }
}

// ── video / audio ──────────────────────────────────────────────────────────────────────

internal class BytesSource(private val b: ByteArray) : MediaDataSource() {
    override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
        if (position >= b.size) return -1
        val n = minOf(size.toLong(), b.size - position).toInt()
        System.arraycopy(b, position.toInt(), buffer, offset, n)
        return n
    }
    override fun getSize() = b.size.toLong()
    override fun close() {}
}

@OptIn(UnstableApi::class)
internal fun playerFor(context: Context, id: String, bytes: ByteArray): ExoPlayer {
    val factory = DataSource.Factory { ByteArrayDataSource(bytes) }
    return ExoPlayer.Builder(context).build().apply {
        // Audio focus: pause on a call / another app's playback, duck for a notification; pause when the headphones go.
        setAudioAttributes(androidx.media3.common.AudioAttributes.Builder().setUsage(androidx.media3.common.C.USAGE_MEDIA).setContentType(androidx.media3.common.C.AUDIO_CONTENT_TYPE_MOVIE).build(), true)
        setHandleAudioBecomingNoisy(true)
        setMediaSource(ProgressiveMediaSource.Factory(factory).createMediaSource(MediaItem.fromUri(Uri.parse("cipherline-media://$id"))))
        prepare()
    }
}

/** Inline video: see [VideoTile] (VideoPlayer.kt) — poster, tap to play, tap again for fullscreen. */
@Composable
private fun VideoAttachment(m: MessageFfi, a: AttachmentFfi, bytes: ByteArray, onLongPress: () -> Unit, onSave: () -> Unit) = VideoTile(m, a, bytes, onLongPress, onSave)

private fun clock(ms: Long): String { val s = (ms / 1000).coerceAtLeast(0); return "%d:%02d".format(s / 60, s % 60) }

/** A compact player ≤ 300 wide (desktop `<audio controls>`): play/pause, scrubber, elapsed / total. */
@Composable
private fun AudioAttachment(m: MessageFfi, bytes: ByteArray, onSave: () -> Unit) {
    val context = LocalContext.current
    var player by remember(m.id) { mutableStateOf<ExoPlayer?>(null) }
    var playing by remember { mutableStateOf(false) }
    var pos by remember { mutableStateOf(0L) }
    var dur by remember { mutableStateOf(0L) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(m.id) {
        dur = withContext(Dispatchers.Default) {
            runCatching { MediaMetadataRetriever().run { setDataSource(BytesSource(bytes)); val d = extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLong(); release(); d } }.getOrNull() ?: 0L
        }
    }
    LaunchedEffect(player, playing) { while (playing) { player?.let { pos = it.currentPosition; if (it.duration > 0) dur = it.duration }; delay(250) } }
    DisposableEffect(m.id) { onDispose { player?.release() } }
    if (failed) { GenericRow(m.attachment!!, "Can’t play this format here — download to watch", onSave); return }
    Row(
        Modifier.padding(top = 4.dp).widthIn(max = 300.dp).fillMaxWidth().background(Cl.Colors.bright.copy(alpha = 0.05f), CircleShape).padding(horizontal = 6.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(
            Modifier.size(32.dp).background(Cl.Colors.lume, CircleShape).semantics { contentDescription = if (playing) "Pause" else "Play" }.clickable {
                val p = player ?: playerFor(context, m.id, bytes).also { np ->
                    np.addListener(object : Player.Listener {
                        override fun onIsPlayingChanged(isPlaying: Boolean) { playing = isPlaying }
                        override fun onPlaybackStateChanged(state: Int) { if (state == Player.STATE_ENDED) { np.seekTo(0); np.pause(); pos = 0 } }
                        override fun onPlayerError(error: androidx.media3.common.PlaybackException) { failed = true }
                    })
                    player = np
                }
                if (p.isPlaying) p.pause() else p.play()
            },
            contentAlignment = Alignment.Center,
        ) { ClIcon(if (playing) ClIcons.Pause else ClIcons.Play, 16.dp, Cl.Colors.onLume) }
        BoxWithConstraints(Modifier.weight(1f).height(24.dp).pointerInput(dur) {
            detectTapGestures { o -> if (dur > 0) { val t = (o.x / size.width * dur).toLong(); player?.seekTo(t); pos = t } }
        }, contentAlignment = Alignment.CenterStart) {
            Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(Cl.Colors.bright.copy(alpha = 0.12f))) {
                Box(Modifier.fillMaxWidth(if (dur > 0) (pos.toFloat() / dur).coerceIn(0f, 1f) else 0f).height(4.dp).background(Cl.Colors.lume))
            }
        }
        ClText("${clock(pos)} / ${clock(dur)}", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.padding(end = 8.dp))
    }
}

// ── cards (FileViewer.tsx cardBase / cardHeader / cardFooter) ──────────────────────────

@Composable
private fun Card(maxWidth: Dp = 340.dp, header: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit, footer: @Composable () -> Unit, body: @Composable () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.widthIn(max = maxWidth).fillMaxWidth().clip(shape).background(if (chat.cipherline.nativeapp.design.ClTheme.palette.isLight) Cl.Colors.deep else Color.Black.copy(alpha = 0.35f)).border(1.dp, Cl.Colors.border, shape)) {
        Row(Modifier.fillMaxWidth().background(Cl.Colors.bright.copy(alpha = 0.03f)).padding(horizontal = 12.dp, vertical = 9.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) { header() }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
        body()
        Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.bright.copy(alpha = 0.05f)))
        Row(Modifier.fillMaxWidth().background(Cl.Colors.bright.copy(alpha = 0.02f)).padding(horizontal = 10.dp, vertical = 7.dp), horizontalArrangement = Arrangement.End) { footer() }
    }
}

@Composable
private fun CardTitle(filename: String, modifier: Modifier) =
    ClText(filename, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(500), fontSize = 12.8.sp, lineHeight = 16.sp), color = Cl.Colors.text.copy(alpha = 0.85f), maxLines = 1, modifier = modifier)

@Composable
private fun Badge(text: String, color: Color) {
    ClText(text, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 10.9.sp, lineHeight = 14.sp, letterSpacing = 0.03.sp * 10.9f), color = color,
        modifier = Modifier.background(color.copy(alpha = 0x22 / 255f), RoundedCornerShape(4.dp)).padding(horizontal = 6.dp, vertical = 2.dp))
}

@Composable
private fun DownloadLink(onSave: () -> Unit) {
    Row(
        Modifier.clip(RoundedCornerShape(6.dp)).clickable(onClick = onSave).semantics { contentDescription = "Download" }.padding(horizontal = 8.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        ClIcon(ClIcons.Download, 12.dp, Cl.Colors.muted)
        ClText("Download", TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 11.5.sp, lineHeight = 14.sp), color = Cl.Colors.muted)
    }
}

/** The red document glyph desktop draws for a PDF (rect, folded corner, "PDF"). */
@Composable
private fun PdfGlyph() {
    val red = Color(0xFFE74C3C)
    Canvas(Modifier.size(14.dp)) {
        val u = size.width / 24f
        drawRoundRect(red, Offset(3 * u, 1 * u), Size(14 * u, 18 * u), CornerRadius(2 * u), style = Stroke(1.5f * u))
        drawPath(Path().apply { moveTo(17 * u, 1 * u); lineTo(21 * u, 5 * u); lineTo(17 * u, 5 * u); close() }, red)
        drawContext.canvas.nativeCanvas.drawText("PDF", 5.5f * u, 14.5f * u, android.graphics.Paint().apply { color = android.graphics.Color.rgb(0xE7, 0x4C, 0x3C); textSize = 5.5f * u; isFakeBoldText = true; isAntiAlias = true })
    }
}

/** Whether a declared attachment size waits for a tap: over the auto-decrypt limit, or not a positive number (unknown). */
internal fun isGatedSize(byteSize: Long, autoLimit: Long): Boolean = byteSize <= 0L || byteSize > autoLimit

/** Desktop documentPreview.ts AUTO_PREVIEW_MAX_BYTES. */
private const val PDF_AUTO_PREVIEW_MAX_BYTES = 5 * 1024 * 1024

/** PDF: card ≤ 420 wide with the pages rendered inline in a 340-high scroller, then Download. */
@Composable
private fun PdfCard(m: MessageFfi, a: AttachmentFfi, bytes: ByteArray, onSave: () -> Unit) {
    val context = LocalContext.current
    val density = LocalDensity.current
    var pages by remember(m.id) { mutableStateOf<List<Bitmap>?>(null) }
    var error by remember(m.id) { mutableStateOf<String?>(null) }
    // Owner 2026-11-13: previews are automatic, no "Preview PDF" click. Only a large PDF waits
    // for a tap, with desktop's large-document rule and wording (documentPreview.ts: nothing
    // over AUTO_PREVIEW_MAX_BYTES = 5 MiB is previewed automatically).
    var wanted by remember(m.id) { mutableStateOf(bytes.size <= PDF_AUTO_PREVIEW_MAX_BYTES) }
    Card(420.dp, header = {
        PdfGlyph(); CardTitle(a.filename, Modifier.weight(1f)); Badge("PDF", Color(0xFFE74C3C))
    }, footer = { DownloadLink(onSave) }) {
        if (!wanted) {
            Column(Modifier.fillMaxWidth().padding(vertical = 14.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClText("Large file — not previewed automatically.", TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 12.5.sp, lineHeight = 16.sp), color = Cl.Colors.text.copy(alpha = 0.5f))
                ClButton("Preview anyway", { wanted = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
            return@Card
        }
        BoxWithConstraints(Modifier.fillMaxWidth().then(if (pages != null) Modifier.heightIn(max = 340.dp) else Modifier.height(120.dp)).background(Cl.Colors.bright.copy(alpha = 0.02f))) {
            val widthPx = with(density) { maxWidth.roundToPx() }
            LaunchedEffect(m.id, widthPx) {
                val r = withContext(Dispatchers.IO) { runCatching { renderPdf(context, m.id, bytes, widthPx, 6) } }
                r.onSuccess { pages = it }.onFailure { error = "Preview failed to load." }
            }
            val p = pages
            when {
                p != null -> Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    p.forEach { Image(it.asImageBitmap(), null, Modifier.fillMaxWidth().aspectRatio(it.width.toFloat() / it.height), contentScale = ContentScale.FillWidth) }
                }
                else -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    ClText(error ?: "Loading preview…", TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 12.5.sp, lineHeight = 16.sp), color = if (error != null) Cl.Colors.flash else Cl.Colors.text.copy(alpha = 0.5f))
                }
            }
        }
    }
}

/** The renderer needs a seekable descriptor: write to the cache, open, unlink at once (the fd lives on). */
private fun renderPdf(context: Context, id: String, bytes: ByteArray, widthPx: Int, maxPages: Int): List<Bitmap> {
    val f = File(context.cacheDir, "pdf-${java.util.UUID.randomUUID()}.tmp")
    val fd = try { f.writeBytes(bytes); ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY) } finally { f.delete() }
    return PdfRenderer(fd).use { r ->
        (0 until minOf(r.pageCount, maxPages)).mapNotNull { i ->
            r.openPage(i).use { page ->
                // M-4: a page can declare any size; its pixels are capped (ImageGuard.pageSize), and a page that cannot be drawn is skipped.
                val (pw, h) = chat.cipherline.nativeapp.core.ImageGuard.pageSize(widthPx, page.width, page.height) ?: return@use null
                Bitmap.createBitmap(pw, h, Bitmap.Config.ARGB_8888).also {
                    it.eraseColor(android.graphics.Color.WHITE)
                    page.render(it, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                }
            }
        }
    }
}

private val PreviewNote = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 12.5.sp, lineHeight = 16.sp)

/** Excel / Word / CSV / text cards: the core builds the preview with desktop's limits and gates. */
@Composable
private fun DocCard(m: MessageFfi, a: AttachmentFfi, badge: String, color: Color, icon: ClIconData, iconAlpha: Float, onSave: () -> Unit, iconTint: Color? = color, mono: Boolean = false) {
    var preview by remember(m.id) { mutableStateOf<PreviewFfi?>(null) }
    var error by remember(m.id) { mutableStateOf<String?>(null) }
    var sheet by remember(m.id) { mutableIntStateOf(0) }
    var force by remember(m.id) { mutableStateOf(false) }
    LaunchedEffect(m.id, sheet, force) {
        runCatching { Core.engine.previewAttachment(m.id, sheet.toUInt(), force) }.onSuccess { preview = it; error = null }.onFailure { error = it.reason() }
    }
    val isTable = a.kind is FileKindFfi.Excel || a.kind is FileKindFfi.Csv
    Card(header = {
        ClIcon(icon, 14.dp, (iconTint ?: Cl.Colors.text).copy(alpha = iconAlpha)); CardTitle(a.filename, Modifier.weight(1f)); Badge(badge, color)
    }, footer = { DownloadLink(onSave) }) {
        val p = preview
        if (p is PreviewFfi.Table && p.sheetNames.size > 1) {
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(start = 8.dp, end = 8.dp, top = 6.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                p.sheetNames.forEachIndexed { i, name ->
                    val on = i == sheet
                    ClText(name, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(if (on) 600 else 400), fontSize = 11.2.sp, lineHeight = 14.sp),
                        color = if (on) Color(0xFF1D6F42) else Cl.Colors.muted, maxLines = 1,
                        modifier = Modifier.clip(RoundedCornerShape(topStart = 5.dp, topEnd = 5.dp)).background(if (on) Color(0x401D6F42) else Cl.Colors.bright.copy(alpha = 0.05f))
                            .clickable { sheet = i }.padding(horizontal = 10.dp, vertical = 3.dp))
                }
            }
        }
        when {
            error != null -> ClText(error!!, PreviewNote, color = Cl.Colors.flash, modifier = Modifier.padding(horizontal = 12.dp, vertical = 14.dp))
            p == null -> ClText(if (isTable && a.kind is FileKindFfi.Excel) "Loading…" else "Loading preview…", PreviewNote, color = Cl.Colors.text.copy(alpha = 0.5f), modifier = Modifier.padding(horizontal = 12.dp, vertical = 14.dp))
            p is PreviewFfi.NeedsConsent -> Column(Modifier.padding(horizontal = 12.dp, vertical = 14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClText("Large file — not previewed automatically.", PreviewNote, color = Cl.Colors.text.copy(alpha = 0.5f))
                ClButton("Preview anyway", { force = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
            p is PreviewFfi.Unavailable -> ClText(p.reason, PreviewNote, color = Cl.Colors.text.copy(alpha = 0.5f), modifier = Modifier.padding(horizontal = 12.dp, vertical = 14.dp))
            p is PreviewFfi.Table -> {
                if (p.rows.isEmpty()) ClText(if (a.kind is FileKindFfi.Excel) "(empty sheet)" else "(empty file)", PreviewNote.copy(fontStyle = FontStyle.Italic), color = Cl.Colors.text.copy(alpha = 0.3f), modifier = Modifier.padding(horizontal = 12.dp, vertical = 14.dp))
                else {
                    SheetTable(p.rows, p.totalRows.toInt(), p.totalCols.toInt())
                    val plus = if (p.partial) "+" else ""
                    val meta = buildString {
                        append("${p.totalRows}$plus row${if (p.totalRows != 1uL) "s" else ""} · ${p.totalCols} col${if (p.totalCols != 1uL) "s" else ""}")
                        if (p.sheetNames.size > 1) append(" · ${p.sheetNames.size} sheets")
                    }
                    ClText(meta, TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 10.7.sp, lineHeight = 14.sp), color = Cl.Colors.text.copy(alpha = 0.3f), modifier = Modifier.padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 6.dp))
                }
            }
            p is PreviewFfi.Text -> Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp)) {
                val style = if (mono) TextStyle(fontFamily = Cl.Fonts.mono, fontSize = 12.sp, lineHeight = 19.2.sp) else TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 12.sp, lineHeight = 19.2.sp)
                if (p.empty) ClText(if (a.kind is FileKindFfi.Word) "(empty document)" else "(empty file)", style.copy(fontStyle = FontStyle.Italic), color = Cl.Colors.text.copy(alpha = 0.3f))
                else ClText(p.text, style, color = Cl.Colors.text.copy(alpha = 0.85f))
                if (p.cut) ClText("…", style, color = Cl.Colors.text.copy(alpha = 0.3f), modifier = Modifier.padding(top = 4.dp))
            }
        }
    }
}

/** Desktop SheetTable: fixed equal columns (≤ 7, then a 20 px "…" column), header row bold, zebra. */
@Composable
private fun SheetTable(rows: List<List<String>>, totalRows: Int, totalCols: Int) {
    val cols = minOf(totalCols, 7).coerceAtLeast(1)
    val extraCols = totalCols > 7
    val cell = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 11.5.sp, lineHeight = 15.sp)
    Column(Modifier.fillMaxWidth()) {
        rows.forEachIndexed { ri, row ->
            Row(Modifier.fillMaxWidth().background(when { ri == 0 -> Cl.Colors.bright.copy(alpha = 0.05f); ri % 2 == 0 -> Cl.Colors.bright.copy(alpha = 0.015f); else -> Color.Transparent })) {
                for (ci in 0 until cols) {
                    ClText(row.getOrElse(ci) { "" }, cell.copy(fontWeight = FontWeight(if (ri == 0) 600 else 400)), color = Cl.Colors.text.copy(alpha = if (ri == 0) 0.85f else 0.65f), maxLines = 1,
                        modifier = Modifier.weight(1f).padding(horizontal = 8.dp, vertical = 4.dp))
                }
                if (extraCols) ClText("…", cell.copy(fontSize = 10.4.sp), color = Cl.Colors.text.copy(alpha = 0.3f), modifier = Modifier.width(20.dp).padding(vertical = 4.dp))
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.bright.copy(alpha = 0.04f)))
        }
        if (totalRows > 6) {
            val more = totalRows - 6
            ClText("… $more more row${if (more != 1) "s" else ""}", cell.copy(fontSize = 10.9.sp, fontStyle = FontStyle.Italic), color = Cl.Colors.text.copy(alpha = 0.3f), modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp))
        }
    }
}

/** Generic row: file glyph, filename, MIME (or the playback note), 32 px download button. */
@Composable
internal fun GenericRow(a: AttachmentFfi, note: String?, onSave: () -> Unit) {
    Row(
        Modifier.widthIn(max = 400.dp).fillMaxWidth().background(Cl.Colors.bright.copy(alpha = 0.04f), RoundedCornerShape(12.dp)).padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ClIcon(ClIcons.FileText, 20.dp, Cl.Colors.text.copy(alpha = 0.4f))
        Column(Modifier.weight(1f)) {
            ClText(a.filename, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(500), fontSize = 15.2.sp, lineHeight = 20.sp), maxLines = 1)
            ClText(note ?: a.mime.ifBlank { "application/octet-stream" }, TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 12.sp, lineHeight = 16.sp), color = Cl.Colors.text.copy(alpha = 0.5f), maxLines = 2)
        }
        Box(
            Modifier.size(32.dp).clip(RoundedCornerShape(8.dp)).background(Cl.Colors.bright.copy(alpha = 0.06f)).semantics { contentDescription = "Download ${a.filename}" }.clickable(onClick = onSave),
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Download, 16.dp, Cl.Colors.text.copy(alpha = 0.6f)) }
    }
}

// ── composer: staged files (ChatPane.tsx 6115-6195) ────────────────────────────────────

data class StagedFile(val uri: Uri, val name: String, val size: Long, val mime: String, val thumb: Bitmap?)

fun stagedFrom(context: Context, uri: Uri): StagedFile {
    val cr = context.contentResolver
    var name = "file"; var size = 0L
    cr.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
        if (c.moveToFirst()) { c.getString(0)?.let { name = it }; if (!c.isNull(1)) size = c.getLong(1) }
    }
    val mime = cr.getType(uri) ?: "application/octet-stream"
    val thumb = if (mime.startsWith("image/") || mime.startsWith("video/")) runCatching {
        if (Build.VERSION.SDK_INT >= 29) cr.loadThumbnail(uri, android.util.Size(300, 300), null)
        else chat.cipherline.nativeapp.core.ImageGuard.decodeStream({ cr.openInputStream(uri) }, 300)
    }.getOrNull() else null
    return StagedFile(uri, name, size, mime, thumb)
}

/** Copies a picked file into the app's outgoing area (the core deletes it once the upload lands). */
fun copyForUpload(context: Context, f: StagedFile): UploadPrep.Result {
    val dir = File(context.filesDir, "media/outgoing").apply { mkdirs() }
    val out = File(dir, java.util.UUID.randomUUID().toString())
    // Defence in depth (L-4): whatever the URI claims, never copy one of this app's own private files into an upload.
    context.contentResolver.openFileDescriptor(f.uri, "r")?.use { pfd ->
        if (SharePolicy.opensPrivateFile(context, pfd)) error("Not a shareable file")
        java.io.FileInputStream(pfd.fileDescriptor).use { input -> out.outputStream().use { input.copyTo(it) } }
    } ?: error("Couldn’t read that file")
    // photo-orient: bake the EXIF rotation into the pixels and strip the metadata (GPS, camera, time) from the picture / video before it is encrypted (see UploadPrep:
    // core cleaners for JPEG / PNG / WebP / MP4, ImageDecoder -> JPEG for HEIC). Runs on the caller's IO thread.
    return UploadPrep.prepare(out, f.name, f.mime)
}

@Composable
fun StagedStrip(files: List<StagedFile>, onRemove: (Int) -> Unit) {
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 2.dp, vertical = 2.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        files.forEachIndexed { i, f ->
            val media = f.mime.startsWith("image/") || f.mime.startsWith("video/")
            val shape = RoundedCornerShape(16.dp)
            Box(
                Modifier.size(if (media) 100.dp else 158.dp, 100.dp).clip(shape).border(1.dp, Cl.Colors.border, shape)
                    .background(if (media) Color.Black.copy(alpha = 0.30f) else Cl.Colors.deep),
            ) {
                if (media) {
                    f.thumb?.let { Image(it.asImageBitmap(), f.name, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
                    if (f.mime.startsWith("video/")) Box(Modifier.align(Alignment.Center)) { PlayBadge() }
                    Box(Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(32.dp).background(androidx.compose.ui.graphics.Brush.verticalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = 0.65f)))))
                    ClText(formatBytes(f.size), TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 9.5.sp, lineHeight = 12.sp), color = WHITE.copy(alpha = 0.85f), modifier = Modifier.align(Alignment.BottomStart).padding(start = 8.dp, bottom = 6.dp))
                } else {
                    Column(Modifier.fillMaxSize().padding(12.dp), verticalArrangement = Arrangement.SpaceBetween) {
                        Box(Modifier.size(36.dp).background(Cl.Colors.lumeTint, RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) { ClIcon(ClIcons.FileText, 18.dp, Cl.Colors.lume) }
                        Column {
                            ClText(f.name, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 12.sp, lineHeight = 15.sp), color = Cl.Colors.text, maxLines = 1)
                            ClText(formatBytes(f.size), TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 10.sp, lineHeight = 13.sp), color = Cl.Colors.faint, modifier = Modifier.padding(top = 2.dp))
                        }
                    }
                }
                // Touch has no hover: the remove button is always shown (desktop reveals it on hover).
                Box(
                    Modifier.align(Alignment.TopEnd).padding(6.dp).size(22.dp).background(Color.Black.copy(alpha = 0.55f), CircleShape)
                        .semantics { contentDescription = "Remove ${f.name}" }.clickable { onRemove(i) },
                    contentAlignment = Alignment.Center,
                ) { ClIcon(ClIcons.Close, 14.dp, WHITE.copy(alpha = 0.8f), strokeWidth = 2.6f) }
            }
        }
    }
}
