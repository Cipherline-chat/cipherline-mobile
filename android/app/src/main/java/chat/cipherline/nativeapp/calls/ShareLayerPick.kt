package chat.cipherline.nativeapp.calls

import kotlin.math.roundToInt

/**
 * Which simulcast layer of a WATCHED screen share this phone asks the SFU for (calls-4, owner report: a 3440x1440 ~77 fps / 24 Mbit/s share
 * on a phone, a third of the frames dropped). Port of desktop `pickShareLayer` (utils/remoteVideoQuality.ts): the sharer publishes
 * [lighter copy (<= 720p, <= 30 fps), full] and a viewer takes the lighter one unless the picture it shows needs more pixels than that
 * copy covers. A phone shows the share at ~1000 px wide in portrait, so the full layer is almost always several times more than it can
 * display; fullscreen (where people pinch and read text) keeps the full layer, exactly like desktop's focused tile.
 *
 * Pure (layers are plain short-side numbers, ascending) so every rule is a unit test. The "copy may be switched off by the sharer, and a
 * viewer asking for it then gets 0 kbit/s" trap (shareLowLayer.ts / [ShareTracks]) is handled by the caller's fallback, not here.
 */
object ShareLayerPick {
    /** Desktop `UPSCALE_TOLERANCE`: a layer covers a view up to 15 % bigger than its own short side. */
    const val UPSCALE_TOLERANCE = 1.15
    /** Desktop `HYSTERESIS`: stepping down needs the view to be clearly smaller (15 % under the switch point). */
    const val HYSTERESIS = 0.85

    /**
     * Index (into [shorts], ascending) of the layer to ask for. [need] = short side, in device pixels, of the picture as shown (null =
     * unknown: the full layer, as before). [fullscreen] = the fullscreen viewer: always the top. [current] = the layer asked for now.
     * [dataSaver] = Settings "Data saver": always the lowest.
     */
    fun pick(shorts: List<Int>, need: Int?, fullscreen: Boolean, current: Int? = null, dataSaver: Boolean = false): Int {
        if (shorts.size <= 1) return 0
        val top = shorts.size - 1
        if (dataSaver) return 0
        if (fullscreen || need == null) return top
        fun covers(i: Int, n: Int) = (shorts[i] * UPSCALE_TOLERANCE).roundToInt() >= n
        val smallest = shorts.indices.firstOrNull { covers(it, need) } ?: top
        // Hysteresis: a layer already in use is kept until the view is clearly smaller than what the layer below covers.
        if (current != null && current in 0..top && current > smallest) {
            val below = current - 1
            if (need > (shorts[below] * UPSCALE_TOLERANCE * HYSTERESIS).roundToInt()) return current
        }
        return smallest
    }

    /** Short side, in device pixels, of a [aspect] (w / h) picture letterboxed (fit) into a [viewW] x [viewH] view. */
    fun need(viewW: Int, viewH: Int, aspect: Float?): Int? {
        if (viewW <= 0 || viewH <= 0) return null
        val a = aspect?.takeIf { it > 0.01f } ?: return minOf(viewW, viewH)
        val shownW = minOf(viewW.toFloat(), viewH * a)
        val shownH = shownW / a
        return minOf(shownW, shownH).roundToInt()
    }
}
