package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** call-device-id: how this device's side of a call ends — a leave request only for a deliberate hang-up of a call we are in. */
class CallEndPlanTest {
    private val causes = CallEndPlan.Cause.values().toList()

    @Test fun onlyADeliberateLeaveOfACallWeAreInSendsALeave() {
        for (c in causes) for (inCall in listOf(true, false)) {
            val p = CallEndPlan.plan(c, inCall)
            assertEquals(inCall && c == CallEndPlan.Cause.UserLeave, p.sendLeave, "$c inCall=$inCall")
            assertEquals(inCall, p.teardown, "$c inCall=$inCall")
        }
    }

    @Test fun duplicateIdentityClosesLocallyQuietlyWithTheDesktopWordingAndNoRejoin() {
        val p = CallEndPlan.plan(CallEndPlan.causeOfLiveKitReason("DUPLICATE_IDENTITY"), inCall = true)
        assertTrue(p.teardown); assertFalse(p.sendLeave); assertFalse(p.offerRejoin)
        assertEquals("Answered on another device: This call was answered on one of your other devices.", p.notice)
        val t = CallEndPlan.plan(CallEndPlan.Cause.TakenOverElsewhere, inCall = true)
        assertTrue(t.teardown && !t.sendLeave && !t.offerRejoin && t.notice != null)
    }

    @Test fun aLostConnectionKeepsTheRejoinBannerAndNeverLeaves() {
        val p = CallEndPlan.plan(CallEndPlan.causeOfLiveKitReason("SIGNAL_CLOSE"), inCall = true)
        assertTrue(p.teardown && p.offerRejoin); assertFalse(p.sendLeave); assertNull(p.notice)
    }

    @Test fun onlyDuplicateIdentityIsATakeover() {
        assertEquals(CallEndPlan.Cause.DuplicateIdentity, CallEndPlan.causeOfLiveKitReason("duplicate_identity"))
        for (r in listOf("SIGNAL_CLOSE", "SERVER_SHUTDOWN", "ROOM_DELETED", "PARTICIPANT_REMOVED", "CLIENT_INITIATED", "UNKNOWN_REASON", "", null))
            assertEquals(CallEndPlan.Cause.ConnectionLost, CallEndPlan.causeOfLiveKitReason(r), "$r")
    }

    @Test fun theCoreKnowsAVoiceCallByItsChannelAndEveryOtherCallByItsId() {
        assertEquals("ch-1", CallEndPlan.coreId(CallManager.Source.Voice("s", "ch-1", "sess-9"), "sess-9"))
        assertEquals("call-1", CallEndPlan.coreId(CallManager.Source.Huddle("s", "h", "call-1"), "call-1"))
        assertEquals("call-2", CallEndPlan.coreId(CallManager.Source.Dm("conv"), "call-2"))
    }
}
