import Foundation

/// When the screen may go dark because something covers the proximity sensor. Pure rules (no UIKit / CallKit), unit-tested
/// in `CipherlineLogicTests/CallProximityTests.swift`; applied by `CallManager.trackDevice`.
///
/// Owner report (iPhone, 2026-11-20): covering the screen with a hand turned the display off "like holding it to your ear" and
/// that stopped the camera. Blanking is right ONLY for a phone held to the ear: an audio-only call whose sound comes out of
/// the earpiece. Anything else — loudspeaker, a headset / Bluetooth / AirPlay route, any video at all (your camera, someone's
/// camera, a screen share either way) — keeps the screen on, whatever covers the sensor.
///
/// Two switches carry the decision, because either one alone blanks the screen:
///  - `UIDevice.isProximityMonitoringEnabled` (our own), and
///  - CallKit's: a CallKit call reported as audio-only (`hasVideo == false`) gets the system's phone-call proximity behaviour,
///    so the call is reported as video whenever blanking is not allowed (`CallKitBridge.reportMedia`).
enum ProximityPolicy {
    /// The audio route as `CallRoom.routeWord` names it: "speaker" / "earpiece" / "wired" / "bluetooth" / "unknown".
    static func mayBlank(route: String, ownCamera: Bool, ownShare: Bool, remoteVideo: Bool) -> Bool {
        route == "earpiece" && !ownCamera && !ownShare && !remoteVideo
    }

    /// What CallKit is told: a "video" call never gets the system's ear-blanking.
    static func callKitHasVideo(mayBlank: Bool) -> Bool { !mayBlank }
}
