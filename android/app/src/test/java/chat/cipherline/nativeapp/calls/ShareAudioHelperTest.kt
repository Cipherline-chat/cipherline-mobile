package chat.cipherline.nativeapp.calls

import android.media.AudioManager
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** share-audio-conn: the helper identity mapping, the grant check and the mode choice (docs/specs/share-audio-connection.md). */
class ShareAudioHelperTest {
    private val user = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"

    @Test fun `identity round trips and matches the server format`() {
        val h = ShareAudioHelper.helperIdentity(user)
        assertEquals("$user~share-audio", h)
        assertTrue(ShareAudioHelper.isHelper(h))
        assertEquals(user, ShareAudioHelper.owner(h))
        assertEquals(user, ShareAudioHelper.accountId(h))
    }
    @Test fun `a normal identity is not a helper and accounts for itself`() {
        assertFalse(ShareAudioHelper.isHelper(user))
        assertNull(ShareAudioHelper.owner(user))
        assertEquals(user, ShareAudioHelper.accountId(user))
        assertFalse(ShareAudioHelper.isHelper(null))
        assertFalse(ShareAudioHelper.isHelper(""))
    }
    @Test fun `a suffix in the middle is not a helper`() {
        assertFalse(ShareAudioHelper.isHelper("x~share-audioy"))
    }

    @Test fun `grant needs token url and a helper identity`() {
        val ok = mapOf("token" to "jwt", "livekit_url" to "wss://rtc.example", "identity" to "$user~share-audio")
        val g = ShareAudioHelper.grantOf { ok[it] }
        assertEquals(ShareAudioHelper.Grant("jwt", "wss://rtc.example", "$user~share-audio"), g)
        for (missing in listOf("token", "livekit_url", "identity")) assertNull("missing $missing", ShareAudioHelper.grantOf { if (it == missing) null else ok[it] })
        assertNull("an identity that is not a helper is never accepted", ShareAudioHelper.grantOf { if (it == "identity") user else ok[it] })
        assertNull(ShareAudioHelper.grantOf { "" })
    }

    @Test fun `mode - no audio asked for is Off`() {
        assertEquals(ShareAudioMode.Off, ShareAudioMode.choose(false, 34, helperReady = true))
    }
    @Test fun `mode - Android 9 and below is Off even when asked`() {
        assertEquals(ShareAudioMode.Off, ShareAudioMode.choose(true, 28, helperReady = true))
    }
    @Test fun `mode - helper when the server grants it, else the mixed fallback`() {
        assertEquals(ShareAudioMode.Helper, ShareAudioMode.choose(true, 29, helperReady = true))
        assertEquals(ShareAudioMode.Mixed, ShareAudioMode.choose(true, 34, helperReady = false))
    }
    @Test fun `only the mixed mode puts the share sound on the microphone`() {
        assertTrue(ShareAudioMode.Mixed.micCarriesShareAudio)
        assertFalse(ShareAudioMode.Helper.micCarriesShareAudio)
        assertFalse(ShareAudioMode.Off.micCarriesShareAudio)
    }

    @Test fun `focus loss - helper mode treats the mic like any other (sharingAudio is false there)`() {
        // CallRoom.sharingAudio is true only in the mixed mode, so in helper mode the focus rule is the plain one.
        assertTrue(CallOs.muteOnFocusLoss(ShareAudioMode.Helper.micCarriesShareAudio, AudioManager.MODE_NORMAL))
        // mixed mode keeps android-calls-3's rule: another app's focus must not silence the share, a real phone call must
        assertFalse(CallOs.muteOnFocusLoss(ShareAudioMode.Mixed.micCarriesShareAudio, AudioManager.MODE_NORMAL))
        assertTrue(CallOs.muteOnFocusLoss(ShareAudioMode.Mixed.micCarriesShareAudio, AudioManager.MODE_IN_CALL))
    }

    @Test fun `a 404 or any final refusal is never retried`() {
        assertFalse(ShareAudioHelper.tokenFailureIsTransient(false, "Not Found"))
        assertFalse(ShareAudioHelper.tokenFailureIsTransient(false, "Cannot POST /v1/calls/x/share-audio-token"))
        assertFalse(ShareAudioHelper.tokenFailureIsTransient(false, null))
        assertFalse(ShareAudioHelper.tokenFailureIsTransient(false, "Too many requests"))
    }
    @Test fun `a network error or the not-yet-listed refusal is retried`() {
        assertTrue(ShareAudioHelper.tokenFailureIsTransient(true, "Can't reach Cipherline right now."))
        assertTrue(ShareAudioHelper.tokenFailureIsTransient(false, "Failed: Not sharing a screen in this call"))
    }

    // ── mixed-audio fallback: auto-watch ─────────────────────────────────────────────────────────────

    @Test fun `a live mixed share is watched on its own`() {
        assertTrue(ShareAutoWatch.shouldAutoWatch(sharerMixed = true, sharing = true, watching = false, declined = false))
    }
    @Test fun `never auto-watch a share whose sound Watch can gate`() {
        // helper mode / no sound: the sharer does not say mixed, the Watch button stays
        assertFalse(ShareAutoWatch.shouldAutoWatch(sharerMixed = false, sharing = true, watching = false, declined = false))
    }
    @Test fun `no share up, already watching, or stopped on purpose = no auto-watch`() {
        assertFalse(ShareAutoWatch.shouldAutoWatch(true, sharing = false, watching = false, declined = false))
        assertFalse(ShareAutoWatch.shouldAutoWatch(true, sharing = true, watching = true, declined = false))
        assertFalse(ShareAutoWatch.shouldAutoWatch(true, sharing = true, watching = false, declined = true))
    }
    @Test fun `a decline lasts for that share only`() {
        val declined = setOf("a", "b")
        assertEquals(setOf("a"), ShareAutoWatch.keepDeclined(declined, live = setOf("a", "c")))
        assertEquals(emptySet<String>(), ShareAutoWatch.keepDeclined(declined, live = emptySet()))
    }
    // CallMeta's JSON round trip for `share_audio_mixed` is covered on iOS (CallMetaMixedTests) and live on two emulators: org.json is a stub in JVM unit tests.
}
