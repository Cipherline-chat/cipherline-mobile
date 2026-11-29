package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi

/** In-memory egg trackers that live across screens (desktop `milestones.ts` leave-and-rejoin map, never persisted). */
internal object EggTrack {
    private class Left(val at: Long, var gone: Boolean)
    private val left = HashMap<String, Left>()
    private const val REJOIN_WINDOW_MS = 60_000L

    fun serverLeft(id: String, now: Long = System.currentTimeMillis()) { synchronized(left) { left[id] = Left(now, false) } }

    /** A server left inside the last minute that was SEEN absent from your list and then reappeared = the revolving door. */
    fun serverRejoined(currentIds: Collection<String>, now: Long = System.currentTimeMillis()): Boolean = synchronized(left) {
        var hit = false
        val it = left.entries.iterator()
        while (it.hasNext()) {
            val (id, e) = it.next()
            if (now - e.at > REJOIN_WINDOW_MS || now < e.at) { it.remove(); continue }
            if (id !in currentIds) e.gone = true else if (e.gone) { hit = true; it.remove() }
        }
        hit
    }
}

/**
 * Count watchers (desktop `useCountMilestone`, first-friend effect, `serverRejoined`): a milestone is only SEEN when the count
 * crosses it while the app is open — the first reading after a load never counts, and a jump of more than two is a resync.
 */
@Composable
internal fun EggWatchers() {
    LaunchedEffect(Unit) {
        var friends: Int? = null
        var servers: Int? = null
        var friendsReady = false
        // Seed from the cache so the first event is compared against something real.
        withContext(Dispatchers.IO) {
            friends = runCatching { Core.engine.friends()?.accepted?.size }.getOrNull()
            servers = runCatching { Core.engine.servers()?.size }.getOrNull()
        }
        launch { delay(8_000); KeepsakeShare.refresh() }
        Core.events.collect { ev ->
            when (ev) {
                is EngineEventFfi.FriendsChanged -> {
                    launch { KeepsakeShare.refresh() }
                    val cur = withContext(Dispatchers.IO) { runCatching { Core.engine.friends()?.accepted?.size }.getOrNull() }
                    val prev = friends
                    if (cur != null) friends = cur
                    // First friend, ever: seen going 0 -> 1 (a load that already has friends never celebrates).
                    if (prev == 0 && cur != null && cur >= 1) Moments.request("first-friend")
                    if (uniffi.cl_ffi.momentCrossedMilestone(prev?.toLong(), cur?.toLong(), 100)) Moments.request("friends-100")
                    friendsReady = true
                }
                is EngineEventFfi.ServersChanged -> {
                    val list = withContext(Dispatchers.IO) { runCatching { Core.engine.servers() }.getOrNull() }
                    val cur = list?.size
                    val prev = servers
                    if (cur != null) servers = cur
                    if (uniffi.cl_ffi.momentCrossedMilestone(prev?.toLong(), cur?.toLong(), 10)) Moments.request("servers-10")
                    if (list != null && EggTrack.serverRejoined(list.map { it.serverId })) Moments.request("revolving-door")
                }
                else -> {}
            }
        }
    }
}

/** Call-side egg state (desktop `ControlBar` mute-dizzy ref, `AloneEcho`). */
internal object CallEggs {
    var dizzySeq by androidx.compose.runtime.mutableIntStateOf(0)
        private set
    private var mic = emptyList<Long>()
    private var dizzied = false
    fun reset() { mic = emptyList(); dizzied = false }
    /** The mic button was toggled: the 5th toggle inside 2.5 s spins it dizzy (once per call). */
    fun micToggled() {
        val r = runCatching { uniffi.cl_ffi.eggMicStep(mic, System.currentTimeMillis()) }.getOrNull() ?: return
        mic = r.times
        if (r.fire && !dizzied) { dizzied = true; Eggs.found("mute-dizzy"); dizzySeq++ }
    }
}

/**
 * Call eggs (desktop): the 100th connected call, the 11:11 wish when you JOIN a voice channel, and Keys' "echo" line after four minutes
 * alone in a call (once per call, at most every six hours, dismissable). Mounted once with the moment host.
 */
