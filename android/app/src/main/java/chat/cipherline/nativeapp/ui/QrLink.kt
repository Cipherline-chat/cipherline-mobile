package chat.cipherline.nativeapp.ui

import android.Manifest
import android.content.pm.PackageManager
import android.graphics.Bitmap
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import chat.cipherline.nativeapp.BuildConfig
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.ui.auth.isAccountSwitch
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
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeWriter
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.Executors
import uniffi.cl_ffi.ApproverPreviewFfi
import uniffi.cl_ffi.ConfirmIdentityFfi
import uniffi.cl_ffi.InviteProgressFfi
import uniffi.cl_ffi.InviteShownFfi
import uniffi.cl_ffi.LinkProgressFfi
import uniffi.cl_ffi.ShownLinkFfi

/** Pages opened from Settings → Devices (hosted by [DeviceTrustHost]). */
object LinkNav {
    val scan = MutableStateFlow(false)
    val invite = MutableStateFlow(false)
}

private fun err(e: Throwable) = (e as? uniffi.cl_ffi.ClException)?.message ?: "Something went wrong. Try again."

/** QR modules are drawn locally — a server-rendered code could be swapped for one the server holds the key to. */
private fun qrBitmap(text: String, px: Int = 512): Bitmap {
    val m = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, px, px, mapOf(com.google.zxing.EncodeHintType.MARGIN to 2))
    val bmp = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888)
    for (x in 0 until px) for (y in 0 until px) bmp.setPixel(x, y, if (m[x, y]) 0xFF000000.toInt() else 0xFFFFFFFF.toInt())
    return bmp
}

@Composable
fun QrCodeImage(text: String, size: androidx.compose.ui.unit.Dp = 240.dp) {
    // DEV builds only: the text behind the picture, so a test peer can approve without a camera.
    if (BuildConfig.DEV_LINK_PASTE) androidx.compose.runtime.LaunchedEffect(text) { chat.cipherline.nativeapp.core.ClLog.d("CL_LINK_QR", text) }
    val bmp = remember(text) { qrBitmap(text).asImageBitmap() }
    Image(bmp, "Sign-in QR code", Modifier.size(size).clip(RoundedCornerShape(12.dp)).background(androidx.compose.ui.graphics.Color.White))
}

/**
 * FLAG_SECURE on the window for as long as this composition is on screen (security L-14): the pairing QR and the six-digit approval
 * code are one-time credentials, so they are protected even while the global "Hide from screenshots & recordings" toggle is off.
 * On leaving, the window goes back to what that toggle says.
 */
@Composable
internal fun SecureWindowWhileShown() {
    val context = androidx.compose.ui.platform.LocalContext.current
    androidx.compose.runtime.DisposableEffect(Unit) {
        val w = generateSequence(context) { (it as? android.content.ContextWrapper)?.baseContext }.filterIsInstance<android.app.Activity>().firstOrNull()?.window
        w?.addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE)
        onDispose {
            val globalOn = runCatching { Core.engine.setting(SCREEN_CAPTURE_KEY) == "true" }.getOrDefault(false)
            if (w != null && !globalOn) w.clearFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE)
        }
    }
}

private fun fmtCode(c: String) = if (c.length == 6) c.substring(0, 3) + " " + c.substring(3) else c

@Composable
private fun CodeBox(code: String) {
    Box(Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(14.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp)).padding(vertical = 18.dp), contentAlignment = Alignment.Center) {
        androidx.compose.material3.Text(fmtCode(code), color = Cl.Colors.lume, fontSize = 40.sp, fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace, fontWeight = androidx.compose.ui.text.font.FontWeight.Bold, letterSpacing = 4.sp)
    }
}

/** The one place a camera frame becomes text — also what the JVM unit test feeds desktop-rendered QR images through. */
internal object QrDecoder {
    private val hints = mapOf<DecodeHintType, Any>(
        DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE), DecodeHintType.TRY_HARDER to true, DecodeHintType.ALSO_INVERTED to true)
    /** [luma] is a Y plane: [rowStride] bytes per row, [w] x [h] visible. Null when no QR is found. */
    fun decode(luma: ByteArray, rowStride: Int, w: Int, h: Int): String? = try {
        MultiFormatReader().apply { setHints(hints) }.decodeWithState(BinaryBitmap(HybridBinarizer(PlanarYUVLuminanceSource(luma, rowStride, h, 0, 0, w, h, false)))).text
    } catch (_: Exception) { null }
}

