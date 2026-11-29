package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.launch
import uniffi.cl_ffi.MessageFfi
import uniffi.cl_ffi.SafetyVerdictFfi

/**
 * Desktop SafetyNumberEmbed. The verdict is computed from this device's own fetch of the
 * SENDER's keys; a match is not a verification — only "I compared this elsewhere" is.
 */
@Composable
fun SafetyCard(m: MessageFfi, conversationId: String, senderName: String) {
    val card = m.safety ?: run { ClText("This safety code couldn’t be shown.", Cl.Roles.body, ClTone.Tertiary); return }
    val scope = rememberCoroutineScope()
    var verdict by remember(m.id) { mutableStateOf<SafetyVerdictFfi?>(null) }
    var checking by remember { mutableStateOf(false) }
    var attested by remember { mutableStateOf(false) }
    var share by remember { mutableStateOf("") }
    val shape = RoundedCornerShape(14.dp)
    Column(Modifier.widthIn(max = 360.dp).fillMaxWidth().background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        ClText("Safety code", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
        ClText(if (m.isMine) "You shared your safety code" else "Compare safety codes", Cl.Roles.rowTitle)
        ClText(card.codeFormatted, Cl.Roles.monoStrong, ClTone.Accent)
        ClText(
            if (m.isMine) "Your identity fingerprint" + (card.deviceCount?.takeIf { it > 0u }?.let { " across $it device${if (it == 1u) "" else "s"}" } ?: "") + ". They can check it against what their app shows for you, then share theirs back."
            else "$senderName shared their safety code so you can compare. " + if (verdict == null) "Check theirs, then share yours so they can check you too." else "Share yours so they can check you too.",
            Cl.Roles.caption, ClTone.Secondary,
        )
        if (!m.isMine) {
            when (val v = verdict) {
                null -> ClButton(if (checking) "Checking" else "Check", {
                    scope.launch { checking = true; verdict = Core.engine.checkSafetyCode(m.authorUserId, card.userId, card.code); checking = false }
                }, size = ClButtonSize.Sm, loading = checking, modifier = Modifier.fillMaxWidth())
                is SafetyVerdictFfi.Match -> Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Line(ClIcons.Check, Cl.Colors.ok, "This code matches. The keys this device holds for $senderName are the keys they say are theirs.")
                    if (v.verified || attested) Line(ClIcons.Shield, Cl.Colors.ok, if (attested) "Marked verified. $senderName's devices are now pinned." else "Already verified. You confirmed these keys with $senderName out of band, and they have not changed since.")
                    else {
                        ClText("A matching code proves these two views agree — it cannot prove the code reached you untampered, because it travelled over Cipherline. Only confirm below if you also have it from $senderName somewhere else: in person, or a call you recognise their voice on.", Cl.Roles.caption, ClTone.Secondary)
                        ClButton("I compared this elsewhere", {
                            scope.launch { runCatching { Core.engine.attestSafetyCode(m.authorUserId ?: "", card.code) }.onSuccess { attested = true } }
                        }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, modifier = Modifier.fillMaxWidth())
                    }
                }
                is SafetyVerdictFfi.Mismatch -> Line(ClIcons.Warning, Cl.Colors.flash, "This code does not match. The keys this device holds for $senderName are not the keys this message commits to. That can mean they added or removed a device since sending — or that someone is intercepting your messages. Nothing has been marked verified. Reach them another way before sending anything sensitive.")
                is SafetyVerdictFfi.SenderMismatch -> Line(ClIcons.Warning, Cl.Colors.flash, "This code names a different account than the one that sent it. Nothing was compared. A genuine client never does this.")
                is SafetyVerdictFfi.Malformed -> ClText(v.reason, Cl.Roles.caption, ClTone.Secondary)
                is SafetyVerdictFfi.Unavailable -> ClText(v.reason, Cl.Roles.caption, ClTone.Secondary)
            }
            when (share) {
                "sent" -> Line(ClIcons.Check, Cl.Colors.muted, "You shared yours, so $senderName can check it too.")
                else -> {
                    ClButton("Share mine back", {
                        scope.launch { share = "sending"; share = if (runCatching { Core.engine.shareSafetyCode(conversationId) }.isSuccess) "sent" else "failed" }
                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Send, loading = share == "sending", modifier = Modifier.fillMaxWidth())
                    if (share == "failed") ClText("Could not send. Check your connection and try again.", Cl.Roles.caption, ClTone.Careful)
                }
            }
        }
    }
}

@Composable
private fun Line(icon: chat.cipherline.nativeapp.design.ClIconData, tint: androidx.compose.ui.graphics.Color, text: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
        ClIcon(icon, 14.dp, tint, modifier = Modifier.padding(top = 2.dp))
        ClText(text, Cl.Roles.caption, ClTone.Secondary)
    }
}
