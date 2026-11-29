package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.EngineEventFfi

/** A DM's trust state, re-read whenever a warning is raised / retired or a verification happens. */
@Composable
private fun rememberTrustVersion(): Int {
    var v by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) {
        Core.events.collect { if (it is EngineEventFfi.OwnDataChanged && it.slot == "identity_warning") v++ }
    }
    return v
}

/**
 * Desktop's key-changed pill (`UnverifiedDeviceBanner`) and one-time "make sure it's really them"
 * hint, as a strip UNDER the thread header (never over the composer). DM-only (owner 2026-11-07):
 * for a group or channel this renders nothing and asks the core nothing.
 *
 * The roster is re-read when the thread opens and once a minute while it stays open, so a contact
 * who adds a device or re-keys mid-conversation is noticed. Tapping opens the verification page.
 */
@Composable
fun TrustStrip(conversation: ConversationFfi, name: String) {
    val peer = conversation.otherUserId
    if (conversation.kind != "dm" || peer == null) return
    val bump = rememberTrustVersion()
    var local by remember { mutableIntStateOf(0) }
    LaunchedEffect(conversation.id) {
        while (true) {
            runCatching { withContext(Dispatchers.IO) { Core.engine.identityWatch(conversation.id) } }
            local++
            delay(60_000)
        }
    }
    val warning = remember(bump, local, peer, name) { Core.engine.identityWarning(peer, name) }
    if (warning != null) {
        val tint = if (warning.severe) Cl.Colors.flash else Cl.Colors.glow
        val shape = RoundedCornerShape(12.dp)
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)
                .background(tint.copy(alpha = 0.12f), shape).border(1.dp, tint.copy(alpha = 0.45f), shape)
                .clickable { SafetyNav.open(peer, name) }
                .heightIn(min = 48.dp).padding(start = 12.dp, end = 8.dp, top = 8.dp, bottom = 8.dp)
                .semantics { contentDescription = "${warning.label}. Open verification for $name." },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ClIcon(ClIcons.Warning, 18.dp, tint)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                ClText(warning.label, Cl.Roles.rowTitle, if (warning.severe) ClTone.Careful else ClTone.Warm)
                ClText(warning.message, Cl.Roles.caption, ClTone.Secondary, maxLines = 6)
            }
            ClButton("Verify", { SafetyNav.open(peer, name) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
        return
    }
    // The one-time nudge. Done for good by either button, or by having been on screen long enough.
    val loaded = rememberIo(conversation.id, bump, local) { Core.engine.safetyHint(conversation.id, name, false) }
    var dismissed by remember(conversation.id, bump, local) { mutableStateOf(false) }
    val h = (if (dismissed) null else loaded) ?: return
    LaunchedEffect(conversation.id) { delay(4_000); Core.engine.markSafetyHintDone() }
    val shape = RoundedCornerShape(12.dp)
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp).background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClIcon(ClIcons.Shield, 16.dp, Cl.Colors.lume)
            ClText(h.title, Cl.Roles.rowTitle, modifier = Modifier.weight(1f))
        }
        ClText(h.body, Cl.Roles.caption, ClTone.Secondary)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClButton(h.primary, { Core.engine.markSafetyHintDone(); dismissed = true; SafetyNav.open(peer, name) }, size = ClButtonSize.Sm)
            ClButton(h.secondary, { Core.engine.markSafetyHintDone(); dismissed = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
    }
}

/** The header shield (desktop `TrustBadge`): the contact's trust level; tap opens verification. */
@Composable
fun TrustShield(conversation: ConversationFfi, name: String) {
    val peer = conversation.otherUserId
    if (conversation.kind != "dm" || peer == null) return
    val bump = rememberTrustVersion()
    val trust = remember(bump, peer, name) { Core.engine.contactTrust(peer, name) }
    val warning = remember(bump, peer, name) { Core.engine.identityWarning(peer, name) }
    val (icon, tint) = trustGlyph(trust.level, warning != null)
    ClIconButton(icon, { SafetyNav.open(peer, name) }, "${warning?.label ?: trust.label}. Verify $name.", tone = tint)
}