/** Camera scanner (CameraX + ZXing, QR only). Calls [onText] once per distinct decoded text. In DEV builds a paste box sits under it. */
@Composable
fun QrScanner(modifier: Modifier = Modifier, onText: (String) -> Unit) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    var granted by remember { mutableStateOf(ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it }
    var denied by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { if (!granted) { ask.launch(Manifest.permission.CAMERA); delay(600); denied = true } }
    var pasted by remember { mutableStateOf("") }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.fillMaxWidth().height(300.dp).clip(RoundedCornerShape(16.dp)).background(Cl.Colors.surface).border(1.dp, Cl.Colors.border, RoundedCornerShape(16.dp)), contentAlignment = Alignment.Center) {
            if (granted) {
                val executor = remember { Executors.newSingleThreadExecutor() }
                DisposableEffect(Unit) { onDispose { executor.shutdown() } }
                AndroidView(factory = { ctx ->
                    val view = PreviewView(ctx).apply { scaleType = PreviewView.ScaleType.FILL_CENTER }
                    val future = ProcessCameraProvider.getInstance(ctx)
                    future.addListener({
                        val provider = future.get()
                        val preview = Preview.Builder().build().also { it.surfaceProvider = view.surfaceProvider }
                        // 1280x720, not CameraX's 640x480 default: a desktop code is ~190 px wide on a 1080p screen and decodes reliably at >= ~3 px per module.
                        val hiRes = androidx.camera.core.resolutionselector.ResolutionSelector.Builder().setResolutionStrategy(
                            androidx.camera.core.resolutionselector.ResolutionStrategy(android.util.Size(1280, 720), androidx.camera.core.resolutionselector.ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER)).build()
                        val analysis = ImageAnalysis.Builder().setResolutionSelector(hiRes).setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST).build()
                        var last = ""
                        analysis.setAnalyzer(executor) { img ->
                            try {
                                val plane = img.planes[0]
                                val buf = plane.buffer
                                val bytes = ByteArray(buf.remaining()); buf.get(bytes)
                                val text = QrDecoder.decode(bytes, plane.rowStride, img.width, img.height)
                                if (text != null && text != last) { last = text; view.post { onText(text) } }
                            } finally { img.close() }
                        }
                        runCatching {
                            provider.unbindAll()
                            provider.bindToLifecycle(owner, CameraSelector.DEFAULT_BACK_CAMERA, preview, analysis)
                        }
                    }, ContextCompat.getMainExecutor(ctx))
                    view
                }, modifier = Modifier.fillMaxSize())
                // Viewfinder corners.
                ClIcon(ClIcons.Scan, 120.dp, Cl.Colors.lume.copy(alpha = 0.7f))
            } else Column(Modifier.padding(20.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText(if (denied) "Camera access is off" else "Allowing camera…", Cl.Roles.rowTitle)
                ClText("Cipherline uses the camera only to read a Cipherline code. Nothing is recorded or kept.", Cl.Roles.caption, ClTone.Secondary, align = androidx.compose.ui.text.style.TextAlign.Center)
                if (denied) ClText("Turn the camera on in Settings to scan, or go back and sign in another way.", Cl.Roles.caption, ClTone.Secondary, align = androidx.compose.ui.text.style.TextAlign.Center)
                if (denied) ClButton("Open settings", {
                    context.startActivity(android.content.Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.fromParts("package", context.packageName, null)))
                }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
        }
        if (BuildConfig.DEV_LINK_PASTE) {
            ClInput(pasted, { pasted = it }, label = "DEV: paste QR text", placeholder = "cipherline://…")
            ClButton("Use pasted code", { if (pasted.isNotBlank()) onText(pasted.trim()) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = pasted.isNotBlank())
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// NEW device: sign in with a QR code (A16) / scan a signed-in device's invite (A17)
// ─────────────────────────────────────────────────────────────────────────────────────────────

/** Sign-in alternative on the welcome screen: show a code for a signed-in device, or scan one. */
@Composable
fun QrSignInScreen(onSignedIn: () -> Unit, onBack: () -> Unit) {
    SecureWindowWhileShown()   // L-14: a pairing QR / six-digit code must not reach a screenshot or recording
    BackHandler { Core.engine.linkCancel(); onBack() }
    val scope = rememberCoroutineScope()
    var mode by remember { mutableStateOf<String?>(null) } // null = choose | show | scan
    var shown by remember { mutableStateOf<ShownLinkFfi?>(null) }
    var progress by remember { mutableStateOf<LinkProgressFfi?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var remaining by remember { mutableIntStateOf(0) }
    var busy by remember { mutableStateOf(false) }
    // A different account than the one this phone still holds: ask before wiping (same dialog as password sign-in).
    var switchAsk by remember { mutableStateOf(false) }
    var switchBusy by remember { mutableStateOf(false) }
    val appContext = androidx.compose.ui.platform.LocalContext.current.applicationContext

    fun start(m: String, qr: String? = null) {
        mode = m; error = null; progress = null; shown = null; busy = true
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { if (m == "show") Core.engine.linkBeginShowQr() else Core.engine.linkJoinInvite(qr!!) } }
                .onSuccess { shown = it; remaining = it.expiresInS.toInt() }
                .onFailure { error = err(it); if (m == "scan") mode = "scan" }
            busy = false
        }
    }
    // Poll while a session is live; the countdown is the authoritative give-up (no auto-refresh).
    LaunchedEffect(shown) {
        val s = shown ?: return@LaunchedEffect
        var left = s.expiresInS.toInt()
        while (true) {
            delay(2000); left -= 2; remaining = left.coerceAtLeast(0)
            val p = runCatching { withContext(Dispatchers.IO) { Core.engine.linkPoll() } }.getOrNull()
            if (p != null) progress = p
            if (p != null && p.phase in setOf("confirm", "denied", "expired", "error")) break
            if (left <= 0) { progress = LinkProgressFfi("expired", null, null, null, false, 0u); Core.engine.linkCancel(); break }
        }
    }

    if (switchAsk) chat.cipherline.nativeapp.ui.auth.AccountSwitchDialog(
        previousName = runCatching { Core.engine.previousAccount()?.username }.getOrNull(),
        busy = switchBusy,
        // Cancel: core drops the parked session; back to the QR screen with a fresh start.
        onCancel = { switchAsk = false; error = null; progress = null; shown = null; mode = null; scope.launch { runCatching { Core.engine.cancelAccountSwitch() } } },
        onConfirm = {
            switchBusy = true
            scope.launch {
                try { chat.cipherline.nativeapp.ui.auth.confirmAccountSwitch(appContext); switchAsk = false; onSignedIn() }
                catch (e: Exception) { switchAsk = false; error = err(e); progress = null; shown = null; mode = null } finally { switchBusy = false }
            }
        },
    )
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Sign in with a QR code", onBack = { Core.engine.linkCancel(); onBack() })
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            val p = progress
            val id = p?.identity
            when {
                p?.phase == "confirm" && id != null -> ConfirmAccount(id, busy, error, onYes = {
                    busy = true
                    scope.launch {
                        runCatching { withContext(Dispatchers.IO) { Core.engine.linkConfirm() } }.onSuccess { onSignedIn() }.onFailure {
                            // The held-back sign-in is parked in core: ask, never a generic error.
                            if (it.isAccountSwitch()) switchAsk = true else error = err(it)
                            busy = false
                        }
                    }
                }, onNo = { Core.engine.linkCancel(); progress = null; shown = null; mode = null; error = null })
                p?.phase == "denied" -> Ended(if (p.locked) "Too many wrong codes. For your safety this code was cancelled." else "That sign-in was declined on the other device.") { mode = null; shown = null; progress = null }
                p?.phase == "expired" -> Ended("This code expired.") { mode = null; shown = null; progress = null }
                p?.phase == "error" -> Ended(p.message ?: "Something went wrong.") { mode = null; shown = null; progress = null }
                mode == null -> {
                    ClText("Use a device that's already signed in to your account.", Cl.Roles.body, ClTone.Secondary)
                    ChoiceCard("Show a code for another phone", "On a phone that is already signed in, open Settings → Security & devices → Link a device → Scan, and point it at this one.", ClIcons.Share) { start("show") }
                    ChoiceCard("Scan a code from your computer", "On a signed-in computer, open Settings → Devices → Sign in on your phone, then scan the code it shows.", ClIcons.Scan) { mode = "scan" }
                }
                mode == "scan" && shown == null -> {
                    ClText("Scan the code shown on your signed-in computer.", Cl.Roles.body, ClTone.Secondary)
                    error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
                    QrScanner(Modifier.fillMaxWidth()) { text -> if (!busy) start("scan", text) }
                    ClButton("Back", { mode = null; error = null }, variant = ClButtonVariant.Ghost, fullWidth = true)
                }
                shown != null -> {
                    val s = shown!!
                    if (s.qrText != null) {
                        ClText("Scan this on a signed-in phone", Cl.Roles.title)
                        ClText("On a phone that is already signed in: Settings → Security & devices → Link a device → Scan.", Cl.Roles.body, ClTone.Secondary)
                        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { QrCodeImage(s.qrText!!) }
                        ClText("Check the other device shows ${s.fingerprint}", Cl.Roles.caption, ClTone.Tertiary, align = androidx.compose.ui.text.style.TextAlign.Center, modifier = Modifier.fillMaxWidth())
                    }
                    val code = p?.code ?: s.code
                    if (code != null) {
                        ClText(if (s.viaInvite) "Type this code on your computer" else "Type this code on the other device", Cl.Roles.title)
                        CodeBox(code)
                        ClText("Only type it on a device you own. Never read it out to anyone.", Cl.Roles.caption, ClTone.Tertiary)
                    }
                    when (p?.phase) {
                        "approving" -> ClText("Approved — finishing up…", Cl.Roles.body, ClTone.Accent)
                        "opening" -> ClText("Signing you in…", Cl.Roles.body, ClTone.Accent)
                    }
                    ClText("Expires in ${remaining / 60}:${(remaining % 60).toString().padStart(2, '0')}", Cl.Roles.caption, ClTone.Tertiary)
                    ClButton("Cancel", { Core.engine.linkCancel(); shown = null; progress = null; mode = null }, variant = ClButtonVariant.Ghost, fullWidth = true)
                }
                else -> ClText("Starting…", Cl.Roles.body, ClTone.Secondary)
            }
            if (p == null && shown == null) error?.let { if (mode != "scan") ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        }
    }
}

@Composable
private fun ChoiceCard(title: String, body: String, icon: chat.cipherline.nativeapp.design.ClIconData, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(14.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp))
        .clickableNoRipple(onClick).padding(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.Top) {
        ClIcon(icon, 24.dp, Cl.Colors.lume)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) { ClText(title, Cl.Roles.rowTitle); ClText(body, Cl.Roles.caption, ClTone.Secondary) }
    }
}

