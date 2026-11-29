package chat.cipherline.nativeapp.calls

/**
 * How THIS device's side of a call ends — one pure decision (mirror of core `calls/takeover.rs` `decide_end`;
 * docs/handoff/call-device-id.md).
 *
 * LiveKit identifies a participant by user id, so when another device of the account joins the same call it drops
 * this one with `DUPLICATE_IDENTITY`. This device must then close quietly and LOCALLY: a leave request carries
 * `x-device-id` and the server reads it as the account leaving, which would kick the device that just took over.
 * A leave goes out only for a deliberate hang-up of a call this device is in.
 */
object CallEndPlan {
    data class Plan(
        /** Stop media, end the system call, clear the UI and the core's call state. */
        val teardown: Boolean,
        /** Send the leave / end request. Only ever true for [Cause.UserLeave] of a call we are in. */
        val sendLeave: Boolean,
        /** Keep the rejoin record and show the "You were disconnected" banner. */
        val offerRejoin: Boolean,
        /** A neutral one-line notice ("Title: message"), or null to close silently. */
        val notice: String?,
    )

    enum class Cause { UserLeave, DuplicateIdentity, TakenOverElsewhere, ConnectionLost }

    /** Desktop's wording (`callDisconnectReasons.ts`, DUPLICATE_IDENTITY) in the "Title: message" shape the notice line uses. */
    const val CONTINUED_ELSEWHERE_NOTICE = "Answered on another device: This call was answered on one of your other devices."

    /** LiveKit's `DisconnectReason.name` (null = not known) → why the room ended. Everything but DUPLICATE_IDENTITY is a lost connection. */
    fun causeOfLiveKitReason(reasonName: String?): Cause =
        if (reasonName?.trim().equals("DUPLICATE_IDENTITY", ignoreCase = true)) Cause.DuplicateIdentity else Cause.ConnectionLost

    /** [inCall] = this device is in THAT call right now (joined, not already torn down). */
    fun plan(cause: Cause, inCall: Boolean): Plan {
        if (!inCall) return Plan(teardown = false, sendLeave = false, offerRejoin = false, notice = null)
        return when (cause) {
            Cause.UserLeave -> Plan(teardown = true, sendLeave = true, offerRejoin = false, notice = null)
            Cause.DuplicateIdentity, Cause.TakenOverElsewhere -> Plan(teardown = true, sendLeave = false, offerRejoin = false, notice = CONTINUED_ELSEWHERE_NOTICE)
            Cause.ConnectionLost -> Plan(teardown = true, sendLeave = false, offerRejoin = true, notice = null)
        }
    }

    /** The id the core knows the call by: the session / call id, or the CHANNEL id for a legacy voice channel. */
    fun coreId(src: CallManager.Source, roomId: String): String = when (src) {
        is CallManager.Source.Voice -> src.channelId
        else -> roomId
    }
}
