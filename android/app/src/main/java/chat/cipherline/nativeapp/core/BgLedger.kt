package chat.cipherline.nativeapp.core

import android.content.Context

/**
 * bg-battery: where the ANDROID side of the background time went, per cause, for the last 24 hours. The core keeps its own ledger of the
 * socket, reconnects and requests (`bg_activity.rs`, Settings > Advanced > Troubleshooting); the things that keep the process alive from the
 * platform side were not counted anywhere: foreground services, push handling, WorkManager retries. Counters only (a key, how many times,
 * how many milliseconds): no chat, no person, no message. Stored on this phone, never sent.
 *
 * Keys: `fcm:wake` / `fcm:call` / ... (pushes received, by type), `wake_pass` (the handler ran: count + time; `wake_incomplete` = it did not
 * finish and a retry was queued), `retry_worker` (the WorkManager retry ran: count + time), `retry_gave_up` (the retry budget was spent),
 * `fgs:call` / `fgs:transfer` (a foreground service was up: milliseconds; count = starts).
 */
class BgLedger(private val keepHours: Int = 24) {
    private class Cell(var count: Long = 0, var ms: Long = 0)
    private val cells = LinkedHashMap<Pair<Long, String>, Cell>()

    private fun hourOf(ms: Long) = Math.floorDiv(ms, HOUR_MS)

    @Synchronized fun add(nowMs: Long, key: String, count: Long = 1, ms: Long = 0) {
        val c = cells.getOrPut(hourOf(nowMs) to key) { Cell() }
        c.count += count; c.ms += ms
        prune(nowMs)
    }

    /** Book `[fromMs, toMs)` as time of [key] to the hours it falls in (a span that crosses an hour is split). */
    @Synchronized fun addSpan(key: String, fromMs: Long, toMs: Long) {
        var at = fromMs
        while (at < toMs) {
            val end = minOf(toMs, (hourOf(at) + 1) * HOUR_MS)
            val c = cells.getOrPut(hourOf(at) to key) { Cell() }
            c.ms += end - at
            at = end
        }
        prune(toMs)
    }

    private fun prune(nowMs: Long) { val oldest = hourOf(nowMs) - keepHours; cells.keys.removeAll { it.first <= oldest } }

    /** (count, milliseconds) of [key] over the kept window ending at [nowMs]. */
    @Synchronized fun total(nowMs: Long, key: String): Pair<Long, Long> {
        val oldest = hourOf(nowMs) - keepHours
        var n = 0L; var ms = 0L
        for ((k, c) in cells) if (k.second == key && k.first > oldest) { n += c.count; ms += c.ms }
        return n to ms
    }

    /** Count of [key] in the clock hour that [nowMs] falls in (the retry budget). */
    @Synchronized fun countThisHour(nowMs: Long, key: String): Long = cells[hourOf(nowMs) to key]?.count ?: 0

    @Synchronized fun keys(nowMs: Long): List<String> {
        val oldest = hourOf(nowMs) - keepHours
        return cells.keys.filter { it.first > oldest }.map { it.second }.distinct().sorted()
    }

    /** One line per key, e.g. `wake_pass: 41 x, 2 min 10 s`. For the Troubleshooting page and its copy. */
    fun lines(nowMs: Long): List<String> = keys(nowMs).map { k ->
        val (n, ms) = total(nowMs, k)
        if (ms > 0) "$k: $n x, ${fmtDuration(ms)}" else "$k: $n x"
    }

    @Synchronized fun encode(): String = cells.entries.joinToString("\n") { (k, c) -> "${k.first}|${k.second}|${c.count}|${c.ms}" }

    companion object {
        const val HOUR_MS = 3_600_000L
        fun decode(s: String?): BgLedger {
            val l = BgLedger()
            for (line in s.orEmpty().lineSequence()) {
                val p = line.split('|')
                if (p.size != 4) continue
                val h = p[0].toLongOrNull() ?: continue; val c = p[2].toLongOrNull() ?: continue; val m = p[3].toLongOrNull() ?: continue
                l.cells[h to p[1]] = Cell(c, m)
            }
            return l
        }
        fun fmtDuration(ms: Long): String {
            val s = ms / 1000
            return when { s >= 3600 -> "${s / 3600} h ${(s % 3600) / 60} min"; s >= 60 -> "${s / 60} min ${s % 60} s"; else -> "$s s" }
        }
    }
}

/** The ledger of this phone, persisted (one small preferences string: a process killed a minute after a push still adds to the same totals). */
object BgLedgerStore {
    private const val PREFS = "cl_bg_ledger"
    private const val KEY = "v1"
    @Volatile private var ledger: BgLedger? = null
    private fun get(c: Context): BgLedger = ledger ?: synchronized(this) {
        ledger ?: BgLedger.decode(runCatching { c.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY, null) }.getOrNull()).also { ledger = it }
    }
    private fun save(c: Context) { runCatching { c.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(KEY, get(c).encode()).apply() } }

    fun note(c: Context, key: String, count: Long = 1, ms: Long = 0) { runCatching { get(c).add(System.currentTimeMillis(), key, count, ms); save(c) } }
    /** Time a foreground service (or similar) was up since [fromMs]; called from its watchdog tick and its end, with the previous mark as [fromMs]. */
    fun span(c: Context, key: String, fromMs: Long, toMs: Long) { runCatching { get(c).addSpan(key, fromMs, toMs); save(c) } }
    fun countThisHour(c: Context, key: String): Long = runCatching { get(c).countThisHour(System.currentTimeMillis(), key) }.getOrDefault(0)
    fun lines(c: Context): List<String> = runCatching { get(c).lines(System.currentTimeMillis()) }.getOrDefault(emptyList())
}
