package chat.cipherline.nativeapp.ui.auth

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.Composable
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClIcons
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.autofill.ContentType
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClCheckbox
import chat.cipherline.nativeapp.design.ClInput
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.cl_ffi.passwordStrength

/** Step 0: the email. Always answers "if that email is on file…" (the server never says). */
@Composable
fun ForgotView(initialEmail: String, onBack: () -> Unit, onSent: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    var email by remember { mutableStateOf(initialEmail) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    fun send() {
                if (email.isBlank()) { error = "Enter your email."; return }
                busy = true
                scope.launch {
                    try { Core.engine.forgotPassword(email.trim(), null); onSent(email.trim().lowercase()) }
                    catch (e: Exception) { error = authMessage(e) }
                    finally { busy = false }
                }
    }
    AuthPage("Reset password", "Enter your email and we’ll send a 6-digit reset code.", onBack = onBack, shake = error, step = 1 to 3, icon = ClIcons.Key) {
        ClInput(email, { email = it; error = null }, label = "Email", keyboard = KeyboardType.Email, error = error, imeAction = ImeAction.Send, onImeAction = { send() }, autofill = ContentType.EmailAddress)
        ClButton(
            "Send reset code",
            { send() },
            loading = busy, fullWidth = true,
        )
    }
}

/** Step 1: the emailed code — desktop's code slots, pasted from the clipboard automatically. */
@Composable
fun ResetCodeView(email: String, onBack: () -> Unit, onVerified: (token: String, requires2fa: Boolean) -> Unit) {
    val scope = rememberCoroutineScope()
    var code by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var flash by remember { mutableStateOf(false) }
    var info by remember { mutableStateOf<String?>("If that email is on file, a reset code has been sent.") }
    val cooldown = rememberCountdown(60)

    fun submit(c: String = code) {
        if (busy) return
        if (c.length < 6) { error = "Enter the 6-digit code from your email."; return }
        busy = true; error = null; info = null
        scope.launch {
            try {
                val r = Core.engine.verifyResetCode(email, c)
                onVerified(r.resetToken, r.requiresTwoFactor)
            } catch (e: Exception) {
                error = authMessage(e); flash = true; delay(1000); code = ""; flash = false
            } finally { busy = false }
        }
    }

    AuthPage("Check your email", "Enter the 6-digit code we sent to $email.", onBack = onBack, shake = error, step = 2 to 3, icon = ClIcons.Send) {
        AuthNote(info)
        AuthNote(error, error = true)
        CodeSlots(code, { code = it; error = null }, { submit(it) }, enabled = !busy, error = flash)
        ClButton(if (busy) "Checking\u2026" else "Continue", { submit() }, enabled = code.length == 6, loading = busy, fullWidth = true)
        ClButton(
            if (cooldown.seconds > 0) "Resend in ${cooldown.seconds}s" else "Resend code",
            {
                scope.launch {
                    try { Core.engine.forgotPassword(email, null); info = "Code re-sent. Check your inbox."; error = null; cooldown.restart(60) }
                    catch (e: Exception) { error = authMessage(e) }
                }
            },
            enabled = cooldown.seconds == 0, variant = ClButtonVariant.Ghost, fullWidth = true,
        )
    }
}

/**
 * Step 1.5 (authenticator accounts only): authenticator code (slots, clipboard paste) or a backup
 * code. The server's reset token is single-use: after a wrong code it is spent, so the page
 * offers "Start over" instead of a dead Continue.
 */
@Composable
fun ResetTwoFactorView(token: String, onBack: () -> Unit, onVerified: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    var code by remember { mutableStateOf("") }
    var backup by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var flash by remember { mutableStateOf(false) }
    var spent by remember { mutableStateOf(false) }
    fun submit(c: String = code) {
        if (busy || spent) return
        val ready = if (backup) c.trim().length >= 6 else c.length == 6
        if (!ready) { error = if (backup) "Enter your backup code." else "Enter the 6-digit code from your authenticator app."; return }
        busy = true; error = null
        scope.launch {
            try { onVerified(Core.engine.verifyResetTwoFactor(token, c, backup)) }
            catch (e: Exception) {
                error = authMessage(e); flash = true; spent = true
                delay(1000); flash = false
            }
            finally { busy = false }
        }
    }
    ClipboardCodeWatch(backup && !busy && !spent, ::backupCode) { c -> code = c; submit(c) }
    AuthPage("Two-factor verification", if (backup) "Enter one of your backup codes." else "Enter the 6-digit code from your authenticator app.", onBack = onBack, shake = error, step = 3 to 3, icon = ClIcons.ShieldCheck) {
        AuthNote(error, error = true)
        if (spent) {
            ClText("For your safety this reset link works once. Start over to get a new code.", chat.cipherline.nativeapp.design.Cl.Roles.bodySm, ClTone.Secondary)
            ClButton("Start over", onBack, fullWidth = true)
            return@AuthPage
        }
        if (backup) ClInput(
            code, { v -> code = v.filter { it.isLetterOrDigit() || it == '-' }.take(19); error = null },
            label = "Backup code", keyboard = KeyboardType.Ascii, imeAction = ImeAction.Done, onImeAction = { submit() },
            capitalization = androidx.compose.ui.text.input.KeyboardCapitalization.None, autoCorrect = false,
        ) else CodeSlots(code, { code = it; error = null }, { submit(it) }, enabled = !busy, error = flash)
        ClButton(if (busy) "Checking\u2026" else "Continue", { submit() }, loading = busy, fullWidth = true, enabled = if (backup) code.length >= 6 else code.length == 6)
        ClButton(if (backup) "Use my authenticator code" else "Use a backup code", { backup = !backup; code = ""; error = null }, variant = ClButtonVariant.Link)
    }
}

/** Step 2: the new password. */
@Composable
fun NewPasswordView(token: String, onBack: () -> Unit, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    var pw by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var others by remember { mutableStateOf(true) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val strength = remember(pw) { passwordStrength(pw, "") }
    AuthPage("New password", "Choose a strong password you don\u2019t use anywhere else.", onBack = onBack, shake = error, icon = ClIcons.Lock) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClInput(pw, { pw = it; error = null }, label = "New password", secure = true, imeAction = ImeAction.Next, autofill = ContentType.NewPassword)
            StrengthBar(strength.score.toInt(), empty = pw.isEmpty())
        }
        ClInput(confirm, { confirm = it; error = null }, label = "Confirm new password", secure = true, imeAction = ImeAction.Done, autofill = ContentType.NewPassword,
            error = if (confirm.isNotEmpty() && confirm != pw) "Passwords do not match." else null)
        ClCheckbox(others, { others = it }, label = "Sign out all my other devices")
        AuthNote(error, error = true)
        ClButton(
            "Reset password",
            {
                error = when {
                    pw.length < 8 -> "New password is too short."
                    !strength.acceptable -> "New password is too weak."
                    pw != confirm -> "Passwords do not match."
                    else -> null
                }
                if (error == null) {
                    busy = true
                    scope.launch {
                        try { Core.engine.resetPassword(token, pw, others); onDone() }
                        catch (e: Exception) { error = authMessage(e) }
                        finally { busy = false }
                    }
                }
            },
            loading = busy, fullWidth = true,
        )
    }
}
