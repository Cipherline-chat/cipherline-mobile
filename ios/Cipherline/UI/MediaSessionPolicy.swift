import Foundation

/// Which AVAudioSession the app wants while MEDIA (not a call) plays. Pure, so it is unit-tested (MediaSessionPolicyTests).
///
/// Owner 2026-11-25: videos were silent with the Ring/Silent switch on. Outside a call the app's session is the default
/// `.soloAmbient`, which obeys that switch; `.playback` does not (it is what Photos / YouTube use). So while a video or clip is
/// playing WITH sound the app asks for `.playback`; a muted preview (GIF-like loop, a clip with no audio track) asks for nothing, so
/// it never pauses the user's music; and during a call the call owns the session (CallKit / LiveKit), so media never touches it.
enum MediaSessionPolicy {
    enum Mode: Equatable { case moviePlayback, standard }
    struct Desired: Equatable { let mode: Mode }

    /// nil = leave the session alone.
    static func desired(inCall: Bool, playingWithSound: Bool, mutedPreview: Bool, video: Bool = true) -> Desired? {
        if inCall { return nil }
        if mutedPreview || !playingWithSound { return nil }
        return Desired(mode: video ? .moviePlayback : .standard)
    }
}
