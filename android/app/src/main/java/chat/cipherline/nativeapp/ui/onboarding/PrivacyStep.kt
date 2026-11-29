package chat.cipherline.nativeapp.ui.onboarding

import android.app.Activity
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClEase
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.ui.PinDisableSheet
import chat.cipherline.nativeapp.ui.Bio
import chat.cipherline.nativeapp.ui.BiometricOfferPlan
import chat.cipherline.nativeapp.ui.BiometricOfferSheet
import chat.cipherline.nativeapp.ui.PinSetupSheet
import chat.cipherline.nativeapp.ui.SCREEN_CAPTURE_KEY
import chat.cipherline.nativeapp.ui.ScreenLock
import chat.cipherline.nativeapp.ui.Smartphone
import chat.cipherline.nativeapp.ui.applyScreenCaptureProtection
import kotlinx.coroutines.launch

/**
 * Step 2: Privacy (desktop steps/PrivacyStep.tsx). Every row is a REAL setting, written the
 * moment it is pressed through the same paths Settings → Privacy & Safety uses. Desktop's "Share
 * what you're playing" is a desktop-only feature (game detection), so the phone shows the two
 * friend-visible settings it has. The illustration changes ONLY when one of those is pressed.
 */
@Composable
fun PrivacyStep(onNext: () -> Unit, onBack: (() -> Unit)?) {
    val scope = rememberCoroutineScope()
    val activity = LocalContext.current as? Activity
    var receipts by remember { mutableStateOf(Core.engine.pref("read_receipts")) }
    var mobile by remember { mutableStateOf(Core.engine.pref("show_mobile_presence")) }
    var capture by remember { mutableStateOf(runCatching { Core.engine.setting(SCREEN_CAPTURE_KEY) == "true" }.getOrDefault(false)) }
    val lock = ScreenLock.current()
    // Was a PIN already on before this step? Then it is changed in Settings, not here.
    val lockedBefore = remember { lock.enabled }
    var pinSheet by remember { mutableStateOf<String?>(null) }
    var pinError by remember { mutableStateOf<String?>(null) }
    // A PIN was set in THIS step: after its sheet has closed, offer fingerprint / face (only when usable + enrolled + not already on).
    var bioPending by remember { mutableStateOf(false) }
    val ctx = LocalContext.current

    fun setPref(key: String, v: Boolean) { scope.launch { runCatching { Core.engine.setPref(key, v) } } }

    StepPage(
        eyebrow = "Privacy",
        title = "Only you and your people can read it.",
        lede = "Your keys were made on this phone, and they never leave it. Our servers pass along sealed messages they can’t open. What’s left is what you choose to show.",
        onBack = onBack,
        onNext = onNext,
        error = pinError,
        header = { PrivacySculpture(receipts, mobile) },
    ) {
        ObCard("What friends can see") {
            PvRow(ClIcons.Check, "Send read receipts", "Friends see when you’ve read their messages. Turn it off and you won’t see theirs either.", receipts) { receipts = it; setPref("read_receipts", it) }
            PvRow(Smartphone, "Show when you’re on mobile", "A small phone instead of the dot, when your phone is the only place you’re online.", mobile) { mobile = it; setPref("show_mobile_presence", it) }
        }
        ObCard("Lock it down") {
            PvRow(ClIcons.Hide, "Hide from screenshots & recordings", null, capture) {
                capture = it
                runCatching { Core.engine.setSetting(SCREEN_CAPTURE_KEY, it.toString()) }
                applyScreenCaptureProtection(activity, it)
            }
            val pinOn = ScreenLock.current().enabled
            PvRow(
                ClIcons.Lock, "Unlock Cipherline with a PIN",
                when {
                    pinOn && lockedBefore -> "On. Change it in Settings → Privacy & Safety."
                    pinOn -> "${ScreenLock.current().pinLength}-digit PIN set. It never leaves this phone."
                    else -> null
                },
                pinOn, enabled = !(pinOn && lockedBefore),
            ) { on -> pinError = null; pinSheet = if (on) "setup" else "disable" }
        }
        Foot("You’ll find the rest in Settings → Privacy & Safety.")
    }
    when (pinSheet) {
        "setup" -> PinSetupSheet(onClose = { pinSheet = null }, onSet = { bioPending = BiometricOfferPlan.shouldOffer(true, Bio.capability(ctx), ScreenLock.current().biometric) })
        "disable" -> PinDisableSheet(onClose = { pinSheet = null })
        else -> if (bioPending) BiometricOfferSheet(onClose = { bioPending = false })
    }
}

@Composable
private fun PvRow(icon: ClIconData, title: String, desc: String?, on: Boolean, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.size(32.dp).background((if (on) Cl.Colors.lume else Cl.Colors.faint).copy(alpha = if (on) 0.14f else 0.08f), RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) {
            ClIcon(icon, 16.dp, if (on) Cl.Colors.lume else Cl.Colors.faint)
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText(title, Cl.Roles.rowTitle)
            if (desc != null) ClText(desc, Cl.Roles.caption, ClTone.Tertiary)
        }
        ClToggle(on, onChange, label = null, enabled = enabled)
    }
}

/** The key sculpture ([KeySculpture]: dots, depth, the phone's tilt) and its legend (wraps on narrow / large-text screens). */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun PrivacySculpture(receipts: Boolean, mobile: Boolean) {
    Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth().semantics {
        contentDescription = "Your keys stay on this phone. Read receipts ${if (receipts) "shared" else "just you"}. On mobile ${if (mobile) "shared" else "just you"}."
    }) {
        KeySculpture(receipts, mobile)
        androidx.compose.foundation.layout.FlowRow(
            horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterHorizontally),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Tag(Cl.Colors.glow, "Your keys · this phone only")
            Tag(Cl.Colors.lume, "Lit: friends can see it")
        }
    }
}

@Composable
private fun Tag(c: Color, t: String) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
        Box(Modifier.size(7.dp).background(c, RoundedCornerShape(4.dp)))
        ClText(t, Cl.Roles.caption, ClTone.Tertiary)
    }
}
