package chat.cipherline.nativeapp.ui

/**
 * The PIN-attempt throttle (security review L-5), as pure data so it can be tested on a plain JVM and stored as one
 * short string. The old counter lived in memory: force-stopping the app gave five fresh guesses, so a 4-digit PIN fell
 * in hours. Now the failure count and the lockout deadline are persisted and the wait grows exponentially.
 *
 *  - The first [FREE_ATTEMPTS] wrong PINs are free; every wrong PIN after that locks entry for 30 s x 2^(n-5), capped at 1 h.
 *  - The count only goes back to zero on a successful unlock.
 *  - The deadline is on the MONOTONIC clock (elapsedRealtime), so changing the wall clock never shortens it. Monotonic
 *    time restarts at a reboot, so a lockout found after a reboot (or after any sign the clocks disagree) is restarted
 *    in full: stricter than the original, never looser.
 */
data class ThrottleState(
    val failures: Int = 0,
    /** elapsedRealtime at which entry opens again; 0 = not locked out. */
    val untilElapsed: Long = 0,
    /** elapsedRealtime when this state was written (a later reading that is SMALLER means the device rebooted). */
    val writtenElapsed: Long = 0,
    /** Approximate wall-clock time of boot (now - elapsedRealtime) when written; a big difference means reboot or clock change. */
    val bootWall: Long = 0,
    val durationMs: Long = 0,
)

object PinThrottle {
    const val FREE_ATTEMPTS = 5
    const val BASE_MS = 30_000L
    const val MAX_MS = 3_600_000L
    private const val BOOT_TOLERANCE_MS = 120_000L

    fun lockoutFor(failures: Int): Long =
        if (failures < FREE_ATTEMPTS) 0 else minOf(MAX_MS, BASE_MS shl minOf(failures - FREE_ATTEMPTS, 12))

    fun onFailure(s: ThrottleState, nowElapsed: Long, bootWall: Long): ThrottleState {
        val f = s.failures + 1
        val d = lockoutFor(f)
        return ThrottleState(f, if (d > 0) nowElapsed + d else 0, nowElapsed, bootWall, d)
    }

    /** Milliseconds of lockout left at this reading (0 = may try). */
    fun remainingMs(s: ThrottleState, nowElapsed: Long, bootWall: Long): Long {
        if (s.untilElapsed == 0L) return 0
        return if (sameBoot(s, nowElapsed, bootWall)) (s.untilElapsed - nowElapsed).coerceIn(0, s.durationMs) else s.durationMs
    }

    /** A state read back from storage: a lockout that survived a reboot is re-anchored to start now, in full. */
    fun reanchor(s: ThrottleState, nowElapsed: Long, bootWall: Long): ThrottleState =
        if (s.untilElapsed == 0L || sameBoot(s, nowElapsed, bootWall)) s else s.copy(untilElapsed = nowElapsed + s.durationMs, writtenElapsed = nowElapsed, bootWall = bootWall)

    private fun sameBoot(s: ThrottleState, nowElapsed: Long, bootWall: Long) = nowElapsed >= s.writtenElapsed && kotlin.math.abs(bootWall - s.bootWall) <= BOOT_TOLERANCE_MS

    fun encode(s: ThrottleState) = "${s.failures}|${s.untilElapsed}|${s.writtenElapsed}|${s.bootWall}|${s.durationMs}"
    /** Unreadable / tampered text parses to the MOST cautious reading rather than to "no failures". */
    fun decode(t: String?): ThrottleState {
        if (t == null) return ThrottleState()
        val p = t.split('|').map { it.toLongOrNull() }
        if (p.size != 5 || p.any { it == null || it < 0 }) return ThrottleState(failures = FREE_ATTEMPTS, untilElapsed = 1, writtenElapsed = Long.MAX_VALUE, bootWall = -1_000_000_000, durationMs = BASE_MS)
        return ThrottleState(p[0]!!.coerceAtMost(1_000).toInt(), p[1]!!, p[2]!!, p[3]!!, p[4]!!.coerceAtMost(MAX_MS))
    }
}
