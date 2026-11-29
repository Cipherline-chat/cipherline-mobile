package chat.cipherline.nativeapp.core

import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap

/**
 * A byte-bounded, least-recently-used map of decoded pictures (perf-1). Avatars, server icons and banners used to sit in unbounded
 * `ConcurrentHashMap`s for the whole session: a 300-member roster is ~75 MB of 256 px avatars, a dozen servers' full-size banners another
 * ~35 MB, and none of it was ever released (a 2-3 GB phone's OS kills the app instead). Eviction is invisible: a reader that finds nothing
 * simply loads the picture again from the core's own encrypted cache.
 * LruCache is internally synchronized, so this is safe from any thread.
 */
class BoundedImages(maxBytes: Int) {
    private val lru = object : LruCache<String, ImageBitmap>(maxBytes.coerceAtLeast(1)) {
        override fun sizeOf(key: String, value: ImageBitmap): Int = value.asAndroidBitmap().allocationByteCount.coerceAtLeast(1)
    }
    operator fun get(key: String): ImageBitmap? = lru.get(key)
    operator fun set(key: String, value: ImageBitmap) { lru.put(key, value) }
    fun remove(key: String) { lru.remove(key) }
    fun clear() { lru.evictAll() }
    val sizeBytes: Int get() = lru.size()
}
