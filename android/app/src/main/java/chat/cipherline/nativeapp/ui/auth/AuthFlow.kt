package chat.cipherline.nativeapp.ui.auth

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.ui.Modifier
import androidx.compose.animation.togetherWith
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue

private sealed interface AuthStep {
    data object Login : AuthStep
    data object Register : AuthStep
    data class Verify(val email: String, val referral: String?) : AuthStep
    data object Forgot : AuthStep
    data class ResetCode(val email: String) : AuthStep
    data class ResetTwoFactor(val email: String, val token: String) : AuthStep
    data class NewPassword(val token: String) : AuthStep
}

/**
 * Everything shown while signed out: sign-in (+2FA), registration + email verification, and the
 * forgot-password chain. `notice` = why the last session ended. System back steps back.
 */
@Composable
fun AuthFlow(notice: String?, onQr: (() -> Unit)? = null, startAtRegister: Boolean = false, onSignedIn: () -> Unit) {
    // A referral carried in from a link opens the sign-up form straight away (desktop AuthScreen).
    var step by remember { mutableStateOf<AuthStep>(if (startAtRegister || notice == null && chat.cipherline.nativeapp.ui.onboarding.Attribution.pendingReferral() != null) AuthStep.Register else AuthStep.Login) }
    var loginInfo by remember { mutableStateOf(notice) }
    var forgotEmail by remember { mutableStateOf("") }
    var confetti by remember { mutableIntStateOf(0) }
    // A referral link that arrives while the sign-in screen is up moves to sign-up.
    val attr by chat.cipherline.nativeapp.ui.onboarding.Attribution.changed.collectAsState()
    LaunchedEffect(attr) {
        if (attr > 0 && step == AuthStep.Login && chat.cipherline.nativeapp.ui.onboarding.Attribution.pendingReferral() != null) step = AuthStep.Register
    }
    val reduce = chat.cipherline.nativeapp.design.LocalReduceMotion.current
    Box(Modifier.fillMaxSize()) {
    // Desktop's view switch: the next card slides in over the same deep field (none under Reduce Motion).
    androidx.compose.animation.AnimatedContent(
        step,
        transitionSpec = {
            if (reduce) androidx.compose.animation.ContentTransform(androidx.compose.animation.fadeIn(androidx.compose.animation.core.tween(0)), androidx.compose.animation.fadeOut(androidx.compose.animation.core.tween(0)))
            else (androidx.compose.animation.fadeIn(androidx.compose.animation.core.tween(260)) + androidx.compose.animation.slideInVertically(androidx.compose.animation.core.tween(300)) { it / 14 }) togetherWith
                androidx.compose.animation.fadeOut(androidx.compose.animation.core.tween(160))
        },
        label = "auth",
    ) { st ->
    when (val s = st) {
        AuthStep.Login -> SignInView(
            notice = loginInfo,
            onRegister = { loginInfo = null; step = AuthStep.Register },
            onForgot = { loginInfo = null; step = AuthStep.Forgot },
            onVerifyEmail = { step = AuthStep.Verify(it, null) },
            onSignedIn = onSignedIn,
            onQr = onQr,
        )
        AuthStep.Register -> RegisterView(
            initialReferral = chat.cipherline.nativeapp.ui.onboarding.Attribution.pendingReferral(),
            onBack = { step = AuthStep.Login },
            onVerify = { email, ref -> step = AuthStep.Verify(email, ref) },
            // Account created — celebrate (desktop authConfetti; nothing under Reduce Motion).
            onCreated = { confetti++ },
        )
        is AuthStep.Verify -> VerifyEmailView(s.email, s.referral, onStartOver = { step = AuthStep.Register }, onDone = onSignedIn)
        AuthStep.Forgot -> ForgotView(forgotEmail, onBack = { step = AuthStep.Login }, onSent = { forgotEmail = it; step = AuthStep.ResetCode(it) })
        is AuthStep.ResetCode -> ResetCodeView(s.email, onBack = { step = AuthStep.Forgot }, onVerified = { token, twoFa ->
            step = if (twoFa) AuthStep.ResetTwoFactor(s.email, token) else AuthStep.NewPassword(token)
        })
        is AuthStep.ResetTwoFactor -> ResetTwoFactorView(s.token, onBack = { step = AuthStep.Forgot }, onVerified = { step = AuthStep.NewPassword(it) })
        is AuthStep.NewPassword -> NewPasswordView(s.token, onBack = { step = AuthStep.Forgot }, onDone = {
            loginInfo = "Password reset. Please sign in with your new password."; step = AuthStep.Login
        })
    }
    }
    chat.cipherline.nativeapp.ui.onboarding.ConfettiBurst(confetti)
    }
}

/** Why a session ended, in desktop's words — null for a deliberate sign-out (nothing to explain). */
fun sessionEndedNotice(reason: String?): String? = when {
    reason == null || reason == "Signed out." -> null
    reason == "Your account was deleted." || reason == "This device was signed out." -> reason
    else -> "Your session has ended. Please sign in again."
}
