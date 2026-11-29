package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** A seed MISS must fail closed: until the gates and the frozen state are read nothing can be posted, and the layout is the normal composer's (held), not read-only. */
class ComposerSlotTest {
    @Test fun unreadGatesHoldTheComposer() = assertEquals(ComposerSlot.Held, composerSlot(gatesKnown = false, frozenKnown = true, canSend = true, keyWaiting = false))
    @Test fun unreadFrozenStateHoldsTheComposer() = assertEquals(ComposerSlot.Held, composerSlot(gatesKnown = true, frozenKnown = false, canSend = true, keyWaiting = false))
    @Test fun heldBeatsReadOnlyAndKeyWait() { assertEquals(ComposerSlot.Held, composerSlot(false, false, false, true)); assertEquals(ComposerSlot.Held, composerSlot(false, true, false, false)) }
    @Test fun knownGatesAreTheOldBehaviour() {
        assertEquals(ComposerSlot.ReadOnly, composerSlot(true, true, canSend = false, keyWaiting = false))
        assertEquals(ComposerSlot.ReadOnly, composerSlot(true, true, canSend = false, keyWaiting = true))
        assertEquals(ComposerSlot.KeyWait, composerSlot(true, true, canSend = true, keyWaiting = true))
        assertEquals(ComposerSlot.Normal, composerSlot(true, true, canSend = true, keyWaiting = false))
    }
    @Test fun nothingPostsUntilEverythingIsKnown() {
        assertFalse(mayPost(false, false, true, false)); assertFalse(mayPost(false, true, true, false)); assertFalse(mayPost(true, false, true, false))
        assertTrue(mayPost(true, true, true, false))
    }
    @Test fun aFrozenDmOrAReadOnlyChannelNeverPosts() { assertFalse(mayPost(true, true, true, frozen = true)); assertFalse(mayPost(true, true, canSend = false, frozen = false)) }
}
