package chat.cipherline.nativeapp.ui

/**
 * The Screen Lock state machine, pure so `LockLifecycleTest` pins it. Twin of iOS `LockLifecycle` (owner bug 2026-11-29, iPhone: "Face ID … just keeps
 * looping"). The iPhone loop came from a "Lock after N minutes" timer that was never consumed: the Face ID sheet's inactive → active bounce re-ran it
 * against the old background time and re-locked right after a successful scan. Android had the same unconsumed timer, and a second loop shape of its
 * own: `MainActivity.onResume` asked for the fingerprint whenever the app was locked, so on a phone whose biometric dialog pauses the activity, a
 * cancelled or failed scan (still locked) → onResume → a new prompt → … Rules now (both platforms):
 * - Only a real trip to the background (ON_STOP) starts the timer, and coming back (ON_START) CONSUMES it; pause/resume (the biometric dialog, the
 *   notification shade, a permission dialog) never locks.
 * - The lock screen asks for biometrics by itself ONCE per lock event (a new lock, or coming back from the background to a still-locked app), only
 *   while the app is resumed. A cancelled / failed scan leaves the PIN pad and the fingerprint key; it is never asked for again on its own.
 */
class LockLifecycle(locked: Boolean = false) {
    var locked: Boolean = locked
        private set
    /** When the app last went to the background (elapsedRealtime ms); null = not away, or already accounted for. */
    var backgroundedAt: Long? = null
        private set
    /** The lock screen may start one biometric prompt on its own. */
    var autoPromptArmed: Boolean = locked
        private set

    /** Launch, "Lock now", the screen turning off, a timeout. A new lock arms one automatic prompt; an existing lock is left as it is. */
    fun lock() { if (!locked) { locked = true; autoPromptArmed = true } }

    /** PIN or biometric accepted, lock turned off, signed out. */
    fun unlock() { locked = false; autoPromptArmed = false }

    /** ON_STOP (never ON_PAUSE). */
    fun enteredBackground(now: Long, enabled: Boolean, timeoutMinutes: Int) {
        backgroundedAt = now
        if (!enabled) return
        if (timeoutMinutes == -1) lock()
        if (locked) autoPromptArmed = true
    }

    /** ON_START. Locks when the app was really away for at least the chosen time; a pause/resume changes nothing. */
    fun becameActive(now: Long, enabled: Boolean, timeoutMinutes: Int) {
        val at = backgroundedAt ?: return
        backgroundedAt = null
        if (!enabled || locked || timeoutMinutes <= 0) return
        if (now - at >= timeoutMinutes * 60_000L) lock()
    }

    fun shouldAutoPrompt(biometricUsable: Boolean, appResumed: Boolean, promptInFlight: Boolean): Boolean =
        locked && autoPromptArmed && biometricUsable && appResumed && !promptInFlight

    /** The automatic prompt was started: no other one for this lock event. */
    fun autoPromptStarted() { autoPromptArmed = false }
}
