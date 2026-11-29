package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PresenceIdleTest {
    @Test fun `nothing going on is not engaged`() = assertFalse(PresenceIdlePolicy.engaged(false, false, false, false))
    @Test fun `a call, media, the keyboard or another window each count as being here`() {
        assertTrue(PresenceIdlePolicy.engaged(true, false, false, false))
        assertTrue(PresenceIdlePolicy.engaged(false, true, false, false))
        assertTrue(PresenceIdlePolicy.engaged(false, false, true, false))
        assertTrue(PresenceIdlePolicy.engaged(false, false, false, true))
    }
    @Test fun `idle only at or past the limit`() {
        assertFalse(PresenceIdlePolicy.isIdle(299_999, 0, 300_000))
        assertTrue(PresenceIdlePolicy.isIdle(300_000, 0, 300_000))
    }
}
