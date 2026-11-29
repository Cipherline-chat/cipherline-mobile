package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** Link-preview chip copy and Retry rule (desktop wording; 2026-11-28 embed-reliability). */
class LinkChipCopyTest {
    private val host = "tiktok.com"

    @Test fun aFailedPreviewSaysSoAndOffersRetry() {
        assertEquals("Preview didn’t load", LinkChipCopy.title(loading = false, failed = true, title = null, host = host))
        assertEquals(host, LinkChipCopy.subtitle(loading = false, snapshotting = false, transient = false, site = null, host = host))
        assertTrue(LinkChipCopy.canRetry(loading = false, snapshotting = false, failed = true, transient = false))
    }

    @Test fun aSpoiledCardSaysItDidNotFullyLoadAndOffersRetry() {
        assertEquals("TikTok video", LinkChipCopy.title(loading = false, failed = false, title = "TikTok video", host = host))
        assertEquals("TikTok · didn’t fully load", LinkChipCopy.subtitle(loading = false, snapshotting = false, transient = true, site = "TikTok", host = host))
        assertEquals("tiktok.com · didn’t fully load", LinkChipCopy.subtitle(loading = false, snapshotting = false, transient = true, site = null, host = host), "the host stands in for a missing site")
        assertTrue(LinkChipCopy.canRetry(loading = false, snapshotting = false, failed = false, transient = true))
    }

    @Test fun aGoodPreviewHasNoRetryAndNoWarning() {
        assertEquals("A story", LinkChipCopy.title(loading = false, failed = false, title = "A story", host = host))
        assertEquals("Example", LinkChipCopy.subtitle(loading = false, snapshotting = false, transient = false, site = "Example", host = host))
        assertFalse(LinkChipCopy.canRetry(loading = false, snapshotting = false, failed = false, transient = false))
    }

    @Test fun noRetryWhileSomethingIsBeingBuiltOrCaptured() {
        assertEquals("Building preview…", LinkChipCopy.title(loading = true, failed = false, title = null, host = host))
        assertEquals(host, LinkChipCopy.subtitle(loading = true, snapshotting = false, transient = true, site = "TikTok", host = host))
        assertFalse(LinkChipCopy.canRetry(loading = true, snapshotting = false, failed = true, transient = true))
        assertEquals("Capturing a picture of the page…", LinkChipCopy.subtitle(loading = false, snapshotting = true, transient = true, site = "TikTok", host = host))
        assertFalse(LinkChipCopy.canRetry(loading = false, snapshotting = true, failed = false, transient = true))
    }

    @Test fun theRetryButtonNamesTheSite() {
        assertEquals("Try the preview of tiktok.com again", LinkChipCopy.retryDescription(host))
    }
}
