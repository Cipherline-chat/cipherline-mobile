package chat.cipherline.nativeapp.near

import android.app.Activity
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationCompat
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdTile
import chat.cipherline.nativeapp.design.SdTone
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import uniffi.cl_ffi.RecoveryListener
import uniffi.cl_ffi.RecoveryStateFfi
import java.util.concurrent.TimeUnit

// ── the controller ─────────────────────────────────────────────────────────────────────────────────────────────────────

/** The core's one observable recovery state (`recovery_state()` / `recovery_set_listener`), for flow H on the new device. */
object Recovery {
    private val main = Handler(Looper.getMainLooper())
    val state = MutableStateFlow(idle())
    /** DEV gallery: a canned state is on screen; the core's listener must not overwrite it. */
    @Volatile var canned = false
    /** DEV gallery: open the wait screen with its "Cancel recovery?" dialog up. */
    @Volatile var galleryCancelAsk = false
    private var listening = false

    fun idle() = RecoveryStateFfi(phase = "idle", rev = 0uL, route = null, codeKind = null, passkeyOptionsJson = null, deviceId = null, isRecovery = false, startedMs = null,
        dueAtMs = null, expiresAtMs = null, remainingS = null, ready = false, approvalCode = null, completedBy = null, offerSignOutOthers = false, email = null,
        errorCode = null, errorMessage = null, retryAfterS = null, notice = null, deniedUntilMs = null)

    /** Hydrates (a wait survives a restart) and listens. Called from [Near.init]. */
    @Synchronized fun attach() {
        val e = Near.engine() ?: return
        if (!listening) {
            listening = true
            e.recoverySetListener(object : RecoveryListener { override fun onState(state: RecoveryStateFfi) { main.post { if (!canned) Recovery.state.value = state } } })
        }
        if (!canned) state.value = e.recoveryState()
    }

    fun debug(s: RecoveryStateFfi) { if (chat.cipherline.nativeapp.BuildConfig.IS_DEV) { canned = true; state.value = s } }
    /** The flag-on app shows the recovery screens instead of the sign-in screen while the core is in one of these phases. */
    fun owns(phase: String) = phase in setOf("waiting", "denied", "failed", "completed", "needs_code", "needs_passkey", "signing_in", "registering")
}

// ── the local "your wait is over" notification (the waiting device gets no pushes before it is approved) ──────────────────

object RecoveryWaitNotice {
    private const val WORK = "near_recovery_wait_due"
    private const val ID = 0x4E52   // one notification

    fun schedule(ctx: Context, dueAtMs: Long) {
        val delay = (dueAtMs - System.currentTimeMillis()).coerceAtLeast(0)
        val req = OneTimeWorkRequestBuilder<RecoveryDueWorker>().setInitialDelay(delay, TimeUnit.MILLISECONDS).build()
        runCatching { WorkManager.getInstance(ctx).enqueueUniqueWork(WORK, ExistingWorkPolicy.REPLACE, req) }
    }
    fun cancel(ctx: Context) {
        runCatching { WorkManager.getInstance(ctx).cancelUniqueWork(WORK) }
        runCatching { ctx.getSystemService(NotificationManager::class.java)?.cancel(ID) }
    }
    fun post(ctx: Context) {
        chat.cipherline.nativeapp.core.Push.ensureChannels(ctx)
        if (!chat.cipherline.nativeapp.core.Push.permitted(ctx)) return
        val launch = ctx.packageManager.getLaunchIntentForPackage(ctx.packageName)?.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP) ?: return
        val pi = PendingIntent.getActivity(ctx, ID, launch, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
        val n = NotificationCompat.Builder(ctx, chat.cipherline.nativeapp.core.Push.CH_SYSTEM).setSmallIcon(R.drawable.ic_notification).setColor(0xFF25E0C8.toInt())
            .setContentTitle(RS.hWaitNotifT).setContentText(RS.hWaitNotifB).setAutoCancel(true).setContentIntent(pi).build()
        runCatching { ctx.getSystemService(NotificationManager::class.java)?.notify(ID, n) }
    }
}

class RecoveryDueWorker(ctx: Context, params: WorkerParameters) : Worker(ctx, params) {
    override fun doWork(): Result { RecoveryWaitNotice.post(applicationContext); return Result.success() }
}

