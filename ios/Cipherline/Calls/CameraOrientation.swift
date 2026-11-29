import Foundation

/// calls-ux-2 L9 (Android `CallOrientation` + `PictureProcessor`): the camera picture we SEND follows how the phone is
/// held, also with the rotation lock on. WebRTC's capturer reads `UIDevice.orientation`, which stops changing under the
/// rotation lock, so a phone turned sideways sent a sideways picture. The orientation comes from gravity instead
/// (CoreMotion), and is mapped to the frame rotation WebRTC itself uses. Pure logic here (unit-tested); the processor
/// that applies it lives in CallRoom. Needs a real device to confirm end to end (a simulator has no camera or sensors).
enum CameraOrientation {
    enum Held: Equatable { case portrait, upsideDown, landscapeLeft, landscapeRight }

    /// From the gravity vector (CMDeviceMotion.gravity, in g): the dominant axis wins, with a dead zone so a phone lying
    /// flat or held diagonally keeps its last orientation (nil = undecided).
    static func held(gx: Double, gy: Double, gz: Double) -> Held? {
        if abs(gz) > 0.85 { return nil }                     // flat on a table
        if abs(gx) < 0.55 && abs(gy) < 0.55 { return nil }  // too diagonal to call
        if abs(gy) >= abs(gx) { return gy < 0 ? .portrait : .upsideDown }
        return gx < 0 ? .landscapeLeft : .landscapeRight    // home button / bottom on the right = landscapeLeft
    }

    /// Frame rotation in degrees, matching RTCCameraVideoCapturer: back camera portrait 90, upside-down 270,
    /// landscapeLeft 0, landscapeRight 180; the front camera mirrors the two landscape cases.
    static func rotation(_ h: Held, front: Bool) -> Int {
        switch h {
        case .portrait: return 90
        case .upsideDown: return 270
        case .landscapeLeft: return front ? 180 : 0
        case .landscapeRight: return front ? 0 : 180
        }
    }
}
