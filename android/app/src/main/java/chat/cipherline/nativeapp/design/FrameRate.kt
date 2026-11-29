package chat.cipherline.nativeapp.design

import android.app.Activity
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.platform.LocalView
import chat.cipherline.nativeapp.core.ClLog
import chat.cipherline.nativeapp.core.PerfTier
import chat.cipherline.nativeapp.core.PerfTierMonitor

// ── High refresh rate (smooth-android, owner 2026-11-26: "make sure everything runs at 120hz") ──────────────────────────────
//
// Android leaves the refresh rate to the system. Pixels raise it on touch by themselves, but many phones (several OEM skins, and any
// panel whose default policy is "60 unless the app asks") keep an app that asks for nothing at 60 Hz, so swipes, page slides and the
// pager ran at 60 on a 90 / 120 Hz screen. The app now ASKS, only while something moves:
//
//  - a finger is on the screen (the activity window, or a bottom sheet's own window: design/Sheets.kt),
//  - + a 2.5 s tail after the last finger lifts (a fling, a page settle, a pager settle, a sheet sliding away),
//  - a page push / pop started by code (design/PageStack.kt `settle`) holds it for the slide.
//
// How it asks (per API level):
//  - API 23+ : `WindowManager.LayoutParams.preferredDisplayModeId` = the display's highest-refresh mode at the CURRENT resolution
//              (never a resolution switch). Cleared (0 = no preference) when idle, so the system's own idle policy (LTPO, 60, 1 Hz AOD…)
//              takes over again. The system still clamps it to the user's setting (e.g. Pixel "Smooth display" off) and to Battery Saver.
//  - API 35+ : additionally `View.setRequestedFrameRate(REQUESTED_FRAME_RATE_CATEGORY_HIGH)` on the Compose view while held (the
//              per-view vote of Android 15's adaptive refresh rate), back to DEFAULT when idle.
// Never asked: Battery Saver on, or the Still tier (a CRITICAL thermal state; core/PerfTier.kt). The Lite tier (low-end phone, SEVERE
// heat) still asks: Lite may cap ambient art, never interactive motion.
// Everything runs on the main thread (touch dispatch, Compose pointer input, the page stack); no locks.

/** The pure decisions (unit-tested in FrameRatePlanTest). */
object FrameRatePlan {
    /** A display mode, reduced to what the choice needs. */
    data class Mode(val id: Int, val width: Int, val height: Int, val hz: Float)

    /**
     * The mode to ask for: the highest refresh rate among the modes with the [current] mode's resolution. Null when there is nothing to
     * gain (one mode, or no mode above 60 Hz at this resolution): the app then never touches the window.
     */
    fun pick(modes: List<Mode>, current: Mode, force: Boolean = false): Mode? {
        val same = modes.filter { it.width == current.width && it.height == current.height }
        val best = same.maxByOrNull { it.hz } ?: return null
        return if (best.hz > 61f || force) best else null
    }

    /** Whether the app may ask at all right now. */
    fun allowed(powerSave: Boolean, tier: PerfTier): Boolean = !powerSave && tier != PerfTier.Still

    /** How long the request stays after the last finger lifted (a fling or a page settle is still moving). */
    const val TAIL_MS = 2_500L
    /** A page slide started by code (no finger): the slide's length plus a margin. */
    const val SLIDE_MS = 900L
}

object FrameRate {
    private val main = Handler(Looper.getMainLooper())
    private var activity: Activity? = null
    private var composeView: View? = null
    private var fingers = 0
    private var lastFingerAt = 0L
    private var holdUntil = 0L
    private var heldMode = 0
    private var heldView = false
    private val log: Boolean = ClLog.isLoggable("CLFPS", ClLog.DEBUG)
    /** Dev-stack builds only (`BuildConfig.IS_DEV` + `setprop log.tag.CLFPSFORCE DEBUG`): ask even on a 60 Hz-only display, so the request can be
     *  seen in `dumpsys window` / `dumpsys display` on the emulator (which has one 60 Hz mode). */
    private val force: Boolean = chat.cipherline.nativeapp.BuildConfig.IS_DEV && ClLog.isLoggable("CLFPSFORCE", ClLog.DEBUG)
    private val check = Runnable { evaluate() }
    private const val STUCK_MS = 15_000L

    /** From `MainActivity.onResume`. */
    fun attach(a: Activity) {
        activity = a
        if (log) ClLog.d("CLFPS", "attach modes=" + modes(a).joinToString { "${it.id}:${it.width}x${it.height}@${"%.1f".format(it.hz)}" } +
            " current=" + current(a)?.let { "${it.id}@${"%.1f".format(it.hz)}" } + " pick=" + current(a)?.let { FrameRatePlan.pick(modes(a), it, force)?.id })
    }

