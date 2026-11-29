package chat.cipherline.nativeapp.near

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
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
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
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
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.ui.ObscuredTouchGuard
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.NearStateFfi

/** Banner dismissals that last (per process) or for good (per account, a core setting). */
object NearBannerState {
    val doneDismissed = MutableStateFlow(false)
    val detailsOpen = MutableStateFlow(false)
    val stopAsk = MutableStateFlow(false)
    /** Set for a few seconds after "Keep what arrived" finished. */
    val note = MutableStateFlow<String?>(null)
    const val ONLY_KEY = "near_only_banner_dismissed"
    fun onlyDismissed(): Boolean = runCatching { Core.engine.setting(ONLY_KEY) == "true" }.getOrDefault(false)
    fun dismissOnly() { runCatching { Core.engine.setSetting(ONLY_KEY, "true") } }
}

/** The receiver's summary line: messages and chats when the core counted them. */
fun doneLine(messages: Long?, chats: Long?, device: String): String {
    val m = messages ?: 0L
    val msgs = "%,d".format(m) + if (m == 1L) " message" else " messages"
    return if (chats != null && chats > 0) S.f(S.eDoneSChats, "messages" to msgs, "chats" to (if (chats == 1L) "1 chat" else "%,d chats".format(chats)), "device" to device) else S.f(S.eDoneS, "messages" to msgs, "device" to device)
}

private fun pct(done: Long, total: Long) = if (total <= 0) 0 else ((done * 100) / total).toInt().coerceIn(0, 100)

