package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** The owner's report: PiP with nobody's video on is pointless, and a window must close when the video stops. */
class PipPolicyTest {
    @Test fun noVideoNoPip() = assertFalse(PipPolicy.allowed(0, 0))
    @Test fun aRemoteCameraAllows() = assertTrue(PipPolicy.allowed(1, 0))
    @Test fun aRemoteShareAllows() = assertTrue(PipPolicy.allowed(0, 1))
    @Test fun anOpenWindowClosesOnlyWhenTheVideoIsGone() {
        assertTrue(PipPolicy.shouldClose(windowOpen = true, allowed = false))
        assertFalse(PipPolicy.shouldClose(windowOpen = true, allowed = true))
        assertFalse(PipPolicy.shouldClose(windowOpen = false, allowed = false))
    }
    @Test fun graceIsShort() = assertEquals(1_500L, PipPolicy.CLOSE_GRACE_MS)
}
