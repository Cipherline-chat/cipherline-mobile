package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** calls-ux-2: the owner's round-2 rules that are pure logic. */
class CallsUx2Test {
    private fun tile(id: String, camera: Boolean = false) = CallRoom.Tile(identity = id, name = id, isLocal = false, speaking = false, micMuted = false, video = null, encrypted = true, hasCamera = camera)

    @Test fun moreMenuDropsWhatTheOwnerListed() {
        val all = callMoreEntries(shareMoved = true, sharing = true, cameraAllowed = true, serverCall = true, canReport = true)
        assertEquals(listOf(MoreEntry.AudioOutput, MoreEntry.ShareScreen, MoreEntry.ShareQuality, MoreEntry.CameraQuality, MoreEntry.Volumes, MoreEntry.ServerCall, MoreEntry.Stats, MoreEntry.Report), all)
        // Flip camera, Voice & Video settings, Everyone in the call, Rotate screen: gone (no such entries exist any more).
        assertEquals(MoreEntry.values().map { it.name }.toSet(), setOf("AudioOutput", "ShareScreen", "ShareQuality", "CameraQuality", "Volumes", "ServerCall", "Stats", "Report"))
        val dm = callMoreEntries(shareMoved = false, sharing = false, cameraAllowed = false, serverCall = false, canReport = true)
        assertEquals(listOf(MoreEntry.AudioOutput, MoreEntry.Volumes, MoreEntry.Stats, MoreEntry.Report), dm)
    }

    @Test fun focusOnlyForSomeoneWithAPicture() {
        assertFalse(tileMenuHasFocus(tile("a")))
        assertTrue(tileMenuHasFocus(tile("b").copy(shareGate = true)))
    }

    @Test fun orientationBucketsWithHysteresis() {
        assertEquals(0, CallOrientation.bucket(10, 0))
        assertEquals(0, CallOrientation.bucket(60, 0))   // inside the dead band
        assertEquals(90, CallOrientation.bucket(80, 0))
        assertEquals(90, CallOrientation.bucket(30, 90)) // still inside 90's band
        assertEquals(0, CallOrientation.bucket(20, 90))
        assertEquals(270, CallOrientation.bucket(280, 0))
    }

    @Test fun rotationFixIsZeroWhenTheDisplayFollowsThePhone() {
        // Auto-rotate on: phone turned left (sensor 270) and the display went to ROTATION_90 → nothing to fix.
        assertEquals(0, CallOrientation.fix(physical = 270, displayDeg = 90, front = true))
        assertEquals(0, CallOrientation.fix(physical = 0, displayDeg = 0, front = false))
    }

    @Test fun rotationFixFollowsThePhoneWhenTheDisplayIsLocked() {
        // Rotation locked in portrait (display 0), phone held landscape (sensor 270): the frame must turn a quarter.
        assertEquals(90, CallOrientation.fix(physical = 270, displayDeg = 0, front = true))
        assertEquals(270, CallOrientation.fix(physical = 270, displayDeg = 0, front = false))
        // Upside down with the display stuck at 0: half a turn.
        assertEquals(180, CallOrientation.fix(physical = 180, displayDeg = 0, front = true))
    }

    @Test fun aNewCameraIsNotSwitchedOffByAStalePlan() {
        val off = StageLayout.Quality.Off
        assertTrue(holdFreshSubscription(off, missingFromPlan = true, deliberateOff = false, freshUntil = 2_000, now = 1_000))
        assertFalse(holdFreshSubscription(off, missingFromPlan = true, deliberateOff = false, freshUntil = 2_000, now = 2_500)) // window over
        assertFalse(holdFreshSubscription(off, missingFromPlan = false, deliberateOff = false, freshUntil = 2_000, now = 1_000)) // the plan said off
        assertFalse(holdFreshSubscription(off, missingFromPlan = true, deliberateOff = true, freshUntil = 2_000, now = 1_000)) // hidden / screen off
        assertFalse(holdFreshSubscription(StageLayout.Quality.Low, missingFromPlan = true, deliberateOff = false, freshUntil = 2_000, now = 1_000))
        assertFalse(holdFreshSubscription(off, missingFromPlan = true, deliberateOff = false, freshUntil = null, now = 1_000))
    }

    @Test fun callsStartOnTheSpeakerUnlessAHeadsetIsThere() {
        val k = mapOf("ear" to RouteKind.Earpiece, "sp" to RouteKind.Speaker, "bt" to RouteKind.Bluetooth, "wired" to RouteKind.Wired)
        assertEquals("sp", defaultRouteOf(listOf("ear", "sp")) { k.getValue(it) })          // never the earpiece by default
        assertEquals("bt", defaultRouteOf(listOf("ear", "sp", "bt")) { k.getValue(it) })
        assertEquals("wired", defaultRouteOf(listOf("ear", "sp", "bt", "wired")) { k.getValue(it) })
        assertEquals("ear", defaultRouteOf(listOf("ear")) { k.getValue(it) })               // nothing else there
    }

    @Test fun pipGraceKeepsTheStageAtTheLowLayer() {
        val stage = mapOf("a|Camera" to StageLayout.Quality.High, "b|Camera" to StageLayout.Quality.Low, "c|Camera" to StageLayout.Quality.Off, "d|Share" to StageLayout.Quality.High)
        val g = StageLayout.pipGrace(stage, pip = "a|Camera")
        assertEquals(mapOf("a|Camera" to StageLayout.Quality.Low, "b|Camera" to StageLayout.Quality.Low, "d|Share" to StageLayout.Quality.High), g) // c stays off; a share keeps its full layer
    }

    @Test fun joinFailureReasonsAreEnumsOnly() {
        assertEquals("version_426", CallBeta.reasonOf(RuntimeException("HTTP 426 Upgrade Required")))
        assertEquals("throttled_429", CallBeta.reasonOf(RuntimeException("Too many requests")))
        assertEquals("timeout", CallBeta.reasonOf(RuntimeException("Timed out waiting for 20000 ms")))
        assertEquals("conflict_409", CallBeta.reasonOf(RuntimeException("This call was already answered on another device")))
        assertEquals("media_connect", CallBeta.reasonOf(RuntimeException("ICE failed")))
        assertEquals("other", CallBeta.reasonOf(RuntimeException("could not start the foreground service")))
        assertEquals("other", CallBeta.reasonOf(RuntimeException()))
    }

    @Test fun theMicIsNeverFirstPublishedThroughLiveKitsPrewarm() {
        // call-audio-crash: a first publish (on OR off: muted join, push-to-talk) is always ours, without the prewarm race;
        // once published, on / off is a plain toggle.
        assertEquals(MicStep.PublishWithoutPrewarm, micStep(published = false, on = true))
        assertEquals(MicStep.PublishWithoutPrewarm, micStep(published = false, on = false))
        assertEquals(MicStep.Toggle, micStep(published = true, on = true))
        assertEquals(MicStep.Toggle, micStep(published = true, on = false))
    }
}
