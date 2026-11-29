package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class SharePolicyTest {
    private val pkg = "chat.cipherline.app"

    @Test fun onlyContentUrisFromOtherAppsAreAccepted() {
        assertTrue(SharePolicy.acceptable("content", "com.android.providers.media.documents", pkg))
        assertTrue(SharePolicy.acceptable("CONTENT", "media", pkg))
        assertFalse(SharePolicy.acceptable("file", "", pkg))
        assertFalse(SharePolicy.acceptable("file", null, pkg))
        assertFalse(SharePolicy.acceptable("http", "example.com", pkg))
        assertFalse(SharePolicy.acceptable(null, "media", pkg))
    }

    @Test fun thisAppsOwnProviderIsRefusedIncludingLookalikes() {
        assertFalse(SharePolicy.acceptable("content", "chat.cipherline.app.files", pkg))
        assertFalse(SharePolicy.acceptable("content", "CHAT.CIPHERLINE.APP.FILES", pkg))
        assertFalse(SharePolicy.acceptable("content", "chat.cipherline.app", pkg))
        assertFalse(SharePolicy.acceptable("content", "chat.cipherline.app@evil.example", pkg))
        assertTrue(SharePolicy.acceptable("content", "chat.cipherline.application.files", pkg))
    }

    @Test fun insideAnyUsesCanonicalPaths() {
        val dirs = listOf("/data/user/0/chat.cipherline.app")
        assertTrue(SharePolicy.insideAny("/data/user/0/chat.cipherline.app/files/x", dirs))
        assertTrue(SharePolicy.insideAny("/data/user/0/chat.cipherline.app", dirs))
        assertFalse(SharePolicy.insideAny("/data/user/0/chat.cipherline.app.other/x", dirs))
        assertTrue(SharePolicy.insideAny("/data/user/0/chat.cipherline.app/cache/../files/x", dirs))
        assertFalse(SharePolicy.insideAny("/data/user/0/chat.cipherline.app/../other/x", dirs))
    }
}

/** Security review A-02 / A-03: the intake caps shared by the share sheet and the clipboard paste. */
class SharePolicyCapsTest {
    private val pkg = "chat.cipherline.app"

    @Test fun aFileSchemeClipItemIsRefused() {
        assertFalse(SharePolicy.acceptable("file", "", pkg))
        assertFalse(SharePolicy.acceptable("file", null, pkg))
    }

    @Test fun anEndlessStreamStopsAtTheCapWhateverItDeclared() {
        val endless = object : java.io.InputStream() { override fun read() = 1; override fun read(b: ByteArray, o: Int, l: Int): Int { java.util.Arrays.fill(b, o, o + l, 1); return l } }
        val sink = java.io.ByteArrayOutputStream()
        assertEquals(-1L, SharePolicy.copyCapped(endless, sink, 1_000_000))
        assertTrue(sink.size() <= 1_000_000)   // never wrote past the cap
    }

    @Test fun aStreamAtOrUnderTheCapCopiesAndReportsTheRealLength() {
        val data = ByteArray(200_000) { it.toByte() }
        val sink = java.io.ByteArrayOutputStream()
        assertEquals(200_000L, SharePolicy.copyCapped(data.inputStream(), sink, 200_000))
        assertTrue(data.contentEquals(sink.toByteArray()))
        assertEquals(-1L, SharePolicy.copyCapped(data.inputStream(), java.io.ByteArrayOutputStream(), 199_999))
        assertEquals(0L, SharePolicy.copyCapped(ByteArray(0).inputStream(), java.io.ByteArrayOutputStream(), 0))
    }

    @Test fun aFloodOfUrisIsCutToTheCapAndTheRestCounted() {
        val (kept, dropped) = SharePolicy.capCount((1..100_000).toList())
        assertEquals(SharePolicy.MAX_URIS, kept.size)
        assertEquals(100_000 - SharePolicy.MAX_URIS, dropped)
        val (few, none) = SharePolicy.capCount(listOf(1, 2, 3))
        assertEquals(3, few.size); assertEquals(0, none)
    }
}
