package chat.cipherline.nativeapp.calls

import livekit.org.webrtc.JavaI420Buffer
import livekit.org.webrtc.VideoFrame
import livekit.org.webrtc.VideoProcessor
import livekit.org.webrtc.VideoSink

/**
 * Desktop VoiceVideoSettings "Picture adjustments" applied to the OUTGOING camera (brightness / contrast / saturation,
 * 0..200 %, 100 = unchanged), like the preview's colour filter: luma gets `c·Y + offset`, chroma is scaled around 128.
 * Settings are re-read once a second; at 100/100/100 frames pass through untouched (no copy).
 */
class PictureProcessor(
    /** calls-ux-2 (owner L9): degrees to add to each frame's rotation so the SENT picture follows how the phone is physically held,
     *  even with auto-rotate off (WebRTC's camera stamps the DISPLAY rotation, which a rotation lock pins to portrait). */
    private val rotationFix: () -> Int = { 0 },
) : VideoProcessor {
    @Volatile private var sink: VideoSink? = null
    private var readAt = 0L
    private var bright = 100f; private var contrast = 100f; private var sat = 100f
    private var lutY = IntArray(256) { it }
    private var lutC = IntArray(256) { it }
    private var key = ""

    override fun setSink(s: VideoSink?) { sink = s }
    /** calls-3: when the camera last delivered a frame (elapsedRealtime ms) — the camera watchdog's evidence that it really runs. */
    @Volatile var lastFrameAt = 0L
    /** calls-3: the capturer's own start result (false = the camera never opened). */
    @Volatile var startedOk: Boolean? = null
    override fun onCapturerStarted(success: Boolean) { startedOk = success }
    override fun onCapturerStopped() {}

    private fun reload() {
        val now = System.currentTimeMillis()
        if (now - readAt < 1000) return
        readAt = now
        bright = CallAudio.num("voice.camera_brightness", 100f); contrast = CallAudio.num("voice.camera_contrast", 100f); sat = CallAudio.num("voice.camera_saturation", 100f)
        val k = "$bright/$contrast/$sat"
        if (k == key) return
        key = k
        val c = contrast / 100f; val off = (bright / 100f - 1f) * 255f + 128f * (1f - c); val s = sat / 100f
        lutY = IntArray(256) { (c * it + off).toInt().coerceIn(0, 255) }
        lutC = IntArray(256) { (128 + (it - 128) * s).toInt().coerceIn(0, 255) }
    }

    override fun onFrameCaptured(frame: VideoFrame) {
        lastFrameAt = android.os.SystemClock.elapsedRealtime()
        val out = sink ?: return
        reload()
        val fix = rotationFix()
        val rotation = (frame.rotation + fix + 360) % 360
        if (bright == 100f && contrast == 100f && sat == 100f) {
            if (fix == 0) { out.onFrame(frame); return }
            frame.buffer.retain()
            val turned = VideoFrame(frame.buffer, rotation, frame.timestampNs)
            out.onFrame(turned); turned.release(); return
        }
        val src = frame.buffer.toI420() ?: run { out.onFrame(frame); return }
        val w = src.width; val h = src.height
        val dst = JavaI420Buffer.allocate(w, h)
        fun plane(sb: java.nio.ByteBuffer, ss: Int, db: java.nio.ByteBuffer, ds: Int, pw: Int, ph: Int, lut: IntArray) {
            for (y in 0 until ph) for (x in 0 until pw) db.put(y * ds + x, lut[sb.get(y * ss + x).toInt() and 0xFF].toByte())
        }
        plane(src.dataY, src.strideY, dst.dataY, dst.strideY, w, h, lutY)
        plane(src.dataU, src.strideU, dst.dataU, dst.strideU, (w + 1) / 2, (h + 1) / 2, lutC)
        plane(src.dataV, src.strideV, dst.dataV, dst.strideV, (w + 1) / 2, (h + 1) / 2, lutC)
        src.release()
        val vf = VideoFrame(dst, rotation, frame.timestampNs)
        out.onFrame(vf)
        vf.release()
    }

    companion object {
        /** True when any of the three sliders is off its neutral 100. */
        fun active() = listOf("voice.camera_brightness", "voice.camera_contrast", "voice.camera_saturation").any { CallAudio.num(it, 100f) != 100f }
    }
}


/**
 * How the phone is physically held, from the accelerometer (OrientationEventListener), independent of auto-rotate and of how the
 * UI is drawn. [fix] = what to add to a camera frame's rotation so it matches the physical orientation instead of the display's.
 * Buckets with a 20° dead band so the picture does not flip back and forth around 45°.
 */
object CallOrientation {
    @Volatile var physicalDeg = 0; private set
    private var listener: android.view.OrientationEventListener? = null
    private var display: (() -> Int)? = null

    fun start(ctx: android.content.Context) {
        if (listener != null) return
        val app = ctx.applicationContext
        val dm = app.getSystemService(android.hardware.display.DisplayManager::class.java)
        display = { when (dm?.getDisplay(android.view.Display.DEFAULT_DISPLAY)?.rotation) { android.view.Surface.ROTATION_90 -> 90; android.view.Surface.ROTATION_180 -> 180; android.view.Surface.ROTATION_270 -> 270; else -> 0 } }
        listener = object : android.view.OrientationEventListener(app) {
            override fun onOrientationChanged(o: Int) {
                if (o == ORIENTATION_UNKNOWN) return
                val next = bucket(o, physicalDeg)
                if (next != physicalDeg) { physicalDeg = next; chat.cipherline.nativeapp.core.ClLog.i("CallOrientation", "held at $next°") }
            }
        }.also { if (it.canDetectOrientation()) it.enable() }
    }

    fun stop() { listener?.disable(); listener = null }

    /** 0/90/180/270 with hysteresis: leaves the current bucket only 20° past the 45° boundary. Pure, unit-tested. */
    fun bucket(deg: Int, current: Int): Int {
        val d = ((deg % 360) + 360) % 360
        val dist = minOf(Math.abs(d - current), 360 - Math.abs(d - current))
        if (dist <= 45 + 20) return current
        return ((d + 45) / 90 % 4) * 90
    }

    /**
     * Degrees to add to WebRTC's frame rotation. WebRTC uses device orientation = the display rotation (90 for ROTATION_90)
     * and frame = sensor + dev (front) or sensor - dev (back). The orientation sensor's angle runs the other way
     * (display-equivalent = 360 - angle). Pure, unit-tested.
     */
    fun fix(physical: Int, displayDeg: Int, front: Boolean): Int {
        val dev = (360 - physical) % 360
        val d = if (front) dev - displayDeg else displayDeg - dev
        return ((d % 360) + 360) % 360
    }

    fun fixNow(front: Boolean): Int = if (listener == null) 0 else fix(physicalDeg, display?.invoke() ?: 0, front)
}
