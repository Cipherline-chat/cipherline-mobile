package chat.cipherline.nativeapp.near

import java.time.ZoneId
import java.util.Locale
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class RecoveryLogicTest {
    /** `cl_sync::passkeys::codes::ALL` (41, near-android-3 added `request_ended`, the v14 round `recovery_limit`). The core test pins the count; this one pins that every code is handled. */
    private val allCodes = listOf(
        "passkeys_unavailable", "passkeys_temporarily_unavailable", "device_not_approved", "passkey_limit", "passkey_exists", "passkey_challenge_invalid",
        "passkey_challenge_expired", "passkey_challenge_mismatch", "passkey_response_invalid", "passkey_verification_failed", "passkey_sign_in_failed",
        "last_recovery_factor", "passkey_not_found", "step_up_failed", "rate_limited", "not_signed_in", "invalid_request", "forbidden", "not_found", "server_error",
        "request_failed", "account_switch_required", "invalid_credentials", "account_locked", "account_disabled", "too_many_attempts", "code_invalid",
        "login_session_expired", "email_verification_required", "recovery_factor_required", "recovery_denied", "recovery_limit", "device_approval_expired",
        "device_approval_required", "device_approval_bad_signature", "no_recovery_scheduled", "request_no_longer_pending", "request_denied",
        "request_expired", "request_ended", "wrong_state",
    )
    private val wholeScreens = setOf("recovery_factor_required", "recovery_denied", "recovery_limit", "request_expired", "request_ended", "request_denied")

    @Test fun `forty-one codes, each one either a screen or a line, never empty`() {
        assertEquals(41, allCodes.size)
        assertEquals(41, allCodes.toSet().size)
        for (c in allCodes) {
            val line = recoveryErrorText(c)
            if (c in wholeScreens) assertNull(line, c) else assertTrue(!line.isNullOrBlank(), c)
            if (c != "last_recovery_factor") assertTrue(!passkeyErrorText(c, "code").isNullOrBlank(), c)
        }
        assertNull(passkeyErrorText("last_recovery_factor", "code"), "G-last is a dialog")
        assertNull(recoveryErrorText(null))
    }

    @Test fun `phase to screen covers every phase and end state`() {
        fun s(phase: String, rec: Boolean = false, notice: String? = null, err: String? = null, kind: String? = null, step: RStep = RStep.Start) = recoveryScreen(phase, rec, notice, err, kind, step)
        assertEquals(RScreen.Start, s("idle"))
        assertEquals(RScreen.Password, s("idle", step = RStep.Password))
        assertEquals(RScreen.Password, s("idle", err = "invalid_credentials"))
        assertEquals(RScreen.Password, s("idle", err = "login_session_expired"))
        assertEquals(RScreen.Start, s("idle", err = "passkey_sign_in_failed"))
        assertEquals(RScreen.Neither, s("idle", err = "recovery_factor_required"))
        assertEquals(RScreen.Cooldown, s("idle", err = "recovery_denied"))
        assertEquals(RScreen.Working, s("signing_in"))
        assertEquals(RScreen.Working, s("registering"))
        assertEquals(RScreen.Code, s("needs_code", kind = "totp"))
        assertEquals(RScreen.Noauth, s("needs_code", kind = "email"))
        assertEquals(RScreen.Passkey, s("needs_passkey"))
        assertEquals(RScreen.Wait, s("waiting", rec = true))
        assertEquals(RScreen.Wait, s("waiting", rec = true, err = "network"), "offline keeps the wait")
        assertEquals(RScreen.Superseded, s("waiting", notice = "stopped_device_active"))
        assertEquals(RScreen.Neither, s("waiting", notice = "recovery_factor_required"))
        assertEquals(RScreen.Neither, s("waiting", err = "recovery_factor_required"))
        assertEquals(RScreen.Cooldown, s("waiting", notice = "recovery_denied"))
        assertEquals(RScreen.Cooldown, s("waiting", err = "recovery_denied"))
        assertEquals(RScreen.Approve, s("waiting"))
        assertEquals(RScreen.Done, s("completed"))
        assertEquals(RScreen.Denied, s("denied", err = "recovery_denied"))
        assertEquals(RScreen.Expired, s("failed", err = "request_expired"))
        assertEquals(RScreen.Password, s("failed", err = "email_verification_required"))
        assertEquals(RScreen.Ended, s("failed", err = "request_ended"))
        assertEquals(RScreen.Ended, s("failed", err = null))
        assertEquals(RScreen.Start, s("something_new"))
    }

    @Test fun `wait countdown floors to the minute and never goes negative`() {
        val now = 1_000_000_000L
        assertEquals(24L to 0L, waitLeft(now + 24 * 3_600_000L, now))
        assertEquals(23L to 59L, waitLeft(now + 24 * 3_600_000L - 1, now))
        assertEquals(0L to 0L, waitLeft(now + 59_999, now))
        assertEquals(0L to 0L, waitLeft(now - 5_000, now))
        assertEquals(0.5f, waitProgress(now - 12 * 3_600_000L, now + 12 * 3_600_000L, now))
        assertEquals(1f, waitProgress(null, now - 1, now))
        assertEquals(0f, waitProgress(now + 10, now + 20, now))
    }

    @Test fun `due words name today, tomorrow or the date in the phone's zone`() {
        val z = ZoneId.of("America/Chicago")
        val now = java.time.ZonedDateTime.of(2026, 11, 20, 21, 0, 0, 0, z).toInstant().toEpochMilli()
        assertEquals("today", dueWords(now + 3_600_000L, now, z, Locale.UK).second)
        assertEquals("22:00", dueWords(now + 3_600_000L, now, z, Locale.UK).first)
        assertEquals("tomorrow", dueWords(now + 4 * 3_600_000L, now, z, Locale.UK).second, "01:00 next day")
        assertEquals("on Sun 22 Nov", dueWords(now + 30 * 3_600_000L, now, z, Locale.UK).second)
        assertEquals(RS.justNow, whenWords(now - 30_000, now, z, Locale.UK))
        assertEquals(RS.justNow, whenWords(null, now, z, Locale.UK))
        assertEquals("today at 20:00", whenWords(now - 3_600_000L, now, z, Locale.UK))
    }

    @Test fun `codes are cleaned before they are sent`() {
        assertEquals("123456", cleanTotp(" 123 456 7"))
        assertEquals("bkup-bkup-bkup-bk", cleanBackup(" bkup-bkup-bkup-bk "))
        assertEquals("abc-1", cleanBackup("a b/c-1!"))
    }

    @Test fun `passkeys unavailable in the order a person fixes it`() {
        assertEquals(PkUnavailable.Server, passkeyUnavailable(false, false, true))
        assertEquals(PkUnavailable.NoLock, passkeyUnavailable(true, false, true))
        assertEquals(PkUnavailable.NoLock, passkeyUnavailable(null, false, false), "not known yet: the phone's own state still counts")
        assertEquals(PkUnavailable.NoProvider, passkeyUnavailable(true, true, true))
        assertNull(passkeyUnavailable(true, true, false))
        for (u in PkUnavailable.entries) assertTrue(unavailableText(u).isNotBlank())
    }

    @Test fun `credential manager failures map to what the person did`() {
        assertEquals(PkFail.Cancelled, pkFailOf("android.credentials.GetCredentialException.TYPE_USER_CANCELED"))
        assertEquals(PkFail.Cancelled, pkFailOf("androidx.credentials.TYPE_CREATE_CREDENTIAL_CANCELLATION_EXCEPTION"))
        assertEquals(PkFail.Cancelled, pkFailOf("android.credentials.CreateCredentialException.TYPE_INTERRUPTED"))
        assertEquals(PkFail.Cancelled, pkFailOf("androidx.credentials.TYPE_CREATE_PUBLIC_KEY_CREDENTIAL_DOM_EXCEPTION/androidx.credentials.TYPE_NOT_ALLOWED_ERROR"))
        assertEquals(PkFail.NoCredential, pkFailOf("android.credentials.GetCredentialException.TYPE_NO_CREDENTIAL"))
        assertEquals(PkFail.NoProvider, pkFailOf("android.credentials.CreateCredentialException.TYPE_NO_CREATE_OPTIONS"))
        assertEquals(PkFail.NoProvider, pkFailOf("androidx.credentials.TYPE_GET_CREDENTIAL_PROVIDER_CONFIGURATION_EXCEPTION"))
        assertEquals(PkFail.NoProvider, pkFailOf("androidx.credentials.TYPE_CREATE_CREDENTIAL_UNSUPPORTED_EXCEPTION"))
        assertEquals(PkFail.Failed, pkFailOf("androidx.credentials.TYPE_CREATE_PUBLIC_KEY_CREDENTIAL_DOM_EXCEPTION/androidx.credentials.TYPE_INVALID_STATE_ERROR"))
        assertEquals(PkFail.Failed, pkFailOf(null))
    }

    @Test fun `passkey rows and labels`() {
        assertEquals("Added 2026-10-02 · last used today", passkeyRowLine("2026-10-02T10:00:00Z", "2026-11-20T08:00:00Z", "2026-11-20"))
        assertEquals("Added 2026-10-02 · last used never", passkeyRowLine("2026-10-02T10:00:00Z", null, "2026-11-20"))
        assertEquals("Passkey on Pixel 9", defaultPasskeyLabel(" Pixel 9 "))
        assertEquals("Passkey on this phone", defaultPasskeyLabel(""))
        assertEquals(64, defaultPasskeyLabel("x".repeat(200)).length)
        assertTrue(labelOk("a")); assertFalse(labelOk("  ")); assertFalse(labelOk("x".repeat(65)))
    }

    @Test fun `the permission pop-up picks the most useful fix and its buttons`() {
        assertNull(needDialog(emptyList(), true))
        assertNull(needDialog(listOf("bluetooth_unsupported"), true), "nothing to fix: no pop-up")
        val d = needDialog(listOf("bluetooth_denied"), sessionLive = true)!!
        assertEquals(listOf(NeedButton.Allow, NeedButton.UseWifi), d.buttons)
        assertEquals(RS.needBtTitle, d.title)
        assertEquals(listOf(NeedButton.OpenSettings, NeedButton.UseWifi), needDialog(listOf("bluetooth_denied", "bluetooth_denied_permanently"), true)!!.buttons, "permanent outranks plain")
        assertEquals(listOf(NeedButton.TurnOn, NeedButton.UseWifi), needDialog(listOf("bluetooth_off"), false)!!.buttons)
        assertEquals("bluetooth_off", needDialog(listOf("local_network_denied", "bluetooth_off"), true)!!.code, "Bluetooth is tried first")
        assertEquals(listOf(NeedButton.Allow, NeedButton.NotNow), needDialog(listOf("local_network_denied"), false)!!.buttons)
        assertEquals(listOf(NeedButton.OpenSettings, NeedButton.NotNow), needDialog(listOf("local_network_denied_permanently"), true)!!.buttons)
        assertEquals(listOf(NeedButton.Ok), needDialog(listOf("local_network_firewall"), true)!!.buttons)
        for (b in NeedButton.entries) assertTrue(needButtonText(b).isNotBlank())
    }

    @Test fun `denied for good only after the app asked and Android stopped offering the rationale`() {
        assertFalse(permanentlyDenied(granted = false, askedBefore = false, showRationale = false), "never asked: the first ask is still possible")
        assertFalse(permanentlyDenied(granted = false, askedBefore = true, showRationale = true), "refused once: ask again")
        assertTrue(permanentlyDenied(granted = false, askedBefore = true, showRationale = false))
        assertFalse(permanentlyDenied(granted = true, askedBefore = true, showRationale = false))
    }

    @Test fun `alerts and their local dismissals`() {
        assertEquals(RS.hPkT, signinAlertTitle("passkey"))
        assertEquals(RS.hAuT, signinAlertTitle("authenticator_idle"))
        assertEquals(RS.hAuRemovedS, signinRemovedBody("authenticator"))
        assertEquals(setOf("a"), keepDismissed(setOf("a", "gone"), listOf("a", "b")))
        assertTrue(keepDismissed(setOf("x"), emptyList()).isEmpty())
    }

    @Test fun `every new string fills its variables`() {
        val (t, d) = "21:52" to "tomorrow"
        assertEquals("“Galaxy” (Android) started recovery with your password and authenticator code. It gets in at 21:52 tomorrow unless you deny it.",
            S.f(RS.hAlS, "device" to "Galaxy", "platform" to "Android", "time" to t, "day" to d))
        assertEquals("20 h 42 min left", S.f(RS.hWaitLeft, "h" to "20", "m" to "42"))
        assertFalse(listOf(RS.hAlS, RS.hWaitLeft, RS.hWaitWhen, RS.hPkS, RS.removeTitle, RS.hAlMeS).any { S.f(it, "device" to "D", "platform" to "P", "time" to "T", "day" to "D", "h" to "1", "m" to "2", "when" to "W").contains('{') })
    }

    @Test fun `security_alert push routing (server v13), inert with the flag off`() {
        assertEquals(SecurityPushAction.Ignore, securityPushAction("security_alert", flagOn = false, appForeground = true))
        assertEquals(SecurityPushAction.Ignore, securityPushAction("security_alert", flagOn = false, appForeground = false))
        assertEquals(SecurityPushAction.Ignore, securityPushAction("approval", flagOn = true, appForeground = true))
        assertEquals(SecurityPushAction.Ignore, securityPushAction(null, flagOn = true, appForeground = true))
        assertEquals(SecurityPushAction.RefreshInApp, securityPushAction("security_alert", flagOn = true, appForeground = true))
        assertEquals(SecurityPushAction.PostNotification, securityPushAction("security_alert", flagOn = true, appForeground = false))
        assertEquals(SecurityTapTarget.Review, securityTapTarget(1, 1))
        assertEquals(SecurityTapTarget.SigninNotice, securityTapTarget(0, 1))
        assertEquals(SecurityTapTarget.DevicesPane, securityTapTarget(0, 0))
        assertEquals("Security alert", RS.secPushT)
    }

    @Test fun `server v14 - the limit is said on the approval screen, a new passkey wait is worded, a change is not announced back`() {
        assertTrue(recoveryLimited("recovery_limit", null)); assertTrue(recoveryLimited(null, "recovery_limit")); assertFalse(recoveryLimited("recovery_denied", null))
        // the ordinary approval screen keeps its code on screen (the limit is a line on it, not a replacement)
        assertEquals(RScreen.Approve, recoveryScreen("waiting", false, "recovery_limit", null, null, RStep.Start))
        assertEquals(RScreen.Approve, recoveryScreen("waiting", false, "stopped_device_active", "recovery_limit", null, RStep.Start), "a refused Start-a-new-recovery answers on the approval screen")
        assertEquals(RScreen.Superseded, recoveryScreen("waiting", false, "stopped_device_active", null, null, RStep.Start))
        assertTrue(passkeyWait("passkey", true)); assertFalse(passkeyWait("passkey", false)); assertFalse(passkeyWait("authenticator", true))
        assertFalse(announcePasskeyChange("dev-A", "dev-A")); assertTrue(announcePasskeyChange("dev-B", "dev-A")); assertTrue(announcePasskeyChange(null, "dev-A")); assertTrue(announcePasskeyChange("dev-A", null))
        assertEquals(RS.gChangedAddedT, passkeyChangeTitle("added")); assertEquals(RS.gChangedRemovedT, passkeyChangeTitle("removed"))
    }
}