@Composable
internal fun CallEggsHost() {
    val st by chat.cipherline.nativeapp.calls.CallManager.state.collectAsState()
    val inCall = st as? chat.cipherline.nativeapp.calls.CallManager.State.InCall
    val room = inCall?.room
    val phase by (room?.phase ?: kotlinx.coroutines.flow.flowOf(chat.cipherline.nativeapp.calls.CallRoom.Phase.Ended)).collectAsState(chat.cipherline.nativeapp.calls.CallRoom.Phase.Ended)
    val tiles by (room?.tiles ?: kotlinx.coroutines.flow.flowOf(emptyList())).collectAsState(emptyList())
    val connected = inCall != null && phase == chat.cipherline.nativeapp.calls.CallRoom.Phase.Connected
    val alone = connected && tiles.count { !it.isShare } <= 1
    val callId = inCall?.callId
    if (inCall == null) androidx.compose.runtime.LaunchedEffect(Unit) { CallEggs.reset() }

    // 100th connected call + 11:11 voice join: once per call, when the media room connects.
    androidx.compose.runtime.LaunchedEffect(callId, connected) {
        if (!connected || callId == null) return@LaunchedEffect
        withContext(Dispatchers.IO) { runCatching { Core.engine.momentCallConnected() }.getOrNull() }?.let { Moments.request(it) }
        if (inCall?.source is chat.cipherline.nativeapp.calls.CallManager.Source.Voice) {
            val now = System.currentTimeMillis()
            if (uniffi.cl_ffi.momentIsWishTime(now, java.util.TimeZone.getDefault().getOffset(now) / 60_000)) Moments.request("wish")
        }
    }

    // Alone echo.
    var step by androidx.compose.runtime.remember { androidx.compose.runtime.mutableIntStateOf(-1) }
    var dismissed by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(false) }
    val usedFor = androidx.compose.runtime.remember { arrayOf<String?>(null) }
    androidx.compose.runtime.LaunchedEffect(alone, callId) {
        step = -1
        if (!alone || callId == null || usedFor[0] == callId) return@LaunchedEffect
        kotlinx.coroutines.delay(ALONE_AFTER_MS)
        val ok = withContext(Dispatchers.IO) { runCatching { Core.engine.eggClaim("alone-echo", System.currentTimeMillis(), null, 6L * 3_600_000L) }.getOrDefault(false) }
        if (!ok) return@LaunchedEffect
        usedFor[0] = callId; Eggs.found("alone-echo"); dismissed = false; step = 0
        for (i in 1..4) { kotlinx.coroutines.delay(ALONE_STEP_MS); step = i }
    }
    val pool = androidx.compose.runtime.remember { uniffi.cl_ffi.eggPool("alone_echo") }
    val line = if (dismissed || !alone || step < 0 || step >= pool.size) null else pool[step]
    if (line != null) AloneEchoPill(line) { dismissed = true }
}

private val ALONE_AFTER_MS get() = AloneEchoTiming.afterMs
private val ALONE_STEP_MS get() = AloneEchoTiming.stepMs
/** Desktop 4 min / 6.5 s; the dev switch (`--el egg_alone_after_ms`) shortens it for a live check. */
internal object AloneEchoTiming { @Volatile var afterMs = 4 * 60_000L; @Volatile var stepMs = 6_500L }

@Composable
private fun AloneEchoPill(line: String, onDismiss: () -> Unit) {
    androidx.compose.foundation.layout.Box(Modifier.fillMaxSize().statusBarsPadding().padding(top = 64.dp), contentAlignment = androidx.compose.ui.Alignment.TopCenter) {
        androidx.compose.foundation.layout.Row(
            Modifier.padding(horizontal = 16.dp)
                .background(chat.cipherline.nativeapp.design.Cl.Colors.deep, androidx.compose.foundation.shape.RoundedCornerShape(14.dp))
                .border(1.dp, chat.cipherline.nativeapp.design.Cl.Colors.lume.copy(alpha = .25f), androidx.compose.foundation.shape.RoundedCornerShape(14.dp))
                .padding(start = 10.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
            verticalAlignment = androidx.compose.ui.Alignment.CenterVertically, horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp),
        ) {
            val tm = androidx.compose.ui.text.rememberTextMeasurer()
            androidx.compose.foundation.Canvas(Modifier.size(34.dp)) {
                val k = size.width / 120f
                withTransform({ translate(size.width / 2f, size.height / 2f); scale(k, k, androidx.compose.ui.geometry.Offset.Zero) }) { keys(MStage(tm, 0f, 120f, 120f, 1e9f, 1f), 0f, 0f, 110f, "awake", sway = false) }
            }
            chat.cipherline.nativeapp.design.ClText(line, chat.cipherline.nativeapp.design.Cl.Roles.caption, chat.cipherline.nativeapp.design.ClTone.Secondary, modifier = Modifier.weight(1f, fill = false))
            androidx.compose.foundation.layout.Box(Modifier.size(44.dp).clickable(onClick = onDismiss).semantics { contentDescription = "Dismiss" }, contentAlignment = androidx.compose.ui.Alignment.Center) {
                chat.cipherline.nativeapp.design.ClIcon(chat.cipherline.nativeapp.design.ClIcons.Close, 14.dp, chat.cipherline.nativeapp.design.Cl.Colors.faint)
            }
        }
    }
}

/** Desktop `ceilingPush`: three pushes past a volume slider's 200 % ceiling inside six seconds ask for the moment. */
internal object VolumeCeiling {
    private var times = emptyList<Long>()
    fun push() {
        val now = System.currentTimeMillis()
        val next = times.filter { now - it < 6_000 && now >= it } + now
        if (next.size >= 3) { times = emptyList(); Moments.request("volume-ceiling") } else times = next
    }
}

/** keepsake-rain with one of your My Emojis: hand the image to your accepted friends, end-to-end encrypted (desktop `useStatusEmojiShare`). */
internal object KeepsakeShare {
    /** Reads the profile as the server holds it; shares when the effect is keepsake-rain on a `p_<id>` emoji. Idempotent (the core's ledger skips friends who have it). */
    suspend fun refresh() = withContext(Dispatchers.IO) {
        val me = runCatching { org.json.JSONObject(Core.engine.apiJson("GET", "/auth/me", null)) }.getOrNull() ?: return@withContext
        if (me.optString("profile_effect") != "keepsake-rain") return@withContext
        val m = me.optJSONObject("cosmetic_options")?.optJSONObject("e")?.optString("m")?.takeIf { it.startsWith("p_") } ?: return@withContext
        runCatching { Core.engine.shareKeepsakeEmoji(m) }
    }
}
