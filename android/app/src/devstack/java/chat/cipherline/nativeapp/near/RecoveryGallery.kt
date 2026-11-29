package chat.cipherline.nativeapp.near

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.SdCard
import uniffi.cl_ffi.FactorStatusFfi
import uniffi.cl_ffi.NearNeedFfi
import uniffi.cl_ffi.PasskeyFfi
import uniffi.cl_ffi.RecoveryAlertFfi

/**
 * DEV builds only: every passkey / recovery / alert / permission pop-up state from a canned core state (near-android-3).
 * `adb shell am start -n chat.cipherline.app/chat.cipherline.nativeapp.MainActivity --es page near --es screen h-wait`
 */
val RECOVERY_GALLERY = listOf(
    "h-start", "h-start-pkfail", "h-pw", "h-pw-bad", "h-pw-verify", "h-totp", "h-totp-bad", "h-totp-rate", "h-working", "h-pk", "h-wait", "h-wait-offline", "h-wait-ready", "h-wait-cancel",
    "h-approve", "h-done", "h-done-recovery", "h-denied", "h-cooldown", "h-neither", "h-noauth", "h-superseded", "h-expired", "h-ended",
    "g-settings", "g-settings-none", "g-settings-nolock", "g-settings-server-off", "g-settings-loaderr", "g-prompt", "g-prompt-required", "g-prompt-date", "g-prompt-totponly",
    "g-add", "g-add-wrong", "g-add-handoff", "g-add-cancelled", "g-add-noprovider", "g-add-limit", "g-add-nolock", "g-ok", "g-rename", "g-remove", "g-remove-stepup", "g-last",
    "h-alert", "h-alert-detail", "h-al-denied", "h-al-me", "h-pk-alert", "h-au-alert", "h-pk-remove", "h-pk-removed", "h-au-removed",
    "h-wait-pk", "h-limit", "h-pk-added", "h-pk-removed-note",   // the integration round: server v14
    "d-need-bt", "d-need-bt-perm", "d-need-bt-off", "d-need-ln", "d-need-ln-perm", "d-need-bt-upfront",
)