/** The one place a transfer, a review request or a result shows (UX spec component 3 + E): under the status bar, above everything but security alerts. */
@Composable
fun NearBanners() {
    val s by Near.state.collectAsState()
    val doneDismissed by NearBannerState.doneDismissed.collectAsState()
    val note by NearBannerState.note.collectAsState()
    val pageOpen by Near.pageOpen.collectAsState()
    var onlyGone by remember { mutableStateOf(NearBannerState.onlyDismissed()) }
    val kind = bannerFor(s.role, s.phase, s.transfer?.reconnecting == true, pageOpen, s.doneNoHistory, s.partial != null, doneDismissed, onlyGone, s.paused, (s.transfer?.bytesDone ?: 1uL).toLong(), s.transfer != null, s.failure)
    LaunchedEffect(s.phase) { if (s.phase != "done") NearBannerState.doneDismissed.value = false }
    LaunchedEffect(kind) { if (kind == BannerKind.Done) { delay(8_000); NearBannerState.doneDismissed.value = true } }
    val details by NearBannerState.detailsOpen.collectAsState()
    val stop by NearBannerState.stopAsk.collectAsState()
    val sender = s.role == "approver" || s.role == "own_sender"
    val device = peerName(s)
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (Near.enabled) RecoveryAlertBanners()   // security alerts first (near-android-3)
        note?.let { BannerCard(ClIcons.Check, it, null, tone = ClTone.Ok) }
        when (kind) {
            BannerKind.Incoming -> BannerCard(ClIcons.ShieldCheck, S.f(S.inTitle, "device" to device), S.inSub) { ClButton(S.inBtn, { NearNav.add.value = true }, size = ClButtonSize.Sm) }
            BannerKind.Transferring, BannerKind.Reconnecting -> {
                val t = s.transfer
                val reco = kind == BannerKind.Reconnecting
                val started = remember { System.currentTimeMillis() }
                val eta = t?.let { etaMinutes(System.currentTimeMillis() - started, it.bytesDone.toLong(), it.bytesTotal.toLong()) }
                val applying = isApplying(s.role, s.phase, s.paused, reco, (t?.bytesDone ?: 0uL).toLong(), (t?.bytesTotal ?: 0uL).toLong())
                val sub = if (reco) S.intS else if (applying) S.applying else t?.let { transferSubtitle(it.bytesDone.toLong(), it.bytesTotal.toLong(), eta) } ?: S.applying
                BannerCard(if (reco) ClIcons.Clock else ClIcons.Download, if (reco) S.f(S.intT, "device" to device) else S.f(if (sender) S.sndT else S.bnT, "device" to device), sub,
                    progress = if (reco || applying) null else t?.let { pct(it.bytesDone.toLong(), it.bytesTotal.toLong()) / 100f }) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (!reco && !applying) ClButton(S.pause, { Near.pause() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                        ClButton(S.details, { NearBannerState.detailsOpen.value = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    }
                }
                if (!sender && !reco) ClText(S.bnLater, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 4.dp))
            }
            BannerKind.Preparing -> {
                BannerCard(ClIcons.Download, if (sender) S.f(S.prepSndT, "device" to device) else S.prepT, if (sender) S.prepSndS else S.f(S.prepS, "device" to device), progress = null) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { ClButton(S.details, { NearBannerState.detailsOpen.value = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) }
                }
                if (!sender) ClText(S.bnLater, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 4.dp))
            }
            BannerKind.Paused -> {
                val t = s.transfer
                val byMe = s.paused == "me"
                val sizes = arrayOf("done" to (t?.let { fmtBytes(it.bytesDone.toLong()) } ?: "0 B"), "total" to (t?.let { fmtBytes(it.bytesTotal.toLong()) } ?: "?"), "device" to device)
                BannerCard(ClIcons.Clock, if (byMe) S.pausedT else S.f(S.pausedPeerT, "device" to device), S.f(if (byMe) S.pausedS else S.pausedPeerS, *sizes),
                    progress = t?.let { pct(it.bytesDone.toLong(), it.bytesTotal.toLong()) / 100f }) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (byMe) ClButton(S.resume, { Near.resume() }, size = ClButtonSize.Sm)
                        ClButton(S.details, { NearBannerState.detailsOpen.value = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    }
                }
            }
            BannerKind.Done -> BannerCard(ClIcons.Check, if (sender) S.f(S.sndDone, "device" to device) else S.eDoneT, if (sender) null else doneLine(s.doneMessages?.toLong(), s.doneConversations?.toLong(), device), tone = ClTone.Ok, onDismiss = { NearBannerState.doneDismissed.value = true })
            BannerKind.SendStopped -> BannerCard(ClIcons.Info, S.f(S.sndStopT, "device" to device), S.f(S.sndStopS, "device" to device), onDismiss = { NearBannerState.doneDismissed.value = true })
            BannerKind.Only -> BannerCard(ClIcons.Info, S.onlyT, S.onlyS, onDismiss = { NearBannerState.dismissOnly(); onlyGone = true }) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton(S.onlyTransfer, { NearNav.pick.value = true }, size = ClButtonSize.Sm)
                    ClButton(S.onlyRestore, { chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.value = "Storage" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
            }
            BannerKind.ReceiveFailed -> {
                val total = s.transfer?.bytesTotal?.toLong() ?: 0L
                if (receiveEnd(s.failure) == ReceiveEnd.NoSpace) BannerCard(ClIcons.Storage, S.spaceT, if (total > 0) S.f(S.spaceS, "size" to fmtBytes(total)) else S.spaceSNoSize, tone = ClTone.Careful, onDismiss = { Near.cancel() })
                else BannerCard(ClIcons.Warning, S.lostT, S.f(if (receiveEnd(s.failure) == ReceiveEnd.Interrupted) S.interruptedS else S.lostS, "device" to device), tone = ClTone.Careful, onDismiss = { Near.cancel() }) {
                    ClButton(S.transferAgain, { Near.cancel(); NearNav.pick.value = true }, size = ClButtonSize.Sm)
                }
            }
            BannerKind.Partial -> BannerCard(ClIcons.Info, S.partialT, S.f(S.partialS, "done" to (s.partial?.let { "${fmtBytes(it.bytesDone.toLong())}" } ?: "Some")), onDismiss = { Near.cancel() }) { KeepButtons() }
            null -> {}
        }
    }
    if (details) DetailsSheet(s, sender, device)
    if (stop) StopSheet(s, sender)
}

