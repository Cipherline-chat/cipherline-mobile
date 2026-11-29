package chat.cipherline.nativeapp.near

import androidx.activity.compose.BackHandler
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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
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
import chat.cipherline.nativeapp.ui.auth.AccountSwitchDialog
import chat.cipherline.nativeapp.ui.auth.confirmAccountSwitch
import chat.cipherline.nativeapp.ui.onboarding.DeepField
import kotlinx.coroutines.launch
import uniffi.cl_ffi.NearStateFfi

/** Spec Q3 recommends dropping "Sign in as @name?"; the core (and the server design QR-1) still names the account before anything is persisted, so it stays until the owner decides. */
const val CONFIRM_ACCOUNT_ON_NEW_DEVICE = true

@Composable
fun NearFrame(onBack: (() -> Unit)? = null, brand: Boolean = false, content: @Composable () -> Unit) {
    if (onBack != null) BackHandler(onBack = onBack)
    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        DeepField()
        Column(Modifier.fillMaxSize().statusBarsPadding().imePadding().navigationBarsPadding()) {
            if (onBack != null) Row(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) { chat.cipherline.nativeapp.design.ClIconButton(ClIcons.Back, onBack, "Back") }
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 22.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(14.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                if (brand) NearBrand()
                content()
            }
        }
    }
}

private enum class First { Scan, Show }

/** Logo + wordmark only (the sign-in prototype's brand row). AuthBrand's tagline sits in a fixed 22 dp box and clips at large text sizes. */
@Composable
private fun NearBrand() {
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.size(56.dp), contentAlignment = Alignment.Center) { androidx.compose.foundation.Image(androidx.compose.ui.res.painterResource(chat.cipherline.nativeapp.R.drawable.ic_launcher_foreground), null, Modifier.size(56.dp * 2.3f)) }
        ClText("cipherline", Cl.Roles.display.merge(androidx.compose.ui.text.TextStyle(fontSize = androidx.compose.ui.unit.TextUnit(26f, androidx.compose.ui.unit.TextUnitType.Sp))), modifier = Modifier.semantics { contentDescription = "cipherline" })
    }
}

/**
 * Flag-on replacement for the sign-in screen (spec A): scanner first, "Show a code instead", then the session screens. Sign-in password
 * and recovery live behind [onRecovery] (today's screen) until the recovery lane lands.
 */
