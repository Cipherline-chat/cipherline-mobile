package chat.cipherline.nativeapp.ui

import android.app.ActivityManager
import android.content.Context
import android.hardware.camera2.CameraManager
import android.hardware.display.DisplayManager
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.draw.clip
import chat.cipherline.nativeapp.BuildConfig
import chat.cipherline.nativeapp.calls.CallManager
import chat.cipherline.nativeapp.core.ApiEnv
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.rememberClSheet
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import uniffi.cl_ffi.BetaProfileInputFfi
import uniffi.cl_ffi.ReportInputFfi
import java.util.Locale

// Closed-beta diagnostics (desktop `diagnostics/BetaDiagnosticsHost`, `BetaDiagnosticsSetting`,
// `CallRatingCard`, `utils/betaDiagnostics/*`; core `cl_sync::beta_diag`).
//
// WHAT IS SENT, WHEN
//   Only while ALL of: the server says `beta_diagnostics: true` (GET /client-status, read by the
//   client gate), the person switched "Share beta diagnostics" ON (opt-in, off by default, per
//   account on this phone), and someone is signed in. Then, automatically:
//     • failure reports — scrubbed codes and counts (a failed send, an undecryptable message, a
//       dropped / reconnecting / one-way call, a freeze, high memory, an unhandled error's name and
//       code locations), never message content, names or who you talk to;
//     • one device profile per app session — Android version, CPU class + cores, memory bucket,
//       display / audio-device / camera COUNTS, network type, language;
//     • one quality summary per call — round trip, loss, jitter, codecs, reconnects, in buckets.
//   The ONE thing that is sent with sharing OFF: a call rating the person submits on the post-call
//   card, together with that call's quality summary (desktop's stated exception). Closing the card
//   sends nothing.
// Nothing is sent signed out, and a build the server does not know yet is dropped quietly.

/** Cheap, process-wide handle the rest of the app reports through. Never throws. */
object BetaDiag {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** The post-call rating card waiting to be shown (shown only when the app is on screen and no call is ringing). */
    data class Card(val held: Boolean, val at: Long)
    val card = MutableStateFlow<Card?>(null)

    /** Cached by the host so hot paths (frame callbacks) can skip the JNI hop while collection is off. */
    @Volatile var active = false

    /** Report one event. `detail` = enums / numbers / bools only (anything else is dropped by the core). */
    fun report(kind: String, detail: Map<String, Any?>? = null, message: String? = null) {
        scope.launch {
            runCatching {
                val d = detail?.let { m -> JSONObject().also { o -> m.forEach { (k, v) -> if (v != null) o.put(k, v) } }.toString() }
                if (uniffi.cl_ffi.betaReport(kind, d, message)) Core.engine.betaFlush()
            }
        }
    }

    /** The call just ended: the core queues the summary (sharing on) and decides the 25th-call card. */
    fun callEnded(now: Long) {
        scope.launch {
            runCatching {
                val e = Core.engine.betaCallEnd(now)
                if (e.showCard) card.value = Card(e.held, now)
                Core.engine.betaFlush()
            }
        }
    }

    /** Dev builds only (never on the stable channel): make the next eligible call the 25th. */
    val devBuild: Boolean get() = !BuildConfig.API_BASE.contains("cipherline.chat")
}

// ── device profile ─────────────────────────────────────────────────────────────────────────────