// ── flow H on the new device ────────────────────────────────────────────────────────────────────────────────────────────

/**
 * "Use recovery" (spec H). [onBack] = back to the first (camera) screen; [onSignedIn] = this device is approved, open the app;
 * [onClassic] = "Forgot your password?" (today's password screens, which own the reset flow).
 */
@Composable
fun NearRecoveryFlow(onBack: () -> Unit, onSignedIn: () -> Unit, onClassic: () -> Unit, startStep: RStep = RStep.Start) {
    val s by Recovery.state.collectAsState()
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    var step by remember { mutableStateOf(startStep) }
    // the form outlives the spinner screen between Continue and the answer (a wrong password keeps what was typed)
    val ident = remember { mutableStateOf("") }
    val pass = remember { mutableStateOf("") }
    var line by remember { mutableStateOf<String?>(null) }   // a platform-side line (passkey sheet) the core does not know
    val screen = recoveryScreen(s.phase, s.isRecovery, s.notice, s.errorCode, s.codeKind, step)
    // the password lives only as long as the password step: gone once the flow moves past it (or back to the start)
    LaunchedEffect(screen) { if (screen != RScreen.Password && screen != RScreen.Working && screen != RScreen.Code) pass.value = "" }
    val e = Near.engine()
    fun cmd(block: suspend () -> Unit) { line = null; scope.launch { runCatching { block() } } }
    /** Leave a terminal / refusal screen: drop the dead session (or withdraw a pending request), then the start screen. */
    fun leave(toFirst: Boolean) {
        scope.launch {
            if (s.phase in setOf("waiting", "denied", "failed")) runCatching { e?.recoveryCancel() }
            runCatching { e?.recoveryReset() }
            RecoveryWaitNotice.cancel(ctx)
            step = RStep.Start
            if (toFirst) onBack()
        }
    }
    // the platform passkey sheet, once per ceremony
    LaunchedEffect(s.passkeyOptionsJson, screen) {
        val opts = s.passkeyOptionsJson ?: return@LaunchedEffect
        if (screen != RScreen.Passkey || Recovery.canned) return@LaunchedEffect
        val act = (ctx as? Activity) ?: Near.activity() ?: return@LaunchedEffect
        when (val r = PasskeyPlatform.get(act, opts)) {
            is PasskeyPlatform.Res.Ok -> runCatching { e?.recoveryPasskeyFinish(r.json) }
            is PasskeyPlatform.Res.Fail -> {
                runCatching { e?.passkeyCeremonyCancel(); e?.recoveryReset() }
                line = when (r.kind) { PkFail.Cancelled -> RS.hPkCancelled; PkFail.NoCredential -> RS.hPkNone; PkFail.NoProvider -> RS.hPkUnsupported; PkFail.Failed -> RS.hPkFailed }
            }
        }
    }
    val back: (() -> Unit)? = when (screen) {
        RScreen.Start -> onBack
        RScreen.Password -> ({ runCatching { e?.recoveryReset() }; step = RStep.Start })
        RScreen.Code -> ({ runCatching { e?.recoveryReset() }; step = RStep.Password })
        RScreen.Noauth, RScreen.Neither, RScreen.Cooldown -> ({ leave(false) })
        else -> null
    }
    NearFrame(onBack = back) {
        when (screen) {
            RScreen.Start -> StartBody(line ?: recoveryErrorText(s.errorCode)?.takeIf { s.route == "passkey" }, onPasskey = { cmd { e?.recoveryBeginPasskey(null) } }, onPassword = { line = null; runCatching { e?.recoveryReset() }; step = RStep.Password })
            RScreen.Password -> PasswordBody(ident, pass, recoveryErrorText(s.errorCode), onSubmit = { id, pw -> cmd { e?.recoveryBeginPassword(id, pw) } }, onForgot = onClassic)
            RScreen.Code -> CodeBody(recoveryErrorText(s.errorCode)) { code, backup -> cmd { e?.recoverySubmitCode(code, backup) } }
            RScreen.Working -> Busy(RS.hWorking)
            RScreen.Passkey -> Busy(RS.gHandoff)
            RScreen.Wait -> WaitBody(s, onCancel = { cmd { e?.recoveryCancel(); RecoveryWaitNotice.cancel(ctx); step = RStep.Start } })
            RScreen.Approve -> ApproveBody(s, onOpenWait = { cmd { e?.recoveryOpenWait() } }, onCancel = { leave(true) })
            RScreen.Done -> DoneBody(s, onContinue = { RecoveryWaitNotice.cancel(ctx); runCatching { e?.recoveryReset() }; onSignedIn(); scope.launch { delay(800); FactorPrompt.shown = false; FactorPrompt.check() } },
                onRestore = { RecoveryWaitNotice.cancel(ctx); runCatching { e?.recoveryReset() }; onSignedIn(); chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.value = "Storage" })
            RScreen.Denied -> Outcome(RS.hDeniedTitle, RS.hDeniedBody, RS.hDeniedBtn) { leave(true) }
            RScreen.Cooldown -> Outcome(RS.hCooldownTitle, RS.hCooldownBody, RS.hBack, extra = s.deniedUntilMs?.let { val (t, d) = dueWords(it, System.currentTimeMillis()); S.f(RS.hCooldownUntil, "time" to t, "day" to d) }) { leave(false) }
            RScreen.Neither -> Outcome(RS.hNeitherTitle, RS.hNeitherBody, RS.hBack) { leave(false) }
            RScreen.Noauth -> Outcome(RS.hNoauthTitle, RS.hNoauthBody, RS.hBack) { leave(false) }
            RScreen.Superseded -> Outcome(RS.hSupersededTitle, RS.hSupersededBody, RS.hSupersededAgain, secondary = RS.hBackToSignIn, onSecondary = { leave(true) }) { cmd { e?.recoveryOpenWait() } }
            RScreen.Expired -> Outcome(RS.hExpiredTitle, RS.hExpiredBody, RS.hExpiredBtn) { leave(false) }
            RScreen.Ended -> Outcome(RS.hEndedTitle, RS.hEndedBody, RS.hExpiredBtn) { leave(false) }
        }
    }
}

