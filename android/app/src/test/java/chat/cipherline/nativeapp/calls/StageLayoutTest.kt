package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.calls.StageLayout.Kind
import chat.cipherline.nativeapp.calls.StageLayout.Mode
import chat.cipherline.nativeapp.calls.StageLayout.Person
import chat.cipherline.nativeapp.calls.StageLayout.Quality
import chat.cipherline.nativeapp.calls.StageLayout.UserMode
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** The state table of docs/design/call-layouts.md, row by row. */
class StageLayoutTest {
    private fun me(cam: Boolean = false) = Person("me", isLocal = true, camera = cam)
    private fun p(i: Int, cam: Boolean = false, watched: Boolean = false, unwatched: Boolean = false) = Person("p$i", false, cam, watched, unwatched)
    private fun people(n: Int, cams: Int = 0, selfCam: Boolean = false) = listOf(me(selfCam)) + (1 until n).map { p(it, cam = it <= cams) }

    @Test fun audioOnlyIsTheRosterAtEverySize() {
        for (n in listOf(1, 2, 3, 5, 10, 25, 40)) {
            val plan = StageLayout.plan(people(n))
            assertEquals(Mode.Roster, plan.mode, "n=$n")
            assertTrue(plan.items.isEmpty())
        }
    }

    @Test fun noFloatingSelfWhenYourCameraIsOff() {
        // L6: one other person on camera, yours off — you are in the audio row, nothing floats.
        val plan = StageLayout.plan(people(2, cams = 1, selfCam = false))
        assertEquals(listOf("p1|Camera"), plan.items.map { it.key })
        assertEquals(listOf("me"), plan.audio)
    }

    @Test fun yourCameraInAnAudioCallIsATileNotAHiddenFloat() {
        // B3: nobody else on camera, you turn yours on — the people list gives way to your tile.
        val plan = StageLayout.plan(people(2, cams = 0, selfCam = true))
        assertEquals(Mode.Grid, plan.mode)
        assertEquals(listOf("me|Camera"), plan.items.map { it.key })
        val group = StageLayout.plan(people(5, cams = 0, selfCam = true))
        assertEquals(listOf("me|Camera"), group.items.map { it.key })
    }

    @Test fun sharesStayFirstWhateverHappens() {
        // L3: two shares + cameras; a speaker in Focus never displaces them; stable order across re-plans.
        val ps = listOf(me(cam = true), p(1, cam = true), p(2, cam = true, watched = true), p(3, cam = true), p(4, unwatched = true))
        val grid = StageLayout.plan(ps, UserMode.Grid)
        assertEquals(listOf("p2|Share", "p4|ShareGate"), grid.items.take(2).map { it.key })
        val focus = StageLayout.plan(ps, UserMode.Focus, speaker = "p3")
        assertEquals("p2|Share", focus.main?.key)
        val onlyGate = StageLayout.plan(listOf(me(), p(1, cam = true), p(2, unwatched = true)), UserMode.Focus, speaker = "p1")
        assertEquals("p2|ShareGate", onlyGate.main?.key)
        val o = StableOrder(); val items = grid.items
        val first = o.update(items, setOf("p3"), mapOf("p3" to 1L), 0)
        val later = o.update(items, setOf("p3"), mapOf("p3" to 1L), 60_000)
        assertEquals(listOf("p2|Share", "p4|ShareGate"), first.take(2)); assertEquals(first, later)
    }

    @Test fun oneToOneYourCameraIsAGridTileNotAFloat() {
        // android-call-2 (owner 2026-11-20): no floating self-view, 1:1 included.
        val plan = StageLayout.plan(people(2, cams = 1, selfCam = true))
        assertEquals(Mode.Grid, plan.mode)
        assertEquals(listOf("p1|Camera", "me|Camera"), plan.items.map { it.key })
        assertTrue(plan.audio.isEmpty())
        assertEquals(Quality.Medium, StageLayout.quality(plan)["p1|Camera"]) // 2-up
    }

