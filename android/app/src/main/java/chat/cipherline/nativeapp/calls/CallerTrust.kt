package chat.cipherline.nativeapp.calls

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone

/**
 * Desktop's incoming-call trust badge (`callerTrust` + `TrustBadge`): how far you have verified
 * this caller's keys, from the safety-number state in the core. 1:1 calls only (desktop shows
 * none on a group call). Plain "Not verified" is the common case and stays calm.
 */
@Composable
fun CallerTrustBadge(callerUserId: String, name: String) {
    val t = remember(callerUserId, name) { Core.engine.contactTrust(callerUserId, name) }
    val (icon, tint) = when (t.level) {
        "verified" -> ClIcons.Verified to Cl.Colors.ok
        "partially_verified" -> ClIcons.ShieldQuestion to Cl.Colors.glow
        else -> ClIcons.ShieldQuestion to Cl.Colors.muted
    }
    Column(Modifier.padding(top = 10.dp, start = 12.dp, end = 12.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClIcon(icon, 17.dp, tint)
            ClText(t.label, Cl.Roles.bodyStrong, color = tint)
        }
        ClText(t.explanation, Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center)
    }
}
