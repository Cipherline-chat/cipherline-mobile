package chat.cipherline.nativeapp.near

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.background
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import chat.cipherline.nativeapp.design.Cl
import uniffi.cl_ffi.NearIdentityFfi
import uniffi.cl_ffi.NearStateFfi
import uniffi.cl_ffi.ShownCodeFfi
import uniffi.cl_ffi.TransferOfferFfi
import uniffi.cl_ffi.TransferProgressFfi

/** DEV builds only: `adb shell am start -n chat.cipherline.app/.MainActivity --es page near --es screen b-approve` renders one Near screen from a canned state (screenshots, no peer needed). */
@Composable
fun NearGallery(screen: String, theme: String? = null) {
    androidx.compose.runtime.SideEffect { if (theme != null) chat.cipherline.nativeapp.design.ClTheme.show(chat.cipherline.nativeapp.design.ClTheme.resolve(uniffi.cl_ffi.themeBuiltin(theme))) }
    if (screen in RECOVERY_GALLERY) { RecoveryGallery(screen); return }   // near-android-3: passkeys, recovery, alerts, the permission pop-up
    Near.noSecure = true
    val base = Near.idle()
    val code = ShownCodeFfi("CLN1:GAZTEMZUGU4DGNBVHA3DMMBQGEZTOMRYGQ2TAMJWGM2DKNRRGAYDAMBQGEZDGNBVGY3TQOJQGEZDGNBTGA3DAMZRGQ2TQMBQGQ", "K7QM-42F8", 120u)
    val tr = TransferProgressFfi(false, 912_000_000UL, 2_400_000_000UL, 3200u, 18204u, false)
    val offer = TransferOfferFfi(available = true, estimating = false, totalBytes = 2_400_000_000UL, textBytes = 480_000_000UL, recordCount = 19384u, messages = 18204u, attachments = 1180u, attachmentBytes = 1_920_000_000UL, historyAllowed = true)
    val chk = base.copy(role = "new_device", phase = "proving_ble", peerLabel = "ThinkPad X1", peerPlatform = "windows", checking = "bluetooth")
    val own = base.copy(role = "own_receiver", peerLabel = "Your other device", peerPlatform = null)
    val ap = base.copy(role = "approver", phase = "awaiting_approval", peerLabel = "ThinkPad X1", peerPlatform = "windows", proven = "bluetooth", offer = offer)
    val s: NearStateFfi = when (screen) {
        "a-preparing" -> base.copy(role = "new_device", phase = "creating_session")
        "a-show" -> base.copy(role = "new_device", phase = "showing_code", code = code)
        "a-check" -> chk
        "a-check-lan" -> chk.copy(phase = "proving_lan", checking = "wifi", hint = "same_network")
        "a-check-btoff" -> chk.copy(hint = "bluetooth_off", phase = "proving_lan", checking = "wifi")
        "a-wait" -> chk.copy(phase = "awaiting_approval", checking = null, proven = "bluetooth")
        "a-signing" -> chk.copy(phase = "approving", checking = null, proven = "bluetooth")
        "a-confirm" -> chk.copy(phase = "approved", checking = null, proven = "bluetooth", identity = NearIdentityFfi("u1", "alice_demo", 1234u, "ThinkPad X1"))
        "a-declined" -> chk.copy(phase = "refused", checking = null, refusal = "denied")
        "a-lost" -> chk.copy(phase = "failed", checking = null, failure = "timeout")
        "a-expired" -> chk.copy(phase = "expired", checking = null)
        "c-n" -> chk.copy(phase = "refused", checking = null, refusal = "no_proximity", bleCause = "not_found", lanCause = "not_found")
        "c-n-perm" -> chk.copy(phase = "refused", checking = null, refusal = "no_proximity", bleCause = "denied", lanCause = "denied")
        "b-show" -> base.copy(role = "approver", phase = "showing_code", code = code)
        "b-check" -> chk.copy(role = "approver", peerLabel = "Pixel 9", peerPlatform = "android")
        "b-check-btoff" -> chk.copy(role = "approver", hint = "bluetooth_off", phase = "proving_lan", checking = "wifi")
        // security round F3: a same-network proof is approve-only (no history, "same network" wording); a Bluetooth proof shows the sheet at once, probing
        "b-approve-lan" -> ap.copy(proven = "wifi", offer = offer.copy(historyAllowed = false, available = false))
        "b-approve-probing" -> ap.copy(offer = offer.copy(estimating = true, available = false))
        "b-fail-mismatch" -> base.copy(role = "approver", phase = "failed", failure = "identity_mismatch", peerLabel = "ThinkPad X1", peerPlatform = "windows")
        "b-fail-takeover" -> base.copy(role = "approver", phase = "failed", failure = "taken_over")
        "b-approve-sizing" -> ap.copy(offer = offer.copy(estimating = true, available = false))
        "b-approve" -> ap
        "b-approve-nolan" -> ap.copy(offer = offer.copy(available = false), proven = "bluetooth")
        "b-bio" -> ap.copy(biometricPending = true)
        "b-bio-fail" -> ap.copy(message = "biometric_failed")
        "b-done-xfer" -> ap.copy(phase = "transferring", transfer = tr.copy(sending = true))
        "b-done-only" -> ap.copy(phase = "done", doneNoHistory = true)
        "b-denied" -> ap.copy(phase = "refused", refusal = "denied")
        "b-expired" -> ap.copy(phase = "expired")
        "b-lost" -> ap.copy(phase = "failed", failure = "timeout")
        "b-send-stopped" -> ap.copy(phase = "failed", failure = "timeout", transfer = tr.copy(sending = true))
        "c-a" -> ap.copy(phase = "refused", refusal = "no_proximity", bleCause = "not_found", lanCause = "not_found")
        "e-landing" -> base.copy(role = "new_device", phase = "transferring", peerLabel = "Pixel 9", transfer = tr)
        "e-int" -> base.copy(role = "new_device", phase = "transferring", peerLabel = "Pixel 9", transfer = tr.copy(reconnecting = true))
        "e-paused-me" -> base.copy(role = "new_device", phase = "transfer_paused", peerLabel = "Pixel 9", paused = "me", transfer = tr.copy(paused = true))
        "e-paused-peer" -> base.copy(role = "new_device", phase = "transfer_paused", peerLabel = "Pixel 9", paused = "peer", transfer = tr.copy(paused = true))
        "e-prep" -> base.copy(role = "new_device", phase = "transferring", peerLabel = "Pixel 9", transfer = tr.copy(bytesDone = 0UL))
        "e-done" -> base.copy(role = "new_device", phase = "done", peerLabel = "Pixel 9", doneMessages = 18204u, doneNoHistory = false)
        "e-only" -> base.copy(role = "new_device", phase = "done", peerLabel = "Pixel 9", doneNoHistory = true)
        "e-sender" -> base.copy(role = "approver", phase = "transferring", peerLabel = "ThinkPad X1", transfer = tr.copy(sending = true))
        "e-partial" -> base.copy(role = "new_device", phase = "cancelled", partial = tr)
        "f-sender" -> base.copy(role = "own_sender", phase = "awaiting_approval", peerLabel = "Pixel 9", peerPlatform = "android", offer = offer)
        "f-sender-sizing" -> base.copy(role = "own_sender", phase = "awaiting_approval", peerLabel = "Pixel 9", peerPlatform = "android", offer = offer.copy(estimating = true, available = false))
        "f-sender-bio" -> base.copy(role = "own_sender", phase = "awaiting_approval", peerLabel = "Pixel 9", peerPlatform = "android", offer = offer, biometricPending = true)
        "f-wait", "f-wait-slow" -> own.copy(phase = "awaiting_approval")
        "f-nonet" -> own.copy(phase = "refused", refusal = "no_proximity", lanCause = "not_found")
        "f-declined" -> own.copy(phase = "refused", refusal = "denied")
        "f-noanswer" -> own.copy(phase = "expired")
        "f-failed" -> own.copy(phase = "failed", failure = "protocol")
        "f-stopped" -> own.copy(phase = "failed", failure = "peer_aborted")
        "e-space" -> own.copy(phase = "failed", failure = "storage", transfer = tr.copy(bytesDone = 0UL))
        "e-lost" -> own.copy(phase = "failed", failure = "network", transfer = tr)
        "e-own" -> own.copy(phase = "transferring", transfer = tr)
        "e-own-done" -> own.copy(phase = "done", doneMessages = 18204u, doneConversations = 42u, doneNoHistory = false)
        "e-own-applying" -> own.copy(phase = "transferring", transfer = tr.copy(bytesDone = tr.bytesTotal))
        else -> base
    }
    // The picker's canned devices (a Windows PC online, a Mac seen yesterday, an iPhone that is not connected = still selectable).
    val today = java.time.LocalDate.now()
    val devs = listOf(
        uniffi.cl_ffi.DeviceFfi("d-pc", "ThinkPad X1", "windows", null, null, today.toString(), false),
        uniffi.cl_ffi.DeviceFfi("d-ip", "Dawson’s iPhone", "ios", null, null, today.minusDays(1).toString(), false),
        uniffi.cl_ffi.DeviceFfi("d-mac", "MacBook Air", "macos", null, null, today.minusDays(9).toString(), false),
    )
    Near.ownTarget = if (screen.startsWith("e-own") || screen == "e-space" || screen == "e-lost") "ThinkPad X1" else null
    NearPickGallery.fixture.value = when (screen) {
        "f-pick" -> PickFixture(devs, setOf("d-pc"), null)
        "f-pick-loading" -> PickFixture(null, emptySet(), null)
        "f-pick-error" -> PickFixture(null, emptySet(), null, loadFailed = true)
        "f-pick-empty" -> PickFixture(emptyList(), emptySet(), null)
        "f-wait", "f-nonet", "f-declined", "f-noanswer", "f-failed", "f-stopped" -> PickFixture(devs, setOf("d-pc"), "d-pc")
        "f-wait-slow" -> PickFixture(devs, setOf("d-pc"), "d-pc", slow = true)
        else -> null
    }
    LaunchedEffect(screen) {
        Near.debugState(s)
        when (screen) {
            "e-details" -> { Near.debugState(base.copy(role = "new_device", phase = "transferring", peerLabel = "Pixel 9", transfer = tr)); NearBannerState.detailsOpen.value = true }
            "e-stop" -> { Near.debugState(base.copy(role = "new_device", phase = "transferring", peerLabel = "Pixel 9", transfer = tr)); NearBannerState.stopAsk.value = true }
            "d-bt-pre" -> Near.prePrompt.value = PrePrompt(NearStart.ShowCode(true)) {}
        }
    }
    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        when {
            screen == "a-scan" || screen.startsWith("a-") || screen == "c-n" || screen == "c-n-perm" -> NearNewDeviceFlow(onCreate = {}, onRecovery = {}, onSignedIn = {})
            screen.startsWith("b-") || screen == "c-a" -> NearAddDevicePage(null) {}
            screen.startsWith("e-") -> Box(Modifier.statusBarsPadding()) { NearBanners() }
            screen.startsWith("f-sender") -> NearOwnSenderHost()
            screen.startsWith("f-pick") || screen in setOf("f-wait", "f-wait-slow", "f-nonet", "f-declined", "f-noanswer", "f-failed", "f-stopped") -> Box(Modifier.statusBarsPadding()) { NearPickPage {} }
            screen == "f-offer" -> HistoryOfferSheet {}
            screen == "d-bt-pre" -> NearPermissionHost()
            screen == "f-storage" -> androidx.compose.foundation.layout.Column(Modifier.statusBarsPadding()) { MoveHistoryCard {} }
        }
        NearDialogsHost()
    }
}

/**
 * DEV builds only (xfer-bg): `adb shell am start -n chat.cipherline.app/.MainActivity --es cl_dev_near_state <e-prep|e-own|e-int|e-own-done|idle>`
 * puts a canned own-device transfer state behind the REAL signed-in app (not the gallery page), so the top banner can be checked over every
 * screen (Settings and its panes included). The core's next real state replaces it.
 */
fun nearDevState(screen: String) {
    val own = Near.idle().copy(role = "own_receiver", peerLabel = "Your other device")
    val tr = TransferProgressFfi(false, 912_000_000UL, 2_400_000_000UL, 3200u, 18204u, false)
    Near.ownTarget = "ThinkPad X1"
    NearBannerState.doneDismissed.value = false
    Near.debugState(when (screen) {
        "e-prep" -> own.copy(phase = "transferring", transfer = tr.copy(bytesDone = 0UL))
        "e-own" -> own.copy(phase = "transferring", transfer = tr)
        "e-int" -> own.copy(phase = "transfer_paused", transfer = tr.copy(reconnecting = true))
        "e-own-done" -> own.copy(phase = "done", doneMessages = 18204u, doneConversations = 42u, doneNoHistory = false)
        else -> null
    })
}
