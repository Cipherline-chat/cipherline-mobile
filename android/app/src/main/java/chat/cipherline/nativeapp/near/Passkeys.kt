package chat.cipherline.nativeapp.near

import android.app.Activity
import android.app.KeyguardManager
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.CredentialManager
import androidx.credentials.GetCredentialRequest
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.CreateCredentialException
import androidx.credentials.exceptions.GetCredentialException
import chat.cipherline.nativeapp.BuildConfig
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdChip
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTile
import chat.cipherline.nativeapp.design.SdTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.AuthErrorFfi
import uniffi.cl_ffi.FactorStatusFfi
import uniffi.cl_ffi.PasskeyFfi
import uniffi.cl_ffi.StepUpFfi

// ── the platform ceremony (AndroidX Credential Manager, Apache-2.0) ────────────────────────────────────────────────────

/** Runs the WebAuthn ceremony the core asks for. The core hands over `options_json` and takes the credential JSON back unchanged; it never sees a key. */
object PasskeyPlatform {
    sealed class Res { data class Ok(val json: String) : Res(); data class Fail(val kind: PkFail, val detail: String?) : Res() }

    /** A screen lock exists (a passkey is unlocked by it). The emulators used for tests have none, by rule. */
    fun deviceSecure(ctx: Context): Boolean = (BuildConfig.IS_DEV && forceSecure != null && forceSecure!!) || softBridge(ctx) || ctx.getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true
    /** DEV gallery only: render as if the phone had a screen lock. */
    @Volatile var forceSecure: Boolean? = null

    suspend fun create(activity: Activity, optionsJson: String): Res {
        if (softBridge(activity)) return soft(activity, "create", optionsJson)
        return try {
            val r = CredentialManager.create(activity).createCredential(activity, CreatePublicKeyCredentialRequest(optionsJson))
            (r as? CreatePublicKeyCredentialResponse)?.let { Res.Ok(it.registrationResponseJson) } ?: Res.Fail(PkFail.Failed, r.type)
        } catch (e: CreateCredentialException) { Res.Fail(pkFailOf(e.type), e.type) } catch (e: Exception) { Res.Fail(PkFail.Failed, e.javaClass.simpleName) }
    }

    suspend fun get(activity: Activity, optionsJson: String): Res {
        if (softBridge(activity)) return soft(activity, "get", optionsJson)
        return try {
            val r = CredentialManager.create(activity).getCredential(activity, GetCredentialRequest(listOf(GetPublicKeyCredentialOption(optionsJson))))
            (r.credential as? PublicKeyCredential)?.let { Res.Ok(it.authenticationResponseJson) } ?: Res.Fail(PkFail.Failed, r.credential.type)
        } catch (e: GetCredentialException) { Res.Fail(pkFailOf(e.type), e.type) } catch (e: Exception) { Res.Fail(PkFail.Failed, e.javaClass.simpleName) }
    }

    /**
     * DEV builds only (compile-time dead in staging / prod: [BuildConfig.IS_DEV]): with the marker file `files/near_softpk` the ceremony is played by
     * cl-cli's SOFTWARE authenticator instead of Credential Manager, because the test emulators have no screen lock (LANE-RULES) and the fake server
     * is not cipherline.chat. The app writes the options to `files/softpk/req-<create|get>.json`; the harness answers with `files/softpk/resp.json`
     * (`cl-cli passkey soft-answer`) or `files/softpk/cancel` to play a dismissed sheet. Everything after the response is the real flow.
     */
    private fun softBridge(ctx: Context) = BuildConfig.IS_DEV && ctx.filesDir.resolve("near_softpk").exists()
    private suspend fun soft(ctx: Context, kind: String, options: String): Res = withContext(Dispatchers.IO) {
        val dir = ctx.filesDir.resolve("softpk").apply { mkdirs() }
        val resp = dir.resolve("resp.json"); val cancel = dir.resolve("cancel")
        resp.delete(); cancel.delete()
        dir.resolve("req-$kind.json").writeText(options)
        repeat(1200) {
            if (cancel.exists()) { cancel.delete(); return@withContext Res.Fail(PkFail.Cancelled, "soft-cancel") }
            if (resp.exists() && resp.length() > 0) { delay(100); val j = resp.readText(); resp.delete(); return@withContext Res.Ok(j.trim()) }
            delay(100)
        }
        Res.Fail(PkFail.Cancelled, "soft-timeout")
    }
}