@Composable
private fun KeepButtons() {
    val scope = rememberCoroutineScope()
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        ClButton(S.stopKeep, { keepArrived(scope) }, size = ClButtonSize.Sm)
        ClButton(S.stopDiscard, { runCatching { Core.engine.nearIncomingDiscard() }; Near.cancel() }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
    }
}

fun keepArrived(scope: CoroutineScope) {
    scope.launch {
        val r = runCatching { withContext(Dispatchers.IO) { Core.engine.nearKeepPartial() } }
        Near.cancel()
        NearBannerState.note.value = r.getOrNull()?.let { "Kept what arrived: ${it.messages} messages." } ?: "Couldn’t keep what arrived."
        delay(8_000); NearBannerState.note.value = null
    }
}

@Composable
private fun BannerCard(icon: chat.cipherline.nativeapp.design.ClIconData, title: String, sub: String?, tone: ClTone = ClTone.Accent, progress: Float? = null, onDismiss: (() -> Unit)? = null, actions: (@Composable () -> Unit)? = null) {
    val shape = RoundedCornerShape(14.dp)
    Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.lume.copy(alpha = .35f), shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
            ClIcon(icon, 20.dp, tone.color)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) { ClText(title, Cl.Roles.rowTitle); if (sub != null) ClText(sub, Cl.Roles.caption, ClTone.Secondary) }
            if (onDismiss != null) Box(Modifier.clip(RoundedCornerShape(8.dp)).clickable(onClick = onDismiss).padding(4.dp).semantics { contentDescription = "Dismiss" }) { ClIcon(ClIcons.Close, 16.dp, Cl.Colors.faint) }
        }
        if (progress != null) {
            Box(Modifier.fillMaxWidth().height(5.dp).background(Cl.Colors.sink, RoundedCornerShape(3.dp)).semantics { contentDescription = S.f(S.progressA11y, "pct" to (progress * 100).toInt().toString()) }) {
                Box(Modifier.fillMaxWidth(progress.coerceIn(0.02f, 1f)).height(5.dp).background(androidx.compose.ui.graphics.Brush.horizontalGradient(listOf(Cl.Colors.lumeDeep, Cl.Colors.lume)), RoundedCornerShape(3.dp)))
            }
        }
        actions?.invoke()
    }
}

@Composable
private fun DetailsSheet(s: NearStateFfi, sender: Boolean, device: String) {
    val t = s.transfer
    var start by remember { mutableStateOf(System.currentTimeMillis()) }
    val eta = t?.let { etaMinutes(System.currentTimeMillis() - start, it.bytesDone.toLong(), it.bytesTotal.toLong()) }
    ClSheet(onDismiss = { NearBannerState.detailsOpen.value = false }) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 6.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText(S.detTitle, Cl.Roles.modalTitle)
            DetRow(S.detFrom, device)
            // Bytes only: the core's records_* count 16 MiB transfer parts now, not messages.
            if (t != null) DetRow(if (sender) S.detSent else S.detRecv, "${fmtBytes(t.bytesDone.toLong())} of ${fmtBytes(t.bytesTotal.toLong())}")
            val view = transferView(s.phase, s.paused, t?.reconnecting == true, (t?.bytesDone ?: 0uL).toLong())
            DetRow(S.detLeft, when (view) { TransferView.PausedByMe, TransferView.PausedByPeer -> "Paused"; TransferView.Reconnecting -> "Waiting for the connection"; else -> eta?.let { "about $it min" } ?: S.detLeftUnknown })
            when (view) {
                TransferView.PausedByMe -> ClButton(S.resume, { Near.resume() }, fullWidth = true)
                TransferView.Moving -> ClButton(S.pause, { Near.pause() }, variant = ClButtonVariant.Ghost, fullWidth = true)
                else -> {}
            }
            ClButton(S.cancel, { closer.close { NearBannerState.stopAsk.value = true } }, variant = ClButtonVariant.Ghost, fullWidth = true)
            ClButton(S.close, { closer.close {} }, fullWidth = true)
        }
    }
}
@Composable private fun DetRow(k: String, v: String) {
    if (androidx.compose.ui.platform.LocalDensity.current.fontScale >= 1.4f) Column(Modifier.fillMaxWidth()) { ClText(k, Cl.Roles.bodySm, ClTone.Secondary); ClText(v, Cl.Roles.bodyStrong) }
    else Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) { ClText(k, Cl.Roles.bodySm, ClTone.Secondary); ClText(v, Cl.Roles.bodyStrong) }
}