@Composable
fun RecoveryGallery(screen: String) {
    Near.noSecure = true
    val now = System.currentTimeMillis()
    val base = Recovery.idle()
    val wait = base.copy(phase = "waiting", isRecovery = true, deviceId = "dev-n", startedMs = now - 3 * 3_600_000L, dueAtMs = now + 20 * 3_600_000L + 42 * 60_000L, expiresAtMs = now + 44 * 3_600_000L, route = "authenticator")
    val today = java.time.LocalDate.now().toString()
    val pks = listOf(
        PasskeyFfi("pk1", "Passkey on Pixel 9", "2026-10-02T10:00:00Z", today + "T08:00:00Z", "multiDevice", true, listOf("internal"), false),
        PasskeyFfi("pk2", "Old phone", "2026-06-11T10:00:00Z", null, "singleDevice", false, listOf("internal"), true),
    )
    androidx.compose.runtime.remember(screen) {
        val rstate = when (screen) {
            "h-start" -> base
            "h-start-pkfail" -> base.copy(route = "passkey", errorCode = "passkey_sign_in_failed")
            "h-pw-bad" -> base.copy(errorCode = "invalid_credentials")
            "h-pw-verify" -> base.copy(phase = "failed", errorCode = "email_verification_required", email = "pat@example.com")
            "h-totp" -> base.copy(phase = "needs_code", codeKind = "totp")
            "h-totp-bad" -> base.copy(phase = "needs_code", codeKind = "totp", errorCode = "code_invalid")
            "h-totp-rate" -> base.copy(phase = "needs_code", codeKind = "totp", errorCode = "too_many_attempts", retryAfterS = 60uL)
            "h-working" -> base.copy(phase = "registering")
            "h-pk" -> base.copy(phase = "needs_passkey", passkeyOptionsJson = "{}")
            "h-wait", "h-wait-cancel" -> wait
            "h-wait-pk" -> wait.copy(route = "passkey")
            "h-limit" -> base.copy(phase = "waiting", isRecovery = false, deviceId = "dev-n", approvalCode = "482913", notice = "recovery_limit")
            "h-wait-offline" -> wait.copy(errorCode = "network")
            "h-wait-ready" -> wait.copy(dueAtMs = now - 5_000, ready = true, startedMs = now - 24 * 3_600_000L)
            "h-approve" -> base.copy(phase = "waiting", isRecovery = false, deviceId = "dev-n", approvalCode = "482913")
            "h-done" -> base.copy(phase = "completed", completedBy = "passkey", route = "passkey")
            "h-done-recovery" -> base.copy(phase = "completed", completedBy = "recovery_wait", offerSignOutOthers = true, route = "authenticator")
            "h-denied" -> base.copy(phase = "denied", errorCode = "recovery_denied")
            "h-cooldown" -> base.copy(phase = "waiting", isRecovery = false, notice = "recovery_denied", deniedUntilMs = now + 21 * 3_600_000L)
            "h-neither" -> base.copy(phase = "waiting", isRecovery = false, notice = "recovery_factor_required")
            "h-noauth" -> base.copy(phase = "needs_code", codeKind = "email")
            "h-superseded" -> base.copy(phase = "waiting", isRecovery = false, notice = "stopped_device_active")
            "h-expired" -> base.copy(phase = "failed", errorCode = "request_expired")
            "h-ended" -> base.copy(phase = "failed", errorCode = "request_ended")
            else -> base
        }
        Recovery.galleryCancelAsk = screen == "h-wait-cancel"
        Recovery.debug(rstate)
        // passkeys
        Passkeys.canned = true; RecoveryAlerts.canned = true
        PasskeyPlatform.forceSecure = screen != "g-settings-nolock" && screen != "g-add-nolock"
        val st = FactorStatusFfi(known = true, hasFactor = true, factors = listOf("passkey"), passkeysEnabled = true, factorRequired = false, needsFactor = false, promptDue = false, dismissible = true,
            snoozedUntilMs = null, stepUp = "code", requiredFromMs = null, hasPasskey = true, hasAuthenticator = true)
        val needs = st.copy(hasFactor = false, factors = emptyList(), needsFactor = true, promptDue = true, hasPasskey = false, hasAuthenticator = false, stepUp = "password")
        Passkeys.list.value = when (screen) { "g-settings-none", "g-settings-nolock" -> emptyList(); "g-settings-server-off" -> emptyList(); "g-settings-loaderr" -> null; else -> pks }
        Passkeys.loadError.value = when (screen) { "g-settings-server-off" -> "passkeys_unavailable"; "g-settings-loaderr" -> "network"; else -> null }
        Passkeys.status.value = when (screen) {
            "g-settings-none", "g-settings-nolock", "g-prompt" -> needs
            "g-prompt-required" -> needs.copy(factorRequired = true, dismissible = false)
            "g-prompt-date" -> needs.copy(requiredFromMs = now + 40L * 86_400_000L)
            "g-prompt-totponly" -> needs.copy(passkeysEnabled = false)
            "g-settings-server-off" -> st.copy(passkeysEnabled = false)
            else -> st
        }
        // alerts
        val alert = RecoveryAlertFfi("dev-x", "Galaxy S23", "android", null, now - 2 * 3_600_000L, now + 22 * 3_600_000L, 22uL * 3600uL, false, now + 46 * 3_600_000L)
        RecoveryAlerts.alerts.value = if (screen == "h-alert" || screen == "h-alert-detail") listOf(alert) else emptyList()
        RecoveryAlerts.dismissed.value = emptySet()
        RecoveryAlerts.signins.value = when (screen) {
            "h-pk-alert", "h-pk-remove" -> listOf(RecoveryAlerts.Signin("dev-y", "iPhone 15", "ios", "passkey", now - 20_000))
            "h-au-alert" -> listOf(RecoveryAlerts.Signin("dev-z", "ThinkPad X1", "windows", "authenticator", now - 3 * 60_000))
            else -> emptyList()
        }
        RecoveryAlerts.changes.value = when (screen) {
            "h-pk-added" -> listOf(RecoveryAlerts.PasskeyChange("added", "Passkey on iPhone 16", now - 120_000))
            "h-pk-removed-note" -> listOf(RecoveryAlerts.PasskeyChange("removed", "Old security key", now - 120_000))
            else -> emptyList()
        }
        RecoveryAlerts.review.value = if (screen == "h-alert-detail") alert else null
        RecoveryAlerts.removeAsk.value = if (screen == "h-pk-remove") RecoveryAlerts.signins.value.first() else null
        RecoveryAlerts.result.value = when (screen) {
            "h-al-denied" -> RecoveryAlerts.Result.Denied("Galaxy S23")
            "h-al-me" -> RecoveryAlerts.Result.Me("Galaxy S23", now + 22 * 3_600_000L)
            "h-pk-removed" -> RecoveryAlerts.Result.Removed("passkey")
            "h-au-removed" -> RecoveryAlerts.Result.Removed("authenticator")
            else -> null
        }
        // the permission pop-up
        val need = { code: String, what: String, action: String -> NearNeedFfi(what, code, action) }
        val chk = Near.idle().copy(role = "new_device", phase = "proving_ble", peerLabel = "ThinkPad X1", peerPlatform = "windows", checking = "bluetooth")
        when (screen) {
            "d-need-bt" -> Near.debugState(chk.copy(needs = listOf(need("bluetooth_denied", "bluetooth", "ask")), hint = "bluetooth_denied"))
            "d-need-bt-perm" -> Near.debugState(chk.copy(needs = listOf(need("bluetooth_denied_permanently", "bluetooth", "open_settings")), hint = "bluetooth_denied"))
            "d-need-bt-off" -> Near.debugState(chk.copy(needs = listOf(need("bluetooth_off", "bluetooth", "turn_on")), hint = "bluetooth_off"))
            "d-need-ln" -> Near.debugState(chk.copy(phase = "proving_lan", checking = "wifi", needs = listOf(need("local_network_denied", "local_network", "ask"))))
            "d-need-ln-perm" -> Near.debugState(chk.copy(phase = "proving_lan", checking = "wifi", needs = listOf(need("local_network_denied_permanently", "local_network", "open_settings"))))
            "d-need-bt-upfront" -> { Near.debugState(Near.idle().copy(role = "new_device", phase = "showing_code")); NearNeeds.upfront.value = listOf("bluetooth_denied_permanently") }
            else -> {}
        }
        NearNeeds.answered.value = emptySet()
        Unit
    }

    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        when {
            screen.startsWith("h-") && screen !in setOf("h-alert", "h-alert-detail", "h-al-denied", "h-al-me", "h-pk-alert", "h-au-alert", "h-pk-remove", "h-pk-removed", "h-au-removed", "h-pk-added", "h-pk-removed-note") ->
                NearRecoveryFlow(onBack = {}, onSignedIn = {}, onClassic = {}, startStep = if (screen == "h-pw") RStep.Password else RStep.Start)
            screen.startsWith("g-settings") || screen in setOf("g-rename", "g-remove", "g-remove-stepup", "g-last") -> Column(Modifier.statusBarsPadding().verticalScroll(rememberScrollState()).padding(12.dp)) {
                SdCard("Account security") { PasskeyRows() }
                when (screen) {
                    "g-rename" -> RenameSheet(pks[0]) {}
                    "g-remove" -> RemoveFlow(pks[0], onLast = {}) {}
                    "g-remove-stepup" -> RemoveFlow(pks[0], onLast = {}, startConfirmed = true) {}
                    "g-last" -> chat.cipherline.nativeapp.ui.ConfirmDialog(RS.gLastTitle, RS.gLastBody, RS.gSPkAdd, onConfirm = {}, onDismiss = {})
                }
            }
            screen.startsWith("g-prompt") -> FactorPromptSheet(Passkeys.status.value!!) {}
            screen.startsWith("g-add") || screen == "g-ok" -> AddPasskeyFlow(
                startAt = when (screen) { "g-ok" -> AddStep.Ok; "g-add-handoff" -> AddStep.Handoff; else -> AddStep.Proof },
                startLine = when (screen) { "g-add-wrong" -> RS.gStepUpWrongTotp; "g-add-cancelled" -> RS.gCancelled; "g-add-noprovider" -> RS.gUnavailProvider; "g-add-limit" -> RS.gLimit; else -> null },
            ) {}
            screen in setOf("h-alert", "h-pk-alert", "h-au-alert", "h-alert-detail", "h-pk-remove", "h-pk-added", "h-pk-removed-note") -> Column(Modifier.statusBarsPadding()) { NearBanners() }
            screen.startsWith("d-need") -> when (screen) {
                "d-need-bt-upfront" -> NearNewDeviceFlow(onCreate = {}, onRecovery = {}, onSignedIn = {})
                else -> NearNewDeviceFlow(onCreate = {}, onRecovery = {}, onSignedIn = {})
            }
        }
        if (screen.startsWith("h-a") || screen.startsWith("h-pk") || screen.startsWith("h-au")) RecoveryAlertHostCanned()
        NearDialogsHost()
    }
}

/** The alert host without the core subscription (canned states only). */
@Composable
private fun RecoveryAlertHostCanned() {
    val review = RecoveryAlerts.review.value
    review?.let { AlertDetailSheet(it) }
    RecoveryAlerts.removeAsk.value?.let { s -> chat.cipherline.nativeapp.ui.ConfirmDialog(S.f(RS.removeTitle, "device" to s.deviceName), RS.removeBody, RS.removeBtn, onConfirm = {}, onDismiss = {}) }
    RecoveryAlerts.result.value?.let { ResultSheet(it) }
}
