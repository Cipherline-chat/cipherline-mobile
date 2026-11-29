package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.near.BannerKind
import chat.cipherline.nativeapp.near.OWN_SETUP_PHASES
import chat.cipherline.nativeapp.near.ReceiveEnd
import chat.cipherline.nativeapp.near.S
import chat.cipherline.nativeapp.near.bannerFor
import chat.cipherline.nativeapp.near.keepsService
import chat.cipherline.nativeapp.near.receiveEnd
import chat.cipherline.nativeapp.near.transferNoteLine
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * xfer-bg (owner 2026-11-27): "transferring history doesn't work at least on android … I have to go out of my app to get the authenticator code" and
 * "the banner that pops up saying it's starting a transfer is invisible while in the settings screen".
 */
class XferBgTest {
    private val ends = listOf("idle", "done", "failed", "refused", "expired", "cancelled")

    @Test fun `the asking phone keeps its service from the request on, so leaving the app for an authenticator code does not stop it`() {
        assertTrue("waiting for the computer's answer", keepsService("own_receiver", "awaiting_approval"))
        for (p in OWN_SETUP_PHASES + listOf("transferring", "transfer_paused")) assertTrue(p, keepsService("own_receiver", p))
        for (p in ends) assertFalse(p, keepsService("own_receiver", p))
    }

    @Test fun `the holding phone keeps it from its person's approval on, not while its sheet is up`() {
        assertFalse("the sheet is on screen", keepsService("own_sender", "awaiting_approval"))
        for (p in OWN_SETUP_PHASES + listOf("transferring", "transfer_paused")) assertTrue(p, keepsService("own_sender", p))
        for (p in ends) assertFalse(p, keepsService("own_sender", p))
    }

    @Test fun `sign-in roles and no session are unchanged`() {
        assertFalse(keepsService("new_device", "awaiting_approval")); assertFalse(keepsService("approver", "proving_lan"))
        assertTrue(keepsService("new_device", "transferring")); assertFalse(keepsService("none", "awaiting_approval"))
    }

    @Test fun `the notification says what is happening in each step`() {
        assertEquals("Waiting for ThinkPad to confirm. You can switch apps.", transferNoteLine("awaiting_approval", false, false, false, null, null, "ThinkPad"))
        assertEquals("Connecting to ThinkPad over your Wi-Fi", transferNoteLine("proving_lan", false, false, false, null, null, "ThinkPad"))
        assertEquals("Connecting to Pixel over your Wi-Fi", transferNoteLine("negotiating", true, false, false, null, null, "Pixel"))
        assertEquals("Getting it ready", transferNoteLine("transferring", false, false, false, 0L, 100L, "ThinkPad"))
        assertEquals("Waiting for the connection", transferNoteLine("transfer_paused", false, false, false, 5L, 100L, "ThinkPad"))
        assertEquals("Paused", transferNoteLine("transfer_paused", false, true, false, 5L, 100L, "ThinkPad"))
        assertTrue(transferNoteLine("transferring", false, false, false, 2_000_000L, 9_000_000L, "ThinkPad").contains(" of "))
    }

    @Test fun `a request the app was closed in gets the receive-failed banner with its own words`() {
        assertEquals(ReceiveEnd.Interrupted, receiveEnd("interrupted"))
        assertEquals(BannerKind.ReceiveFailed, bannerFor("own_receiver", "failed", false, false, null, false, false, false, failure = "interrupted"))
        assertNull("a failure before any byte stays on the picker's end screen", bannerFor("own_receiver", "failed", false, false, null, false, false, false, failure = "timeout"))
        assertNull("not over the picker", bannerFor("own_receiver", "failed", false, true, null, false, false, false, failure = "interrupted"))
        assertNull("dismissed", bannerFor("own_receiver", "failed", false, false, null, false, true, false, failure = "interrupted"))
        assertTrue(S.interruptedS.contains("{device}"))
    }

    /** Bug 2: the Settings water column pans UP by 0.4 page heights per zone and is 2.6 pages tall; unclipped, it painted over the top banner slot. */
    @Test fun `the settings sea is clipped to its page so it never paints over the banner slot`() {
        val root = listOf(File("src"), File("app/src")).first { it.isDirectory }
        val sea = root.walkTopDown().first { it.name == "SettingsSea.kt" }.readText()
        val body = sea.substringAfter("fun Modifier.settingsSea(zone: SeaZone): Modifier = composed {")
        assertTrue("clipToBounds before the draw", Regex("""this\.clipToBounds\(\)\.drawWithCache""").containsMatchIn(body))
    }
}
