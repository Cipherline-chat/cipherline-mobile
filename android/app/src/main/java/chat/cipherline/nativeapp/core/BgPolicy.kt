package chat.cipherline.nativeapp.core

/**
 * bg-battery: the lifecycle policies that keep a service or a retry from outliving its purpose. Pure, so JVM tests can show that a
 * backgrounded app stops doing the thing.
 */

/** True once [busy] has been false for [graceMs] in a row (a service whose purpose is gone). */
class IdleWatch(private val graceMs: Long) {
    private var since: Long? = null
    fun shouldStop(busy: Boolean, nowMs: Long): Boolean {
        if (busy) { since = null; return false }
        val s = since ?: nowMs.also { since = it }
        return nowMs - s >= graceMs
    }
}

/**
 * True once the bytes of a transfer have not moved for [stallMs]. The core already ends a paused / reconnecting transfer after 15 minutes
 * (`pause_cap`); this is the platform's own backstop, so a core that never reports the end (or a phase stuck in `transferring`) cannot keep a
 * foreground service, a CPU wake lock and a full-power Wi-Fi lock up for hours.
 */
class StallWatch(private val stallMs: Long) {
    private var bytes = -1L
    private var movedAt = 0L
    fun stalled(bytesDone: Long, nowMs: Long): Boolean {
        if (bytes < 0 || bytesDone != bytes) { bytes = bytesDone; movedAt = nowMs; return false }
        return nowMs - movedAt >= stallMs
    }
}

object ServiceWatch {
    /** A call service with no call (or call setup) behind it for this long is an orphan: it stops itself. Ample for the Securing -> InCall hand-over. */
    const val CALL_ORPHAN_GRACE_MS = 20_000L
    /** A history-transfer service whose byte count has not moved for this long stops (the core's own pause cap is 15 min). */
    const val TRANSFER_STALL_MS = 20 * 60_000L
    /** The watchdog's tick (it also books the service's time to the ledger). Only runs while a foreground service is up. */
    const val TICK_MS = 30_000L
    /** Wake lock lease for a history transfer: renewed while bytes move, so a stuck one lets go in this long instead of 2 hours. */
    const val TRANSFER_LOCK_MS = 30 * 60_000L
}

/**
 * The persisted guard behind a push wake ([WakeRetry]). A pass that could not finish is queued again, but not without end: each push
 * re-arms the guard, so on a network that is "connected" yet aborts every socket (the OS aborts, error 103) a busy account used to
 * run up to eight full ~40-request passes after EVERY push.
 */
object WakeRetryPolicy {
    /** Attempts of one guard (the first run counts as 1). */
    const val MAX_ATTEMPTS = 3
    const val BACKOFF_S = 60L
    /** Retry-worker runs per clock hour, over all guards. Past it the retry gives up; the next push, the next foreground or the socket repairs it. */
    const val HOURLY_RUNS = 6

    enum class Before { Run, SkipForeground, GiveUp }
    enum class After { Done, Retry, GiveUp }

    /** Before a retry run: [attempt] is 1 for the guard's first run. Nothing runs while the app is on screen, past the attempt cap, or past the hour budget. */
    fun before(attempt: Int, runsThisHour: Long, appOnScreen: Boolean): Before = when {
        appOnScreen -> Before.SkipForeground
        attempt > MAX_ATTEMPTS || runsThisHour >= HOURLY_RUNS -> Before.GiveUp
        else -> Before.Run
    }

    /** After a run that is already counted in [runsThisHour]: done, run again later, or stop. */
    fun after(complete: Boolean, attempt: Int, runsThisHour: Long): After = when {
        complete -> After.Done
        attempt >= MAX_ATTEMPTS || runsThisHour >= HOURLY_RUNS -> After.GiveUp
        else -> After.Retry
    }
}
