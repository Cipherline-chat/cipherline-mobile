package chat.cipherline.nativeapp.calls

import android.content.Context
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.os.Handler
import android.view.Surface
import io.livekit.android.room.track.LocalVideoTrack

/**
 * calls-3 (owner #8): the torch of the back camera while it sends — a flashlight toggle on your own fullscreen picture.
 *
 * Android has no torch switch for a camera that is OPEN (CameraManager.setTorchMode is refused while our call holds the camera);
 * the light is a field of the running capture request. WebRTC's Camera2Session builds that request privately, so this rebuilds the
 * same repeating request (fps range, auto-exposure, stabilisation / focus as WebRTC sets them) with FLASH_MODE = TORCH / OFF, on the
 * camera thread, through the session's fields (kept by the app's R8 rules: `-keep class livekit.org.webrtc.** { *; }`).
 * Anything unexpected (Camera1, a session not configured yet, a renamed field) = no torch, never a crash.
 */
object CameraTorch {
    private fun field(o: Any, cls: Class<*>, name: String): Any? = runCatching { cls.getDeclaredField(name).apply { isAccessible = true }.get(o) }.getOrNull()

    /** The WebRTC CameraCapturer inside LiveKit's wrapper. */
    private fun capturer(track: LocalVideoTrack): Any? {
        // LiveKit's Camera2CapturerWithSize is internal: found by name (Camera1 / anything else = no torch).
        val wrap = track.capturer.takeIf { it.javaClass.name == "io.livekit.android.room.track.video.Camera2CapturerWithSize" } ?: return null
        return field(wrap, wrap.javaClass, "capturer")
    }

    private val cameraCapturerClass by lazy { runCatching { Class.forName("livekit.org.webrtc.CameraCapturer") }.getOrNull() }
    private val sessionClass by lazy { runCatching { Class.forName("livekit.org.webrtc.Camera2Session") }.getOrNull() }

    private fun session(cap: Any): Any? {
        val c = cameraCapturerClass ?: return null
        return field(cap, c, "currentSession")?.takeIf { sessionClass?.isInstance(it) == true }
    }

    @Volatile private var backFlash: Boolean? = null

    /**
     * call-popups-dark: this phone's back camera (the first back-facing one, the camera LiveKit opens for "back") has a flash unit.
     * A device fact: read once (camera characteristics, off the flip's frame) and cached.
     */
    fun backHasFlash(ctx: Context): Boolean = backFlash ?: runCatching {
        val cm = ctx.getSystemService(CameraManager::class.java) ?: return false
        val back = cm.cameraIdList.firstOrNull { cm.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK }
        back != null && cm.getCameraCharacteristics(back).get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
    }.getOrDefault(false).also { backFlash = it }

    /** True when the camera sending now has a flash unit and faces back. */
    fun available(ctx: Context, track: LocalVideoTrack): Boolean {
        val cap = capturer(track) ?: return false
        val s = session(cap) ?: return false
        val id = field(s, sessionClass!!, "cameraId") as? String ?: return false
        val cm = ctx.getSystemService(CameraManager::class.java) ?: return false
        return runCatching {
            val ch = cm.getCameraCharacteristics(id)
            ch.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true && ch.get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK
        }.getOrDefault(false)
    }

    /** Torch on / off on the running capture. False when it could not even be asked for. */
    fun set(track: LocalVideoTrack, on: Boolean): Boolean {
        val cap = capturer(track) ?: return false
        val s = session(cap) ?: return false
        val sc = sessionClass ?: return false
        val handler = field(s, sc, "cameraThreadHandler") as? Handler ?: return false
        handler.post {
            runCatching {
                val dev = field(s, sc, "cameraDevice") as? CameraDevice ?: return@runCatching
                val cs = field(s, sc, "captureSession") as? CameraCaptureSession ?: return@runCatching
                val surface = field(s, sc, "surface") as? Surface ?: return@runCatching
                val factor = (field(s, sc, "fpsUnitFactor") as? Int)?.takeIf { it > 0 } ?: 1
                val fmt = field(s, sc, "captureFormat")
                val fr = fmt?.let { f -> f.javaClass.getField("framerate").get(f) }
                val min = fr?.let { it.javaClass.getField("min").getInt(it) / factor }
                val max = fr?.let { it.javaClass.getField("max").getInt(it) / factor }
                val b = dev.createCaptureRequest(CameraDevice.TEMPLATE_RECORD)
                if (min != null && max != null) b.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, android.util.Range(min, max))
                b.set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
                b.set(CaptureRequest.CONTROL_AE_LOCK, false)
                b.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO)
                b.set(CaptureRequest.FLASH_MODE, if (on) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF)
                b.addTarget(surface)
                cs.setRepeatingRequest(b.build(), null, handler)
            }.onFailure { chat.cipherline.nativeapp.core.ClLog.w("CameraTorch", "torch ${if (on) "on" else "off"} failed", it) }
        }
        return true
    }
}
