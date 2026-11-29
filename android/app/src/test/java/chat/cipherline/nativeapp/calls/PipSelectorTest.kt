package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.calls.PipSelector.Candidate
import chat.cipherline.nativeapp.calls.PipSelector.Kind
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

/** android-call-2 (owner 2026-11-20): which video fills Picture-in-Picture. Spec in PipSelector's KDoc + docs/handoff/android-call-2.md. */
class PipSelectorTest {
    private fun cam(id: String) = Candidate(id, Kind.Camera)
    private fun share(id: String) = Candidate(id, Kind.Share)

    @Test fun noCandidateNoPip() {
        val s = PipSelector()
        assertNull(s.update(emptyList(), emptySet(), 0))
        // Someone talking without video is not a reason for a window either.
        assertNull(s.update(emptyList(), setOf("a"), 2_000))
    }

    @Test fun theLastCandidateGoingAwayClearsTheChoice() {
        val s = PipSelector()
        assertEquals(cam("a"), s.update(listOf(cam("a")), emptySet(), 0))
        assertNull(s.update(emptyList(), emptySet(), 1_000))
        assertNull(s.current)
    }

    @Test fun nobodySpeakingFirstCandidateAndStable() {
        val s = PipSelector()
        val c = listOf(cam("a"), cam("b"), cam("c"))
        assertEquals(cam("a"), s.update(c, emptySet(), 0))
        assertEquals(cam("a"), s.update(c.reversed(), emptySet(), 10_000)) // order changes later do not move it
    }

    @Test fun initialPickIsTheMostRecentSpeaker() {
        val s = PipSelector()
        val c = listOf(cam("a"), cam("b"), cam("c"))
        assertEquals(cam("b"), s.update(c, emptySet(), 50_000, spoke = mapOf("a" to 10_000L, "b" to 40_000L)))
        // Speaking right now counts as most recent, even before a full second.
        val s2 = PipSelector()
        assertEquals(cam("c"), s2.update(c, setOf("c"), 50_000, spoke = mapOf("b" to 49_000L)))
    }

    @Test fun aSpeakerTakesOverAfterOneFullSecondNotBefore() {
        val s = PipSelector()
        val c = listOf(cam("a"), cam("b"))
        assertEquals(cam("a"), s.update(c, emptySet(), 0))
        assertEquals(cam("a"), s.update(c, setOf("b"), 1_000))
        assertEquals(cam("a"), s.update(c, setOf("b"), 1_999)) // 999 ms
        assertEquals(cam("b"), s.update(c, setOf("b"), 2_000)) // 1 s continuous
    }

    @Test fun aBrokenRunStartsOver() {
        val s = PipSelector()
        val c = listOf(cam("a"), cam("b"))
        s.update(c, emptySet(), 0)
        s.update(c, setOf("b"), 1_000)
        s.update(c, emptySet(), 1_600) // b paused
        s.update(c, setOf("b"), 1_700)
        assertEquals(cam("a"), s.update(c, setOf("b"), 2_600)) // only 900 ms since the restart
        assertEquals(cam("b"), s.update(c, setOf("b"), 2_700))
    }

    @Test fun itStaysUntilSomeoneElseQualifies() {
        val s = PipSelector()
        val c = listOf(cam("a"), cam("b"), cam("c"))
        s.update(c, emptySet(), 0)
        s.update(c, setOf("b"), 100); assertEquals(cam("b"), s.update(c, setOf("b"), 1_100))
        // b goes quiet: b stays. a says something short: b stays.
        assertEquals(cam("b"), s.update(c, emptySet(), 5_000))
        s.update(c, setOf("a"), 6_000); assertEquals(cam("b"), s.update(c, emptySet(), 6_500))
        // b talks on and on while c starts: c qualifies and takes over; b's long run does not take it back.
        s.update(c, setOf("b"), 7_000)
        s.update(c, setOf("b", "c"), 8_500)
        assertEquals(cam("c"), s.update(c, setOf("b", "c"), 9_500))
        assertEquals(cam("c"), s.update(c, setOf("b", "c"), 20_000))
        // b stops and starts again: a new run, a new takeover.
        s.update(c, setOf("c"), 21_000)
        s.update(c, setOf("b", "c"), 21_100)
        assertEquals(cam("b"), s.update(c, setOf("b", "c"), 22_100))
    }

