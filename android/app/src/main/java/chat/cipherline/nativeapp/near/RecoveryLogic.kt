package chat.cipherline.nativeapp.near

import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.time.temporal.ChronoUnit
import java.util.Locale

/*
 * Pure rules behind the passkey, recovery and permission screens (unit-tested in RecoveryLogicTest). Every decision is taken on the core's
 * stable codes (`AuthErrorFfi.Refused.code`, `RecoveryStateFfi.phase / notice / error_code`, `NearNeedFfi.code`), never on English text.
 */

// ── recovery on the new device ──────────────────────────────────────────────────────────────────────────────────────────

/** The screens of flow H on the new device. */
enum class RScreen { Start, Password, Code, Passkey, Working, Wait, Approve, Done, Denied, Cooldown, Neither, Noauth, Superseded, Expired, Ended }

/** What the person last chose while the core is `idle` (the core has no state for "the password form is open"). */
enum class RStep { Start, Password }

/** Core state -> screen. [step] only matters while the core is idle. */
fun recoveryScreen(phase: String, isRecovery: Boolean, notice: String?, errorCode: String?, codeKind: String?, step: RStep): RScreen = when (phase) {
    "idle" -> when (errorCode) {
        "recovery_factor_required" -> RScreen.Neither
        "recovery_denied" -> RScreen.Cooldown
        // A wrong password / an unverified email / a lapsed code session is reported on the password form.
        "invalid_credentials", "email_verification_required", "login_session_expired", "account_locked", "account_disabled", "too_many_attempts" -> RScreen.Password
        else -> if (step == RStep.Password) RScreen.Password else RScreen.Start
    }
    "signing_in", "registering" -> RScreen.Working
    "needs_code" -> if (codeKind == "email") RScreen.Noauth else RScreen.Code
    "needs_passkey" -> RScreen.Passkey
    "waiting" -> when {
        isRecovery -> RScreen.Wait
        // "Start a new recovery" (from `stopped_device_active`) refused with `recovery_limit`: say so on the approval screen (found live on iOS, same rule here)
        errorCode == "recovery_limit" -> RScreen.Approve
        notice == "stopped_device_active" -> RScreen.Superseded
        notice == "recovery_factor_required" || errorCode == "recovery_factor_required" -> RScreen.Neither
        notice == "recovery_denied" || errorCode == "recovery_denied" -> RScreen.Cooldown
        else -> RScreen.Approve
    }
    "completed" -> RScreen.Done
    "denied" -> RScreen.Denied
    "failed" -> when (errorCode) {
        "request_expired" -> RScreen.Expired
        "email_verification_required" -> RScreen.Password
        else -> RScreen.Ended
    }
    else -> RScreen.Start
}

/** The inline line under a recovery screen's controls for a refusal code (null = nothing to say). */
fun recoveryErrorText(code: String?): String? = when (code) {
    null -> null
    "invalid_credentials", "not_found" -> RS.hPwBad
    "email_verification_required" -> RS.hPwVerify
    "code_invalid" -> RS.hTotpBad
    "login_session_expired" -> RS.hTotpExpired
    "network", "request_failed" -> RS.hErrOffline
    "rate_limited", "too_many_attempts" -> RS.hErrRate
    "account_locked" -> RS.hErrLocked
    "account_disabled" -> RS.hErrDisabled
    "passkey_sign_in_failed", "passkey_verification_failed", "passkey_challenge_mismatch", "passkey_response_invalid" -> RS.hPkFailed
    "passkeys_unavailable", "passkeys_temporarily_unavailable" -> RS.hPkUnsupported
    "passkey_challenge_invalid", "passkey_challenge_expired" -> RS.gExpired
    // these are whole screens, not lines
    "recovery_factor_required", "recovery_denied", "recovery_limit", "request_expired", "request_ended", "request_denied" -> null
    else -> RS.hErrGeneric
}

