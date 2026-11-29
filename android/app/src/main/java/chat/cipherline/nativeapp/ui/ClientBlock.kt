package chat.cipherline.nativeapp.ui

import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.ApiEnv
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import uniffi.cl_ffi.EngineEventFfi

// The client gate (desktop ClientControlGate / UpdateRequiredScreen / AppSuspendedScreen):
// the server decides (426 below the version floor, 503 APP_SUSPENDED while the environment is
// shut down); this only draws it. Both states are FULL PAGES that block the whole app — no
// dismiss, system back swallowed — and clear by themselves once the server says so.

/** Dev rehearsal file (dev-stack builds only, via DevHooks; always null in staging / prod, where the code and the file name do not exist). */
internal object GateDebug {
    fun read(context: android.content.Context): JSONObject? = chat.cipherline.nativeapp.DevHooks.gateDebug(context)
}

/** What the gate is showing right now. */
internal class GateModel {
    var update by mutableStateOf<Update?>(null)
    var paused by mutableStateOf<Notice?>(null)
    var back by mutableStateOf(false)
    var checking by mutableStateOf(false)
    var nextCheckAt by mutableLongStateOf(0L)
    val kick = Channel<Unit>(Channel.CONFLATED)

    data class Update(val required: String?, val url: String)
    data class Notice(val title: String, val message: String, val until: String?, val since: String?)

    val blocking: Boolean get() = update != null || paused != null || back

    /** Apply one evaluated `/client-status` result (see core `client_status::evaluate_status`). */
    fun apply(r: JSONObject) {
        // Closed-beta diagnostics: the server half of the gate (only a literal true turns it on; absent = off).
        runCatching { uniffi.cl_ffi.betaSetServerEnabled(r.optBoolean("beta_diagnostics", false)) }
        val sd = r.optJSONObject("shutdown")
        update = if (r.optBoolean("below_floor")) Update(r.optString("required_version").takeIf { it.isNotBlank() && it != "null" }, r.optString("update_url")) else null
        paused = sd?.let { Notice(it.optString("title"), it.optString("message"), it.optString("until").takeIf { s -> s.isNotBlank() && s != "null" }, it.optString("since").takeIf { s -> s.isNotBlank() && s != "null" }) }
    }
}

internal fun parseIsoMs(iso: String?): Long? = iso?.let { runCatching { java.time.Instant.parse(it).toEpochMilli() }.getOrNull() }

private fun openUrl(context: android.content.Context, url: String) {
    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}

/** The first of [uris] that something on the phone can open (the Play app, then the web listing; or the website for a sideload). */
private fun openAny(context: android.content.Context, uris: List<String>) {
    for (u in uris) {
        val ok = runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(u)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }.isSuccess
        if (ok) return
    }
}

/**
 * The app's gate host: blocking screens over everything, the banner column under the status bar, the
 * trial / upgrade sheets and the level-up celebration. Wrap the app root once.
 */
