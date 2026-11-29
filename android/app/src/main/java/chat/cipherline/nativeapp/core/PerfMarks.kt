package chat.cipherline.nativeapp.core

import android.os.SystemClock

/**
 * speed round (Android lane): timestamps for the before / after numbers. Dev-stack builds only (ClLog is a no-op in staging / prod), tag
 * `CLPERFA`; read with `adb logcat -d -s CLPERFA:D`. `tap` is the moment a row is pressed (touch-down) or clicked; every later mark prints
 * the milliseconds since it, so "tap -> first row" is one subtraction. Marks are plain `elapsedRealtime` reads: no allocation, no FFI.
 */
object PerfMarks {
    @Volatile private var tapAt = 0L
    @Volatile private var tapWhat = ""
    private val seen = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()

    val on: Boolean get() = ClLog.isLoggable("CLPERFA", ClLog.DEBUG)

    /** Process start -> now, for launch marks. */
    fun launch(what: String) { if (on) ClLog.d("CLPERFA", "launch $what at +${SystemClock.elapsedRealtime() - android.os.Process.getStartElapsedRealtime()} ms") }

    fun note(what: String) { if (on) ClLog.d("CLPERFA", "note $what at ${SystemClock.elapsedRealtime()}") }

    fun tap(what: String) { tapAt = SystemClock.elapsedRealtime(); tapWhat = what; seen.clear(); if (on) ClLog.d("CLPERFA", "tap $what") }

    /** Once per tap per [key]. */
    fun after(key: String, detail: String = "") {
        if (!on || tapAt == 0L || !seen.add(key)) return
        ClLog.d("CLPERFA", "$key +${SystemClock.elapsedRealtime() - tapAt} ms (tap $tapWhat) $detail")
    }
}
