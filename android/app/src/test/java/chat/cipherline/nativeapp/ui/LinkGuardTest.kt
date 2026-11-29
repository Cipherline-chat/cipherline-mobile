package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class LinkGuardTest {
    @Test fun youtubeAllowListHasADotBoundary() {
        assertTrue(LinkGuard.youtubeNavigationAllowed("https://www.youtube-nocookie.com/embed/abc"))
        assertTrue(LinkGuard.youtubeNavigationAllowed("https://youtube.com/x"))
        assertTrue(LinkGuard.youtubeNavigationAllowed("https://accounts.google.com/consent"))
        assertFalse(LinkGuard.youtubeNavigationAllowed("https://evilyoutube.com/embed"))
        assertFalse(LinkGuard.youtubeNavigationAllowed("https://youtube.com.evil.example/embed"))
        assertFalse(LinkGuard.youtubeNavigationAllowed("https://notgoogle.com/"))
        assertFalse(LinkGuard.youtubeNavigationAllowed("http://www.youtube.com/"))             // not https
        assertFalse(LinkGuard.youtubeNavigationAllowed("https://youtube.com@evil.example/"))   // user-info trick
        assertFalse(LinkGuard.youtubeNavigationAllowed("intent://www.youtube.com/#Intent;end"))
    }

    @Test fun hiddenCharactersAreStrippedFromLinkText() {
        val spoof = "https://exam​ple.com/‮fdp.exe"
        assertTrue(LinkGuard.hasHidden(spoof))
        assertEquals("https://example.com/fdp.exe", LinkGuard.stripHidden(spoof))
        assertEquals("plain", LinkGuard.stripHidden("plain"))
    }

    /** Audit I-14: the set is the core's (`invisible.rs`): the Hangul filler, word-joiner operators and the tag block were missing here. */
    @Test fun theHiddenSetMatchesTheCoreSet() {
        for (cp in intArrayOf(0x3164, 0xFFA0, 0x115F, 0x2063, 0x180B, 0xE0041, 0xE007F, 0x2028, 0x0A, 0x7F)) {
            val s = "a" + String(Character.toChars(cp)) + "b"
            assertTrue(LinkGuard.hasHidden(s), "U+%04X".format(cp))
            assertEquals("ab", LinkGuard.stripHidden(s))
        }
        assertFalse(LinkGuard.hasHidden("héllo wörld 日本語 \uD83D\uDC4D"))
    }

    @Test fun idnAndPunycodeAndUserInfoLinksAskFirstPlainLinksDoNot() {
        assertTrue(LinkGuard.needsConfirm("https://аpple.com/"))                 // Cyrillic a
        assertTrue(LinkGuard.needsConfirm("https://xn--pple-43d.com/"))
        assertTrue(LinkGuard.needsConfirm("https://google.com@evil.example/"))
        assertTrue(LinkGuard.needsConfirm("https://exam​ple.com/"))
        assertFalse(LinkGuard.needsConfirm("https://example.com/path?q=1"))
        assertFalse(LinkGuard.needsConfirm("http://10.0.0.1:8080/"))
        assertEquals("xn--pple-43d.com", LinkGuard.asciiHost("аpple.com"))
    }

    @Test fun updateUrlIsHttpsOnOwnSiteOrAStore() {
        assertEquals("https://cipherline.chat/download", LinkGuard.updateUrl("https://cipherline.chat/download"))
        assertEquals("https://play.google.com/store/apps/details?id=chat.cipherline.app", LinkGuard.updateUrl("https://play.google.com/store/apps/details?id=chat.cipherline.app"))
        assertEquals("https://apps.apple.com/app/id1", LinkGuard.updateUrl("https://apps.apple.com/app/id1"))
        for (bad in listOf("http://cipherline.chat/x", "https://cipherline.chat.evil.example/", "https://evilcipherline.chat/", "javascript:alert(1)", "intent://x#Intent;end", "market://details?id=x",
            "file:///data/x", "https://user@cipherline.chat/", "https://cipherline.chat:8443/", "", "https://")) assertNull(LinkGuard.updateUrl(bad), bad)
        assertNull(LinkGuard.updateUrl(null))
    }

    @Test fun announcementLinksAreHttpsOnly() {
        assertEquals("https://example.com/a", LinkGuard.announcementLink("https://example.com/a"))
        assertNull(LinkGuard.announcementLink("http://example.com/a"))
        assertNull(LinkGuard.announcementLink("ftp://example.com/a"))
        assertNull(LinkGuard.announcementLink("https://x@example.com/"))
    }

    @Test fun liveKitUrlMustBeWssOnTheDeploymentsOwnDomain() {
        val prod = "https://api.cipherline.chat/v1"
        assertEquals("cipherline.chat", LinkGuard.baseDomain(prod))
        assertEquals("cipherline.chat", LinkGuard.baseDomain("https://api-staging.cipherline.chat/v1"))
        assertEquals("cipherline.chat", LinkGuard.baseDomain("http://10.0.2.2:3005/v1"))
        assertTrue(LinkGuard.liveKitUrl("wss://rtc.cipherline.chat", prod))
        assertTrue(LinkGuard.liveKitUrl("wss://rtc.cipherline.chat:443", prod))
        for (bad in listOf("ws://rtc.cipherline.chat", "https://rtc.cipherline.chat", "wss://rtc.evil.example", "wss://cipherline.chat.evil.example", "wss://evilcipherline.chat",
            "wss://u@rtc.cipherline.chat", "wss://rtc.cipherline.chat:7880", "wss://rtc.cipherline.chat evil", "")) assertFalse(LinkGuard.liveKitUrl(bad, prod), bad)
    }
}
