package chat.cipherline.nativeapp.near

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClOption
import chat.cipherline.nativeapp.design.ClSegmented
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import uniffi.cl_ffi.NearStateFfi

/** Eight Crockford slots (UX spec extension of CodeSlots): one hidden field, a group separator after four, upper-case, O->0, I/L->1, paste-tolerant. */
@Composable
fun TypedSlots(value: String, onChange: (String) -> Unit, onComplete: (String) -> Unit, error: Boolean = false) {
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    BasicTextField(
        value, { raw -> val v = normalizeTyped(raw); onChange(v); if (v.length == 8) onComplete(v) },
        Modifier.focusRequester(focus).semantics { contentDescription = "Code, 8 letters and numbers" },
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Characters, autoCorrectEnabled = false, keyboardType = androidx.compose.ui.text.input.KeyboardType.Ascii),
        cursorBrush = SolidColor(androidx.compose.ui.graphics.Color.Transparent),
        textStyle = androidx.compose.ui.text.TextStyle(color = androidx.compose.ui.graphics.Color.Transparent),
        decorationBox = {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically) {
                for (i in 0 until 8) {
                    if (i == 4) ClText("·", Cl.Roles.title, ClTone.Tertiary)
                    val active = i == value.length
                    Box(Modifier.size(width = 34.dp, height = 48.dp).background(Cl.Colors.surface, RoundedCornerShape(10.dp))
                        .border(1.dp, if (error) Cl.Colors.flash else if (active) Cl.Colors.lume else Cl.Colors.border, RoundedCornerShape(10.dp)), contentAlignment = Alignment.Center) {
                        ClText(value.getOrNull(i)?.toString() ?: "", Cl.Roles.monoStrong.copy(fontSize = androidx.compose.ui.unit.TextUnit(20f, androidx.compose.ui.unit.TextUnitType.Sp)), ClTone.Body)
                    }
                }
            }
        },
    )
}