@Composable
fun ClientGateHost(signedIn: Boolean, content: @Composable () -> Unit) {
    val context = LocalContext.current
    val model = remember { GateModel() }

    // Poll: boot, every WS (re)connect, 5 min when fine, 30 s → 2 min (jittered) while paused, "Check again".
    // battery-3: WhileStarted: only while the app is on screen (composition outlives a stopped activity: this used to be one HTTP request every
    // 5 minutes, plus one per socket event, for as long as the backgrounded process lived). Coming back to the app polls at once.
    WhileStarted {
        var attempt = 0
        while (true) {
            model.checking = true
            val raw = runCatching {
                val dbg = withContext(Dispatchers.IO) { GateDebug.read(context) }?.optJSONObject("client_status")   // file IO: never on the UI thread
                if (dbg != null) uniffi.cl_ffi.clientStatusEvaluate(dbg.toString(), ApiEnv.APP_VERSION, "android")
                else Core.engine.checkClientStatus(ApiEnv.APP_VERSION, "android")
            }.getOrNull()
            model.checking = false
            if (raw != null) {
                val wasPaused = model.paused != null
                model.apply(JSONObject(raw))
                if (wasPaused && model.paused == null && model.update == null) {
                    // "We're back!" beat, then redial the socket the shutdown dropped.
                    model.back = true
                    runCatching { Core.engine.nudge() }
                    delay(1800)
                    model.back = false
                }
                if (model.paused == null) attempt = 0
            }
            val wait = if (model.paused != null) uniffi.cl_ffi.clientPollDelayMs(attempt++.toUInt(), Math.random()).toLong() else 5 * 60_000L
            model.nextCheckAt = System.currentTimeMillis() + wait
            withTimeoutOrNull(wait) { model.kick.receive() }
        }
    }
    LaunchedEffect(Unit) {
        Core.events.collect { e ->
            when (e) {
                // The gateway closed with 4426: the version floor moved under a running app.
                is EngineEventFfi.UpgradeRequired -> { if (model.update == null) model.update = GateModel.Update(null, UpdateTarget.WEBSITE); model.kick.trySend(Unit) }
                is EngineEventFfi.Connection -> model.kick.trySend(Unit)
                // Admin kill switch: the gateway sends `app:suspended` then closes (4503); re-check now rather than wait for the poll.
                is EngineEventFfi.Live -> if (e.name == "app:suspended") model.kick.trySend(Unit)
                else -> {}
            }
        }
    }

    val banners = rememberBannerHost(signedIn, model)
    // usability2 #1: every top banner (billing / announcements here, device trust from DeviceTrustHost
    // through TopBannerSlot) lives in ONE slot under the status bar that PUSHES the pages down — a
    // banner never floats over a page's title or search. Two or more stack; the slot is capped at
    // 40 % of the screen and scrolls past that, so the app below always keeps most of the screen.
    val extra by TopBannerSlot.content.collectAsState()
    val moment by TopBannerSlot.moment.collectAsState()
    // Not over a full-screen call (ringing, securing, in a call and not minimised): the call page is
    // the whole screen, and a banner on top pushed its header and stage down.
    val callState by chat.cipherline.nativeapp.calls.CallManager.state.collectAsState()
    val callMin by chat.cipherline.nativeapp.calls.CallManager.minimized.collectAsState()
    val callFull = signedIn && callState !is chat.cipherline.nativeapp.calls.CallManager.State.Idle &&
        !(callState is chat.cipherline.nativeapp.calls.CallManager.State.InCall && callMin)
    // …nor while the keyboard is up: typing needs the whole (already halved) screen — with the slot
    // showing, a reply left no room at all for the thread and the composer. It comes back on close.
    @OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
    val imeUp = WindowInsets.isImeVisible
    val conn = rememberConnectivity(signedIn, suspended = model.paused != null)   // ui/Connectivity.kt: offline strip + "Back online" note
    val nearBanner = chat.cipherline.nativeapp.near.bannerVisible(chat.cipherline.nativeapp.near.Near)
    val slotShown = !model.blocking && !callFull && !imeUp && (banners.showing || (signedIn && nearBanner) || (signedIn && (extra != null || moment != null)) || (signedIn && conn.offline))
    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        Column(Modifier.fillMaxSize()) {
            androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxWidth()) {
                val cap = maxHeight * 0.4f
                androidx.compose.animation.AnimatedVisibility(
                    slotShown,
                    enter = androidx.compose.animation.expandVertically(androidx.compose.animation.core.tween(Cl.Timings.press.toInt() * 2)) + androidx.compose.animation.fadeIn(),
                    exit = androidx.compose.animation.shrinkVertically(androidx.compose.animation.core.tween(Cl.Timings.press.toInt() * 2)) + androidx.compose.animation.fadeOut(),
                ) {
                    Column(
                        Modifier.fillMaxWidth().background(Cl.Colors.abyss).statusBarsPadding()
                            .heightIn(max = cap).verticalScroll(rememberScrollState()),
                    ) {
                        // Device-trust first: "a device you never confirmed receives every message"
                        // outranks a trial countdown or an announcement.
                        if (signedIn && !model.blocking && conn.offline) OfflineStrip()
                        if (signedIn && !model.blocking) chat.cipherline.nativeapp.near.NearBanners()
                        if (signedIn && !model.blocking) extra?.invoke()
                        if (!model.blocking) banners.Host()
                        if (signedIn && !model.blocking) moment?.invoke()
                    }
                }
            }
            // The banner slot already sits under the status bar: pages below must not pad for it twice.
            Box(Modifier.weight(1f).fillMaxWidth().let { if (slotShown) it.consumeWindowInsets(WindowInsets.statusBars) else it }) { content() }
        }
        if (signedIn && !model.blocking) SeasonalLayer()   // SOC-097: marine snow, 1 Dec - 6 Jan, off under Reduce Motion
        if (signedIn && !model.blocking && !ScreenLock.isLocked()) GateOverlays()   // M-2: its sheets must not open above the lock
        if (signedIn && !model.blocking && !callFull) BackOnlineToast(conn.note, onDismiss = { conn.dismissNote() })
        when {
            model.update != null -> {
                val installer = remember(context) { UpdateTarget.installerOf(context) }
                val web = LinkGuard.updateUrl(model.update!!.url) ?: UpdateTarget.WEBSITE
                UpdateRequiredScreen(model.update!!, fromPlay = UpdateTarget.fromPlay(installer), onPrimary = { openAny(context, UpdateTarget.primary(installer, web)) }, onWebsite = { openUrl(context, UpdateTarget.WEBSITE) })
            }
            model.paused != null || model.back -> SuspendedScreen(model, onCheckAgain = { model.kick.trySend(Unit) })
        }
    }
}

