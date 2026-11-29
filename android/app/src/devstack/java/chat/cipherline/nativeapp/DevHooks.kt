package chat.cipherline.nativeapp

import androidx.compose.runtime.Composable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import android.os.SystemClock
import chat.cipherline.nativeapp.design.Cl
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.SelfTestReport
import uniffi.cl_ffi.coreVersion
import uniffi.cl_ffi.runCryptoSelfTest


/**
 * DEV-STACK BUILDS ONLY (this file lives in src/devstack/java, which Gradle adds only when CL_ENV=dev; src/nondev/java holds the
 * empty twin). Security review L-1/L-2/L-3: every adb / intent test hook, and the gallery / self-test / export screens that
 * `--es page <name>` opens, exist in the dev APK and nowhere else. A staging or prod APK has no `cl_dev_*` string in its dex
 * (the `verifyEnvIsolation` guard fails the build if it ever does), so no other app can reach any of this.
 */
object DevHooks {
    const val enabled = true

    /**
     * DEV ONLY, demo database only (the core refuses an account DB): `setprop log.tag.CLDEMOMEDIA DEBUG` puts REAL encrypted media into the demo DB with the core's `dev_seed_media`
     * (the Android twin of iOS lane F's `-media`): six JPEG photos of different shapes + one TRANSPARENT PNG as the newest messages of the demo chat, profile pictures for the
     * top chats (the first one, Tatakai's, is an ANIMATED GIF), and an icon for server "s1". Stored exactly like received media: ciphertext in the media cache, keys in the encrypted DB.
     */
    fun seedMedia(e: uniffi.cl_ffi.ClEngineInterface) = DevMediaSeed.run(e)

    /** Called from onCreate / onNewIntent with the launching intent. */
    fun onIntent(activity: android.app.Activity, intent: android.content.Intent?) { eggs(activity, intent); clipboardAndRigs(activity, intent); probe(intent); missedCallFeed(activity, intent); intent?.getStringExtra("cl_dev_near_state")?.let { chat.cipherline.nativeapp.near.nearDevState(it) }; intent?.getStringExtra("cl_dev_open_request")?.let { chat.cipherline.nativeapp.core.Push.openRequests.value = it } }
    // `--es cl_dev_open_request <channel or conversation id>` (notif-back): what the notification trampoline sets on a tap; the real tap needs a second account's message.

    /**
     * `--es missed_calls_json '[{"session_id":"..","conversation_id":"..","at":<ms>}]'`: hands the phone the JSON `GET /v1/calls/missed` would answer and posts what the
     * core says to announce (call-ring-routing). Needs a core built with `CL_CARGO_FEATURES=dev-missed-feed`; any other core ignores the setting. Devstack builds only.
     */
    private fun missedCallFeed(activity: android.app.Activity, intent: android.content.Intent?) {
        val json = intent?.getStringExtra("missed_calls_json") ?: return
        val core = chat.cipherline.nativeapp.core.Core
        if (!core.isOpen) return
        // `--ei missed_delay_ms N`: wait before posting, so the app can be sent to the background first (a foreground app shows an in-app banner, not a notification).
        val delay = intent.getIntExtra("missed_delay_ms", 0).toLong()
        Thread {
            if (delay > 0) Thread.sleep(delay)
            runCatching { core.engine.setSetting("dev.missed_calls_json", json) }
            chat.cipherline.nativeapp.core.Push.postMissedCalls(activity.applicationContext)
        }.start()
    }