/** Coarse hardware class only — counts, buckets, no serial, no account, no handset name, no list of devices. */
internal fun betaProfile(context: Context): BetaProfileInputFfi {
    val am = context.getSystemService(ActivityManager::class.java)
    val mem = ActivityManager.MemoryInfo().also { am?.getMemoryInfo(it) }
    val sha = BuildConfig.GIT_SHA
    val soc = if (Build.VERSION.SDK_INT >= 31) listOf(Build.SOC_MANUFACTURER, Build.SOC_MODEL).filter { it.isNotBlank() && !it.equals("unknown", true) }.joinToString(" ") else ""
    val emulated = Build.HARDWARE.equals("ranchu", true) || Build.HARDWARE.equals("goldfish", true)
    val audio = context.getSystemService(AudioManager::class.java)
    val cm = context.getSystemService(ConnectivityManager::class.java)
    val caps = runCatching { cm?.getNetworkCapabilities(cm.activeNetwork) }.getOrNull()
    val network = when {
        caps == null -> "unknown"
        caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
        caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
        caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
        else -> "unknown"
    }
    return BetaProfileInputFfi(
        osVersion = "${Build.VERSION.RELEASE}(sdk${Build.VERSION.SDK_INT})",
        buildCommit = if (Regex("^[0-9a-f]{7,40}$").matches(sha)) sha else "unknown",
        arch = Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown",
        cpuModelClass = soc.ifBlank { Build.HARDWARE },
        cpuCores = Runtime.getRuntime().availableProcessors().toUInt(),
        ramGb = mem.totalMem / 1_073_741_824.0,
        gpuVendor = "unknown",
        gpuRenderer = "unknown",
        gpuAccel = !emulated,
        displays = runCatching { context.getSystemService(DisplayManager::class.java).displays.size }.getOrDefault(1).toUInt(),
        maxScaleFactor = context.resources.displayMetrics.density.toDouble(),
        audioInputs = runCatching { audio.getDevices(AudioManager.GET_DEVICES_INPUTS).count { it.type != AudioDeviceInfo.TYPE_TELEPHONY } }.getOrDefault(0).toUInt(),
        audioOutputs = runCatching { audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS).count { it.type != AudioDeviceInfo.TYPE_TELEPHONY } }.getOrDefault(0).toUInt(),
        cameraCount = runCatching { context.getSystemService(CameraManager::class.java).cameraIdList.size }.getOrDefault(0).toUInt(),
        networkType = network,
        locale = Locale.getDefault().language,
    )
}

// ── host ───────────────────────────────────────────────────────────────────────────────────────

private var betaWasActive = false
private var betaMemHigh = false
private const val FLUSH_MS = 60_000L
private const val MEMORY_POLL_MS = 60_000L
private const val MEMORY_HIGH_MB = 1024
private const val WS_CHURN_WINDOW_MS = 10 * 60_000L
private const val WS_CHURN_THRESHOLD = 5

/**
 * Mounted once for the signed-in app (MainActivity): opens the core's signed-in gate (and closes it on
 * sign-out), keeps the per-minute flush, sends the device profile when collection turns on, watches
 * memory and socket churn, files the previous launch's crash as an `unhandled_error`, and shows the
 * post-call rating card. It does nothing while collection is off.
 */
@Composable
fun BetaDiagnosticsHost() {
    val context = LocalContext.current
    DisposableEffect(Unit) {
        runCatching { Core.engine.betaStart(ApiEnv.APP_VERSION, "android") }
        onDispose { BetaDiag.active = false; BetaDiag.card.value = null; runCatching { Core.engine.betaStop() } }
    }
    // Mirror the gates; send the profile the moment collection turns on (once per activation = once per session unless toggled).
    WhileStarted {
        // Hoisted: `was` must survive the loop being restarted by a trip to the background (else the profile would be re-sent on every return).
        var was = betaWasActive
        while (true) {
            val st = runCatching { uniffi.cl_ffi.betaState() }.getOrNull()
            val now = st?.active == true
            BetaDiag.active = now
            if (now && !was) {
                withContext(Dispatchers.IO) {
                    runCatching { Core.engine.betaSendProfile(betaProfile(context)) }
                    reportPreviousCrash(context)
                    runCatching { Core.engine.betaFlush() }
                }
            }
            was = now; betaWasActive = now
            delay(2_000)
        }
    }
    WhileStarted { while (true) { delay(FLUSH_MS); if (BetaDiag.active) withContext(Dispatchers.IO) { runCatching { Core.engine.betaFlush() } } } }
    // Memory: one event when the process crosses the line, none again until it comes back under.
    WhileStarted {
        var high = betaMemHigh
        while (true) {
            delay(MEMORY_POLL_MS)
            if (!BetaDiag.active) continue
            val mb = (android.os.Debug.getPss() / 1024).toInt()
            if (mb >= MEMORY_HIGH_MB && !high) BetaDiag.report("memory_high", mapOf("mb" to mb, "scope" to "process"))
            high = mb >= MEMORY_HIGH_MB; betaMemHigh = high
        }
    }
    // Socket churn: 5 drops inside 10 minutes.
    LaunchedEffect(Unit) {
        val drops = ArrayDeque<Long>()
        var last: String? = null
        Core.connection.collect { st ->
            val label = st
            // Open -> Reconnecting is ONE drop (the attempt counter inside the label changes while it stays down).
            if (BetaDiag.active && last == "Open" && label.startsWith("Reconnecting")) {
                val now = System.currentTimeMillis()
                drops.addLast(now); while (drops.isNotEmpty() && now - drops.first() > WS_CHURN_WINDOW_MS) drops.removeFirst()
                if (drops.size >= WS_CHURN_THRESHOLD) { BetaDiag.report("ws_churn", mapOf("reconnects_10m" to drops.size)); drops.clear() }
            }
            last = label
        }
    }
    RatingCardHost()
}

