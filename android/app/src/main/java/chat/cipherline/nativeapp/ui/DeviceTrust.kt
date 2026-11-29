package chat.cipherline.nativeapp.ui

import androidx.lifecycle.repeatOnLifecycle
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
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
import chat.cipherline.nativeapp.design.PushPage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.OwnAlertFfi
import uniffi.cl_ffi.OwnDeviceReportFfi
import uniffi.cl_ffi.PendingDeviceFfi
import uniffi.cl_ffi.StaleDeviceFfi

private fun label(name: String?, platform: String?, id: String) =
    if (!name.isNullOrBlank()) (if (!platform.isNullOrBlank()) "$name ($platform)" else name) else "Device •••" + id.replace("-", "").takeLast(4)

private fun ago(ms: Long): String {
    val s = ((System.currentTimeMillis() - ms) / 1000).coerceAtLeast(0)
    if (s < 90) return "just now"
    val m = s / 60
    if (m < 90) return "$m minutes ago"
    val h = m / 60
    return if (h < 36) "$h hours ago" else "${h / 24} days ago"
}

/**
 * Everything the account-device lane puts over the signed-in app: the QR pages opened from Settings,
 * the own-device alarm ("a device you never confirmed receives every message"), the one-time device
 * review, pending-approval and reset banners, and the stale-device dialog.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DeviceTrustHost() {
    val scope = rememberCoroutineScope()
    val scan by LinkNav.scan.collectAsState()
    val invite by LinkNav.invite.collectAsState()
    var report by remember { mutableStateOf<OwnDeviceReportFfi?>(null) }
    var pending by remember { mutableStateOf<List<PendingDeviceFfi>>(emptyList()) }
    var stale by remember { mutableStateOf<List<StaleDeviceFfi>>(emptyList()) }
    var hidden by remember { mutableStateOf(false) }
    var review by remember { mutableStateOf<PendingDeviceFfi?>(null) }
    var version by remember { mutableIntStateOf(0) }
    // `device:linked` (desktop: the "New device linked" warning toast): who vouched for it and what the
    // new device CALLED itself ("reported as" — self-asserted). Shown until dismissed.
    var linked by remember { mutableStateOf<List<Pair<String, String>>>(emptyList()) }

    // `device:approval_pending` / `reset_requested` / `approval_resolved` / `linked` arrive as a re-read trigger on this slot,
    // so a request shows (and a resolved one goes) at once instead of on the next 60 s tick.
    LaunchedEffect(Unit) {
        Core.events.collect {
            if (it is EngineEventFfi.OwnDataChanged && it.slot == "device_trust") version++
            if (it is EngineEventFfi.Live && it.name == "device:linked") runCatching {
                val j = org.json.JSONObject(it.dataJson)
                linked = (linked + (j.getString("approved_by_device_name") to j.getString("device_label"))).takeLast(3)
            }
        }
    }
    // Boot, resume and every minute: the own listing and the requests waiting for this phone.
    LaunchedEffect(version) {
        runCatching { withContext(Dispatchers.IO) { Core.engine.ownDeviceCheck() } }.onSuccess { report = it }
        runCatching { withContext(Dispatchers.IO) { Core.engine.pendingDevices() } }.onSuccess { pending = it }
    }
    // Every minute while the app is on screen (a stopped app does not need the listing refreshed; the first look after a resume is the boot / resume pass above).
    val trustLifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(Unit) { trustLifecycle.repeatOnLifecycle(androidx.lifecycle.Lifecycle.State.STARTED) { version++; while (true) { delay(60_000); version++ } } }
    LaunchedEffect(Unit) {
        delay(20_000) // quiet at boot, like desktop's StaleDevicesHost
        runCatching { withContext(Dispatchers.IO) { Core.engine.staleDevicesDue() } }.onSuccess { stale = it }
    }

    PushPage(scan, onBack = { LinkNav.scan.value = false }) { LinkScanScreen { LinkNav.scan.value = false } }
    PushPage(invite, onBack = { LinkNav.invite.value = false }) { InviteShowScreen { LinkNav.invite.value = false } }

    val r = report
    val alerts = r?.alerts.orEmpty()
    // Flag NEAR_SIGNIN: a RECOVERY row is flow H's alert ("Someone is recovering your account", near/RecoveryAlerts.kt), not a reset / approval banner.
    val shown = if (chat.cipherline.nativeapp.near.Near.enabled) pending.filter { !it.recovery } else pending
    val resets = shown.filter { it.resetDueAt != null }
    val waiting = shown.filter { it.resetDueAt == null }
    val showAlarm = !hidden && r != null && (alerts.isNotEmpty() || r.selfKeyMismatch)
    // Not over the QR / approval pages: they are mid-task and the banner would cover their fields.
    // usability2 #1: the column goes into the app's ONE top banner slot (ClientBlock TopBannerSlot),
    // which pushes the page down, instead of floating over the Messages header / search.
    val showBanners = !scan && !invite && (linked.isNotEmpty() || showAlarm || resets.isNotEmpty() || waiting.isNotEmpty())
    val bannerUi: @Composable () -> Unit = {
        Column(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            resets.forEach { d ->
                Banner(danger = true, title = "A device reset was requested", body = "Someone asked to reset your account's devices from ${label(d.deviceName, d.platform, d.deviceId)}. It takes effect in 24 hours unless you cancel it.") {
                    ClButton("Cancel reset", { scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.cancelDeviceReset(d.deviceId) } }; version++ } }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
                }
            }
            linked.forEach { (by, label) ->
                Banner(danger = true, title = "New device linked", body = "Approved by $by — reported as \"$label\". If you didn't do this, remove it in Settings → Security & devices and change your password.") {
                    ClButton("Dismiss", { linked = linked - (by to label) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
            }
            waiting.firstOrNull()?.let { d ->
                Banner(danger = false, title = "${d.deviceName.ifBlank { "A new device" }} is waiting for approval", body = "Approve it only if it's yours and you're holding it.") {
                    ClButton("Review", { review = d }, size = ClButtonSize.Sm)
                }
            }
            if (showAlarm && r != null) {
                Banner(
                    danger = true,
                    title = if (r.selfKeyMismatch) "The server is publishing a key for this device that this device does not hold." else if (alerts.size == 1) "A device on your account needs your attention." else "${alerts.size} devices on your account need your attention.",
                    body = if (r.selfKeyMismatch) "Messages sent to that key are not reaching this device, and could be read by whoever holds it. Don't share your verification code until this is resolved."
                    else "A device receives every message you send and receive. If one isn't yours, remove it and change your password.",
                    onHide = { hidden = true },
                ) {
                    alerts.forEach { a -> AlarmRow(a, onNotMe = { scope.launch { runCatching { Core.engine.ownDeviceReject(a.deviceId) }; version++ } }, onMe = { runCatching { Core.engine.ownDeviceConfirm(a.deviceId) }; version++ }) }
                }
            }
        }
    }

    androidx.compose.runtime.SideEffect { TopBannerSlot.content.value = if (showBanners) bannerUi else null }
    androidx.compose.runtime.DisposableEffect(Unit) { onDispose { TopBannerSlot.content.value = null } }

    review?.let { d -> ApproveSheet(d, onDone = { review = null; version++ }) }

    if (stale.isNotEmpty()) StaleSheet(stale, onClose = { stale = emptyList() })
}

@Composable
private fun Banner(danger: Boolean, title: String, body: String, onHide: (() -> Unit)? = null, actions: @Composable () -> Unit) {
    val shape = RoundedCornerShape(14.dp)
    val tint = if (danger) Cl.Colors.flash else Cl.Colors.lume
    Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, tint.copy(alpha = 0.6f), shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
            ClIcon(if (danger) ClIcons.Warning else ClIcons.ShieldCheck, 20.dp, tint)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                ClText(title, Cl.Roles.rowTitle, if (danger) ClTone.Careful else ClTone.Body)
                ClText(body, Cl.Roles.caption, ClTone.Secondary)
            }
        }
        actions()
        onHide?.let { ClButton("Hide until next launch", it, variant = ClButtonVariant.Link, size = ClButtonSize.Sm) }
    }
}

@Composable
private fun AlarmRow(a: OwnAlertFfi, onNotMe: () -> Unit, onMe: () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        ClText(
            label(a.deviceName, a.platform, a.deviceId) + " · " + when (a.kind) {
                "key_changed" -> "now presents a different key"
                "rejected_still_listed" -> "you said this is not yours, and it is still on your account"
                else -> "added ${ago(a.firstSeenMs)}"
            } + (if (a.gone) " (no longer listed)" else ""), Cl.Roles.bodySm,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClButton("Not me — remove it", onNotMe, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
            if (a.kind != "rejected_still_listed") ClButton("This was me", onMe, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
    }
}

/** Approver: type the six digits the NEW device shows (never shown here — that is the check). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ApproveSheet(d: PendingDeviceFfi, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    var code by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDone)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDone: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        ObscuredTouchGuard()   // L-11: this sheet approves a new device on the account
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Approve ${d.deviceName.ifBlank { "this device" }}?", Cl.Roles.modalTitle)
            ClText("${d.platform} signed in to your account. Type the 6-digit code it's showing — if it shows none, it isn't yours.", Cl.Roles.body, ClTone.Secondary)
            ClInput(code, { code = it.filter(Char::isDigit).take(6); error = null }, label = "Code on the new device", keyboard = KeyboardType.Number, error = error)
            ClButton("Approve", {
                busy = true
                scope.launch {
                    runCatching { withContext(Dispatchers.IO) { Core.engine.approvePendingDevice(d.deviceId, code) } }
                        .onSuccess { r -> if (r.ok) onDone() else error = r.message }.onFailure { error = (it as? uniffi.cl_ffi.ClException)?.message ?: "Couldn't approve. Try again." }
                    busy = false
                }
            }, fullWidth = true, loading = busy, enabled = code.length == 6)
            chat.cipherline.nativeapp.design.ClButtonRow {   // usability2 #3: side by side when both labels fit, else stacked
                ClButton("Not now", onDone, variant = ClButtonVariant.Ghost)
                ClButton("Not me", {
                    scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.denyPendingDevice(d.deviceId) } }; onDone() }
                }, variant = ClButtonVariant.Danger)
            }
        }
    }
}

/** E4: "Still using these devices?" — Keep / Remove per row; Done keeps what's left. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun StaleSheet(initial: List<StaleDeviceFfi>, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    var left by remember { mutableStateOf(initial) }
    var confirm by remember { mutableStateOf<StaleDeviceFfi?>(null) }
    var errors by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    val anyOld = left.any { it.tier == "180d" }
    val one = left.size == 1
    // usability2 #4: Done / the last Remove slide the sheet away; a drag / Back keeps what is left too.
    fun keepRest() { val rest = left; scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.staleKeep(rest.map { it.deviceId }, rest.map { it.tier }) } } } }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet({ keepRest(); onClose() })
    fun finish() = sheet.close()
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(if (one) "Still using this device?" else "Still using these devices?", Cl.Roles.modalTitle)
            ClText(if (anyOld) "${if (one) "It hasn’t" else "Some haven’t"} been used in over 6 months." else "${if (one) "It hasn’t" else "They haven’t"} been used in over a month.", Cl.Roles.body, ClTone.Secondary)
            ClText("Each of your devices keeps its own keys and still gets a copy of every message. Remove the ones you no longer have — they are signed out right away.", Cl.Roles.caption, ClTone.Tertiary)
            left.forEach { d ->
                Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(12.dp)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    ClText(d.deviceName.ifBlank { "Unnamed device" }, Cl.Roles.rowTitle)
                    ClText(listOfNotNull(d.platform, d.lastActiveOn?.let { "last active $it" }).joinToString(" · "), Cl.Roles.caption, if (d.tier == "180d") ClTone.Careful else ClTone.Secondary)
                    errors[d.deviceId]?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClButton("Keep", { scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.staleKeep(listOf(d.deviceId), listOf(d.tier)) } }.onSuccess { left = left - d }.onFailure { errors = errors + (d.deviceId to "Couldn’t save that. Try again.") } } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                        ClButton("Remove", { confirm = d }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
                    }
                }
            }
            ClButton("Done", { finish() }, fullWidth = true)
        }
    }
    confirm?.let { d ->
        ConfirmDialog("Remove ${d.deviceName.ifBlank { "this device" }}?", "It will be signed out right away, and any messages still waiting for it will be deleted. You can sign in on it again later as a new device.", "Remove device",
            onConfirm = { confirm = null; scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.revokeDevice(d.deviceId) } }.onSuccess { left = left - d; if (left.isEmpty()) onClose() }.onFailure { errors = errors + (d.deviceId to "Couldn’t remove it. Try again.") } } },
            onDismiss = { confirm = null }, obscuredGuard = true)
    }
}

/** A12: this install registered but no approved device has vouched for it yet. */
@Composable
fun DeviceApprovalPendingScreen(forced: Boolean = false, onApproved: () -> Unit, onSignOut: () -> Unit) {
    var status by remember { mutableStateOf("pending") }
    var code by remember { mutableStateOf<String?>(null) }
    var resetDue by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) {
        if (forced) { code = "482913"; return@LaunchedEffect } // DEV-only forced state: no server involved
        while (true) {
            runCatching { withContext(Dispatchers.IO) { Core.engine.ownApprovalPoll() } }.onSuccess { a ->
                status = a.status; code = a.code; resetDue = a.resetDueAt
                if (a.status == "approved") { onApproved(); return@LaunchedEffect }
            }
            delay(3000)
        }
    }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(24.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        ClText("cipherline", Cl.Roles.display)
        when (status) {
            "pending" -> {
                ClText("Approve this device", Cl.Roles.title)
                ClText("Open Cipherline on a device you're already signed in to — it will ask you to approve this phone. Type this code there:", Cl.Roles.body, ClTone.Secondary)
                Box(Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(14.dp)).padding(vertical = 18.dp), contentAlignment = Alignment.Center) {
                    androidx.compose.material3.Text(code?.let { it.take(3) + " " + it.drop(3) } ?: "······", color = Cl.Colors.lume, fontSize = androidx.compose.ui.unit.TextUnit(40f, androidx.compose.ui.unit.TextUnitType.Sp), fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace)
                }
                if (resetDue != null) ClText("A reset is scheduled. If you don't cancel it from another device, this device is approved automatically when the 24-hour wait ends.", Cl.Roles.caption, ClTone.Careful)
                else ClButton("I lost all my other devices", { scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.requestDeviceReset() } }.onSuccess { resetDue = it ?: "soon" }.onFailure { error = (it as? uniffi.cl_ffi.ClException)?.message } } }, variant = ClButtonVariant.Ghost, fullWidth = true)
                error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            }
            "denied", "expired", "revoked" -> {
                ClText(if (status == "expired") "This request expired." else "This device wasn't approved.", Cl.Roles.title, ClTone.Careful)
                ClText("Sign in again to start over.", Cl.Roles.body, ClTone.Secondary)
            }
        }
        ClButton("Sign out", onSignOut, variant = ClButtonVariant.Ghost, fullWidth = true)
    }
}
