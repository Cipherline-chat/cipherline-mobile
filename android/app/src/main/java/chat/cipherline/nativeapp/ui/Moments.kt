package chat.cipherline.nativeapp.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.repeatOnLifecycle
import chat.cipherline.nativeapp.calls.CallManager
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.AmbientGate
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import java.util.TimeZone
import kotlin.math.max

// Full-screen easter-egg moments (desktop `utils/moments.ts` + `components/moments/MomentHost.tsx`). The core owns what each
// moment SAYS, how long its phases last, how rare it is (ledger, dice, once-a-day / once-ever) and which clock triggers are due;
// this file is the host: it asks the core, waits for a quiet moment when the moment is ambient, plays the scene, honours Reduce
// Motion (a still card instead) and lets any tap skip. One at a time: a moment asked for while another plays is dropped, an
// ambient one waits (up to 15 min) for a quiet moment — no call, no typing, app in the foreground.

internal class MomentDef(
    val id: String, val stage: Boolean, val tl: List<Long>, val shown: String, val headline: String, val line: String,
    val waitForIdle: Boolean, val actionLabel: String?, val actionStays: Boolean,
) {
    val duration get() = tl.sum()
    val noticeEnd get() = tl[0]
    val readAt get() = tl[0] + tl[1]
    val exitAt get() = tl[0] + tl[1] + tl[2] + tl[3]
    val stays get() = stage && actionLabel != null && actionStays
    /** Reduced motion: reading time for both lines + the 1 s hold (desktop `stillMs`). */
    val stillMs get() = max(2500, 1200 + 60 * "$headline $line".trim().length) + 1000L
}

object Moments {
    internal class Playing(val def: MomentDef, val seq: Int, val serverId: String?, val serverName: String?)

    internal var playing by mutableStateOf<Playing?>(null)
        private set
    /** "Invite friends" pressed on the echo moment: the sheet the host opens for that server. */
    internal var inviteFor by mutableStateOf<Pair<String, String>?>(null)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var seq = 0
    private var pending: Triple<String, Long, Pair<String?, String?>>? = null
    @Volatile private var lastTypedAt = 0L
    internal val catalog: Map<String, MomentDef> by lazy {
        val a = JSONArray(uniffi.cl_ffi.momentCatalog())
        (0 until a.length()).map { a.getJSONObject(it) }.associate { o ->
            val tl = o.getJSONArray("timeline").let { t -> (0 until t.length()).map { t.getLong(it) } }
            o.getString("id") to MomentDef(
                o.getString("id"), o.getString("mode") == "stage", tl, o.getString("shown"), o.getString("headline"), o.getString("line"),
                o.getBoolean("wait_for_idle"), o.optString("action_label").takeIf { it.isNotBlank() && it != "null" }, o.optBoolean("action_stays"),
            )
        }
    }

    private fun tz() = TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 60_000

    /** The composer calls this on every edit: "is someone typing right now?" (timing only, never the text). */
    fun typed() { lastTypedAt = System.currentTimeMillis() }

    private fun quiet(): Boolean =
        AmbientGate.foreground && CallManager.state.value is CallManager.State.Idle && System.currentTimeMillis() - lastTypedAt >= 8_000

    /** Ask for a moment. Fire-and-forget: the core decides (ledger, dice), the host decides when. Safe from any thread. */
    fun request(id: String, serverId: String? = null, serverName: String? = null) {
        if (!Core.isOpen) return
        scope.launch {
            val def = catalog[id] ?: return@launch
            val due = runCatching { Core.engine.momentDue(id, System.currentTimeMillis(), tz(), Math.random()) }.getOrDefault(false)
            if (!due) return@launch
            val r = withContext(Dispatchers.Main) { tryStart(def, serverId, serverName) }
            // Only ambient moments queue; a reaction to a tap is now or never.
            if (r == WAIT && def.waitForIdle && pending == null) pending = Triple(id, System.currentTimeMillis(), serverId to serverName)
        }
    }

    private const val WAIT = 1
    private const val PLAYED = 0
    private const val DROP = 2

    private suspend fun tryStart(def: MomentDef, serverId: String?, serverName: String?): Int {
        if (playing != null) return WAIT
        if (def.waitForIdle && !quiet()) return WAIT
        val ok = withContext(Dispatchers.IO) { runCatching { Core.engine.momentClaim(def.id, System.currentTimeMillis(), tz()) }.getOrDefault(false) }
        if (!ok) return DROP
        if (playing != null) return WAIT
        playing = Playing(def, ++seq, serverId, serverName)
        LevelUp.arm(); AchState.reload()
        return PLAYED
    }

    /** Re-check the queued ambient moment (host calls this every 2 s). */
    internal suspend fun pollPending() {
        val p = pending ?: return
        if (System.currentTimeMillis() - p.second > 15 * 60_000L) { pending = null; return }
        val def = catalog[p.first] ?: run { pending = null; return }
        if (tryStart(def, p.third.first, p.third.second) != WAIT) pending = null
    }

