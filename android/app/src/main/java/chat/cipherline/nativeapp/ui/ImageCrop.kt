package chat.cipherline.nativeapp.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import android.net.Uri
import androidx.compose.foundation.Canvas as ComposeCanvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.runtime.DisposableEffect
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.AnimatedMedia
import chat.cipherline.nativeapp.design.ClAnimatedPicture
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import kotlin.math.max
import kotlin.math.roundToInt

// Desktop `ClImageCropper` ("Position your avatar" / "Position your banner"): drag to move, pinch
// to zoom, the window is a circle (avatar 512×512) or a rectangle (banner 1200×480). The result is
// a JPEG at exactly the desktop output size; with `allowAnimated` a GIF / animated WebP is cropped
// frame by frame in the core and stays an animated WebP (desktop `animatedCrop`).

const val AVATAR_W = 512
const val AVATAR_H = 512
const val BANNER_W = 1200
const val BANNER_H = 480

/** Decode near the size the crop can use (long edge ≤ 2048), honouring EXIF rotation. */
internal fun decodeForCrop(context: Context, uri: Uri): Bitmap? {
    val opts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, opts) }
    var sample = 1
    while (max(opts.outWidth, opts.outHeight) / (sample * 2) >= 2048) sample *= 2
    val bmp = context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, BitmapFactory.Options().apply { inSampleSize = sample }) } ?: return null
    val rot = runCatching {
        context.contentResolver.openInputStream(uri)?.use { android.media.ExifInterface(it).getAttributeInt(android.media.ExifInterface.TAG_ORIENTATION, 1) }
    }.getOrNull() ?: 1
    val deg = when (rot) { 6 -> 90f; 3 -> 180f; 8 -> 270f; else -> 0f }
    if (deg == 0f) return bmp
    return Bitmap.createBitmap(bmp, 0, 0, bmp.width, bmp.height, android.graphics.Matrix().apply { postRotate(deg) }, true)
}

/**
 * Desktop `ClImageCropper`. [allowAnimated] (desktop's opt-in per surface: avatar, profile banner,
 * server icon, server banner) keeps a GIF / animated WebP animated: every frame is cropped to the
 * window in the core and the result is an animated WebP (<= 4 MiB, <= 15 s, <= 100 frames). Off
 * (group photo, onboarding, like desktop) an animated pick flattens to its first frame.
 */
