package chat.cipherline.nativeapp.design

import android.app.Activity
import android.content.pm.ActivityInfo

/**
 * The one place a full-screen viewer (video viewer, call share viewer) pins the screen orientation.
 *
 * Each viewer used to remember `requestedOrientation` on open and write that snapshot back on close. Two overlapping
 * viewers (or a viewer opened while another one's lock was live) made the second one snapshot the FIRST one's lock as "the
 * original", and closing in the other order wrote it back for good: the page under them then stayed pinned and stopped
 * following the device. Holders are tracked instead; when the last one lets go the activity goes back to UNSPECIFIED
 * (what MainActivity declares: follow the device / the user's rotation setting), whatever order they closed in.
 */
object OrientationLock {
    private val holders = LinkedHashMap<Any, Int>()

    fun hold(activity: Activity?, token: Any, mode: Int) {
        activity ?: return
        holders[token] = mode
        activity.requestedOrientation = mode
    }

    fun release(activity: Activity?, token: Any) {
        holders.remove(token)
        activity ?: return
        activity.requestedOrientation = holders.entries.lastOrNull()?.value ?: ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }
}
