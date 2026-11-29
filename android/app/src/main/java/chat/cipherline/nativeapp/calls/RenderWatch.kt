package chat.cipherline.nativeapp.calls

/**
 * Decides what to do about a remote video tile whose track keeps DECODING while its renderer draws nothing (the owner's
 * "screenshare went blank after rotating / changing views", 2026-11-26: receive stats healthy — 30 fps, hw decoder, e2ee ok —
 * and a blank tile).
 *
 * Pure (no Android types) so the ladder is unit-tested; [RendererCache] feeds it observations once a second and carries out the
 * answer. One instance per track, kept by the cache so it survives the renderer being re-created.
 *
 * Why not the old probe (RendererCache.drawingSince + a `gen < 4` cap in CallVideoPicture): it (1) treated a renderer that is not
 * attached to any window as healthy (so a view left behind in a host that is gone — fullscreen closed, a layout swapped — was
 * never looked at again), and (2) gave up for good after four replacements per call, so a long session of rotating / switching
 * views eventually ran out of repairs. Here nothing is capped: after the quick rungs a repair is retried every [RETRY_MS].
 */
class RenderWatch {
    enum class Action {
        None,
        /** The view is parented in a host that is gone (not attached to a window): move it into this tile's host and re-add the sink. */
        Reclaim,
        /** Re-add the renderer to the track (a new sink binding + adaptive-stream visibility), keep the view. */
        Rebind,
        /** Throw the renderer (its EGL surface) away and build a new one. */
        Recreate,
    }

    private var stuckSince = -1L
    private var lastActionAt = Long.MIN_VALUE / 2
    private var rung = 0
    private var orphanTicks = 0

    /** Repairs done since the renderer last drew (0 once it draws again). */
    val repairs: Int get() = rung

    /**
     * @param attached the cached renderer view is attached to a window
     * @param hasView  a renderer view exists for the track
     * @param decodingFps frames per second the track is decoding (receive stats)
     * @param sinceDrawMs milliseconds since the renderer last drew a frame (or since it began being watched)
     */
    fun observe(now: Long, hasView: Boolean, attached: Boolean, decodingFps: Double, sinceDrawMs: Long): Action {
        // A view left behind in a host that is gone. Two ticks in a row, so a host still being attached on first composition is not "orphaned".
        if (hasView && !attached) {
            orphanTicks++
            if (orphanTicks >= ORPHAN_TICKS && now - lastActionAt >= COOLDOWN_MS) { lastActionAt = now; return Action.Reclaim }
            return Action.None
        }
        orphanTicks = 0
        val drawing = sinceDrawMs < STUCK_MS
        // A still picture (nothing new to decode) legitimately draws nothing; only a track that is decoding is held to account.
        if (drawing || decodingFps <= MIN_FPS) { stuckSince = -1; if (drawing) rung = 0; return Action.None }
        if (stuckSince < 0) stuckSince = now
        val wait = if (rung == 0) 0L else if (rung == 1) COOLDOWN_MS else RETRY_MS
        if (now - lastActionAt < wait) return Action.None
        lastActionAt = now
        val a = if (rung % 2 == 0) Action.Rebind else Action.Recreate
        rung++
        return a
    }

    companion object {
        const val STUCK_MS = 2_000L
        const val COOLDOWN_MS = 2_000L
        const val RETRY_MS = 8_000L
        const val ORPHAN_TICKS = 2
        const val MIN_FPS = 2.0
    }
}