// ── blocking screens ─────────────────────────────────────────────────────────────────────────────

@Composable
private fun BlockPage(tone: Color, icon: ClIconData, eyebrow: String, title: String, body: String, content: @Composable () -> Unit) {
    BackHandler(true) {}   // the whole app is blocked: system back must not reach it
    Box(
        Modifier.fillMaxSize().background(Cl.Colors.abyss)
            .pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent() } }   // inert beneath
            .statusBarsPadding().navigationBarsPadding(),
    ) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 28.dp, vertical = 24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
            Box(Modifier.size(84.dp).background(tone.copy(alpha = 0.12f), CircleShape).border(1.dp, tone.copy(alpha = 0.35f), CircleShape), contentAlignment = Alignment.Center) {
                ClIcon(icon, 34.dp, tone)
            }
            Column(Modifier.padding(top = 22.dp).semantics { liveRegion = LiveRegionMode.Polite }, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClText(eyebrow, Cl.Roles.sectionHeader, color = tone, uppercase = true, align = TextAlign.Center)
                ClText(title, Cl.Roles.display, align = TextAlign.Center)
                ClText(body, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
            }
            content()
        }
    }
}

@Composable
private fun VersionChip(label: String, value: String, target: Boolean) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.background(if (target) Cl.Colors.lumeTint else Cl.Colors.surface, shape).border(1.dp, if (target) Cl.Colors.lume.copy(alpha = 0.4f) else Cl.Colors.border, shape).padding(horizontal = 16.dp, vertical = 10.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        ClText(label, Cl.Roles.timestamp, ClTone.Tertiary, uppercase = true)
        ClText(value, Cl.Roles.monoStrong, if (target) ClTone.Accent else ClTone.Body)
    }
}