@Composable
fun ImageCropDialog(uri: Uri, circle: Boolean, outW: Int, outH: Int, title: String, onDone: (ByteArray) -> Unit, onCancel: () -> Unit, allowAnimated: Boolean = false) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var bmp by remember(uri) { mutableStateOf<Bitmap?>(null) }
    var failed by remember(uri) { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var raw by remember(uri) { mutableStateOf<ByteArray?>(null) }
    var animated by remember(uri) { mutableStateOf(false) }
    var cropError by remember(uri) { mutableStateOf<String?>(null) }
    var progress by remember { mutableFloatStateOf(0f) }
    val key = remember(uri) { "crop:$uri" }
    LaunchedEffect(uri) {
        bmp = withContext(Dispatchers.IO) { runCatching { decodeForCrop(context, uri) }.getOrNull() }
        if (allowAnimated) withContext(Dispatchers.IO) {
            val b = runCatching { context.contentResolver.openInputStream(uri)?.use { it.readBytes() } }.getOrNull()
            if (b != null && uniffi.cl_ffi.isAnimatedImage(b)) {
                AnimatedMedia.offer(key, b)   // before `animated` flips: the picture reads these bytes when it first composes
                if (bmp == null) bmp = AnimatedMedia.firstFrame(b, 2048)
                raw = b; animated = true
            }
        }
        failed = bmp == null
    }
    LaunchedEffect(busy, animated) { while (busy && animated) { progress = uniffi.cl_ffi.animatedCropProgress().toFloat(); delay(150) } }
    val busyNow = androidx.compose.runtime.rememberUpdatedState(busy)
    DisposableEffect(uri) { onDispose { if (busyNow.value) uniffi.cl_ffi.animatedCropCancel() } }
    var zoom by remember(uri) { mutableFloatStateOf(1f) }
    var pan by remember(uri) { mutableStateOf(Offset.Zero) }
    /** Cancel / back: while an animation is being cropped this stops that job instead of closing. */
    val cancel = { if (busy && animated) uniffi.cl_ffi.animatedCropCancel() else if (!busy) onCancel() }

    Dialog(onDismissRequest = cancel, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
      // A dialog is on top of whatever page opened it: don't inherit that page's (possibly covered) flag, or the preview never plays.
      androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalPageVisible provides remember { mutableStateOf(true) }) {
        Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().navigationBarsPadding().padding(16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            ClText(title, Cl.Roles.title, align = TextAlign.Center)
            ClText(
                "Drag to move, pinch to zoom." + if (animated) " Animated: every frame is cropped, and it plays below. Anything past 15 seconds is trimmed." else "",
                Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.padding(top = 4.dp, bottom = 12.dp),
            )
            cropError?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, align = TextAlign.Center, modifier = Modifier.padding(bottom = 8.dp).semantics { contentDescription = "Error: $it" }) }
            BoxWithConstraints(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                val b = bmp
                if (b == null) {
                    ClText(if (failed) "That image couldn’t be read." else "Loading…", Cl.Roles.body, ClTone.Tertiary)
                } else {
                    val density = androidx.compose.ui.platform.LocalDensity.current
                    val availW = with(density) { maxWidth.toPx() }
                    val availH = with(density) { maxHeight.toPx() }
                    val aspect = outW.toFloat() / outH
                    // The window: as wide as fits (with a margin), at the output's aspect ratio.
                    val ww = minOf(availW - 8f, availH * aspect)
                    val wh = ww / aspect
                    val base = max(ww / b.width, wh / b.height)
                    fun clamp(o: Offset, z: Float): Offset {
                        val mx = ((b.width * base * z) - ww).coerceAtLeast(0f) / 2f
                        val my = ((b.height * base * z) - wh).coerceAtLeast(0f) / 2f
                        return Offset(o.x.coerceIn(-mx, mx), o.y.coerceIn(-my, my))
                    }
                    Box(
                        Modifier.size(with(density) { ww.toDp() }, with(density) { wh.toDp() }).semantics { contentDescription = "Crop area. Drag to move, pinch to zoom." }
                            .pointerInput(b) {
                                detectTransformGestures { _, p, g, _ ->
                                    zoom = (zoom * g).coerceIn(1f, 5f)
                                    pan = clamp(pan + p, zoom)
                                }
                            },
                    ) {
                        val img = remember(b) { b.asImageBitmap() }
                        if (animated) {
                            // The picture plays under the window (Reduce Motion / a covered page keep the still).
                            Box(Modifier.fillMaxSize().clipToBounds(), contentAlignment = Alignment.Center) {
                                ClAnimatedPicture(key, img, Modifier.requiredSize(with(density) { (b.width * base * zoom).toDp() }, with(density) { (b.height * base * zoom).toDp() }).offset { IntOffset(pan.x.roundToInt(), pan.y.roundToInt()) }, priority = true)
                            }
                        } else ComposeCanvas(Modifier.fillMaxSize()) {
                            val s = base * zoom
                            val dw = (b.width * s).roundToInt(); val dh = (b.height * s).roundToInt()
                            drawImage(img, dstOffset = IntOffset(((size.width - dw) / 2 + pan.x).roundToInt(), ((size.height - dh) / 2 + pan.y).roundToInt()), dstSize = IntSize(dw, dh))
                        }
                    }
                    // The dimmed surround and the window's outline, drawn over the whole stage.
                    ComposeCanvas(Modifier.fillMaxSize()) {
                        val left = (size.width - ww) / 2; val top = (size.height - wh) / 2
                        val hole = Path().apply {
                            fillType = PathFillType.EvenOdd
                            addRect(androidx.compose.ui.geometry.Rect(0f, 0f, size.width, size.height))
                            if (circle) addOval(androidx.compose.ui.geometry.Rect(left, top, left + ww, top + wh)) else addRect(androidx.compose.ui.geometry.Rect(left, top, left + ww, top + wh))
                        }
                        drawPath(hole, Color.Black.copy(alpha = 0.55f))
                        val ring = Stroke(2f)
                        if (circle) drawOval(Cl.Colors.lume, Offset(left, top), Size(ww, wh), style = ring) else drawRect(Cl.Colors.lume, Offset(left, top), Size(ww, wh), style = ring)
                    }
                    DisposableCropState.set(b, base, zoom, pan, ww, wh)
                }
            }
            Row(Modifier.fillMaxWidth().padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(Modifier.weight(1f)) { ClButton("Cancel", cancel, variant = ClButtonVariant.Ghost, modifier = Modifier.fillMaxWidth(), enabled = !busy || animated) }
                Box(Modifier.weight(1f)) {
                    ClButton(if (busy && animated) "Cropping ${(progress * 100).roundToInt()}%" else "Use this", {
                        scope.launch {
                            busy = true; cropError = null; progress = 0f
                            val a = raw
                            if (animated && a != null) {
                                val f = DisposableCropState.fractions()
                                val r = withContext(Dispatchers.Default) { runCatching { uniffi.cl_ffi.cropAnimatedImage(a, f[0], f[1], f[2], f[3], outW.toUInt(), outH.toUInt()) } }
                                busy = false
                                r.onSuccess { onDone(it.bytes) }.onFailure { if (it.message != "Cancelled") cropError = it.message?.takeIf { m -> m.isNotBlank() } ?: "Something went wrong cropping that animation." }
                            } else {
                                val bytes = withContext(Dispatchers.Default) { DisposableCropState.render(outW, outH) }
                                busy = false
                                if (bytes != null) onDone(bytes) else cropError = "Could not process that image."
                            }
                        }
                    }, modifier = Modifier.fillMaxWidth(), enabled = bmp != null && !busy, loading = busy)
                }
            }
        }
      }
    }
}