    private var probing = false
    /** `--ez cl_dev_probe true` (channel-delivery-2 harness): logs every engine event and, on change, the per-channel local state (counts + newest rows) to logcat tag CLDELIV. */
    private fun probe(intent: android.content.Intent?) {
        if (intent?.getBooleanExtra("cl_dev_probe", false) != true || probing) return
        probing = true
        val core = chat.cipherline.nativeapp.core.Core
        if (!core.isOpen) { probing = false; return }
        kotlinx.coroutines.GlobalScope.launch(Dispatchers.IO) { core.events.collect { android.util.Log.i("CLDELIV", "event ${it.toString().take(80)}") } }
        kotlinx.coroutines.GlobalScope.launch(Dispatchers.IO) {
            var last = ""
            while (true) {
                val now = runCatching { core.engine.deliveryProbe() }.getOrDefault("")
                if (now != last) { last = now; now.lines().forEach { android.util.Log.i("CLDELIV", "state $it") } }
                kotlinx.coroutines.delay(1500)
            }
        }
    }

    /** `--es page <gallery page | selftest | turnstile | cosmetics | cosmetics-fx | cosmetics-export>`: a dev screen instead of the app. */
    fun page(intent: android.content.Intent?): String? = intent?.getStringExtra("page")

    /** Rehearsal file for the client gate: `<external files>/cl_debug.json` (dev-stack builds only). */
    fun gateDebug(context: android.content.Context): org.json.JSONObject? = runCatching {
        val f = java.io.File(context.getExternalFilesDir(null), "cl_debug.json")
        if (f.exists()) org.json.JSONObject(f.readText()) else null
    }.getOrNull()

    /** `--ez dt_force_pending true`: the waiting-for-approval screen without touching the shared dev API. */
    fun forcePending(activity: android.app.Activity?): Boolean = activity?.intent?.getBooleanExtra("dt_force_pending", false) == true

