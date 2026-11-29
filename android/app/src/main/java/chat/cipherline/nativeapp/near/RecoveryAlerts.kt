package chat.cipherline.nativeapp.near

import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationCompat
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdTile
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import org.json.JSONObject
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.RecoveryAlertFfi

/**
 * Flow H on the EXISTING devices: "Someone is recovering your account" (password + authenticator, 24 h wait: Deny / It's me / Review) and
 * "A new device signed in with your passkey / authenticator" (`device:recovery_signin`: Remove device / It's me). Alerts are read from the
 * server's record (`recovery_alerts()` = `GET /devices/pending`); a gateway event or a wake is only a trigger to read again.
 */
object RecoveryAlerts {
    data class Signin(val deviceId: String, val deviceName: String, val platform: String, val method: String, val atMs: Long?)
    /** Server v14 `account:passkey_changed` (sanitised by the core). */
    data class PasskeyChange(val action: String, val label: String, val atMs: Long?)
    val changes = MutableStateFlow<List<PasskeyChange>>(emptyList())

    sealed class Result {
        data class Denied(val device: String) : Result()
        data class Me(val device: String, val dueAtMs: Long?) : Result()
        data class Removed(val method: String) : Result()
    }

    val alerts = MutableStateFlow<List<RecoveryAlertFfi>>(emptyList())
    val signins = MutableStateFlow<List<Signin>>(emptyList())
    /** "It's me" on this device only (UX Q8: it does not shorten the wait). Kept in the encrypted settings store. */
    val dismissed = MutableStateFlow<Set<String>>(emptySet())
    val review = MutableStateFlow<RecoveryAlertFfi?>(null)
    val removeAsk = MutableStateFlow<Signin?>(null)
    val result = MutableStateFlow<Result?>(null)
    val error = MutableStateFlow<String?>(null)
    @Volatile var canned = false
    private const val ME_KEY = "near_recovery_its_me"

    fun loadDismissed() { if (!canned) dismissed.value = runCatching { Core.engine.setting(ME_KEY) }.getOrNull()?.split(',')?.filter { it.isNotBlank() }?.toSet().orEmpty() }
    private fun saveDismissed(s: Set<String>) { dismissed.value = s; if (!canned) runCatching { Core.engine.setSetting(ME_KEY, s.joinToString(",")) } }

    suspend fun refresh() {
        if (canned) return
        val e = Near.engine() ?: return
        runCatching { e.recoveryAlerts() }.onSuccess { list ->
            alerts.value = list
            val keep = keepDismissed(dismissed.value, list.map { it.deviceId })
            if (keep != dismissed.value) saveDismissed(keep)
        }
    }

    fun visible(): List<RecoveryAlertFfi> = alerts.value.filter { it.deviceId !in dismissed.value }

    fun itsMe(a: RecoveryAlertFfi) { saveDismissed(dismissed.value + a.deviceId); review.value = null; result.value = Result.Me(a.deviceName, a.dueAtMs) }

    suspend fun deny(a: RecoveryAlertFfi): Boolean {
        error.value = null
        return try {
            Near.engine()!!.recoveryDeny(a.deviceId)
            review.value = null; result.value = Result.Denied(a.deviceName); refresh(); true
        } catch (x: Exception) {
            // already ended elsewhere: nothing left to deny, the list says so
            if (authCode(x) in setOf("request_no_longer_pending", "no_recovery_scheduled", "device_approval_expired")) { review.value = null; refresh() } else error.value = RS.hAlErr
            false
        }
    }

    /** `account:passkey_changed`'s data (the core already stripped / capped it). Not announced back to the device that made the change. */
    fun onPasskeyChanged(dataJson: String, ownDeviceId: String?) {
        runCatching {
            val j = JSONObject(dataJson)
            if (!announcePasskeyChange(j.optString("by_device_id").takeIf { it.isNotEmpty() && !j.isNull("by_device_id") }, ownDeviceId)) return
            val at = runCatching { java.time.Instant.parse(j.optString("at")).toEpochMilli() }.getOrNull()
            val c = PasskeyChange(j.getString("action"), j.getString("label"), at)
            changes.value = (changes.value + c).takeLast(3)
        }
    }

    /** `device:recovery_signin`'s data (already sanitised and length-capped by the core). */
    fun onSignin(dataJson: String) {
        runCatching {
            val j = JSONObject(dataJson)
            val at = runCatching { java.time.Instant.parse(j.optString("at")).toEpochMilli() }.getOrNull()
            val s = Signin(j.getString("device_id"), j.getString("device_name"), j.optString("platform"), j.getString("method"), at)
            signins.value = (signins.value.filter { it.deviceId != s.deviceId } + s).takeLast(3)
        }
    }

