package chat.cipherline.nativeapp.share

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** B6: "Show chats in share suggestions" is on until the person turns it off. */
class ShareSuggestionsPrefTest {
    @Test fun defaultIsOnAndOnlyAnExplicitFalseTurnsItOff() {
        assertTrue(ShareShortcuts.isOn(null), "no stored value = the default, on")
        assertTrue(ShareShortcuts.isOn("true"))
        assertFalse(ShareShortcuts.isOn("false"))
        assertEquals("privacy.share_suggestions", ShareShortcuts.KEY, "the iOS app reads the same key")
    }
}
