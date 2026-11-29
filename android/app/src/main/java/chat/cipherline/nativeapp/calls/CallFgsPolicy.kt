package chat.cipherline.nativeapp.calls

/**
 * callservice-fgs: pure decisions behind [CallService]'s foreground contract. Android kills the app
 * ("Context.startForegroundService() did not then call Service.startForeground()") unless EVERY
 * `startForegroundService` is followed by a successful `startForeground` within seconds, and also when the service is
 * stopped before that call ran. Kept free of Android types so it is JVM-testable.
 */
object CallFgsPolicy {
    // ServiceInfo.FOREGROUND_SERVICE_TYPE_* values (compile-time constants, copied so JVM tests need no Android stubs).
    const val TYPE_NONE = 0
    const val TYPE_CAMERA = 0x40
    const val TYPE_MICROPHONE = 0x80
    const val TYPE_SHORT_SERVICE = 0x800

    /**
     * The `startForeground` types to try, best first. Every non-empty entry is only listed when its prerequisite is held NOW
     * (RECORD_AUDIO for microphone, CAMERA for camera: Android 14+ throws SecurityException otherwise). The LAST entry is
     * always a type with no prerequisite at all (short service on 14+, none before), so a start can still be satisfied when
     * the richer types are refused (app not visible, permission revoked): the richer types are added later by a re-start.
     */
    fun attempts(sdk: Int, camera: Boolean, micGranted: Boolean, camGranted: Boolean): List<Int> {
        val floor = if (sdk >= 34) TYPE_SHORT_SERVICE else TYPE_NONE
        if (sdk < 30) return listOf(TYPE_NONE)
        val rich = (if (micGranted) TYPE_MICROPHONE else 0) or (if (camera && camGranted) TYPE_CAMERA else 0)
        return if (rich != 0) listOf(rich, floor).distinct() else listOf(floor)
    }

    /** True when [type] is the no-prerequisite floor, i.e. the service is up but not yet carrying the microphone. */
    fun isDegraded(sdk: Int, type: Int): Boolean = sdk >= 30 && (type and TYPE_MICROPHONE) == 0
}

/**
 * Orders the start/stop requests so a stop can never destroy the service between `startForegroundService` and its
 * `startForeground` (the other half of the crash). One start is "in flight" from [requestStart] until [commandForegrounded].
 * A [requestStop] with a start in flight is deferred: the service foregrounds first, then stops itself.
 */
class FgsGate {
    enum class Stop { NOTHING, NOW, DEFERRED }

    private var inFlight = 0
    private var running = false
    private var stopWanted = false

    @Synchronized fun requestStart() { inFlight++; stopWanted = false }

    /** A `startForegroundService` call that threw: nothing will arrive, so the start is no longer in flight. */
    @Synchronized fun startRefused() { if (inFlight > 0) inFlight-- }

    /** Called from onStartCommand right AFTER startForeground was attempted. Returns true when the service must stop now. */
    @Synchronized fun commandForegrounded(): Boolean {
        if (inFlight > 0) inFlight--
        running = true
        val stop = stopWanted && inFlight == 0
        if (stop) { stopWanted = false; running = false }
        return stop
    }

    @Synchronized fun requestStop(): Stop = when {
        inFlight > 0 -> { stopWanted = true; Stop.DEFERRED }
        running -> { running = false; Stop.NOW }
        else -> Stop.NOTHING
    }

    /** onDestroy: whatever was in flight is gone. */
    @Synchronized fun destroyed() { inFlight = 0; running = false; stopWanted = false }
}

/**
 * callservice-fgs: the same contract for the history-transfer service ([chat.cipherline.nativeapp.near.TransferService], dataSync).
 * Android 15 caps dataSync at 6 hours per 24 h (reset when the app is visible) and calls `onTimeout`, after which the service must
 * stop within seconds. A transfer outliving that keeps running in-process while the app is visible; [shouldStart] lets a later
 * state change bring the service back (when Android allows it) without hammering a refusing system.
 */
object TransferFgsPolicy {
    const val TYPE_DATA_SYNC = 0x1

    /** dataSync first (needs nothing but the manifest type + permission); the floor if the quota is spent or it is refused. */
    fun attempts(sdk: Int): List<Int> {
        val floor = if (sdk >= 34) CallFgsPolicy.TYPE_SHORT_SERVICE else CallFgsPolicy.TYPE_NONE
        return if (sdk >= 29) listOf(TYPE_DATA_SYNC, floor).distinct() else listOf(CallFgsPolicy.TYPE_NONE)
    }

    const val RETRY_BACKOFF_MS = 30_000L

    /** Start (again) only while the transfer is live, no service is up, and the last refusal is not fresh. */
    fun shouldStart(keep: Boolean, running: Boolean, nowMs: Long, lastRefusedMs: Long): Boolean =
        keep && !running && (lastRefusedMs == 0L || nowMs - lastRefusedMs >= RETRY_BACKOFF_MS)
}