/** The latest crop window state, so "Use this" renders exactly what the preview shows. */
private object DisposableCropState {
    private var b: Bitmap? = null
    private var base = 1f; private var zoom = 1f; private var pan = Offset.Zero; private var ww = 1f; private var wh = 1f
    fun set(b: Bitmap, base: Float, zoom: Float, pan: Offset, ww: Float, wh: Float) { this.b = b; this.base = base; this.zoom = zoom; this.pan = pan; this.ww = ww; this.wh = wh }

    /** The window as fractions of the picture (x0, y0, x1, y1) for the animated crop in the core. */
    fun fractions(): DoubleArray {
        val src = b ?: return doubleArrayOf(0.0, 0.0, 1.0, 1.0)
        val s = base * zoom
        val left = src.width / 2f + (-ww / 2f - pan.x) / s
        val top = src.height / 2f + (-wh / 2f - pan.y) / s
        fun f(v: Float, n: Int) = (v / n).toDouble().coerceIn(0.0, 1.0)
        return doubleArrayOf(f(left, src.width), f(top, src.height), f(left + ww / s, src.width), f(top + wh / s, src.height))
    }

    fun render(outW: Int, outH: Int): ByteArray? {
        val src = b ?: return null
        val s = base * zoom
        // The picture's rectangle that sits under the window (the image's centre is the window's
        // centre, moved by `pan`).
        val left = src.width / 2f + (-ww / 2f - pan.x) / s
        val top = src.height / 2f + (-wh / 2f - pan.y) / s
        val right = left + ww / s
        val bottom = top + wh / s
        val out = Bitmap.createBitmap(outW, outH, Bitmap.Config.ARGB_8888)
        val c = Canvas(out)
        c.drawColor(android.graphics.Color.rgb(0x0B, 0x0F, 0x1E)) // a transparent PNG settles on the app's own dark
        c.drawBitmap(src, Rect(left.roundToInt().coerceIn(0, src.width - 1), top.roundToInt().coerceIn(0, src.height - 1), right.roundToInt().coerceIn(1, src.width), bottom.roundToInt().coerceIn(1, src.height)), RectF(0f, 0f, outW.toFloat(), outH.toFloat()), Paint(Paint.FILTER_BITMAP_FLAG))
        // ui-4: desktop CROP_JPEG_QUALITY = 0.85 (imageCrop.ts) — same dimensions (1200x480 / 512x512) and quality as desktop.
        return ByteArrayOutputStream().also { out.compress(Bitmap.CompressFormat.JPEG, 85, it) }.toByteArray()
    }
}
