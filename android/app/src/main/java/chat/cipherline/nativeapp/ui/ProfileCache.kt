package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import uniffi.cl_ffi.UserProfileFfi

/**
 * Desktop `utils/profileCache.ts` — session cache + prefetch for the profile page (SOC-058). The last answer per person renders
 * the page at once on a re-open (stale-while-revalidate: it is only re-fetched when older than [FRESH_MS]); a press or a menu
 * opening on a person prefetches them, bounded like desktop's token bucket so a list can never spend the shared request budget.
 * Memory first; per viewer, dropped on an account switch. ui-4 (owner 2026-11-17: "profile badges can take a while to
 * load"): a miss falls back to the card the CORE stored on the last fetch (`profileCached`: the encrypted store, bio
 * and presence stripped — they still have no business on disk), so name, Pro, level and badges paint with the card;
 * [fetch] revalidates with ONE request (it used to be two: `profile` and the raw card, one after the other).
 */
object ProfileCache {
    class Entry(val profile: UserProfileFfi, val extra: JSONObject?, val at: Long)

    const val FRESH_MS = 20_000L
    private const val MAX = 40
    /** A prefetch is a bet: at most one per this long, dropped (not queued) when over. */
    private const val PREFETCH_GAP_MS = 2_500L
    private val map = object : LinkedHashMap<String, Entry>(16, 0.75f, true) { override fun removeEldestEntry(e: MutableMap.MutableEntry<String, Entry>?) = size > MAX }
    private val inflight = HashSet<String>()
    private var lastPrefetch = 0L

    @Synchronized fun peek(id: String): Entry? = map[id] ?: stored(id)?.also { map[id] = it }
    /** The core's stored card (a single local row read); `at = 0`, so it is never "fresh" and always revalidated. */
    private fun stored(id: String): Entry? = runCatching { Core.engine.profileCached(id) }.getOrNull()
        ?.let { c -> Entry(c.profile, runCatching { JSONObject(c.rawJson) }.getOrNull(), 0L) }

    /** The profile and its raw card in one request (core stores it for next time); null on failure. */
    suspend fun fetch(id: String): Entry? = withContext(Dispatchers.IO) {
        val c = runCatching { Core.engine.profileWithCard(id) }.getOrNull() ?: return@withContext null
        put(id, c.profile, runCatching { JSONObject(c.rawJson) }.getOrNull())
        peek(id)
    }
    @Synchronized fun put(id: String, profile: UserProfileFfi, extra: JSONObject?) { map[id] = Entry(profile, extra ?: map[id]?.extra, System.currentTimeMillis()) }
    @Synchronized fun invalidate(id: String) { map.remove(id) }
    @Synchronized fun clear() { map.clear(); inflight.clear() }
    fun fresh(e: Entry?) = e != null && System.currentTimeMillis() - e.at < FRESH_MS

    /** Warm the page for [id]: the profile and its raw card, and the banner picture (cached by the core's image store). */
    suspend fun prefetch(id: String, immediate: Boolean = false) {
        val now = System.currentTimeMillis()
        synchronized(this) {
            if (fresh(map[id]) || id in inflight) return
            if (!immediate && now - lastPrefetch < PREFETCH_GAP_MS) return
            lastPrefetch = now; inflight.add(id)
        }
        try {
            withContext(Dispatchers.IO) {
                val p = fetch(id)?.profile ?: return@withContext
                p.bannerId?.let { runCatching { Core.engine.profileImage(it) } }
            }
        } finally { synchronized(this) { inflight.remove(id) } }
    }
}