@Composable
private fun StopSheet(s: NearStateFfi, sender: Boolean) {
    val scope = rememberCoroutineScope()
    val got = s.transfer?.let { fmtBytes(it.bytesDone.toLong()) } ?: "Some"
    ClSheet(onDismiss = { NearBannerState.stopAsk.value = false }) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 6.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (sender) {
                ClText("Stop sending?", Cl.Roles.modalTitle); ClText("Nothing more will be sent. The other device keeps what it already has, or can ask again from Settings › Storage.", Cl.Roles.body, ClTone.Secondary)
                ClButton("Stop sending", { closer.close { Near.cancel() } }, variant = ClButtonVariant.Danger, fullWidth = true)
            } else {
                ClText(S.stopT, Cl.Roles.modalTitle); ClText(S.f(S.stopS, "done" to got), Cl.Roles.body, ClTone.Secondary)
                ClButton(S.stopKeep, { closer.close { Near.cancel(); keepArrivedLater(scope) } }, fullWidth = true)
                ClButton(S.stopDiscard, { closer.close { runCatching { Core.engine.nearIncomingDiscard() }; Near.cancel() } }, variant = ClButtonVariant.Danger, fullWidth = true)
            }
            ClButton(S.stopGoOn, { closer.close {} }, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}
private fun keepArrivedLater(scope: CoroutineScope) = keepArrived(scope)

// ── Settings › Storage › Move your history (F) ───────────────────────────────────────────────────────────────────────

@Composable
fun MoveHistoryCard(onRestoreFile: () -> Unit) {
    SdCard(S.fCard) {
        SdRow(S.fTransferT, info = S.fTransferV, icon = NearIcons.Smartphone, first = true, control = { ClButton(S.fTransferBtn, { NearNav.pick.value = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) })
        SdRow(S.fFileT, value = S.fFileV, icon = ClIcons.Backup, control = { ClButton(S.fFileBtn, onRestoreFile, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) })
    }
}

/** DEV gallery only: canned devices for the picker (null in every real run, the page then loads the account's devices). */
class PickFixture(val devices: List<uniffi.cl_ffi.DeviceFfi>?, val online: Set<String>, val picked: String?, val loadFailed: Boolean = false, val slow: Boolean = false)
object NearPickGallery { val fixture = MutableStateFlow<PickFixture?>(null) }

/**
 * F-pick / F-wait / every end of the request as one page (opened from Settings › Storage, the sign-in history step and the "Only" banner).
 * Loading, error (with Try again), empty (with restore) and list states; the list rows are whole-row targets (>= 64 dp).
 */
@Composable
fun NearPickPage(onClose: () -> Unit) {
    val s by Near.state.collectAsState()
    val fixture by NearPickGallery.fixture.collectAsState()
    var devices by remember { mutableStateOf<List<uniffi.cl_ffi.DeviceFfi>?>(null) }
    var loadFailed by remember { mutableStateOf(false) }
    var online by remember { mutableStateOf<Set<String>>(emptySet()) }
    // The device asked survives the page being rebuilt (see the note on leaving composition below).
    var picked by remember { mutableStateOf<String?>(Near.ownTargetId.takeIf { Near.state.value.role == "own_receiver" && isLive(Near.state.value.phase) }) }
    var err by remember { mutableStateOf<String?>(null) }
    var reload by remember { mutableStateOf(0) }
    var restore by remember { mutableStateOf(false) }
    LaunchedEffect(reload, fixture) {
        fixture?.let { f -> devices = f.devices; online = f.online; picked = f.picked; loadFailed = f.loadFailed; return@LaunchedEffect }
        loadFailed = false; devices = null
        val r = runCatching { withContext(Dispatchers.IO) { Core.engine.devices() } }
        if (r.isFailure) { loadFailed = true; return@LaunchedEffect }
        devices = r.getOrThrow().filter { !it.current }
        runCatching { withContext(Dispatchers.IO) { chat.cipherline.nativeapp.ui.apiObj("GET", "/devices/presence") } }.onSuccess { o ->
            val a = o.optJSONArray("devices"); val set = HashSet<String>(); if (a != null) for (i in 0 until a.length()) a.optJSONObject(i)?.let { if (it.optBoolean("connected")) set += it.optString("device_id") }; online = set }
    }
    // xfer-bg: the page LEAVING COMPOSITION no longer withdraws the request. It leaves composition for reasons the person did not choose: the
    // app lock covering the app on return from the authenticator app (NearHost is not composed under the lock), the activity being recreated
    // in the background. Only Back (top bar, system back, swipe-back: NearHost's onBack) and Cancel withdraw a waiting request; a transfer
    // that has begun carries on under the banner, as before.
    val screen = screenFor(s.phase)
    // The other device said yes: the banner takes over (progress, pause / resume, cancel, keep what arrived), like desktop's picker.
    LaunchedEffect(s.role, screen) { if (picked != null && s.role == "own_receiver" && ownTransferBegun(s.phase)) onClose() }
    val own = s.role == "own_receiver"
    val dev = devices?.firstOrNull { it.deviceId == picked }
    val name = cleanLabel(dev?.deviceName).ifBlank { "your other device" }
    val ask = { id: String -> picked = id; err = null; Near.ownTargetId = id; Near.ownTarget = cleanLabel(devices?.firstOrNull { it.deviceId == id }?.deviceName).ifBlank { null }; Near.start(NearStart.OwnRequest(id)) { err = it } }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar(S.fPickTitle, onBack = { if (own && ownAskPending(s.phase)) Near.cancel(); onClose() })
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            when {
                own && (screen == NearScreen.Refused || screen == NearScreen.Failed || screen == NearScreen.Expired) -> {
                    val (title, body) = when (ownAskEnd(screen, s.refusal, s.failure)) {
                        OwnAskEnd.NoNetwork -> S.f(S.fNonetTitle, "device" to name) to S.fNonetBody
                        OwnAskEnd.TimedOut -> S.f(S.fNoanswerTitle, "device" to name) to S.f(S.fNoanswerBody, "device" to name)
                        OwnAskEnd.Declined -> S.f(S.fDeclinedTitle, "device" to name) to S.f(S.fDeclined, "device" to name)
                        OwnAskEnd.Busy -> S.f(S.fBusyTitle, "device" to name) to S.f(S.fBusy, "device" to name)
                        OwnAskEnd.EarlierRequest -> S.f(S.fEarlierTitle, "device" to name) to S.f(S.fEarlier, "device" to name)
                        OwnAskEnd.Stopped -> S.f(S.fStoppedTitle, "device" to name) to S.f(S.fStoppedBody, "device" to name)
                        OwnAskEnd.Failed -> S.fFailedTitle to S.fFailedBody
                    }
                    Spacer(Modifier.height(8.dp))
                    CalmHeader(title, body, broken = true, left = NearIcons.Smartphone, right = platformIcon(dev?.platform))
                    Spacer(Modifier.height(4.dp))
                    ClButton(S.tryAgain, { val id = picked; Near.cancel(); if (id != null) ask(id) }, fullWidth = true, enabled = picked != null)
                    ClButton(S.fOtherDevice, { Near.cancel(); picked = null }, variant = ClButtonVariant.Ghost, fullWidth = true)
                }
                own && isLive(s.phase) -> WaitPanel(name, dev?.platform, fixture?.slow == true)
                loadFailed -> {
                    HintRow(S.fPickError, ClIcons.Warning)
                    ClButton(S.tryAgain, { reload++ }, fullWidth = true, icon = ClIcons.Refresh)
                }
                devices == null -> Box(Modifier.fillMaxWidth().padding(top = 48.dp), contentAlignment = Alignment.Center) {
                    androidx.compose.material3.CircularProgressIndicator(Modifier.size(28.dp).semantics { contentDescription = "Loading your devices" }, color = Cl.Colors.lume, strokeWidth = 2.5.dp)
                }
                devices!!.isEmpty() -> {
                    Spacer(Modifier.height(8.dp))
                    CalmHeader(S.fCard, S.fPickNone, broken = true)
                    ClButton(S.fPickRestore, { restore = true }, fullWidth = true, icon = ClIcons.Backup)
                }
                else -> {
                    HintRow(S.fPickNet, NearIcons.Wifi)
                    ClText(S.fPickSub, Cl.Roles.bodySm, ClTone.Secondary)
                    SdCard {
                        val today = java.time.LocalDate.now()
                        devices!!.forEachIndexed { i, d ->
                            val live = d.deviceId in online
                            val on = pickerSelectable(d.platform, live)
                            DeviceRow(d, live, on, first = i == 0, today = today) { ask(d.deviceId) }
                        }
                    }
                    err?.let { HintRow(it, ClIcons.Warning) }
                    ClButton(S.fPickRestore, { restore = true }, variant = ClButtonVariant.Ghost, fullWidth = true, icon = ClIcons.Backup)
                }
            }
        }
    }
    if (restore) chat.cipherline.nativeapp.ui.BackupRestoreSheet(onDone = { restore = false })
}

