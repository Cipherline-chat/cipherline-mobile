package chat.cipherline.nativeapp.ui.auth

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import chat.cipherline.nativeapp.design.ClIcons
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.cl_ffi.SignInOutcome

/** Email or username + password, then the 2FA step. `notice` = why the session ended / password reset. */
@Composable
fun SignInView(notice: String?, onRegister: () -> Unit, onForgot: () -> Unit, onVerifyEmail: (String) -> Unit, onSignedIn: () -> Unit, onQr: (() -> Unit)? = null) {
    val scope = rememberCoroutineScope()
    var identifier by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var pending by remember { mutableStateOf<SignInOutcome.TwoFactorRequired?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var info by remember { mutableStateOf(notice) }
    // A different account than the one whose data is on this phone: ask before anything is erased.
    var switchAsk by remember { mutableStateOf(false) }
    var switchBusy by remember { mutableStateOf(false) }
    val appContext = androidx.compose.ui.platform.LocalContext.current.applicationContext

    val tf = pending
    if (tf != null) {
        TwoFactorStep(tf, onCancel = { pending = null; error = null }, onSignedIn = onSignedIn)
        return
    }
    val context = androidx.compose.ui.platform.LocalContext.current
    // First launch only: offer to use the link the person came from (never read silently).
    var offer by remember { mutableStateOf(false) }
    // The clipboard (even its description) is only readable once this window holds input focus.
    val windowFocused = androidx.compose.ui.platform.LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(windowFocused) {
        if (windowFocused && notice == null && !offer) { kotlinx.coroutines.delay(250); offer = chat.cipherline.nativeapp.ui.onboarding.Attribution.clipboardOfferEligible(context) }
    }
    var offerNote by remember { mutableStateOf<String?>(null) }
    var inviteNote by remember { mutableStateOf<String?>(null) }
    // UT-N: arriving through a friend's server-invite link showed a plain "Welcome back" with no
    // sign of the invite. Desktop shows this banner on the auth screen while an invite is carried.
    val attributionTick by chat.cipherline.nativeapp.ui.onboarding.Attribution.changed.collectAsState()
    LaunchedEffect(attributionTick) {
        if (chat.cipherline.nativeapp.ui.onboarding.Attribution.pendingInvite() != null) inviteNote = "You were invited to a server. Once your account is ready, we\u2019ll ask if you\u2019d like to join."
    }
    fun submit() {
                if (identifier.isBlank() || password.isEmpty()) { error = "Please fill in all fields."; return }
                busy = true; info = null
                scope.launch {
                    try {
                        when (val r = Core.engine.signIn(identifier.trim(), password)) {
                            is SignInOutcome.SignedIn -> onSignedIn()
                            is SignInOutcome.TwoFactorRequired -> pending = r
                            // The server has already sent a fresh code.
                            is SignInOutcome.VerificationRequired -> onVerifyEmail(r.email)
                        }
                    } catch (e: Exception) {
                        if (e.isAccountSwitch()) switchAsk = true else error = authMessage(e)
                    } finally {
                        busy = false
                    }
                }
    }
    if (switchAsk) AccountSwitchDialog(
        previousName = runCatching { Core.engine.previousAccount()?.username }.getOrNull(),
        busy = switchBusy,
        onCancel = { switchAsk = false; scope.launch { runCatching { Core.engine.cancelAccountSwitch() } } },
        onConfirm = {
            switchBusy = true
            scope.launch {
                try {
                    when (val r = confirmAccountSwitch(appContext)) {
                        is SignInOutcome.SignedIn -> onSignedIn()
                        is SignInOutcome.TwoFactorRequired -> pending = r
                        is SignInOutcome.VerificationRequired -> onVerifyEmail(r.email)
                    }
                } catch (e: Exception) { error = authMessage(e) } finally { switchBusy = false; switchAsk = false }
            }
        },
    )
    AuthPage("Welcome back", "Sign in to your Cipherline account.", shake = error) {
        if (offer) chat.cipherline.nativeapp.ui.onboarding.ClipboardOfferCard(
            onPaste = {
                val a = chat.cipherline.nativeapp.ui.onboarding.Attribution.pasteFromClipboard(context)
                when (a?.kind) {
                    "ref" -> { offer = false; chat.cipherline.nativeapp.ui.onboarding.Attribution.setReferral(a.code); onRegister() }
                    "invite" -> { offer = false; chat.cipherline.nativeapp.ui.onboarding.Attribution.setInvite(a.code); inviteNote = "You were invited to a server. Once your account is ready, we\u2019ll ask if you\u2019d like to join." }
                    else -> offerNote = "That isn\u2019t a Cipherline invite or referral link."
                }
            },
            onDismiss = { offer = false }, note = offerNote,
        )
        inviteNote?.let { chat.cipherline.nativeapp.ui.onboarding.InfoBanner(it) }
        if (info != null) AuthNote(info, warn = !info!!.startsWith("Password reset"))
        ClInput(identifier, { identifier = it; error = null }, label = "Email or username", keyboard = KeyboardType.Email, imeAction = ImeAction.Next, autofill = ContentType.Username + ContentType.EmailAddress)
        ClInput(password, { password = it; error = null }, label = "Password", secure = true, error = error, imeAction = ImeAction.Done, onImeAction = { submit() }, autofill = ContentType.Password)
        ClButton(
            "Sign in",
            { submit() },
            loading = busy,
            fullWidth = true,
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            ClButton("Forgot your password?", onForgot, variant = ClButtonVariant.Link)
        }
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText("New to Cipherline?", Cl.Roles.bodySm, ClTone.Secondary)
            ClButton("Create an account", onRegister, variant = ClButtonVariant.Ghost, fullWidth = true)
            // Device trust lane: sign in with a QR code from a device that is already signed in.
            if (onQr != null) ClButton("Sign in with a QR code", onQr, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}

/**
 * 2FA after a correct password: the emailed or authenticator code in desktop's code slots (pasted
 * automatically from the clipboard, submitted on the 6th digit), or a backup code (explicit
 * toggle, authenticator accounts only; a backup code on the clipboard is pasted too).
 */
@Composable
private fun TwoFactorStep(tf: SignInOutcome.TwoFactorRequired, onCancel: () -> Unit, onSignedIn: () -> Unit) {
    val scope = rememberCoroutineScope()
    var code by remember { mutableStateOf("") }
    var backup by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var flash by remember { mutableStateOf(false) }
    var info by remember { mutableStateOf<String?>(null) }
    var backupPasted by remember { mutableStateOf(false) }
    var switchAsk by remember { mutableStateOf(false) }
    var switchBusy by remember { mutableStateOf(false) }
    val appContext = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val cooldown = rememberCountdown(if (tf.method == "email") 60 else 0)

    fun submit(c: String = code) {
        if (busy) return
        if (c.length < 6) { error = "Enter your code."; return }
        busy = true; error = null; info = null
        scope.launch {
            try {
                Core.engine.completeTwoFactor(tf.pendingToken, c, backup)
                onSignedIn()
            } catch (e: Exception) {
                // Only reached when the pending token could not name the account up front.
                if (e.isAccountSwitch()) { switchAsk = true; return@launch }
                error = authMessage(e); flash = true
                // Wrong code: let the message land, then clear the field for another try.
                delay(1000); code = ""; flash = false
            } finally {
                busy = false
            }
        }
    }
    if (switchAsk) AccountSwitchDialog(
        previousName = runCatching { Core.engine.previousAccount()?.username }.getOrNull(),
        busy = switchBusy,
        onCancel = { switchAsk = false; code = ""; scope.launch { runCatching { Core.engine.cancelAccountSwitch() } } },
        onConfirm = {
            switchBusy = true
            scope.launch {
                try { confirmAccountSwitch(appContext); onSignedIn() }
                catch (e: Exception) { error = authMessage(e) } finally { switchBusy = false; switchAsk = false }
            }
        },
    )
    // Backup mode: a backup code on the clipboard is pasted (not submitted twice).
    ClipboardCodeWatch(backup && !busy, ::backupCode) { c -> code = c; backupPasted = true; submit(c) }

    AuthPage(
        shake = error,
        title = "Two-step verification",
        subtitle = if (backup) "Enter one of your 16-character backup codes."
        else if (tf.method == "email") "We emailed you a 6-digit code." else "Enter the 6-digit code from your authenticator app.",
        onBack = onCancel,
        icon = ClIcons.ShieldCheck,
    ) {
        AuthNote(info)
        AuthNote(error, error = true)
        if (backup) {
            ClInput(
                code, { v -> code = v.filter { it.isLetterOrDigit() || it == '-' }.take(19); error = null; backupPasted = false },
                label = "Backup code", keyboard = KeyboardType.Ascii,
                imeAction = ImeAction.Done, onImeAction = { submit() },
                capitalization = androidx.compose.ui.text.input.KeyboardCapitalization.None, autoCorrect = false,
                note = if (backupPasted) "Pasted from clipboard" else null,
            )
        } else {
            CodeSlots(code, { code = it; error = null }, { submit(it) }, enabled = !busy, error = flash)
        }
        ClButton(if (busy) "Verifying\u2026" else "Verify", { submit() }, enabled = code.length >= 6, loading = busy, fullWidth = true)
        if (tf.method == "email" && !backup) {
            ClButton(
                if (cooldown.seconds > 0) "Resend in ${cooldown.seconds}s" else "Send a new code",
                {
                    scope.launch {
                        try { Core.engine.resendTwoFactorEmail(tf.pendingToken); info = "Code re-sent. Check your inbox."; error = null; cooldown.restart(60) }
                        catch (e: Exception) { error = authMessage(e) }
                    }
                },
                enabled = cooldown.seconds == 0, variant = ClButtonVariant.Ghost, fullWidth = true,
            )
        }
        if (tf.method != "email") ClButton(if (backup) "Use my authenticator code" else "Use a backup code", { backup = !backup; code = ""; error = null; backupPasted = false }, variant = ClButtonVariant.Link)
        ClButton("Cancel", onCancel, variant = ClButtonVariant.Ghost, fullWidth = true)
    }
}