/** The refusal code of a core passkey / recovery call (`network` / `internal` for the other two kinds). */
fun authCode(e: Throwable): String = when (e) {
    is AuthErrorFfi.Refused -> e.code
    is AuthErrorFfi.Network -> "network"
    else -> "internal"
}

// ── the controller: one place that reads the account's passkeys and recovery-factor status ─────────────────────────────

object Passkeys {
    val list = MutableStateFlow<List<PasskeyFfi>?>(null)
    /** null = loading; the last refusal code otherwise (`passkeys_unavailable` hides the feature). */
    val loadError = MutableStateFlow<String?>(null)
    val status = MutableStateFlow<FactorStatusFfi?>(null)
    /** Open the add flow (from the set-up prompt, the recovery "Continue" or the Settings row). */
    val addRequested = MutableStateFlow(false)
    /** DEV gallery: canned states win over the core while set. */
    @Volatile var canned = false

    suspend fun refresh() {
        if (canned) return
        val e = Near.engine() ?: return
        runCatching { e.recoveryFactorStatus() }.onSuccess { status.value = it }
        runCatching { e.passkeysList() }.onSuccess { list.value = it; loadError.value = null }.onFailure { loadError.value = authCode(it); if (authCode(it) == "passkeys_unavailable") list.value = emptyList() }
    }
}

// ── Settings › Security & devices › Account security: the Passkeys rows (G-settings / G-settings-none) ─────────────────