/** The crash the previous launch kept (ui/Diagnostics.kt): its class name and code locations, as one `unhandled_error`. */
private fun reportPreviousCrash(context: Context) {
    val c = CrashReporter.pending(context) ?: return
    val prefs = context.getSharedPreferences("beta_diag", Context.MODE_PRIVATE)
    if (prefs.getString("crash_reported", null) == c.occurredAt) return
    prefs.edit().putString("crash_reported", c.occurredAt).apply()
    val top = c.stack.firstOrNull().orEmpty()          // pkg.Class.method(File.kt:12)
    val frame = Regex("\\(([A-Za-z0-9_.-]{1,60}:\\d+)\\)").find(top)?.groupValues?.get(1)
    val fn = top.substringBefore('(').substringAfterLast('.').takeIf { Regex("^[A-Za-z_$][A-Za-z0-9_$]{0,63}$").matches(it) }
    BetaDiag.report(
        "unhandled_error",
        buildMap { put("source", "uncaught"); put("name", c.errorName.take(48)); frame?.let { put("frame", it) }; fn?.let { put("fn", it) } },
        message = "${c.errorName}: ${c.message}",
    )
}

// ── Settings → Advanced → Help & feedback: "Share beta diagnostics" ───────────────────────────────

/**
 * Shown ONLY while the server has beta diagnostics switched on (desktop BetaDiagnosticsSetting):
 * outside the beta there is nothing to share and no toggle to show. Opt-in, default OFF, per account on this phone.
 */
