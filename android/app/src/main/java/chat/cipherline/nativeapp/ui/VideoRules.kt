package chat.cipherline.nativeapp.ui

/** The viewer's gesture decisions, kept free of Compose so they can be unit-tested. */
internal object VideoRules {
    const val DISMISS_PX = 140f
    /** A vertical drag may start a swipe-to-dismiss only for a plain one-finger drag on the picture: not zoomed (fill), not a pinch, not the scrubber. */
    fun canStartDismiss(fill: Boolean, multi: Boolean, scrubbing: Boolean) = !fill && !multi && !scrubbing
    fun closeOnRelease(dragY: Float, cancelled: Boolean) = !cancelled && dragY > DISMISS_PX
    /** The fit/fill state after a pinch whose cumulative zoom factor was [zoom]. */
    fun fillAfterPinch(zoom: Float, fill: Boolean) = when { zoom > 1.08f -> true; zoom < 0.92f -> false; else -> fill }
}

/**
 * Players that outlive the list row that started them, keyed by message id. A row leaving the list (a scroll, or a
 * rotation that shrinks the composed window) parks its session here; the row composing for the same id adopts it
 * (same decoder, same position, same play state). At most [cap] stay parked; the oldest is released.
 */
internal class SessionHolder<T : Any>(private val cap: Int, private val release: (T) -> Unit) {
    private val map = LinkedHashMap<String, T>()
    val size get() = map.size
    fun park(id: String, s: T) {
        map.remove(id)?.takeIf { it !== s }?.let(release)
        map[id] = s
        while (map.size > cap) { val k = map.keys.first(); map.remove(k)?.let(release) }
    }
    fun adopt(id: String): T? = map.remove(id)
    fun isParked(id: String, s: T) = map[id] === s
    /** Release [s] if it is still parked under [id] (nobody adopted it). */
    fun releaseIfParked(id: String, s: T): Boolean { if (map[id] !== s) return false; map.remove(id); release(s); return true }
}