    @Test fun twoQualifyingInOneUpdateTheLaterStarterWins() {
        val s = PipSelector()
        val c = listOf(cam("a"), cam("b"), cam("c"))
        s.update(c, emptySet(), 0)
        s.update(c, setOf("b"), 1_000)
        s.update(c, setOf("b", "c"), 1_300)
        assertEquals(cam("c"), s.update(c, setOf("b", "c"), 3_000))
    }

    @Test fun sharesRankAboveCameras() {
        val s = PipSelector()
        val c = listOf(cam("a"), share("b"), cam("b"))
        assertEquals(share("b"), s.update(c, emptySet(), 0))
        // a camera owner talking for ages never beats a share.
        s.update(c, setOf("a"), 1_000)
        assertEquals(share("b"), s.update(c, setOf("a"), 5_000))
    }

    @Test fun aShareStartingReplacesTheCameraAndEndingHandsBack() {
        val s = PipSelector()
        val cams = listOf(cam("a"), cam("b"))
        s.update(cams, emptySet(), 0)
        s.update(cams, setOf("b"), 100); assertEquals(cam("b"), s.update(cams, setOf("b"), 1_200))
        val withShare = listOf(share("a")) + cams
        assertEquals(share("a"), s.update(withShare, emptySet(), 2_000))
        // Share ends: back to cameras; the most recent speaker (b) is the pick.
        assertEquals(cam("b"), s.update(cams, emptySet(), 9_000))
    }

    @Test fun amongSharesTheOneWhoseOwnerTalksWins() {
        val s = PipSelector()
        val c = listOf(share("a"), share("b"), cam("c"))
        assertEquals(share("a"), s.update(c, emptySet(), 0))
        s.update(c, setOf("c"), 100); assertEquals(share("a"), s.update(c, setOf("c"), 1_500)) // camera owner: no
        s.update(c, setOf("b"), 2_000)
        assertEquals(share("b"), s.update(c, setOf("b"), 3_000))
    }

    @Test fun aRunThatQualifiedWhileOutrankedDoesNotFireLater() {
        // c talked (camera, outranked by a's share) past the second; the share ends while c is still talking. The pick then is
        // the initial rule (most recent speaker = c), not a "takeover" — and it does not repeat.
        val s = PipSelector()
        s.update(listOf(share("a"), cam("b"), cam("c")), setOf("c"), 0)
        s.update(listOf(share("a"), cam("b"), cam("c")), setOf("c"), 1_500)
        assertEquals(cam("c"), s.update(listOf(cam("b"), cam("c")), setOf("c"), 2_000))
        s.update(listOf(cam("b"), cam("c")), setOf("b", "c"), 2_100)
        assertEquals(cam("b"), s.update(listOf(cam("b"), cam("c")), setOf("b", "c"), 3_100))
        assertEquals(cam("b"), s.update(listOf(cam("b"), cam("c")), setOf("b", "c"), 9_000))
    }

    @Test fun theCurrentOneLeavingFallsBackToTheMostRecentSpeaker() {
        val s = PipSelector()
        val c = listOf(cam("a"), cam("b"), cam("c"))
        s.update(c, emptySet(), 0)
        s.update(c, setOf("c"), 100); s.update(c, setOf("c"), 1_200)
        s.update(c, setOf("b"), 1_300); assertEquals(cam("b"), s.update(c, setOf("b"), 2_400))
        assertEquals(cam("c"), s.update(listOf(cam("a"), cam("c")), emptySet(), 5_000))
    }

    @Test fun resetForgetsTheLastCall() {
        val s = PipSelector()
        s.update(listOf(cam("a"), cam("b")), setOf("b"), 0); s.update(listOf(cam("a"), cam("b")), setOf("b"), 1_000)
        s.reset()
        assertEquals(cam("a"), s.update(listOf(cam("a"), cam("b")), emptySet(), 2_000))
    }

    @Test fun policyCountsOnlyWatchedRemoteVideo() {
        // The window is allowed exactly when the selector has a candidate.
        assertEquals(false, PipPolicy.allowed(0, 0))
        assertEquals(true, PipPolicy.allowed(1, 0))
        assertEquals(true, PipPolicy.allowed(0, 1))
    }
}

