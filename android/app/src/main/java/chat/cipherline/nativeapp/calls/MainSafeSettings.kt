package chat.cipherline.nativeapp.calls

import android.os.Looper
import android.os.SystemClock
import chat.cipherline.nativeapp.core.Core
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/**
 * Engine settings for call code that may run on the UI thread (composition, tile callbacks): a main-thread read NEVER calls the
 * engine (docs/handoff/perf-clean.md rule; the tracer counted 86 `setting` calls on the UI thread in one short call). It answers
 * from a small cache and refreshes the entry on IO when it is older than [TTL_MS]; the first read of a key (nothing cached) answers
 * `null` (= the caller's default) and loads it in the background, so [warm] is called when a call starts. Off the main thread the
 * engine is read directly and the cache is updated. A setting changed in Settings is seen by the next main-thread read after at
 * most [TTL_MS] (a call's settings are read again when the call is created, on IO).
 */
internal object MainSafeSettings {
    private const val TTL_MS = 3_000L
    private class Entry(val value: String?, val at: Long)
    private val cache = ConcurrentHashMap<String, Entry>()
    private val loading = ConcurrentHashMap.newKeySet<String>()
    private val io = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private fun load(key: String): String? {
        val v = runCatching { Core.engine.setting(key) }.getOrNull()
        cache[key] = Entry(v, SystemClock.elapsedRealtime())
        return v
    }

    fun get(key: String): String? {
        if (Looper.myLooper() != Looper.getMainLooper()) return load(key)
        val e = cache[key]
        if (e == null || SystemClock.elapsedRealtime() - e.at > TTL_MS) {
            if (loading.add(key)) io.launch { try { load(key) } finally { loading.remove(key) } }
        }
        return e?.value
    }

    /** Write a setting without an engine call on the caller's thread; the cache sees it at once. */
    fun set(key: String, value: String?) {
        cache[key] = Entry(value, SystemClock.elapsedRealtime())
        io.launch { runCatching { Core.engine.setSetting(key, value) } }
    }

    /** Load keys ahead of the first main-thread read (call join). */
    fun warm(vararg keys: String) { io.launch { keys.forEach { load(it) } } }
}