/** Settings › Security & devices › Add a device, and the general scanner's hand-off (spec B). */
@Composable
fun NearAddDevicePage(initial: String? = null, onClose: () -> Unit) {
    val s by Near.state.collectAsState()
    var tab by remember { mutableStateOf(0) }
    var note by remember { mutableStateOf<String?>(null) }
    var typed by remember { mutableStateOf("") }
    LaunchedEffect(initial) { if (initial != null && !isLive(Near.state.value.phase)) Near.start(NearStart.ApproveScan(initial)) { note = it } }
    DisposableEffect(Unit) { Near.pageOpen.value = true; onDispose { Near.pageOpen.value = false; val p = Near.state.value; if (isLive(p.phase) && p.phase != "showing_code") Near.cancel() } }
    val screen = screenFor(s.phase)
    val approver = s.role == "approver"
    fun reset() { Near.cancel(); note = null; typed = "" }
    NearSecure()
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar(S.bTitle, onBack = { reset(); onClose() })
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 14.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(14.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            when {
                screen == NearScreen.ShowCode -> { ClSegmented(1, { t -> if (t == 0) { reset(); tab = 0 } }, listOf(ClOption(0, S.segScan), ClOption(1, S.segShow)), Modifier.fillMaxWidth()); InviteBody(s) }
                screen == NearScreen.None || screen == NearScreen.Cancelled -> EntryBody(tab, { t -> tab = t; note = null; if (t == 1) Near.start(NearStart.ShowInvite) { note = it } },
                    note, typed, { typed = it; note = null }, { c -> Near.start(NearStart.ApproveTyped(c)) { note = S.cLoc("nomatch") } }) { text -> Near.start(NearStart.ApproveScan(text)) { note = if (classifyNearText(text) == NearCodeKind.Cipherline) S.cLoc("nomatch") else S.notOurs } }
                screen == NearScreen.Preparing || screen == NearScreen.Scanning -> Column(Modifier.padding(top = 60.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    androidx.compose.material3.CircularProgressIndicator(color = Cl.Colors.lume, strokeWidth = 2.5.dp); ClText("Looking up the code…", Cl.Roles.body, ClTone.Secondary) }
                screen == NearScreen.Checking -> CheckingBody(s, newDevice = false, onCancel = { reset() })
                screen == NearScreen.AwaitApproval -> { CheckingBody(s.copy(proven = s.proven), false, onCancel = { reset() }); ApprovalSheet(s) }
                screen == NearScreen.Approving -> Column(Modifier.padding(top = 60.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    androidx.compose.material3.CircularProgressIndicator(color = Cl.Colors.lume, strokeWidth = 2.5.dp); ClText("Approving…", Cl.Roles.body, ClTone.Secondary) }
                screen in setOf(NearScreen.Approved, NearScreen.Transferring, NearScreen.Paused, NearScreen.Done) -> {
                    val xfer = screen != NearScreen.Approved && s.doneNoHistory != true
                    CalmHeader(S.f(S.doneTitle, "device" to (s.peerLabel ?: "The device")), if (xfer) S.doneXfer else if (s.proven == "wifi") S.doneLanOnly else S.doneOnly, broken = false, right = platformIcon(s.peerPlatform))
                    ClButton(S.done, { reset(); onClose() }, fullWidth = true)
                }
                screen == NearScreen.Refused -> when (s.refusal) {
                    "no_proximity" -> RefusalBody(s, false, onRetry = { reset() }, onRecovery = null)
                    "locked" -> Calm(S.burnedTitle, S.burnedBody) { reset() }
                    "biometric_failed" -> Calm("Nothing was approved", S.apBioFail) { reset() }
                    else -> Calm(S.deniedTitle, S.deniedBody) { reset(); onClose() }
                }
                screen == NearScreen.Expired -> Calm(S.expiredTitle, S.expiredBody) { reset() }
                screen == NearScreen.Failed -> when (s.failure) {
                    "already_scanning" -> Calm("Already being approved", "Another of your devices scanned this code first. Finish there, or ask the new device for a new code.") { reset() }
                    "near_code_unknown", "bad_code" -> Calm("That code didn’t match", S.cLoc("nomatch")) { reset() }
                    "near_locked" -> Calm(S.burnedTitle, S.burnedBody) { reset() }
                    "identity_mismatch" -> Calm(S.mismatchTitle, S.mismatchBody, S.done) { reset(); onClose() }   // a hard refusal, not a retry prompt
                    "taken_over" -> Calm(S.tookOverTitle, S.tookOverBody) { reset() }
                    else -> if (s.transfer != null) Calm(S.f(S.sndStopT, "device" to (s.peerLabel ?: "The device")), S.f(S.sndStopS, "device" to (s.peerLabel ?: "The device")), S.done) { reset(); onClose() }
                        else Calm(S.bLostTitle, S.bLostBody) { reset() }
                }
            }
        }
    }
}

private fun S.cLoc(k: String) = "That code didn’t match. Check it on your other device — it changes every few minutes."

@Composable private fun Calm(title: String, body: String, btn: String = S.tryAgain, onAgain: () -> Unit) {
    CalmHeader(title, body, broken = true); ClButton(btn, onAgain, fullWidth = true)
}

@Composable
private fun EntryBody(tab: Int, onTab: (Int) -> Unit, note: String?, typed: String, onTyped: (String) -> Unit, onTypedDone: (String) -> Unit, onScan: (String) -> Unit) {
    ClSegmented(if (tab == 2) 0 else tab, { onTab(it) }, listOf(ClOption(0, S.segScan), ClOption(1, S.segShow)), Modifier.fillMaxWidth())
    run {
        if (tab == 0) {
            ClText(S.bScanSub, Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.fillMaxWidth())
            NearScanner(Modifier.fillMaxWidth(), onText = onScan)
            note?.let { ClRich(it, Cl.Roles.bodySm, ClTone.Secondary, Modifier.fillMaxWidth()) }
            ClRich(S.bScanPhone, Cl.Roles.caption, ClTone.Tertiary, Modifier.fillMaxWidth())
            ClButton(S.bType, { onTab(2) }, variant = ClButtonVariant.Link)
        } else {
            ClText(S.bTypeLabel, Cl.Roles.rowTitle, modifier = Modifier.fillMaxWidth())
            TypedSlots(typed, onTyped, onTypedDone, error = note != null)
            ClText(S.bTypeHelp, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.fillMaxWidth())
            note?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.fillMaxWidth()) }
            ClButton(S.cont, { onTypedDone(typed) }, fullWidth = true, enabled = typed.length == 8)
            ClButton("Scan instead", { onTab(0) }, variant = ClButtonVariant.Link)
        }
    }
}

@Composable
private fun InviteBody(s: NearStateFfi) {
    ClText(S.bShowTitle, Cl.Roles.title, align = TextAlign.Center)
    ClText(S.bShowSub, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center)
    s.code?.qrText?.let { CodeTile(it, 270.dp, invite = true) }
    s.code?.typedCode?.let { ClRich(S.f("Can’t scan? On the new device choose **Type a code instead** and enter {code}.", "code" to typedDisplay(it)), Cl.Roles.bodySm, ClTone.Tertiary, align = TextAlign.Center) }
}
