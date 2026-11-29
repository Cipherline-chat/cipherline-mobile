package chat.cipherline.nativeapp.calls

/**
 * calls-3 follow-up (the owner's two reports: `self-camera` published and "sending" for 50 s / 200 s while he saw a dead camera).
 * A published, enabled camera track whose capturer delivers no frames is the failure — no error callback ever fires for it. The
 * camera watchdog therefore judges the FRAMES themselves (PictureProcessor.lastFrameAt, every captured frame passes through it).
 * Pure, unit-tested.
 */
object CameraHealth {
    enum class Verdict { Ok, Starting, Dead }
    /** No frame for this long (after the start grace) = dead. */
    const val STALE_MS = 3_000L
    /** A camera just (re)started may take this long for its first frame. */
    const val START_GRACE_MS = 5_000L

    fun verdict(nowMs: Long, lastFrameAtMs: Long, startedAtMs: Long, graceMs: Long = START_GRACE_MS, staleMs: Long = STALE_MS): Verdict = when {
        lastFrameAtMs > 0 && lastFrameAtMs >= startedAtMs - staleMs && nowMs - lastFrameAtMs <= staleMs -> Verdict.Ok
        nowMs - startedAtMs < graceMs -> Verdict.Starting
        else -> Verdict.Dead
    }
}
