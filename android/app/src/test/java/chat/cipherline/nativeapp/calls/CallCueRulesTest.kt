package chat.cipherline.nativeapp.calls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Desktop CallPane's join / leave cue rules (CallCueRules in CallSounds.kt; iOS twin CallCueRulesTests.swift). */
class CallCueRulesTest {
    @Test fun someoneJoiningAfterTheSettleWindowPlaysJoin() = assertEquals(CallCueRules.Roster.Join, CallCueRules.rosterCue(1, 2, 5_000))
    @Test fun peopleAlreadyThereAreSilentDuringSettle() { assertNull(CallCueRules.rosterCue(1, 2, 500)); assertNull(CallCueRules.rosterCue(1, 2, 2_000)) }
    @Test fun ourOwnTileAppearingIsNotAJoin() = assertNull(CallCueRules.rosterCue(0, 1, 5_000))
    @Test fun anyoneLeavingPlaysLeaveEvenInsideSettle() { assertEquals(CallCueRules.Roster.Leave, CallCueRules.rosterCue(3, 2, 5_000)); assertEquals(CallCueRules.Roster.Leave, CallCueRules.rosterCue(2, 1, 100)) }
    @Test fun noChangeIsSilent() = assertNull(CallCueRules.rosterCue(2, 2, 9_000))
}