private fun Modifier.clickableNoRipple(onClick: () -> Unit) = this.then(Modifier.clickable(onClick = onClick))

@Composable
private fun Ended(message: String, onAgain: () -> Unit) {
    ClText(message, Cl.Roles.body, ClTone.Careful)
    ClButton("Try again", onAgain, fullWidth = true)
}

/** QR-1: name the account (resolved from the NEW token) before anything is persisted. */
@Composable
private fun ConfirmAccount(id: ConfirmIdentityFfi, busy: Boolean, error: String?, onYes: () -> Unit, onNo: () -> Unit) {
    val tag = id.username + (id.discriminator?.let { "#" + it.toString().padStart(4, '0') } ?: "")
    ClText("Sign in as $tag?", Cl.Roles.title)
    ClText("${id.approvedByDeviceName.ifBlank { "Another device" }} approved this sign-in. Continue only if this is your account.", Cl.Roles.body, ClTone.Secondary)
    error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
    ClButton("Continue as $tag", onYes, fullWidth = true, loading = busy)
    ClButton("This isn't my account", onNo, variant = ClButtonVariant.Danger, fullWidth = true, enabled = !busy)
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// APPROVER: scan a new device's code (A16/A17 approving half)
// ─────────────────────────────────────────────────────────────────────────────────────────────

@Composable
fun LinkScanScreen(initial: String? = null, onBack: () -> Unit) {
    SecureWindowWhileShown()   // L-14: a pairing QR / six-digit code must not reach a screenshot or recording
    BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onBack)
    val scope = rememberCoroutineScope()
    var preview by remember { mutableStateOf<ApproverPreviewFfi?>(null) }
    var code by remember { mutableStateOf("") }
    var totp by remember { mutableStateOf("") }
    var needTotp by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var done by remember { mutableStateOf(false) }
    var denied by remember { mutableStateOf(false) }
    // Handed a code by Settings' one scanner (profile-polish A1): act on it as if scanned here.
    LaunchedEffect(initial) {
        if (initial != null && preview == null) {
            busy = true
            runCatching { withContext(Dispatchers.IO) { Core.engine.linkScan(initial) } }.onSuccess { preview = it; needTotp = it.requires2fa }.onFailure { error = err(it) }
            busy = false
        }
    }

    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Scan a sign-in code", onBack = onBack)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            val pv = preview
            when {
                done -> {
                    ClText("Approved", Cl.Roles.title, ClTone.Ok)
                    ClText("${pv?.deviceLabel ?: "The device"} is signing in to your account now.", Cl.Roles.body, ClTone.Secondary)
                    ClButton("Done", onBack, fullWidth = true)
                }
                denied -> {
                    ClText("Declined", Cl.Roles.title)
                    ClText("That code was cancelled. The other device can never be approved with it.", Cl.Roles.body, ClTone.Secondary)
                    ClButton("Done", onBack, fullWidth = true)
                }
                pv == null -> {
                    ClText("Point the camera at the code on the device you want to sign in.", Cl.Roles.body, ClTone.Secondary)
                    error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
                    QrScanner(Modifier.fillMaxWidth()) { text ->
                        if (!busy) {
                            busy = true; error = null
                            scope.launch {
                                runCatching { withContext(Dispatchers.IO) { Core.engine.linkScan(text) } }.onSuccess { preview = it; needTotp = it.requires2fa }.onFailure { error = err(it) }
                                busy = false
                            }
                        }
                    }
                }
                else -> {
                    // What is being approved, in plain words (owner ask): a NEW device signing in to THIS account.
                    ClText("Sign a new device in to your account?", Cl.Roles.title)
                    ClText("It says it is “${pv.deviceLabel}”" + (pv.platform?.let { " (${platformLabel(it)})" } ?: "") + ". Check it shows ${pv.fingerprint}.", Cl.Roles.body, ClTone.Secondary)
                    ClText("Approving signs it in as you, right now, with access to your messages and calls. Only approve a device that is in your hands.", Cl.Roles.body, ClTone.Secondary)
                    if (pv.requiresCode) {
                        ClInput(code, { code = it.filter(Char::isDigit).take(6); error = null }, label = "Code shown on that device", keyboard = KeyboardType.Number, helper = "Six digits. It appears after you scan.")
                    }
                    if (needTotp) ClInput(totp, { totp = it.filter(Char::isLetterOrDigit).take(16); error = null }, label = "Authenticator code", keyboard = KeyboardType.Number, helper = "Or a backup code.")
                    error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
                    ClButton("Approve", {
                        busy = true; error = null
                        scope.launch {
                            runCatching { withContext(Dispatchers.IO) {
                                Core.engine.linkApprove(pv.linkId, code.ifBlank { null }, if (totp.length == 6) totp else null, if (totp.length > 6) totp else null)
                            } }.onSuccess { r ->
                                if (r.ok) done = true else {
                                    if (r.errorCode == "link_2fa_required" || r.errorCode == "link_2fa_invalid") needTotp = true
                                    if (r.errorCode == "link_locked") { preview = null; error = "Too many wrong codes. That code was cancelled — ask for a new one." } else error = r.message
                                }
                            }.onFailure { error = err(it) }
                            busy = false
                        }
                    }, fullWidth = true, loading = busy, enabled = (!pv.requiresCode || code.length == 6) && (!needTotp || totp.length >= 6))
                    ClButton("Not me — decline", {
                        busy = true
                        scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.linkDeny(pv.linkId) } }.onSuccess { denied = true }.onFailure { error = err(it) }; busy = false }
                    }, variant = ClButtonVariant.Danger, fullWidth = true, enabled = !busy)
                }
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// APPROVER: this phone shows an invite code for a NEW device to scan
// ─────────────────────────────────────────────────────────────────────────────────────────────

