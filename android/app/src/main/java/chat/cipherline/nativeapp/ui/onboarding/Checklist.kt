package chat.cipherline.nativeapp.ui.onboarding

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.widget.Toast
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClReveal
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import uniffi.cl_ffi.MyReferralFfi

/** Ask the app to open Settings at a pane (`Devices` = Security & devices). AppRoot consumes it. */
object SettingsNav {
    val pane = MutableStateFlow<String?>(null)
}

/**
 * "Finish setting up" (desktop OnboardingChecklist.tsx), at the top of Messages for a freshly
 * onboarded account. Desktop's "Turn on automatic backups" row is left out: the phone has no
 * backups yet (owner: no backup nudge on mobile). Two items: two-factor authentication, and
 * refer a friend (code, link, share, progress). It goes away by itself once 2FA is on (with a
 * celebration when a friend has also joined), or with ×.
 */
@Composable
fun FinishSettingUpCard() {
    val context = LocalContext.current
    // speed round: from the launch prefetch (memory) when it has it, else one worker read; never a core call in `remember {}` on the main thread.
    val seeded = remember { chat.cipherline.nativeapp.core.LaunchPrefetch.peekHome()?.checklist }
    var visible by remember { mutableStateOf(seeded ?: false) }
    LaunchedEffect(Unit) { if (seeded == null) visible = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.checklistVisible() }.getOrDefault(false) } }
    val onboarding by OnboardingGate.active.collectAsState()
    var twoFa by remember { mutableStateOf<Boolean?>(null) }
    var referral by remember { mutableStateOf<MyReferralFfi?>(null) }
    var refresh by remember { mutableIntStateOf(0) }
    var celebrating by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(visible, onboarding, refresh) {
        if (!visible || onboarding) return@LaunchedEffect
        twoFa = runCatching { Core.engine.totpEnabled() }.getOrNull()
        referral = runCatching { Core.engine.myReferral() }.getOrNull()
    }
    // Back from Settings (2FA may have been turned on): re-check.
    val pane by SettingsNav.pane.collectAsState()
    LaunchedEffect(pane) { if (pane == null) refresh++ }
    // Auto-dismiss once the required item is done; confetti when a friend joined too.
    LaunchedEffect(twoFa, referral) {
        if (!visible || twoFa != true) return@LaunchedEffect
        val all = (referral?.count ?: 0u) >= 1u
        if (all) celebrating = true
        runCatching { Core.engine.dismissChecklist() }
        delay(if (all) 3400 else 1400)
        visible = false
    }
    LaunchedEffect(copied) { if (copied != null) { delay(2000); copied = null } }
    if (onboarding) return

    ClReveal(visible) {
        Box(Modifier.padding(horizontal = 12.dp).padding(bottom = 10.dp)) {
            Column(
                Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(18.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(18.dp)).padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (celebrating) {
                    Column(Modifier.fillMaxWidth().padding(vertical = 16.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        ClText("You’re all set!", Cl.Roles.title)
                        ClText("Account secured, friends invited.", Cl.Roles.caption, ClTone.Tertiary)
                    }
                    return@Column
                }
                Row(verticalAlignment = Alignment.Top) {
                    Column(Modifier.weight(1f)) {
                        ClText("Finish setting up", Cl.Roles.rowTitleDisplay)
                        ClText("A few optional steps to keep your account safe.", Cl.Roles.caption, ClTone.Tertiary)
                    }
                    ClIconButton(ClIcons.Close, { runCatching { Core.engine.dismissChecklist() }; visible = false }, "Dismiss")
                }
                ChecklistRow(
                    ClIcons.ShieldCheck, "Add two-factor authentication",
                    if (twoFa == true) "2FA is on." else "Protect sign-in with an authenticator app.", done = twoFa == true,
                ) { SettingsNav.pane.value = "Devices" }
                val ref = referral
                val count = ref?.count?.toInt() ?: 0
                val max = ref?.maxReferrals?.toInt() ?: 5
                val days = count * (ref?.daysPerReferral?.toInt() ?: 7)
                Column(Modifier.fillMaxWidth().background(Cl.Colors.abyss, RoundedCornerShape(14.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp))) {
                    ChecklistRow(
                        ClIcons.Pro, "Refer a friend",
                        if (count >= max) "$max referrals done — +$days free trial days earned!" else "+7 free trial days for you and your friend. Up to $max friends.",
                        done = count >= 1, framed = false,
                    ) { SettingsNav.pane.value = "Billing" }
                    if (ref != null) Column(Modifier.padding(start = 12.dp, end = 12.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(
                            Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(10.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(10.dp)).padding(start = 12.dp, end = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            ClText(ref.code, Cl.Roles.monoStrong, ClTone.Accent, modifier = Modifier.weight(1f))
                            ClButton(if (copied == "code") "Copied!" else "Copy", {
                                copy(context, ref.code); copied = "code"; Toast.makeText(context, "Referral code copied!", Toast.LENGTH_SHORT).show()
                            }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, icon = if (copied == "code") ClIcons.Check else ClIcons.Copy)
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            ClButton(if (copied == "link") "Copied!" else "Copy link", {
                                copy(context, ref.url); copied = "link"; Nudges.noteInviteShared()
                                Toast.makeText(context, "Referral link copied!", Toast.LENGTH_SHORT).show()
                            }, modifier = Modifier.weight(1f), variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Link, fullWidth = true)
                            ClButton("Share", {
                                runCatching { context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, ref.url), "Share your link")) }
                                Nudges.noteInviteShared()
                            }, modifier = Modifier.weight(1f), variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Share, fullWidth = true)
                        }
                        Row {
                            ClText("$count/$max referrals", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.weight(1f))
                            if (days > 0) ClText("+$days free trial days earned", Cl.Roles.caption, ClTone.Ok)
                        }
                        val frac by animateFloatAsState((count.toFloat() / max).coerceIn(0f, 1f), tween(600), label = "ref")
                        Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(Cl.Colors.border)) {
                            Box(Modifier.fillMaxWidth(frac).height(4.dp).clip(CircleShape).background(Cl.Colors.lume))
                        }
                    }
                }
            }
            ConfettiBurst(if (celebrating) 1 else 0, originY = 0.3f)
        }
    }
}

private fun copy(context: android.content.Context, text: String) {
    context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(ClipData.newPlainText("Cipherline", text))
}

@Composable
private fun ChecklistRow(icon: ClIconData, title: String, sub: String, done: Boolean, framed: Boolean = true, onClick: () -> Unit) {
    val m = if (framed) Modifier.background(Cl.Colors.abyss, RoundedCornerShape(14.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp)) else Modifier
    Row(
        m.fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(14.dp)).clickable(enabled = !done, onClick = onClick)
            .semantics { role = Role.Button; stateDescription = if (done) "Done" else "To do" }
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            Modifier.size(34.dp).background(if (done) Cl.Colors.ok.copy(alpha = 0.14f) else Cl.Colors.surface, CircleShape).border(1.dp, if (done) Cl.Colors.ok.copy(alpha = 0.5f) else Cl.Colors.border, CircleShape),
            contentAlignment = Alignment.Center,
        ) { ClIcon(if (done) ClIcons.Check else icon, 16.dp, if (done) Cl.Colors.ok else Cl.Colors.lume) }
        Column(Modifier.weight(1f)) {
            ClText(title, Cl.Roles.bodyStrong)
            ClText(sub, Cl.Roles.caption, ClTone.Tertiary)
        }
        if (!done) ClIcon(ClIcons.ChevronRight, 16.dp, Cl.Colors.faint)
    }
}