    internal fun done() { playing = null }

    /** Dev (adb `cl_dev_ring`): speaking avatars of these user ids at the call surfaces' sizes (tile 120 / stage 52 / roster 32 / pill 24), drawn by the real `SpeakingAvatar`. */
    internal var devRing by mutableStateOf<List<String>>(emptyList())

    /** Dev (adb `cl_dev_moment`): play a scene now, ignoring ledger / dice / quiet. Not counted as a find. */
    fun debugPlay(id: String, serverId: String? = null) {
        val def = catalog[id] ?: return
        playing = Playing(def, ++seq, serverId, "this server")
    }
}

@Composable
internal fun MomentHost() {
    val p = Moments.playing
    // Only while the app is on screen: a backgrounded app has nothing to play a moment over, and this tick woke the process every 2 s.
    val momentLifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(Unit) { momentLifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) { while (true) { delay(2000); Moments.pollPending() } } }
    MomentClock()
    DevRingOverlay()
    EggWatchers()
    CallEggsHost()
    // Its own window, created after whatever sheet / dialog asked for it, so the moment always plays ABOVE them (desktop: z 50000, over every modal).
    // A stage moment owns the screen (a tap or Back skips); a passive one is a see-through, untouchable layer: touches go to the app beneath.
    p?.let { pl -> androidx.compose.runtime.key(pl.seq) { MomentWindow(pl.def.stage) { MomentStage(pl) } } }
    Moments.inviteFor?.let { (id, name) -> InvitePeopleSheet(id, name) { Moments.inviteFor = null } }
}

/** The clock-driven moments (desktop `MomentClock`): New Year's Day, account anniversary, Feb 29, Pi Day, 12 hours open, New Year's midnight in a call. */
@Composable
private fun MomentClock() {
    val openSince = remember { System.currentTimeMillis() }
    WhileStarted {   // battery-3: a core read every minute is only for a person looking at the app
        var midnight: kotlinx.coroutines.Job? = null
        while (true) {
            val now = System.currentTimeMillis(); val tz = TimeZone.getDefault().getOffset(now) / 60_000
            val inCall = CallManager.state.value !is CallManager.State.Idle
            runCatching { withContext(Dispatchers.IO) { Core.engine.momentClockDue(now, tz, openSince) } }.getOrDefault(emptyList()).forEach { Moments.request(it) }
            if (uniffi.cl_ffi.momentNyeCallDue(now, inCall, tz)) Moments.request("nye-call")
            val ms = uniffi.cl_ffi.momentMsUntilNewYear(now, tz)
            if (midnight?.isActive != true && ms in 1..120_000) midnight = launch {
                delay(ms + 50)
                val n = System.currentTimeMillis()
                if (uniffi.cl_ffi.momentNyeCallDue(n, CallManager.state.value !is CallManager.State.Idle, TimeZone.getDefault().getOffset(n) / 60_000)) Moments.request("nye-call")
            }
            delay(60_000)
        }
    }
}

private const val STAGE_W = 480f