/** One of the account's other devices: the whole row is the target (>= 64 dp), a chevron says it opens the next step. */
@Composable
private fun DeviceRow(d: uniffi.cl_ffi.DeviceFfi, live: Boolean, on: Boolean, first: Boolean, today: java.time.LocalDate, onClick: () -> Unit) {
    val title = cleanLabel(d.deviceName).ifBlank { "Unknown device" }
    val sub = if (live) S.f(S.fPickOnline, "platform" to platformName(d.platform)) else S.f(S.fPickOffline, "platform" to platformName(d.platform), "date" to lastActiveText(d.lastActiveOn ?: d.lastSeenAt, today))
    val note = if (live) null else if (on) S.fPickPhoneNote else S.fPickOfflineNote
    Column(Modifier.fillMaxWidth()) {
        if (!first) Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border.copy(alpha = 0.5f)))
        Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).clickable(enabled = on, role = androidx.compose.ui.semantics.Role.Button, onClickLabel = S.fTransferBtn, onClick = onClick)
            .graphicsLayer { alpha = if (on) 1f else 0.5f }.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Box(Modifier.size(40.dp).background(Cl.Colors.surface, RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) {
                ClIcon(platformIcon(d.platform), 20.dp, Cl.Colors.lume)
                if (live) Box(Modifier.align(Alignment.BottomEnd).padding(3.dp).size(9.dp).background(Cl.Colors.ok, CircleShape).border(1.5.dp, Cl.Colors.deep, CircleShape))
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                ClText(title, Cl.Roles.rowTitle, maxLines = 1)
                ClText(sub, Cl.Roles.caption, ClTone.Secondary, maxLines = 2)
                if (note != null) ClText(note, Cl.Roles.caption, ClTone.Tertiary)
            }
            if (on) ClIcon(ClIcons.ChevronRight, 18.dp, Cl.Colors.faint)
        }
    }
}

