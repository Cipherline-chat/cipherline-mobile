package chat.cipherline.nativeapp.near

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClCheckbox
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdTile
import chat.cipherline.nativeapp.design.SdTone
import chat.cipherline.nativeapp.ui.ObscuredTouchGuard
import chat.cipherline.nativeapp.ui.QrScanner
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.cl_ffi.NearStateFfi

// ── permission pre-prompts (UX spec D): only while the screen behind already says what is happening ──────────────────

/** `D-bt-pre`: shown before a session that will try Bluetooth starts; "Continue" runs the system "Nearby devices" dialog, "Not now" goes on with Wi-Fi only. */
@Composable
fun NearPermissionHost() {
    val context = LocalContext.current
    val pp by Near.prePrompt.collectAsState()
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { Near.prePromptDone() }
    if (pp == null) return
    ClSheet(onDismiss = { Near.prePromptDone() }) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            SdTile(NearIcons.Bluetooth)
            ClText(S.btPreTitle, Cl.Roles.modalTitle, align = TextAlign.Center)
            ClText(S.btPreBody, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
            ClButton(S.cont, {
                Near.btPromptPending = true
                NearNeeds.markAsked(context)
                launcher.launch(arrayOf(Manifest.permission.BLUETOOTH_ADVERTISE, Manifest.permission.BLUETOOTH_SCAN))
            }, fullWidth = true)
            ClButton(S.notNow, { NearNeeds.pendingWifi = true; closer.close {} }, variant = ClButtonVariant.Link, fullWidth = true)
        }
    }
}

