package chat.cipherline.nativeapp.calls

/**
 * Is the call this phone thinks it is in REALLY live? (ghost-call-confirm; Swift twin `CallLiveness.swift`.)
 *
 * "Leave Current Call?" used to fire whenever the state enum said InCall / Securing. The enum can outlive the call: a
 * `call:ended` / `huddle:call_destroyed` event missed while the app slept, a Securing attempt whose coroutine died, a LiveKit
 * room that already ended. Asking someone to leave a call they are not in is the bug; the question may be asked only when
 * something real backs the state AND the server has not said the call is over.
 */
object CallLiveness {
    /** Longest the "is it still running?" server look may delay the prompt; no answer in time = unknown = ask. */
    const val SERVER_CHECK_MS = 2_500L
    /** A room stuck in "Reconnecting" this long is a lost connection (LiveKit normally says so itself; this is the backstop). */
    const val RECONNECT_GRACE_MS = 90_000L
    /** A call joined this recently may not be in the server's list yet: an absent entry proves nothing. */
    const val FRESH_JOIN_MS = 10_000L

    /**
     * Local backing for the state. [securing]: a join attempt is meant to be running, so a dead attempt ([attemptRunning] false)
     * leaves a Securing that can never finish. In a call: the room must not already be over ([roomEnded]).
     */
    fun backed(securing: Boolean, attemptRunning: Boolean, roomEnded: Boolean): Boolean =
        if (securing) attemptRunning else !roomEnded

    /** DM / group: the server's active call of the conversation ([activeCallId], null = none is running) is the one we are in. */
    fun dmAlive(activeCallId: String?, myCallId: String): Boolean =
        activeCallId != null && activeCallId.equals(myCallId, ignoreCase = true)

    /**
     * Calls channel: null = unknown. A list we could not refresh, or a call we joined moments ago, proves nothing; only a FRESH list
     * that lacks the call says it is over.
     */
    fun huddleAlive(refreshed: Boolean, listed: Boolean, connectedAgoMs: Long): Boolean? = when {
        !refreshed -> null
        listed -> true
        connectedAgoMs < FRESH_JOIN_MS -> null
        else -> false
    }

    /** Ask "Leave Current Call?" only when the state is backed and the server has not said the call is over (unknown = ask). */
    fun mustAsk(backed: Boolean, serverAlive: Boolean?): Boolean = backed && serverAlive != false
}