/** F-wait: what to do on the other device, a live indicator, and after 20 s the "nothing yet?" hint (also the too-old case). */
@Composable
private fun WaitPanel(name: String, platform: String?, forceSlow: Boolean) {
    var slow by remember { mutableStateOf(forceSlow) }
    LaunchedEffect(Unit) { delay(20_000); slow = true }
    Spacer(Modifier.height(8.dp))
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        DevicePair(NearIcons.Smartphone, platformIcon(platform), broken = false, live = true)
        ClText(S.f(S.fWaitTitle, "device" to name), Cl.Roles.display, align = TextAlign.Center, modifier = Modifier.padding(top = 4.dp).semantics { heading() })
        ClRich(S.f(S.fWaitBody, "device" to name), Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp), modifier = Modifier.padding(top = 4.dp)) {
            androidx.compose.material3.CircularProgressIndicator(Modifier.size(16.dp), color = Cl.Colors.lume, strokeWidth = 2.dp)
            ClText(S.f(S.fWaitSending, "device" to name), Cl.Roles.bodySm, ClTone.Secondary)
        }
    }
    if (slow) HintRow(S.f(S.fWaitSlow, "device" to name), ClIcons.Info)
    ClButton(S.cancel, { Near.cancel() }, variant = ClButtonVariant.Ghost, fullWidth = true)
}

