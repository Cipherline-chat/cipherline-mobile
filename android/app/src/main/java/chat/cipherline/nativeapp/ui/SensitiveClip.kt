package chat.cipherline.nativeapp.ui

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.PersistableBundle

/**
 * Copying a SECRET (two-factor backup codes, the authenticator setup key) goes through here (security review L-7): the clip is flagged
 * `EXTRA_IS_SENSITIVE`, so the system's clipboard preview and keyboards hide it, and it is removed again after [CLEAR_AFTER_MS] if it is still
 * what is on the clipboard (a newer copy of something else is left alone). Ordinary copies (message text, ids, invite and referral links,
 * a safety number) are shared-by-design values and use the plain clipboard; there is no recovery key or transfer code on a phone.
 */
object SensitiveClip {
    const val CLEAR_AFTER_MS = 60_000L
    private val handler by lazy { android.os.Handler(android.os.Looper.getMainLooper()) }
    private var pending: Runnable? = null

    /** Pure rule: clear only when the clipboard still holds exactly what we put there. */
    fun shouldClear(current: CharSequence?, copied: String): Boolean = current != null && current.toString() == copied

    fun copy(context: Context, label: String, text: String) {
        val cm = context.getSystemService(ClipboardManager::class.java) ?: return
        val clip = ClipData.newPlainText(label, text)
        clip.description.extras = PersistableBundle().apply {
            // API 33 constant; the same key is honoured as a plain string by Gboard and others on older versions.
            putBoolean(if (Build.VERSION.SDK_INT >= 33) ClipDescription.EXTRA_IS_SENSITIVE else "android.content.extra.IS_SENSITIVE", true)
        }
        cm.setPrimaryClip(clip)
        pending?.let { handler.removeCallbacks(it) }
        val app = context.applicationContext
        val r = Runnable { clearIfStill(app, text) }
        pending = r
        handler.postDelayed(r, CLEAR_AFTER_MS)
    }

    private fun clearIfStill(context: Context, text: String) {
        val cm = context.getSystemService(ClipboardManager::class.java) ?: return
        val now = runCatching { cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text }.getOrNull()
        if (!shouldClear(now, text)) return
        runCatching { if (Build.VERSION.SDK_INT >= 28) cm.clearPrimaryClip() else cm.setPrimaryClip(ClipData.newPlainText("", "")) }
    }
}
