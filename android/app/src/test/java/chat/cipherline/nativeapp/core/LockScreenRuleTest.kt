package chat.cipherline.nativeapp.core

import kotlin.test.Test
import kotlin.test.assertEquals

/** B4: no stored lock-screen choice follows Screen Lock; an explicit choice always wins. */
class LockScreenRuleTest {
    @Test fun noChoiceFollowsScreenLock() {
        assertEquals("hide", LockScreenRule.mode(null, screenLockOn = true))
        assertEquals("show", LockScreenRule.mode(null, screenLockOn = false), "Screen Lock off keeps today's behaviour")
    }

    @Test fun anExplicitChoiceAlwaysWins() {
        for (m in listOf("show", "hide", "none")) for (on in listOf(true, false)) assertEquals(m, LockScreenRule.mode(m, on))
    }
}
