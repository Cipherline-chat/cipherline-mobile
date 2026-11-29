package chat.cipherline.nativeapp.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.CodeOutcomeFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.SafetyOverviewFfi

/** Open the safety-number page for someone (chat info, profile, the thread's shield and banner). */
object SafetyNav {
    data class Target(val userId: String, val name: String)
    val target = MutableStateFlow<Target?>(null)
    fun open(userId: String?, name: String) { if (!userId.isNullOrBlank()) target.value = Target(userId, name) }
}

private fun shortDevice(id: String) = "Device •••" + id.replace("-", "").takeLast(4)

/**
 * Desktop `SafetyVerificationModal` as a pushed page: your code to read out, "Quick verify" (their
 * code, one check verifies every device they have) and each of their devices' v2 safety number
 * (twelve groups, four rows of three) with "mark this device verified". A mismatch marks nothing.
 */
@Composable
fun SafetyNumberScreen(userId: String, name: String, onBack: () -> Unit) {
    BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onBack)
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current
    var version by remember { mutableIntStateOf(0) }
    var overview by remember(userId) { mutableStateOf<SafetyOverviewFfi?>(null) }
    var error by remember(userId) { mutableStateOf<String?>(null) }
    var typed by remember { mutableStateOf("") }
    var outcome by remember { mutableStateOf<CodeOutcomeFfi?>(null) }
    var checking by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf(false) }
    var busyDevice by remember { mutableStateOf<String?>(null) }
    var deviceError by remember { mutableStateOf<String?>(null) }
    var info by remember { mutableStateOf(false) }
    // Trust and warning re-read on every change (a verify, a warning raised or retired).
    val trust = remember(version, userId) { Core.engine.contactTrust(userId, name) }
    val warning = remember(version, userId) { Core.engine.identityWarning(userId, name) }

    LaunchedEffect(userId, version) {
        runCatching { withContext(Dispatchers.IO) { Core.engine.safetyOverview(userId) } }
            .onSuccess { overview = it; error = null }
            .onFailure { error = "Couldn’t load $name’s keys. Check your connection and try again." }
    }
    LaunchedEffect(Unit) {
        Core.events.collect { if (it is EngineEventFfi.OwnDataChanged && it.slot == "identity_warning") version++ }
    }

    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar(if (warning?.verdict == "key_changed") "Security alert" else "Verify identity", name, onBack = onBack)
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 12.dp).navigationBarsPadding(),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            // The status chip — the same vocabulary as the header shield.
            val (icon, tint) = trustGlyph(trust.level, warning != null)
            Row(Modifier.fillMaxWidth().card().padding(14.dp), verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClIcon(icon, 22.dp, tint)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    ClText(if (warning != null) warning.label else trust.label, Cl.Roles.rowTitle, if (warning != null) (if (warning.severe) ClTone.Careful else ClTone.Warm) else ClTone.Body)
                    if (warning != null) ClText(warning.message + (if (warning.severe) " " + warning.severeNote else ""), Cl.Roles.caption, ClTone.Secondary)
                    if (warning == null) ClText(trust.explanation, Cl.Roles.caption, ClTone.Secondary)
                }
            }
            if (warning != null) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (warning.verdict == "key_changed") ClButton("Acknowledge change", {
                        runCatching { Core.engine.resolveIdentityWarning(userId, "acknowledge") }; version++
                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, fullWidth = true)
                    ClButton("Dismiss this warning", {
                        runCatching { Core.engine.resolveIdentityWarning(userId, "dismiss") }; version++
                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, fullWidth = true)
                    ClText("Dismissing clears the alert without verifying $name. It returns if something changes.", Cl.Roles.caption, ClTone.Tertiary)
                }
            }

            ClText("Make sure it’s really $name on the other end", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            Row(Modifier.fillMaxWidth().clickableNoRipple { info = !info }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClIcon(ClIcons.Info, 14.dp, Cl.Colors.muted)
                ClText("What’s a verification code?", Cl.Roles.caption, ClTone.Accent)
            }
            if (info) ClText(
                "Everything you and $name send is locked with keys only your devices hold. If the code you have for $name matches the one they see for themselves, nobody is sitting in the middle. A code that arrives through the app could have been written by an attacker, so compare it somewhere else. It’s a one-time check, and you’ll be warned if their keys ever change.",
                Cl.Roles.caption, ClTone.Secondary,
            )

            val ov = overview
            when {
                ov == null && error == null -> ClText("Computing fingerprint…", Cl.Roles.body, ClTone.Tertiary)
                ov == null -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClText(error ?: "", Cl.Roles.body, ClTone.Careful)
                    ClButton("Try again", { error = null; version++ }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
                ov.devices.isEmpty() -> ClText("$name has no encryption keys on record yet, so there is nothing to verify. Wait until they have connected from a device.", Cl.Roles.body, ClTone.Secondary)
                else -> {
                    // Quick verify
                    Column(Modifier.fillMaxWidth().card().padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClText("Quick verify", Cl.Roles.rowTitle)
                        ClText("Get their code outside Cipherline: in person, or on a call. A code sent here could have been swapped on the way.", Cl.Roles.caption, ClTone.Secondary)
                        ClInput(typed, { typed = it; outcome = null }, label = "Paste $name’s code", placeholder = "XXXX XXXX XXXX XXXX …",
                            helper = "Their code covers ${ov.theirDeviceCount} device${if (ov.theirDeviceCount == 1u) "" else "s"}. Check that it came from their app.")
                        // Scan their code (the QR a contact shows under "Your code"): same check as typing it.
                        var scanning by remember { mutableStateOf(false) }
                        ClButton(if (scanning) "Close scanner" else "Scan $name’s code", { scanning = !scanning }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, fullWidth = true, icon = ClIcons.Scan)
                        if (scanning) QrScanner(Modifier.fillMaxWidth()) { text ->
                            val c = text.trim().removePrefix("cipherline://verify/1?c=").takeIf { it != text.trim() }
                            if (c == null) outcome = CodeOutcomeFfi.Malformed("That isn’t a Cipherline verification code.") else {
                                scanning = false; typed = java.net.URLDecoder.decode(c, "UTF-8")
                                scope.launch {
                                    checking = true
                                    outcome = runCatching { Core.engine.verifyTypedCode(userId, typed) }.getOrElse { CodeOutcomeFfi.Malformed("Couldn’t check. Try again.") }
                                    checking = false; version++
                                }
                            }
                        }
                        ClButton(if (checking) "Checking" else "Check", {
                            scope.launch {
                                checking = true
                                outcome = runCatching { Core.engine.verifyTypedCode(userId, typed) }.getOrElse { CodeOutcomeFfi.Malformed("Couldn’t check. Try again.") }
                                checking = false; version++
                            }
                        }, size = ClButtonSize.Sm, enabled = typed.isNotBlank(), loading = checking, fullWidth = true)
                        when (val o = outcome) {
                            is CodeOutcomeFfi.Match -> Msg(ClIcons.Check, Cl.Colors.ok, "Match — all ${ov.theirDeviceCount} device${if (ov.theirDeviceCount == 1u) "" else "s"} verified.")
                            is CodeOutcomeFfi.Mismatch -> Msg(ClIcons.Warning, Cl.Colors.flash, "These do not match. The keys this app was given for $name are not the keys that code was made from. Nothing was marked verified. Reach them another way before sending anything sensitive.")
                            is CodeOutcomeFfi.Malformed -> ClText(o.reason, Cl.Roles.caption, ClTone.Careful)
                            null -> {}
                        }
                    }

                    // Your code
                    Column(Modifier.fillMaxWidth().card().padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClText("Your code, so $name can check you too", Cl.Roles.rowTitle)
                        val code = ov.myCode
                        // Ghost-device interlock (desktop docs/ghost-device.md): the code commits to a device SET, so it
                        // is withheld while any device on this account has not been confirmed as yours.
                        var own by remember { mutableStateOf<uniffi.cl_ffi.OwnDeviceReportFfi?>(null) }
                        var ownTick by remember { mutableIntStateOf(0) }
                        LaunchedEffect(ownTick) {
                            runCatching { withContext(Dispatchers.IO) { Core.engine.ownDeviceCheck() } }.onSuccess { own = it }
                            Core.events.collect { if (it is EngineEventFfi.OwnDataChanged && it.slot == "device_trust") ownTick++ }
                        }
                        val gate = own
                        if (code == null) ClText("Unavailable — could not read your own device keys.", Cl.Roles.caption, ClTone.Tertiary)
                        else if (gate != null && !gate.codeMayBeShown) {
                            when (gate.verdict) {
                                "self_key_mismatch" -> ClText("Your code is withheld. The server is publishing a key for this device that this device does not hold. Anyone comparing codes with you would be checking the wrong key. Don’t share your code, and don’t send anything sensitive until this is resolved.", Cl.Roles.caption, ClTone.Careful)
                                "self_missing" -> ClText("This device’s key isn’t published yet, so your code would not include it. Try again in a moment.", Cl.Roles.caption, ClTone.Tertiary)
                                else -> {
                                    ClText("Your code is withheld until you confirm ${if (gate.alerts.size == 1) "this device" else "these ${gate.alerts.size.coerceAtLeast(1)} devices"}. " +
                                        (if (gate.verdict == "own_key_changed") "A device on your account is now presenting a different key. " else "A device you have not confirmed is on your account, and it receives your messages. ") +
                                        "If it isn’t yours, someone may be reading your messages.", Cl.Roles.caption, ClTone.Careful)
                                    gate.alerts.forEach { a ->
                                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                            ClText(a.deviceName ?: shortDevice(a.deviceId), Cl.Roles.bodySm, modifier = Modifier.weight(1f), maxLines = 1)
                                            ClButton("Not mine", { scope.launch { runCatching { Core.engine.ownDeviceReject(a.deviceId) }; ownTick++ } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                                            ClButton("This is mine", { runCatching { Core.engine.ownDeviceConfirm(a.deviceId) }; ownTick++ }, size = ClButtonSize.Sm)
                                        }
                                    }
                                }
                            }
                        }
                        else {
                            ClText(code, Cl.Roles.monoStrong, ClTone.Accent)
                            ClText("Your code covers ${ov.myDeviceCount} device${if (ov.myDeviceCount == 1u) "" else "s"}. If that is not every device you use, don’t share it.", Cl.Roles.caption, ClTone.Tertiary)
                            var showQr by remember { mutableStateOf(false) }
                            ClButton(if (showQr) "Hide QR" else "Show my code as a QR", { showQr = !showQr }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, fullWidth = true, icon = ClIcons.Scan)
                            if (showQr) Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                QrCodeImage("cipherline://verify/1?c=" + java.net.URLEncoder.encode(code, "UTF-8"), 220.dp)
                                ClText("$name scans this in their Quick verify. Show it in person — never send a picture of it.", Cl.Roles.caption, ClTone.Tertiary)
                            }
                            ClButton(if (copied) "Copied" else "Copy my code", { clipboard.setText(AnnotatedString(code)); copied = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm,
                                icon = if (copied) ClIcons.Check else ClIcons.Copy, fullWidth = true)
                            // ui-3 #6: desktop's "Send my code to <name>" — the convenience path. It posts the same
                            // `safety_number` message desktop sends ({type, user_id, code, device_count}, core
                            // `share_safety_code`), so either app checks it against its own key fetch. Only in a
                            // 1:1 DM that exists (desktop hides it outside a DM rather than send somewhere ambiguous).
                            val dmId = remember(userId, version) { Core.engine.conversations().firstOrNull { it.kind == "dm" && !it.isSelf && it.otherUserId == userId }?.id }
                            if (dmId != null) {
                                var send by remember(dmId) { mutableStateOf("idle") }
                                ClButton(if (send == "sent") "Sent to $name" else "Send my code to $name", {
                                    scope.launch {
                                        send = "sending"
                                        send = if (runCatching { withContext(Dispatchers.IO) { Core.engine.shareSafetyCode(dmId) } }.isSuccess) "sent" else "error"
                                    }
                                }, size = ClButtonSize.Sm, fullWidth = true, loading = send == "sending", enabled = send != "sent" && send != "sending",
                                    icon = if (send == "sent") ClIcons.Check else ClIcons.Send)
                                if (send == "error") ClText("Could not send. Check your connection and try again.", Cl.Roles.caption, ClTone.Careful)
                                ClText("Safe to send, but it can’t replace comparing outside Cipherline.", Cl.Roles.caption, ClTone.Tertiary)
                            }
                        }
                    }

                    // Per-device numbers
                    ClText("Safety numbers", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
                    ClText("Compare these with the ones $name sees for you. Safety number v2 · 12 groups of five. If $name’s app shows only 6 groups, it is out of date and the numbers will not match.", Cl.Roles.caption, ClTone.Secondary)
                    ov.devices.forEach { d ->
                        Column(Modifier.fillMaxWidth().card().padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                ClText(shortDevice(d.deviceId), Cl.Roles.rowTitle, modifier = Modifier.weight(1f))
                                when {
                                    d.keyChanged -> ClText("Key changed", Cl.Roles.caption, ClTone.Careful)
                                    d.verified -> Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                                        ClIcon(ClIcons.Check, 13.dp, Cl.Colors.ok); ClText("Verified", Cl.Roles.caption, ClTone.Ok)
                                    }
                                    else -> ClText("Not verified", Cl.Roles.caption, ClTone.Secondary)
                                }
                            }
                            val n = d.number
                            if (n == null) ClText("This device’s key can’t be used for a number.", Cl.Roles.caption, ClTone.Tertiary)
                            else n.split(" ").chunked(3).forEach { row ->
                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                    row.forEach { g -> ClText(g, Cl.Roles.monoStrong) }
                                }
                            }
                            if (d.keyChanged) ClText("This device’s identity key changed since you last verified it. This could mean they reinstalled — or that someone is intercepting your messages.", Cl.Roles.caption, ClTone.Careful)
                            if (!d.verified && !d.keyChanged && n != null) {
                                ClButton("These numbers match — mark verified", {
                                    scope.launch {
                                        busyDevice = d.deviceId; deviceError = null
                                        runCatching { Core.engine.markDeviceVerified(userId, d.deviceId, d.pubB64) }.onFailure { deviceError = it.message ?: "Couldn’t mark it verified." }
                                        busyDevice = null; version++
                                    }
                                }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost, loading = busyDevice == d.deviceId, fullWidth = true)
                            }
                        }
                    }
                    deviceError?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
                }
            }
            Spacer(Modifier.height(24.dp))
        }
    }
}

@Composable
private fun Msg(icon: chat.cipherline.nativeapp.design.ClIconData, tint: androidx.compose.ui.graphics.Color, text: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
        ClIcon(icon, 14.dp, tint, modifier = Modifier.padding(top = 2.dp))
        ClText(text, Cl.Roles.caption, ClTone.Secondary)
    }
}

private fun Modifier.card(): Modifier {
    val shape = RoundedCornerShape(14.dp)
    return this.background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape)
}

private fun Modifier.clickableNoRipple(onClick: () -> Unit): Modifier = this.then(
    Modifier.clickable(interactionSource = null, indication = null, onClick = onClick),
)

/** The shield vocabulary shared by the header shield and the status chip. */
fun trustGlyph(level: String, warning: Boolean): Pair<chat.cipherline.nativeapp.design.ClIconData, androidx.compose.ui.graphics.Color> = when {
    warning -> ClIcons.ShieldAlert to Cl.Colors.flash
    level == "verified" -> ClIcons.Verified to Cl.Colors.ok
    level == "partially_verified" -> ClIcons.Shield to Cl.Colors.glow
    else -> ClIcons.ShieldQuestion to Cl.Colors.muted
}