/** `D-pin`: the in-app PIN gate, used only when the phone has no secure lock screen but Cipherline's own PIN is on. */
@Composable
fun NearPinGateHost() {
    val id by ApproveGate.pinRequest.collectAsState()
    val rid = id ?: return
    var pin by remember(rid) { mutableStateOf("") }
    var busy by remember(rid) { mutableStateOf(false) }
    chat.cipherline.nativeapp.design.ClSheet(onDismiss = { ApproveGate.answerPin(rid, null) }) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 8.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText("Confirm it’s you", Cl.Roles.modalTitle)
            ClText("This phone has no fingerprint or screen lock to check, so enter your Cipherline app PIN to approve ${Near.state.value.peerLabel ?: "this device"}.", Cl.Roles.body, ClTone.Secondary)
            chat.cipherline.nativeapp.design.ClInput(pin, { pin = it.filter(Char::isDigit).take(12) }, label = "App PIN", secure = true, keyboard = androidx.compose.ui.text.input.KeyboardType.NumberPassword)
            ClButton(S.apApprove, { val p = pin; busy = true; ApproveGate.answerPin(rid, p) }, fullWidth = true, enabled = pin.length >= 4 && !busy, loading = busy)
            ClButton(S.cancel, { closer.close { ApproveGate.answerPin(rid, null) } }, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}

// ── the scanner with the in-viewfinder "Allow camera" card (spec A: no OS prompt on open) ─────────────────────────────

@Composable
fun NearScanner(modifier: Modifier = Modifier, paste: Boolean = true, onText: (String) -> Unit) {
    val context = LocalContext.current
    var granted by remember { mutableStateOf(ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) }
    var denied by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it; denied = !it }
    if (granted) { QrScanner(modifier, onText); return }
    val shape = RoundedCornerShape(16.dp)
    Column(modifier, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.fillMaxWidth().height(300.dp).background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape), contentAlignment = Alignment.Center) {
            Column(Modifier.padding(20.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ClIcon(ClIcons.Camera, 34.dp, Cl.Colors.muted)
                if (!denied) {
                    ClText(S.allowCamBody, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
                    ClButton(S.allowCamBtn, { ask.launch(Manifest.permission.CAMERA) }, size = ClButtonSize.Sm)
                } else {
                    ClText(S.camOffTitle, Cl.Roles.rowTitle, align = TextAlign.Center)
                    ClText(S.camOffBody, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
                    ClButton(S.openSettings, { context.startActivity(Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.fromParts("package", context.packageName, null))) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
            }
        }
        if (paste && chat.cipherline.nativeapp.BuildConfig.DEV_LINK_PASTE) DevPaste(onText)
    }
}

@Composable
fun DevPaste(onText: (String) -> Unit) {
    var pasted by remember { mutableStateOf("") }
    chat.cipherline.nativeapp.design.ClInput(pasted, { pasted = it }, label = "DEV: paste code text", placeholder = "CLN1:…")
    ClButton("Use pasted code", { if (pasted.isNotBlank()) onText(pasted.trim()) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = pasted.isNotBlank())
}

// ── checking (A-check / B-check) ─────────────────────────────────────────────────────────────────────────────────────

fun checkRows(s: NearStateFfi): Pair<Triple<RowState, String, chat.cipherline.nativeapp.design.ClIconData>, Triple<RowState, String, chat.cipherline.nativeapp.design.ClIconData>> {
    val device = s.peerLabel ?: "the other device"; val me = S.thisPhone
    val bleRow: Triple<RowState, String, chat.cipherline.nativeapp.design.ClIconData>
    val lanRow: Triple<RowState, String, chat.cipherline.nativeapp.design.ClIconData>
    val bleGone = s.hint == "bluetooth_off" || s.hint == "bluetooth_denied" || s.hint == "bluetooth_unavailable"
    val bleLine = when (s.hint) { "bluetooth_off" -> S.f(S.bleOff, "thisDevice" to me); "bluetooth_denied" -> S.bleDenied; "bluetooth_unavailable" -> S.bleNoAdapter; else -> S.bleNone }
    bleRow = when {
        s.proven == "bluetooth" -> Triple(RowState.Found, S.bleOk, NearIcons.Bluetooth)
        s.proven == "wifi" || s.checking == "wifi" || s.phase == "proving_lan" -> Triple(if (s.hint == "bluetooth_unavailable") RowState.Skipped else RowState.NotFound, bleLine, NearIcons.Bluetooth)
        bleGone -> Triple(if (s.hint == "bluetooth_unavailable") RowState.Skipped else RowState.NotFound, bleLine, NearIcons.Bluetooth)
        else -> Triple(RowState.Trying, S.f(S.bleTrying, "device" to device), NearIcons.Bluetooth)
    }
    lanRow = when {
        s.proven == "wifi" -> Triple(RowState.Found, S.lanOk, NearIcons.Wifi)
        s.proven == "bluetooth" -> Triple(RowState.Skipped, "Not needed", NearIcons.Wifi)
        s.checking == "wifi" || s.phase == "proving_lan" -> Triple(RowState.Trying, S.f(S.lanTrying, "device" to device), NearIcons.Wifi)
        else -> Triple(RowState.Next, S.lanWaiting, NearIcons.Wifi)
    }
    return bleRow to lanRow
}

/** The checking body for both roles. */
@Composable
fun CheckingBody(s: NearStateFfi, newDevice: Boolean, onCancel: () -> Unit) {
    val device = s.peerLabel ?: "your other device"
    val title = if (newDevice) S.f(S.nCheckTitle, "approver" to device, "thisDevice" to S.thisPhone) else S.bCheckTitle
    val sub = if (newDevice) S.nCheckSub else S.f(S.bCheckSub, "device" to (s.peerLabel ?: "the new device"))
    var closerHint by remember { mutableStateOf(false) }
    LaunchedEffect(s.checking) { closerHint = false; if (s.checking == "bluetooth") { delay(6_000); closerHint = true } }
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
        DevicePair(NearIcons.Smartphone, platformIcon(s.peerPlatform), live = true)
        ClText(title, Cl.Roles.display, align = TextAlign.Center, modifier = Modifier.padding(top = 4.dp))
        ClText(sub, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
        val (b, l) = checkRows(s)
        ProximityCheck(b, l)
        val ctx = LocalContext.current
        val enable = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {}
        val needConnect = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok -> if (ok) enable.launch(Intent(android.bluetooth.BluetoothAdapter.ACTION_REQUEST_ENABLE)) }
        when {
            s.hint == "bluetooth_off" -> HintRow(S.hintBtOff, NearIcons.Bluetooth) {
                ClButton(S.hintBtOffBtn, {
                    if (android.os.Build.VERSION.SDK_INT >= 31 && ctx.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED) needConnect.launch(Manifest.permission.BLUETOOTH_CONNECT)
                    else enable.launch(Intent(android.bluetooth.BluetoothAdapter.ACTION_REQUEST_ENABLE))
                }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
            s.hint == "same_network" || s.checking == "wifi" -> HintRow(S.hintLanSame, NearIcons.Wifi)
            s.hint == "move_closer" || closerHint -> HintRow(S.f(S.hintCloser, "device" to (s.peerLabel ?: "the other device")), platformIcon(s.peerPlatform))
        }
        if (s.hint == "bluetooth_denied" && s.checking == "wifi") ClText(S.deniedBt, Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center)
        ClButton(S.cancel, onCancel, variant = ClButtonVariant.Ghost, fullWidth = true)
    }
}

// ── refusal (C) ──────────────────────────────────────────────────────────────────────────────────────────────────────

@Composable
fun RefusalBody(s: NearStateFfi, newDevice: Boolean, onRetry: () -> Unit, onRecovery: (() -> Unit)?) {
    val perm = bothBlockedByPermission(s.bleCause, s.lanCause)
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
        if (perm) CalmHeader(S.deniedBothTitle, S.deniedBothBody) else CalmHeader(S.cTitle, if (newDevice) S.cBodyN else S.f(S.cBodyA, "device" to (s.peerLabel ?: "the new device")))
        val shape = RoundedCornerShape(16.dp)
        if (!perm) Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) { SdTile(NearIcons.Wifi, SdTone.Dim); Column(Modifier.weight(1f)) { ClText(S.cFix1T, Cl.Roles.rowTitle); ClText(S.cFix1S, Cl.Roles.caption, ClTone.Secondary) } }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) { SdTile(NearIcons.Bluetooth, SdTone.Dim); Column(Modifier.weight(1f)) { ClText(S.cFix2T, Cl.Roles.rowTitle); ClText(S.cFix2S, Cl.Roles.caption, ClTone.Secondary) } }
        }
        if (s.bleCause != null || s.lanCause != null) ClText(S.f(S.cTried, "ble" to bleCauseText(s.bleCause), "lan" to lanCauseText(s.lanCause)), Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center)
        if (perm) { val ctx = LocalContext.current; ClButton(S.openSettings, { ctx.startActivity(Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.fromParts("package", ctx.packageName, null))) }, variant = ClButtonVariant.Ghost, fullWidth = true) }
        ClButton(S.cRetry, onRetry, fullWidth = true)
        if (onRecovery != null) ClButton(S.cRecovery, onRecovery, variant = ClButtonVariant.Link, fullWidth = true)
    }
}

