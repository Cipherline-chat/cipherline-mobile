package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.near.NearScreen
import chat.cipherline.nativeapp.near.OwnAskEnd
import chat.cipherline.nativeapp.near.S
import chat.cipherline.nativeapp.near.ownAskEnd
import chat.cipherline.nativeapp.near.ownAskPending
import chat.cipherline.nativeapp.near.ownTransferBegun
import chat.cipherline.nativeapp.near.BannerKind
import chat.cipherline.nativeapp.near.ReceiveEnd
import chat.cipherline.nativeapp.near.bannerFor
import chat.cipherline.nativeapp.near.doneLine
import chat.cipherline.nativeapp.near.keepsService
import chat.cipherline.nativeapp.near.lastActiveText
import chat.cipherline.nativeapp.near.receiveEnd
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** transfer-signin: the sign-in history offer starts the LAN transfer; the server-relayed history sync is gone from the app. */
class TransferSigninTest {
    private fun shipped(): List<File> {
        val root = listOf(File("src"), File("app/src")).first { it.isDirectory }
        return root.walkTopDown().filter { f -> val p = f.path.replace('\\', '/'); f.isFile && f.extension == "kt" && !p.contains("/test/") }.toList()
    }

    @Test fun `no shipped source can reach the retired server-relayed history sync`() {
        val retired = listOf("requestHistory(", "respondHistoryRequest", "pendingHistoryRequests", "historyStatus(", "historySources(", "cancelHistoryRequest",
            "HistoryRequested", "EngineEventFfi.HistorySync", "HistoryRequestFfi", "claimTransfer", "TransferScanScreen", "TransferDataCard", "HistorySyncSheet",
            "NEAR_TRANSFER", "transferEnabled")
        val files = shipped()
        assertTrue(files.size > 100)
        val hits = files.flatMap { f -> val t = f.readText(); retired.filter { t.contains(it) }.map { "${f.name}: $it" } }
        assertEquals(emptyList<String>(), hits)
    }

    @Test fun `an old desktop transfer code is recognised only to point at the LAN transfer`() {
        assertEquals(ScanKind.RetiredTransfer, classifyScan("cipherline://xfer/1?t=AAAAAAAAAAAAAAAAAAAAAA", false))
        assertTrue(RETIRED_XFER_CODE.contains("Transfer from another device") && RETIRED_XFER_CODE.contains("same Wi"))
        assertEquals(ScanKind.SignInApprove, classifyScan("cipherline://link/1?i=x&k=y", false))
    }

    @Test fun `the picker withdraws a waiting request but never a transfer that began`() {
        for (p in listOf("awaiting_approval", "proving_lan", "negotiating", "approving")) assertTrue(p, ownAskPending(p))
        for (p in listOf("transferring", "transfer_paused", "done")) { assertFalse(p, ownAskPending(p)); assertTrue(p, ownTransferBegun(p)) }
        for (p in listOf("awaiting_approval", "proving_lan", "refused", "failed", "expired", "idle")) assertFalse(p, ownTransferBegun(p))
    }

    @Test fun `every end of the request has its own words, and the timeout tells the person to update an old device`() {
        assertEquals(OwnAskEnd.NoNetwork, ownAskEnd(NearScreen.Refused, "no_proximity", null))
        assertEquals(OwnAskEnd.Declined, ownAskEnd(NearScreen.Refused, "denied", null))
        assertEquals(OwnAskEnd.TimedOut, ownAskEnd(NearScreen.Failed, null, "timeout"))
        assertEquals(OwnAskEnd.TimedOut, ownAskEnd(NearScreen.Expired, "expired", null))
        assertFalse(S.fDeclinedTitle.contains("Wi"))   // a "no" is not a network problem
        assertEquals(OwnAskEnd.Stopped, ownAskEnd(NearScreen.Failed, null, "peer_aborted"))
        assertEquals(OwnAskEnd.Failed, ownAskEnd(NearScreen.Failed, null, "protocol"))
        assertTrue(S.fNoanswerBody.contains("latest version") && S.fWaitSlow.contains("update it"))
        assertTrue(S.sNet.contains("same Wi") && S.fPickNet.contains("same Wi"))
    }

    @Test fun `a transfer that broke after it began says why on the banner, and only for the receiving side`() {
        assertEquals(ReceiveEnd.NoSpace, receiveEnd("storage")); assertEquals(ReceiveEnd.Lost, receiveEnd("network")); assertEquals(ReceiveEnd.Lost, receiveEnd(null))
        assertEquals(BannerKind.ReceiveFailed, bannerFor("own_receiver", "failed", false, false, null, false, false, false, hadTransfer = true))
        assertEquals(null, bannerFor("own_receiver", "failed", false, false, null, false, false, false, hadTransfer = false))   // before any byte: the picker says it
        assertEquals(BannerKind.Partial, bannerFor("own_receiver", "failed", false, false, null, true, false, false, hadTransfer = true))   // something arrived: keep / discard
    }

    @Test fun `last active reads as a day, never raw server text`() {
        val today = java.time.LocalDate.of(2026, 11, 24)
        assertEquals("today", lastActiveText("2026-11-24", today))
        assertEquals("yesterday", lastActiveText("2026-11-23T22:10:00.000Z", today))
        assertEquals("Nov 2", lastActiveText("2026-11-02", today))
        assertEquals("Dec 30, 2025", lastActiveText("2025-12-30", today))
        assertEquals("a while ago", lastActiveText(null, today)); assertEquals("a while ago", lastActiveText("garbage-xx", today))
    }

    @Test fun `the background service runs while bytes move or wait to resume (set-up phases are in XferBgTest)`() {
        assertTrue(keepsService("own_receiver", "transferring")); assertTrue(keepsService("own_sender", "transfer_paused"))
        assertFalse(keepsService("own_receiver", "done")); assertFalse(keepsService("none", "transferring"))
    }

    @Test fun `the done line counts chats when the core did`() {
        assertEquals("18,204 messages in 42 chats from ThinkPad. They’re in your chat list now.", doneLine(18204, 42, "ThinkPad"))
        assertEquals("3 messages from ThinkPad.", doneLine(3, null, "ThinkPad"))
        assertEquals("58 messages in 1 chat from cl. They’re in your chat list now.", doneLine(58, 1, "cl"))   // found live: "1 chats"
        assertEquals("1 message from cl.", doneLine(1, null, "cl"))
    }
}