@Composable
private fun Busy(text: String) {
    Column(Modifier.fillMaxWidth().padding(top = 60.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
        androidx.compose.material3.CircularProgressIndicator(color = Cl.Colors.lume, strokeWidth = 2.5.dp)
        ClText(text, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
    }
}

@Composable
private fun Header(icon: ClIconData, title: String, body: String?) {
    Column(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SdTile(icon)
        ClText(title, Cl.Roles.display, align = TextAlign.Center)
        body?.let { ClRich(it, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center) }
    }
}

@Composable
private fun OptionCard(icon: ClIconData, title: String, sub: String, onClick: () -> Unit) {
    val shape = RoundedCornerShape(16.dp)
    Row(Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).clickable(role = Role.Button, onClick = onClick).padding(14.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        SdTile(icon)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) { ClText(title, Cl.Roles.rowTitle); ClText(sub, Cl.Roles.caption, ClTone.Secondary) }
        ClIcon(ClIcons.ChevronRight, 18.dp, Cl.Colors.faint)
    }
}

@Composable
private fun ErrorLine(text: String?) { text?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth()) } }

@Composable
private fun StartBody(error: String?, onPasskey: () -> Unit, onPassword: () -> Unit) {
    Header(ClIcons.Key, RS.hStartTitle, RS.hStartBody)
    OptionCard(ClIcons.Biometric, RS.hOptPkT, RS.hOptPkS, onPasskey)
    OptionCard(ClIcons.Lock, RS.hOptPwT, RS.hOptPwS, onPassword)
    ErrorLine(error)
    ClText(RS.hWhat, Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center)
}

@Composable
private fun PasswordBody(idState: androidx.compose.runtime.MutableState<String>, pwState: androidx.compose.runtime.MutableState<String>, error: String?, onSubmit: (String, String) -> Unit, onForgot: () -> Unit) {
    var id by idState
    var pw by pwState
    Header(ClIcons.Lock, RS.hPwTitle, null)
    val ok = id.isNotBlank() && pw.isNotEmpty()
    ClInput(id, { id = it }, Modifier.fillMaxWidth(), label = RS.hPwUser, keyboard = KeyboardType.Email, imeAction = ImeAction.Next, autofill = androidx.compose.ui.autofill.ContentType.Username)
    ClInput(pw, { pw = it }, Modifier.fillMaxWidth(), label = RS.hPwPass, secure = true, imeAction = ImeAction.Go, onImeAction = { if (ok) onSubmit(id.trim(), pw) }, autofill = androidx.compose.ui.autofill.ContentType.Password)
    ErrorLine(error)
    ClButton(S.cont, { onSubmit(id.trim(), pw) }, fullWidth = true, enabled = ok)
    ClButton(RS.hPwForgot, onForgot, variant = ClButtonVariant.Link, fullWidth = true)
}