    suspend fun remove(s: Signin) {
        error.value = null
        try {
            Near.engine()!!.revokeDevice(s.deviceId)
            signins.value = signins.value - s; removeAsk.value = null; result.value = Result.Removed(s.method)
        } catch (x: Exception) { error.value = RS.hPkRemoveErr }
    }

    // ── server v13 `security_alert` push ──
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    /** Bumped to make the host re-read the alerts (a push arrived in the foreground). */
    val kick = MutableStateFlow(0)
    fun onSecurityPush(ctx: Context) {
        when (securityPushAction("security_alert", Near.enabled, chat.cipherline.nativeapp.core.Push.foreground)) {
            SecurityPushAction.Ignore -> {}
            SecurityPushAction.RefreshInApp -> main.post { kick.value = kick.value + 1 }
            SecurityPushAction.PostNotification -> postSecurityNotice(ctx)
        }
    }
    private fun postSecurityNotice(ctx: Context) {
        if (!chat.cipherline.nativeapp.core.Push.permitted(ctx)) return
        val intent = chat.cipherline.nativeapp.core.PendingActions.intent(ctx) { putExtra(chat.cipherline.nativeapp.core.PendingActions.EXTRA_SECURITY, true) }
        val pi = PendingIntent.getActivity(ctx, 0x5EC, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        val n = NotificationCompat.Builder(ctx, chat.cipherline.nativeapp.core.Push.CH_SYSTEM).setSmallIcon(R.drawable.ic_notification).setColor(0xFFFF6B5E.toInt())
            .setContentTitle(RS.secPushT).setContentText(RS.secPushB).setAutoCancel(true).setContentIntent(pi).build()
        runCatching { ctx.getSystemService(NotificationManager::class.java)?.notify("security_alert", 1, n) }
    }

    /**
     * The wake path (`Push.handleWake`, from a background thread, inside FCM's ~10 s): read the alerts and post one notification per alert that the person has not
     * already answered "It's me" to. Inert with the proximity sign-in flag off, and never throws (the wake must carry on).
     */
    fun onWake(ctx: Context) {
        if (!Near.enabled || canned) return
        runCatching {
            Near.init(ctx)   // a cold wake has no activity: this also installs the device-session re-registration (server v14) before the first call
            loadDismissed()
            val list = kotlinx.coroutines.runBlocking { kotlinx.coroutines.withTimeoutOrNull(3_000) { Near.engine()?.recoveryAlerts() } } ?: return
            alerts.value = list
            postNotifications(ctx, list.filter { it.deviceId !in dismissed.value })
        }
    }

    // ── OS notifications (the wake path: one per alert, id = device id, the second wake replaces the first) ──
    /** Post the alerts as notifications. Meant for `Push.handleWake` (see the hand-off: a one-line hook, not wired by this lane). */
    fun postNotifications(ctx: Context, list: List<RecoveryAlertFfi>) {
        chat.cipherline.nativeapp.core.Push.ensureChannels(ctx)
        if (!chat.cipherline.nativeapp.core.Push.permitted(ctx)) return
        val nm = ctx.getSystemService(NotificationManager::class.java) ?: return
        val launch = ctx.packageManager.getLaunchIntentForPackage(ctx.packageName)?.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP) ?: return
        for (a in list) {
            val (t, d) = a.dueAtMs?.let { dueWords(it, System.currentTimeMillis()) } ?: ("" to "")
            val pi = PendingIntent.getActivity(ctx, a.deviceId.hashCode(), launch, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
            val n = NotificationCompat.Builder(ctx, chat.cipherline.nativeapp.core.Push.CH_SYSTEM).setSmallIcon(R.drawable.ic_notification).setColor(0xFFFF6B5E.toInt())
                .setContentTitle(RS.hAlNotifT).setContentText(S.f(RS.hAlNotifB, "device" to a.deviceName, "time" to t, "day" to d))
                .setStyle(NotificationCompat.BigTextStyle().bigText(S.f(RS.hAlNotifB, "device" to a.deviceName, "time" to t, "day" to d))).setAutoCancel(true).setContentIntent(pi).build()
            runCatching { nm.notify("recovery:" + a.deviceId, 1, n) }
        }
    }
}

/** Reads the alerts at start, on every `device_trust` change, on reconnect, and records `device:recovery_signin`. Hosted by [NearHost]. */
@Composable
fun RecoveryAlertHost() {
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) {
        RecoveryAlerts.loadDismissed()
        RecoveryAlerts.refresh()
        Core.events.collect { ev ->
            when {
                ev is EngineEventFfi.OwnDataChanged && ev.slot == "device_trust" -> scope.launch { RecoveryAlerts.refresh() }
                ev is EngineEventFfi.Connection && ev.state == "Open" -> scope.launch { RecoveryAlerts.refresh() }
                ev is EngineEventFfi.Live && ev.name == "device:recovery_signin" -> RecoveryAlerts.onSignin(ev.dataJson)
                ev is EngineEventFfi.Live && ev.name == "account:passkey_changed" -> RecoveryAlerts.onPasskeyChanged(ev.dataJson, runCatching { Core.engine.deviceId() }.getOrNull())
            }
        }
    }
    // a foreground security_alert push, or a tapped one: read again; a tap opens the review
    val kick by RecoveryAlerts.kick.collectAsState()
    LaunchedEffect(kick) { if (kick > 0) RecoveryAlerts.refresh() }
    val tapped by chat.cipherline.nativeapp.core.PendingActions.securityReview.collectAsState()
    LaunchedEffect(tapped) {
        if (!tapped) return@LaunchedEffect
        chat.cipherline.nativeapp.core.PendingActions.securityReview.value = false
        RecoveryAlerts.refresh()
        val vis = RecoveryAlerts.visible()
        when (securityTapTarget(vis.size, RecoveryAlerts.signins.value.size)) {
            SecurityTapTarget.Review -> RecoveryAlerts.review.value = vis.first()
            SecurityTapTarget.SigninNotice -> {}   // its banner is already at the top
            SecurityTapTarget.DevicesPane -> chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.value = "Devices"
        }
    }
    val review by RecoveryAlerts.review.collectAsState()
    val removeAsk by RecoveryAlerts.removeAsk.collectAsState()
    val result by RecoveryAlerts.result.collectAsState()
    review?.let { AlertDetailSheet(it) }
    removeAsk?.let { s ->
        chat.cipherline.nativeapp.ui.ConfirmDialog(S.f(RS.removeTitle, "device" to s.deviceName), RS.removeBody, RS.removeBtn,
            onConfirm = { scope.launch { RecoveryAlerts.remove(s) } }, onDismiss = { RecoveryAlerts.removeAsk.value = null })
    }
    result?.let { ResultSheet(it) }
}