/** `{h} h {m} min left`, floored to the minute, never negative (the desktop's `waitLeft`). */
fun waitLeft(dueAtMs: Long, nowMs: Long): Pair<Long, Long> {
    val mins = maxOf(0L, (dueAtMs - nowMs) / 60_000)
    return (mins / 60) to (mins % 60)
}

/** 0..1 through the wait, for the bar. A missing start counts back 24 h from the due time. */
fun waitProgress(startedMs: Long?, dueAtMs: Long, nowMs: Long): Float {
    val start = startedMs ?: (dueAtMs - 24 * 3_600_000L)
    val span = dueAtMs - start
    if (span <= 0) return 1f
    return ((nowMs - start).toFloat() / span).coerceIn(0f, 1f)
}

/** "21:52" and "today" / "tomorrow" / "on Fri 22 Nov", in [zone] (the desktop's `dueWords`). */
fun dueWords(atMs: Long, nowMs: Long, zone: ZoneId = ZoneId.systemDefault(), locale: Locale = Locale.getDefault()): Pair<String, String> {
    val at = Instant.ofEpochMilli(atMs).atZone(zone)
    val now = Instant.ofEpochMilli(nowMs).atZone(zone)
    val time = at.format(DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT).withLocale(locale))
    val diff = ChronoUnit.DAYS.between(now.toLocalDate(), at.toLocalDate())
    val day = when (diff) {
        0L -> "today"
        1L -> "tomorrow"
        -1L -> "yesterday"
        else -> "on " + at.format(DateTimeFormatter.ofPattern("EEE d MMM", locale))
    }
    return time to day
}

/** A short "when" for the passkey sign-in alert: "just now" under a minute, else the time and day. */
fun whenWords(atMs: Long?, nowMs: Long, zone: ZoneId = ZoneId.systemDefault(), locale: Locale = Locale.getDefault()): String {
    if (atMs == null || nowMs - atMs < 60_000) return RS.justNow
    val (t, d) = dueWords(atMs, nowMs, zone, locale)
    return "$d at $t"
}

/** Normalise a typed authenticator code: digits only, at most 6. A backup code keeps letters, digits and dashes. */
fun cleanTotp(raw: String): String = raw.filter(Char::isDigit).take(6)
fun cleanBackup(raw: String): String = raw.trim().filter { it.isLetterOrDigit() || it == '-' }.take(32)

// ── passkeys (Settings) ─────────────────────────────────────────────────────────────────────────────────────────────────

/** Line for a passkey-route refusal. [stepUp] = `code` | `password` (FactorStatusFfi.step_up). `last_recovery_factor` is a dialog (G-last), not a line. */
fun passkeyErrorText(code: String?, stepUp: String): String? = when (code) {
    null, "last_recovery_factor" -> null
    "step_up_failed" -> if (stepUp == "code") RS.gStepUpWrongTotp else RS.gStepUpWrongPw
    "passkey_limit" -> RS.gLimit
    "passkey_exists" -> RS.gExists
    "passkey_challenge_invalid", "passkey_challenge_expired" -> RS.gExpired
    "device_not_approved" -> RS.gNotApproved
    "passkeys_unavailable" -> RS.gUnavailServer
    "passkeys_temporarily_unavailable" -> RS.gTempUnavail
    "rate_limited" -> RS.gRate
    "network", "request_failed" -> RS.gOffline
    else -> RS.gErr
}

/** Why passkeys cannot be added on this phone, in the order a person would fix them. Null = they can. */
enum class PkUnavailable { Server, NoLock, NoProvider }
fun passkeyUnavailable(serverEnabled: Boolean?, deviceSecure: Boolean, providerMissing: Boolean): PkUnavailable? = when {
    serverEnabled == false -> PkUnavailable.Server
    !deviceSecure -> PkUnavailable.NoLock
    providerMissing -> PkUnavailable.NoProvider
    else -> null
}
fun unavailableText(u: PkUnavailable): String = when (u) { PkUnavailable.Server -> RS.gUnavailServer; PkUnavailable.NoLock -> RS.gUnavailLock; PkUnavailable.NoProvider -> RS.gUnavailProvider }