@Composable
fun InviteShowScreen(onBack: () -> Unit) {
    SecureWindowWhileShown()   // L-14: a pairing QR / six-digit code must not reach a screenshot or recording
    BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onBack)
    var shown by remember { mutableStateOf<InviteShownFfi?>(null) }
    var prog by remember { mutableStateOf<InviteProgressFfi?>(null) }
    var code by remember { mutableStateOf("") }
    var totp by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var phase by remember { mutableStateOf("starting") } // starting | active | approving | granted | done | ended
    // The `claimed` poll comes after the new device purged its session, so it carries no label: remember the one `joined` had.
    var joinedLabel by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(attempt) {
        phase = "starting"; error = null; code = ""
        val s = runCatching { withContext(Dispatchers.IO) { Core.engine.inviteCreate() } }.onFailure { error = err(it); phase = "ended" }.getOrNull() ?: return@LaunchedEffect
        shown = s; phase = "active"
        var left = s.expiresInS.toInt()
        while (phase != "ended" && phase != "done") {
            delay(2000); left -= 2
            val p = runCatching { withContext(Dispatchers.IO) { Core.engine.invitePoll(s.inviteId) } }.getOrNull()
            if (p != null) {
                prog = p
                p.deviceLabel?.let { joinedLabel = it }
                when (p.state) {
                    "claimed" -> phase = "done"
                    "denied" -> { error = if (p.locked) "Too many wrong codes. That code was cancelled." else "Declined."; phase = "ended" }
                    "expired" -> { error = "This code expired."; phase = "ended" }
                    "granted" -> if (phase == "approving") phase = "granted"
                }
            }
            if (left <= 0 && phase != "granted") { error = "This code expired."; phase = "ended" }
        }
    }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Sign in a new device", onBack = onBack)
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            val s = shown
            val p = prog
            when {
                phase == "done" -> { ClText("${joinedLabel ?: "The device"} is signed in.", Cl.Roles.title, ClTone.Ok); ClButton("Done", onBack, fullWidth = true) }
                phase == "ended" -> { ClText(error ?: "Something went wrong.", Cl.Roles.body, ClTone.Careful); ClButton("Show a new code", { attempt++ }, fullWidth = true) }
                s == null -> ClText("Starting…", Cl.Roles.body, ClTone.Secondary)
                p?.state == "joined" || phase == "approving" || phase == "granted" -> {
                    ClText("${p?.deviceLabel ?: "A device"} wants to sign in", Cl.Roles.title)
                    ClText("Type the six digits it is showing. If you don't see any, that isn't your device — decline.", Cl.Roles.body, ClTone.Secondary)
                    if (phase == "granted") ClText("Approved — waiting for it to finish…", Cl.Roles.body, ClTone.Accent) else {
                        ClInput(code, { code = it.filter(Char::isDigit).take(6); error = null }, label = "Code on that device", keyboard = KeyboardType.Number)
                        if (p?.requires2fa == true) ClInput(totp, { totp = it.filter(Char::isLetterOrDigit).take(16) }, label = "Authenticator code", keyboard = KeyboardType.Number)
                        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
                        ClButton("Approve", {
                            busy = true; error = null
                            scope.launch {
                                runCatching { withContext(Dispatchers.IO) { Core.engine.linkApprove(s.inviteId, code, if (totp.length == 6) totp else null, if (totp.length > 6) totp else null) } }
                                    .onSuccess { r -> if (r.ok) phase = "approving" else error = r.message }.onFailure { error = err(it) }
                                busy = false
                            }
                        }, fullWidth = true, loading = busy, enabled = code.length == 6)
                        ClButton("Not this device — decline", {
                            busy = true
                            scope.launch {
                                runCatching { withContext(Dispatchers.IO) { Core.engine.linkDeny(s.inviteId) } }
                                    .onSuccess { error = "Declined. That code can no longer sign anything in."; phase = "ended" }.onFailure { error = err(it) }
                                busy = false
                            }
                        }, variant = ClButtonVariant.Danger, fullWidth = true, enabled = !busy)
                    }
                }
                else -> {
                    ClText("Scan this on the new device", Cl.Roles.title)
                    ClText("On the new phone choose Sign in with a QR code → Scan a code.", Cl.Roles.body, ClTone.Secondary)
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { QrCodeImage(s.qrText) }
                    if (BuildConfig.DEV_LINK_PASTE) androidx.compose.foundation.text.selection.SelectionContainer { ClText(s.qrText, Cl.Roles.caption, ClTone.Tertiary) }
                }
            }
        }
    }
}
