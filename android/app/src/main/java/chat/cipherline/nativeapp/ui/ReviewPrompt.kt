package chat.cipherline.nativeapp.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.calls.CallManager
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.ui.onboarding.OnboardingGate
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import uniffi.cl_ffi.ReviewGatesFfi
import java.util.TimeZone

/**
 * "Enjoying Cipherline?": the rate-the-app ask. WHEN to ask lives in the Rust core (`cl_sync::review_prompt`, tested there: account age, open
 * days, the 20th message / a 2-minute call, the 120-day cooldown, stop after "Rate it"); this file supplies where the app is right now
 * ([gates]), calls the core after a good moment, and shows the dialog. No Play In-App Review library (Play Core is proprietary): "Rate it" just
 * opens the store listing. No "are you happy?" screening and no incentive, and no network call or telemetry: the counters stay on the phone.
 */
object ReviewPrompt {
    const val PACKAGE = "chat.cipherline.app"
    const val TITLE = "Enjoying Cipherline?"
    const val BODY = "A quick rating helps other people find a private place to chat."
    const val RATE = "Rate it"
    const val NOT_NOW = "Not now"
    /** What "Rate it" tries first (the Play app), then the web listing. */
    fun listingUris(pkg: String = PACKAGE): List<String> = listOf("market://details?id=$pkg", "https://play.google.com/store/apps/details?id=$pkg")

    /** The dialog is up. */
    val visible = MutableStateFlow(false)
    /** A crash-recovery / error dialog was shown in this process: no ask in the same session. */
    @Volatile var errorThisSession = false
        private set
    fun noteError() { errorThisSession = true }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** Where the app is right now. Unresolved onboarding counts as onboarding (the safe side). */
    fun gates(): ReviewGatesFfi = ReviewGatesFfi(
        onboarding = OnboardingGate.active.value || !OnboardingGate.resolved.value,
        locked = ScreenLock.isLocked(),
        inCall = CallManager.state.value !is CallManager.State.Idle,
        errorThisSession = errorThisSession,
    )

    private fun tzOffsetSecs(): Int = TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 1000

    /** The app is on screen: today counts as an open day. */
    fun noteOpen() {
        scope.launch { runCatching { if (Core.isOpen && Core.engine.isSignedIn()) Core.engine.reviewNoteOpen(tzOffsetSecs()) } }
    }

    /** A message was just sent from a conversation (the core already counted it). */
    fun afterMessage() {
        scope.launch {
            delay(1_200) // let the send settle on screen first
            runCatching { if (Core.engine.reviewCheckAfterMessage(false, gates())) visible.value = true }
        }
    }

    /** A call just ended. [normal]: the person hung up or the call was ended, not a drop, kick or failure. */
    fun afterCall(secs: Long, normal: Boolean) {
        if (!normal) return
        scope.launch {
            delay(1_500) // the call page is closing; gates are read AFTER this, so a call started right away blocks the ask
            runCatching { if (Core.engine.reviewCheckAfterCall(false, secs.coerceIn(0, Int.MAX_VALUE.toLong()).toUInt(), true, gates())) visible.value = true }
        }
    }

    /** "Rate it": never ask again, then open the listing (Play app first, the web page if there is none). */
    fun rate(context: Context) {
        visible.value = false
        scope.launch { runCatching { Core.engine.reviewMarkRated() } }
        for (u in listingUris()) {
            val ok = runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(u)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            if (ok.exceptionOrNull() !is ActivityNotFoundException && ok.isSuccess) return
        }
    }

    fun dismiss() { visible.value = false }
}

/** Over the app (below the lock): hosted next to the crash prompt in `AppRoot`. */
@Composable
fun ReviewPromptHost() {
    val show by ReviewPrompt.visible.collectAsState()
    if (!show) return
    val context = LocalContext.current
    androidx.compose.material3.AlertDialog(
        onDismissRequest = { ReviewPrompt.dismiss() },
        title = { ClText(ReviewPrompt.TITLE, Cl.Roles.title) },
        text = { ClText(ReviewPrompt.BODY, Cl.Roles.body, ClTone.Secondary) },
        confirmButton = { ClButton(ReviewPrompt.RATE, { ReviewPrompt.rate(context) }) },
        dismissButton = { ClButton(ReviewPrompt.NOT_NOW, { ReviewPrompt.dismiss() }, variant = ClButtonVariant.Ghost) },
        containerColor = Cl.Colors.deep, tonalElevation = 0.dp, shape = RoundedCornerShape(14.dp), modifier = Modifier.border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp)), // popup surface spec (member-card)
    )
}
