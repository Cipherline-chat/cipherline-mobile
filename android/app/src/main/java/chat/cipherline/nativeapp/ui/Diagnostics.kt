package chat.cipherline.nativeapp.ui

import android.app.ActivityManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import chat.cipherline.nativeapp.BuildConfig
import chat.cipherline.nativeapp.core.ApiEnv
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.PushPage
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone
import chat.cipherline.nativeapp.design.rn
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import uniffi.cl_ffi.CrashFfi
import uniffi.cl_ffi.DeviceInfoFfi
import uniffi.cl_ffi.ReportInputFfi
import java.io.File
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter

// Settings → Advanced: Help & feedback (Report a problem, automatic crash reports), Troubleshooting
// logs (delivery diagnostics) and About (version, source commit, what's new, licences, legal).
// Desktop: `diagnostics/ReportProblemModal`, `ReportProblemCard`, `CrashPrompt`, `autoSend.ts`,
// `deliveryDiagnostics.ts`, AdvancedSettings.
//
// WHAT A REPORT HOLDS (shown to the person before anything is sent, and the same text is what is
// uploaded or shared — core `diagnostics.rs`):
//   app version + build commit, Android version, CPU type + core count, memory size; notification
//   and storage switches as on/off values and choices only (never keywords, names or chats); up to
//   20 recent app errors (failed sends and similar) with personal details removed; for a crash the
//   error name, a short message and the code locations; what the person typed, with emails, links,
//   ids and long codes replaced.
// NEVER: message content, keys, tokens, names, who talks to whom, files, contacts, IP address.

// ── crash capture ──────────────────────────────────────────────────────────────────────────────

/**
 * Uncaught Kotlin / Java exceptions are written to a small file before the process dies, so the
 * next launch can offer to report them. Only the exception class, a short message and code
 * locations are kept (the core scrubs them again when the report is built). Native (Rust) aborts
 * and ANRs are not captured here.
 */
object CrashReporter {
    private fun file(c: Context) = File(c.filesDir, "crash/pending.json")
    private val stamp = DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'").withZone(ZoneOffset.UTC)

    fun install(context: Context) {
        val app = context.applicationContext
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { t, e ->
            runCatching { write(app, e) }
            previous?.uncaughtException(t, e)
        }
    }

    private fun write(c: Context, e: Throwable) {
        var root = e
        while (root.cause != null && root.cause !== root) root = root.cause!!
        val frames = JSONArray()
        root.stackTrace.take(12).forEach { frames.put("${it.className}.${it.methodName}(${it.fileName ?: "Unknown"}${if (it.lineNumber > 0) ":${it.lineNumber}" else ""})") }
        val j = JSONObject().put("error_name", root.javaClass.simpleName).put("message", (root.message ?: "").take(300))
            .put("stack", frames).put("occurred_at", stamp.format(Instant.now()))
        file(c).apply { parentFile?.mkdirs() }.writeText(j.toString())
    }

    fun pending(c: Context): CrashFfi? = runCatching {
        val f = file(c)
        if (!f.exists()) return null
        val j = JSONObject(f.readText())
        val st = j.optJSONArray("stack") ?: JSONArray()
        CrashFfi(j.optString("error_name"), j.optString("message"), (0 until st.length()).map { st.getString(it) }, j.optString("occurred_at"))
    }.getOrNull()

    fun clear(c: Context) { runCatching { file(c).delete() } }
}

/**
 * Performance log (desktop "Performance log"): frames that took 700 ms or more while the app was on
 * screen — the "Not responding" moments — kept in memory for this session (newest 300), with a
 * fixed activity word and no detail about what the person was doing. Goes into a report only when
 * the person sends one, in the performance / crash / other categories.
 */
