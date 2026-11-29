package chat.cipherline.nativeapp.ui

import uniffi.cl_ffi.LinkRangeFfi
import uniffi.cl_ffi.LongMessageFfi
import uniffi.cl_ffi.MessageStyleFfi

/**
 * scroll-perf: the pure, text-only answers a message row needs from the core (screen-reader text, "long message" preview, emoji-only scale, message
 * style, link and emoji ranges), cached by their input and warmable OFF the main thread.
 *
 * Why: a row's first composition used to make 6-10 FFI calls on the main thread (each lowers a string into a Rust buffer, parses, lifts the answer), and
 * only two of them (`formatMessage`, `chatSegments`) were cached. A fling brings 2-3 new rows into a frame, so the calls landed in the same frame as
 * the row's text layout. Every function here is a pure function of its argument (same text -> same answer, whichever thread asks), so a cache hit
 * returns exactly what the call would have; [RowWarm] fills the cache for the rows around the viewport before they are scrolled to.
 */
internal object RowFacts {
    /** A bounded access-ordered cache; null answers are cached too (a null `longMessage` means "not long"). */
    private class Lru<K : Any, V>(private val max: Int) {
        private class Box<V>(val v: V)
        private val map = object : LinkedHashMap<K, Box<V>>(256, 0.75f, true) {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<K, Box<V>>?) = size > max
        }
        fun get(k: K, compute: () -> V): V {
            synchronized(map) { map[k]?.let { return it.v } }
            // (tracer) a miss computed ON the main thread is a core call the warm-up did not get to in time
            val t0 = if (ScrollPerf.on && android.os.Looper.myLooper() === android.os.Looper.getMainLooper()) System.nanoTime() else 0L
            val v = compute()
            if (t0 != 0L) ScrollPerf.record("miss.main", (System.nanoTime() - t0) / 1000)
            synchronized(map) { map[k] = Box(v) }
            return v
        }
        fun peek(k: K): Boolean = synchronized(map) { map.containsKey(k) }
        fun peekValue(k: K): V? = synchronized(map) { map[k]?.v }
        fun put(k: K, v: V) { synchronized(map) { map[k] = Box(v) } }
        fun clear() = synchronized(map) { map.clear() }
    }

    private val display = Lru<String, String>(1500)
    private val long = Lru<String, LongMessageFfi?>(1500)
    private val jumbo = Lru<String, Float>(2500)
    private val style = Lru<String, MessageStyleFfi>(1500)
    private val links = Lru<String, List<LinkRangeFfi>>(2500)
    private val spans = Lru<String, List<LinkRangeFfi>>(2500)

    /** `displayText` (mention tokens as `@Name`) for a screen reader. */
    fun display(text: String): String = display.get(text) { displayText(text) }
    fun longMessage(raw: String): LongMessageFfi? = long.get(raw) { uniffi.cl_ffi.longMessage(raw) }
    /** The emoji-only scale (1 = ordinary text). */
    fun jumbo(raw: String): Float = jumbo.get(raw) { uniffi.cl_ffi.emojiJumboScale(raw) }
    fun messageStyle(contentJson: String): MessageStyleFfi = style.get(contentJson) { uniffi.cl_ffi.messageStyle(contentJson) }
    fun findLinks(text: String): List<LinkRangeFfi> = links.get(text) { uniffi.cl_ffi.findLinks(text) }
    fun emojiSpans(text: String): List<LinkRangeFfi> = spans.get(text) { uniffi.cl_ffi.emojiSpans(text) }

    /**
     * Does a message's rendered segments depend on the emoji / channel lists (so a changed list must re-resolve them)? `chatSegments` reads only the
     * text, the viewer, the server's channel list (for `channel_refs` pills) and the content's `channel_refs`; it never looks at the emoji lists. So only a
     * server message that carries `channel_refs` needs the list version in its cache key / recomposition. (`PersonalEmojis.version` is bumped by EVERY
     * message event; keying every mention / emoji message on it re-parsed and recomposed them all on each arrival: ~25 FFI parses per message.)
     */
    fun needsListVersion(serverId: String?, contentJson: String?): Boolean = serverId != null && contentJson != null && contentJson.contains("channel_refs")

    /** Is this text's first-composition work already done? (for the tracer and the tests) */
    fun warm(raw: String): Boolean = long.peek(raw) && jumbo.peek(raw)

    fun clear() { display.clear(); long.clear(); jumbo.clear(); style.clear(); links.clear(); spans.clear() }

    // ── "does this message ping me": live state (roles, keywords), so a warmed answer is only trusted for a few seconds ────────────────────────
    private class Ping(val at: Long, val v: Boolean)
    private val pings = Lru<String, Ping>(1500)
    private const val PING_TTL_MS = 15_000L

    /** [compute] is the real check. An answer computed (usually by the warmer) within the last [PING_TTL_MS] is reused; otherwise it is computed now. */
    fun pinged(key: String, compute: () -> Boolean): Boolean {
        val now = android.os.SystemClock.elapsedRealtime()
        pings.peekValue(key)?.let { if (now - it.at <= PING_TTL_MS) return it.v }
        val v = compute()
        pings.put(key, Ping(now, v))
        return v
    }
}
