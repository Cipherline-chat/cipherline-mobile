package chat.cipherline.nativeapp.core

/**
 * gif-freeze: what an animated picture a PEER sent us (GIF attachment, KLIPY / link-embed GIF, saved GIF, sticker, animated emoji) may cost
 * before a platform decoder is allowed to touch it. `ImageGuard` already refuses absurd STILL sizes; an ANIMATION is worse: the decoder keeps a
 * full-canvas buffer (and a restore buffer) per animation, and it walks every frame, so a 108-byte GIF that declares a 10000 x 9000 canvas asks
 * for ~720 MB of native memory, and a 1080p GIF of 3000 frames is hours of decode work for a bubble of 300 dp.
 *
 * Everything here reads HEADERS and block lengths only (pure Kotlin, no LZW, no bitmap): safe on any thread, unit-testable on the JVM.
 * The caps mirror the core's display decoder (`cl_sync::animated_crop`: [MAX_SIDE] = SOURCE_MAX_SIDE, [MAX_FRAMES] = MAX_SOURCE_FRAMES,
 * [MAX_BYTES] = INPUT_MAX_BYTES, [MAX_WORK_PIXELS] = DISPLAY_WORK_MAX_PIXELS) so the two phones refuse the same files.
 */
object AnimationGuard {
    /** Encoded size above which a picture is never animated (desktop's attachment auto-play ceiling is far higher; a phone is not a desktop). */
    const val MAX_BYTES = 25L * 1024 * 1024
    /** Longest canvas side we decode at all (still or animated). */
    const val MAX_SIDE = 4096
    /** A canvas above this still shows its first frame but never plays (4K UHD = 8.3 MP = ~33 MB per frame buffer). */
    const val MAX_CANVAS_PIXELS = 8_388_608L
    /** A GIF canvas above this is not even decoded for its first frame (Skia's Wuffs codec allocates the whole canvas): 4096 x 4096. */
    const val MAX_STILL_CANVAS_PIXELS = 16_777_216L
    /** Frames walked per loop (parity with the core: 600). More = the first frame only, tagged "GIF". */
    const val MAX_FRAMES = 600
    /** canvas pixels x frames decoded per loop: 400 M = 1080p x 192 frames (the 600-frame cap binds first below 0.7 MP). */
    const val MAX_WORK_PIXELS = 400_000_000L

    enum class Plan {
        /** Decode the frames and play them. */
        ANIMATE,
        /** Show the first frame only (tagged "GIF"): over a budget but a still is cheap. */
        STILL,
        /** Decode nothing, not even a first frame: draw the "GIF" placeholder. */
        REFUSE,
        /** Not an animation at all (one frame / another format): the ordinary still path. */
        NOT_ANIMATED,
    }

    class Verdict(val plan: Plan, val reason: String, val width: Int = 0, val height: Int = 0, val frames: Int = 0)

    /** Walk a GIF's blocks (never its LZW data) for the logical-screen size and the frame count, stopping at [stopAt] frames. Null = not a GIF. */
    fun scanGif(b: ByteArray, stopAt: Int = MAX_FRAMES + 1): Triple<Int, Int, Int>? {
        if (b.size < 13 || b[0] != 'G'.code.toByte() || b[1] != 'I'.code.toByte() || b[2] != 'F'.code.toByte() || b[3] != '8'.code.toByte()) return null
        fun u8(i: Int) = b[i].toInt() and 0xFF
        fun le16(i: Int) = u8(i) or (u8(i + 1) shl 8)
        val w = le16(6); val h = le16(8)
        val flags = u8(10)
        var i = 13
        if (flags and 0x80 != 0) i += 3 * (1 shl ((flags and 7) + 1))
        var frames = 0
        // Sub-blocks: length byte, that many bytes, ... a zero length ends the chain. A length that runs off the end is a truncated file.
        fun skipSubBlocks(): Boolean {
            while (i < b.size) {
                val n = u8(i)
                if (n == 0) { i++; return true }
                i += 1 + n
            }
            return false
        }
        while (i < b.size && frames < stopAt) {
            when (u8(i)) {
                0x3B -> break
                0x21 -> { i += 2; if (i > b.size || !skipSubBlocks()) break }
                0x2C -> {
                    if (i + 10 > b.size) break
                    val lf = u8(i + 9)
                    i += 10
                    if (lf and 0x80 != 0) i += 3 * (1 shl ((lf and 7) + 1))
                    i += 1   // LZW minimum code size
                    if (i > b.size || !skipSubBlocks()) break
                    frames++
                }
                else -> break   // not a block we know: stop (the platform decoder will reject the file; we have counted what is sound)
            }
        }
        return Triple(w, h, frames)
    }

    private fun tag(b: ByteArray, o: Int, s: String) = o + s.length <= b.size && s.indices.all { b[o + it] == s[it].code.toByte() }

    /** Animated WebP: ANMF chunks counted without decoding pixels. */
    private fun webpFrames(b: ByteArray, stopAt: Int): Int {
        var o = 12; var n = 0
        while (o + 8 <= b.size && n < stopAt) {
            val size = (b[o + 4].toLong() and 255) or ((b[o + 5].toLong() and 255) shl 8) or ((b[o + 6].toLong() and 255) shl 16) or ((b[o + 7].toLong() and 255) shl 24)
            if (tag(b, o, "ANMF")) n++
            val next = o.toLong() + 8 + size + (size and 1)
            if (next > b.size) break
            o = next.toInt()
        }
        return n
    }

