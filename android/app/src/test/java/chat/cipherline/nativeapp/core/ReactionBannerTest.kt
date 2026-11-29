package chat.cipherline.nativeapp.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ReactionBannerTest {
    @Test fun aHiddenPreviewSaysReactedToAMessageOnlyForAReactionOnlyUpdate() {
        assertEquals("Reacted to a message", ReactionBanner.hiddenBody(reactionOnly = true))
        assertEquals("New message", ReactionBanner.hiddenBody(reactionOnly = false))
    }

    @Test fun aReactionInTheOpenChatIsReadNotLeftUnread() {
        assertTrue(ReactionBanner.markSeenWhenOpen(reactionOnly = true, shown = false, inApp = false, reason = "active_conversation"))
    }

    @Test fun nothingIsReadWhenTheChatIsNotTheOneOnScreen() {
        // Do Not Disturb / master switch off / quiet rules: held, but the person is not looking at the chat.
        assertFalse(ReactionBanner.markSeenWhenOpen(true, shown = false, inApp = false, reason = "dnd:manual"))
        assertFalse(ReactionBanner.markSeenWhenOpen(true, shown = false, inApp = false, reason = "master_off"))
        // Another chat open: it gets the in-app banner and stays unread.
        assertFalse(ReactionBanner.markSeenWhenOpen(true, shown = false, inApp = true, reason = "app_open"))
        // A real banner was shown.
        assertFalse(ReactionBanner.markSeenWhenOpen(true, shown = true, inApp = false, reason = ""))
    }

    @Test fun anUpdateWithNewMessagesIsLeftToTheThread() {
        // The thread reads messages itself, and only while it follows the bottom: a reaction must not mark an unseen message read.
        assertFalse(ReactionBanner.markSeenWhenOpen(reactionOnly = false, shown = false, inApp = false, reason = "active_conversation"))
    }
}
