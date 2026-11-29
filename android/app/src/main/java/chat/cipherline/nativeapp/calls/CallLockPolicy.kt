package chat.cipherline.nativeapp.calls

/**
 * What the in-app Screen Lock allows from OS surfaces that do not go through the app's own UI (security review A-05 / L-8): the headset
 * / media button and the ongoing-call notification's Mute / Unmute. They mirror the on-screen buttons exactly:
 *  - the ringing notification's Answer is queued until the app is unlocked (`PendingActions.answer`), so a headset press does the same;
 *  - Decline, Hang up and turning the mic OFF reveal nothing and open nothing, so they stay available;
 *  - turning the mic ON (a locked phone must not start listening) needs the phone unlocked.
 */
object CallLockPolicy {
    /** A headset answer may accept the call directly only when the lock is not up; otherwise it is queued behind the unlock. */
    fun answerImmediately(locked: Boolean, micPermitted: Boolean): Boolean = !locked && micPermitted

    /** Whether the mic may be set to [wantOn] from outside the app's own UI. */
    fun micChangeAllowed(wantOn: Boolean, locked: Boolean): Boolean = !wantOn || !locked
}