/** verify-fixes #15: "takes over only after speaking CONTINUOUSLY for 1 full second", measured on the audio actually heard. */
class PipSpeakingHoldTest {
    private fun cam(id: String) = Candidate(id, Kind.Camera)
    private val cands = listOf(cam("a"), cam("b"))

    /** Feeds one speaker through [PipSelector] the way Pip.pick does: 100 ms samples, SFU flag lingering [flagLingerMs] after the voice, level-gated. */
    private fun run(voiceMs: Long, flagLingerMs: Long, levelAvailable: Boolean, totalMs: Long = 3_000): Pair<Candidate?, Long?> {
        val s = PipSelector(maxSampleGapMs = 1_500)
        s.update(cands, emptySet(), 0) // a is current
        val loud = HashMap<String, Long>(); val seen = HashMap<String, Long>(); val unavail = HashMap<String, Long>()
        var switchedAt: Long? = null
        var t = 100L
        while (t <= totalMs) {
            val voiceOn = t <= voiceMs + 100
            val flag = t <= voiceMs + 100 + flagLingerMs
            if (levelAvailable && flag) { seen["b"] = t; if (voiceOn && t <= voiceMs + 100) loud["b"] = t } else if (flag) unavail["b"] = t
            val flagged = if (flag) listOf("b") else emptyList()
            val (speaking, activeAt) = Pip.heardSpeaking(flagged, t, loud, seen, unavail)
            val c = s.update(cands, speaking, t, emptyMap(), activeAt)
            if (c == cam("b") && switchedAt == null) switchedAt = t
            t += 100
        }
        return s.current to switchedAt
    }

    @Test fun halfSecondBurstWithLingeringSfuFlagDoesNotSwitch() {
        // The SFU flag outlasts a 0.5 s tone by ~0.9 s (two smoothing intervals): flag-only measurement would see ~1.4 s.
        val (cur, at) = run(voiceMs = 500, flagLingerMs = 900, levelAvailable = true)
        assertEquals(cam("a"), cur); assertNull(at)
    }

    @Test fun twelveHundredMillisecondUtteranceSwitches() {
        val (cur, at) = run(voiceMs = 1_200, flagLingerMs = 900, levelAvailable = true)
        assertEquals(cam("b"), cur)
        kotlin.test.assertTrue(at != null && at in 1_000L..1_300L, "switched at $at")
    }

    @Test fun burstWithoutALevelFallsBackToTheFlag() {
        // No level readable: the flag alone decides (documented fallback), so the lingering flag counts.
        val (cur, _) = run(voiceMs = 500, flagLingerMs = 900, levelAvailable = false)
        assertEquals(cam("b"), cur)
    }

    @Test fun aFlagWithoutAnyLevelReadingYetIsNotSpeaking() {
        val (sp, _) = Pip.heardSpeaking(listOf("b"), 1_000, emptyMap(), emptyMap(), emptyMap())
        assertEquals(emptySet(), sp)
    }

    @Test fun aGapInSamplingBreaksTheRun() {
        val s = PipSelector(maxSampleGapMs = 1_500)
        s.update(cands, emptySet(), 0)
        s.update(cands, setOf("b"), 100) // run starts
        // 5 s with nobody evaluating (PiP closed); b is flagged again at the next sample: not "speaking since t=100".
        assertEquals(cam("a"), s.update(cands, setOf("b"), 5_100))
        assertEquals(cam("b"), s.update(cands, setOf("b"), 6_150))
    }

    @Test fun silenceInsideAnUtteranceShorterThanTheGapToleranceKeepsTheRun() {
        val loud = HashMap<String, Long>(); val seen = HashMap<String, Long>()
        val s = PipSelector(maxSampleGapMs = 1_500); s.update(cands, emptySet(), 0)
        var t = 100L; var switched = false
        while (t <= 1_500) {
            seen["b"] = t
            if (t % 600 != 0L) loud["b"] = t // a 100 ms dip at 600 and 1200
            val (sp, act) = Pip.heardSpeaking(listOf("b"), t, loud, seen)
            if (s.update(cands, sp, t, emptyMap(), act) == cam("b")) switched = true
            t += 100
        }
        assertEquals(true, switched)
    }
}
