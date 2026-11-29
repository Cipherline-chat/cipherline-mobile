package chat.cipherline.nativeapp.calls

import io.livekit.android.room.participant.VideoTrackPublishDefaults
import io.livekit.android.room.track.CustomVideoPreset
import io.livekit.android.room.track.VideoCaptureParameter
import io.livekit.android.room.track.VideoEncoding

/**
 * What the phone PUBLISHES for its screen share: which simulcast layers exist (share-ramp, owner report: a desktop viewer saw an Android
 * share "blocky and frozen / stuttering", then it cleared by itself).
 *
 * LiveKit's default for a screen share is simulcast with a "lighter copy" at half size and **3 fps** (Android SDK 2.29.2
 * `EncodingUtils.computeDefaultScreenshareSimulcastLayers`: scale 2 / 3 fps, bitrate `max / (4 * (fps / 3))`, floor 150 kbit/s). The SFU
 * starts every new subscriber on the lowest layer and moves it up when its bandwidth estimate allows (and drops back on any dip), so for
 * the first seconds of every watch, and again on every dip, a viewer got 640x360 at 3 fps — blocky and frozen — until the allocator
 * climbed. The full layer was fine the whole time, which is why the sharer's own phone looked good.
 *
 * Desktop never publishes that layer (`utils/screenShare.ts` `buildScreenSharePublishOptions`): a share whose short side is under 1080
 * px is a SINGLE layer, and a larger one gets one lower layer at 720p and up to 30 fps. This mirrors that rule exactly, with the
 * VP8 bitrate table (`computeSSBitrate`: 720p = 2 Mbit/s at 30 fps, x1.25 for VP8, linear in fps up to 30).
 */
object ShareSend {
    /** Desktop `SHARE_LOW_SHORT_SIDE` / `SHARE_LOW_MAX_FPS`. */
    const val LOW_SHORT_EDGE = 720
    const val LOW_LONG_EDGE = 1280
    const val LOW_MAX_FPS = 30
    /** Desktop `shareHasLowerLayer`: only a share of at least 1080 px on its short side gets a lower layer. */
    const val LAYERED_FROM_SHORT_EDGE = 1080

    data class Low(val longEdge: Int, val shortEdge: Int, val fps: Int, val maxBitrateBps: Int)

    fun hasLowerLayer(q: ShareQuality): Boolean = q.shortEdge >= LAYERED_FROM_SHORT_EDGE

    /** Desktop `shareLowLayer` for VP8: 720p, `min(30, fps)`, `2 Mbit/s * (fps / 30) * 1.25`, whole 10 kbit/s. Null = no lower layer. */
    fun lowLayer(q: ShareQuality): Low? {
        if (!hasLowerLayer(q)) return null
        val fps = minOf(LOW_MAX_FPS, q.fps)
        val bps = Math.round(2_000_000.0 * (fps / 30.0) * 1.25 / 10_000.0).toInt() * 10_000
        return Low(LOW_LONG_EDGE, LOW_SHORT_EDGE, fps, bps)
    }

    /** The publish defaults for a share at [q]: the top layer's ceiling and frame rate, VP8, and ONLY the layers [lowLayer] says. */
    fun publishDefaults(q: ShareQuality): VideoTrackPublishDefaults {
        val low = lowLayer(q)
        return VideoTrackPublishDefaults(
            videoEncoding = VideoEncoding(q.maxBitrateBps, q.fps),
            simulcast = low != null,
            videoCodec = io.livekit.android.room.track.VideoCodec.VP8.codecName,
            simulcastLayers = listOfNotNull(low?.let { CustomVideoPreset(VideoCaptureParameter(it.longEdge, it.shortEdge, it.fps), VideoEncoding(it.maxBitrateBps, it.fps)) }),
        )
    }
}