    @Test fun oneToOneSharePlusYourCameraHasNoFloatEither() {
        val plan = StageLayout.plan(listOf(me(cam = true), p(1, watched = true)))
        assertEquals(Mode.Focus, plan.mode)
        assertEquals("p1|Share", plan.main?.key)
        assertEquals(listOf("me|Camera"), plan.strip.map { it.key })
    }

    @Test fun twoOrMoreOthersMakeYouATile() {
        val plan = StageLayout.plan(people(3, cams = 2, selfCam = true))
        assertEquals(listOf("p1|Camera", "p2|Camera", "me|Camera"), plan.items.map { it.key })
    }

    @Test fun inFocusYourCameraIsTheFirstTileUnderTheFocusedOne() {
        // owner 2026-11-20: "right under the focused video" — before the presenter's camera and everyone else, in any stable order.
        val ps = listOf(me(cam = true), p(1, cam = true), p(2, cam = true), p(3, cam = true, watched = true))
        val share = StageLayout.plan(ps, order = listOf("p1|Camera", "p2|Camera", "p3|Camera", "p3|Share", "me|Camera"))
        assertEquals("p3|Share", share.main?.key)
        assertEquals(listOf("me|Camera", "p3|Camera", "p1|Camera", "p2|Camera"), share.strip.map { it.key })
        val cams = StageLayout.plan(people(4, cams = 3, selfCam = true), UserMode.Focus, speaker = "p2")
        assertEquals("p2|Camera", cams.main?.key)
        assertEquals("me|Camera", cams.strip.first().key)
        // Camera off: you are a person without video, like anyone else (audio entries follow the video strip).
        val off = StageLayout.plan(people(4, cams = 3, selfCam = false), UserMode.Focus, speaker = "p2")
        assertTrue(off.strip.none { it.id == "me" }); assertEquals(listOf("me"), off.audio)
    }

    @Test fun peopleWithoutVideoGoToTheAudioRowNotTiles() {
        val plan = StageLayout.plan(people(9, cams = 3))
        assertEquals(Mode.Grid, plan.mode)
        assertEquals(3, plan.items.size)
        assertEquals(listOf("me", "p4", "p5", "p6", "p7", "p8"), plan.audio)
    }

    @Test fun gridShapes() {
        assertEquals(1 to 1, StageLayout.gridShape(1, false))
        assertEquals(1 to 2, StageLayout.gridShape(2, false)); assertEquals(2 to 1, StageLayout.gridShape(2, true))
        assertEquals(2 to 2, StageLayout.gridShape(3, false)); assertEquals(3 to 1, StageLayout.gridShape(3, true))
        assertEquals(2 to 2, StageLayout.gridShape(4, false)); assertEquals(2 to 2, StageLayout.gridShape(4, true))
        assertEquals(2 to 3, StageLayout.gridShape(6, false)); assertEquals(3 to 2, StageLayout.gridShape(6, true))
    }

    @Test fun moreThanSixVideosPageAndOnlyThePageYouSeeReceives() {
        val plan = StageLayout.plan(people(10, cams = 9, selfCam = true))
        assertEquals(10, plan.items.size); assertEquals(2, plan.pages)
        val q0 = StageLayout.quality(plan, page = 0)
        assertEquals(6, q0.size); assertTrue(q0.values.all { it == Quality.Low })
        val q1 = StageLayout.quality(plan, page = 1)
        assertEquals(plan.page(1).map { it.key }.toSet(), q1.keys)
    }

    @Test fun densityPicksTheLayer() {
        assertEquals(Quality.Medium, StageLayout.quality(StageLayout.plan(people(3, cams = 2)))["p1|Camera"])
        assertEquals(Quality.Low, StageLayout.quality(StageLayout.plan(people(4, cams = 3)))["p1|Camera"])
    }

    @Test fun anUnwatchedShareIsAWatchCardNeverJustAnAvatar() {
        // Big call: the sharer has no camera. It used to fall into the audio strip with no Watch at all.
        val ps = listOf(me()) + (1..9).map { p(it, cam = it <= 4, unwatched = it == 7) }
        val plan = StageLayout.plan(ps)
        assertEquals(Mode.Grid, plan.mode)
        assertEquals("p7|ShareGate", plan.items.first().key)
        assertTrue("p7" !in plan.audio)
        assertNull(StageLayout.quality(plan)["p7|ShareGate"]) // nothing to receive until Watch
    }

