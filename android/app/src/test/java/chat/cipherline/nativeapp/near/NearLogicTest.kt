package chat.cipherline.nativeapp.near

import javax.crypto.Cipher
import javax.crypto.spec.SecretKeySpec
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class NearLogicTest {
    // ── UUIDs: the vector is cl_near::ble::advert_uuid(k = 00..0f, r = 10..1b) = AES-128(k, r || "CLN1"), computed independently (python `cryptography`).
    private val k = ByteArray(16) { it.toByte() }
    private val r = ByteArray(12) { (0x10 + it).toByte() }
    private val vectorText = "6f7eadb4-7881-fa09-e4fc-2a9925298744"

    @Test fun `AES vector reproduces the core's advertised UUID text`() {
        val c = Cipher.getInstance("AES/ECB/NoPadding").apply { init(Cipher.ENCRYPT_MODE, SecretKeySpec(k, "AES")) }
        val u = c.doFinal(r + "CLN1".toByteArray())
        assertEquals(vectorText, coreUuidText(uuidFromBytes(u)))
    }

    @Test fun `text to bytes keeps big-endian order`() {
        val u = assertNotNull(parseCoreUuid(vectorText))
        assertEquals("6f7eadb47881fa09e4fc2a9925298744", uuidToBytes(u).joinToString("") { "%02x".format(it) })
    }

    @Test fun `on-air bytes are little-endian and round-trip`() {
        val u = assertNotNull(parseCoreUuid(vectorText))
        val air = uuidToAirBytes(u)
        assertEquals(0x44.toByte(), air[0]); assertEquals(0x6f.toByte(), air[15])
        assertContentEquals(uuidToBytes(u).reversedArray(), air)
        assertEquals(vectorText, coreUuidText(uuidFromAirBytes(air)))
    }

    @Test fun `upper case text from the platform is lowered for the core`() {
        val u = assertNotNull(parseCoreUuid(vectorText.uppercase()))
        assertEquals(vectorText, coreUuidText(u))
    }

    @Test fun `malformed uuid text is rejected`() {
        assertNull(parseCoreUuid("6f7eadb478 81fa09e4fc2a9925298744")); assertNull(parseCoreUuid(vectorText.replace("-", ""))); assertNull(parseCoreUuid(""))
    }

    @Test fun `16-bit uuids expanded on the base uuid are not 128-bit service uuids`() {
        assertTrue(isBaseExpanded(java.util.UUID.fromString("0000180f-0000-1000-8000-00805f9b34fb")))
        assertFalse(isBaseExpanded(assertNotNull(parseCoreUuid(vectorText))))
    }

    // ── permission / adapter decision table ──
    private fun adapter(sdk: Int = 34, present: Boolean = true, adv: Boolean = true, scan: Boolean = true, pending: Boolean = false, on: Boolean = true, advertiser: Boolean = true) =
        decideAdapter(sdk, present, adv, scan, pending, on, advertiser)

    @Test fun `adapter table`() {
        assertEquals(Adapter.Usable, adapter())
        assertEquals(Adapter.Unsupported, adapter(sdk = 30), "Android 8-11 skip Bluetooth")
        assertEquals(Adapter.Unsupported, adapter(sdk = 26))
        assertEquals(Adapter.Unsupported, adapter(present = false), "the emulator")
        assertEquals(Adapter.Denied, adapter(adv = false))
        assertEquals(Adapter.Denied, adapter(scan = false))
        assertEquals(Adapter.Unknown, adapter(adv = false, scan = false, pending = true), "dialog up")
        assertEquals(Adapter.Unknown, adapter(scan = false, pending = true))
        assertEquals(Adapter.Off, adapter(on = false))
        assertEquals(Adapter.Denied, adapter(adv = false, on = false), "permission first")
        assertEquals(Adapter.Usable, adapter(pending = true), "granted: a stale pending flag changes nothing")
        assertEquals(Adapter.Unsupported, adapter(advertiser = false))
        assertEquals(Adapter.Off, adapter(on = false, advertiser = false), "the advertiser is null while off")
    }

    @Test fun `pre-prompt decision`() {
        assertTrue(needsBluetoothPrePrompt(34, true, false, false, false))
        assertTrue(needsBluetoothPrePrompt(31, true, true, false, false))
        assertFalse(needsBluetoothPrePrompt(34, true, true, true, false), "granted")
        assertFalse(needsBluetoothPrePrompt(34, true, false, false, true), "already answered")
        assertFalse(needsBluetoothPrePrompt(30, true, false, false, false), "pre-12 never asks")
        assertFalse(needsBluetoothPrePrompt(34, false, false, false, false), "no adapter: nothing to ask for")
    }

    @Test fun `local network permission is only for apps that target Android 17`() {
        assertFalse(needsLocalNetworkPrompt(37, 36, false), "today: targetSdk 36")
        assertFalse(needsLocalNetworkPrompt(36, 37, false))
        assertTrue(needsLocalNetworkPrompt(37, 37, false))
        assertFalse(needsLocalNetworkPrompt(37, 37, true))
    }

    // ── state -> screen ──
    @Test fun `every core phase maps to a screen`() {
        val phases = listOf("idle", "creating_session", "showing_code", "scanning", "peer_connected", "negotiating", "proving_ble", "proving_lan", "proof_verified", "awaiting_approval",
            "approving", "approved", "transferring", "transfer_paused", "done", "refused", "expired", "cancelled", "failed")
        val screens = phases.map { screenFor(it) }
        assertEquals(NearScreen.None, screens[0]); assertTrue(screens.drop(1).none { it == NearScreen.None })
        assertEquals(NearScreen.Checking, screenFor("proving_lan")); assertEquals(NearScreen.Checking, screenFor("peer_connected"))
        assertEquals(NearScreen.None, screenFor("something_new"))
    }

    @Test fun `live phases`() {
        assertTrue(isLive("proving_ble")); assertTrue(isLive("transferring")); assertTrue(isLive("transfer_paused"))
        assertFalse(isLive("done")); assertFalse(isLive("refused")); assertFalse(isLive("idle")); assertFalse(isLive("failed"))
    }

    // ── ETA ──
    @Test fun `eta waits for 10 s and 5 percent and never shows seconds`() {
        assertNull(etaMinutes(9_000, 500, 1000)); assertNull(etaMinutes(20_000, 40, 1000)); assertNull(etaMinutes(20_000, 0, 1000)); assertNull(etaMinutes(20_000, 10, 0))
        assertEquals(1, etaMinutes(10_000, 900, 1000))
        assertEquals(9, etaMinutes(60_000, 100, 1000))
    }

    // ── typed codes ──
    @Test fun `typed code input forms`() {
        for (s in listOf("K7QM-42F8", "k7qm 42f8", "K7QM·42F8", "k7qm42f8")) assertEquals("K7QM42F8", normalizeTyped(s), s)
        assertEquals("01110110", normalizeTyped("OIlL-0110")); assertEquals("K7QM42F8", normalizeTyped("K7QM42F8999"))
        assertEquals("K7QM·42F8", typedDisplay("K7QM-42F8")); assertEquals("K 7 Q M, 4 2 F 8", typedSpelled("K7QM-42F8"))
    }

    @Test fun `cause wording`() {
        assertEquals("didn’t find it nearby", bleCauseText("not_found")); assertEquals("Bluetooth was off", bleCauseText("off")); assertEquals("not on the same network", lanCauseText(null))
        assertTrue(bothBlockedByPermission("denied", "denied")); assertFalse(bothBlockedByPermission("not_found", "denied")); assertFalse(bothBlockedByPermission("denied", "not_found"))
    }

    @Test fun `code classification`() {
        assertEquals(NearCodeKind.Cipherline, classifyNearText(" CLN1:ABCDEF ")); assertEquals(NearCodeKind.NotOurs, classifyNearText("https://example.com"))
    }

    @Test fun `bytes format`() { assertEquals("2.4 GB", fmtBytes((2.4 * 1073741824).toLong())); assertEquals("512 KB", fmtBytes(512 * 1024)); assertEquals("7 B", fmtBytes(7)) }

    // ── banners ──
    private fun banner(role: String = "new_device", phase: String, re: Boolean = false, page: Boolean = false, noHist: Boolean? = null, partial: Boolean = false, dd: Boolean = false, od: Boolean = false, paused: String? = null, bytes: Long = 1L, had: Boolean = false) =
        bannerFor(role, phase, re, page, noHist, partial, dd, od, paused, bytes, had)

    @Test fun `banner table`() {
        assertEquals(BannerKind.Transferring, banner(phase = "transferring"))
        assertEquals(BannerKind.Reconnecting, banner(phase = "transfer_paused")); assertEquals(BannerKind.Reconnecting, banner(phase = "transferring", re = true))
        assertEquals(BannerKind.Transferring, banner("approver", "transferring"))
        assertEquals(BannerKind.Incoming, banner("approver", "awaiting_approval")); assertNull(banner("approver", "awaiting_approval", page = true), "the Add a device page is already showing it")
        assertEquals(BannerKind.Done, banner(phase = "done", noHist = false)); assertNull(banner(phase = "done", noHist = false, dd = true))
        assertEquals(BannerKind.Only, banner(phase = "done", noHist = true)); assertNull(banner(phase = "done", noHist = true, od = true), "dismissed for good")
        assertNull(banner("approver", "done", noHist = true), "approve-only: the approver's page said it")
        assertEquals(BannerKind.Partial, banner(phase = "cancelled", partial = true)); assertNull(banner(phase = "cancelled"))
        assertNull(banner("none", "idle"))
    }

    @Test fun `paused on purpose is not the same as interrupted`() {
        assertEquals(BannerKind.Paused, banner(phase = "transfer_paused", paused = "me"))
        assertEquals(BannerKind.Paused, banner(phase = "transfer_paused", paused = "peer"))
        assertEquals(BannerKind.Paused, banner("approver", "transfer_paused", paused = "peer"))
        assertEquals(BannerKind.Paused, banner(phase = "approved", paused = "me"), "paused while the account confirmation is still up")
        assertEquals(BannerKind.Reconnecting, banner(phase = "transfer_paused", paused = null), "no `paused` = the connection dropped")
        assertNull(banner(phase = "idle", paused = "me"), "a stale flag outside a transfer shows nothing")
    }

    @Test fun `zero bytes is preparing, not 0 of N`() {
        assertEquals(BannerKind.Preparing, banner(phase = "transferring", bytes = 0))
        assertEquals(BannerKind.Preparing, banner("approver", "transferring", bytes = 0))
        assertEquals(BannerKind.Transferring, banner(phase = "transferring", bytes = 1))
        assertEquals(BannerKind.Reconnecting, banner(phase = "transferring", re = true, bytes = 0), "a dropped connection wins over preparing")
    }

    @Test fun `transfer view`() {
        assertEquals(TransferView.PausedByMe, transferView("transfer_paused", "me", false, 5))
        assertEquals(TransferView.PausedByPeer, transferView("transfer_paused", "peer", false, 5))
        assertEquals(TransferView.Reconnecting, transferView("transfer_paused", null, false, 5))
        assertEquals(TransferView.Reconnecting, transferView("transferring", null, true, 5))
        assertEquals(TransferView.Preparing, transferView("transferring", null, false, 0))
        assertEquals(TransferView.Moving, transferView("transferring", null, false, 1))
        assertEquals(TransferView.PausedByMe, transferView("transferring", "me", false, 0), "paused beats preparing")
    }

    @Test fun `history counts sentence`() {
        assertEquals("18,204 messages and 1,180 attachments", historyCounts(18204, 1180, true))
        assertEquals("18,204 messages", historyCounts(18204, 1180, false), "attachments switched off")
        assertEquals("1 message and 1 attachment", historyCounts(1, 1, true))
        assertEquals("0 messages", historyCounts(0, 0, true))
        assertEquals("12 messages", historyCounts(12, 0, true), "none to name")
    }

    @Test fun `local network report is only made when Android knows`() {
        assertNull(localNetworkReport(35, 36, false, false), "today: no gate, nothing to report")
        assertNull(localNetworkReport(37, 36, false, false), "Android 17 but we target 36: not gated")
        assertEquals("denied", localNetworkReport(37, 37, false, false))
        assertEquals("granted", localNetworkReport(37, 37, true, false))
        assertEquals("granted", localNetworkReport(35, 36, false, true), "a local connection worked")
        assertEquals("granted", localNetworkReport(37, 37, false, true), "it worked, so it is allowed")
    }

    @Test fun `transfer subtitle is bytes only`() {
        assertEquals("912 MB of 2.3 GB", transferSubtitle(912L shl 20, 2400L shl 20, null))
        assertEquals("1 MB of 4 MB · about 3 min left", transferSubtitle(1L shl 20, 4L shl 20, 3))
    }

    @Test fun `the app PIN never replaces a credential that exists`() {
        assertEquals(GateKind.Biometric, decideGate(0, true), "enrolled: the platform prompt, even with an app PIN on")
        assertEquals(GateKind.Biometric, decideGate(0, false))
        assertEquals(GateKind.AppPin, decideGate(11, true), "nothing enrolled, no secure lock screen")
        assertEquals(GateKind.AppPin, decideGate(12, true), "no hardware")
        assertEquals(GateKind.None, decideGate(11, false)); assertEquals(GateKind.None, decideGate(12, false))
        for (transient in listOf(1, 15, -2, -1, 7, 9)) assertEquals(GateKind.None, decideGate(transient, true), "transient/unknown status $transient on a phone that may have a credential fails closed")
    }

    @Test fun `five wrong PINs lock the gate for a minute, a right one resets`() {
        val a = PinAttempts()
        repeat(4) { a.record(false, 1_000) }; assertFalse(a.blocked(1_000))
        a.record(true, 1_000); repeat(4) { a.record(false, 2_000) }; assertFalse(a.blocked(2_000), "a right PIN reset the count")
        a.record(false, 2_000); assertTrue(a.blocked(2_001)); assertTrue(a.blocked(61_999)); assertFalse(a.blocked(62_000))
        repeat(4) { a.record(false, 70_000) }; assertFalse(a.blocked(70_000), "the count restarts after a lock")
    }

    @Test fun `a sender whose transfer broke is told the device IS signed in`() {
        assertEquals(BannerKind.SendStopped, banner("approver", "failed", had = true))
        assertEquals(BannerKind.SendStopped, banner("own_sender", "failed", had = true))
        assertNull(banner("approver", "failed", had = false), "failed before any transfer: the lost-touch page says it")
        assertNull(banner("approver", "failed", had = true, dd = true), "dismissed")
        assertNull(banner("new_device", "failed", had = true), "the new device has its own screens")
    }

    @Test fun `history ui - a same-network proof is approve only, a Bluetooth proof probes then offers`() {
        assertEquals(HistoryUi.LanOnly, historyUi(false, "wifi", false, true))      // even if the probe says available
        assertEquals(HistoryUi.LanOnly, historyUi(false, "bluetooth", true, false))
        assertEquals(HistoryUi.LanOnly, historyUi(null, "wifi", false, false))      // an older core: the proof decides
        assertEquals(HistoryUi.Probing, historyUi(true, "bluetooth", true, false))  // the sheet is up at once
        assertEquals(HistoryUi.Available, historyUi(true, "bluetooth", false, true)) // flips when the probe succeeds
        assertEquals(HistoryUi.Unavailable, historyUi(true, "bluetooth", false, false))
    }

    @Test fun `B5 - an expired or unanswered request is a timeout, only a missing network says not on the same Wi-Fi`() {
        assertEquals(OwnAskEnd.TimedOut, ownAskEnd(NearScreen.Expired, null, null))
        assertEquals(OwnAskEnd.TimedOut, ownAskEnd(NearScreen.Failed, null, "timeout"))
        assertEquals(OwnAskEnd.TimedOut, ownAskEnd(NearScreen.Failed, null, "no_answer"))
        assertEquals(OwnAskEnd.NoNetwork, ownAskEnd(NearScreen.Refused, "no_proximity", null))
        assertEquals(OwnAskEnd.NoNetwork, ownAskEnd(NearScreen.Failed, null, "network"))
        assertEquals(OwnAskEnd.Declined, ownAskEnd(NearScreen.Refused, "denied", null))
        assertEquals(OwnAskEnd.Failed, ownAskEnd(NearScreen.Failed, null, "storage"))
        assertEquals(OwnAskEnd.Failed, ownAskEnd(NearScreen.Failed, null, null))
    }

    @Test fun `the PC said no - busy and an older device's earlier request are not the person's not now`() {
        assertEquals(OwnAskEnd.Busy, ownAskEnd(NearScreen.Refused, "busy", null))
        assertEquals(OwnAskEnd.EarlierRequest, ownAskEnd(NearScreen.Refused, "earlier_request", null))
        assertEquals(OwnAskEnd.Declined, ownAskEnd(NearScreen.Refused, "denied", null))
        assertEquals(OwnAskEnd.Declined, ownAskEnd(NearScreen.Refused, "locked", null))
        assertEquals(OwnAskEnd.NoNetwork, ownAskEnd(NearScreen.Refused, "no_proximity", null))
        assertFalse(S.fBusyTitle.contains("not now")); assertFalse(S.fEarlierTitle.contains("not now"))
        assertTrue(S.fBusy.contains("Nothing was sent")); assertTrue(S.fEarlier.contains("Nothing was sent"))
    }

    @Test fun `B3 - a phone is always pickable, a computer only when connected`() {
        assertTrue(pickerSelectable("ios", false)); assertTrue(pickerSelectable("Android", false))
        assertFalse(pickerSelectable("linux", false)); assertFalse(pickerSelectable("windows", false)); assertFalse(pickerSelectable(null, false))
        assertTrue(pickerSelectable("linux", true))
    }

    @Test fun `B8 - the receiver at total of total is applying, nobody else and nothing paused or reconnecting is`() {
        assertTrue(isApplying("own_receiver", "transferring", null, false, 112, 112))
        assertTrue(isApplying("new_device", "transferring", null, false, 200, 100))
        assertFalse(isApplying("own_receiver", "transferring", null, false, 111, 112), "still moving")
        assertFalse(isApplying("own_receiver", "transferring", null, false, 0, 0), "nothing counted yet = preparing, not applying")
        assertFalse(isApplying("own_sender", "transferring", null, false, 112, 112), "the sender has nothing to apply")
        assertFalse(isApplying("approver", "transferring", null, false, 112, 112))
        assertFalse(isApplying("own_receiver", "transferring", "me", false, 112, 112), "paused on purpose")
        assertFalse(isApplying("own_receiver", "transferring", null, true, 112, 112), "reconnecting")
        assertFalse(isApplying("own_receiver", "done", null, false, 112, 112))
    }

    @Test fun `a device label loses control, bidi and zero-width characters and is capped at 64 code points`() {
        assertEquals("Pixel 9", cleanLabel("Pixel‮ 9\u0000"))
        assertEquals("abcde", cleanLabel("a​b‎c؜d﻿e"))
        assertEquals("", cleanLabel("‮⁦ "))
        assertEquals("", cleanLabel(null))
        assertEquals(64, cleanLabel("x".repeat(200)).length)
        // counted in code points, never splitting a surrogate pair
        assertEquals(64, cleanLabel("😀".repeat(100)).codePointCount(0, cleanLabel("😀".repeat(100)).length))
    }
}
