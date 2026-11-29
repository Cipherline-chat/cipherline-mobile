package chat.cipherline.nativeapp.calls

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** calls-3: the pure decisions behind the owner's real-phone fixes. */
class Calls3Test {
    private fun tile(id: String, local: Boolean = false, camera: Boolean = false) =
        CallRoom.Tile(identity = id, name = id, isLocal = local, speaking = false, micMuted = false, video = null, encrypted = true, hasCamera = camera)

    // #2 — the route the system reports.
    @Test fun communicationDeviceTypesMapToRoutes() {
        assertEquals(RouteKind.Speaker, routeKindOfDeviceType(2))   // TYPE_BUILTIN_SPEAKER
        assertEquals(RouteKind.Earpiece, routeKindOfDeviceType(1))  // TYPE_BUILTIN_EARPIECE
        assertEquals(RouteKind.Bluetooth, routeKindOfDeviceType(7)) // TYPE_BLUETOOTH_SCO
        assertEquals(RouteKind.Bluetooth, routeKindOfDeviceType(26)) // TYPE_BLE_HEADSET
        assertEquals(RouteKind.Wired, routeKindOfDeviceType(3))     // TYPE_WIRED_HEADSET
        assertEquals(RouteKind.Wired, routeKindOfDeviceType(22))    // TYPE_USB_HEADSET
        assertEquals(null, routeKindOfDeviceType(null))             // no communication device = the cleared state
        assertEquals(null, routeKindOfDeviceType(18))               // TYPE_TELEPHONY: not a route we pick
    }

    @Test fun aSpeakerPickThatTheSystemDroppedIsPutBack() {
        // The owner's bug: speaker asked for, the earpiece (or no device at all, after clearCommunicationDevice) actually used.
        assertTrue(shouldReassertRoute(RouteKind.Speaker, RouteKind.Earpiece, requestedAvailable = true, attemptsLeft = 3))
        assertTrue(shouldReassertRoute(RouteKind.Speaker, null, requestedAvailable = true, attemptsLeft = 3))
    }

    @Test fun noReassertWhenItMatchesIsGoneOrKeepsFailing() {
        assertFalse(shouldReassertRoute(RouteKind.Speaker, RouteKind.Speaker, true, 3))
        assertFalse(shouldReassertRoute(RouteKind.Bluetooth, RouteKind.Speaker, requestedAvailable = false, attemptsLeft = 3)) // headset unplugged
        assertFalse(shouldReassertRoute(RouteKind.Speaker, RouteKind.Earpiece, true, attemptsLeft = 0)) // bounded: no loop
        assertFalse(shouldReassertRoute(null, RouteKind.Earpiece, true, 3)) // nothing asked for
    }

    @Test fun routeWordsAreFixedEnums() {
        assertEquals(listOf("speaker", "earpiece", "wired", "bluetooth", "unknown"), listOf(RouteKind.Speaker, RouteKind.Earpiece, RouteKind.Wired, RouteKind.Bluetooth, null).map(::routeWord))
    }

    // #1 — swipe down to minimise: a slow pull past the threshold OR a flick.
    @Test fun pullDecision() {
        val th = 300f; val fling = 2700f; val flingMin = 72f
        assertTrue(pullMinimises(301f, 0f, th, fling, flingMin))      // slow, far
        assertTrue(pullMinimises(120f, 3000f, th, fling, flingMin))   // a short, fast flick
        assertFalse(pullMinimises(120f, 1000f, th, fling, flingMin))  // short and slow: springs back
        assertFalse(pullMinimises(40f, 9000f, th, fling, flingMin))   // a twitch is not a flick
        assertFalse(pullMinimises(0f, 0f, th, fling, flingMin))
    }

    // #9 — the person sheet's tiles.
    @Test fun someoneOnCameraGetsTheFullTileSet() {
        val tiles = personTiles(tile("a", camera = true), canNickname = false)
        assertEquals(listOf(PersonTile.HideVideo, PersonTile.MuteForMe, PersonTile.Hush, PersonTile.Entrance, PersonTile.Profile, PersonTile.Report), tiles)
    }

    @Test fun yourOwnTileHasNoPerPersonAudioNoReport() {
        val tiles = personTiles(tile("me", local = true), canNickname = true)
        assertEquals(listOf(PersonTile.Nickname, PersonTile.Profile), tiles)
        assertFalse(PersonTile.Report in tiles); assertFalse(PersonTile.MuteForMe in tiles)
    }

    @Test fun audioOnlyPersonHasNoFocusOrFit() {
        val tiles = personTiles(tile("b"), canNickname = false)
        assertFalse(PersonTile.Focus in tiles); assertFalse(PersonTile.Pin in tiles); assertFalse(PersonTile.Fit in tiles)
        assertTrue(PersonTile.MuteForMe in tiles)
    }
}

/** calls-3 follow-up: the frame watchdog's verdict (a published camera that captures nothing is dead without any error callback). */
class CameraHealthTest {
    @Test fun framesFlowing() = assertEquals(CameraHealth.Verdict.Ok, CameraHealth.verdict(nowMs = 20_000, lastFrameAtMs = 19_900, startedAtMs = 10_000))
    @Test fun justStartedNoFrameYet() = assertEquals(CameraHealth.Verdict.Starting, CameraHealth.verdict(nowMs = 13_000, lastFrameAtMs = 0, startedAtMs = 10_000))
    @Test fun neverDeliveredAFrame() = assertEquals(CameraHealth.Verdict.Dead, CameraHealth.verdict(nowMs = 15_001, lastFrameAtMs = 0, startedAtMs = 10_000))
    @Test fun stoppedDeliveringMidCall() {
        // The owner's case: frames, then nothing for > 3 s while the track stays published.
        assertEquals(CameraHealth.Verdict.Ok, CameraHealth.verdict(60_000, 57_100, 10_000))
        assertEquals(CameraHealth.Verdict.Dead, CameraHealth.verdict(60_000, 56_900, 10_000))
    }
    @Test fun aFrameFromBeforeARestartDoesNotCount() {
        // Coming back from the background: the last frame is from before the pause; the restarted capturer gets its grace, then must deliver.
        assertEquals(CameraHealth.Verdict.Starting, CameraHealth.verdict(nowMs = 102_000, lastFrameAtMs = 40_000, startedAtMs = 100_000))
        assertEquals(CameraHealth.Verdict.Dead, CameraHealth.verdict(nowMs = 105_500, lastFrameAtMs = 40_000, startedAtMs = 100_000))
    }
}
