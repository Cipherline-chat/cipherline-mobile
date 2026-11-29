package chat.cipherline.nativeapp.calls

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Other people's custom entrance sounds that reached this device in a call, VERIFIED (core receiver: AES-GCM, hash == id,
 * id == their server personalization, decodes, listener gain measured), keyed by content id (desktop `receivedCache.ts`).
 * In memory only, on purpose: an LRU of 32 (<= 64 KB each as WebM) that dies with the app; nothing someone else sent is
 * written to disk, the next call transfers it again. [waitFor] gives a transfer already under way a bounded moment to land.
 */
object ReceivedSounds {
    class Sound(val id: String, val pcm: ShortArray, val rate: Int, val gain: Double)
    private const val MAX = 32
    private val entries = LinkedHashMap<String, Sound>()
    private val waiters = HashMap<String, MutableList<CompletableDeferred<Sound?>>>()

    @Synchronized fun has(id: String) = entries.containsKey(id)

    @Synchronized fun get(id: String): Sound? = entries.remove(id)?.also { entries[id] = it }

    fun put(s: Sound) {
        val w: List<CompletableDeferred<Sound?>>
        synchronized(this) {
            if (entries.containsKey(s.id)) return
            entries[s.id] = s
            while (entries.size > MAX) entries.remove(entries.keys.first())
            w = waiters.remove(s.id).orEmpty()
        }
        w.forEach { it.complete(s) }
    }

    /** The sound if cached now, else whatever lands within [timeoutMs], else null. */
    suspend fun waitFor(id: String, timeoutMs: Long): Sound? {
        get(id)?.let { return it }
        if (timeoutMs <= 0) return null
        val d = CompletableDeferred<Sound?>()
        synchronized(this) { waiters.getOrPut(id) { mutableListOf() }.add(d) }
        val r = withTimeoutOrNull(timeoutMs) { d.await() }
        synchronized(this) { waiters[id]?.remove(d); if (waiters[id]?.isEmpty() == true) waiters.remove(id) }
        return r
    }

    fun clear() {
        val w: List<CompletableDeferred<Sound?>>
        synchronized(this) { entries.clear(); w = waiters.values.flatten(); waiters.clear() }
        w.forEach { it.complete(null) }
    }
}
