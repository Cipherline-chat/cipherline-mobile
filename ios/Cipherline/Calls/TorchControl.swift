import Foundation

/// call-popups-dark (owner: "when rotating the camera it takes a while for the flash light options to show up"): what the torch
/// control on your own full-screen camera shows. Pure, so it is a logic test (simulators have no camera, phones' torch can't be
/// driven from a test). Twin of Android `TorchControl`.
///
/// It follows the camera you ASKED for, at once: flip to the back camera and it is there (disabled while the capture session is
/// still switching), flip to the front and it is gone in the same frame. Before, it read the camera position the room published
/// only AFTER `switchCameraPosition()` had finished reconfiguring the capture session (it awaited that before toggling
/// `cameraFront`), so the button appeared up to a second or more after the flip, and the flip itself showed nothing until then.
enum TorchControl: Equatable {
    /// Front camera selected, camera off, or no torch on this phone's back camera.
    case hidden
    /// Back camera selected, the capture session is still switching to it: shown, not pressable.
    case waiting
    /// The back camera is sending: shown and works.
    case ready

    /// `selectedFront` = the camera you selected (changes the moment you tap flip); `backHasTorch` = a device fact;
    /// `sendingBack` = the running capture is the back camera with a torch.
    static func of(selectedFront: Bool, cameraOn: Bool, backHasTorch: Bool, sendingBack: Bool) -> TorchControl {
        if selectedFront || !cameraOn || !backHasTorch { return .hidden }
        return sendingBack ? .ready : .waiting
    }

    /// Lit only while ready and turned on (a flip or camera off drops it).
    static func lit(_ c: TorchControl, torchOn: Bool) -> Bool { c == .ready && torchOn }

    /// The camera the control should follow: a flip in flight wins over the position the session reports.
    static func selectedFront(actualFront: Bool, flipTarget: Bool?) -> Bool { flipTarget ?? actualFront }
}
