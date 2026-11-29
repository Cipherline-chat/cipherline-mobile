package chat.cipherline.nativeapp.calls

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Security review A-05 / L-8: what the headset button and the ongoing-call notification may do while the in-app Screen Lock is up. */
class CallHandsFreeLockTest {
    @Test fun aHeadsetAnswerWaitsForTheUnlockLikeTheOnScreenButton() {
        assertFalse(CallLockPolicy.answerImmediately(locked = true, micPermitted = true))
        assertFalse(CallLockPolicy.answerImmediately(locked = true, micPermitted = false))
        assertFalse(CallLockPolicy.answerImmediately(locked = false, micPermitted = false))
        assertTrue(CallLockPolicy.answerImmediately(locked = false, micPermitted = true))
    }

    @Test fun lockedMeansTheMicCannotBeTurnedOnFromOutsideButCanBeTurnedOff() {
        assertFalse(CallLockPolicy.micChangeAllowed(wantOn = true, locked = true))
        assertTrue(CallLockPolicy.micChangeAllowed(wantOn = false, locked = true))
        assertTrue(CallLockPolicy.micChangeAllowed(wantOn = true, locked = false))
    }
}