@Composable
internal fun BetaDiagnosticsRow() {
    var serverOn by remember { mutableStateOf(runCatching { uniffi.cl_ffi.betaState().serverEnabled }.getOrDefault(false)) }
    var on by remember { mutableStateOf(runCatching { Core.engine.betaEnabled() }.getOrDefault(false)) }
    WhileStarted { while (true) { serverOn = runCatching { uniffi.cl_ffi.betaState().serverEnabled }.getOrDefault(false); delay(2_000) } }
    if (!serverOn) return
    SdRow(
        "Share diagnostics",
        info = "Sends failure reports (scrubbed codes and counts), your hardware profile and call-quality numbers. Never message content, names or who you talk to; deleted after 30 days.",
        icon = ClIcons.Bug,
        control = { ClToggle(on, { on = it; runCatching { Core.engine.betaSetEnabled(it) } }) },
    )
    if (BetaDiag.devBuild) {
        SdRow("Rating card (dev build)", info = "Makes the next call of 30 s or more show the “How was that call?” card.", icon = ClIcons.Star, control = {
            ClButton("Arm", { runCatching { Core.engine.betaDebugArmRating() } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
    }
}

// ── post-call rating card ───────────────────────────────────────────────────────────────────────

private const val AUTO_DISMISS_MS = 45_000L
/** A card whose call ended longer ago than this when the app comes back is stale: dropped, not shown. */
private const val STALE_MS = 5 * 60_000L

private val STAR_HINT = listOf("", "Bad", "Poor", "Okay", "Good", "Great")
private val TAGS = listOf(
    "echo" to "Echo", "robotic" to "Robotic voice", "cut_out" to "Audio cut out", "one_way" to "Couldn’t hear / be heard", "lag" to "Delay / lag",
    "video_frozen" to "Video froze", "video_blurry" to "Video blurry", "share_problem" to "Screen share issue", "too_quiet" to "Too quiet",
    "too_loud" to "Too loud", "other" to "Something else",
)

/** Shows the card when it is welcome: the app is on screen and no call is ringing or running. Never over an incoming call. */
@Composable
private fun RatingCardHost() {
    val card by BetaDiag.card.collectAsState()
    val call by CallManager.state.collectAsState()
    val waiting by CallManager.waiting.collectAsState()
    val owner = LocalLifecycleOwner.current
    var resumed by remember { mutableStateOf(owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) }
    DisposableEffect(owner) {
        val o = LifecycleEventObserver { _, _ -> resumed = owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) }
        owner.lifecycle.addObserver(o)
        onDispose { owner.lifecycle.removeObserver(o) }
    }
    val c = card ?: return
    if (System.currentTimeMillis() - c.at > STALE_MS) { LaunchedEffect(c) { BetaDiag.card.value = null; runCatching { Core.engine.betaDismissCard() } }; return }
    val calm = call is CallManager.State.Idle && waiting == null
    if (!resumed || !calm) return
    CallRatingSheet(c)
}

private enum class Step { Rate, Thanks, Offer, Sending, Done }

@Composable
private fun CallRatingSheet(card: BetaDiag.Card) {
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val context = LocalContext.current
    val sheet = rememberClSheet(onDismiss = { BetaDiag.card.value = null; runCatching { Core.engine.betaDismissCard() } })
    var rating by remember { mutableIntStateOf(0) }
    var tags by remember { mutableStateOf(setOf<String>()) }
    var step by remember { mutableStateOf(Step.Rate) }
    var touched by remember { mutableStateOf(false) }
    var sent by remember { mutableIntStateOf(0) }
    var waitingOnLimit by remember { mutableStateOf(false) }
    val total = 3

    // Leaves on its own if ignored; stays while the person is mid-rating.
    LaunchedEffect(touched, step) { if (step == Step.Rate && !touched) { delay(AUTO_DISMISS_MS); sheet.close() } }
    LaunchedEffect(step, sent) {
        if (step == Step.Thanks) { delay(1_600); sheet.close() }
        if (step == Step.Done && sent == total) { delay(1_600); sheet.close() }
    }

    ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            val offer = step == Step.Offer || step == Step.Sending || step == Step.Done
            ClText(if (offer) "Send a call quality report?" else "How was that call?", Cl.Roles.title)
            ClText(
                if (offer) "Sorry that call was rough. A report shares call audio, camera and screen share diagnostics from it, never message content."
                else "Your rating is sent with this call’s quality stats. Optional.",
                Cl.Roles.caption, ClTone.Tertiary,
            )
            when (step) {
                Step.Thanks -> Row(Modifier.semantics { liveRegion = LiveRegionMode.Polite }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume); ClText("Thanks — that helps.", Cl.Roles.bodyStrong)
                }
                Step.Offer -> Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                    ClButton("Not now", { sheet.close() }, variant = ClButtonVariant.Ghost, modifier = Modifier.weight(1f))
                    ClButton("Send report", {
                        step = Step.Sending
                        scope.launch {
                            val r = withContext(Dispatchers.IO) { sendCallQualityReports(context, rating, tags.toList()) { n, w -> sent = n; waitingOnLimit = w } }
                            sent = r; step = Step.Done
                        }
                    }, modifier = Modifier.weight(1f))
                }
                Step.Sending -> Column(Modifier.semantics { liveRegion = LiveRegionMode.Polite }) {
                    ClText(if (waitingOnLimit) "Sent $sent of $total. The rest will send automatically in about a minute." else "Sending… $sent of $total", Cl.Roles.body)
                }
                Step.Done -> Column(Modifier.semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (sent == total) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume); ClText("Reports sent. Thank you.", Cl.Roles.bodyStrong)
                    } else {
                        ClText("Sent $sent of $total. The rest couldn’t be sent right now; you can send one from Settings → Report a problem.", Cl.Roles.body)
                        ClButton("Close", { sheet.close() }, variant = ClButtonVariant.Ghost, fullWidth = true)
                    }
                }
                Step.Rate -> {
                    Row(Modifier.fillMaxWidth().semantics { contentDescription = "Call quality, 1 to 5 stars" }, horizontalArrangement = Arrangement.SpaceEvenly) {
                        for (n in 1..5) {
                            val on = n <= rating
                            Box(
                                Modifier.size(52.dp).clickable { rating = n; touched = true }
                                    .semantics { role = Role.RadioButton; selected = rating == n; contentDescription = "$n star${if (n == 1) "" else "s"} — ${STAR_HINT[n]}" },
                                contentAlignment = Alignment.Center,
                            ) { ClIcon(ClIcons.Star, 34.dp, if (on) Cl.Colors.flash else Cl.Colors.muted.copy(alpha = 0.55f)) }
                        }
                    }
                    ClText(if (rating > 0) STAR_HINT[rating] else " ", Cl.Roles.caption, ClTone.Secondary, modifier = Modifier.fillMaxWidth().padding(top = 0.dp))
                    if (rating in 1..4) {
                        ClText("What went wrong? (optional)", Cl.Roles.bodyStrong)
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            TAGS.forEach { (id, label) ->
                                val picked = id in tags
                                Box(
                                    Modifier.defaultMinSize(minHeight = 48.dp).clip(RoundedCornerShape(12.dp)).background(if (picked) Cl.Colors.lume.copy(alpha = 0.18f) else Color0).border(1.dp, if (picked) Cl.Colors.lume else Cl.Colors.border, RoundedCornerShape(12.dp))
                                        .clickable { touched = true; tags = if (picked) tags - id else tags + id }
                                        .semantics { selected = picked; role = Role.Checkbox }.padding(horizontal = 14.dp, vertical = 10.dp),
                                    contentAlignment = Alignment.Center,
                                ) { ClText(label, Cl.Roles.caption) }
                            }
                        }
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth().padding(top = 4.dp)) {
                        ClButton("Not now", { sheet.close() }, variant = ClButtonVariant.Ghost, modifier = Modifier.weight(1f))
                        ClButton("Send", {
                            val r = rating; val t = tags.toList()
                            scope.launch(Dispatchers.IO) { runCatching { Core.engine.betaSubmitRating(r.toUByte(), t) } }
                            step = if (r <= 2) Step.Offer else Step.Thanks
                        }, enabled = rating > 0, modifier = Modifier.weight(1f))
                    }
                }
            }
            Spacer(Modifier.height(4.dp))
        }
    }
}