/** What a Credential Manager failure means to the person (from the exception's `type` string, which is stable API). */
enum class PkFail { Cancelled, NoCredential, NoProvider, Failed }
fun pkFailOf(type: String?): PkFail {
    val t = type?.uppercase() ?: return PkFail.Failed
    return when {
        "CANCELED" in t || "CANCELLATION" in t || "INTERRUPTED" in t -> PkFail.Cancelled
        "NO_CREDENTIAL" in t -> PkFail.NoCredential
        "NO_CREATE_OPTIONS" in t || "PROVIDER_CONFIGURATION" in t || "UNSUPPORTED" in t -> PkFail.NoProvider
        // WebAuthn DOM errors: NotAllowedError is the person closing the sheet (or the system refusing without saying why).
        "NOT_ALLOWED_ERROR" in t || "ABORT_ERROR" in t -> PkFail.Cancelled
        else -> PkFail.Failed
    }
}

/** "Added {added} · last used {used}" from ISO stamps (date only; "today" when it is today, "never" with no use). */
fun passkeyRowLine(createdAt: String?, lastUsedAt: String?, todayIso: String): String {
    fun d(iso: String?): String? = iso?.take(10)?.takeIf { it.length == 10 }?.let { if (it == todayIso) RS.gSPkToday else it }
    return S.f(RS.gSPkRow, "added" to (d(createdAt) ?: "—"), "used" to (d(lastUsedAt) ?: RS.gSPkNever))
}

/** The label offered for a new passkey (1-64 chars, the core's limit): "Passkey on {device}". */
fun defaultPasskeyLabel(device: String): String = S.f(RS.gLabelDefault, "device" to device.trim().ifEmpty { "this phone" }).take(64)
fun labelOk(label: String): Boolean = label.trim().length in 1..64

// ── the permission pop-up (NearNeedFfi) ─────────────────────────────────────────────────────────────────────────────────

enum class NeedButton { Allow, OpenSettings, TurnOn, UseWifi, NotNow, Ok }
data class NeedDialog(val code: String, val title: String, val body: String, val buttons: List<NeedButton>)

/**
 * The one pop-up for a list of needs (the core's `needs` / `near_readiness()`), or null when nothing can be fixed by the person.
 * Bluetooth first (it is the proof tried first). [sessionLive] = a check is running, so "Use Wi‑Fi instead" can skip the Bluetooth leg now;
 * before a session the same choice is remembered for the next one.
 */
fun needDialog(codes: List<String>, sessionLive: Boolean): NeedDialog? {
    val order = listOf("bluetooth_denied_permanently", "bluetooth_denied", "bluetooth_off", "local_network_denied_permanently", "local_network_denied", "local_network_firewall")
    val code = order.firstOrNull { it in codes } ?: return null
    val wifi = if (sessionLive || code.startsWith("bluetooth")) listOf(NeedButton.UseWifi) else emptyList()
    return when (code) {
        "bluetooth_denied" -> NeedDialog(code, RS.needBtTitle, RS.needBtBody, listOf(NeedButton.Allow) + wifi)
        "bluetooth_denied_permanently" -> NeedDialog(code, RS.needBtTitle, RS.needBtPermBody, listOf(NeedButton.OpenSettings) + wifi)
        "bluetooth_off" -> NeedDialog(code, RS.needBtOffTitle, RS.needBtOffBody, listOf(NeedButton.TurnOn) + wifi)
        "local_network_denied" -> NeedDialog(code, RS.needLnTitle, RS.needLnBody, listOf(NeedButton.Allow, NeedButton.NotNow))
        "local_network_denied_permanently" -> NeedDialog(code, RS.needLnTitle, RS.needLnPermBody, listOf(NeedButton.OpenSettings, NeedButton.NotNow))
        else -> NeedDialog(code, RS.needLnFirewallTitle, RS.needLnFirewallBody, listOf(NeedButton.Ok))
    }
}

