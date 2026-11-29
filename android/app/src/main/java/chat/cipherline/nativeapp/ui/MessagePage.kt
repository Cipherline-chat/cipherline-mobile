package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.core.ClLog as Log
import chat.cipherline.nativeapp.core.Core
import java.util.concurrent.ConcurrentHashMap
import uniffi.cl_ffi.MessageFfi
import uniffi.cl_ffi.MessageStampFfi

/**
 * perf-2: the open thread's rows, read as a DELTA.
 *
 * Every event used to re-read the newest page (120 rows, more after scrolling back) from the core, shape all of it and send all of it across the
 * FFI to change one row. The core now stamps each row with a hash of everything the row is a function of (`messages_delta`, cl-ffi
 * `message_page.rs`); here we remember the stamp of each row we hold, send them back, and get only the rows that are new or changed. The rest
 * is taken from the list we already have, so the result is the same list a full read returns (proved in the core's tests against the old reader),
 * and unchanged rows keep their very same objects (Compose has nothing to re-compare; the segment cache hashes identical strings).
 *
 * Debug switch for A/B measurement: `adb shell setprop log.tag.CLPERF2OFF DEBUG` (then relaunch) restores the old full read and the old
 * one-reload-per-event behaviour.
 */
class MessagePage(
    /** The engine calls, injectable for the unit test. */
    private val delta: (String, String?, UInt, List<MessageStampFfi>) -> uniffi.cl_ffi.MessagePageFfi = { c, b, l, k -> Core.engine.messagesDelta(c, b, l, k) },
    private val full: (String, String?, UInt) -> List<MessageFfi> = { c, b, l -> Core.engine.messages(c, b, l) },
    private val on: Boolean = enabled,
    private val tracing: Boolean = trace,
) {
    private val stamps = ConcurrentHashMap<String, ULong>()

    /** The newest `limit` rows (or those before [before]), oldest first, merging [held] (the rows the caller shows now) with the core's delta. */
    fun read(conversationId: String, before: String?, limit: UInt, held: List<MessageFfi>): List<MessageFfi> {
        if (!on) return full(conversationId, before, limit)
        val known = ArrayList<MessageStampFfi>(held.size)
        for (m in held) stamps[m.id]?.let { known.add(MessageStampFfi(m.id, it)) }
        val t0 = if (tracing) android.os.SystemClock.elapsedRealtime() else 0L
        val page = delta(conversationId, before, limit, known)
        if (tracing) Log.d("CLMSGPAGE", "read rows=${page.rows.size}/${page.stamps.size} known=${known.size} core_us[pre,read,side,shape]=${page.timingUs} ffi_ms=${android.os.SystemClock.elapsedRealtime() - t0}")
        val fresh = HashMap<String, MessageFfi>(page.rows.size * 2 + 1)
        for (r in page.rows) fresh[r.id] = r
        val heldById = if (fresh.size < page.stamps.size) held.associateBy { it.id } else emptyMap()
        val out = ArrayList<MessageFfi>(page.stamps.size)
        for (s in page.stamps) {
            // Unreachable by the protocol (the core only skips what we sent a stamp for, and we only send stamps of rows we hold): if it
            // ever happens, a full read is always right.
            val row = fresh[s.id] ?: heldById[s.id] ?: run { stamps.clear(); return full(conversationId, before, limit) }
            out.add(row)
            stamps[s.id] = s.stamp
        }
        return out
    }

    /**
     * scroll-fix-2: a reload that keeps EVERY row the screen holds. The old reload asked for the newest `max(PAGE, held.size)` rows, so one arrival
     * moved the window one row newer and evicted the OLDEST held row; at the very top of a thread that shrank the list under the reader (the view
     * jumped, and with `reachedStart` already set nothing fetched the row back). The window is now sized from the oldest held row that still exists:
     * `depthOf(id)` = how many rows, counting from the newest, it takes to include it. [WINDOW_SLACK] extra rows are read so an arrival between the
     * depth query and the read cannot shift the window either, then everything older than that anchor row is trimmed off again (so the list never
     * grows by the slack). Rows older than the oldest held row come only from the older-page loader, never from a reload.
     */
    fun readWindow(conversationId: String, held: List<MessageFfi>, depthOf: (String) -> Int?): List<MessageFfi> {
        val plan = planWindow(held, depthOf)
        val rows = read(conversationId, null, plan.limit.toUInt(), held)
        return trimToAnchor(rows, plan.anchorId)
    }

    /** For tests: how many stamps are remembered. */
    internal fun remembered(): Int = stamps.size

    /** Forget stamps of rows that are no longer shown (keeps the map the size of the thread). */
    fun retain(shown: List<MessageFfi>) {
        if (stamps.size <= shown.size + 64) return
        val ids = HashSet<String>(shown.size * 2)
        for (m in shown) ids.add(m.id)
        stamps.keys.retainAll(ids)
    }

    companion object {
        /** Rows read beyond the anchor so arrivals racing the read cannot move the window; trimmed off again by [trimToAnchor]. */
        const val WINDOW_SLACK = 48
        /** How many of the oldest held rows are tried as the anchor (a deleted one has no depth; the next oldest is used). */
        const val ANCHOR_TRIES = 6
        const val PAGE_ROWS = 120

        class WindowPlan(val limit: Int, val anchorId: String?)

        /** How many rows to read and which held row bounds the window (null = no held row exists any more: plain `max(PAGE, held)`, nothing to trim). */
        fun planWindow(held: List<MessageFfi>, depthOf: (String) -> Int?, page: Int = PAGE_ROWS): WindowPlan {
            if (held.isEmpty()) return WindowPlan(page, null)
            for (i in 0 until minOf(ANCHOR_TRIES, held.size)) {
                val d = depthOf(held[i].id) ?: continue
                return WindowPlan(maxOf(page, d + WINDOW_SLACK), held[i].id)
            }
            return WindowPlan(maxOf(page, held.size), null)
        }

        /** Drop rows older than [anchorId] (the oldest held row that still exists). An anchor that is not in [rows] (it vanished in the race) trims nothing. */
        fun trimToAnchor(rows: List<MessageFfi>, anchorId: String?): List<MessageFfi> {
            if (anchorId == null) return rows
            val i = rows.indexOfFirst { it.id == anchorId }
            return if (i > 0) rows.subList(i, rows.size).toList() else rows
        }

        /** Off with `setprop log.tag.CLPERF2OFF DEBUG` (dev builds only matter: the property cannot be set on a user phone). */
        /** `setprop log.tag.CLMSGPAGE DEBUG`: one line per delta read (rows returned of rows on the page, time inside the core) and per triggering event. */
        val trace: Boolean by lazy { Log.isLoggable("CLMSGPAGE", Log.DEBUG) }
        val enabled: Boolean by lazy { !Log.isLoggable("CLPERF2OFF", Log.DEBUG) }
        /** After a reload, further events within this window fold into ONE more reload (a burst of events is one change to the screen). */
        const val COALESCE_MS = 120L
        /** How long the first event of a burst waits before reading, so the events that follow it within a few ms are folded into the same read. */
        const val LEAD_MS = 40L
    }
}