@Composable
fun NearNewDeviceFlow(onCreate: () -> Unit, onRecovery: () -> Unit, onSignedIn: () -> Unit) {
    val s by Near.state.collectAsState()
    val scope = rememberCoroutineScope()
    val ctx = LocalContext.current
    var mode by remember { mutableStateOf(First.Scan) }
    var scanNote by remember { mutableStateOf<String?>(null) }
    var sawApproved by remember { mutableStateOf(false) }
    var switchAsk by remember { mutableStateOf(false) }
    var switchBusy by remember { mutableStateOf(false) }
    var signedInSent by remember { mutableStateOf(false) }
    val screen = screenFor(s.phase)
    if (screen == NearScreen.Approved) sawApproved = true
    // Signed in the moment the account was confirmed: the app opens straight away; any transfer continues as a banner.
    LaunchedEffect(s.phase) {
        if (!signedInSent && s.role == "new_device" && screen in setOf(NearScreen.Transferring, NearScreen.Paused, NearScreen.Done)) { signedInSent = true; onSignedIn() }
        if (s.phase == "failed" && s.failure == "near_disabled") onRecovery()   // server has proximity off: today's sign-in
        // A held-back sign-in (another account's data on this phone) is a failure code of its own.
        if (s.phase == "failed" && s.failure == "account_switch_required" && runCatching { Core.engine.previousAccount() }.getOrNull() != null) switchAsk = true
    }
    LaunchedEffect(screen) { if (!CONFIRM_ACCOUNT_ON_NEW_DEVICE && screen == NearScreen.Approved) Near.confirmIdentity() }
    fun again() { Near.cancel(); scanNote = null; sawApproved = false; mode = First.Scan }
    fun showCode() { mode = First.Show; Near.start(NearStart.ShowCode(typed = true)) }

    if (switchAsk) AccountSwitchDialog(previousName = runCatching { Core.engine.previousAccount()?.username }.getOrNull(), busy = switchBusy,
        onCancel = { switchAsk = false; scope.launch { runCatching { Core.engine.cancelAccountSwitch() } }; again() },
        onConfirm = { switchBusy = true; scope.launch { try { confirmAccountSwitch(ctx.applicationContext); switchAsk = false; onSignedIn() } catch (e: Exception) { switchAsk = false; again(); scanNote = "Couldn’t finish signing in. Try again." } finally { switchBusy = false } } })

    when {
        // ── session screens ──
        screen == NearScreen.Preparing && mode == First.Scan -> NearFrame(onBack = ::again) { Spinner(S.preparing) }
        screen == NearScreen.Preparing -> NearFrame(onBack = ::again) { NearSecure(); Spinner(S.preparing) }
        screen == NearScreen.ShowCode -> { NearSecure(); NearFrame(onBack = ::again) { ShowCodeBody(s, onScan = ::again) } }
        screen == NearScreen.Checking -> NearFrame { NearSecure(); CheckingBody(s, newDevice = true, onCancel = ::again) }
        screen == NearScreen.AwaitApproval -> NearFrame {
            val dev = s.peerLabel ?: "your other device"
            CalmHeader(S.f(S.nWaitTitle, "approver" to dev), S.f(S.nWaitBody, "approver" to dev), broken = false, right = platformIcon(s.peerPlatform))
            if (s.proven != null) ProofLine(s.proven!!)
            ClButton(S.cancel, ::again, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
        screen == NearScreen.Approving -> NearFrame { Spinner(S.signing) }
        screen == NearScreen.Approved -> NearFrame { ConfirmAccountBody(s, onYes = { Near.confirmIdentity() }, onNo = { Near.rejectIdentity() }) }
        screen in setOf(NearScreen.Transferring, NearScreen.Paused, NearScreen.Done) -> NearFrame { Spinner(S.signing) }
        screen == NearScreen.Refused -> NearFrame {
            when (s.refusal) {
                "no_proximity" -> RefusalBody(s, true, onRetry = ::again, onRecovery = onRecovery)
                "denied" -> Terminal(S.declinedTitle, S.declinedBody, S.declinedBtn, ::again)
                "locked" -> Terminal(S.burnedTitle, S.burnedBody, S.declinedBtn, ::again)
                else -> Terminal(S.lostTitle, S.lostBody, S.tryAgain, ::again)
            }
        }
        screen == NearScreen.Expired -> NearFrame { Terminal("That code expired", "Show a new code and try again.", S.declinedBtn, ::again) }
        screen == NearScreen.Failed -> NearFrame {
            when (s.failure) {
                "network" -> Terminal(S.offlineTitle, S.offlineBody, S.tryAgain, ::again)
                "timeout", "no_answer", "session_gone" -> Terminal(S.lostTitle, S.lostBody, S.declinedBtn, ::again)
                else -> Terminal(S.errorTitle, s.message?.takeIf { it.length > 12 } ?: S.errorBody, S.tryAgain, ::again)
            }
        }
        // ── first screen ──
        mode == First.Show -> NearFrame(onBack = ::again) { NearSecure(); Spinner(S.preparing) }
        else -> NearFrame(brand = true) {
            ClText(S.aTitle, Cl.Roles.title, align = TextAlign.Center)
            ClRich(S.aSub, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
            Column(Modifier.semantics { contentDescription = S.camA11y }) {
                NearScanner(Modifier.fillMaxWidth(), paste = false) { text ->
                    Near.start(NearStart.ScanInvite(text)) { scanNote = if (classifyNearText(text) == NearCodeKind.Cipherline) S.newDeviceCode else S.notOurs }
                }
            }
            scanNote?.let { ClRich(it, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center) }
            ClText(S.otherPhone, Cl.Roles.caption, ClTone.Tertiary)
            ClButton(S.showInstead, ::showCode, variant = ClButtonVariant.Ghost, fullWidth = true, icon = NearIcons.Smartphone)
            Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
            Row(verticalAlignment = Alignment.CenterVertically) { ClText(S.recoveryLead + " ", Cl.Roles.bodySm, ClTone.Secondary); ClButton(S.recoveryLink + " →", onRecovery, variant = ClButtonVariant.Link, size = ClButtonSize.Sm) }
            Row(verticalAlignment = Alignment.CenterVertically) { ClText(S.createLead + " ", Cl.Roles.bodySm, ClTone.Secondary); ClButton(S.createBtn, onCreate, variant = ClButtonVariant.Link, size = ClButtonSize.Sm) }
            if (chat.cipherline.nativeapp.BuildConfig.DEV_LINK_PASTE) DevPaste { text -> Near.start(NearStart.ScanInvite(text)) { scanNote = S.notOurs } }
        }
    }
}

@Composable
private fun Spinner(text: String) {
    Column(Modifier.fillMaxWidth().padding(top = 60.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
        androidx.compose.material3.CircularProgressIndicator(color = Cl.Colors.lume, strokeWidth = 2.5.dp)
        ClText(text, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
    }
}

@Composable
fun ProofLine(proven: String) {
    Row(Modifier.fillMaxWidth().background(Cl.Colors.lume.copy(alpha = .08f), RoundedCornerShape(12.dp)).padding(12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
        ClIcon(if (proven == "wifi") NearIcons.Wifi else NearIcons.Bluetooth, 18.dp, Cl.Colors.lume)
        ClText(if (proven == "wifi") "Found on the same Wi‑Fi" else S.apProofBle, Cl.Roles.bodyStrong)
    }
}

@Composable
private fun Terminal(title: String, body: String, button: String, onClick: () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(top = 20.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
        CalmHeader(title, body)
        ClButton(button, onClick, fullWidth = true)
    }
}

@Composable
private fun ShowCodeBody(s: NearStateFfi, onScan: () -> Unit) {
    ClText(S.showTitle, Cl.Roles.title, align = TextAlign.Center)
    ClRich(S.showSub, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
    s.code?.qrText?.let { CodeTile(it, 270.dp) }
    ClText(S.showNear, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
    s.code?.typedCode?.let { code ->
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.Center) {
            ClText("Can’t scan? Type ", Cl.Roles.bodySm, ClTone.Tertiary)
            ClText(typedDisplay(code), Cl.Roles.monoStrong, modifier = Modifier.semantics { contentDescription = S.f("Typed code: {spelled}", "spelled" to typedSpelled(code)) }.background(Cl.Colors.deep, RoundedCornerShape(7.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(7.dp)).padding(horizontal = 7.dp, vertical = 2.dp))
            ClText(" there.", Cl.Roles.bodySm, ClTone.Tertiary)
        }
    }
    ClButton(S.showBack, onScan, variant = ClButtonVariant.Ghost, fullWidth = true, icon = ClIcons.Scan)
}

@Composable
private fun ConfirmAccountBody(s: NearStateFfi, onYes: () -> Unit, onNo: () -> Unit) {
    val id = s.identity
    val tag = (id?.username ?: "") + (id?.discriminator?.let { "#" + it.toString().padStart(4, '0') } ?: "")
    CalmHeader("Sign in as $tag?", "${id?.approvedByDeviceName?.ifBlank { null } ?: "Another device"} approved this sign-in. Continue only if this is your account.", broken = false, right = platformIcon(s.peerPlatform))
    ClButton("Continue as $tag", onYes, fullWidth = true)
    ClButton("This isn’t my account", onNo, variant = ClButtonVariant.Danger, fullWidth = true)
}
