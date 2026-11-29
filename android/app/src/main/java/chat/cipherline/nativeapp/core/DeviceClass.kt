package chat.cipherline.nativeapp.core

import android.app.ActivityManager
import android.content.Context

/**
 * Which kind of phone this is, decided ONCE per process (perf-1). A low-end phone gets cheaper decoration (smaller image caches and
 * decodes, no live blur behind the nav pill, still avatar decorations, a 720p camera in "Auto"); a normal phone looks and behaves
 * exactly as before. Nothing here weakens security or message delivery: only memory ceilings and decorative work.
 *
 * Inputs (all from the platform, nothing hard-coded to a model):
 *  - `ActivityManager.isLowRamDevice` (Android Go / `ro.config.low_ram`: the OEM says this phone is short of memory), or
 *  - total RAM under [LOW_RAM_MB] (a 3 GB phone reports ~2.7-2.9 GB; a 4 GB phone ~3.6 GB), or
 *  - the per-app heap budget (`memoryClass`) under [LOW_HEAP_MB], or
 *  - 4 or fewer CPU cores AND under [MID_RAM_MB] of RAM (a slow, small phone; a 4-core 8 GB tablet is not low end).
 *
 * Debug overrides (dev-stack builds only, like every `log.tag` switch here), set before launch:
 *  `adb shell setprop log.tag.CLLOWEND DEBUG` forces low-end on, `setprop log.tag.CLNOLOWEND DEBUG` forces it off.
 */
object DeviceClass {
    const val LOW_RAM_MB = 3200
    const val MID_RAM_MB = 4600
    const val LOW_HEAP_MB = 192
    private const val SMALL_CORES = 4

    /** Pure rule, unit-tested. */
    fun decide(isLowRamDevice: Boolean, totalRamMb: Int, heapMb: Int, cores: Int): Boolean =
        isLowRamDevice || (totalRamMb in 1 until LOW_RAM_MB) || (heapMb in 1 until LOW_HEAP_MB) ||
            (cores in 1..SMALL_CORES && totalRamMb in 1 until MID_RAM_MB)

    @Volatile private var cached: Boolean? = null

    /** True on a low-end phone. Read anywhere; [init] (MainActivity) has decided it by the first frame, before that it reads false. */
    val lowEnd: Boolean get() = cached ?: false

    /** Idempotent. Cheap (two system-service reads). */
    fun init(context: Context) {
        if (cached != null) return
        cached = when {
            ClLog.isLoggable("CLNOLOWEND", ClLog.DEBUG) -> false
            ClLog.isLoggable("CLLOWEND", ClLog.DEBUG) -> true
            else -> runCatching {
                val am = context.applicationContext.getSystemService(ActivityManager::class.java)
                val mi = ActivityManager.MemoryInfo().also { am.getMemoryInfo(it) }
                decide(am.isLowRamDevice, (mi.totalMem / (1024 * 1024)).toInt(), am.memoryClass, Runtime.getRuntime().availableProcessors())
            }.getOrDefault(false)
        }
        ClLog.i("CLLOWEND", "lowEnd=$cached")
    }

    /** A memory ceiling for a cache: [normalBytes] on a normal phone, 40 % of it on a low-end one (the OS kills a big cache on a 2-3 GB phone before it evicts it). */
    fun cacheBytes(normalBytes: Int): Int = if (lowEnd) normalBytes * 2 / 5 else normalBytes

    /** [normal] on a normal phone, [low] on a low-end one. */
    fun <T> pick(normal: T, low: T): T = if (lowEnd) low else normal
}
