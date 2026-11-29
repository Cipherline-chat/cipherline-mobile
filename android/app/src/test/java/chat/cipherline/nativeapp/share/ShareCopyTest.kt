package chat.cipherline.nativeapp.share

import chat.cipherline.nativeapp.share.ShareCopy.Kind
import chat.cipherline.nativeapp.share.ShareCopy.Overall
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ShareCopyTest {
    @Test fun summaryCountsKindsAndSize() {
        assertEquals("3 photos · 4.0 MB", ShareCopy.summary(List(3) { Kind.Photo to 1_398_101L + if (it == 0) 1 else 0 }))
        assertEquals("1 photo, 2 videos · 3.0 KB", ShareCopy.summary(listOf(Kind.Photo to 1024L, Kind.Video to 1024L, Kind.Video to 1024L)))
        assertEquals("report.pdf · 120.0 KB", ShareCopy.summary(listOf(Kind.File to 122_880L), "report.pdf"))
        assertEquals("2 files · 2 B", ShareCopy.summary(listOf(Kind.File to 1L, Kind.File to 1L), "x"))
        assertEquals("", ShareCopy.summary(emptyList()))
    }

    @Test fun kindsFromMime() {
        assertEquals(Kind.Photo, ShareCopy.kindOf("image/heic"))
        assertEquals(Kind.Video, ShareCopy.kindOf("video/mp4"))
        assertEquals(Kind.File, ShareCopy.kindOf("application/pdf"))
    }

    @Test fun sendLabelAndSentTitle() {
        assertEquals("Send", ShareCopy.sendLabel(0))
        assertEquals("Send to 3", ShareCopy.sendLabel(3))
        assertEquals("Sent to Ada", ShareCopy.sentTitle(listOf("Ada")))
        assertEquals("Sent to Ada and #general", ShareCopy.sentTitle(listOf("Ada", ShareCopy.place("general", true))))
        assertEquals("Sent to Ada, Bo and 1 more", ShareCopy.sentTitle(listOf("Ada", "Bo", "Cy")))
        assertEquals("Sent to Ada, Bo and 3 more", ShareCopy.sentTitle(listOf("Ada", "Bo", "Cy", "Di", "Ed")))
    }

    @Test fun links() {
        assertEquals("https://example.com/a?b=1", ShareCopy.firstLink("look https://example.com/a?b=1."))
        assertNull(ShareCopy.firstLink("no link here"))
        assertEquals("example.com", ShareCopy.host("https://www.Example.com/path"))
        assertTrue(ShareCopy.isJustLink(" https://news.site/x "))
        assertFalse(ShareCopy.isJustLink("Read https://news.site/x"))
    }

    @Test fun sharedTextJoinsSubjectOnlyWhenItAddsSomething() {
        assertEquals("https://a.com", ShareCopy.sharedText("https://a.com", "A page title"))
        assertEquals("Title\nSome text", ShareCopy.sharedText("Some text", "Title"))
        assertEquals("Title in text", ShareCopy.sharedText("Title in text", "Title"))
        assertEquals("Only subject", ShareCopy.sharedText(null, "Only subject"))
        assertNull(ShareCopy.sharedText("  ", null))
    }

    @Test fun overallState() {
        assertEquals(Overall.Sending, ShareCopy.overall(listOf("sent", "pending"), 0))
        assertEquals(Overall.Waiting, ShareCopy.overall(listOf("sent", "retrying"), 0))
        assertEquals(Overall.SomeFailed, ShareCopy.overall(listOf("sent", "failed"), 0))
        assertEquals(Overall.SomeFailed, ShareCopy.overall(listOf("sent"), 1))
        assertEquals(Overall.Sent, ShareCopy.overall(listOf("sent", "sent"), 0))
    }

    @Test fun rowStatusWording() {
        assertEquals("Uploading 45%", ShareCopy.rowStatus(listOf("pending"), 0.45f, null))
        assertEquals("Sending…", ShareCopy.rowStatus(listOf("pending"), null, null))
        assertEquals("Waiting for a connection…", ShareCopy.rowStatus(listOf("retrying"), null, null))
        assertEquals("Couldn’t send", ShareCopy.rowStatus(listOf("sent", "failed"), null, null))
        assertEquals("No permission", ShareCopy.rowStatus(emptyList(), null, "No permission"))
        assertEquals("Sent", ShareCopy.rowStatus(listOf("sent"), 1f, null))
    }
}