/** F-sender: another of this account's devices asked for this phone's history. Who asks, what goes, how it goes, then the biometric gate. */
@Composable
fun NearOwnSenderHost() {
    val s by Near.state.collectAsState()
    if (s.role != "own_sender" || s.phase != "awaiting_approval") return
    val ctx = LocalContext.current
    val device = s.peerLabel ?: "Another device"
    var attach by remember { mutableStateOf(true) }
    val gate = remember { ApproveGate.mode(ctx) }
    val offer = s.offer
    ClSheet(onDismiss = { Near.deny() }) { closer ->
        ObscuredTouchGuard()
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 6.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Box(Modifier.fillMaxWidth().padding(top = 4.dp), contentAlignment = Alignment.Center) { DevicePair(NearIcons.Smartphone, platformIcon(s.peerPlatform), live = true) }
            ClText(S.f(S.fSndTitle, "device" to device), Cl.Roles.modalTitle, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().semantics { heading() })
            ClText(if (s.peerPlatform == null) S.f(S.fSndBodyPlain, "device" to device) else S.f(S.fSndBody, "device" to device, "platform" to platformName(s.peerPlatform)), Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth())
            if (offer != null && offer.available) {
                val attBytes = (offer.totalBytes.toLong() - offer.textBytes.toLong()).coerceAtLeast(0)
                SdCard(S.fSndWhat) {
                    SdRow(S.fSndMsgs, icon = ClIcons.Chat, value = "%,d".format(offer.messages.toLong()), first = true)
                    SdRow(S.fSndAtt, icon = ClIcons.Attach, value = if (offer.attachments == 0u) "None" else if (attach) "${"%,d".format(offer.attachments.toLong())} · ${fmtBytes(attBytes)}" else "Not included", control = { ClToggle(attach, { attach = it }) })
                    SdRow(S.fSndExtras, icon = ClIcons.Emoji, value = S.fSndIncluded)
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    ClText("Total", Cl.Roles.bodySm, ClTone.Secondary); ClText(fmtBytes((if (attach) offer.totalBytes else offer.textBytes).toLong()), Cl.Roles.bodyStrong)
                }
            } else Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                androidx.compose.material3.CircularProgressIndicator(Modifier.size(16.dp), color = Cl.Colors.lume, strokeWidth = 2.dp); ClText(S.fSndSizing, Cl.Roles.bodySm, ClTone.Secondary)
            }
            HintRow(S.f(S.fSndHow, "device" to device), NearIcons.Wifi)
            if (s.message == "biometric_failed") HintRow(S.apBioFail, ClIcons.Warning)
            if (gate == ApproveGate.Mode.None) HintRow(S.apNoGate, ClIcons.Lock) else ClText(S.fSndGate, Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth())
            ClButton(S.fSndBtn, { Near.approve(true, attach) }, fullWidth = true, enabled = gate != ApproveGate.Mode.None && offer?.available == true && !s.biometricPending, loading = s.biometricPending, icon = ClIcons.Lock)
            ClButton(S.notNow, { Near.deny() }, variant = ClButtonVariant.Ghost, fullWidth = true, enabled = !s.biometricPending)
        }
    }
}