@Composable
private fun CodeBody(error: String?, onSubmit: (String, Boolean) -> Unit) {
    var backup by remember { mutableStateOf(false) }
    var code by remember(backup) { mutableStateOf("") }
    Header(ClIcons.ShieldCheck, RS.hTotpTitle, if (backup) RS.hTotpBackupSub else RS.hTotpSub)
    ClInput(code, { code = if (backup) cleanBackup(it) else cleanTotp(it).also { c -> if (c.length == 6 && c != code) onSubmit(c, false) } }, Modifier.fillMaxWidth(),
        label = if (backup) RS.hTotpBackup else RS.hTotpTitle, keyboard = if (backup) KeyboardType.Ascii else KeyboardType.NumberPassword,
        imeAction = ImeAction.Done, onImeAction = { if (code.isNotBlank()) onSubmit(code, backup) }, autofill = androidx.compose.ui.autofill.ContentType.SmsOtpCode)
    ErrorLine(error)
    ClButton(S.cont, { onSubmit(code, backup) }, fullWidth = true, enabled = if (backup) code.length >= 6 else code.length == 6)
    ClButton(if (backup) RS.hTotpUseApp else RS.hTotpBackup, { backup = !backup }, variant = ClButtonVariant.Link, fullWidth = true)
}

@Composable
private fun WaitBody(s: RecoveryStateFfi, onCancel: () -> Unit) {
    val ctx = LocalContext.current
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    var cancelAsk by remember { mutableStateOf(Recovery.galleryCancelAsk) }
    val due = s.dueAtMs
    // the countdown ticks per minute on screen; the server is asked every 15 s, every 3 s in the last two minutes and once the wait is over (the
    // server completes a due recovery on the waiting device's own poll).
    LaunchedEffect(Unit) { while (true) { now = System.currentTimeMillis(); delay(1_000) } }
    LaunchedEffect(s.deviceId) {
        while (true) {
            if (!Recovery.canned) runCatching { Near.engine()?.recoveryRefresh() }
            val left = (Recovery.state.value.dueAtMs ?: Long.MAX_VALUE) - System.currentTimeMillis()
            delay(if (left < 120_000) 3_000 else 15_000)
        }
    }
    // the local notification at the due time, and the permission it needs (asked once, here, where the reason is on screen)
    val notifAsk = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(due) {
        if (due == null || Recovery.canned) return@LaunchedEffect
        RecoveryWaitNotice.schedule(ctx, due)
        if (Build.VERSION.SDK_INT >= 33 && !chat.cipherline.nativeapp.core.Push.permitted(ctx)) runCatching { notifAsk.launch(android.Manifest.permission.POST_NOTIFICATIONS) }
    }
    Header(ClIcons.Clock, RS.hWaitTitle, null)
    if (due != null) {
        val ready = due <= now || s.ready
        val (h, m) = waitLeft(due, now)
        ClText(if (ready) RS.hWaitReady else S.f(RS.hWaitLeft, "h" to h.toString(), "m" to m.toString()), Cl.Roles.display, align = TextAlign.Center)
        ProgressBar(waitProgress(s.startedMs, due, now))
        val (t, d) = dueWords(due, now)
        ClRich(S.f(RS.hWaitWhen, "time" to t, "day" to d), Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
        ClText(RS.hWaitWhat, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
        if (passkeyWait(s.route, s.isRecovery)) ClText(RS.hWaitPk, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
        if (!ready) ClText(S.f(RS.hWaitClose, "time" to t), Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center)
    } else Busy(RS.hWorking)
    if (s.errorCode == "network") ErrorLine(RS.hWaitOffline)
    ClButton(RS.hWaitCancel, { cancelAsk = true }, variant = ClButtonVariant.Ghost, fullWidth = true)
    // H-wait-cancel: "Keep waiting" is the safe answer, so it is the first button.
    if (cancelAsk) chat.cipherline.nativeapp.ui.SettingsDialog(onDismiss = { cancelAsk = false }) {
        ClText(RS.hWaitCancelT, Cl.Roles.modalTitle)
        ClText(RS.hWaitCancelS, Cl.Roles.body, ClTone.Secondary)
        ClButton(RS.hWaitKeep, { cancelAsk = false }, fullWidth = true)
        ClButton(RS.hWaitCancel, { cancelAsk = false; onCancel() }, variant = ClButtonVariant.Danger, fullWidth = true)
    }
}

@Composable
private fun ProgressBar(f: Float) {
    Box(Modifier.fillMaxWidth().height(6.dp).background(Cl.Colors.border, RoundedCornerShape(3.dp))) {
        Box(Modifier.fillMaxWidth(f.coerceIn(0.02f, 1f)).height(6.dp).background(Cl.Colors.lume, RoundedCornerShape(3.dp)))
    }
}

/** An ordinary request (an older server, or before the server said what it is): the six digits to approve from a device; "I can't use another device" opens the recovery. */
@Composable
private fun ApproveBody(s: RecoveryStateFfi, onOpenWait: () -> Unit, onCancel: () -> Unit) {
    LaunchedEffect(s.deviceId) { while (true) { if (!Recovery.canned) runCatching { Near.engine()?.recoveryRefresh() }; delay(3_000) } }
    Header(NearIcons.Smartphone, RS.hApproveTitle, RS.hApproveBody)
    s.approvalCode?.let { ClText(it.chunked(3).joinToString(" "), Cl.Roles.display, align = TextAlign.Center) }
    val limited = recoveryLimited(s.notice, s.errorCode)
    if (limited) {
        ClText(RS.hLimitTitle, Cl.Roles.rowTitle, align = TextAlign.Center)
        ClText(RS.hLimitBody, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
    } else ErrorLine(recoveryErrorText(s.errorCode))
    if (!limited) ClButton(RS.hApproveLost, onOpenWait, variant = ClButtonVariant.Ghost, fullWidth = true)
    ClButton(S.cancel, onCancel, variant = ClButtonVariant.Link, fullWidth = true)
}

@Composable
private fun DoneBody(s: RecoveryStateFfi, onContinue: () -> Unit, onRestore: () -> Unit) {
    val scope = rememberCoroutineScope()
    var signedOutOthers by remember { mutableStateOf<String?>(null) }
    Header(ClIcons.Success, RS.hDoneTitle, RS.hDoneBody)
    val shape = RoundedCornerShape(16.dp)
    Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        ClRich(RS.hDoneBack, Cl.Roles.bodySm, ClTone.Secondary)
        ClRich(RS.hDoneNotBack, Cl.Roles.bodySm, ClTone.Secondary)
        ClText(RS.hDoneIdentity, Cl.Roles.caption, ClTone.Tertiary)
    }
    ClButton(RS.hDoneRestore, onRestore, fullWidth = true)
    ClButton(RS.hDoneContinue, onContinue, variant = ClButtonVariant.Ghost, fullWidth = true)
    if (s.offerSignOutOthers) {
        ClText(signedOutOthers ?: RS.hDoneSignOutOthersS, Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center)
        if (signedOutOthers == null) ClButton(RS.hDoneSignOutOthers, { scope.launch { runCatching { Near.engine()?.revokeOtherDevices() }.onSuccess { n -> signedOutOthers = "Signed out $n other device${if (n == 1u) "" else "s"}." } } }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, fullWidth = true)
    }
}

@Composable
private fun Outcome(title: String, body: String, button: String, extra: String? = null, secondary: String? = null, onSecondary: (() -> Unit)? = null, onClick: () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(top = 20.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
        CalmHeader(title, null)
        ClRich(body, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
        extra?.let { ClRich(it, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center) }
        ClButton(button, onClick, fullWidth = true)
        if (secondary != null && onSecondary != null) ClButton(secondary, onSecondary, variant = ClButtonVariant.Ghost, fullWidth = true)
    }
}