/** The danger banners, drawn first in the app's one top banner slot (NearBanners). */
@Composable
fun RecoveryAlertBanners() {
    val scope = rememberCoroutineScope()
    val alerts by RecoveryAlerts.alerts.collectAsState()
    val dismissed by RecoveryAlerts.dismissed.collectAsState()
    val signins by RecoveryAlerts.signins.collectAsState()
    val err by RecoveryAlerts.error.collectAsState()
    val changes by RecoveryAlerts.changes.collectAsState()
    var busy by remember { mutableStateOf<String?>(null) }
    val now = System.currentTimeMillis()
    // Server v14: a passkey was added to / removed from the account (informational, dismissible).
    changes.forEach { c ->
        DangerCard(passkeyChangeTitle(c.action), S.f(RS.gChangedS, "label" to c.label, "when" to whenWords(c.atMs, now)), null) {
            ClButton(RS.hAlMe, { RecoveryAlerts.changes.value = RecoveryAlerts.changes.value - c }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
    }
    alerts.filter { it.deviceId !in dismissed }.forEach { a ->
        val (t, d) = a.dueAtMs?.let { dueWords(it, now) } ?: ("—" to "")
        DangerCard(RS.hAlT, S.f(RS.hAlS, "device" to a.deviceName, "platform" to platformName(a.platform), "time" to t, "day" to d), err.takeIf { busy == null && it != null && RecoveryAlerts.review.value == null }) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                ClButton(RS.hAlDeny, { busy = a.deviceId; scope.launch { RecoveryAlerts.deny(a); busy = null } }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, loading = busy == a.deviceId, enabled = busy == null)
                ClButton(RS.hAlMe, { RecoveryAlerts.itsMe(a) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = busy == null)
                ClButton(RS.hAlReview, { RecoveryAlerts.review.value = a }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
            }
        }
    }
    signins.forEach { s ->
        DangerCard(signinAlertTitle(s.method), S.f(RS.hPkS, "device" to s.deviceName, "platform" to platformName(s.platform), "when" to whenWords(s.atMs, now)), null) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton(RS.hPkRemove, { RecoveryAlerts.removeAsk.value = s }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
                ClButton(RS.hAlMe, { RecoveryAlerts.signins.value = RecoveryAlerts.signins.value - s }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
        }
    }
}

/** For the banner slot's height decision. */
@Composable
fun recoveryBannerVisible(): Boolean {
    val alerts by RecoveryAlerts.alerts.collectAsState()
    val dismissed by RecoveryAlerts.dismissed.collectAsState()
    val signins by RecoveryAlerts.signins.collectAsState()
    val changes by RecoveryAlerts.changes.collectAsState()
    return signins.isNotEmpty() || changes.isNotEmpty() || alerts.any { it.deviceId !in dismissed }
}

@Composable
private fun DangerCard(title: String, body: String, error: String?, actions: @Composable () -> Unit) {
    val shape = RoundedCornerShape(14.dp)
    Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.flash.copy(alpha = .7f), shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
            ClIcon(ClIcons.ShieldAlert, 20.dp, Cl.Colors.flash)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) { ClText(title, Cl.Roles.rowTitle); ClRich(body, Cl.Roles.caption, ClTone.Secondary) }
        }
        error?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary) }
        actions()
    }
}

