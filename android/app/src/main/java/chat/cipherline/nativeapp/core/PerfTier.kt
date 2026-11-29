package chat.cipherline.nativeapp.core

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.PowerManager
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/**
 * speed round (Android lane; the twin of iOS `PerfTier`): ONE answer to "how much decoration may this phone draw right now".
 *
 *  - Full  : today's look, exactly. A capable phone (not [DeviceClass.lowEnd]) that is not in Battery Saver and not hot.
 *  - Lite  : the same look at a glance, drawn cheaply: no live blur behind the nav pill, no per-frame decorative loops (message-card art, snow,
 *            the settings sea), list-avatar decorations at rest. A low-end phone, Battery Saver, or a SEVERE thermal state.
 *  - Still : Lite plus every decorative canvas a single frame. A CRITICAL (or worse) thermal state, or a low-end phone that is SEVERE.
 *
 * Functional motion (typing dots, spinners, the pager / pill spring, push / pop) is never tiered: it carries meaning.
 * Inputs: [DeviceClass.lowEnd] (RAM / cores, decided once), `PowerManager.isPowerSaveMode` + `ACTION_POWER_SAVE_MODE_CHANGED`, and
 * `PowerManager.addThermalStatusListener` (API 29+). A change re-decides live; the Compose state only changes when the TIER changes, so a thermal
 * NONE -> LIGHT flip wakes nobody. Decide rule = [decide] (pure, unit-tested, same table as iOS `PerfTierTests`).
 */
enum class PerfTier {
    Full, Lite, Still;

    companion object {
        const val THERMAL_SEVERE = 3   // PowerManager.THERMAL_STATUS_SEVERE
        const val THERMAL_CRITICAL = 4 // PowerManager.THERMAL_STATUS_CRITICAL (EMERGENCY 5 and SHUTDOWN 6 are worse)

        /** The tier for these inputs. [override] ("full" | "lite" | "still", dev builds only) wins over everything. */
        fun decide(lowEnd: Boolean, powerSave: Boolean, thermal: Int, override: String? = null): PerfTier {
            named(override)?.let { return it }
            if (thermal >= THERMAL_CRITICAL) return Still
            if (thermal == THERMAL_SEVERE) return if (lowEnd) Still else Lite
            return if (lowEnd || powerSave) Lite else Full
        }

        fun named(s: String?): PerfTier? = when (s?.lowercase()) { "full" -> Full; "lite" -> Lite; "still" -> Still; else -> null }
    }

    /** Live backdrop blur (the nav pill's haze). */
    val liveBlur: Boolean get() = this == Full
    /** Purely decorative loops with no information (message-card art, falling snow, the settings sea, list-avatar decoration motion). */
    val decorativeLoops: Boolean get() = this == Full
}

/** The live tier. Read [tier] in composition (a snapshot state) or [current] anywhere. */
object PerfTierMonitor {
    /** Snapshot state: composables that read it redraw when the tier changes. */
    var tier by mutableStateOf(PerfTier.Full)
        private set
    val current: PerfTier get() = tier
    /** Battery Saver is on (smooth-android: the high-refresh request, design/FrameRate.kt, stays off then). */
    val inPowerSave: Boolean get() = powerSave

    private var powerSave = false
    private var thermal = 0
    private var started = false

    private fun devOverride(): String? = if (!chat.cipherline.nativeapp.BuildConfig.IS_DEV) null else when {
        ClLog.isLoggable("CLTIERSTILL", ClLog.DEBUG) -> "still"
        ClLog.isLoggable("CLTIERLITE", ClLog.DEBUG) -> "lite"
        ClLog.isLoggable("CLTIERFULL", ClLog.DEBUG) -> "full"
        else -> null
    }

    /** Re-decide from the stored inputs; writes the state only when the tier itself moved. */
    private fun refresh() {
        val t = PerfTier.decide(DeviceClass.lowEnd, powerSave, thermal, devOverride())
        if (t != tier) { tier = t; ClLog.i("CLTIER", "tier=$t (lowEnd=${DeviceClass.lowEnd} powerSave=$powerSave thermal=$thermal)") }
    }

    /** Idempotent; call from `MainActivity.onCreate` after [DeviceClass.init]. Cheap: one system service, one receiver, one listener. */
    fun init(context: Context) {
        if (started) return
        started = true
        val app = context.applicationContext
        val pm = app.getSystemService(PowerManager::class.java)
        powerSave = pm?.isPowerSaveMode == true
        if (Build.VERSION.SDK_INT >= 29 && pm != null) thermal = runCatching { pm.currentThermalStatus }.getOrDefault(0)
        refresh()
        app.registerReceiver(object : BroadcastReceiver() {
            override fun onReceive(c: Context?, i: Intent?) { powerSave = pm?.isPowerSaveMode == true; refresh() }
        }, IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED))
        if (Build.VERSION.SDK_INT >= 29 && pm != null) {
            val main = android.os.Handler(android.os.Looper.getMainLooper())
            runCatching { pm.addThermalStatusListener({ r -> main.post(r) }) { status -> thermal = status; refresh() } }
        }
    }
}
