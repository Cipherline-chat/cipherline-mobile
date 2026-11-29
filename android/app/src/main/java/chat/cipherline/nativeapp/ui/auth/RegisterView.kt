package chat.cipherline.nativeapp.ui.auth

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.autofill.ContentType
import androidx.compose.runtime.collectAsState
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClCheckbox
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.cl_ffi.AgeCheckFfi
import uniffi.cl_ffi.checkDateOfBirth
import uniffi.cl_ffi.passwordStrength
import uniffi.cl_ffi.under13Message

/** A pasted referral link or bare code → the code (8 hex, upper-case), or null. */
fun extractReferral(input: String): String? {
    val a = uniffi.cl_ffi.parseAttribution(input) ?: return null
    return a.code.takeIf { a.kind == "ref" }
}

/** A typo guard before the round trip (UT-N3: the server's raw "email must be an email" otherwise). */
fun looksLikeEmail(s: String): Boolean = Regex("^[^@\\s]+@[^@\\s]+\\.[^@\\s.]{2,}$").matches(s.trim())

@Composable
fun RegisterView(initialReferral: String?, onBack: () -> Unit, onVerify: (email: String, referral: String?) -> Unit, onCreated: () -> Unit = {}) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val focus = androidx.compose.ui.platform.LocalFocusManager.current
    var email by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var mm by remember { mutableStateOf("") }
    var dd by remember { mutableStateOf("") }
    var yy by remember { mutableStateOf("") }
    var tos by remember { mutableStateOf(false) }
    var referral by remember { mutableStateOf(initialReferral ?: "") }
    var referralOpen by remember { mutableStateOf(initialReferral != null) }
    // null = unchecked / checking, true = valid, false = invalid
    var referralValid by remember { mutableStateOf<Boolean?>(null) }
    var referralFailed by remember { mutableStateOf(false) }
    var referrer by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var turnstile by remember { mutableStateOf(false) }
    // A new account is always a different one: if this phone still holds another account's data, ask first.
    var switchAsk by remember { mutableStateOf(false) }
    var switchBusy by remember { mutableStateOf(false) }
    val invited by chat.cipherline.nativeapp.ui.onboarding.Attribution.changed.collectAsState()
    val carriedInvite = remember(invited) { chat.cipherline.nativeapp.ui.onboarding.Attribution.pendingInvite() != null }
    // A referral link that arrives while this form is open (deep link) fills it in.
    LaunchedEffect(invited) {
        val r = chat.cipherline.nativeapp.ui.onboarding.Attribution.pendingReferral()
        if (r != null && extractReferral(referral) != r) { referral = r; referralOpen = true }
    }

    val strength = remember(password, email) { passwordStrength(password, email.substringBefore('@')) }
    val iso = if (mm.isNotEmpty() && dd.isNotEmpty() && yy.length == 4) "$yy-${mm.padStart(2, '0')}-${dd.padStart(2, '0')}" else null
    val age = iso?.let { checkDateOfBirth(it) }
    val dobError = when {
        age == AgeCheckFfi.UNDER13 -> under13Message()
        age == AgeCheckFfi.INVALID -> "Enter a valid date of birth."
        else -> null
    }

    // Live referral check, debounced (desktop: resolve-referral). A valid code is carried across
    // restarts until signup uses it.
    LaunchedEffect(referral) {
        referralValid = null; referrer = null; referralFailed = false
        if (referral.isBlank()) return@LaunchedEffect
        val code = extractReferral(referral)
        if (code == null) { referralValid = false; return@LaunchedEffect }
        delay(450)
        try {
            val r = Core.engine.resolveReferral(code)
            referralValid = r.valid; referrer = r.referrer
            if (r.valid) chat.cipherline.nativeapp.ui.onboarding.Attribution.setReferral(code)
        } catch (_: Exception) { referralValid = null; referralFailed = true }
    }
    fun removeReferral() {
        chat.cipherline.nativeapp.ui.onboarding.Attribution.clearReferral()
        referral = ""; referralOpen = false; referralValid = null; referrer = null
    }

    fun start(token: String?) {
        val code = if (referral.isBlank()) null else extractReferral(referral)
        busy = true
        scope.launch {
            try {
                val sent = Core.engine.signUpStart(email.trim(), password, iso!!, token)
                onCreated()
                onVerify(sent, code)
            } catch (e: Exception) {
                val m = authMessage(e)
                // The server wants the human check: show it (when this build has a site key) and retry.
                if (token == null && Turnstile.demanded(m) && Turnstile.enabled) turnstile = true else error = m
            } finally { busy = false }
        }
    }
    fun submit() {
        // Desktop's order and copy.
        error = when {
            email.isBlank() || password.isEmpty() || confirm.isEmpty() || mm.isEmpty() || dd.isEmpty() || yy.isEmpty() -> "Please fill in all fields."
            !looksLikeEmail(email) -> "Enter a valid email address, like name@example.com."
            !tos -> "Please accept the Terms of Service to continue."
            password != confirm -> "Passwords do not match."
            referral.isNotBlank() && referralValid == false -> "That referral code isn\u2019t valid \u2014 remove it or fix it to continue."
            referral.isNotBlank() && referralValid == null -> "Still checking your referral code \u2014 wait a moment and try again."
            iso == null -> "Enter a valid date of birth."
            dobError != null -> dobError
            !strength.acceptable -> strength.message
            else -> null
        }
        if (error == null) {
            focus.clearFocus()
            if (runCatching { Core.engine.previousAccount() }.getOrNull() != null) switchAsk = true else start(null)
        }
    }
    if (switchAsk) AccountSwitchDialog(
        previousName = runCatching { Core.engine.previousAccount()?.username }.getOrNull(),
        busy = switchBusy,
        onCancel = { switchAsk = false },
        onConfirm = {
            switchBusy = true
            scope.launch {
                try { wipePreviousAccount(context); switchAsk = false; start(null) }
                catch (e: Exception) { switchAsk = false; error = authMessage(e) } finally { switchBusy = false }
            }
        },
    )

    AuthPage(
        "Create your account", "Your messages are end-to-end encrypted. Only you and your people can read them.",
        onBack = onBack, shake = error, step = 1 to 2,
        bottom = {
            AuthNote(error, error = true)
            ClButton("Create account", { submit() }, loading = busy, fullWidth = true)
        },
    ) {
        if (carriedInvite) chat.cipherline.nativeapp.ui.onboarding.InfoBanner("You were invited to a server. Once your account is ready, we\u2019ll ask if you\u2019d like to join.")
        ClInput(email, { email = it.trim(); error = null }, label = "Email", keyboard = KeyboardType.Email,
            imeAction = ImeAction.Next, autofill = ContentType.EmailAddress + ContentType.NewUsername)
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClInput(password, { password = it; error = null }, label = "Password", secure = true, imeAction = ImeAction.Next, autofill = ContentType.NewPassword)
            StrengthBar(strength.score.toInt(), empty = password.isEmpty())
        }
        ClInput(confirm, { confirm = it; error = null }, label = "Confirm password", secure = true, imeAction = ImeAction.Next, autofill = ContentType.NewPassword,
            error = if (confirm.isNotEmpty() && confirm != password) "Passwords do not match." else null)
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText("Date of birth", Cl.Roles.fieldLabel, if (dobError != null) ClTone.Careful else ClTone.Secondary)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClInput(mm, { mm = it.filter(Char::isDigit).take(2); error = null; if (mm.length == 2) focus.moveFocus(androidx.compose.ui.focus.FocusDirection.Next) }, Modifier.weight(1f), placeholder = "MM", keyboard = KeyboardType.Number, imeAction = ImeAction.Next, autofill = ContentType.BirthDateMonth)
                ClInput(dd, { dd = it.filter(Char::isDigit).take(2); error = null; if (dd.length == 2) focus.moveFocus(androidx.compose.ui.focus.FocusDirection.Next) }, Modifier.weight(1f), placeholder = "DD", keyboard = KeyboardType.Number, imeAction = ImeAction.Next, autofill = ContentType.BirthDateDay)
                ClInput(yy, { yy = it.filter(Char::isDigit).take(4); error = null }, Modifier.weight(1.5f), placeholder = "YYYY", keyboard = KeyboardType.Number, imeAction = ImeAction.Done, onImeAction = { focus.clearFocus() }, autofill = ContentType.BirthDateYear)
            }
            if (dobError != null) ClText(dobError, Cl.Roles.fieldNote, ClTone.Careful)
            else ClText("You must be 13 or older. We only use this to check your age; it is not stored.", Cl.Roles.fieldNote, ClTone.Tertiary)
        }

        if (!referralOpen) {
            ClButton("Have a referral code? +7 free days", { referralOpen = true }, variant = ClButtonVariant.Link, size = ButtonSm, icon = chat.cipherline.nativeapp.design.ClIcons.Pro)
        } else if (referralValid == true && referrer != null) {
            chat.cipherline.nativeapp.ui.onboarding.ReferralAppliedCard(referrer!!, onRemove = ::removeReferral, enabled = !busy)
        } else {
            ClInput(
                referral, { v ->
                    // A pasted landing-page link / deep link becomes its code.
                    val parsed = uniffi.cl_ffi.parseAttribution(v)
                    referral = if (parsed?.kind == "ref") parsed.code else v.uppercase(); error = null
                }, label = "Referral code",
                placeholder = "Referral code or link",
                capitalization = androidx.compose.ui.text.input.KeyboardCapitalization.Characters, imeAction = ImeAction.Done, onImeAction = { focus.clearFocus() },
                error = when { referralValid == false -> "That referral code isn\u2019t valid."; referralFailed -> "Couldn\u2019t check that code right now. Check your connection and try again."; else -> null },
                note = if (referralValid == true) "+7 free days applied!" else null,
            )
            ClButton("Remove referral code", ::removeReferral, variant = ClButtonVariant.Link, size = ButtonSm)
        }

        ClCheckbox(tos, { tos = it; error = null }, label = "I accept the Terms of Service and Privacy Policy")
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClButton("Terms", { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://cipherline.chat/terms"))) }, variant = ClButtonVariant.Ghost, size = ButtonSm)
            ClButton("Privacy Policy", { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://cipherline.chat/privacy"))) }, variant = ClButtonVariant.Ghost, size = ButtonSm)
        }
    }
    if (turnstile) TurnstileSheet(onToken = { t -> turnstile = false; start(t) }, onCancel = { turnstile = false; error = "Challenge verification failed. Please refresh and try again." })
}

private val ButtonSm = ClButtonSize.Sm