object PerfLog {
    private const val STALL_MS = 700L
    private const val CAP = 300
    private class Row(val at: Long, val ms: Int)
    private val rows = java.util.ArrayDeque<Row>()
    // BATTERY: this used to be a Choreographer.FrameCallback that re-posted itself on EVERY vsync, for the life of the process: 60-120
    // main-thread wake-ups a second even with the app idle and (measured) even with the app in the background and the screen on, plus a
    // vsync request to SurfaceFlinger each time. A stall is now measured by how late a coarse main-thread timer fires (a main thread that is
    // blocked cannot run it), and the timer exists only while the app is on screen (`resume` / `pause`, from Push.foreground).
    private const val TICK_MS = 250L
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    @Volatile private var last = 0L
    private var running = false
    private val tick = object : Runnable {
        override fun run() {
            val now = android.os.SystemClock.uptimeMillis()
            val prev = last
            last = now
            val gap = now - prev
            if (prev != 0L && gap >= STALL_MS && gap < 60_000L) synchronized(rows) {
                rows.addLast(Row(System.currentTimeMillis(), gap.toInt())); while (rows.size > CAP) rows.removeFirst()
            }
            // Closed beta: a stall of a second or more is an app_freeze (counts + a fixed word only; the core re-checks the gates).
            if (prev != 0L && gap >= 1_000L && gap < 60_000L && BetaDiag.active) BetaDiag.report("app_freeze", mapOf("ms" to gap, "phase" to "ui_frame_stall"))
            if (running) main.postDelayed(this, TICK_MS)
        }
    }

    /** Kept for the call site in MainActivity.onCreate: the timer itself follows the screen (`resume` / `pause`). */
    fun start() {}

    /** The app is on screen: begin watching (the gap while it was away is not a stall). */
    fun resume() {
        main.post {
            if (running) { last = 0L; return@post }
            running = true; last = 0L
            main.postDelayed(tick, TICK_MS)
        }
    }

    /** The app left the screen: nothing runs. */
    fun pause() { main.post { running = false; main.removeCallbacks(tick); last = 0L } }

    /** The app came back to the screen: the gap while it was away is not a stall. */
    fun resetClock() { last = 0L }

    fun count(): Int = synchronized(rows) { rows.size }
    fun worstMs(): Int = synchronized(rows) { rows.maxOfOrNull { it.ms } ?: 0 }
    fun clear() = synchronized(rows) { rows.clear() }
    fun toReport(): List<uniffi.cl_ffi.PerfRowFfi> {
        val now = System.currentTimeMillis()
        return synchronized(rows) { rows.map { uniffi.cl_ffi.PerfRowFfi((it.at - now) / 1000.0, it.ms.toUInt(), "ui_frame_stall") } }
    }
}

internal fun deviceInfo(context: Context): DeviceInfoFfi {
    val mem = ActivityManager.MemoryInfo().also { context.getSystemService(ActivityManager::class.java)?.getMemoryInfo(it) }
    val sha = BuildConfig.GIT_SHA
    return DeviceInfoFfi(
        platform = "android",
        osVersion = "${Build.VERSION.RELEASE}(sdk${Build.VERSION.SDK_INT})".filter { it.isLetterOrDigit() || it in "._()+~-" },
        appVersion = ApiEnv.APP_VERSION,
        buildCommit = if (Regex("^[0-9a-f]{7,40}$").matches(sha)) sha else "unknown",
        channel = when (BuildConfig.CL_ENV) { "prod" -> "stable"; "staging" -> "staging"; else -> "dev" },
        arch = Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown",
        cpuCores = Runtime.getRuntime().availableProcessors().toUInt(),
        ramGb = mem.totalMem / 1_000_000_000f,
    )
}

private fun open(context: Context, url: String) { runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) } }

// ── Advanced pane cards ────────────────────────────────────────────────────────────────────────

/** What the Report a problem page was opened for. */
internal class ReportRequest(val category: String?, val trigger: String, val crash: CrashFfi? = null)

@Composable
internal fun HelpFeedbackCard() {
    var request by remember { mutableStateOf<ReportRequest?>(null) }
    var auto by remember { mutableStateOf(runCatching { Core.engine.diagAutoSendEnabled() }.getOrDefault(false)) }
    SdCard("Help & feedback") {
        SdRow("Report a problem", icon = ClIcons.Bug, first = true, control = {
            ClButton("Report", { request = ReportRequest(null, "manual") }, size = ClButtonSize.Sm, icon = ClIcons.Send)
        })
        SdRow("Automatically send crash reports", info = "Sends the same privacy-scrubbed report you’d otherwise review first. At most 3 a day.", icon = ClIcons.ShieldCheck, control = {
            ClToggle(auto, { auto = it; runCatching { Core.engine.diagSetAutoSend(it) } })
        })
        BetaDiagnosticsRow()   // ui/BetaDiagnostics.kt: only while the server has the beta switched on
    }
    PushPage(request, onBack = { request = null }) { r -> ReportProblemPage(r, onClose = { request = null }) }
}

