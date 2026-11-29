package chat.cipherline.nativeapp.design

import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.graphics.drawable.Drawable
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.withContext
import java.nio.ByteBuffer

/**
 * Animated pictures (GIF / animated WebP / APNG) for server icons and banners, profile pictures and
 * profile banners. Desktop keeps the decrypted blob's real MIME and lets an `<img>` play it; the phone's
 * old path ran every image through `BitmapFactory`, which returns the FIRST FRAME only — so an animated
 * picture sat still (or, for some encoders, drew nothing).
 *
 * Mobile rules (the brief): nothing moves when Reduce Motion is on, the page is covered, the app is in the
 * background or the picture is scrolled off-screen; only [AnimatedMedia.MAX_LIST] list pictures (plus
 * [AnimatedMedia.MAX_PRIORITY] priority ones) animate at once, the rest keep their still; frames are decoded
 * at the DISPLAY size, never the upload's; the raw bytes sit in a small byte-bounded LRU.
 */
/**
 * Owner rule (2026-11-19): a server icon animates ONLY for the server the person is in. Everywhere else (the other
 * servers' rail tiles, invite cards, profile "mutual servers", pickers, dialogs) it is the still first frame.
 * Reduced motion and the "Automatically play GIFs" setting still win inside the current server. Backgrounding / page
 * covered / scrolled off-screen are handled by [ClAnimatedPicture] itself (rememberAmbientActive). Twin: iOS `shouldAnimateServerIcon`.
 */
fun shouldAnimateServerIcon(isCurrentServer: Boolean, reducedMotion: Boolean, autoplayGifs: Boolean = true): Boolean =
    isCurrentServer && !reducedMotion && autoplayGifs

/** The server whose page the person is on (set by `ServersScreen` / the server's settings pages); null = none, so every icon is still. */
val LocalCurrentServerId = androidx.compose.runtime.staticCompositionLocalOf<String?> { null }

object AnimatedMedia {
    const val MAX_LIST = 8
    const val MAX_PRIORITY = 3
    private const val MAX_BYTES = 12L * 1024 * 1024
    private const val MAX_ONE = 10L * 1024 * 1024

    private val lru = object : LinkedHashMap<String, ByteArray>(16, 0.75f, true) {}
    private var total = 0L
    /** Keys known to hold an animation: survives the byte cache so a refetch is asked for. */
    private val animatedKeys = HashSet<String>()

    @Synchronized fun bytes(key: String): ByteArray? = lru[key]
    @Synchronized fun wasAnimated(key: String): Boolean = key in animatedKeys
    /** True when [key] is an animation whose bytes were evicted (the caller should load it again). */
    @Synchronized fun needsBytes(key: String?): Boolean = key != null && key in animatedKeys && lru[key] == null

    /** Offer a freshly decrypted picture under [key]; keeps it only if it really animates. Returns whether it does. */
    @Synchronized fun offer(key: String, b: ByteArray): Boolean {
        val animated = isAnimated(b) && b.size <= MAX_ONE
        lru.remove(key)?.let { total -= it.size }
        if (!animated) { animatedKeys.remove(key); return false }
        animatedKeys.add(key)
        lru[key] = b; total += b.size
        val it = lru.entries.iterator()
        while (total > MAX_BYTES && it.hasNext()) { val e = it.next(); if (e.key != key) { total -= e.value.size; it.remove() } }
        return true
    }

    @Synchronized fun clear() { lru.clear(); animatedKeys.clear(); total = 0 }

    /** GIF with more than one frame, animated WebP (VP8X animation bit) or APNG (`acTL` before `IDAT`). */
    fun isAnimated(b: ByteArray): Boolean {
        if (b.size < 16) return false
        fun tag(o: Int, s: String) = o + s.length <= b.size && s.indices.all { b[o + it] == s[it].code.toByte() }
        if (tag(0, "GIF8")) {
            var frames = 0
            var i = 0
            while (i + 3 < b.size && frames < 2) { if (b[i] == 0x21.toByte() && b[i + 1] == 0xF9.toByte() && b[i + 2] == 0x04.toByte()) frames++; i++ }
            return frames >= 2
        }
        if (tag(0, "RIFF") && tag(8, "WEBP")) return tag(12, "VP8X") && b.size > 20 && (b[20].toInt() and 0x02) != 0
        if (b[0] == 0x89.toByte() && tag(1, "PNG")) {
            var o = 8
            while (o + 8 <= b.size) {
                val len = ((b[o].toInt() and 255) shl 24) or ((b[o + 1].toInt() and 255) shl 16) or ((b[o + 2].toInt() and 255) shl 8) or (b[o + 3].toInt() and 255)
                if (tag(o + 4, "acTL")) return true
                if (tag(o + 4, "IDAT") || len < 0) return false
                o += 12 + len
            }
        }
        return false
    }

    private var listRunning = 0
    private var priorityRunning = 0
    @Synchronized fun acquire(priority: Boolean): Boolean {
        if (priority) { if (priorityRunning >= MAX_PRIORITY) return false; priorityRunning++ }
        else { if (listRunning >= MAX_LIST) return false; listRunning++ }
        return true
    }
    @Synchronized fun release(priority: Boolean) { if (priority) { if (priorityRunning > 0) priorityRunning-- } else if (listRunning > 0) listRunning-- }

