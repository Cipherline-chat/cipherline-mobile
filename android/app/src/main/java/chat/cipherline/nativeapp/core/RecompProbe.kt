package chat.cipherline.nativeapp.core

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect

/**
 * smooth-android: a recomposition counter for the transition measurements (dev-stack builds only: `BuildConfig.IS_DEV` and
 * `adb shell setprop log.tag.CLRECOMP DEBUG`, then relaunch). Every [RecompProbe] counts one successful composition of the scope it
 * sits in; the counts go to logcat (`CLRECOMP`) every 250 ms as `t=<uptime ms> Name=n …` and are reset. scripts/dev/smooth-android.sh
 * sums them over each scripted gesture. Off: one constant check per composition, nothing else.
 */
object Recomp {
    val on: Boolean = chat.cipherline.nativeapp.BuildConfig.IS_DEV && ClLog.isLoggable("CLRECOMP", ClLog.DEBUG)
    private val counts = LinkedHashMap<String, Int>()
    private val main = Handler(Looper.getMainLooper())
    private var scheduled = false
    private val flush = Runnable {
        scheduled = false
        if (counts.isNotEmpty()) {
            ClLog.d("CLRECOMP", "t=${SystemClock.uptimeMillis()} " + counts.entries.joinToString(" ") { "${it.key}=${it.value}" })
            counts.clear()
        }
    }

    fun hit(name: String) {
        counts[name] = (counts[name] ?: 0) + 1
        if (!scheduled) { scheduled = true; main.postDelayed(flush, 250) }
    }

    /** One line of free text in the same stream (marks the start of a page slide, its first frames). */
    fun note(what: String) { if (on) ClLog.d("CLRECOMP", "t=${SystemClock.uptimeMillis()} # $what") }
}

/** Counts each composition of the enclosing scope (inline: the SideEffect belongs to the caller's group). */
@Suppress("NOTHING_TO_INLINE")
@Composable
inline fun RecompProbe(name: String) {
    if (Recomp.on) SideEffect { Recomp.hit(name) }
}