fun needButtonText(b: NeedButton): String = when (b) {
    NeedButton.Allow -> RS.needAllow; NeedButton.OpenSettings -> RS.needOpenSettings; NeedButton.TurnOn -> RS.needTurnOn
    NeedButton.UseWifi -> RS.needUseWifi; NeedButton.NotNow -> RS.needNotNow; NeedButton.Ok -> RS.needOk
}

/**
 * Android's "denied" vs "denied, don't ask again": the system will not show its dialog again once the person refused it twice (or ticked
 * "don't ask again"); then `shouldShowRequestPermissionRationale` is false. It is ALSO false before the first ask, so the app remembers
 * whether it ever asked ([askedBefore]).
 */
fun permanentlyDenied(granted: Boolean, askedBefore: Boolean, showRationale: Boolean): Boolean = !granted && askedBefore && !showRationale

// ── recovery alerts on the existing devices ────────────────────────────────────────────────────────────────────────────

/** What a `security_alert` push (server v13, generic text, no details) does on this phone. */
enum class SecurityPushAction { Ignore, RefreshInApp, PostNotification }
fun securityPushAction(type: String?, flagOn: Boolean, appForeground: Boolean): SecurityPushAction = when {
    type != "security_alert" || !flagOn -> SecurityPushAction.Ignore
    // in the foreground the OS shows nothing: the in-app alert (details read from GET /devices/pending, never from the push)
    appForeground -> SecurityPushAction.RefreshInApp
    // the process got the data while not on screen: post the same generic text locally, tap -> the review
    else -> SecurityPushAction.PostNotification
}

/** A tapped security alert: open the review of the first alert still pending, or (none left: it ended, or it was a sign-in notice) the
 *  Security & devices pane, where pending devices are listed. */
enum class SecurityTapTarget { Review, SigninNotice, DevicesPane }
fun securityTapTarget(visibleAlerts: Int, signinNotices: Int): SecurityTapTarget = when {
    visibleAlerts > 0 -> SecurityTapTarget.Review
    signinNotices > 0 -> SecurityTapTarget.SigninNotice
    else -> SecurityTapTarget.DevicesPane
}

/** `device:recovery_signin`'s method -> which alert. `passkey` = H-pk-alert, `authenticator` / `authenticator_idle` = the authenticator one. */
fun signinAlertTitle(method: String): String = if (method == "passkey") RS.hPkT else RS.hAuT
fun signinRemovedBody(method: String): String = if (method == "passkey") RS.hPkRemovedS else RS.hAuRemovedS

/** The "It's me" dismissals are LOCAL (UX Q8: they never shorten the wait). Keep only ids that are still alerts, so the set cannot grow. */
fun keepDismissed(dismissed: Set<String>, live: List<String>): Set<String> = dismissed.intersect(live.toSet())


// ── server v14 ──────────────────────────────────────────────────────────────────────────────

/** `recovery_limit` (too many recovery requests today): said on the ordinary approval screen, which then offers no "I lost my other devices". */
fun recoveryLimited(notice: String?, errorCode: String?): Boolean = notice == "recovery_limit" || errorCode == "recovery_limit"

/** A passkey sign-in that WAITS (`recovery_passkey`): the wait screen adds "Your passkey is new ...". */
fun passkeyWait(route: String?, isRecovery: Boolean): Boolean = isRecovery && route == "passkey"

/** `account:passkey_changed` is not announced back to the device that made the change. */
fun announcePasskeyChange(byDeviceId: String?, ownDeviceId: String?): Boolean = !(ownDeviceId != null && byDeviceId == ownDeviceId)

fun passkeyChangeTitle(action: String): String = if (action == "added") RS.gChangedAddedT else RS.gChangedRemovedT
