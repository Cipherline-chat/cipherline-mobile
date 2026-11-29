package chat.cipherline.nativeapp.core

/**
 * The app's logger (security review L-13). `android.util.Log` output is readable by anyone with adb and, on older Android, by other apps; the
 * messages here name conversations, channels and peers. In a staging / prod build every call is a no-op; only the dev-stack build
 * (`BuildConfig.IS_DEV`) writes to logcat.
 */
object ClLog {
    const val DEBUG = 3
    private val on = chat.cipherline.nativeapp.BuildConfig.IS_DEV
    fun v(tag: String, msg: String): Int = if (on) android.util.Log.v(tag, msg) else 0
    fun d(tag: String, msg: String): Int = if (on) android.util.Log.d(tag, msg) else 0
    fun i(tag: String, msg: String): Int = if (on) android.util.Log.i(tag, msg) else 0
    fun w(tag: String, msg: String): Int = if (on) android.util.Log.w(tag, msg) else 0
    fun w(tag: String, msg: String, tr: Throwable?): Int = if (on) android.util.Log.w(tag, msg, tr) else 0
    fun w(tag: String, tr: Throwable?): Int = if (on) android.util.Log.w(tag, tr) else 0
    fun e(tag: String, msg: String): Int = if (on) android.util.Log.e(tag, msg) else 0
    fun e(tag: String, msg: String, tr: Throwable?): Int = if (on) android.util.Log.e(tag, msg, tr) else 0
    /** The adb `setprop log.tag.X DEBUG` switches only work in a dev-stack build. */
    fun isLoggable(tag: String, level: Int): Boolean = on && android.util.Log.isLoggable(tag, level)
}
