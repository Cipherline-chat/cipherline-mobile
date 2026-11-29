package chat.cipherline.nativeapp.calls

/**
 * When the screen may go dark because something covers the proximity sensor (owner 2026-11-20; the Swift twin is
 * `ios/Cipherline/Calls/CallProximity.swift`). Right ONLY for a phone held to the ear: an audio-only call whose sound comes out of
 * the earpiece. Loudspeaker, headset / Bluetooth, or any video at all (own camera, a remote camera, a share either way) keeps the
 * screen on. Pure; re-evaluated on every route change and every video-state change ([CallAudio.Session.updateProximity]).
 */
object ProximityPolicy {
    fun mayBlank(earpiece: Boolean, ownCamera: Boolean, ownShare: Boolean, remoteVideo: Boolean): Boolean =
        earpiece && !ownCamera && !ownShare && !remoteVideo
}