    @Composable
    fun PageHost(activity: android.app.Activity, dev: String) {
        var selfTest by androidx.compose.runtime.saveable.rememberSaveable { androidx.compose.runtime.mutableStateOf(dev == "selftest") }
        androidx.activity.compose.BackHandler(enabled = selfTest) { selfTest = false }
        val intent = activity.intent
        if (dev == "near") chat.cipherline.nativeapp.near.NearGallery(intent.getStringExtra("screen") ?: "a-scan", intent.getStringExtra("theme"))
        else if (dev == "turnstile") chat.cipherline.nativeapp.ui.auth.TurnstileDevPage()
        else if (dev == "stickers") chat.cipherline.nativeapp.ui.StickerGallery(intent.getStringExtra("screen") ?: "rows", intent.getStringExtra("theme"))
        else if (dev == "discord") chat.cipherline.nativeapp.ui.DiscordGallery(intent.getStringExtra("screen") ?: "rows", intent.getStringExtra("theme"))
        else if (dev == "roleicons") chat.cipherline.nativeapp.ui.RoleIconsGallery(intent.getStringExtra("screen") ?: "members", intent.getStringExtra("theme"))
        else if (dev == "desktopgaps") chat.cipherline.nativeapp.ui.DesktopGapsGallery(intent.getStringExtra("screen") ?: "thread", intent.getStringExtra("theme"))
        else if (dev == "cosmetics" || dev == "cosmetics-fx") { chat.cipherline.nativeapp.ui.ArtDebug.skip = intent.getStringExtra("skip")?.split(',')?.toSet() ?: emptySet(); chat.cipherline.nativeapp.ui.CosmeticsContactSheet(dev == "cosmetics-fx", intent.getStringExtra("ids")?.split(',')?.toSet(), intent.getIntExtra("size", 56)) }
        else if (dev == "audioselftest") chat.cipherline.nativeapp.calls.AudioSelfTestScreen()
        else if (dev == "cosmetics-export") { val ids = intent.getStringExtra("ids")?.split(',')?.toSet(); androidx.compose.runtime.LaunchedEffect(Unit) { kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) { chat.cipherline.nativeapp.ui.CosmeticExport.all(java.io.File(activity.getExternalFilesDir(null), "art"), ids) } }; androidx.compose.material3.Text("Exporting cosmetics art…") }
        else if (selfTest) SelfTestScreen() else chat.cipherline.nativeapp.design.GalleryScreen(dev) { selfTest = true }
    }

    /**
     * DEV builds only (dev API): `--es cl_dev_clip <text>` puts text on the clipboard, so the
     * clipboard code paste can be exercised from adb (Android has no `cmd clipboard`). Never in a
     * prod-server build: no other app may write our users' clipboard through us.
     */
    /** Dev only (adb): `--es cl_dev_moment <id>` plays a moment's scene now (no ledger, no dice); `--el cl_dev_alone_ms <n>` shortens the alone-in-a-call echo. */
    private fun eggs(activity: android.app.Activity, intent: android.content.Intent?) {
        // `--es cl_dev_audio_engine legacy|v2` flips the call-audio engine row (voice.audio_engine) for A/B listening; takes effect on the next call.
        intent?.getStringExtra("cl_dev_audio_engine")?.takeIf { it == "legacy" || it == "v2" }?.let { v -> runCatching { chat.cipherline.nativeapp.core.Core.engine.setSetting("voice.audio_engine", v) } }
        intent?.getStringExtra("cl_dev_ring")?.let { chat.cipherline.nativeapp.ui.Moments.devRing = it.split(',').filter { s -> s.isNotBlank() } }
        // Dev: asks for a moment through the REAL path (ledger, dice, quiet-wait, egg credit) with the trigger SIMULATED (used for the count-based ones).
        intent?.getStringExtra("cl_dev_request")?.let { chat.cipherline.nativeapp.ui.Moments.request(it) }
        if (intent?.getBooleanExtra("cl_dev_rare", false) == true) chat.cipherline.nativeapp.calls.CallSounds.devForceRare = true
        intent?.getStringExtra("cl_dev_moment")?.let { chat.cipherline.nativeapp.ui.Moments.debugPlay(it) }
        intent?.getLongExtra("cl_dev_alone_ms", 0L)?.takeIf { it > 0 }?.let { chat.cipherline.nativeapp.ui.AloneEchoTiming.afterMs = it; chat.cipherline.nativeapp.ui.AloneEchoTiming.stepMs = 2_000L }
        // Dev: `--el cl_dev_solo_ms <n>` shortens the alone-in-a-call timeout (15 min) for the NEXT call, so the countdown can be exercised.
        intent?.getLongExtra("cl_dev_solo_ms", 0L)?.takeIf { it > 0 }?.let { chat.cipherline.nativeapp.calls.CallCues.SOLO_MS = it }
    }

    private fun clipboardAndRigs(activity: android.app.Activity, intent: android.content.Intent?) {
        // Dev only: `--es cl_dev_setting key=value` writes a core setting (test rigs flip layouts without a rebuild).
        intent?.getStringExtra("cl_dev_setting")?.split("=", limit = 2)?.takeIf { it.size == 2 }?.let { kv -> runCatching { chat.cipherline.nativeapp.core.Core.engine.setSetting(kv[0], kv[1]) } }
        // Dev only (store-gifts): `--es cl_dev_gate video|screenshare|video_call|upload|tag` opens the paid-feature gate sheet now.
        intent?.getStringExtra("cl_dev_gate")?.let { chat.cipherline.nativeapp.ui.Billing.promptUpgrade(it) }
        // Dev only (call-audio-crash cycle harness): `--es cl_dev_call join:<huddleId>:<callId>[:muted]` / `leave` / `route:speaker|earpiece`.
        intent?.getStringExtra("cl_dev_call")?.split(":")?.let { a ->
            val cm = chat.cipherline.nativeapp.calls.CallManager
            when (a.getOrNull(0)) {
                "join" -> if (a.size >= 3) { if (a.getOrNull(3) == "muted") cm.joinMuted.value = true; cm.joinHuddle(null, a[1], a[2], "Dev call") }
                "leave" -> cm.leave()
                // Stress tool: flip the mic's echo-cancellation option N times, 150 ms apart (what a loudspeaker <-> earpiece route change does).
                // Stress tool: mute / unmute the mic N times, 120 ms apart (focus loss + regain, mute at join, deafen flurries).
                "micflip" -> { val n = a.getOrNull(1)?.toIntOrNull() ?: 6; val h = android.os.Handler(activity.mainLooper); for (k in 0 until n) h.postDelayed({ cm.setMic(k % 2 == 1, cue = false) }, 120L * k) }
                "aecflip" -> (cm.state.value as? chat.cipherline.nativeapp.calls.CallManager.State.InCall)?.room?.devFlipAec(a.getOrNull(1)?.toIntOrNull() ?: 6)
                "route" -> (cm.state.value as? chat.cipherline.nativeapp.calls.CallManager.State.InCall)?.room?.audio?.let { au ->
                    au.refresh(); au.devices.value.firstOrNull { d -> if (a.getOrNull(1) == "earpiece") d is com.twilio.audioswitch.AudioDevice.Earpiece else d is com.twilio.audioswitch.AudioDevice.Speakerphone }?.let { au.select(it) }
                }
            }
        }
        // Dev: `--es cl_dev_call_notif incoming|missed` posts the real call notification for a fake caller (lock-screen visibility checks, L-6).
        intent?.getStringExtra("cl_dev_call_notif")?.let { k ->
            val c = uniffi.cl_ffi.IncomingCallFfi("dev-conv", "dev-call", "dev-user", "Dev Caller", false)
            if (k == "missed") chat.cipherline.nativeapp.calls.IncomingCallNotifier.missed(activity.applicationContext, c) else Thread { chat.cipherline.nativeapp.calls.IncomingCallNotifier.show(activity.applicationContext, c, blocking = true) }.start()
        }
        val t = intent?.getStringExtra("cl_dev_clip") ?: return
        activity.getSystemService(android.content.ClipboardManager::class.java)?.setPrimaryClip(android.content.ClipData.newPlainText("dev", t))
    }
}

