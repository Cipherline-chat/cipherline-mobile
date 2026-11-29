package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** ghost-call-confirm: "Leave Current Call?" only for a call that is really live. */
class CallLivenessTest {
    @Test fun aSecuringStateWithoutARunningAttemptIsNotBacked() {
        assertFalse(CallLiveness.backed(securing = true, attemptRunning = false, roomEnded = false))
        assertTrue(CallLiveness.backed(securing = true, attemptRunning = true, roomEnded = false))
    }

    @Test fun anInCallStateWhoseRoomHasEndedIsNotBacked() {
        assertFalse(CallLiveness.backed(securing = false, attemptRunning = true, roomEnded = true))
        assertTrue(CallLiveness.backed(securing = false, attemptRunning = false, roomEnded = false)) // the attempt coroutine is not what backs an in-call state
    }

    /** The old resume check read "no active call" (null) as "unknown" and never tore the stuck state down. */
    @Test fun dmNoActiveCallMeansOver() {
        assertFalse(CallLiveness.dmAlive(null, "c1"))
        assertFalse(CallLiveness.dmAlive("c2", "c1")) // a different call took the conversation
        assertTrue(CallLiveness.dmAlive("C1", "c1"))
    }

    @Test fun huddleOnlyAFreshListWithoutTheCallSaysOver() {
        assertNull(CallLiveness.huddleAlive(refreshed = false, listed = false, connectedAgoMs = 60_000)) // stale cache proves nothing
        assertNull(CallLiveness.huddleAlive(refreshed = false, listed = true, connectedAgoMs = 60_000))
        assertEquals(true, CallLiveness.huddleAlive(refreshed = true, listed = true, connectedAgoMs = 0))
        assertNull(CallLiveness.huddleAlive(refreshed = true, listed = false, connectedAgoMs = 3_000)) // just joined: not in the list yet
        assertEquals(false, CallLiveness.huddleAlive(refreshed = true, listed = false, connectedAgoMs = 60_000))
    }

    @Test fun theGenuineSecondCallStillAsks() {
        assertTrue(CallLiveness.mustAsk(backed = true, serverAlive = true))
        assertTrue(CallLiveness.mustAsk(backed = true, serverAlive = null)) // cannot tell: ask, never silently drop a real call
        assertFalse(CallLiveness.mustAsk(backed = true, serverAlive = false))
        assertFalse(CallLiveness.mustAsk(backed = false, serverAlive = true))
        assertFalse(CallLiveness.mustAsk(backed = false, serverAlive = null))
    }
}