@Composable
internal fun TroubleshootingCard() {
    val clip = LocalClipboardManager.current
    var counts by remember { mutableStateOf(uniffi.cl_ffi.diagDeliveryCounts()) }
    var copied by remember { mutableStateOf(false) }
    WhileStarted { while (true) { counts = uniffi.cl_ffi.diagDeliveryCounts(); delay(3000) } }
    // The REAL socket state: the rest of the app is told a judged one (a blip the phone rides through is never announced; core conn_judge).
    var conn by remember { mutableStateOf(runCatching { Core.engine.connectionRaw().substringBefore(" {") }.getOrDefault("?")) }
    WhileStarted { while (true) { conn = runCatching { Core.engine.connectionRaw().substringBefore(" {") }.getOrDefault("?"); delay(1000) } }
    SdCard("Troubleshooting logs") {
        SdRow("Connection", value = connectionRawLabel(conn), icon = ClIcons.Signal, first = true)
        SdRow("This device’s ID", value = Core.engine.deviceId() ?: "—", icon = ClIcons.Key, control = {
            ClButton("Copy", { clip.setText(AnnotatedString(Core.engine.deviceId() ?: "")) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        var stalls by remember { mutableStateOf(PerfLog.count()) }
        WhileStarted { while (true) { stalls = PerfLog.count(); delay(3000) } }
        SdRow("Performance log", value = if (stalls == 0) "No freezes this session" else "$stalls freezes · longest ${PerfLog.worstMs()} ms", icon = ClIcons.Signal, control = if (stalls == 0) null else ({
            ClButton("Clear", { PerfLog.clear(); stalls = 0 }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }))
        // battery-3: where a background drain would come from. Counters only (no chat, no person, no message); local to this phone.
        var bg by remember { mutableStateOf<uniffi.cl_ffi.BgActivityFfi?>(null) }
        WhileStarted { while (true) { bg = withContext(Dispatchers.IO) { runCatching { Core.engine.bgActivity() }.getOrNull() }; delay(5000) } }
        // bg-battery: the Android side (foreground services, push handling, WorkManager retries), per cause. Counters only.
        val appCtx = androidx.compose.ui.platform.LocalContext.current.applicationContext
        var ledger by remember { mutableStateOf<List<String>>(emptyList()) }
        WhileStarted { while (true) { ledger = withContext(Dispatchers.IO) { chat.cipherline.nativeapp.core.BgLedgerStore.lines(appCtx) }; delay(5000) } }
        bg?.let { b ->
            SdRow("Background, last 24 hours", value = "${b.wakes} push wakes",
                info = "What this phone did while Cipherline was not on screen: push wakes handled, how long the connection stayed open, how often it reconnected (${b.dials} dial attempts), and how often the background pause closed it (${b.graceCloses}). After ${b.graceSecs} seconds in the background the connection is closed and messages arrive by push. Numbers only, stored on this phone.",
                icon = ClIcons.Signal)
            Column(Modifier.padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                ClText("Connection open ${bgDuration(b.connectedSecs.toLong())} · ${b.reconnects} reconnects · paused ${b.graceCloses}×", Cl.Roles.caption, ClTone.Tertiary)
            }
            if (b.requests > 0u) {
                Column(Modifier.padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    ClText("${b.requests} requests while off screen. Busiest:", Cl.Roles.caption, ClTone.Tertiary)
                    b.topRequests.forEach { ClText(it, Cl.Roles.monoSm, ClTone.Secondary) }
                }
            }
        }
        if (ledger.isNotEmpty()) {
            Column(Modifier.padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                ClText("Android side, last 24 hours:", Cl.Roles.caption, ClTone.Tertiary)
                ledger.forEach { ClText(it, Cl.Roles.monoSm, ClTone.Secondary) }
            }
        }
        if (bg != null || ledger.isNotEmpty()) {
            val b = bg
            ClButton("Copy background report", {
                val core = b?.let { "core: ${it.wakes} wakes, socket open ${bgDuration(it.connectedSecs.toLong())}, ${it.reconnects} reconnects, ${it.dials} dials, ${it.graceCloses} pauses, ${it.requests} requests off screen" + it.topRequests.joinToString("") { r -> "\n  $r" } } ?: "core: n/a"
                clip.setText(AnnotatedString("Background, last 24 hours\n$core\n" + ledger.joinToString("\n")))
            }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Copy, modifier = Modifier.padding(top = 8.dp))
        }
        if (counts.isEmpty()) {
            ClText("No delivery failures recorded this session.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 10.dp))
        } else {
            Column(Modifier.padding(top = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                counts.forEach { c ->
                    Row { ClText(c.key, Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.weight(1f)); ClText(c.count.toString(), Cl.Roles.monoSm) }
                }
            }
            Row(Modifier.padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton(if (copied) "Copied" else "Copy report", { clip.setText(AnnotatedString(uniffi.cl_ffi.diagDeliveryReport())); copied = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Copy)
                ClButton("Clear", { uniffi.cl_ffi.diagClearDelivery(); counts = emptyList(); copied = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Trash)
            }
        }
    }
}

/** Settings > Advanced > Key diagnostics: why a message could not be decrypted, how sends were protected, which channel keys are missing. Counts and opaque ids only. */
@Composable
internal fun KeyDiagnosticsCard() {
    val clip = LocalClipboardManager.current
    val scope = rememberCoroutineScope()
    // The core call takes the store lock (it can queue behind a history import): never on the main thread.
    var lines by remember { mutableStateOf<List<String>>(emptyList()) }
    var copied by remember { mutableStateOf(false) }
    WhileStarted {
        while (true) {
            lines = withContext(Dispatchers.IO) { runCatching { Core.engine.keyDiagnostics() }.getOrDefault(emptyList()) }
            delay(3000)
        }
    }
    SdCard("Key diagnostics", info = "Why messages could not be decrypted, how this device's messages were protected and which channel keys are missing. Counts and ids only, no message content. Ids are shown in full here; Copy hides them.") {
        Column(Modifier.padding(top = 4.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            lines.forEach { ClText(it, Cl.Roles.monoSm, ClTone.Secondary) }
        }
        Row(Modifier.padding(top = 12.dp)) {
            ClButton(if (copied) "Copied" else "Copy", {
                scope.launch {
                    val text = withContext(Dispatchers.IO) { runCatching { Core.engine.keyDiagnosticsScrubbed().joinToString("\n") }.getOrDefault("") }
                    clip.setText(AnnotatedString(text)); copied = true
                }
            }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Copy)
        }
    }
}

@Composable
internal fun AboutCard() {
    val context = LocalContext.current
    val clip = LocalClipboardManager.current
    var copied by remember { mutableStateOf<String?>(null) }
    var licences by remember { mutableStateOf(false) }
    SdCard("About Cipherline") {
        // Egg (desktop VersionTapEgg): seven quick taps on the version chip turn on "Keys developer mode", which does nothing, and says so.
        var tapCount by remember { mutableStateOf(0) }
        var tapAt by remember { mutableStateOf(0L) }
        var devOn by remember { mutableStateOf(runCatching { Core.engine.eggSeenCount("dev-mode") }.getOrDefault(0uL) > 0uL) }
        var tapNote by remember { mutableStateOf<String?>(null) }
        LaunchedEffect(tapNote) { if (tapNote != null) { kotlinx.coroutines.delay(2600); tapNote = null } }
        SdRow("App version", icon = ClIcons.Info, first = true, control = {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (devOn) ClText("dev mode", Cl.Roles.monoSm, ClTone.Accent, modifier = Modifier.semantics { contentDescription = "Keys developer mode (purely cosmetic)" })
                ClButton(if (copied == "v") "Copied" else ApiEnv.APP_VERSION, {
                    clip.setText(AnnotatedString("Cipherline v${ApiEnv.APP_VERSION} (${BuildConfig.GIT_SHA})")); copied = "v"
                    val now = System.currentTimeMillis()
                    val r = uniffi.cl_ffi.eggVersionTap(tapCount.toUInt(), tapAt, now, devOn)
                    tapCount = r.count.toInt(); tapAt = now
                    if (r.activate) { runCatching { Core.engine.eggClaim("dev-mode", now, null, null) }; Eggs.found("dev-mode"); devOn = true }
                    tapNote = r.note
                }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
        })
        tapNote?.let { ClText(it, Cl.Roles.monoSm, ClTone.Accent, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp).semantics { liveRegion = androidx.compose.ui.semantics.LiveRegionMode.Polite }) }
        // Staging builds only: unmistakable marker + which API this build talks to (desktop shows its channel the same way).
        if (BuildConfig.CL_ENV == "staging") SdRow("STAGING build", note = "Shares production accounts and data.", icon = ClIcons.Info, control = {
            ClText("STAGING · ${java.net.URI(BuildConfig.API_BASE).host} · ${BuildConfig.GIT_SHA}", Cl.Roles.monoSm, ClTone.Accent)
        })
        SdRow("Source commit", icon = ClIcons.Hash, control = {
            ClButton(if (copied == "c") "Copied" else BuildConfig.GIT_SHA, { clip.setText(AnnotatedString(BuildConfig.GIT_SHA)); copied = "c" }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        SdRow("Core", icon = ClIcons.Tool, control = { ClText(uniffi.cl_ffi.coreVersion(), Cl.Roles.monoSm, ClTone.Secondary) })
        SdRow("What’s new", icon = ClIcons.Document, control = {
            ClButton("Open", { WhatsNew.onDemand = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        SdRow("Open-source licences", icon = ClIcons.Doc, control = {
            ClButton("View", { licences = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        })
        SdRow("Privacy Policy", icon = ClIcons.Lock, control = {
            ClButton("Open", { open(context, "https://cipherline.chat/privacy") }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.External)
        })
        SdRow("Terms of Service", icon = ClIcons.Doc, control = {
            ClButton("Open", { open(context, "https://cipherline.chat/terms") }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.External)
        })
    }
    PushPage(licences, onBack = { licences = false }) { LicencesPage { licences = false } }
}

// ── licences ───────────────────────────────────────────────────────────────────────────────────

private class Licence(val name: String, val version: String, val licence: String)

/** `assets/licenses.txt`: one `name<TAB>version<TAB>licence` per line (scripts/gen-licenses.py). */
private fun loadLicences(context: Context): List<Licence> = runCatching {
    context.assets.open("licenses.txt").bufferedReader().readLines().mapNotNull { l ->
        val p = l.split('\t'); if (p.size >= 3) Licence(p[0], p[1], p[2]) else null
    }
}.getOrDefault(emptyList())

@Composable
internal fun LicencesPage(onBack: () -> Unit) {
    val context = LocalContext.current
    var all by remember { mutableStateOf<List<Licence>?>(null) }
    var query by remember { mutableStateOf("") }
    LaunchedEffect(Unit) { all = withContext(Dispatchers.IO) { loadLicences(context) } }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Open-source licences", "${all?.size ?: 0} libraries", onBack = onBack)
        Column(Modifier.fillMaxSize().navigationBarsPadding().padding(horizontal = 14.dp, vertical = 8.dp)) {
            ClInput(query, { query = it }, placeholder = "Search libraries or licences")
            val shown = all?.filter { query.isBlank() || it.name.contains(query, true) || it.licence.contains(query, true) }
            when {
                shown == null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 16.dp))
                shown.isEmpty() -> ClText(if (all!!.isEmpty()) "The licence list isn’t included in this build." else "Nothing matches.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 16.dp))
                else -> androidx.compose.foundation.lazy.LazyColumn(Modifier.fillMaxSize().padding(top = 8.dp)) {
                    items(shown.size) { i ->
                        val l = shown[i]
                        Row(Modifier.fillMaxWidth().padding(vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                ClText(l.name, Cl.Roles.bodyStrong, maxLines = 1)
                                ClText(l.version, Cl.Roles.monoSm, ClTone.Tertiary)
                            }
                            ClText(l.licence, Cl.Roles.caption, ClTone.Secondary, maxLines = 2, modifier = Modifier.padding(start = 10.dp).weight(1.2f))
                        }
                    }
                }
            }
        }
    }
}

// ── Report a problem ───────────────────────────────────────────────────────────────────────────

private val CATEGORY_ICONS: Map<String, ClIconData> = mapOf(
    "screen_share" to ClIcons.ScreenShare, "call_audio" to ClIcons.Phone, "video_camera" to ClIcons.Video,
    "performance" to ClIcons.Signal, "crash" to ClIcons.Bug, "notifications" to ClIcons.Bell, "other" to ClIcons.Help,
)

private val PLACEHOLDER = mapOf(
    "screen_share" to "e.g. Shared screens look blurry or stutter when I watch them.",
    "call_audio" to "e.g. My voice cuts out every few seconds in voice channels since this morning.",
    "video_camera" to "e.g. My camera freezes after about a minute in a call.",
    "performance" to "e.g. The app freezes for a few seconds whenever I switch servers.",
    "crash" to "What were you doing right before it closed? Anything you can remember helps.",
    "notifications" to "e.g. I don’t get notifications for DMs while the phone is locked.",
    "other" to "Tell us what happened and what you expected to happen.",
)

/** The plain-language list shown before sending. */
private fun collectedLines(category: String, crash: Boolean): List<String> = buildList {
    add("App version and build, Android version, CPU type, core count and memory size")
    add("Notification and storage settings as on/off values and choices only — never your keywords, names or chats")
    add("Up to 20 recent app errors (failed sends and similar), with personal details removed")
    if (crash || category == "crash") add("The crash: the error name, a short message and the code locations, with personal details removed")
    add("What you write above, with emails, links, ids and long codes replaced")
}

@Composable
internal fun ReportProblemPage(request: ReportRequest, onClose: () -> Unit) {
    val context = LocalContext.current
    val clip = LocalClipboardManager.current
    val scope = rememberCoroutineScope()
    var category by remember { mutableStateOf(request.category) }
    var description by remember { mutableStateOf("") }
    var email by remember { mutableStateOf("") }
    var emailTouched by remember { mutableStateOf(false) }
    var body by remember { mutableStateOf<String?>(null) }
    var raw by remember { mutableStateOf(false) }
    var phase by remember { mutableStateOf("edit") }   // edit | sending | sent
    var failure by remember { mutableStateOf<String?>(null) }
    var reference by remember { mutableStateOf<String?>(null) }
    var copied by remember { mutableStateOf(false) }
    val categories = remember { uniffi.cl_ffi.diagCategories() }
    val tag = remember { runCatching { Core.engine.myTag() }.getOrNull() }
    val emailOk = email.isBlank() || uniffi.cl_ffi.diagValidReplyEmail(email)

    // The exact text previewed, shared and uploaded is built here, once per change.
    LaunchedEffect(category, description, email, emailOk) {
        val c = category ?: return@LaunchedEffect
        delay(250)
        body = withContext(Dispatchers.IO) {
            runCatching {
                chat.cipherline.nativeapp.calls.RxVideoReport.attach(Core.engine.diagBuildReport(ReportInputFfi(perf = if (c in setOf("performance", "crash", "other")) PerfLog.toReport() else emptyList(), category = c, description = description,
                    replyEmail = if (emailOk) email else "", trigger = request.trigger, device = deviceInfo(context), crash = request.crash)), c)
            }.getOrNull()
        }
    }

    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Report a problem", if (category == null) "What kind of problem?" else categories.firstOrNull { it.id == category }?.title,
            onBack = { if (category != null && request.category == null && phase == "edit") category = null else onClose() })
        Column(
            Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            when {
                phase == "sent" -> {
                    SdCard {
                        ClText("Report sent", Cl.Roles.modalTitle)
                        ClText("Thank you. This report is linked to your account on our server so we can follow up.", Cl.Roles.body, ClTone.Secondary, modifier = Modifier.padding(top = 6.dp))
                        reference?.let { ClText("Reference $it — give this to support if they ask.", Cl.Roles.monoSm, ClTone.Accent, modifier = Modifier.padding(top = 10.dp)) }
                    }
                    ClButton("Done", onClose, modifier = Modifier.fillMaxWidth())
                }
                category == null -> {
                    SdCard {
                        categories.forEachIndexed { i, c ->
                            Box(Modifier.clickable { category = c.id }) {
                                SdRow(c.title, icon = CATEGORY_ICONS[c.id] ?: ClIcons.Help, first = i == 0, control = { ClIcon(ClIcons.ChevronRight, 16.dp, Cl.Colors.faint) })
                            }
                        }
                    }
                }
                else -> {
                    val c = category!!
                    ClText("Tell us what happened", Cl.Roles.bodyStrong)
                    MultilineField(description, { description = it.take(4000) }, PLACEHOLDER[c] ?: "", enabled = phase == "edit")
                    ClText("${description.length} / 4000", Cl.Roles.caption, ClTone.Tertiary)
                    ClInput(email, { email = it; emailTouched = true }, label = "Email for a reply (optional)", placeholder = "you@example.com",
                        helper = "Only used so support can answer you. It’s sent separately from the diagnostics.",
                        error = if (emailTouched && !emailOk) "That doesn’t look like an email address." else null, keyboard = KeyboardType.Email, enabled = phase == "edit")

                    SdCard("What’s in this report") {
                        collectedLines(c, request.crash != null).forEachIndexed { i, l ->
                            Row(Modifier.padding(top = if (i == 0) 0.dp else 6.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                ClIcon(ClIcons.Check, 14.dp, Cl.Colors.lume, modifier = Modifier.padding(top = 2.dp)); ClText(l, Cl.Roles.bodySm, ClTone.Secondary)
                            }
                        }
                        ClText("Never included: message content, keys or tokens, names, who you talk to, files or contacts.", Cl.Roles.caption, ClTone.Careful, modifier = Modifier.padding(top = 10.dp))
                        ClText("This report is linked to your account${tag?.let { " ($it)" } ?: ""} on our server, so we can follow up.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 6.dp))
                        ClButton(if (raw) "Hide the exact report" else "Show the exact report", { raw = !raw }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, modifier = Modifier.padding(top = 10.dp))
                        if (raw) {
                            val shape = RoundedCornerShape(12.dp)
                            Box(Modifier.fillMaxWidth().padding(top = 8.dp).heightIn(max = 320.dp).background(Cl.Colors.abyss, shape).border(1.dp, Cl.Colors.border, shape).verticalScroll(rememberScrollState()).padding(12.dp)) {
                                ClText(body ?: "Building…", Cl.Roles.monoSm, ClTone.Secondary)
                            }
                        }
                    }
                    failure?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
                    ClButton(if (phase == "sending") "Sending…" else "Send report", {
                        val b = body ?: return@ClButton
                        phase = "sending"; failure = null
                        scope.launch {
                            val r = withContext(Dispatchers.IO) { Core.engine.diagSendReport(b) }
                            if (r.ok) { reference = r.reference; phase = "sent"; if (request.crash != null) { CrashReporter.clear(context); runCatching { Core.engine.diagNoteCrashSent(request.crash) } } }
                            else { failure = r.message; phase = "edit" }
                        }
                    }, modifier = Modifier.fillMaxWidth(), loading = phase == "sending", enabled = body != null && emailOk && phase == "edit", icon = ClIcons.Send)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClButton("Share as a file", {
                            val b = body ?: return@ClButton
                            runCatching {
                                context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain")
                                    .putExtra(Intent.EXTRA_SUBJECT, "Cipherline diagnostics").putExtra(Intent.EXTRA_TEXT, b), "Share report").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                            }
                        }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Share, enabled = body != null && phase == "edit")
                        ClButton(if (copied) "Copied" else "Copy", { body?.let { clip.setText(AnnotatedString(it)); copied = true } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Copy, enabled = body != null && phase == "edit")
                    }
                }
            }
        }
    }
}

@Composable
private fun MultilineField(value: String, onChange: (String) -> Unit, placeholder: String, enabled: Boolean) {
    var focused by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(Cl.Controls.Input.radius.dp)
    Box(
        Modifier.fillMaxWidth().heightIn(min = 120.dp).background(Cl.Colors.surface, shape)
            .border(Cl.Borders.hairlineWidth.dp, if (focused) Cl.Colors.lume else Cl.Colors.border, shape)
            .padding(horizontal = Cl.Controls.Input.paddingH.dp, vertical = Cl.Controls.Input.paddingV.dp),
    ) {
        if (value.isEmpty()) ClText(placeholder, Cl.Roles.fieldInput, ClTone.Tertiary)
        BasicTextField(
            value, onChange, enabled = enabled, textStyle = Cl.Roles.fieldInput.rn().copy(color = Cl.Colors.text),
            cursorBrush = SolidColor(Cl.Colors.lume), keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
            modifier = Modifier.fillMaxWidth().heightIn(min = 100.dp).onFocusChanged { focused = it.isFocused },
        )
    }
}

// ── crash prompt ───────────────────────────────────────────────────────────────────────────────

/**
 * "Cipherline closed unexpectedly. Send a crash report?" (desktop CrashPrompt): a floating card,
 * not a modal, so it never stands between someone and the chat they reopened the app for. With
 * "Automatically send crash reports" on it sends quietly instead (capped, deduplicated by the core).
 */
@Composable
fun CrashPromptHost() {
    val context = LocalContext.current
    var crash by remember { mutableStateOf<CrashFfi?>(null) }
    var review by remember { mutableStateOf(false) }
    var autoNote by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        val c = withContext(Dispatchers.IO) { CrashReporter.pending(context) } ?: return@LaunchedEffect
        val signedIn = runCatching { Core.engine.isSignedIn() }.getOrDefault(false)
        if (!signedIn) return@LaunchedEffect
        if (withContext(Dispatchers.IO) { Core.engine.diagMayAutoSend(c) }) {
            // Quiet send: the same scrubbed body the review would have shown.
            val ok = withContext(Dispatchers.IO) {
                runCatching {
                    val b = Core.engine.diagBuildReport(ReportInputFfi(perf = emptyList(), category = "crash", description = "", replyEmail = "", trigger = "auto_crash", device = deviceInfo(context), crash = c))
                    Core.engine.diagSendReport(b).ok
                }.getOrDefault(false)
            }
            if (ok) { CrashReporter.clear(context); Core.engine.diagNoteCrashSent(c); autoNote = "Cipherline closed unexpectedly last time. A crash report was sent." }
            else crash = c   // could not send (offline / rejected): ask instead of dropping it
        } else crash = c
    }
    // Rate-the-app: a crash-recovery card in this session means no ask until the next one.
    if (crash != null || autoNote != null) ReviewPrompt.noteError()
    if (autoNote != null) {
        LaunchedEffect(autoNote) { delay(5000); autoNote = null }
        CrashCard(autoNote!!, null, onReview = null, onDismiss = { autoNote = null })
    }
    crash?.let { c ->
        CrashCard("Cipherline closed unexpectedly", "Send a crash report so we can fix it? You’ll see exactly what’s in it first — no messages, files or names.", onReview = { review = true }, onDismiss = { CrashReporter.clear(context); crash = null })
        if (review) Dialog(onDismissRequest = { review = false }, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
            Box(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
                BackHandler { review = false }
                ReportProblemPage(ReportRequest("crash", "crash_prompt", c), onClose = { review = false; if (CrashReporter.pending(context) == null) crash = null })
            }
        }
    }
}

@Composable
private fun CrashCard(title: String, body: String?, onReview: (() -> Unit)?, onDismiss: () -> Unit) {
    val shape = RoundedCornerShape(Cl.Radii.xl.dp)
    Box(Modifier.fillMaxSize().navigationBarsPadding().padding(start = 14.dp, end = 14.dp, top = 14.dp, bottom = 96.dp), contentAlignment = Alignment.BottomCenter) {
        Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                ClIcon(ClIcons.Bug, 20.dp, Cl.Colors.flash)
                ClText(title, Cl.Roles.bodyStrong, modifier = Modifier.weight(1f))
            }
            body?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary) }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton(if (onReview == null) "Dismiss" else "Not now", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                if (onReview != null) ClButton("Review & send", onReview, size = ClButtonSize.Sm)
            }
        }
    }
}

/** "3 min 20 s", "2 h 05 min": a connected duration for the background-activity row. */
internal fun bgDuration(secs: Long): String = when {
    secs < 60 -> "$secs s"
    secs < 3600 -> "${secs / 60} min ${secs % 60} s"
    else -> "${secs / 3600} h ${"%02d".format((secs % 3600) / 60)} min"
}
