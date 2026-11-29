package chat.cipherline.nativeapp.ui

import android.os.Looper
import android.os.SystemClock
import chat.cipherline.nativeapp.core.ClLog as Log
import java.util.concurrent.ConcurrentHashMap

/**
 * Debug-only performance probes, silent unless enabled BEFORE the app starts:
 * `adb shell setprop log.tag.CLPERF DEBUG` then relaunch. scripts/dev/perf-idle.sh reads them.
 *
 *  `CLPERF main-slow <ms> <frames…>`   a main-thread message ran longer than [SLOW_MS]; the stack sampled while it ran
 *                                      (an `uniffi.cl_ffi` frame = an FFI call on the UI thread — a bug when > 8 ms)
 *  `CLPERF events <name>=<n> …`         engine events delivered in the last 5 s (an idle app should say almost nothing)
 */
object PerfWatch {
    private const val TAG = "CLPERF"
    private const val SLOW_MS = 8L
    private const val LOG_MS = 16L   // two frames: anything below is not worth a line
    val on: Boolean = Log.isLoggable(TAG, Log.DEBUG)

    @Volatile private var msgStart = 0L
    private val counts = ConcurrentHashMap<String, Int>()

    private val samples = java.util.concurrent.ConcurrentLinkedQueue<String>()

    private fun summarise(took: Long): String {
        val all = samples.toList(); samples.clear()
        if (all.isEmpty()) return "$took ms (no sample)"
        // The most common sampled stack wins: a blocked FFI call shows up in nearly every sample, noise in one.
        val top = all.groupingBy { it }.eachCount().maxByOrNull { it.value }!!
        return "$took ms [${top.value}/${all.size} samples] ${top.key}"
    }

    fun start() {
        if (!on) return
        val main = Looper.getMainLooper()
        main.setMessageLogging { line ->
            if (line.startsWith(">>>>>")) { samples.clear(); msgStart = SystemClock.uptimeMillis() }
            else if (line.startsWith("<<<<<")) {
                val took = SystemClock.uptimeMillis() - msgStart
                if (msgStart != 0L && took >= LOG_MS) Log.d(TAG, "main-slow " + summarise(took))
                msgStart = 0L
            }
        }
        Thread({
            while (true) {
                Thread.sleep(3)
                val s = msgStart
                if (s != 0L && SystemClock.uptimeMillis() - s > SLOW_MS) {
                    val st = main.thread.stackTrace
                    val frames = st.filter { it.className.startsWith("uniffi.") || it.className.startsWith("chat.cipherline") }.take(5)
                    samples.add(frames.joinToString(" < ") { "${it.className.substringAfterLast('.')}.${it.methodName}:${it.lineNumber}" }.ifEmpty { st.take(3).joinToString(" < ") { "${it.className.substringAfterLast('.')}.${it.methodName}" } })
                }
            }
        }, "clperf-watch").apply { isDaemon = true }.start()
        Thread({
            while (true) {
                Thread.sleep(5000)
                if (counts.isNotEmpty()) {
                    Log.d(TAG, "events " + counts.entries.sortedByDescending { it.value }.joinToString(" ") { "${it.key}=${it.value}" })
                    counts.clear()
                }
            }
        }, "clperf-events").apply { isDaemon = true }.start()
    }

    /** Full audit mode (`setprop log.tag.CLCALLS DEBUG`, then relaunch): every NON-suspend engine call made ON THE MAIN THREAD is
     *  logged once per 5 s as `CLCALLS <Method> x<count> <total ms> max <ms> from <caller frame>`. Wraps the engine in a proxy. */
    val calls: Boolean = Log.isLoggable("CLCALLS", Log.DEBUG)
    private class CallStat(var n: Int = 0, var total: Long = 0, var max: Long = 0)
    private val callStats = ConcurrentHashMap<String, CallStat>()
    private val offStats = ConcurrentHashMap<String, CallStat>()
    private var callsFlusher = false
    @Suppress("UNCHECKED_CAST")
    fun <T : Any> traceCalls(real: T, iface: Class<T>): T {
        val main = Looper.getMainLooper().thread
        synchronized(this) {
            if (!callsFlusher) {
                callsFlusher = true
                Thread({
                    while (true) {
                        Thread.sleep(5000)
                        val snap = callStats.entries.toList(); callStats.clear()
                        for ((k, v) in snap.sortedByDescending { it.value.total }) synchronized(v) { Log.d("CLCALLS", "$k x${v.n} ${v.total} ms max ${v.max}") }
                        // perf-1: the same for every OTHER thread (IO / Default): per method, so a slow or chatty read off the UI thread shows too.
                        val off = offStats.entries.toList(); offStats.clear()
                        for ((k, v) in off.sortedByDescending { it.value.total }.take(25)) synchronized(v) { Log.d("CLCALLS-IO", "$k x${v.n} ${v.total} ms max ${v.max}") }
                    }
                }, "clcalls-flush").apply { isDaemon = true }.start()
            }
        }
        return java.lang.reflect.Proxy.newProxyInstance(iface.classLoader, arrayOf(iface)) { _, m, args ->
            val onMain = Thread.currentThread() === main && m.parameterTypes.lastOrNull()?.name != "kotlin.coroutines.Continuation"
            val t0 = SystemClock.uptimeMillis()
            try { if (args == null) m.invoke(real) else m.invoke(real, *args) }
            catch (e: java.lang.reflect.InvocationTargetException) { throw e.targetException }
            finally {
                if (!onMain && Thread.currentThread() !== main && m.parameterTypes.lastOrNull()?.name != "kotlin.coroutines.Continuation") {
                    val ms = SystemClock.uptimeMillis() - t0
                    val st = offStats.getOrPut(m.name) { CallStat() }
                    synchronized(st) { st.n++; st.total += ms; if (ms > st.max) st.max = ms }
                }
                if (onMain) {
                    val ms = SystemClock.uptimeMillis() - t0
                    val caller = Throwable().stackTrace.firstOrNull { it.className.startsWith("chat.cipherline") && !it.className.contains("PerfWatch") }
                    val key = "${m.name} from ${caller?.let { "${it.className.substringAfterLast('.')}:${it.lineNumber}" } ?: "?"}"
                    val st = callStats.getOrPut(key) { CallStat() }
                    synchronized(st) { st.n++; st.total += ms; if (ms > st.max) st.max = ms }
                }
            }
        } as T
    }

    /** `CLPERF mark <what> <ms>`: a timed block on the UI thread (cold-start accounting). */
    fun mark(what: String, startedAt: Long) { if (on) Log.d(TAG, "mark $what ${SystemClock.uptimeMillis() - startedAt} ms") }

    fun event(e: Any) { if (on) counts.merge(e::class.java.simpleName, 1, Int::plus) }
}