/** Desktop UpdateRequiredScreen, mobile form: the primary action opens the store listing. */
@Composable
internal fun UpdateRequiredScreen(u: GateModel.Update, fromPlay: Boolean, onPrimary: () -> Unit, onWebsite: () -> Unit) {
    BlockPage(Cl.Colors.lume, ClIcons.Upload, "Update required", "Time for a quick update",
        "This version of Cipherline can’t connect anymore — a newer one is required to keep you safe. Your messages and keys stay on this device.") {
        Row(Modifier.padding(top = 22.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            VersionChip("Installed", ApiEnv.APP_VERSION, false)
            ClIcon(ClIcons.ChevronRight, 18.dp, Cl.Colors.faint)
            VersionChip("Required", u.required?.let { "$it+" } ?: "Latest", true)
        }
        Column(Modifier.padding(top = 26.dp).fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
            ClButton("Update now", onPrimary, Modifier.fillMaxWidth(), size = ClButtonSize.Lg, icon = ClIcons.External)
            // A Play install updates through Play; the website download stays for a sideloaded install (UpdateTarget).
            if (!fromPlay) Row(Modifier.clickable(onClick = onWebsite).padding(vertical = 10.dp, horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClText("Having trouble? Download from cipherline.chat", Cl.Roles.caption, ClTone.Accent, align = TextAlign.Center)
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClIcon(ClIcons.ShieldCheck, 13.dp, Cl.Colors.faint)
                ClText("Updates are signed by Cipherline and verified before they install.", Cl.Roles.timestamp, ClTone.Tertiary, align = TextAlign.Center)
            }
        }
    }
}

private fun fmtWhen(iso: String?): String? {
    val ms = parseIsoMs(iso) ?: return null
    val z = java.time.ZoneId.systemDefault()
    val t = java.time.Instant.ofEpochMilli(ms).atZone(z)
    val same = t.toLocalDate() == java.time.LocalDate.now(z)
    return t.format(java.time.format.DateTimeFormatter.ofPattern(if (same) "h:mm a" else "EEE, MMM d, h:mm a"))
}

/** Desktop AppSuspendedScreen: "Temporarily paused" + auto re-check + "Check again", then "We're back!". */
@Composable
internal fun SuspendedScreen(model: GateModel, onCheckAgain: () -> Unit) {
    val back = model.back
    val n = model.paused
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) { while (true) { delay(1000); now = System.currentTimeMillis() } }
    val tone = if (back) Cl.Colors.ok else Cl.Colors.glow
    BlockPage(tone, if (back) ClIcons.Success else ClIcons.Clock, if (back) "Back online" else "Temporarily paused",
        if (back) "We’re back!" else n?.title ?: "", if (back) "Picking up right where you left off…" else n?.message ?: "") {
        if (!back && n != null) {
            val until = fmtWhen(n.until); val since = fmtWhen(n.since)
            if (until != null || since != null) Row(Modifier.padding(top = 20.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                until?.let {
                    val ms = parseIsoMs(n.until)!! - now
                    val eta = uniffi.cl_ffi.clientFormatEta(ms)
                    InfoChip("Expected back", it, eta)
                }
                since?.let { InfoChip("Paused since", it, null) }
            }
            val secs = ((model.nextCheckAt - now) / 1000).coerceAtLeast(0)
            ClText(
                if (model.checking) "Checking whether we’re back…" else if (model.nextCheckAt > 0) "This screen clears by itself — next check in ${secs}s" else "This screen clears by itself when we’re back",
                Cl.Roles.caption, ClTone.Tertiary, Modifier.padding(top = 22.dp), align = TextAlign.Center,
            )
            ClButton(if (model.checking) "Checking…" else "Check again", onCheckAgain, Modifier.padding(top = 14.dp).fillMaxWidth(), size = ClButtonSize.Lg, enabled = !model.checking, loading = model.checking)
            Row(Modifier.padding(top = 18.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClIcon(ClIcons.ShieldCheck, 13.dp, Cl.Colors.faint)
                ClText("Your messages and encryption keys stay safe on this device.", Cl.Roles.timestamp, ClTone.Tertiary, align = TextAlign.Center)
            }
        }
    }
}

@Composable
private fun InfoChip(label: String, value: String, sub: String?) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(horizontal = 14.dp, vertical = 10.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        ClText(label, Cl.Roles.timestamp, ClTone.Tertiary, uppercase = true)
        ClText(value, Cl.Roles.rowTitle, align = TextAlign.Center)
        sub?.let { ClText(it, Cl.Roles.timestamp, ClTone.Warm) }
    }
}

/**
 * The banner slot's second source: the device-trust banners (DeviceTrustHost publishes its column
 * here instead of drawing it over the page). One writer at a time; null = nothing to show.
 */
object TopBannerSlot {
    val content = kotlinx.coroutines.flow.MutableStateFlow<(@Composable () -> Unit)?>(null)
    /** A short-lived moment (the received high five): shown under the status bar, pushing the pages down, never over a header. */
    val moment = kotlinx.coroutines.flow.MutableStateFlow<(@Composable () -> Unit)?>(null)
}
