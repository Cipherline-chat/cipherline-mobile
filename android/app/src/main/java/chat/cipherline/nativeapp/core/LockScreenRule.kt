package chat.cipherline.nativeapp.core

/** B4 (owner decision 2026-11-27): the lock-screen notification mode when the person has made no choice. Pure; the iOS twin is `NsePlan.lockMode`. */
object LockScreenRule {
    /** An explicit choice (`show` | `hide` | `none`) always wins; otherwise `hide` while Screen Lock is on and `show` (today's behaviour) while it is off. */
    fun mode(stored: String?, screenLockOn: Boolean): String = stored ?: if (screenLockOn) "hide" else "show"
}
