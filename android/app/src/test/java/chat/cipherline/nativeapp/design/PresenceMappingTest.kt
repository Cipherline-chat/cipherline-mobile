package chat.cipherline.nativeapp.design

import kotlin.test.Test
import kotlin.test.assertEquals

/** dnd-pill lane: every presence dot maps its string through the one `clPresenceOf` (a DND member was drawn Online). */
class PresenceMappingTest {
    @Test fun eachKindMapsToItsOwnDot() {
        assertEquals(ClPresence.Online, clPresenceOf("online"))
        assertEquals(ClPresence.Away, clPresenceOf("away"))
        assertEquals(ClPresence.Dnd, clPresenceOf("dnd"))
        assertEquals(ClPresence.Offline, clPresenceOf("offline"))
    }

    @Test fun invisibleUnknownAndMissingAreOffline() {
        assertEquals(ClPresence.Offline, clPresenceOf("invisible"))
        assertEquals(ClPresence.Offline, clPresenceOf(""))
        assertEquals(ClPresence.Offline, clPresenceOf(null))
    }
}

/** dnd-pill lane: the blob's gap to the pill's end cap equals its gap to the top / bottom edge (owner 2026-11-18). */
class NavPillWidthTest {
    @Test fun endPaddingMatchesVerticalPadding() {
        // pill centre -> tab 1 centre is 3 * 58 / 2 dp; the 46 dp blob's left edge is 23 dp further out.
        val blobEndGap = PILL_WIDTH_DP / 2f - (3 * 58f / 2f) - 23f
        assertEquals((PILL_HEIGHT_DP - 46f) / 2f, blobEndGap, 0.001f)   // = the gap above / below the blob (7.5)
        assertEquals(235f, PILL_WIDTH_DP, 0.001f)                       // 8 dp narrower than before; icon pitch still 58
    }
}