@Composable
private fun MomentWindow(stage: Boolean, content: @Composable () -> Unit) {
    androidx.compose.ui.window.Dialog(
        onDismissRequest = { if (stage) Moments.done() },
        properties = androidx.compose.ui.window.DialogProperties(dismissOnBackPress = stage, dismissOnClickOutside = false, usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        val window = (androidx.compose.ui.platform.LocalView.current.parent as? androidx.compose.ui.window.DialogWindowProvider)?.window
        androidx.compose.runtime.SideEffect {
            window?.apply {
                clearFlags(android.view.WindowManager.LayoutParams.FLAG_DIM_BEHIND); setDimAmount(0f)
                setLayout(android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.MATCH_PARENT)
                if (!stage) addFlags(android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE)
            }
        }
        content()
    }
}

@Composable
private fun MomentStage(pl: Moments.Playing) {
    val def = pl.def
    val reduce = chat.cipherline.nativeapp.design.LocalCelebrationReduced.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    var t by remember { mutableFloatStateOf(0f) }
    val total = if (reduce) def.stillMs.toFloat() else def.duration.toFloat()
    // The clock: frame time while the app is on screen; a backgrounded app pauses the animation and its clock.
    LaunchedEffect(Unit) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            var last = 0L
            while (true) {
                val n = androidx.compose.runtime.withFrameNanos { it }
                if (last != 0L) t += (n - last) / 1_000_000f
                last = n
                if (!def.stays && t >= total) { Moments.done(); return@repeatOnLifecycle }
                if (reduce && def.stays && t >= total) { /* the card waits on its button */ }
            }
        }
    }
    val skip = { Moments.done() }
    val tm = rememberTextMeasurer()
    val ph = def
    val shell = if (def.stage) Modifier.clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) { skip() }
    else Modifier.pointerInput(Unit) {
        // Passive: a touch skips AND still reaches the app underneath.
        awaitEachGesture { awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial); skip() }
    }
    Box(Modifier.fillMaxSize().then(shell).semantics { liveRegion = LiveRegionMode.Polite; contentDescription = "${def.headline} ${def.line}" }) {
        // The whole scene (scrim AND drawing) fades out together over the exit beat: scenes that draw un-faded props used to hang
        // at full strength over an already-clear app for a frame and vanish ("ghost" over the channel list).
        Canvas(Modifier.fillMaxSize().graphicsLayer {
            alpha = if (reduce || def.stays) 1f else 1f - eInOut(seg(t, ph.exitAt.toFloat(), ph.exitAt + ph.tl[4].toFloat()))
        }) {
            val k = size.width / STAGE_W
            // The shared egg scrim: an even dim with a deeper pool in the middle; dims over the notice beat, fades with the scene.
            val inK = if (reduce) 1f else (t / max(1f, ph.noticeEnd.toFloat())).coerceIn(0f, 1f)
            val outK = if (reduce) 0f else seg(t, ph.exitAt.toFloat(), ph.exitAt + ph.tl[4].toFloat()).let { eInOut(it) }
            val sa = inK; @Suppress("UNUSED_VARIABLE") val unusedOut = outK
            drawRect(Color(0xFF050814).copy(alpha = .78f * sa))
            drawRect(Brush.radialGradient(listOf(Color(0xFF050814).copy(alpha = .5f * sa), Color.Transparent), center = Offset(size.width / 2f, size.height * .47f), radius = size.width * .58f))
            if (reduce) return@Canvas
            withTransform({ translate(size.width / 2f, size.height * .47f); scale(k, k, Offset.Zero) }) {
                val exitAt = if (def.stays) 86_400_000f else ph.exitAt.toFloat()
                momentScene(def.id, MStage(tm, t, STAGE_W, size.height / k, exitAt, ph.tl[4].toFloat()))
            }
        }
        if (reduce) StillCard(def)
        // The one real button (stage moments with an action): up with the punchline.
        val label = def.actionLabel
        if (def.stage && label != null && (reduce || t >= def.readAt)) {
            Box(Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 96.dp)) {
                ClButton(label, onClick = {
                    pl.serverId?.let { Moments.inviteFor = it to (pl.serverName ?: "this server") }
                    Moments.done()
                }, size = ClButtonSize.Lg)
            }
        }
    }
}

@Composable
private fun StillCard(def: MomentDef) {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        androidx.compose.foundation.layout.Column(
            Modifier.padding(horizontal = 24.dp).androidBg(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            chat.cipherline.nativeapp.design.ClText(def.headline, chat.cipherline.nativeapp.design.Cl.Roles.caption, chat.cipherline.nativeapp.design.ClTone.Secondary)
            chat.cipherline.nativeapp.design.ClText(def.line, chat.cipherline.nativeapp.design.Cl.Roles.display, chat.cipherline.nativeapp.design.ClTone.Accent, align = androidx.compose.ui.text.style.TextAlign.Center)
        }
    }
}

private fun Modifier.androidBg(): Modifier = this
    .background(chat.cipherline.nativeapp.design.Cl.Colors.deep, RoundedCornerShape(18.dp))
    .border(1.dp, chat.cipherline.nativeapp.design.Cl.Colors.border, RoundedCornerShape(18.dp))
    .padding(horizontal = 22.dp, vertical = 16.dp)

@Composable
private fun DevRingOverlay() {
    val ids = Moments.devRing
    if (ids.isEmpty()) return
    androidx.compose.ui.window.Dialog(onDismissRequest = { Moments.devRing = emptyList() }, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false)) {
        androidx.compose.foundation.layout.Column(Modifier.fillMaxSize().background(chat.cipherline.nativeapp.design.Cl.Colors.abyss).padding(24.dp), verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(28.dp)) {
            ids.forEach { id ->
                chat.cipherline.nativeapp.design.ClText(id.take(8) + "  ring " + (chat.cipherline.nativeapp.calls.CallPersonalization.ringColor(id).let { "#%06x".format(it.value.toLong().shr(32).toInt() and 0xFFFFFF) }), chat.cipherline.nativeapp.design.Cl.Roles.caption)
                androidx.compose.foundation.layout.Row(horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(20.dp), verticalAlignment = Alignment.CenterVertically) {
                    for (s in listOf(120, 52, 32, 24)) chat.cipherline.nativeapp.calls.SpeakingAvatar(id, "x", s.dp, speaking = true, glow = if (s > 64) 16.dp else if (s > 40) 6.dp else 4.dp)
                }
            }
        }
    }
}
