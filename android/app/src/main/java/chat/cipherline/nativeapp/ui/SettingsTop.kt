package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.PushPage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The top of Settings (profile-polish A1, owner 2026-11-16): you — avatar with presence, name and
 * tag, your status and custom status — as one row that opens the status sheet, and a "Scan QR code"
 * button beside it. Setting a status lives HERE now, not on the profile or in the profile editor.
 */
@Composable
fun SettingsYouBlock(onScan: () -> Unit) {
    var statusOpen by remember { mutableStateOf(false) }
    var tag by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        tag = withContext(Dispatchers.IO) { runCatching { Core.engine.myTag() }.getOrNull() }
        OwnStatus.refresh()
    }
    val st = OwnStatus.value ?: OwnStatus.cached()
    val name = tag?.substringBefore('#') ?: "You"
    val custom = StatusEmoji.plain(st.emoji, st.text) ?: if (StatusEmoji.personalId(st.emoji) != null) "My emoji status" else null
    val shape = RoundedCornerShape(16.dp)
    // member-card lane #3: no extra side inset — the block, the search field and the zone cards share the column's edges.
    Row(Modifier.fillMaxWidth().padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            Modifier.weight(1f).heightIn(min = 64.dp).clip(shape).background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape)
                .semantics(mergeDescendants = true) { role = Role.Button; contentDescription = "$name, ${statusTitle(st.status)}" + (custom?.let { ", $it" } ?: "") + ". Set your status" }
                .clickable { statusOpen = true }.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            ClAvatar(Core.me ?: "", name, 40.dp, status = presenceOfStatus(st.status), surface = Cl.Colors.surface)
            Column(Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ClText(name, Cl.Roles.rowTitle, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                    tag?.substringAfter('#', "")?.takeIf { it.isNotEmpty() }?.let { ClText("#$it", Cl.Roles.monoSm, ClTone.Tertiary, modifier = Modifier.padding(start = 4.dp)) }
                }
                if (custom != null || st.emoji != null) StatusLine(st.emoji, st.text, null, 16.dp) { ClText(it, Cl.Roles.rowSub, ClTone.Secondary, maxLines = 1) }
                else ClText(statusTitle(st.status) + " · Set a custom status", Cl.Roles.rowSub, ClTone.Tertiary, maxLines = 1)
            }
            ClIcon(ClIcons.ChevronRight, 16.dp, Cl.Colors.faint)
        }
        Box(
            Modifier.size(64.dp).clip(shape).background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape)
                .semantics { role = Role.Button; contentDescription = "Scan QR code" }.clickable(onClick = onScan),
            contentAlignment = Alignment.Center,
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                ClIcon(ClIcons.Scan, 22.dp, Cl.Colors.lume)
                ClText("Scan", Cl.Roles.caption, ClTone.Secondary)
            }
        }
    }
    if (statusOpen) StatusSheet { statusOpen = false }
}

/** = core `history_offer::RETIRED_XFER_CODE`: an older desktop's "Transfer data" QR is recognised only to say where history transfer lives now. */
internal const val RETIRED_XFER_CODE = "That transfer code is from an older version of Cipherline. To bring your history over, open Settings › Storage › Transfer from another device on this phone, with both devices on the same Wi‑Fi."

/** What a scanned code is for (desktop / this app's own QR formats, `cl-crypto/link.rs`). */
internal enum class ScanKind { NearApprove, SignInApprove, RetiredTransfer, NewDeviceInvite, Unknown }

internal fun classifyScan(text: String): ScanKind = classifyScan(text, chat.cipherline.nativeapp.near.Near.enabled)

/** Pure (unit-tested): `nearSignIn` = the proximity sign-in build flag. */
internal fun classifyScan(text: String, nearSignIn: Boolean): ScanKind {
    val t = text.trim()
    return when {
        nearSignIn && (t.startsWith("CLN1:") || t.startsWith("cipherline://near/1?")) -> ScanKind.NearApprove
        t.startsWith("cipherline://link/1?") -> ScanKind.SignInApprove
        // An older desktop's "Transfer data" code: the server-relayed history sync it started is retired (history moves by the LAN transfer).
        t.startsWith("cipherline://xfer/1?") -> ScanKind.RetiredTransfer
        t.startsWith("cipherline://invite/1?") -> ScanKind.NewDeviceInvite
        else -> ScanKind.Unknown
    }
}

/**
 * One scanner for every code a signed-in phone can act on (A1): a new device's sign-in code
 * (approve it — LinkScanScreen). An older desktop's retired "Transfer data" code points at Settings › Storage. A code
 * this phone can't use says what it is and where it belongs instead of failing silently. The
 * camera rationale and the DEV-only paste box are QrScanner's own.
 */
@Composable
fun ScanAnythingScreen(onBack: () -> Unit) {
    androidx.activity.compose.BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onBack)
    var routed by remember { mutableStateOf<Pair<ScanKind, String>?>(null) }
    var note by remember { mutableStateOf<String?>(null) }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val r = routed
    when (r?.first) {
        ScanKind.NearApprove -> { chat.cipherline.nativeapp.near.NearAddDevicePage(initial = r.second, onClose = onBack); return }
        ScanKind.SignInApprove -> { LinkScanScreen(onBack = onBack, initial = r.second); return }
        else -> {}
    }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Scan QR code", onBack = onBack)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            ClText("Point the camera at a Cipherline code: a friend’s profile code, or a new device’s sign-in code.", Cl.Roles.body, ClTone.Secondary)
            note?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            QrScanner(Modifier.fillMaxWidth()) { text ->
                // A friend's profile-share QR (…/ref/<CODE>): look them up and open their profile.
                val friendCode = if (classifyScan(text) == ScanKind.Unknown) FriendLink.codeOf(text) else null
                if (friendCode != null) { scope.launch { if (FriendLink.openProfile(friendCode)) { note = null; onBack() } else note = FriendLink.NO_MATCH }; return@QrScanner }
                when (val k = classifyScan(text)) {
                    ScanKind.SignInApprove, ScanKind.NearApprove -> { note = null; routed = k to text }
                    ScanKind.RetiredTransfer -> note = RETIRED_XFER_CODE
                    ScanKind.NewDeviceInvite -> note = "That code signs in a new phone, and this phone is already signed in. Scan it from the new phone’s sign-in screen instead (Sign in with a QR code → Scan a code from your computer)."
                    ScanKind.Unknown -> note = "That isn’t a Cipherline code this phone can use."
                }
            }
        }
    }
}

/** Opens the scanner from anywhere in Settings. */
@Composable
fun ScanAnythingPage(open: Boolean, onClose: () -> Unit) {
    PushPage(open, onBack = onClose) { ScanAnythingScreen(onBack = onClose) }
}