    @Test fun watchingAShareFocusesItAndKeepsEveryCameraInTheStrip() {
        val ps = listOf(me(cam = true), p(1, cam = true, watched = true), p(2, cam = true), p(3, cam = true), p(4))
        val plan = StageLayout.plan(ps)
        assertEquals(Mode.Focus, plan.mode)
        assertEquals("p1|Share", plan.main?.key)
        // The sharer's own camera stays (it used to be replaced by the share).
        assertEquals(listOf("me|Camera", "p1|Camera", "p2|Camera", "p3|Camera"), plan.strip.map { it.key })
        val q = StageLayout.quality(plan)
        // calls-4: on the stage a share asks for the layer that FITS its picture (Medium = CallRoom picks, ShareLayerPick), not always the full one.
        assertEquals(Quality.Medium, q["p1|Share"]); assertEquals(Quality.Low, q["p2|Camera"])
    }

    @Test fun thePresentersCameraLeadsTheStrip() {
        val ps = listOf(me(), p(1, cam = true), p(2, cam = true), p(3, cam = true, watched = true))
        val plan = StageLayout.plan(ps, order = listOf("p1|Camera", "p2|Camera", "p3|Camera", "p3|Share"))
        assertEquals("p3|Share", plan.main?.key)
        assertEquals("p3|Camera", plan.strip.first().key)
    }

    @Test fun theSwitchOverridesAuto() {
        val ps = listOf(me(), p(1, watched = true), p(2, cam = true), p(3, cam = true))
        assertEquals(Mode.Grid, StageLayout.plan(ps, UserMode.Grid).mode)
        assertEquals(Mode.Focus, StageLayout.plan(listOf(me(), p(1, cam = true), p(2, cam = true)), UserMode.Focus).mode)
    }

    @Test fun focusWithoutAChoiceFollowsTheSpeaker() {
        val plan = StageLayout.plan(people(5, cams = 4), UserMode.Focus, speaker = "p3")
        assertEquals("p3|Camera", plan.main?.key)
    }

    @Test fun aTappedItemWinsInAnyMode() {
        val ps = listOf(me(), p(1, watched = true), p(2, cam = true), p(3, cam = true))
        val plan = StageLayout.plan(ps, UserMode.Grid, focusKey = "p2|Camera")
        assertEquals(Mode.Focus, plan.mode); assertEquals("p2|Camera", plan.main?.key)
    }

    @Test fun twoSharesTheLastWatchedLeads() {
        val ps = listOf(me(), p(1, watched = true), p(2, watched = true), p(3, cam = true))
        assertEquals("p2|Share", StageLayout.plan(ps, lastWatched = "p2").main?.key)
        assertEquals("p1|Share", StageLayout.plan(ps).main?.key)
    }

    @Test fun backgroundReceivesOnlyThePipItem() {
        val plan = StageLayout.plan(people(6, cams = 5))
        val q = StageLayout.quality(plan, background = true, pip = "p2|Camera")
        assertEquals(mapOf("p2|Camera" to Quality.Low), q)
        assertTrue(StageLayout.quality(plan, background = true).isEmpty())
    }