// ── the approval sheet (B-approve*) ─────────────────────────────────────────────────────────────────────────────────

@Composable
fun ApprovalSheet(s: NearStateFfi) {
    val ctx = LocalContext.current
    val device = s.peerLabel ?: "this device"
    val offer = s.offer
    var attach by remember { mutableStateOf(true) }
    val gate = remember { ApproveGate.mode(ctx) }
    val sizing = offer == null || offer.estimating
    val pending = s.biometricPending
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss = { Near.cancel() })
    ClSheet(sheet) { closer ->
        ObscuredTouchGuard()   // L-11: this sheet approves a new device on the account
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 6.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                SdTile(platformIcon(s.peerPlatform))
                Column { ClText(S.f(S.apTitle, "device" to device), Cl.Roles.modalTitle); ClText(platformName(s.peerPlatform), Cl.Roles.caption, ClTone.Secondary) }
            }
            ClText(S.apClaimed, Cl.Roles.caption, ClTone.Tertiary)
            val shape = RoundedCornerShape(12.dp)
            Row(Modifier.fillMaxWidth().background(Cl.Colors.lume.copy(alpha = .08f), shape).padding(12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                ClIcon(if (s.proven == "wifi") NearIcons.Wifi else NearIcons.Bluetooth, 18.dp, Cl.Colors.lume)
                ClText(if (s.proven == "wifi") S.f(S.apProofLan, "thisDevice" to S.thisPhone) else S.apProofBle, Cl.Roles.bodyStrong, ClTone.Body)
            }
            ClText(S.apWarn, Cl.Roles.body, ClTone.Secondary)
            // F3: only a Bluetooth proof may offer the history at approval time (see `historyUi`).
            val hui = historyUi(offer?.historyAllowed, s.proven, sizing, offer?.available == true)
            Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                when (hui) {
                    HistoryUi.LanOnly -> ClRich(S.apLanOnly, Cl.Roles.bodySm, ClTone.Secondary)
                    HistoryUi.Probing -> ClText(if (s.proven == "bluetooth") S.apLanProbe else S.apSizing, Cl.Roles.bodySm, ClTone.Secondary)
                    HistoryUi.Available -> {
                        val offer = offer!!
                        val attBytes = (offer.totalBytes.toLong() - offer.textBytes.toLong()).coerceAtLeast(0)
                        ClRich(S.f(S.apSize, "size" to fmtBytes((if (attach) offer.totalBytes else offer.textBytes).toLong()), "counts" to historyCounts(offer.messages.toLong(), offer.attachments.toLong(), attach)), Cl.Roles.bodySm, ClTone.Secondary)
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            ClText(S.f(S.apAttach, "attSize" to fmtBytes(attBytes)), Cl.Roles.bodyStrong, modifier = Modifier.weight(1f))
                            ClToggle(attach, { attach = it })
                        }
                    }
                    HistoryUi.Unavailable -> ClRich(S.f(S.apNoLan, "device" to device, "thisDevice" to S.thisPhone), Cl.Roles.bodySm, ClTone.Secondary)
                }
            }
            if (s.message == "biometric_failed") ClText(S.apBioFail, Cl.Roles.bodySm, ClTone.Secondary)
            if (gate == ApproveGate.Mode.None) HintRow(S.apNoGate, ClIcons.Lock)
            // "Approve only" is always available once the sheet is up (the sheet appears at once after a Bluetooth proof; the local-network
            // probe finishes later and flips `available`, which only enables the transfer button).
            val can = gate != ApproveGate.Mode.None && !pending
            if (hui != HistoryUi.LanOnly) {
                ClButton(S.apBoth, { Near.approve(true, attach) }, fullWidth = true, enabled = can && hui == HistoryUi.Available, loading = pending || hui == HistoryUi.Probing)
                ClButton(S.apOnly, { Near.approve(false, false) }, variant = ClButtonVariant.Ghost, fullWidth = true, enabled = can)
            } else ClButton(S.apApprove, { Near.approve(false, false) }, fullWidth = true, enabled = can, loading = pending)
            ClButton(S.apDeny, { Near.deny() }, variant = ClButtonVariant.Danger, fullWidth = true, enabled = !pending)
        }
    }
}