@Composable
private fun SelfTestScreen() {
    var report by remember { mutableStateOf<SelfTestReport?>(null) }
    var totalMs by remember { mutableStateOf(0L) }
    LaunchedEffect(Unit) {
        // Off the main thread: the core never blocks the UI.
        val t0 = SystemClock.elapsedRealtime()
        val r = withContext(Dispatchers.Default) { runCryptoSelfTest() }
        totalMs = SystemClock.elapsedRealtime() - t0
        report = r
    }
    Column(
        Modifier.fillMaxSize().background(Cl.Colors.abyss).padding(horizontal = 20.dp, vertical = 48.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text("cipherline", color = Cl.Colors.text, fontSize = 32.sp, fontWeight = FontWeight.ExtraBold)
        Text("native core ${coreVersion()} · crypto self-test", color = Cl.Colors.muted, fontSize = 15.sp)
        Spacer(Modifier.height(8.dp))
        val r = report
        if (r == null) {
            Text("Running…", color = Cl.Colors.faint, fontSize = 15.sp)
        } else {
            val allPass = r.failed == 0u
            Text(
                if (allPass) "${r.passed} of ${r.passed + r.failed} pass · byte-compatible with desktop" else "${r.failed} FAILED",
                color = if (allPass) Cl.Colors.ok else Cl.Colors.flash,
                fontSize = 17.sp,
                fontWeight = FontWeight.Bold,
            )
            Text("total ${totalMs} ms, including the call through the bindings", color = Cl.Colors.faint, fontSize = 13.sp)
            LazyColumn(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                items(r.cases) { c ->
                    Row(
                        Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(16.dp)).padding(16.dp),
                        verticalAlignment = Alignment.Top,
                    ) {
                        Spacer(Modifier.size(10.dp).background(if (c.passed) Cl.Colors.ok else Cl.Colors.flash, CircleShape))
                        Spacer(Modifier.size(12.dp))
                        Column {
                            Text(c.name, color = Cl.Colors.text, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                            Text(c.detail, color = Cl.Colors.muted, fontSize = 14.sp)
                            Text("${c.micros} µs", color = Cl.Colors.faint, fontSize = 12.sp)
                        }
                    }
                }
            }
        }
    }
}