@Composable
fun PasskeyRows() {
    if (!Near.enabled) return
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val list by Passkeys.list.collectAsState()
    val err by Passkeys.loadError.collectAsState()
    val st by Passkeys.status.collectAsState()
    var renaming by remember { mutableStateOf<PasskeyFfi?>(null) }
    var removing by remember { mutableStateOf<PasskeyFfi?>(null) }
    var lastAsk by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { Passkeys.refresh() }
    val serverOff = err == "passkeys_unavailable" || st?.let { it.known && !it.passkeysEnabled } == true
    val unavailable = passkeyUnavailable(if (serverOff) false else st?.passkeysEnabled, PasskeyPlatform.deviceSecure(ctx), providerMissing = false)
    val none = list?.none { !it.flagged } == true
    SdRow(RS.gSPkT, icon = ClIcons.Key, tone = if (none) SdTone.Dim else SdTone.Lume,
        value = if (list != null && list!!.isEmpty()) RS.gSPkNone else null,
        badge = if (none && st?.needsFactor == true) ({ SdChip(RS.gSPkNeed, SdTone.Warm) }) else null,
        stacked = true,
        control = {
            when {
                list == null && err == null -> ClText("…", Cl.Roles.caption, ClTone.Tertiary)
                unavailable == null -> ClButton(RS.gSPkAdd, { Passkeys.addRequested.value = true }, size = ClButtonSize.Sm)
                else -> {}
            }
        })
    when {
        err != null && err != "passkeys_unavailable" && list == null -> SdRow(RS.gSPkLoadErr, tone = SdTone.Dim, control = { ClButton(S.tryAgain, { scope.launch { Passkeys.loadError.value = null; Passkeys.refresh() } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) })
        unavailable != null -> Column(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText(unavailableText(unavailable), Cl.Roles.bodySm, ClTone.Secondary)
            if (unavailable == PkUnavailable.NoLock) ClButton(RS.gUnavailLockBtn, { runCatching { ctx.startActivity(Intent(android.provider.Settings.ACTION_SECURITY_SETTINGS)) } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
        list?.isEmpty() == true -> ClText(RS.gSPkEmpty, Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.padding(vertical = 8.dp))
    }
    val today = java.time.LocalDate.now().toString()
    list?.forEach { p ->
        SdRow(p.label, icon = ClIcons.Key, tone = if (p.flagged) SdTone.Warm else SdTone.Dim, value = passkeyRowLine(p.createdAt, p.lastUsedAt, today), stacked = true,
            note = if (p.flagged) RS.gSPkFlagged else null,
            badge = if (p.flagged) ({ SdChip(RS.gSPkFlaggedChip, SdTone.Warm) }) else null,
            control = {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (!p.flagged) ClButton(RS.gSPkRename, { renaming = p }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    ClButton(RS.gSPkRemove, {
                        val others = list!!.count { it.id != p.id && !it.flagged }
                        // The server refuses too; asking first saves a step-up the person would type for nothing.
                        if (!p.flagged && others == 0 && st?.hasAuthenticator == false && st?.factorRequired == true) lastAsk = true else removing = p
                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
            })
    }
    renaming?.let { p -> RenameSheet(p) { renaming = null } }
    removing?.let { p -> RemoveFlow(p, onLast = { removing = null; lastAsk = true }) { removing = null } }
    if (lastAsk) chat.cipherline.nativeapp.ui.ConfirmDialog(RS.gLastTitle, RS.gLastBody, RS.gSPkAdd, onConfirm = { lastAsk = false; Passkeys.addRequested.value = true }, onDismiss = { lastAsk = false })
}

/** Every passkey surface that floats over the app: the add flow (from anywhere) and the set-up prompt. Hosted by [NearHost]. */
@Composable
fun PasskeyHost() {
    val add by Passkeys.addRequested.collectAsState()
    if (add) AddPasskeyFlow { Passkeys.addRequested.value = false }
    FactorPromptHost()
}

// ── G: adding a passkey (step-up -> Credential Manager -> G-ok / G-cancelled / G-err) ───────────────────────────────────

enum class AddStep { Proof, Handoff, Ok }

@Composable
fun AddPasskeyFlow(startAt: AddStep = AddStep.Proof, startLine: String? = null, onClose: () -> Unit) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val st by Passkeys.status.collectAsState()
    val stepUp = st?.stepUp ?: "code"
    var step by remember { mutableStateOf(startAt) }
    var proof by remember { mutableStateOf("") }
    var label by remember { mutableStateOf(defaultPasskeyLabel(Near.deviceLabel())) }
    var line by remember { mutableStateOf(startLine) }        // what happened (platform sheet, server): a line under the form
    var fieldErr by remember { mutableStateOf<String?>(if (startLine == RS.gStepUpWrongTotp || startLine == RS.gStepUpWrongPw) startLine else null) }   // the typed proof was wrong
    var busy by remember { mutableStateOf(false) }
    val unavailable = passkeyUnavailable(st?.passkeysEnabled, PasskeyPlatform.deviceSecure(ctx), providerMissing = false)
    fun go() {
        val act = (ctx as? Activity) ?: Near.activity() ?: return
        busy = true; line = null; fieldErr = null
        scope.launch {
            val e = Near.engine() ?: run { busy = false; return@launch }
            val c = try { e.passkeyRegisterBegin(if (stepUp == "code") StepUpFfi(code = proof.trim(), password = null) else StepUpFfi(code = null, password = proof)) }
                catch (x: Exception) { busy = false; val c = authCode(x); if (c == "step_up_failed") fieldErr = passkeyErrorText(c, stepUp) else line = passkeyErrorText(c, stepUp); return@launch }
            step = AddStep.Handoff
            when (val r = PasskeyPlatform.create(act, c.optionsJson)) {
                is PasskeyPlatform.Res.Ok -> try {
                    e.passkeyRegisterFinish(r.json, label.trim().takeIf(::labelOk))
                    step = AddStep.Ok; Passkeys.refresh()
                } catch (x: Exception) { step = AddStep.Proof; line = passkeyErrorText(authCode(x), stepUp) }
                is PasskeyPlatform.Res.Fail -> {
                    runCatching { e.passkeyCeremonyCancel() }
                    step = AddStep.Proof
                    line = when (r.kind) { PkFail.Cancelled -> RS.gCancelled; PkFail.NoProvider -> RS.gUnavailProvider; else -> RS.gErr }
                }
            }
            proof = ""; busy = false
        }
    }
    ClSheet(onDismiss = { if (step == AddStep.Handoff) runCatching { Near.engine()?.passkeyCeremonyCancel() }; onClose() }) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            when (step) {
                AddStep.Ok -> {
                    SdTile(ClIcons.Key)
                    ClText(RS.gOkTitle, Cl.Roles.modalTitle, align = TextAlign.Center)
                    ClText(RS.gOkBody, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
                    ClButton(S.done, { closer.close {} }, fullWidth = true)
                }
                AddStep.Handoff -> {
                    SdTile(ClIcons.Key)
                    ClText(RS.gPromptPkBtn, Cl.Roles.modalTitle, align = TextAlign.Center)
                    androidx.compose.material3.CircularProgressIndicator(color = Cl.Colors.lume, strokeWidth = 2.5.dp)
                    ClText(RS.gHandoff, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
                }
                AddStep.Proof -> {
                    SdTile(ClIcons.Key)
                    ClText(RS.gStepUpTitle, Cl.Roles.modalTitle, align = TextAlign.Center)
                    if (unavailable != null) {
                        ClText(unavailableText(unavailable), Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
                        if (unavailable == PkUnavailable.NoLock) ClButton(RS.gUnavailLockBtn, { runCatching { ctx.startActivity(Intent(android.provider.Settings.ACTION_SECURITY_SETTINGS)) } }, fullWidth = true)
                        ClButton(S.close, { closer.close {} }, variant = ClButtonVariant.Ghost, fullWidth = true)
                    } else {
                        ClText(if (stepUp == "code") RS.gStepUpTotp else RS.gStepUpPw, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
                        ClInput(proof, { proof = if (stepUp == "code") cleanBackup(it) else it; fieldErr = null }, Modifier.fillMaxWidth(), label = if (stepUp == "code") RS.gStepUpTotpLabel else RS.gStepUpPwLabel,
                            secure = stepUp != "code", keyboard = if (stepUp == "code") KeyboardType.Ascii else KeyboardType.Password, error = fieldErr)
                        ClInput(label, { label = it.take(64) }, Modifier.fillMaxWidth(), label = RS.gLabelLabel)
                        line?.takeIf { it != fieldErr }?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center) }
                        ClButton(RS.gContinue, ::go, fullWidth = true, enabled = proof.isNotBlank() && labelOk(label) && !busy, loading = busy)
                        ClButton(S.cancel, { closer.close {} }, variant = ClButtonVariant.Ghost, fullWidth = true)
                    }
                }
            }
        }
    }
}

@Composable
fun RenameSheet(p: PasskeyFfi, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf(p.label) }
    var busy by remember { mutableStateOf(false) }
    var line by remember { mutableStateOf<String?>(null) }
    ClSheet(onDismiss = onClose) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText(RS.gRenameTitle, Cl.Roles.modalTitle)
            fun save() {
                busy = true
                scope.launch {
                    runCatching { Near.engine()!!.passkeyRename(p.id, name.trim()) }.onSuccess { Passkeys.refresh(); busy = false; closer.close {} }.onFailure { busy = false; line = if (authCode(it) == "network") RS.gOffline else RS.gRenameErr }
                }
            }
            ClInput(name, { name = it.take(64); line = null }, Modifier.fillMaxWidth(), label = RS.gRenameLabel, error = line, imeAction = androidx.compose.ui.text.input.ImeAction.Done, onImeAction = { if (labelOk(name) && !busy) save() })
            ClButton(RS.gRenameBtn, ::save, fullWidth = true, enabled = labelOk(name) && name.trim() != p.label && !busy, loading = busy)
            ClButton(S.cancel, { closer.close {} }, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}

/** G-remove (danger confirm) -> the same step-up -> removed; `last_recovery_factor` -> G-last. */
@Composable
fun RemoveFlow(p: PasskeyFfi, onLast: () -> Unit, startConfirmed: Boolean = false, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val st by Passkeys.status.collectAsState()
    val stepUp = st?.stepUp ?: "code"
    var confirmed by remember { mutableStateOf(startConfirmed) }
    var proof by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var line by remember { mutableStateOf<String?>(null) }
    if (!confirmed) {
        chat.cipherline.nativeapp.ui.ConfirmDialog(RS.gRemoveTitle, RS.gRemoveBody, RS.gRemoveBtn, onConfirm = { confirmed = true }, onDismiss = onClose)
        return
    }
    ClSheet(onDismiss = onClose) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText(RS.gStepUpTitle, Cl.Roles.modalTitle)
            ClText(if (stepUp == "code") RS.gStepUpTotp else RS.gStepUpPw, Cl.Roles.body, ClTone.Secondary)
            ClInput(proof, { proof = if (stepUp == "code") cleanBackup(it) else it; line = null }, Modifier.fillMaxWidth(), label = if (stepUp == "code") RS.gStepUpTotpLabel else RS.gStepUpPwLabel,
                secure = stepUp != "code", keyboard = if (stepUp == "code") KeyboardType.Ascii else KeyboardType.Password, error = line)
            ClButton(RS.gRemoveBtn, {
                busy = true
                scope.launch {
                    try {
                        Near.engine()!!.passkeyRemove(p.id, if (stepUp == "code") StepUpFfi(code = proof.trim(), password = null) else StepUpFfi(code = null, password = proof))
                        Passkeys.refresh(); closer.close {}
                    } catch (x: Exception) {
                        val c = authCode(x)
                        if (c == "last_recovery_factor") closer.close { onLast() } else line = passkeyErrorText(c, stepUp) ?: RS.gRemoveErr
                    } finally { busy = false; proof = "" }
                }
            }, variant = ClButtonVariant.Danger, fullWidth = true, enabled = proof.isNotBlank() && !busy, loading = busy)
            ClButton(S.cancel, { closer.close {} }, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}

// ── G-prompt: "Add a way back into your account" (driven by recovery_factor_status().prompt_due) ─────────────────────

object FactorPrompt {
    /** Shown this process already (once per start: the core's snooze decides the cadence across starts). */
    @Volatile var shown = false
    val open = MutableStateFlow(false)
    /** Check after sign-in / app start; opens the prompt when due. */
    suspend fun check() {
        if (shown || Passkeys.canned) return
        val e = Near.engine() ?: return
        val s = runCatching { e.recoveryFactorStatus() }.getOrNull() ?: return
        Passkeys.status.value = s
        if (s.known && s.promptDue) { shown = true; open.value = true }
    }
}

@Composable
private fun FactorPromptHost() {
    val open by FactorPrompt.open.collectAsState()
    // never two modals at once: the first-run storage question goes first
    val storageOpen by chat.cipherline.nativeapp.ui.DeviceSetupGate.pending.collectAsState()
    LaunchedEffect(Unit) { delay(1_500); FactorPrompt.check() }
    if (!open || storageOpen) return
    val st by Passkeys.status.collectAsState()
    val s = st ?: return
    FactorPromptSheet(s, onClose = { FactorPrompt.open.value = false })
}

@Composable
fun FactorPromptSheet(s: FactorStatusFfi, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val ctx = LocalContext.current
    val pkOk = s.passkeysEnabled && PasskeyPlatform.deviceSecure(ctx)
    ClSheet(onDismiss = onClose, canDismiss = { s.dismissible }) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            SdTile(ClIcons.Key)
            ClText(RS.gPromptTitle, Cl.Roles.modalTitle, align = TextAlign.Center)
            val date = s.requiredFromMs?.takeIf { it > System.currentTimeMillis() }?.let { java.time.Instant.ofEpochMilli(it).atZone(java.time.ZoneId.systemDefault()).toLocalDate().format(java.time.format.DateTimeFormatter.ofPattern("d MMMM yyyy")) }
            ClRich(RS.gPromptBody + (date?.let { " **" + S.f(RS.gPromptDate, "date" to it) + "**" } ?: ""), Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
            if (s.passkeysEnabled) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    SdTile(ClIcons.Biometric, SdTone.Dim)
                    Column(Modifier.weight(1f)) { ClText(RS.gPromptPkT, Cl.Roles.rowTitle); ClText(if (pkOk) RS.gPromptPkS else RS.gUnavailLock, Cl.Roles.caption, ClTone.Secondary) }
                }
                ClButton(RS.gPromptPkBtn, { closer.close { Passkeys.addRequested.value = true } }, fullWidth = true, enabled = pkOk)
                ClButton(RS.gPromptTotp, { closer.close { openTotpSetup() } }, variant = ClButtonVariant.Ghost, fullWidth = true)
            } else ClButton(RS.gPromptTotpOnly, { closer.close { openTotpSetup() } }, fullWidth = true)
            if (s.dismissible) ClButton(RS.gPromptLater, { scope.launch { runCatching { Near.engine()?.recoveryFactorPromptDismiss() }.getOrNull()?.let { Passkeys.status.value = it } }; closer.close {} }, variant = ClButtonVariant.Link, fullWidth = true)
        }
    }
}

/** "Use an authenticator app instead": today's native set-up (Settings › Security & devices, TotpSetupDialog). */
fun openTotpSetup() { NearNav.securityDialog.value = "setup"; chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.value = "Devices" }