/** H-al-detail: the facts (as the new device reports them), the warning, Deny / It's me. */
@Composable
fun AlertDetailSheet(a: RecoveryAlertFfi) {
    val scope = rememberCoroutineScope()
    val err by RecoveryAlerts.error.collectAsState()
    var busy by remember { mutableStateOf(false) }
    val now = System.currentTimeMillis()
    ClSheet(onDismiss = { RecoveryAlerts.review.value = null; RecoveryAlerts.error.value = null }) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) { ClIcon(ClIcons.ShieldAlert, 24.dp, Cl.Colors.flash); ClText(RS.hAlT, Cl.Roles.modalTitle) }
            val shape = RoundedCornerShape(14.dp)
            Column(Modifier.fillMaxWidth().background(Cl.Colors.abyss, shape).border(1.dp, Cl.Colors.border, shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Fact(RS.hAlKDevice, a.deviceName)
                Fact(RS.hAlKType, platformName(a.platform))
                ClText(RS.hAlReported, Cl.Roles.caption, ClTone.Tertiary)
                Fact(RS.hAlKStarted, a.requestedAtMs?.let { val (t, d) = dueWords(it, now); "$d $t" } ?: "—")
                Fact(RS.hAlKGets, a.dueAtMs?.let { val (t, d) = dueWords(it, now); "$d $t" } ?: "—")
            }
            ClText(RS.hAlDetailWarn, Cl.Roles.bodySm, ClTone.Secondary)
            err?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary) }
            ClButton(RS.hAlDeny, { busy = true; scope.launch { RecoveryAlerts.deny(a); busy = false } }, variant = ClButtonVariant.Danger, fullWidth = true, loading = busy, enabled = !busy)
            ClButton(RS.hAlMe, { closer.close { RecoveryAlerts.itsMe(a) } }, variant = ClButtonVariant.Ghost, fullWidth = true, enabled = !busy)
        }
    }
}

@Composable
private fun Fact(k: String, v: String) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        ClText(k, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.weight(0.4f))
        ClText(v, Cl.Roles.bodySm, modifier = Modifier.weight(0.6f))
    }
}

/** H-al-denied (+ Change password), H-al-me, H-pk-removed. */
@Composable
fun ResultSheet(r: RecoveryAlerts.Result) {
    ClSheet(onDismiss = { RecoveryAlerts.result.value = null }) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            when (r) {
                is RecoveryAlerts.Result.Denied -> {
                    SdTile(ClIcons.ShieldCheck)
                    ClText(RS.hAlDeniedT, Cl.Roles.modalTitle, align = TextAlign.Center)
                    ClText(S.f(RS.hAlDeniedS, "device" to r.device), Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
                    ClButton(RS.hAlDeniedBtn, { closer.close { openChangePassword() } }, fullWidth = true)
                    ClButton(S.close, { closer.close {} }, variant = ClButtonVariant.Ghost, fullWidth = true)
                }
                is RecoveryAlerts.Result.Me -> {
                    SdTile(ClIcons.Clock)
                    val (t, d) = r.dueAtMs?.let { dueWords(it, System.currentTimeMillis()) } ?: ("—" to "")
                    ClText(S.f(RS.hAlMeS, "device" to r.device, "time" to t, "day" to d), Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
                    ClButton(S.done, { closer.close {} }, fullWidth = true)
                }
                is RecoveryAlerts.Result.Removed -> {
                    SdTile(ClIcons.ShieldCheck)
                    ClText(RS.hPkRemovedT, Cl.Roles.modalTitle, align = TextAlign.Center)
                    ClText(signinRemovedBody(r.method), Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
                    if (r.method != "passkey") ClButton(RS.hAlDeniedBtn, { closer.close { openChangePassword() } }, fullWidth = true)
                    ClButton(S.close, { closer.close {} }, variant = if (r.method != "passkey") ClButtonVariant.Ghost else ClButtonVariant.Primary, fullWidth = true)
                }
            }
        }
    }
}

/** "Change password": today's dialog in Settings › Security & devices. */
fun openChangePassword() { NearNav.securityDialog.value = "password"; chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.value = "Devices" }
