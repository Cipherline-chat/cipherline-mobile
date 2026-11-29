package chat.cipherline.nativeapp.ui

import android.content.Context
import androidx.compose.ui.text.buildAnnotatedString
import chat.cipherline.nativeapp.core.ClLog as Log
import chat.cipherline.nativeapp.core.Core
import java.util.concurrent.atomic.AtomicLong
import uniffi.cl_ffi.MessageFfi

/**
 * scroll-perf: do a text row's first-composition core calls BEFORE the row scrolls into view, on a background thread (see [RowFacts]).
 * It runs the same cached calls, in the same order and with the same arguments, as `MessageRow` / `MessageText` / `LongMessageBody`, so the row finds
 * every answer in a cache. A miss (this warm-up guessed an argument differently, or has not got there yet) costs exactly what it cost before.
 */
internal object RowWarm {
    val warmed = AtomicLong()
    /** A/B switch for the measurements (dev builds only matter: the property cannot be set on a user phone): `setprop log.tag.CLNOWARM DEBUG` = no warm-up. */
    val off: Boolean by lazy { chat.cipherline.nativeapp.BuildConfig.IS_DEV && Log.isLoggable("CLNOWARM", Log.DEBUG) }

    /** Does this message ping the viewer? (the row's own check, also used by the warm-up). DMs: the core's rule is plain substring tests, done here without a core call. */
    fun pingsMe(m: MessageFfi, serverId: String?): Boolean {
        if (m.kind != "text") return false
        val raw = m.bodyRaw ?: ""
        return if (serverId != null) RowFacts.pinged("${m.id}:${raw.hashCode()}") { Core.engine.channelPingsMe(serverId, raw) }  // also a role you hold / a keyword
        else Core.me?.let { raw.contains("@everyone") || raw.contains("@here") || raw.contains("<@u:$it:") } == true
    }

    /** Rows already warmed (id + a hash of the text it was warmed for): the scroll-position effect re-visits the same rows on every position change. */
    private val done = object : LinkedHashMap<String, Boolean>(512, 0.75f, true) { override fun removeEldestEntry(e: MutableMap.MutableEntry<String, Boolean>?) = size > 1500 }
    private fun firstTime(key: String): Boolean = synchronized(done) { if (done.containsKey(key)) false else { done[key] = true; true } }
    fun forget() = synchronized(done) { done.clear() }

    fun warmRow(m: MessageFfi, me: String?, serverId: String?, context: Context, roleColors: Map<String, String>) {
        if (m.placeholder) return
        if (m.kind != "text") return
        // The list version only matters for a message with channel refs (RowFacts.needsListVersion); it is part of what was warmed.
        val v = if (RowFacts.needsListVersion(serverId, m.contentJson)) PersonalEmojis.version.intValue else 0
        if (!firstTime("${m.id}:${(m.bodyRaw ?: m.bodyText ?: "").hashCode()}:$v")) return
        m.bodyText?.let(RowFacts::display)
        pingsMe(m, serverId)
        val text = m.bodyText ?: ""
        val raw = m.bodyRaw ?: text
        m.contentJson?.let { runCatching { RowFacts.messageStyle(it) } }
        val long = RowFacts.longMessage(raw)
        if (long == null) RowFacts.jumbo(raw)
        val shown = if (long != null) long.preview + "…" else raw
        val fmt = FormattedCache.get(shown, long != null)
        if (fmt.plain) {
            val plain = fmt.plainText
            val segs = ChatSegmentCache.get(plain, me, serverId, m.contentJson, v)
            val jumbo = RowFacts.jumbo(plain) > 1f
            buildAnnotatedString {
                appendChatSegments(segs, context, roleColors)
                if (!jumbo) RowFacts.emojiSpans(toAnnotatedString().text)
            }
        } else {
            for (b in fmt.blocks) for (r in b.runs) {
                if (r.code || r.link != 0u) continue
                val segs = ChatSegmentCache.get(r.text, me, serverId, m.contentJson, v)
                buildAnnotatedString { appendChatSegments(segs, context, roleColors) }
            }
        }
        warmed.incrementAndGet()
    }
}

/** Counters and timings for `setprop log.tag.CLSCROLLPERF DEBUG` (then relaunch); silent otherwise. One summary line every 2 s while anything happened. */
internal object ScrollPerf {
    val on: Boolean by lazy { Log.isLoggable("CLSCROLLPERF", Log.DEBUG) }
    @JvmField var rows = 0
    private var started = false
    private val sums = HashMap<String, LongArray>()   // name -> [count, total us, max us]

    fun row() { if (on) rows++ }

    inline fun <T> timed(name: String, block: () -> T): T {
        if (!on) return block()
        val t0 = System.nanoTime()
        try { return block() } finally { record(name, (System.nanoTime() - t0) / 1000) }
    }

    fun record(name: String, us: Long) {
        synchronized(sums) {
            val a = sums.getOrPut(name) { LongArray(3) }
            a[0]++; a[1] += us; if (us > a[2]) a[2] = us
        }
        ensureFlusher()
    }

    private fun ensureFlusher() {
        synchronized(this) {
            if (started) return
            started = true
            Thread({
                while (true) {
                    Thread.sleep(2000)
                    val line = synchronized(sums) {
                        val s = sums.entries.sortedBy { it.key }.joinToString(" ") { (k, a) -> "$k=${a[0]}x/${a[1] / 1000}ms/max${a[2] / 1000}ms" }
                        sums.clear(); s
                    }
                    val r = rows; rows = 0
                    if (line.isNotEmpty() || r > 0) Log.d("CLSCROLLPERF", "rowComposes=$r warmed=${RowWarm.warmed.getAndSet(0)} $line")
                }
            }, "clscrollperf").apply { isDaemon = true }.start()
        }
    }
}