    /** The animation, decoded at (about) [w] x [h] covering size; null when it cannot be (API < 28, corrupt). */
    fun decode(b: ByteArray, w: Int, h: Int): AnimatedImageDrawable? {
        if (Build.VERSION.SDK_INT < 28 || !chat.cipherline.nativeapp.core.ImageGuard.sane(b)) return null
        // gif-freeze: a canvas / frame count / file size over the animation budget never reaches the decoder (the caller keeps its still).
        if (chat.cipherline.nativeapp.core.AnimationGuard.plan(b).plan != chat.cipherline.nativeapp.core.AnimationGuard.Plan.ANIMATE) return null
        return runCatching {
            ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(b))) { dec, info, _ ->
                chat.cipherline.nativeapp.core.ImageGuard.animatedTarget(info.size.width, info.size.height, w, h)?.let { (tw, th) -> dec.setTargetSize(tw, th) }
            } as? AnimatedImageDrawable
        }.getOrNull()
    }

    /** The first frame at (about) [maxPx] on the long side, for the still shown while paused / reduced / over budget. */
    fun firstFrame(b: ByteArray, maxPx: Int): android.graphics.Bitmap? {
        if (Build.VERSION.SDK_INT < 28 || !chat.cipherline.nativeapp.core.ImageGuard.sane(b)) return null
        return runCatching {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(b))) { dec, info, _ ->
                val m = maxOf(info.size.width, info.size.height)
                if (m > maxPx) { val s = maxPx.toFloat() / m; dec.setTargetSize((info.size.width * s).toInt().coerceAtLeast(1), (info.size.height * s).toInt().coerceAtLeast(1)) }
            }
        }.getOrNull()
    }
}

/**
 * A picture that plays when [key] names an animation in [AnimatedMedia] and motion is allowed; otherwise [still]
 * (cover-cropped). [priority] = a surface the person opened (a profile, a server's banner), which plays even when
 * the list budget is used up.
 */
@Composable
fun ClAnimatedPicture(key: String?, still: ImageBitmap?, modifier: Modifier = Modifier, contentDescription: String? = null, priority: Boolean = false,
    /** False = never decode frames: the [still] stays (server icons of other servers, see [shouldAnimateServerIcon]). */
    allowed: Boolean = true,
    // ui-4 (owner: "profile banners look low-res"): banners are 1200 px wide and drawn 2-3x smaller on the cards; the
    // default bilinear filter (no mipmaps) aliased fine detail into a crunchy, low-res look. Banners pass High.
    filterQuality: androidx.compose.ui.graphics.FilterQuality = androidx.compose.ui.graphics.drawscope.DrawScope.DefaultFilterQuality) {
    val active = rememberAmbientActive()
    val bytes = key?.let { AnimatedMedia.bytes(it) }
    var visible by remember { mutableStateOf(true) }
    var size by remember { mutableStateOf(IntSize.Zero) }
    var anim by remember(key) { mutableStateOf<AnimatedImageDrawable?>(null) }
    var tick by remember { mutableIntStateOf(0) }
    // Accessibility → Animated images = Never: profile pictures, banners and server icons keep their still.
    val want = allowed && A11y.avatarsMayAnimate && bytes != null && active && visible && size.width > 0 && Build.VERSION.SDK_INT >= 28
    LaunchedEffect(want, key, bytes?.size, size) {
        anim = null
        if (!want || bytes == null || !AnimatedMedia.acquire(priority)) return@LaunchedEffect
        var d: AnimatedImageDrawable? = null
        try {
            d = withContext(Dispatchers.Default) { AnimatedMedia.decode(bytes, size.width, size.height) } ?: return@LaunchedEffect
            d.repeatCount = AnimatedImageDrawable.REPEAT_INFINITE
            val main = Handler(Looper.getMainLooper())
            d.callback = object : Drawable.Callback {
                override fun invalidateDrawable(who: Drawable) { tick++ }
                override fun scheduleDrawable(who: Drawable, what: Runnable, `when`: Long) { main.postAtTime(what, who, `when`) }
                override fun unscheduleDrawable(who: Drawable, what: Runnable) { main.removeCallbacks(what, who) }
            }
            d.start()
            anim = d
            awaitCancellation()
        } finally {
            d?.stop(); d?.callback = null; anim = null
            AnimatedMedia.release(priority)
        }
    }
    Box(
        modifier.clipToBounds().onSizeChanged { size = it }.onGloballyPositioned { c ->
            val b = c.boundsInWindow(); val root = c.findRootCoordinates().size
            val v = b.right > 0f && b.bottom > 0f && b.left < root.width && b.top < root.height
            if (visible != v) visible = v
        },
    ) {
        val a = anim
        if (a == null) {
            if (still != null) Image(still, contentDescription, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, filterQuality = filterQuality)
        } else Canvas(Modifier.fillMaxSize()) {
            tick  // read in the draw phase only: a new frame redraws, it does not recompose
            val iw = a.intrinsicWidth.coerceAtLeast(1); val ih = a.intrinsicHeight.coerceAtLeast(1)
            val s = maxOf(this.size.width / iw, this.size.height / ih)
            drawIntoCanvas { c ->
                val n = c.nativeCanvas
                n.save()
                n.translate((this.size.width - iw * s) / 2f, (this.size.height - ih * s) / 2f)
                n.scale(s, s)
                a.setBounds(0, 0, iw, ih)
                a.draw(n)
                n.restore()
            }
        }
    }
}
