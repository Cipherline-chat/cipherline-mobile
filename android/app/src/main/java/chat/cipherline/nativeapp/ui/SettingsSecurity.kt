package chat.cipherline.nativeapp.ui

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdChip
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone
import kotlinx.coroutines.launch
import org.json.JSONObject
import uniffi.cl_ffi.DeviceFfi

// Desktop `settings/panes/DevicesPane.tsx`: Account security (Change password, the
// TotpSettingsCard) then Your devices, Sign out everywhere else, Something look wrong?.
// The dialogs follow ChangePasswordModal / TotpSetupModal / TotpSettingsCard step for step.

@Composable
internal fun SecurityDevicesPane() {
    val scope = rememberCoroutineScope()
    var devices by remember { mutableStateOf<List<DeviceFfi>?>(null) }
    var failed by remember { mutableStateOf(false) }
    var totp by remember { mutableStateOf<JSONObject?>(null) }
    var confirmRemove by remember { mutableStateOf<DeviceFfi?>(null) }
    var confirmOthers by remember { mutableStateOf(false) }
    var dialog by remember { mutableStateOf<String?>(null) }
    var note by remember { mutableStateOf<String?>(null) }
    // Desktop DevicesPane: new devices waiting to join are listed apart from the approved ones, with
    // Review / Deny, so a request is never lost after its banner was hidden.
    var pendingDevices by remember { mutableStateOf<List<uniffi.cl_ffi.PendingDeviceFfi>>(emptyList()) }
    var reviewing by remember { mutableStateOf<uniffi.cl_ffi.PendingDeviceFfi?>(null) }
    var denying by remember { mutableStateOf<String?>(null) }
    fun loadPending() { scope.launch { runCatching { kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.pendingDevices() } }.onSuccess { pendingDevices = it } } }
    // Desktop continuity (GET /devices/presence, seeded on open and on every reconnect, never polled): "active now" / "connected" / "seen X ago".
    var presence by remember { mutableStateOf<Map<String, Pair<Boolean, Boolean>>>(emptyMap()) }
    fun loadPresence() { scope.launch { runCatching { apiObj("GET", "/devices/presence") }.onSuccess { o ->
        val arr = o.optJSONArray("devices"); val m = HashMap<String, Pair<Boolean, Boolean>>()
        if (arr != null) for (i in 0 until arr.length()) arr.optJSONObject(i)?.let { d -> m[d.optString("device_id")] = d.optBoolean("connected") to d.optBoolean("attentive") }
        presence = m
    } } }
    fun load() { loadPresence(); loadPending(); scope.launch { runCatching { Core.engine.devices() }.onSuccess { devices = it; failed = false }.onFailure { failed = true } } }
    LaunchedEffect(Unit) {
        Core.events.collect { if ((it is uniffi.cl_ffi.EngineEventFfi.OwnDataChanged && it.slot == "device_trust") || (it is uniffi.cl_ffi.EngineEventFfi.Connection && it.state == "Open")) load() }
    }
    fun loadTotp() { scope.launch { runCatching { apiObj("GET", "/auth/2fa/totp/status") }.onSuccess { totp = it } } }
    LaunchedEffect(Unit) { load(); loadTotp() }
    // Proximity sign-in flag only: another surface (the set-up prompt, a recovery alert) asked for one of this pane's dialogs.
    if (chat.cipherline.nativeapp.near.Near.enabled) {
        val ask by chat.cipherline.nativeapp.near.NearNav.securityDialog.collectAsState()
        LaunchedEffect(ask) { ask?.let { dialog = it; chat.cipherline.nativeapp.near.NearNav.securityDialog.value = null } }
    }

    SdCard("Account security") {
        SdRow("Change password", info = "Changing it signs you out on every other device.", icon = ClIcons.Key, first = true, control = {
            ClButton("Change", { dialog = "password" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        val on = totp?.optBoolean("enabled") == true
        SdRow(
            "Authenticator app",
            icon = ClIcons.ShieldCheck, tone = if (on) SdTone.Lume else SdTone.Dim,
            badge = if (on) ({ SdChip("On", SdTone.Lume) }) else null,
            control = {
                if (totp == null) ClText("…", Cl.Roles.caption, ClTone.Tertiary)
                else if (on) ClButton("Disable", { dialog = "disable" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                else ClButton("Set up", { dialog = "setup" }, size = ClButtonSize.Sm)
            },
        )
        if (on) {
            val left = totp?.optInt("backup_codes_remaining") ?: 0
            SdRow("Backup codes", value = "$left left", icon = ClIcons.Backup, control = {
                ClButton("Regenerate", { dialog = "regen" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            })
        }
        chat.cipherline.nativeapp.near.PasskeyRows()   // flag NEAR_SIGNIN only (returns at once otherwise): spec G-settings
    }

    SdCard("Your devices", info = "Each device holds its own keys. Removing one signs it out at once and deletes messages still queued for it.") {
        pendingDevices.forEachIndexed { i, d ->
            val phone = d.platform.lowercase().let { "android" in it || "ios" in it || "mobile" in it }
            SdRow(
                d.deviceName.ifBlank { "Unknown device" },
                value = platformLabel(d.platform) + " · " + (if (d.resetDueAt != null) "asked to reset your devices" else d.expiresAt?.let { pendingExpiry(it) } ?: "pending"),
                icon = if (phone) Smartphone else ClIcons.Screen, tone = SdTone.Lume, first = i == 0, stacked = true,
                badge = { SdChip("Waiting for approval", SdTone.Lume) },
                control = {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClButton("Review", { reviewing = d }, size = ClButtonSize.Sm)
                        ClButton(if (denying == d.deviceId) "Denying…" else "Deny", {
                            denying = d.deviceId
                            scope.launch { runCatching { kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.denyPendingDevice(d.deviceId) } }; denying = null; load() }
                        }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = denying == null)
                    }
                },
            )
        }
        when {
            failed -> SdRow("Failed to load devices.", first = true, control = { ClButton("Retry", ::load, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) })
            devices == null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary)
            devices!!.isEmpty() -> ClText("No devices found.", Cl.Roles.caption, ClTone.Tertiary)
            else -> devices!!.sortedByDescending { it.current }.forEachIndexed { i, d ->
                val phone = d.platform.lowercase().let { "android" in it || "ios" in it || "mobile" in it }
                SdRow(
                    d.deviceName.ifBlank { "Unknown device" },
                    value = listOfNotNull(platformLabel(d.platform), if (d.current) "online now" else presence[d.deviceId].let { p -> if (p?.second == true) "active now" else if (p?.first == true) "connected" else lastActive(d)?.let { "Last active $it" } }).joinToString(" · "),
                    icon = if (phone) Smartphone else ClIcons.Screen, tone = if (d.current) SdTone.Lume else SdTone.Dim, first = i == 0,
                    badge = if (d.current) ({ SdChip("This device", SdTone.Lume) }) else null,
                    control = if (d.current) null else ({ ClButton("Remove", { confirmRemove = d }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) }),
                )
            }
        }
    }
    if (chat.cipherline.nativeapp.near.Near.enabled) SdCard {
        SdRow(chat.cipherline.nativeapp.near.S.bTitle, icon = ClIcons.Scan, first = true, control = {
            ClButton(chat.cipherline.nativeapp.near.S.bRowBtn, { chat.cipherline.nativeapp.near.NearNav.addInitial = null; chat.cipherline.nativeapp.near.NearNav.add.value = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
    } else SdCard("Link a device") {
        SdRow("Scan a sign-in code", icon = ClIcons.Scan, first = true, control = {
            ClButton("Scan", { LinkNav.scan.value = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        SdRow("Show a code for a new device", icon = ClIcons.Share, control = {
            ClButton("Show", { LinkNav.invite.value = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
    }
    SdCard {
        SdRow("Sign out everywhere else", info = "Every other device on your account is signed out at once. This phone stays signed in.", icon = ClIcons.SignOut, tone = SdTone.Warm, first = true, stacked = true, control = {
            ClButton("Sign out others", { confirmOthers = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        SdRow("Refresh device list", icon = ClIcons.Refresh, tone = SdTone.Dim, control = {
            ClButton("Refresh", ::load, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
    }
    note?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary) }

    reviewing?.let { d -> ApproveSheet(d, onDone = { reviewing = null; load() }) }
    confirmRemove?.let { d ->
        ConfirmDialog("Remove this device?", "It will be signed out immediately and any pending messages for it will be deleted.", "Remove device",
            onConfirm = { confirmRemove = null; scope.launch { runCatching { Core.engine.revokeDevice(d.deviceId) }.onFailure { note = it.say("Failed to revoke device.") }; load() } },
            onDismiss = { confirmRemove = null }, obscuredGuard = true)
    }
    if (confirmOthers) ConfirmDialog("Sign out every other device?", "Every other device on your account is signed out. This device stays signed in.", "Sign out others",
        onConfirm = {
            confirmOthers = false
            scope.launch {
                runCatching { Core.engine.revokeOtherDevices() }
                    .onSuccess { n -> note = "Signed out $n other device${if (n == 1u) "" else "s"}." }
                    .onFailure { note = it.say("Failed to sign out other devices.") }
                load()
            }
        }, onDismiss = { confirmOthers = false }, obscuredGuard = true)
    when (dialog) {
        "password" -> ChangePasswordDialog(totpEnabled = totp?.optBoolean("enabled") == true) { done -> dialog = null; if (done) { note = "Password changed. Signed out of all other sessions."; load() } }
        "setup" -> TotpSetupDialog { dialog = null; loadTotp(); if (chat.cipherline.nativeapp.near.Near.enabled) scope.launch { chat.cipherline.nativeapp.near.Passkeys.refresh() } }
        "disable" -> EmailStepDialog(
            "Disable authenticator", "After disabling, sign-in codes will be sent to your email instead.",
            requestPath = "/auth/2fa/totp/request-disable-code", confirm = "Disable", danger = true,
            submit = { code -> apiObj("POST", "/auth/2fa/totp/disable", JSONObject().put("email_code", code)); null },
        ) { dialog = null; loadTotp() }
        "regen" -> EmailStepDialog(
            "Regenerate backup codes", "Your existing backup codes will be permanently revoked and replaced with 10 new ones.",
            requestPath = "/auth/2fa/totp/request-regen-code", confirm = "Regenerate",
            submit = { code -> apiObj("POST", "/auth/2fa/totp/regenerate-backup-codes", JSONObject().put("email_code", code)).optJSONArray("backup_codes")?.let { a -> (0 until a.length()).map { a.getString(it) } } ?: emptyList() },
        ) { dialog = null; loadTotp() }
    }
}

/** Lucide `smartphone` (desktop DevicesPane's phone glyph); local so the generated icon set stays untouched. */
internal val Smartphone = chat.cipherline.nativeapp.design.ClIconData(listOf(
    chat.cipherline.nativeapp.design.ClIconPath("M7 2L17 2C18.105 2 19 2.895 19 4L19 20C19 21.105 18.105 22 17 22L7 22C5.895 22 5 21.105 5 20L5 4C5 2.895 5.895 2 7 2Z", false, true),
    chat.cipherline.nativeapp.design.ClIconPath("M12 18L12.01 18", false, true),
))

internal fun lastActive(d: DeviceFfi): String? = (d.lastActiveOn ?: d.lastSeenAt)?.take(10)

@Composable
internal fun SettingsDialog(onDismiss: () -> Unit, content: @Composable () -> Unit) {
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(
            Modifier.padding(20.dp).fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape)
                .verticalScroll(rememberScrollState()).padding(Cl.Spacing.modalCard.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) { content() }
    }
}

/** Backup codes, with Copy and the "I've saved…" acknowledgement desktop requires before Done. */
@Composable
private fun BackupCodes(codes: List<String>, title: String, body: String, onDone: () -> Unit) {
    val ctxCopy = androidx.compose.ui.platform.LocalContext.current
    var copied by remember { mutableStateOf(false) }
    var ack by remember { mutableStateOf(false) }
    ClText(title, Cl.Roles.modalTitle)
    ClText(body, Cl.Roles.body, ClTone.Secondary)
    Column(Modifier.fillMaxWidth().background(Cl.Colors.abyss, RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(12.dp)).padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        codes.forEach { ClText(it, Cl.Roles.monoStrong) }
    }
    ClButton(if (copied) "Copied" else "Copy codes", { SensitiveClip.copy(ctxCopy, "Backup codes", codes.joinToString("\n")); copied = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Copy)
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        ClToggle(ack, { ack = it })
        ClText("I've saved my new backup codes somewhere safe.", Cl.Roles.bodySm, modifier = Modifier.weight(1f))
    }
    ClButton("Done", onDone, enabled = ack, fullWidth = true)
}

/** TotpSettingsCard's disable / regenerate dialogs: an emailed 6-digit code, then the action. */
@Composable
private fun EmailStepDialog(title: String, body: String, requestPath: String, confirm: String, danger: Boolean = false, submit: suspend (String) -> List<String>?, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    var sent by remember { mutableStateOf(false) }
    var code by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var codes by remember { mutableStateOf<List<String>?>(null) }
    LaunchedEffect(Unit) { runCatching { apiObj("POST", requestPath) }.onSuccess { sent = true }.onFailure { error = it.say("Could not send verification code.") } }
    SettingsDialog(onDone) {
        val c = codes
        if (c != null) { BackupCodes(c, "New backup codes", "Your old codes are now invalid. Save these somewhere safe.", onDone); return@SettingsDialog }
        ClText(title, Cl.Roles.modalTitle)
        ClText(body, Cl.Roles.body, ClTone.Secondary)
        ClText(if (sent) "A 6-digit code was sent to your email. Enter it to continue." else "Sending a verification code to your email…", Cl.Roles.bodySm, ClTone.Tertiary)
        ClInput(code, { code = it.filter(Char::isDigit).take(6); error = null }, placeholder = "6-digit code", keyboard = KeyboardType.Number)
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClButton("Cancel", onDone, variant = ClButtonVariant.Ghost)
            ClButton(confirm, {
                scope.launch {
                    busy = true
                    runCatching { submit(code) }.onSuccess { r -> if (r == null) onDone() else codes = r }.onFailure { error = it.say("Invalid or expired code. Request a new one."); code = "" }
                    busy = false
                }
            }, variant = if (danger) ClButtonVariant.Danger else ClButtonVariant.Primary, enabled = code.length == 6 && !busy, loading = busy)
        }
    }
}

/** TotpSetupModal: email code → QR + secret → authenticator code → backup codes. */
@Composable
private fun TotpSetupDialog(onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    val ctxCopy2 = androidx.compose.ui.platform.LocalContext.current
    var step by remember { mutableStateOf("email") }
    var sent by remember { mutableStateOf(false) }
    var code by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var secret by remember { mutableStateOf("") }
    var qr by remember { mutableStateOf<android.graphics.Bitmap?>(null) }
    var setupToken by remember { mutableStateOf("") }
    var codes by remember { mutableStateOf<List<String>>(emptyList()) }
    LaunchedEffect(Unit) { runCatching { apiObj("POST", "/auth/2fa/totp/request-setup-code") }.onSuccess { sent = true }.onFailure { error = it.say("Could not send verification code.") } }
    SettingsDialog(onDone) {
        when (step) {
            "email" -> {
                ClText("Set up an authenticator", Cl.Roles.modalTitle)
                ClText(if (sent) "We sent a 6-digit code to your email. Enter it to continue." else "Sending a verification code to your email…", Cl.Roles.body, ClTone.Secondary)
                ClInput(code, { code = it.filter(Char::isDigit).take(6); error = null }, placeholder = "6-digit code", keyboard = KeyboardType.Number)
                error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClButton("Cancel", onDone, variant = ClButtonVariant.Ghost)
                    ClButton("Continue", {
                        scope.launch {
                            busy = true
                            runCatching { apiObj("POST", "/auth/2fa/totp/setup", JSONObject().put("email_code", code)) }
                                .onSuccess { r ->
                                    secret = r.optString("secret_b32"); setupToken = r.optString("setup_token")
                                    qr = r.optString("qr_data_url").substringAfter(",", "").takeIf { it.isNotEmpty() }?.let { b -> runCatching { Base64.decode(b, Base64.DEFAULT).let { chat.cipherline.nativeapp.core.ImageGuard.decode(it, 2048) } }.getOrNull() }
                                    code = ""; step = "setup"
                                }
                                .onFailure { error = it.say("Verification code was incorrect or expired. Request a new one and try again."); code = "" }
                            busy = false
                        }
                    }, enabled = code.length == 6 && !busy, loading = busy)
                }
            }
            "setup" -> {
                ClText("Scan this code", Cl.Roles.modalTitle)
                ClText("Open your authenticator app and scan the code, or enter the key by hand. Then type the 6-digit code it shows.", Cl.Roles.body, ClTone.Secondary)
                qr?.let { Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { Image(it.asImageBitmap(), "Authenticator QR code", Modifier.size(200.dp).background(androidx.compose.ui.graphics.Color.White, RoundedCornerShape(12.dp)).padding(8.dp)) } }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClText(secret.chunked(4).joinToString(" "), Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.weight(1f))
                    ClButton("Copy", { SensitiveClip.copy(ctxCopy2, "Authenticator key", secret) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Copy)
                }
                ClInput(code, { code = it.filter(Char::isDigit).take(6); error = null }, placeholder = "Code from your app", keyboard = KeyboardType.Number)
                error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClButton("Cancel", onDone, variant = ClButtonVariant.Ghost)
                    ClButton("Turn on", {
                        scope.launch {
                            busy = true
                            runCatching { apiObj("POST", "/auth/2fa/totp/enable", JSONObject().put("secret_b32", secret).put("code", code).put("setup_token", setupToken)) }
                                .onSuccess { r -> codes = r.optJSONArray("backup_codes")?.let { a -> (0 until a.length()).map { a.getString(it) } } ?: emptyList(); step = "codes" }
                                .onFailure {
                                    val m = it.say("")
                                    error = if (m.contains("session expired", true) || m.contains("start over", true)) "Setup session expired. Close and reopen this dialog to start over."
                                    else m.ifEmpty { "Authenticator code didn't match. Try the latest code from your app." }
                                    code = ""
                                }
                            busy = false
                        }
                    }, enabled = code.length == 6 && !busy, loading = busy)
                }
            }
            else -> BackupCodes(codes, "Save your backup codes", "If you lose your phone, each of these signs you in once. They are shown only now.", onDone)
        }
    }
}

/** ChangePasswordModal: verify (authenticator / backup code / email) → current + new password. */
@Composable
private fun ChangePasswordDialog(totpEnabled: Boolean, onDone: (Boolean) -> Unit) {
    val scope = rememberCoroutineScope()
    var mode by remember { mutableStateOf(if (totpEnabled) "totp" else "email") }
    var emailSent by remember { mutableStateOf(false) }
    var code by remember { mutableStateOf("") }
    var token by remember { mutableStateOf<String?>(null) }
    var current by remember { mutableStateOf("") }
    var next by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var logoutOthers by remember { mutableStateOf(true) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    fun sendEmail() { scope.launch { runCatching { apiObj("POST", "/auth/request-password-change-code") }.onSuccess { emailSent = true }.onFailure { error = it.say("Could not send verification code.") } } }
    LaunchedEffect(mode) { if (mode == "email" && !emailSent) sendEmail() }
    SettingsDialog({ onDone(false) }) {
        ClText("Change password", Cl.Roles.modalTitle)
        val t = token
        if (t == null) {
            ClText(when (mode) {
                "totp" -> "Enter the 6-digit code from your authenticator app."
                "backup" -> "Enter one of your backup codes."
                else -> if (emailSent) "We sent a 6-digit code to your email." else "Sending a verification code to your email…"
            }, Cl.Roles.body, ClTone.Secondary)
            ClInput(code, { code = if (mode == "backup") it.take(24) else it.filter(Char::isDigit).take(6); error = null },
                placeholder = if (mode == "backup") "abcd-efgh-ijkl-mnop" else "6-digit code", keyboard = if (mode == "backup") KeyboardType.Text else KeyboardType.Number)
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            if (totpEnabled) Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                listOf("totp" to "Authenticator", "backup" to "Backup code", "email" to "Email").filter { it.first != mode }.forEach { (m, l) ->
                    ClButton("Use $l", { mode = m; code = ""; error = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
            }
            val ready = if (mode == "backup") code.trim().length >= 6 else code.length == 6
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", { onDone(false) }, variant = ClButtonVariant.Ghost)
                ClButton("Continue", {
                    scope.launch {
                        busy = true
                        val body = JSONObject().put(when (mode) { "totp" -> "totp_code"; "backup" -> "backup_code"; else -> "email_code" }, code.trim())
                        runCatching { apiObj("POST", "/auth/verify-change-code", body).getString("change_token") }
                            .onSuccess { token = it }.onFailure { error = it.say("That code is invalid or expired."); code = "" }
                        busy = false
                    }
                }, enabled = ready && !busy, loading = busy)
            }
        } else {
            ClText("Identity verified. Choose a strong new password.", Cl.Roles.body, ClTone.Secondary)
            ClInput(current, { current = it; error = null }, label = "Current password", secure = true)
            ClInput(next, { next = it; error = null }, label = "New password", secure = true, helper = "At least 8 characters. A long phrase beats symbols.")
            ClInput(confirm, { confirm = it; error = null }, label = "Confirm new password", secure = true, error = if (confirm.isNotEmpty() && confirm != next) "Passwords do not match" else null)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClToggle(logoutOthers, { logoutOthers = it })
                ClText("Sign out all other devices", Cl.Roles.bodySm, modifier = Modifier.weight(1f))
            }
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", { onDone(false) }, variant = ClButtonVariant.Ghost)
                ClButton("Change password", {
                    scope.launch {
                        busy = true
                        runCatching { Core.engine.changePassword(t, current, next, logoutOthers) }
                            .onSuccess { onDone(true) }
                            .onFailure {
                                val m = it.say("Failed to change password.")
                                if (Regex("token.*invalid|expired|verify.*identity", RegexOption.IGNORE_CASE).containsMatchIn(m)) { token = null; code = "" }
                                error = m
                            }
                        busy = false
                    }
                }, enabled = current.isNotEmpty() && next.length >= 8 && next == confirm && !busy, loading = busy)
            }
        }
    }
}

/** Desktop DangerPane's dialog: password, then the authenticator code or an emailed code. */
@Composable
internal fun DeleteAccountDialog(onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var password by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var totp by remember { mutableStateOf<Boolean?>(null) }
    var codeSent by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) { totp = runCatching { Core.engine.totpEnabled() }.getOrDefault(false) }
    SettingsDialog(onDismiss) {
        ClText("Delete account", Cl.Roles.modalTitle)
        ClText("This permanently erases your account. It can't be undone.", Cl.Roles.body, ClTone.Secondary)
        ClInput(password, { password = it; error = null }, label = "Confirm it's you", placeholder = "Your current password", secure = true)
        when (totp) {
            true -> ClInput(code, { code = it; error = null }, placeholder = "Authenticator code", keyboard = KeyboardType.Number)
            false -> if (!codeSent) ClButton("Email me a code", {
                scope.launch { runCatching { Core.engine.sendDeletionCode() }.onSuccess { codeSent = true }.onFailure { error = it.say("Failed to send code.") } }
            }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) else ClInput(code, { code = it; error = null }, placeholder = "Code from your email", keyboard = KeyboardType.Number)
            null -> {}
        }
        if (totp == false && !codeSent) ClText("Request a code to continue", Cl.Roles.caption, ClTone.Tertiary)
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        val can = !busy && password.isNotEmpty() && totp != null && !(totp == true && code.isBlank()) && !(totp == false && (!codeSent || code.isBlank()))
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost)
            ClButton("Delete forever", {
                scope.launch {
                    busy = true
                    runCatching { Core.engine.deleteAccount(password, code.takeIf { totp == true }, code.takeIf { totp == false }) }
                        .onFailure { error = it.say("Deletion failed. Please try again.") }
                    busy = false
                }
            }, variant = ClButtonVariant.Danger, enabled = can, loading = busy)
        }
    }
}

/** The API's raw platform id ("android", "ios", "win32") as people say it (UT-N: "android" read lowercase). */
internal fun platformLabel(p: String): String = when (p.lowercase()) {
    "android" -> "Android"; "ios" -> "iOS"; "win32", "windows" -> "Windows"; "darwin", "mac", "macos" -> "macOS"; "linux" -> "Linux"; "web" -> "Web"
    else -> p
}

/** "expires in 4 min" for a pending request (desktop `formatCountdown`). */
private fun pendingExpiry(iso: String): String {
    val left = runCatching { java.time.Duration.between(java.time.Instant.now(), java.time.Instant.parse(iso)).seconds }.getOrNull() ?: return "pending"
    if (left <= 0) return "expired"
    return "expires in " + if (left < 90) "${left}s" else if (left < 3600) "${left / 60} min" else "${left / 3600} h"
}
