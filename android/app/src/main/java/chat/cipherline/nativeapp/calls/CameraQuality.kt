package chat.cipherline.nativeapp.calls

import android.content.Context
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.graphics.SurfaceTexture
import kotlin.math.exp
import kotlin.math.ln
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * Outgoing camera quality on the phone — port of the pure half of desktop `utils/cameraQuality.ts`
 * (tiers, the 30 fps rule, the pixel-count bitrate table) plus what only a phone can answer: what the
 * selected camera and the phone's encoder can really do ([Caps]).
 *
 * Codec: VP8 (software libvpx), the E2EE-safe pin the app already uses everywhere. A phone VP8
 * hardware encoder is used when the platform has one (LiveKit's encoder factory prefers it); at
 * 1440p without one the picture is software-encoded and heavy, so the setting says so.
 */
object CameraQuality {
    /** Tier id → capture box (landscape; the capturer rotates it for portrait). */
    val tiers = listOf("1440p" to (2560 to 1440), "1080p" to (1920 to 1080), "720p" to (1280 to 720), "480p" to (854 to 480))
    const val FPS = 30
    /** Below this a capture mode is "too slow": a crisp 30 beats a slideshow (desktop CAMERA_MIN_ACCEPTABLE_FPS). */
    const val MIN_FPS = 24

    fun box(tier: String): Pair<Int, Int>? = tiers.firstOrNull { it.first == tier }?.second

    /** Desktop BITRATE_ANCHORS (pixels → bits/s at 30 fps, VP8), log-log between anchors. */
    private val anchors = listOf(320 * 180 to 200_000.0, 640 * 360 to 600_000.0, 960 * 540 to 1_200_000.0, 1280 * 720 to 2_000_000.0, 1920 * 1080 to 3_500_000.0, 2560 * 1440 to 5_500_000.0)

    fun layerBitrate(width: Int, height: Int): Int {
        val px = maxOf(1, width * height).toDouble()
        val bps = when {
            px <= anchors.first().first -> anchors.first().second * sqrt(px / anchors.first().first)
            px >= anchors.last().first -> anchors.last().second
            else -> {
                var i = 0
                while (px > anchors[i + 1].first) i++
                val (p0, b0) = anchors[i]; val (p1, b1) = anchors[i + 1]
                exp(ln(b0) + ln(px / p0) / ln(p1.toDouble() / p0) * (ln(anchors[i + 1].second) - ln(b0)))
            }
        }
        return (bps / 10_000).roundToInt() * 10_000
    }

    /** The next tier strictly below [heightPx], or null at the floor (thermal / CPU step-down). */
    fun stepDown(tier: String): String? = tiers.map { it.first }.let { ids -> ids.getOrNull(ids.indexOf(tier) + 1) }

    /** What this phone can do for one camera. */
    data class Caps(
        /** Largest long-side × short-side the camera hands out at >= [MIN_FPS], per tier id; absent = unsupported. */
        val supported: Map<String, Boolean>,
        val maxHeight: Int,
        /** A hardware VP8 (or H.264) encoder that accepts 1440p; false = 1440p would be software-encoded. */
        val hwEncoder1440: Boolean,
        val reasons: Map<String, String>,
    )

    // nav-android: the camera's stream table and the codec list are fixed hardware facts, but reading them costs a camera-service
    // binder round trip plus a full MediaCodecList scan (60-70 ms on the UI thread in Settings > Voice & Video, every open). Read once
    // per process and lens; [warm] reads them off the UI thread before the pane opens. A lens whose query failed is not remembered.
    private val capsMemo = java.util.concurrent.ConcurrentHashMap<Boolean, Caps>()
    @Volatile private var hw1440Memo: Boolean? = null

    /** Read both lenses' [Caps] (call off the UI thread; a no-op once read). */
    fun warm(ctx: Context) { caps(ctx, true); caps(ctx, false) }

    fun caps(ctx: Context, front: Boolean): Caps = capsMemo[front] ?: readCaps(ctx, front).also { if (it.queried) capsMemo[front] = it }

    private val Caps.queried: Boolean get() = maxHeight > 0

    @Suppress("MissingPermission")
    private fun readCaps(ctx: Context, front: Boolean): Caps {
        val want = if (front) CameraCharacteristics.LENS_FACING_FRONT else CameraCharacteristics.LENS_FACING_BACK
        val supported = mutableMapOf<String, Boolean>(); val reasons = mutableMapOf<String, String>()
        var maxH = 0
        runCatching {
            val mgr = ctx.getSystemService(Context.CAMERA_SERVICE) as CameraManager
            val id = mgr.cameraIdList.firstOrNull { mgr.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == want }
            val map = id?.let { mgr.getCameraCharacteristics(it).get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP) }
            val sizes = map?.getOutputSizes(SurfaceTexture::class.java).orEmpty()
            for ((tier, box) in tiers) {
                val (w, h) = box
                // The smallest listed size that still covers the tier box (the capturer picks the closest and scales down).
                val fit = sizes.filter { maxOf(it.width, it.height) >= w * 0.95 && minOf(it.width, it.height) >= h * 0.9 }.minByOrNull { it.width.toLong() * it.height }
                val ok = fit != null && (1_000_000_000.0 / maxOf(1L, map!!.getOutputMinFrameDuration(SurfaceTexture::class.java, fit))) >= MIN_FPS
                // 480p is the floor: always offered (a camera below it still sends what it has).
                supported[tier] = ok || tier == "480p"
                if (!ok && tier != "480p") reasons[tier] = if (fit == null) "this camera tops out below $tier" else "this camera runs $tier slower than $MIN_FPS fps"
            }
            maxH = sizes.maxOfOrNull { minOf(it.width, it.height) } ?: 0
        }
        if (supported.isEmpty()) for ((tier, _) in tiers) supported[tier] = true // camera not queryable: offer all, the capturer steps down itself
        return Caps(supported, maxH, hw1440(), reasons)
    }

    private fun hw1440(): Boolean = hw1440Memo ?: readHw1440().also { hw1440Memo = it }

    private fun readHw1440(): Boolean = runCatching {
        MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.any { ci ->
            ci.isEncoder && (android.os.Build.VERSION.SDK_INT < 29 || ci.isHardwareAccelerated) &&
                ci.supportedTypes.any { t ->
                    (t.equals("video/x-vnd.on2.vp8", true) || t.equals("video/avc", true)) &&
                        runCatching { ci.getCapabilitiesForType(t).videoCapabilities.areSizeAndRateSupported(2560, 1440, 30.0) }.getOrDefault(false)
                }
        }
    }.getOrDefault(false)

    /** The tier to capture with right now: the person's pick, stepped down to the best the camera does at >= 24 fps. Auto = best supported, capped at 1080p without a hardware 1440p encoder (desktop `effectiveTier`). */
    fun effective(pick: String, caps: Caps, lowEnd: Boolean = false): String {
        val ids = tiers.map { it.first }
        // perf-1: "Auto" on a low-end phone (core/DeviceClass.kt) captures + encodes at 720p (the encoder and the simulcast layers above
        // it are the heaviest thing a call asks of a 2-3 GB phone); a tier the person PICKED in Settings is always honoured.
        var start = if (pick == "auto") (if (lowEnd) "720p" else if (caps.hwEncoder1440) "1440p" else "1080p") else pick
        while (caps.supported[start] == false) start = stepDown(start) ?: return "480p"
        return start.takeIf { it in ids } ?: "720p"
    }
}