private val Color0 = androidx.compose.ui.graphics.Color.Transparent

/** Desktop `describeRating`: the rating and the tag enums, nothing typed by anyone. */
internal fun describeRating(rating: Int, tags: List<String>): String =
    "Rated $rating out of 5 right after the call ended." + if (tags.isNotEmpty()) " Reported problems: ${tags.joinToString(", ")}." else ""

/**
 * A LOW rating (1–2) offers the three call reports a person would file by hand — call audio, screen
 * share, camera — through the manual pipeline (trigger `in_call`, each carrying the call's own numbers
 * and event log). Only after Send. The API allows 3 a minute: a 429 waits ~a minute and retries, twice.
 */
private suspend fun sendCallQualityReports(context: Context, rating: Int, tags: List<String>, progress: (Int, Boolean) -> Unit): Int {
    var sent = 0
    progress(0, false)
    for (category in listOf("call_audio", "screen_share", "video_camera")) {
        var attempt = 0
        while (true) {
            val r = runCatching {
                val body = Core.engine.diagBuildReport(ReportInputFfi(perf = emptyList(), category = category, description = describeRating(rating, tags), replyEmail = "", trigger = "in_call", device = deviceInfo(context), crash = null))
                Core.engine.diagSendReport(body)
            }.getOrNull()
            if (r?.ok == true) { sent++; progress(sent, false); break }
            val retryable = r != null && (r.reason == "rate_limited" || r.reason == "offline" || r.reason == "server")
            if (!retryable || attempt >= 2) break
            attempt++
            progress(sent, true)
            delay(if (r?.reason == "rate_limited") 62_000L else 10_000L)
            progress(sent, false)
        }
    }
    return sent
}
