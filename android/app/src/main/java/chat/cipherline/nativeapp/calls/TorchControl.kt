package chat.cipherline.nativeapp.calls

/**
 * call-popups-dark (owner: "when rotating the camera it takes a while for the flash light options to show up"): what the torch
 * control on your own full-screen camera shows. Pure, so it is unit-tested (emulators have no torch).
 *
 * The control follows the camera you ASKED for, at once: flip to the back camera and it is there (disabled for the moment the
 * capturer is still reopening on the back camera), flip to the front and it is gone in the same frame. Before, it was shown
 * only when the RUNNING capture session was already the back camera with a flash — asked once, at the instant of the flip,
 * while the old (front) session was still open, so it stayed hidden until something else recomposed the top bar (the chrome
 * hiding and coming back), and the reflection + camera-characteristics query ran on the main thread in the flip's frame.
 */
enum class TorchControl {
    /** Front camera, camera off, or a phone whose back camera has no flash: no control. */
    Hidden,
    /** The back camera is selected but the capture has not reopened on it yet: shown, not pressable. */
    Waiting,
    /** The back camera is sending: shown and works. */
    Ready;

    companion object {
        /**
         * [front] = the camera you selected (it changes the moment you flip), [cameraOn], [backHasFlash] = this phone's back
         * camera has a flash unit (a device fact, read once), [sendingBack] = the running capture is the back camera.
         */
        fun of(front: Boolean, cameraOn: Boolean, backHasFlash: Boolean, sendingBack: Boolean): TorchControl = when {
            front || !cameraOn || !backHasFlash -> Hidden
            sendingBack -> Ready
            else -> Waiting
        }

        /** The torch is lit only while the control is [Ready] and you turned it on (a flip or camera off drops it). */
        fun lit(control: TorchControl, torchOn: Boolean): Boolean = control == Ready && torchOn
    }
}
