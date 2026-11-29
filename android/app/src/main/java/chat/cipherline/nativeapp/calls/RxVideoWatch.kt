package chat.cipherline.nativeapp.calls

/**
 * Receive-side video health for ONE remote video track (share-rx lane). Pure logic — no Android
 * types — so it is checked by `android/tools/rxwatch-selftest.sh` without a device.
 *
 * Why it exists: a phone watching a desktop share showed a frozen / distorted picture and nothing
 * in the app noticed, because every layer below kept "working" (RTP arrived, the cryptor reported
 * OK once, the renderer kept the last frame). The stats that tell the truth are the decoder's:
 * bytes keep arriving while `framesDecoded` does not move (frames dropped by the frame cryptor on
 * a failed AES-GCM check, or a decoder that cannot keep up), or frames are dropped as fast as
 * they are decoded (a backlog). This class turns those counters, sampled every ~2 s, into
 * (a) a state the tile shows honestly and (b) an escalation: ask the SFU for a keyframe, then
 * resubscribe, then say plainly that the share cannot be shown here.
 *
 * Never "keep showing the last picture": a stalled track is covered, because a frame that was
 * decoded from partially decrypted data is exactly the distortion this lane is about.
 */
class RxVideoWatch(private val log: (String, Map<String, Any>) -> Unit = { _, _ -> }) {
    enum class State { Ok, Recovering, Unsupported }
    enum class Action { Nudge, Resubscribe }

    /** What the sampler feeds in: cumulative counters from one inbound-rtp video stats sample. */
    data class Counters(val atMs: Long, val bytes: Long, val framesDecoded: Long, val framesDropped: Long, val keyFramesDecoded: Long)

    data class Verdict(val state: State, val action: Action? = null, val backlog: Boolean = false)

    var state: State = State.Ok
        private set

    private var prev: Counters? = null
    private var progressAtMs = -1L          // last time framesDecoded moved
    private var bytesAtProgress = 0L
    private var stalledSinceMs = -1L
    private var nudges = 0
    private var resubs = 0
    private var lastActionAtMs = -1L
    private var seenFrame = false
    private var quietSinceMs = -1L
    private var backlogNow = false
    private var quietSteps = 0

    /** A decoder that decodes < this many frames per second while bytes flow is stalled. */
    private fun stalledNow(c: Counters): Boolean {
        val p = prev ?: return false
        val dtS = (c.atMs - p.atMs) / 1000.0
        if (dtS <= 0.2) return false
        val dec = c.framesDecoded - p.framesDecoded
        val drop = c.framesDropped - p.framesDropped
        // Backlog / overrun: frames are thrown away at least as fast as they are shown (hypothesis 3 in the lane brief).
        backlogNow = dec >= 0 && drop >= MIN_DROPS && drop >= dec * 2
        if (backlogNow) return true
        if (dec > 0) return false
        // Nothing decoded in this window. Only a stall when media is really arriving: a static screen
        // legitimately sends almost nothing, so require real bytes since the last decoded frame.
        val bytesSince = c.bytes - bytesAtProgress
        val rate = (c.bytes - p.bytes) / dtS   // bytes/s right now: a static screen trickles, a stuck 1080p share does not
        return (c.atMs - progressAtMs) >= STALL_AFTER_MS && bytesSince >= STALL_BYTES && rate >= STALL_RATE
    }

    fun observe(c: Counters): Verdict {
        val p = prev
        if (p == null || c.framesDecoded < p.framesDecoded || c.bytes < p.bytes) {
            // First sample, or the counters reset (resubscribe makes a new receiver): start over.
            // A resubscribe makes a new receiver, so the counters restart from zero. That is NOT recovery: the episode (when it
            // began, which steps were tried, what the tile says) carries on until frames really decode again.
            prev = c; progressAtMs = c.atMs; bytesAtProgress = c.bytes
            return Verdict(state)
        }
        if (c.framesDecoded > p.framesDecoded) { seenFrame = true }
        backlogNow = false
        val stalled = stalledNow(c)
        var action: Action? = null
        if (c.framesDecoded > p.framesDecoded && !stalled) {
            progressAtMs = c.atMs; bytesAtProgress = c.bytes
            if (stalledSinceMs >= 0 || state != State.Ok) {
                log("rx_recovered", mapOf("after_ms" to (c.atMs - stalledSinceMs).coerceAtLeast(0), "nudges" to nudges, "resubs" to resubs))
            }
            stalledSinceMs = -1; nudges = 0; resubs = 0; lastActionAtMs = -1
            if (state != State.Ok) setState(State.Ok, "decoding")
        } else if (stalled) {
            if (stalledSinceMs < 0) { stalledSinceMs = c.atMs; log("rx_stall", mapOf("dec" to (c.framesDecoded - p.framesDecoded), "drop" to (c.framesDropped - p.framesDropped), "bytes_kb" to ((c.bytes - bytesAtProgress) / 1024))) }
            val age = c.atMs - stalledSinceMs
            val sinceAction = if (lastActionAtMs < 0) Long.MAX_VALUE else c.atMs - lastActionAtMs
            // 1) keyframe (subscription toggle) → 2) resubscribe → 3) honest "can't be shown here".
            when {
                nudges == 0 -> { action = Action.Nudge; nudges++; lastActionAtMs = c.atMs }
                nudges == 1 && resubs == 0 && sinceAction >= STEP_MS -> { action = Action.Resubscribe; resubs++; lastActionAtMs = c.atMs }
                resubs == 1 && sinceAction >= STEP_MS && age >= GIVE_UP_MS -> { setState(State.Unsupported, "no_recovery") }
            }
            if (state == State.Ok && age >= COVER_AFTER_MS) setState(State.Recovering, "stalled")
        }
        // No bytes AT ALL for a while (the SFU forwards nothing: a lighter-copy layer the sharer switched off, a paused
        // dynacast layer). A static share is also quiet, so this only re-asks — it never covers the picture.
        if (c.bytes > p.bytes) { quietSinceMs = -1; quietSteps = 0 }
        else if (!stalled) {
            if (quietSinceMs < 0) quietSinceMs = c.atMs
            val q = c.atMs - quietSinceMs
            if (quietSteps == 0 && q >= QUIET_NUDGE_MS) { quietSteps = 1; action = Action.Nudge; log("rx_quiet", mapOf("ms" to q, "step" to 1)) }
            else if (quietSteps == 1 && q >= QUIET_RESUB_MS) { quietSteps = 2; action = Action.Resubscribe; log("rx_quiet", mapOf("ms" to q, "step" to 2)) }
        }
        prev = c
        return Verdict(state, action, stalled && backlogNow)
    }

    private fun setState(s: State, why: String) {
        if (s == state) return
        state = s
        log("rx_state", mapOf("s" to s.name.lowercase(), "why" to why))
    }

    /** A new track / new subscription: forget everything. */
    fun reset() { prev = null; progressAtMs = -1; stalledSinceMs = -1; nudges = 0; resubs = 0; lastActionAtMs = -1; state = State.Ok; seenFrame = false; quietSinceMs = -1; quietSteps = 0 }

    companion object {
        const val STALL_AFTER_MS = 2_000L
        const val STALL_BYTES = 24_000L
        const val STALL_RATE = 8_000.0
        const val MIN_DROPS = 8L
        const val COVER_AFTER_MS = 4_000L
        const val STEP_MS = 4_000L
        const val GIVE_UP_MS = 14_000L
        const val QUIET_NUDGE_MS = 6_000L
        const val QUIET_RESUB_MS = 14_000L
    }
}