    /** APNG: `acTL`'s num_frames (the first u32 of the chunk) before the first IDAT. */
    private fun apngFrames(b: ByteArray): Int {
        var o = 8
        while (o + 12 <= b.size) {
            val len = ((b[o].toLong() and 255) shl 24) or ((b[o + 1].toLong() and 255) shl 16) or ((b[o + 2].toLong() and 255) shl 8) or (b[o + 3].toLong() and 255)
            if (tag(b, o + 4, "acTL") && o + 12 <= b.size) {
                val v = ((b[o + 8].toLong() and 255) shl 24) or ((b[o + 9].toLong() and 255) shl 16) or ((b[o + 10].toLong() and 255) shl 8) or (b[o + 11].toLong() and 255)
                return v.coerceIn(0, Int.MAX_VALUE.toLong()).toInt()
            }
            if (tag(b, o + 4, "IDAT") || len > b.size) return 0
            o += 12 + len.toInt()
        }
        return 0
    }

    /** Pure budget rule over the facts above (tested directly). */
    fun judge(bytes: Long, w: Int, h: Int, frames: Int): Verdict {
        if (frames < 2) return Verdict(Plan.NOT_ANIMATED, "single frame", w, h, frames)
        if (w < 1 || h < 1) return Verdict(Plan.REFUSE, "empty canvas", w, h, frames)
        val px = w.toLong() * h
        if (w > MAX_SIDE || h > MAX_SIDE || px > MAX_STILL_CANVAS_PIXELS) return Verdict(Plan.REFUSE, "canvas ${w}x$h is too large to decode", w, h, frames)
        if (bytes > MAX_BYTES) return Verdict(Plan.STILL, "file is larger than ${MAX_BYTES shr 20} MB", w, h, frames)
        if (px > MAX_CANVAS_PIXELS) return Verdict(Plan.STILL, "canvas ${w}x$h is too large to play", w, h, frames)
        if (frames > MAX_FRAMES) return Verdict(Plan.STILL, "more than $MAX_FRAMES frames", w, h, frames)
        if (px * frames > MAX_WORK_PIXELS) return Verdict(Plan.STILL, "too much work per loop", w, h, frames)
        return Verdict(Plan.ANIMATE, "within budget", w, h, frames)
    }

    /** The plan for [b]: reads headers only. Anything unrecognised is [Plan.NOT_ANIMATED] (the ordinary `ImageGuard` path decides). */
    fun plan(b: ByteArray): Verdict {
        scanGif(b)?.let { (w, h, n) ->
            // A GIF whose first frame is unreadable (0 frames counted) is not worth a decoder: placeholder.
            return if (n == 0) Verdict(Plan.REFUSE, "no frames", w, h, 0) else judge(b.size.toLong(), w, h, n)
        }
        val d = ImageGuard.dimensions(b) ?: return Verdict(Plan.NOT_ANIMATED, "unknown format")
        if (tag(b, 0, "RIFF") && tag(b, 8, "WEBP")) {
            val animated = tag(b, 12, "VP8X") && b.size > 20 && (b[20].toInt() and 0x02) != 0
            return if (animated) judge(b.size.toLong(), d.first, d.second, webpFrames(b, MAX_FRAMES + 1)) else Verdict(Plan.NOT_ANIMATED, "still webp", d.first, d.second, 1)
        }
        if (b.size > 8 && b[0] == 0x89.toByte() && tag(b, 1, "PNG")) {
            val n = apngFrames(b)
            return if (n >= 2) judge(b.size.toLong(), d.first, d.second, n) else Verdict(Plan.NOT_ANIMATED, "still png", d.first, d.second, 1)
        }
        return Verdict(Plan.NOT_ANIMATED, "not an animation", d.first, d.second, 1)
    }

    /** May a FIRST FRAME of [b] be decoded? False for an animation whose canvas is [Plan.REFUSE]d (the decoder would allocate the whole canvas). */
    fun stillAllowed(b: ByteArray): Boolean = plan(b).plan != Plan.REFUSE

    /** True when [b] is a GIF / WebP / APNG with more than one frame, whatever the budget says (drives the "GIF" tag on a frozen one). */
    fun isAnimation(b: ByteArray): Boolean {
        val v = plan(b)
        return v.plan == Plan.ANIMATE || v.plan == Plan.STILL || v.plan == Plan.REFUSE && v.frames >= 2
    }

    /**
     * How many chat animations may MOVE at once across the whole app (message GIFs, link-embed GIF loops): the rest keep their still with a
     * "GIF" tag until one scrolls away. A normal screen shows two or three; this is the ceiling for a thread full of them.
     */
    const val MAX_PLAYING = 4

    private var playing = 0
    @Synchronized fun tryAcquirePlaying(force: Boolean = false): Boolean {
        if (!force && playing >= MAX_PLAYING) return false
        playing++
        return true
    }
    @Synchronized fun releasePlaying() { if (playing > 0) playing-- }
    @Synchronized fun playingNow(): Int = playing
}