    @Test fun aVisibleShareAsksForTheFittingLayerAndFullscreenAndPipForTheFullOne() {
        val ps = listOf(me(), p(1, watched = true), p(2, cam = true), p(3, cam = true), p(4, cam = true))
        val grid = StageLayout.plan(ps, StageLayout.UserMode.Grid)
        val q = StageLayout.quality(grid)
        // calls-4 (owner: 3440x1440 @ 77 fps on a phone dropped a third of its frames): stage / grid = Medium, "the layer that fits"
        assertEquals(Quality.Medium, q["p1|Share"]); assertEquals(Quality.Low, q["p2|Camera"])
        // ... the fullscreen viewer (pinch + read text) and the PiP window (not measured) keep the full layer, as before
        assertEquals(Quality.High, StageLayout.quality(grid, background = true, pip = "p1|Share")["p1|Share"])
        assertEquals(Quality.High, StageLayout.quality(grid, fullscreen = "p1|Share")["p1|Share"])
        assertEquals(Quality.Low, StageLayout.quality(grid, fullscreen = "p2|Camera", neighbours = setOf("p1|Share")).getValue("p1|Share"), "a swipe neighbour share takes the lighter copy")
        assertNull(StageLayout.quality(grid, page = 0)["p9|Share"])
    }

    @Test fun fullscreenIsHighAndNeighboursLow() {
        val plan = StageLayout.plan(people(6, cams = 5))
        val q = StageLayout.quality(plan, fullscreen = "p2|Camera", neighbours = setOf("p1|Camera", "p3|Camera"))
        assertEquals(Quality.High, q["p2|Camera"]); assertEquals(Quality.Low, q["p1|Camera"]); assertEquals(3, q.size)
    }

    @Test fun incomingVideoSettingOnTopOfTheLayout() {
        assertEquals(Quality.High, StageLayout.incomingMode(Quality.High, "reduced"))
        assertEquals(Quality.Low, StageLayout.incomingMode(Quality.Medium, "reduced"))
        assertEquals(Quality.Medium, StageLayout.incomingMode(Quality.High, "datasaver"))
        assertEquals(Quality.Low, StageLayout.incomingMode(Quality.Low, "datasaver"))
        assertEquals(Quality.High, StageLayout.incomingMode(Quality.High, "auto"))
    }

    @Test fun stableOrderDoesNotReshuffleWhilePeopleTalk() {
        val o = StableOrder(holdMs = 1_500, cooldownMs = 5_000)
        val items = StageLayout.plan(people(10, cams = 9)).items
        val first = o.update(items, emptySet(), emptyMap(), 0)
        // Someone on page 1 talking changes nothing.
        assertEquals(first, o.update(items, setOf("p2"), mapOf("p2" to 100L), 1_000))
        // p8 (page 2) talks: not before the hold…
        assertEquals(first, o.update(items, setOf("p8"), mapOf("p8" to 10_000L), 10_000))
        val swapped = o.update(items, setOf("p8"), mapOf("p8" to 11_600L, "p2" to 100L), 11_600)
        assertTrue("p8|Camera" in swapped.take(6))
        // …exactly one swap: everything else stays where it was.
        assertEquals(2, first.indices.count { first[it] != swapped[it] })
        // p9 starts right after: cooldown, no second swap yet.
        val again = o.update(items, setOf("p9"), mapOf("p9" to 13_200L), 13_200)
        assertEquals(swapped, o.update(items, setOf("p9"), mapOf("p9" to 14_000L), 14_000))
        assertEquals(swapped, again)
    }

    @Test fun ownCameraKeepsTheLastSlotOfPageOne() {
        val o = StableOrder()
        val items = StageLayout.plan(people(10, cams = 9, selfCam = true)).items
        val order = o.update(items, emptySet(), emptyMap(), 0, selfKey = "me|Camera")
        assertEquals("me|Camera", order[5])
    }

    @Test fun speakerPickHasHysteresis() {
        val s = SpeakerPick(holdMs = 1_200, minShowMs = 3_000)
        val c = setOf("a", "b")
        assertEquals("a", s.update(emptySet(), c, 0))
        s.update(setOf("b"), c, 1_000)
        assertEquals("a", s.update(setOf("b"), c, 2_000)) // not held long enough
        assertEquals("b", s.update(setOf("b"), c, 3_300))
        assertEquals("b", s.update(emptySet(), c, 4_000)) // silence keeps the last speaker
        s.update(setOf("a"), c, 4_100)
        assertEquals("b", s.update(setOf("a"), c, 5_400)) // shown < 3 s
        assertEquals("a", s.update(setOf("a"), c, 6_400))
    }
}
