package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** call-popups-dark: the torch control follows the camera you selected at once (emulators have no torch). */
class TorchControlTest {
    @Test fun frontCameraNeverShowsTheTorch() {
        for (on in listOf(true, false)) for (flash in listOf(true, false)) for (back in listOf(true, false))
            assertEquals(TorchControl.Hidden, TorchControl.of(front = true, cameraOn = on, backHasFlash = flash, sendingBack = back))
    }

    @Test fun cameraOffOrNoFlashHidesIt() {
        assertEquals(TorchControl.Hidden, TorchControl.of(front = false, cameraOn = false, backHasFlash = true, sendingBack = true))
        assertEquals(TorchControl.Hidden, TorchControl.of(front = false, cameraOn = true, backHasFlash = false, sendingBack = true))
    }

    @Test fun flipToBackShowsItAtOnceDisabledUntilTheCaptureIsBack() {
        // The frame of the flip: selected = back, the old front session still runs.
        assertEquals(TorchControl.Waiting, TorchControl.of(front = false, cameraOn = true, backHasFlash = true, sendingBack = false))
        // The capture reopened on the back camera.
        assertEquals(TorchControl.Ready, TorchControl.of(front = false, cameraOn = true, backHasFlash = true, sendingBack = true))
    }

    @Test fun flipBackToFrontHidesItInTheSameFrameEvenBeforeTheCaptureFollows() {
        assertEquals(TorchControl.Hidden, TorchControl.of(front = true, cameraOn = true, backHasFlash = true, sendingBack = true))
    }

    @Test fun torchIsLitOnlyWhileReadyAndOn() {
        assertTrue(TorchControl.lit(TorchControl.Ready, torchOn = true))
        assertFalse(TorchControl.lit(TorchControl.Ready, torchOn = false))
        assertFalse(TorchControl.lit(TorchControl.Waiting, torchOn = true))
        assertFalse(TorchControl.lit(TorchControl.Hidden, torchOn = true))
    }

    /** The whole flip sequence front → back → front with the torch turned on in between. */
    @Test fun flipSequence() {
        var front = true; var sending = false; var torch = false
        fun c() = TorchControl.of(front, cameraOn = true, backHasFlash = true, sendingBack = sending)
        assertEquals(TorchControl.Hidden, c())
        front = false                       // tap flip: selected back at once
        assertEquals(TorchControl.Waiting, c())
        sending = true                      // capture reopened on the back camera
        assertEquals(TorchControl.Ready, c())
        torch = true; assertTrue(TorchControl.lit(c(), torch))
        front = true; torch = false         // flip back: CallRoom.flipCamera turns the torch off first
        assertEquals(TorchControl.Hidden, c()); assertFalse(TorchControl.lit(c(), torch))
    }
}
