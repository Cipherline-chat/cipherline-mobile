package chat.cipherline.nativeapp.calls

/**
 * When the call may be in Picture-in-Picture, and WHAT it shows. Pure rules (no clock, no Android). The iPhone lane implements the
 * same spec separately (`ios/Cipherline/Calls/PipPolicy.swift`); the spec is written out in docs/handoff/android-call-2.md.
 *
 * PiP keeps somebody ELSE's picture visible outside the app. With no such picture it is a pointless window (the audio is already
 * covered by the ongoing-call notification), so it is allowed only while a REMOTE camera, or a REMOTE screen share this viewer has
 * started watching, is on. Our own camera or our own share never counts and never fills the window. An open window closes when
 * that stops being true.
 */
object PipPolicy {
    /** [remoteShares] = remote shares this viewer WATCHES (an unwatched share is a Watch card, not a picture). */
    fun allowed(remoteCameras: Int, remoteShares: Int): Boolean = remoteCameras > 0 || remoteShares > 0
    fun shouldClose(windowOpen: Boolean, allowed: Boolean): Boolean = windowOpen && !allowed

    /** How long "no remote picture" must last before an open window is closed (a reconnect blip is not the end of the video). */
    const val CLOSE_GRACE_MS = 1_500L
}

/**
 * Which video fills the PiP window (owner 2026-11-20). The rules, in order:
 *
 *  1. Candidates = remote cameras + remote screen shares the viewer is watching. Never the viewer's own camera / share.
 *     No candidate → null (no PiP at all).
 *  2. Rank: if any share is a candidate, only shares compete; otherwise cameras.
 *  3. A candidate "qualifies" the moment its owner has been speaking CONTINUOUSLY for [holdMs] (1 s). That moment is an event: the
 *     qualifying candidate takes over the window and keeps it until ANOTHER top-rank candidate qualifies (silence, or the current
 *     owner talking on, never hands it back). Several qualifying in the same update: the one whose run started last (it would
 *     have crossed the line last), ties by candidate order (first wins).
 *  4. When there is no valid current choice (start, the current one went away, or the rank changed because a share started /
 *     stopped): the owner who spoke most recently among the top-rank candidates (speaking now counts as now), else the first
 *     top-rank candidate in the given order. This keeps the first pick stable when nobody talks.
 *
 * "Speaking" is the caller's speaking signal (LiveKit's active-speaker flag, ignored while that person is muted). One run per
 * person: a person's camera and share share their speaking state. A run fires once; a person must stop and start again to
 * qualify again.
 */
class PipSelector(private val holdMs: Long = 1_000, private val maxSampleGapMs: Long = Long.MAX_VALUE) {
    enum class Kind { Share, Camera }
    data class Candidate(val owner: String, val kind: Kind) { val key get() = "$owner|${kind.name}" }

    /** person -> when their current continuous speaking run began. */
    private val runStart = HashMap<String, Long>()
    /** person -> the last moment of the current run that they were actually heard (see `activeAt` in [update]). */
    private val runLast = HashMap<String, Long>()
    private var lastUpdateAt = Long.MIN_VALUE
    /** people whose current run has already qualified (so it fires once). */
    private val fired = HashSet<String>()
    private val lastSpoke = HashMap<String, Long>()
    var current: Candidate? = null; private set

    /** A new call: forget everything. */
    fun reset() { runStart.clear(); runLast.clear(); fired.clear(); lastSpoke.clear(); current = null; lastUpdateAt = Long.MIN_VALUE }

    /**
     * [candidates] in a stable order (the call's own order); [speaking] = people speaking at [now]; [spoke] = optional last-spoke
     * times known from before this selector existed (the room's `lastSpokeAt`), merged with what it saw itself.
     */
    fun update(candidates: List<Candidate>, speaking: Set<String>, now: Long, spoke: Map<String, Long> = emptyMap(), activeAt: Map<String, Long> = emptyMap()): Candidate? {
        // Samples that stopped for longer than [maxSampleGapMs] (the window was not being evaluated, e.g. PiP closed): what happened in
        // between is unknown, so no run survives it. Without this, a run begun before the gap "continued" through it.
        if (lastUpdateAt != Long.MIN_VALUE && now - lastUpdateAt > maxSampleGapMs) { runStart.clear(); runLast.clear(); fired.clear() }
        lastUpdateAt = now
        for (id in runStart.keys.toList()) if (id !in speaking) { runStart.remove(id); runLast.remove(id); fired.remove(id) }
        // A run is measured on when the person was actually HEARD ([activeAt], the receive-side audio level), not on how long the SFU's
        // speaking flag stayed up: that flag is smoothed over two ~0.4 s intervals, so a 0.5 s burst keeps it up for ~1 s. Absent
        // = the sample time itself (flag only, no level available).
        for (id in speaking) { val at = (activeAt[id] ?: now).coerceAtMost(now); runStart.putIfAbsent(id, at); runLast[id] = maxOf(at, runLast[id] ?: at); lastSpoke[id] = maxOf(at, lastSpoke[id] ?: at) }
        for ((id, t) in spoke) if (t > 0 && t > (lastSpoke[id] ?: Long.MIN_VALUE)) lastSpoke[id] = t

        val top = if (candidates.any { it.kind == Kind.Share }) candidates.filter { it.kind == Kind.Share } else candidates
        // Runs that reach the hold now. Each fires once per run, whether or not its owner is a top candidate right now.
        val newlyQualified = speaking.filter { it !in fired && (runLast[it] ?: now) - (runStart[it] ?: now) >= holdMs }.toSet()
        fired.addAll(newlyQualified)
        if (top.isEmpty()) { current = null; return null }
        if (current != null && current !in top) current = null

        val takeover = top.withIndex().filter { it.value.owner in newlyQualified && it.value != current }
            .maxWithOrNull(compareBy<IndexedValue<Candidate>> { runStart[it.value.owner] ?: 0L }.thenByDescending { it.index })?.value
        if (takeover != null) { current = takeover; return takeover }

        if (current == null) {
            val recent = top.withIndex().filter { lastSpoke[it.value.owner] != null }
                .maxWithOrNull(compareBy<IndexedValue<Candidate>> { lastSpoke[it.value.owner]!! }.thenByDescending { it.index })?.value
            current = recent ?: top.first()
        }
        return current
    }
}
