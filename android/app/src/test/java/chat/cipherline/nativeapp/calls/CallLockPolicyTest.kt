package chat.cipherline.nativeapp.calls

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** security-3 P-05: which call states may be drawn over the keyguard. */
class CallLockPolicyTest {
    private fun show(ringing: Boolean = false, securing: Boolean = false, inCall: Boolean = false, minimized: Boolean = false) = CallOs.showOverKeyguard(ringing, securing, inCall, minimized)

    @Test fun theRingPageAndTheSecuringPageMaySitOverTheKeyguard() {
        assertTrue(show(ringing = true))
        assertTrue(show(securing = true))
    }

    @Test fun theFullCallPageMaySitOverTheKeyguard() = assertTrue(show(inCall = true, minimized = false))

    @Test fun aCallFoldedIntoTheBarGivesTheKeyguardBack() = assertFalse(show(inCall = true, minimized = true))

    @Test fun noCallMeansNothingOverTheKeyguard() = assertFalse(show())
}
