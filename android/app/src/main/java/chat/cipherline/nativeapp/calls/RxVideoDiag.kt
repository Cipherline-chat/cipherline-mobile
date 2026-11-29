package chat.cipherline.nativeapp.calls

/**
 * Receive-side video evidence for the call-problem report (share-rx lane) — the `call_events`
 * section the API already accepts (`payload.call_events`: `[{t_s, event, detail}]`, newest 300,
 * snake_case event names, ≤12 scalar detail keys; apps/api diagnostics/call-events.ts). A small
 * interface on purpose: the diagnostics lane's call-quality summary can adopt it (`snapshot()`),
 * or replace `toCallEventsJson()` with its own structure — nothing else reads this.
 *
 * Privacy: scalars and fixed words only. People are `p1`, `p2`… per call (never an identity,
 * name or id), tracks are `cam` / `share`. No content, no URLs, no SDP beyond the codec name and
 * H.264 profile-level-id.
 */
object RxVideoDiag {
    class Event(val atMs: Long, val name: String, val detail: Map<String, Any>)

    private val lock = Any()
    private val events = ArrayDeque<Event>()
    private val people = LinkedHashMap<String, String>()
    private val lastPerTrack = LinkedHashMap<String, Long>()
    /** Injectable for the self-test. */
    @Volatile var clock: () -> Long = { System.currentTimeMillis() }
    var logSink: (String) -> Unit = {}

    const val MAX_TIMELINE = 120
    const val MAX_SAMPLES_PER_TRACK = 24
    const val SAMPLE_EVERY_MS = 5_000L

    fun reset() = synchronized(lock) { events.clear(); people.clear(); lastPerTrack.clear() }

    /** `p1`, `p2`… — stable for this call, meaningless outside it. */
    fun person(identity: String): String = synchronized(lock) { people.getOrPut(identity) { "p${people.size + 1}" } }

    fun event(name: String, detail: Map<String, Any> = emptyMap()) {
        val e = Event(clock(), name, detail.filterKeys { KEY.matches(it) })
        synchronized(lock) {
            events.addLast(e)
            // Timeline events and samples share one deque; trim timeline-style entries oldest first, keeping samples bounded below.
            while (events.size > MAX_TIMELINE + MAX_SAMPLES_PER_TRACK * 6) events.removeFirst()
        }
        logSink("$name ${e.detail}")
    }

    /** One stats sample for a track; kept at most every [SAMPLE_EVERY_MS] per track (two rows: identity of the stream, then counters). */
    fun sample(trackKey: String, identity: String, share: Boolean, s: CallStats.Stream, kbps: Int?, e2ee: String?) {
        val rx = s.rx ?: return
        val now = clock()
        synchronized(lock) {
            val last = lastPerTrack[trackKey]
            if (last != null && now - last < SAMPLE_EVERY_MS) return
            lastPerTrack[trackKey] = now
        }
        val codec = (rx.mime ?: s.codec)?.substringAfter('/')?.lowercase() ?: "unknown"
        val prof = Regex("profile-level-id=([0-9a-fA-F]{6})").find(rx.fmtp ?: "")?.groupValues?.get(1)?.lowercase()
        val d = LinkedHashMap<String, Any>()
        d["k"] = if (share) "share" else "cam"; d["p"] = person(identity); d["codec"] = codec
        if (prof != null) d["prof"] = prof
        rx.decoder?.let { d["impl"] = it.take(40).replace(Regex("[^A-Za-z0-9_.-]"), "_") }
        rx.powerEfficient?.let { d["hw"] = it }
        s.width?.let { d["w"] = it }; s.height?.let { d["h"] = it }
        s.fps?.let { d["fps"] = Math.round(it * 10) / 10.0 }
        kbps?.let { d["kbps"] = it }
        rx.jitterBufferMs?.let { d["jb_ms"] = Math.round(it) }
        event("rx_video", d)
        val c = LinkedHashMap<String, Any>()
        c["k"] = d["k"]!!; c["p"] = d["p"]!!
        c["rcv"] = rx.framesReceived; c["dec"] = rx.framesDecoded; c["drp"] = rx.framesDropped; c["key"] = rx.keyFramesDecoded
        c["pli"] = rx.pli; c["nack"] = rx.nack; c["frz"] = rx.freezeCount
        s.packetsLost?.let { c["lost"] = it }
        e2ee?.let { c["e2ee"] = it }
        event("rx_video_ctr", c)
    }

    /** Oldest-first entries as the API wants them; `t_s` = seconds before [nowMs] (≤ 0), like every other report row. */
    fun toCallEventsJson(nowMs: Long = clock()): String? {
        val list = synchronized(lock) { events.toList() }
        if (list.isEmpty()) return null
        return list.takeLast(300).joinToString(prefix = "[", postfix = "]", separator = ",") { e ->
            val t = Math.round((minOf(0L, e.atMs - nowMs)) / 100.0) / 10.0
            val det = e.detail.entries.take(12).joinToString(",") { (k, v) -> "\"$k\":" + when (v) { is Boolean, is Int, is Long -> v.toString(); is Double -> if (v.isFinite()) v.toString() else "0"; else -> "\"" + v.toString().replace("\\", "").replace("\"", "'").take(40) + "\"" } }
            "{\"t_s\":$t,\"event\":\"${e.name}\"" + (if (det.isEmpty()) "" else ",\"detail\":{$det}") + "}"
        }
    }

    fun snapshot(): List<Event> = synchronized(lock) { events.toList() }

    private val KEY = Regex("^[a-z][a-z0-9_]{0,31}$")
}
