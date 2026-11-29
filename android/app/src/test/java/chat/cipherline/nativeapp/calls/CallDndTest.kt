package chat.cipherline.nativeapp.calls

import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Owner rule 2026-11-25: Do Not Disturb = no call sound (CallDnd; iOS twin CallDndTests.swift). */
class CallDndTest {
    @After fun reset() { CallDnd.statusProvider = { null }; CallDnd.manualProvider = { false } }

    @Test fun dndStatusIsDnd() = assertTrue(CallDnd.isDnd("dnd", false))
    @Test fun otherStatusesAreNot() { for (s in listOf("online", "away", "offline", null, "")) assertFalse(s.toString(), CallDnd.isDnd(s, false)) }
    @Test fun manualSwitchIsDndWhateverTheStatus() { assertTrue(CallDnd.isDnd("online", true)); assertTrue(CallDnd.isDnd(null, true)) }

    @Test fun activeReadsTheProvidersAtCallTimeNotCached() {
        var s: String? = "online"
        CallDnd.statusProvider = { s }; CallDnd.manualProvider = { false }
        assertFalse(CallDnd.active())
        s = "dnd"; assertTrue(CallDnd.active())
        s = "away"; assertFalse(CallDnd.active())
    }

    @Test fun anUnreadableStatusFailsOpen() {
        CallDnd.statusProvider = { error("core not open") }; CallDnd.manualProvider = { false }
        assertFalse(CallDnd.active())
    }

    @Test fun everyCallCueIsGatedAndTheSocialCuesAreNot() {
        val social = setOf("FriendRequest", "FriendAccepted", "Invite", "Pinned")
        for (c in CallSounds.Cue.entries) assertEquals(c.name, c.name !in social, c.isCall)
        // The call cues the owner named: join / leave, call ended, ring-adjacent, in-call toggles.
        for (n in listOf("Join", "Leave", "CallEnded", "CallMoved", "Prompt", "Mute", "Unmute", "Deafen", "Undeafen", "CameraOn", "CameraOff",
            "ScreenShareOn", "ScreenShareOff", "ViewerJoin", "ViewerLeave", "AnnotationRequest")) assertTrue(n, CallSounds.Cue.valueOf(n).isCall)
    }

    @Test fun dndCallsGoToTheSilentChannel() {
        assertEquals("calls_silent", CallDnd.callChannel(true, "calls"))
        assertEquals("calls", CallDnd.callChannel(false, "calls"))
    }
}