    /** From `MainActivity.onPause`: the request never outlives the visible screen. */
    fun detach(a: Activity) {
        fingers = 0; holdUntil = 0L
        apply(a, false)
        if (activity === a) activity = null
    }

    /** Every touch the activity window dispatches (`MainActivity.dispatchTouchEvent`). */
    fun onTouch(ev: MotionEvent) {
        when (ev.actionMasked) {
            MotionEvent.ACTION_DOWN -> finger(true)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> finger(false)
            MotionEvent.ACTION_MOVE -> lastFingerAt = ev.eventTime   // a long drag is not a lost UP
        }
    }

    /** A finger went down (true) / lifted (false) on a window the activity does not see (a bottom sheet). */
    fun finger(down: Boolean) {
        lastFingerAt = SystemClock.uptimeMillis()
        if (down) fingers++ else { fingers = (fingers - 1).coerceAtLeast(0); extend(FrameRatePlan.TAIL_MS) }
        evaluate()
    }

    /** Something moves for about [ms] with no finger on the screen (a page slide started by code). */
    fun pulse(ms: Long = FrameRatePlan.SLIDE_MS) { extend(ms); evaluate() }

    private fun extend(ms: Long) { holdUntil = maxOf(holdUntil, SystemClock.uptimeMillis() + ms) }

    /** Dev-stack builds only (`setprop log.tag.CLFPSOFF DEBUG`): the app never asks (A/B runs). */
    private val off: Boolean = chat.cipherline.nativeapp.BuildConfig.IS_DEV && ClLog.isLoggable("CLFPSOFF", ClLog.DEBUG)

    private fun evaluate() {
        if (off) return
        val a = activity ?: return
        val now = SystemClock.uptimeMillis()
        // A lost UP (a window that took the gesture over) must not pin the request: a finger "down" for 15 s with no event is let go.
        if (fingers > 0 && now - lastFingerAt > STUCK_MS) fingers = 0
        val want = (fingers > 0 || now < holdUntil) && FrameRatePlan.allowed(PerfTierMonitor.inPowerSave, PerfTierMonitor.current)
        apply(a, want)
        main.removeCallbacks(check)
        if (want) main.postDelayed(check, if (fingers > 0) STUCK_MS else (holdUntil - now).coerceAtLeast(16L))
    }

    private fun apply(a: Activity, want: Boolean) {
        val id = if (!want) 0 else current(a)?.let { FrameRatePlan.pick(modes(a), it, force)?.id } ?: 0
        if (id != heldMode) {
            val w = a.window
            val lp = w.attributes
            if (lp.preferredDisplayModeId != id) { lp.preferredDisplayModeId = id; w.attributes = lp }
            if (log) ClLog.d("CLFPS", if (id != 0) "hold mode=$id (${modes(a).firstOrNull { it.id == id }?.hz} Hz)" else "release (system default)")
            heldMode = id
        }
        val v = composeView
        if (Build.VERSION.SDK_INT >= 35 && v != null && want != heldView) {
            runCatching { v.requestedFrameRate = if (want) View.REQUESTED_FRAME_RATE_CATEGORY_HIGH else View.REQUESTED_FRAME_RATE_CATEGORY_DEFAULT }
            heldView = want
        }
    }

    @Suppress("DEPRECATION")
    private fun display(a: Activity): android.view.Display? =
        if (Build.VERSION.SDK_INT >= 30) runCatching { a.display }.getOrNull() else a.windowManager.defaultDisplay

    private fun toMode(m: android.view.Display.Mode) = FrameRatePlan.Mode(m.modeId, m.physicalWidth, m.physicalHeight, m.refreshRate)
    private fun modes(a: Activity): List<FrameRatePlan.Mode> = display(a)?.supportedModes?.map { toMode(it) }.orEmpty()
    private fun current(a: Activity): FrameRatePlan.Mode? = display(a)?.mode?.let { toMode(it) }

    /** Once, at the root of the activity's composition: the Compose view that carries the API 35+ per-view vote. */
    @Composable
    fun BindView() {
        val v = LocalView.current
        DisposableEffect(v) {
            composeView = v
            onDispose { if (composeView === v) { if (heldView && Build.VERSION.SDK_INT >= 35) runCatching { v.requestedFrameRate = View.REQUESTED_FRAME_RATE_CATEGORY_DEFAULT }; heldView = false; composeView = null } }
        }
    }
}
