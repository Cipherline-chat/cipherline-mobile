package chat.cipherline.nativeapp.ui.auth

import androidx.compose.runtime.Composable
import androidx.compose.foundation.layout.Row
import chat.cipherline.nativeapp.design.ClIcons
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.autofill.ContentType
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClInput
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** The 6-digit code from the verification email → the account is created and this device registered. */
@Composable
fun VerifyEmailView(email: String, referral: String?, onStartOver: () -> Unit, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    val reduce = chat.cipherline.nativeapp.design.LocalReduceMotion.current
    var code by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var flash by remember { mutableStateOf(false) }
    var done by remember { mutableStateOf(false) }
    var info by remember { mutableStateOf<String?>(null) }
    val cooldown = rememberCountdown(60)
    var switchAsk by remember { mutableStateOf(false) }
    var switchBusy by remember { mutableStateOf(false) }
    val appContext = androidx.compose.ui.platform.LocalContext.current.applicationContext

    fun submit(c: String = code) {
        if (busy || done) return
        if (c.length < 6) { error = "Enter the 6-digit code from your email."; return }
        busy = true; error = null; info = null
        scope.launch {
            try {
                Core.engine.signUpFinish(email, c, referral)
                // UT-N: a brand-new account has no backup to restore; offering one on top of
                // onboarding ("This phone has no messages yet…") only confused new people.
                runCatching { Core.engine.dismissBackupOffer() }
                // A short success beat before the setup takes over (desktop: the card drifts away).
                done = true
                if (!reduce) delay(420)
                onDone()
            } catch (e: Exception) {
                // Reached from an unverified sign-in to a DIFFERENT account than this phone holds:
                // the code was right, the sign-in is parked; ask before wiping.
                if (e.isAccountSwitch()) { switchAsk = true; return@launch }
                // Desktop flashWrongCode: the slots go red, then clear for a clean retype.
                error = authMessage(e); flash = true
                delay(1000); code = ""; flash = false
            } finally { busy = false }
        }
    }

    if (switchAsk) AccountSwitchDialog(
        previousName = runCatching { Core.engine.previousAccount()?.username }.getOrNull(),
        busy = switchBusy,
        onCancel = { switchAsk = false; code = ""; scope.launch { runCatching { Core.engine.cancelAccountSwitch() } } },
        onConfirm = {
            switchBusy = true
            scope.launch {
                try {
                    confirmAccountSwitch(appContext)
                    runCatching { Core.engine.dismissBackupOffer() }
                    switchAsk = false; done = true
                    onDone()
                } catch (e: Exception) { switchAsk = false; error = authMessage(e) } finally { switchBusy = false }
            }
        },
    )
    AuthPage("Verify your email", "We sent a 6-digit code to $email.", onBack = onStartOver, shake = error, step = 2 to 2, icon = ClIcons.Send) {
        if (info != null) AuthNote(info)
        if (error != null) AuthNote(error, error = true)
        if (done) Row(verticalAlignment = androidx.compose.ui.Alignment.CenterVertically, horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp)) {
            chat.cipherline.nativeapp.design.ClIcon(ClIcons.Check, 18.dp, chat.cipherline.nativeapp.design.Cl.Colors.ok, strokeWidth = 3f)
            chat.cipherline.nativeapp.design.ClText("Verified. Setting up your account\u2026", chat.cipherline.nativeapp.design.Cl.Roles.bodyStrong, chat.cipherline.nativeapp.design.ClTone.Ok)
        }
        CodeSlots(code, { code = it; error = null }, { submit(it) }, enabled = !busy && !done, error = flash)
        ClButton(if (busy || done) "Verifying\u2026" else "Verify and continue", { submit() }, enabled = code.length == 6 && !done, loading = busy || done, fullWidth = true)
        ClButton(
            if (cooldown.seconds > 0) "Resend in ${cooldown.seconds}s" else "Resend code",
            {
                scope.launch {
                    try { Core.engine.resendVerificationEmail(email); info = "Code re-sent. Check your inbox."; error = null; cooldown.restart(60) }
                    catch (e: Exception) { info = null; error = authMessage(e) }
                }
            },
            enabled = cooldown.seconds == 0 && !done, variant = ClButtonVariant.Ghost, fullWidth = true,
        )
        ClButton("\u2190 Wrong email? Start over", onStartOver, variant = ClButtonVariant.Link, enabled = !done)
    }
}
