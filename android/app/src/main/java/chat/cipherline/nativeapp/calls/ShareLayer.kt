package chat.cipherline.nativeapp.calls

import android.view.View
import io.livekit.android.room.track.RemoteVideoTrack
import io.livekit.android.room.track.Track
import io.livekit.android.room.track.VideoTrack
import io.livekit.android.room.track.video.VideoSinkVisibility
import io.livekit.android.room.track.video.ViewVisibility
import java.util.Collections
import java.util.WeakHashMap

/**
 * Which simulcast layer of a WATCHED screen share this phone asks the SFU for (share-rx lane).
 *
 * Desktop publishes a hardware H.264/H.265 share as TWO layers — the full picture and a 720p30 "lighter copy" — and
 * the sharer's gate (utils/shareLowLayer.ts) keeps that copy switched off unless enough people watch, and latches it
 * off for the rest of the share when the game starts to suffer. Measured on desktop (harness/share-e2e, LiveKit
 * 1.9.12, comment in shareLowLayer.ts): a viewer asking for a copy that had been encoded and was then switched off
 * gets NOTHING from the SFU — 0 kbit/s, a frozen picture for as long as the request stands. Desktop's viewer asks
 * for the FULL layer on the stage / focus (`pickShareLayer`) and has ShareLossFallback for the rest.
 *
 * Here LiveKit's adaptive stream picks the layer from the size of the view in pixels, so a share in a phone tile
 * (< 1280 px wide) asked for the lighter copy — exactly the layer that can go quiet — and the phone had no fallback.
 * A watched share ON THE STAGE (view ≥ 60 % of the screen width) now reports a view of at least 1920×1080 (what desktop's focused tile asks for): the SFU keeps
 * giving the full layer, and its own congestion control still moves a thin connection down if a lower layer exists.
 * Only when the decoder itself cannot keep up (RxVideoWatch backlog) does the phone flip to the lighter copy.
 */
object ShareTracks {
    private val shares = Collections.newSetFromMap(WeakHashMap<VideoTrack, Boolean>())
    private val low = Collections.newSetFromMap(WeakHashMap<VideoTrack, Boolean>())
    private val visibilities = WeakHashMap<VideoTrack, MutableList<ShareFullVisibility>>()

    @Synchronized fun mark(t: VideoTrack) { shares.add(t) }
    @Synchronized fun isShare(t: VideoTrack) = t in shares
    @Synchronized fun wantsLow(t: VideoTrack) = t in low
    @Synchronized fun preferLow(t: VideoTrack, on: Boolean) {
        if (on) low.add(t) else low.remove(t)
        visibilities[t]?.toList()?.forEach { it.notifyChanged() }
    }
    @Synchronized fun register(t: VideoTrack, v: ShareFullVisibility) { visibilities.getOrPut(t) { mutableListOf() }.add(v) }
    @Synchronized fun unregister(t: VideoTrack, v: ShareFullVisibility) { visibilities[t]?.remove(v) }

    /** The size a watched share's view reports: at least what desktop's focused tile asks for. */
    const val MIN_W = 1920
    const val MIN_H = 1080
}

/** A view's visibility whose SIZE is inflated to the full-layer request (see [ShareTracks]). */
class ShareFullVisibility(private val track: VideoTrack, private val view: View, private val inner: ViewVisibility) : VideoSinkVisibility() {
    init { inner.addObserver { _, _ -> notifyChanged() }; ShareTracks.register(track, this) }
    override fun isVisible() = inner.isVisible()
    override fun size(): Track.Dimensions {
        val s = inner.size()
        // Desktop's rule: the stage / focused tile asks for the FULL layer; a small grid tile asks for what fits it.
        // "Stage" here = the view takes most of the screen's width (stage, fullscreen viewer, a lone share).
        val onStage = s.width >= view.resources.displayMetrics.widthPixels * 0.6f
        return if (ShareTracks.wantsLow(track) || !onStage) s else Track.Dimensions(maxOf(s.width, ShareTracks.MIN_W), maxOf(s.height, ShareTracks.MIN_H))
    }
    override fun close() { ShareTracks.unregister(track, this); inner.close(); super.close() }
}

/** addRenderer for a tile: a watched remote share goes through [ShareFullVisibility], everything else as before. */
fun VideoTrack.addTileRenderer(r: View) {
    val t = this
    if (t is RemoteVideoTrack && t.autoManageVideo && ShareTracks.isShare(t) && r is livekit.org.webrtc.VideoSink) {
        t.addRenderer(r, ShareFullVisibility(t, r, ViewVisibility(r)))
    } else t.addRenderer(r as livekit.org.webrtc.VideoSink)
}
