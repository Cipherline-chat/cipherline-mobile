package chat.cipherline.nativeapp.calls

import android.app.Activity
import android.app.PendingIntent
import android.app.PictureInPictureParams
import android.app.RemoteAction
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.os.Build
import android.util.Rational
import androidx.compose.animation.core.animateFloat
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.width
import androidx.compose.ui.draw.alpha
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.design.ClDark as Cl   // call-popups-dark: everything that opens over a call is a dark island
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import io.livekit.android.renderer.TextureViewRenderer
import io.livekit.android.room.track.VideoTrack
import kotlinx.coroutines.flow.MutableStateFlow
import java.lang.ref.WeakReference

/**
 * Picture-in-Picture (gap-calls U6; call-pip pass 2026-11-16, docs/design/call-layouts.md "Picture-in-Picture").
 *
 * WHEN: leaving the app (Home / the home gesture) during a call while a REMOTE camera or share is on ([PipPolicy]; your own camera does
 * not count — owner report 2026-11-19: a window of nothing/yourself is pointless) shrinks the call into the PiP window (Android 12+ auto-enter; older on `onUserLeaveHint`). An audio-only call does NOT
 * enter PiP (Android convention; WhatsApp / Discord / the phone app do the same): its home outside the app is the ongoing-call
 * notification with Mute / Hang up. A call already in PiP that turns audio-only stays in PiP and shows the person instead.
 *
 * WHAT ([pick], [PipSelector], android-call-2 / owner 2026-11-20): only another person's video — a remote camera or a remote share
 * you watch; shares rank above cameras; among several of the top rank, whoever has been talking for a full second takes the window
 * and keeps it until someone else does. Your own camera never fills it. No such video = no PiP (an open window closes after a
 * 1.5 s grace, showing the person rather than a black frame meanwhile). Only the shown item is received (CallRoom pip rule). No app
 * chrome inside: no header, console, nav, sheets or toasts — closed / held while in PiP.
 *
 * WINDOW: aspect ratio follows the content (the camera's real portrait / landscape shape, a share's 16:9, 1:1 for a person),
 * clamped to Android's 1:2.39–2.39:1; `sourceRectHint` = the shown tile's bounds on the call page, so the enter animation grows from
 * it; seamless resize only for video. Remote actions: Mute / Unmute, Camera on / off (only when this account may publish video in this
 * call AND the camera permission is granted — PiP cannot ask), Leave. The call ending closes the window by itself.
 */
object Pip {
    val inPip = MutableStateFlow(false)
    private var activity: WeakReference<Activity>? = null
    const val ACTION = "chat.cipherline.nativeapp.PIP_ACTION"
    const val EXTRA_KIND = "kind"

    /** Set by the call page: may this account publish its camera in this call (plan + channel permission + not moderator-disabled)? */
    @Volatile var cameraAllowed = false
    /** The shown tile's bounds on the call page (window coordinates), for a smooth enter animation. */
    @Volatile var hint: android.graphics.Rect? = null
    /** The item PiP shows right now ("<id>|Camera" / "<id>|Share" / "<id>|Person"), so the call page's tile can report [hint]. */
    val currentKey = MutableStateFlow<String?>(null)

    fun attach(a: Activity) { activity = WeakReference(a) }

    private fun eligible(): Boolean {
        val s = CallManager.state.value as? CallManager.State.InCall ?: return false
        return remoteVideo(s.room.tiles.value)
    }

    /** Somebody ELSE has a camera or share on (the stage's own "has picture" fact: `Tile.camera` / `Tile.screen` are null when off). */
    fun remoteVideo(tiles: List<CallRoom.Tile>): Boolean {
        val c = candidates(tiles)
        return PipPolicy.allowed(c.count { it.kind == PipSelector.Kind.Camera }, c.count { it.kind == PipSelector.Kind.Share })
    }

    // ── what to show ────────────────────────────────────────────────────────────────

    sealed class Choice {
        abstract val key: String
        data class Video(val tile: CallRoom.Tile, val track: VideoTrack, val share: Boolean, val aspect: Float?) : Choice() {
            override val key get() = tile.identity + if (share) "|Share" else "|Camera"
        }
        data class Person(val tile: CallRoom.Tile, val others: Int) : Choice() { override val key get() = tile.identity + "|Person" }
        object Nobody : Choice() { override val key get() = "none" }
    }

    // A run that was not sampled for 1.5 s (PiP closed, call page in front) cannot "continue" through that gap.
    private val selector = PipSelector(maxSampleGapMs = 1_500)
    /** identity -> last moment their received audio was above [LOUD] (read from WebRTC stats while PiP is evaluated). */
    private val loudAt = java.util.concurrent.ConcurrentHashMap<String, Long>()
    /** identity -> when a level was last read for them (fresh = the level, not the SFU's smoothed flag, decides "speaking"). */
    private val levelSeenAt = java.util.concurrent.ConcurrentHashMap<String, Long>()
    /** Linear `audioLevel` (0..1) above which the received audio counts as speech (the SFU's own threshold is about 0.018). */
    const val LOUD = 0.012
    /** A speaker stays "speaking" this long after the last loud sample (word gaps), but their run is measured to that last loud sample. */
    const val GAP_MS = 250L
    private const val LEVEL_FRESH_MS = 800L
    /** identity -> when their level could NOT be read (no track / no stats): only then does the SFU flag alone decide. */
    private val levelUnavailAt = java.util.concurrent.ConcurrentHashMap<String, Long>()

    /** Reads the received audio level of everyone the SFU flags as speaking. Called every 100 ms by the PiP window while someone talks. */
    suspend fun sampleLevels(room: CallRoom) {
        val now = System.currentTimeMillis()
        for (t in room.tiles.value) {
            if (t.isLocal || !t.speaking || t.micMuted) continue
            val level = room.remoteAudioLevel(t.identity)
            if (level == null) { levelUnavailAt[t.identity] = now; continue }
            val was = loudAt[t.identity]?.let { now - it <= GAP_MS } == true
            levelSeenAt[t.identity] = now
            if (level >= LOUD) loudAt[t.identity] = now
            val isNow = level >= LOUD
            if (isNow != was) chat.cipherline.nativeapp.core.ClLog.d("Pip", "audio ${t.identity.take(8)} ${if (isNow) "LOUD" else "quiet"} level=${"%.3f".format(level)} sfuFlag=${t.speaking}")
        }
    }

    /** "Speaking" as PiP decides it: the SFU flag AND actual audio within [GAP_MS] (no reading yet = not yet; unreadable = the flag alone). Pure over its inputs. */
    internal fun heardSpeaking(flagged: List<String>, now: Long, loud: Map<String, Long>, seen: Map<String, Long>, unavail: Map<String, Long> = emptyMap()): Pair<Set<String>, Map<String, Long>> {
        val speaking = LinkedHashSet<String>(); val activeAt = HashMap<String, Long>()
        for (id in flagged) {
            val s = seen[id]
            if (s != null && now - s <= LEVEL_FRESH_MS) { val l = loud[id]; if (l != null && now - l <= GAP_MS) { speaking += id; activeAt[id] = l } }
            // No level yet: wait for the first reading (the flag alone would start the run up to a second early); the flag decides only
            // when the level is known to be unreadable.
            else if (unavail[id]?.let { now - it <= 2_000L } == true) speaking += id
        }
        return speaking to activeAt
    }
    private val voicePick = SpeakerPick(holdMs = 1_000, minShowMs = 3_000)
    private var selectorRoom: WeakReference<CallRoom>? = null

    /** The PiP candidates (PipSelector rule 1): remote cameras + remote shares this viewer watches, in the call's order. */
    fun candidates(tiles: List<CallRoom.Tile>): List<PipSelector.Candidate> = tiles.filter { !it.isLocal }.flatMap { t ->
        listOfNotNull(
            t.screen?.let { PipSelector.Candidate(t.identity, PipSelector.Kind.Share) },
            t.camera?.let { PipSelector.Candidate(t.identity, PipSelector.Kind.Camera) },
        )
    }

    /**
     * The one rule both the window (aspect / actions) and its content use: [PipSelector] (android-call-2, owner 2026-11-20). Your own
     * camera never fills the window. With no candidate there is no PiP; while an open window is closing (the grace after the last
     * picture stopped) it shows the person, never a black frame.
     */
    @Synchronized
    fun pick(room: CallRoom, tiles: List<CallRoom.Tile> = room.tiles.value): Choice {
        val now = System.currentTimeMillis()
        if (selectorRoom?.get() !== room) { selectorRoom = WeakReference(room); selector.reset() }
        val remotes = tiles.filter { !it.isLocal }
        val (speaking, activeAt) = heardSpeaking(remotes.filter { it.speaking && !it.micMuted }.map { it.identity }, now, loudAt, levelSeenAt, levelUnavailAt)
        val chosen = selector.update(candidates(tiles), speaking, now, remotes.associate { it.identity to it.lastSpokeAt }, activeAt)
        if (chosen != null) {
            val t = remotes.first { it.identity == chosen.owner }
            return if (chosen.kind == PipSelector.Kind.Share) Choice.Video(t, t.screen!!, true, t.forItem(StageLayout.Kind.Share).videoAspect)
            else Choice.Video(t, t.camera!!, false, aspectOf(t))
        }
        if (remotes.isEmpty()) return Choice.Nobody
        val id = voicePick.update(speaking, remotes.map { it.identity }.toSet(), now)
        val t = remotes.firstOrNull { it.identity == id } ?: remotes.first()
        return Choice.Person(t, remotes.size - 1)
    }

    private fun aspectOf(t: CallRoom.Tile): Float? {
        val a = (if (t.video === t.camera) t.videoAspect else null) ?: return null
        if (!t.isLocal) return a
        // Our own camera: the publication reports the sensor's landscape size, but the frames are rotated with the screen
        // (seen live: a portrait self-view in a landscape window with wide bars). Follow the screen orientation.
        // (the DISPLAY's rotation — the activity's own configuration is the PiP window's shape while in PiP)
        val rot = runCatching { (activity?.get()?.getSystemService(Context.DISPLAY_SERVICE) as? android.hardware.display.DisplayManager)?.getDisplay(android.view.Display.DEFAULT_DISPLAY)?.rotation }.getOrNull() ?: android.view.Surface.ROTATION_0
        val portrait = rot == android.view.Surface.ROTATION_0 || rot == android.view.Surface.ROTATION_180
        val wide = maxOf(a, 1f / a)
        return if (portrait) 1f / wide else wide
    }

    /** Android allows 1:2.39 to 2.39:1. */
    private fun rational(a: Float?): Rational {
        val v = (a ?: (9f / 16f)).coerceIn(1f / 2.39f + 0.01f, 2.39f - 0.01f)
        return Rational((v * 1000).toInt(), 1000)
    }

    // ── the window ──────────────────────────────────────────────────────────────────

    private var lastSig: String? = null

    private fun params(a: Activity): PictureInPictureParams {
        val st = CallManager.state.value as? CallManager.State.InCall
        val room = st?.room
        val mic = room?.micOn?.value ?: true
        val cam = room?.cameraOn?.value ?: false
        val choice = room?.let { pick(it) } ?: Choice.Nobody
        currentKey.value = choice.key
        fun act(code: Int, kind: String, icon: Int, title: String) = RemoteAction(
            Icon.createWithResource(a, icon), title, title,
            PendingIntent.getBroadcast(a, 40 + code, Intent(ACTION).setPackage(a.packageName).putExtra(EXTRA_KIND, kind), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT),
        )
        val camPermission = a.checkSelfPermission(android.Manifest.permission.CAMERA) == android.content.pm.PackageManager.PERMISSION_GRANTED
        val all = buildList {
            add(act(0, "mute", if (mic) R.drawable.ic_pip_mic else R.drawable.ic_pip_mic_off, if (mic) "Mute" else "Unmute"))
            // Camera only when it can really be turned on from here (plan + channel + moderator + OS permission; PiP cannot prompt).
            if (cameraAllowed && (cam || camPermission)) add(act(2, "camera", if (cam) R.drawable.ic_pip_videocam else R.drawable.ic_pip_videocam_off, if (cam) "Turn camera off" else "Turn camera on"))
            add(act(1, "leave", R.drawable.ic_pip_hangup, "Leave Call"))
        }
        val max = runCatching { a.maxNumPictureInPictureActions }.getOrDefault(3)
        val actions = if (all.size <= max) all else all.filterIndexed { i, _ -> i == 0 || i == all.lastIndex }
        val aspect = when (choice) {
            is Choice.Video -> rational(choice.aspect ?: if (choice.share) 16f / 9f else null)
            else -> Rational(1, 1)
        }
        val b = PictureInPictureParams.Builder().setAspectRatio(aspect).setActions(actions)
        hint?.let { b.setSourceRectHint(it) }
        // Seamless resize suits video; a person / "sharing" card re-lays out cleanly instead of being stretched mid-resize.
        if (Build.VERSION.SDK_INT >= 31) b.setAutoEnterEnabled(eligible()).setSeamlessResizeEnabled(choice is Choice.Video)
        if (Build.VERSION.SDK_INT >= 33) b.setTitle(st?.title ?: "Call")
        lastSig = "$aspect|${actions.joinToString { it.title }}|${eligible()}|$hint|${choice is Choice.Video}"
        return b.build()
    }

    /** Keep the system's idea of "can auto-enter", the aspect ratio and the action icons current (only when something changed). */
    fun refresh(force: Boolean = false) {
        val a = activity?.get() ?: return
        if (Build.VERSION.SDK_INT < 26 || a.isDestroyed) return
        val before = lastSig
        val p = runCatching { params(a) }.getOrNull() ?: return
        if (!force && before == lastSig) return
        runCatching { a.setPictureInPictureParams(p) }
    }

    /** `Activity.onUserLeaveHint` (Android 11 and older; 12+ auto-enters from [refresh]'s params). */
    fun onUserLeaveHint(a: Activity) {
        if (Build.VERSION.SDK_INT in 26..30 && eligible()) runCatching { a.enterPictureInPictureMode(params(a)) }
    }

    fun onModeChanged(inMode: Boolean) {
        inPip.value = inMode; chat.cipherline.nativeapp.core.ClLog.i("Pip", "pip=$inMode")
        // Safety net (owner 2026-11-21: a window with nobody's picture in it): if the system put us in PiP while no remote picture is
        // on (stale auto-enter params, an OEM path), close it at once — the call's audio carries on in the foreground service.
        if (inMode && !eligible()) { chat.cipherline.nativeapp.core.ClLog.i("Pip", "entered with no remote picture: closing"); android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({ if (inPip.value && !eligible()) closeIfOpen() }, 400) }
    }

    /** The call ended while in PiP: close the window instead of leaving a frozen frame floating. */
    fun closeIfOpen() {
        val a = activity?.get() ?: return
        if (inPip.value && !a.isFinishing) { chat.cipherline.nativeapp.core.ClLog.i("Pip", "call over: closing the PiP window"); runCatching { a.moveTaskToBack(true) } }
    }
}

class PipActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val s = CallManager.state.value as? CallManager.State.InCall
        val kind = intent.getStringExtra(Pip.EXTRA_KIND)
        when (kind) {
            "mute" -> s?.let { CallManager.setMic(!it.room.micOn.value) }
            "camera" -> s?.let { if (Pip.cameraAllowed || it.room.cameraOn.value) CallManager.setCamera(!it.room.cameraOn.value) }
            "leave" -> CallManager.leave()
        }
        chat.cipherline.nativeapp.core.ClLog.i("Pip", "action $kind")
        // The icon follows at once (the state flows refresh it too, a moment later).
        android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({ Pip.refresh(force = true) }, 150)
    }
}

private val PipName = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 12.sp, lineHeight = 15.sp)

/**
 * What the PiP window shows: drawn over the whole app (hook: one line in AppRoot next to `CallOverlay()`), only while the activity
 * is in PiP. Dark app background, no chrome; one small name label (12 sp, legible at the smallest PiP size).
 */
@Composable
fun PipOverlay() = androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) { PipOverlayIsland() }   // call-popups-dark: a call surface = dark island

@Composable
private fun PipOverlayIsland() {
    val inPip by Pip.inPip.collectAsState()
    if (!inPip) return
    val st by CallManager.state.collectAsState()
    val s = st as? CallManager.State.InCall
    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss), contentAlignment = Alignment.Center) {
        if (s == null) {
            // The call ended (or is being set up) while in PiP: never linger on a frozen frame.
            if (st is CallManager.State.Idle) LaunchedEffect(Unit) { Pip.closeIfOpen() }
            else PipPerson(null, "Connecting…", 0, speaking = false, muted = false)
            return@Box
        }
        val tiles by s.room.tiles.collectAsState()
        val phase by s.room.phaseShown.collectAsState()   // conn-stability: a blip is not announced
        val rx by s.room.rxStates.collectAsState()
        // Re-evaluated every 100 ms while someone talks: a held speaker must take over even when nothing else changes (tiles only
        // change when someone STARTS or STOPS talking), and the received audio level is read on each pass (see sampleLevels).
        var tick by androidx.compose.runtime.remember { androidx.compose.runtime.mutableIntStateOf(0) }
        val anyoneTalking = tiles.any { !it.isLocal && it.speaking }
        LaunchedEffect(anyoneTalking) { while (anyoneTalking) { Pip.sampleLevels(s.room); kotlinx.coroutines.delay(100); tick++ } }
        val choice = remember(tiles, tick) { Pip.pick(s.room, tiles) }
        LaunchedEffect(choice.key) { Pip.currentKey.value = choice.key; chat.cipherline.nativeapp.core.ClLog.i("Pip", "shows ${choice.key.substringAfter('|')} of ${choice.key.substringBefore('|').take(8)}"); Pip.refresh() }
        // Only the shown person keeps receiving (CallRoom: background + pip rule).
        val pipId = (choice as? Pip.Choice.Video)?.tile?.identity
        LaunchedEffect(pipId) { s.room.setPipVideo(pipId) }
        DisposableEffect(Unit) { onDispose { s.room.setPipVideo(null) } }
        // The picture is gone while the window is open (the last remote camera / share turned off): close the window instead of
        // leaving a blank avatar tile floating. A short grace rides out a reconnect blip.
        val hasPicture = Pip.remoteVideo(tiles)
        LaunchedEffect(hasPicture) {
            if (PipPolicy.shouldClose(windowOpen = true, allowed = hasPicture)) { kotlinx.coroutines.delay(PipPolicy.CLOSE_GRACE_MS); if (!Pip.remoteVideo(s.room.tiles.value)) Pip.closeIfOpen() }
        }
        when (choice) {
            is Pip.Choice.Video -> {
                val t = choice.tile
                val stalled = !t.isLocal && choice.track.sid?.let { rx[it] }?.let { it != RxVideoWatch.State.Ok } == true
                if (stalled) PipPerson(t, "Reconnecting…", 0, speaking = t.speaking, muted = t.micMuted)
                else {
                    // The person under the picture: a speaker switch or a resuming layer shows them, not a dark frame (seen live).
                    PipPerson(t, null, 0, speaking = false, muted = false, nameless = true)
                    PipVideo(s.room, choice.track, mirror = t.isLocal && t.mirror)
                    if (!choice.share) PipLabel(if (t.isLocal) "You" else t.name, muted = t.micMuted, share = choice.share, modifier = Modifier.align(Alignment.BottomStart))
                }
            }
            is Pip.Choice.Person -> PipPerson(choice.tile, null, choice.others, speaking = choice.tile.speaking && !choice.tile.micMuted, muted = choice.tile.micMuted)
            // Reconnecting: the pill on top says it; no second "Connecting…" line under it.
            Pip.Choice.Nobody -> PipPerson(null, when (phase) { CallRoom.Phase.Connected -> "Waiting for others…"; CallRoom.Phase.Reconnecting -> null; else -> "Connecting…" }, 0, speaking = false, muted = false)
        }
        if (phase == CallRoom.Phase.Reconnecting) Box(
            Modifier.align(Alignment.TopCenter).padding(6.dp).background(Color.Black.copy(alpha = 0.6f), RoundedCornerShape(50)).padding(horizontal = 8.dp, vertical = 3.dp),
        ) { ClText("Reconnecting…", PipName, color = Cl.Colors.glow, maxLines = 1) }
    }
}

/** A person in PiP (audio, or a camera that is recovering): avatar in the speaking ring, name, "+N", or a status line. */
@Composable
private fun PipPerson(t: CallRoom.Tile?, status: String?, others: Int, speaking: Boolean, muted: Boolean, nameless: Boolean = false) {
    BoxWithConstraints(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        val av = (minOf(maxWidth, maxHeight) * 0.42f).coerceIn(32.dp, 72.dp)
        val nameMax = maxWidth * 0.7f
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp),
            modifier = Modifier.semantics(mergeDescendants = true) { contentDescription = listOfNotNull(t?.name, status, if (others > 0) "and $others others" else null).joinToString(", ") }) {
            if (t != null) Box {
                // No ring or halo around the picture in the window (owner 2026-11-21): the real profile picture (initials when they
                // have none) and, while they talk, a small level badge that is driven by the same speaking flag the window re-reads.
                chat.cipherline.nativeapp.design.ClAvatar(t.identity, t.name, size = av, modifier = Modifier.alpha(if (muted) 0.5f else 1f))
                if (speaking && !muted) PipSpeakingBars(Modifier.align(Alignment.BottomEnd))
                if (muted) Box(Modifier.align(Alignment.BottomEnd).size(16.dp).background(Cl.Colors.flash, CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.MicOff, 9.dp, Color.White) }
            } else ClIcon(ClIcons.PhoneCall, 28.dp, Cl.Colors.lume)
            if (!nameless) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                if (t != null) ClText(if (t.isLocal) "You" else t.name, PipName, color = Cl.Colors.text, maxLines = 1, modifier = Modifier.widthIn(max = nameMax))
                if (others > 0) ClText("+$others", PipName, color = Cl.Colors.muted, maxLines = 1)
            }
            if (status != null) ClText(status, PipName, color = Cl.Colors.muted, maxLines = 1)
        }
    }
}

/** Three bars that move while somebody talks (the window's speaking indicator; static under Reduce Motion). */
@Composable
private fun PipSpeakingBars(modifier: Modifier) {
    val reduce = chat.cipherline.nativeapp.design.LocalReduceMotion.current
    val t = androidx.compose.animation.core.rememberInfiniteTransition(label = "pipBars")
    Row(modifier.size(18.dp).background(Cl.Colors.lume, CircleShape).padding(horizontal = 4.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(1.5.dp, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically) {
        for (i in 0 until 3) {
            val h by t.animateFloat(0.35f, 1f, androidx.compose.animation.core.infiniteRepeatable(androidx.compose.animation.core.tween(380 + i * 110, easing = androidx.compose.animation.core.LinearEasing), androidx.compose.animation.core.RepeatMode.Reverse, androidx.compose.animation.core.StartOffset(i * 90)), label = "bar$i")
            Box(Modifier.width(2.dp).fillMaxHeight(if (reduce) 0.7f else h).background(Cl.Colors.onLume, RoundedCornerShape(1.dp)))
        }
    }
}

@Composable
private fun PipLabel(name: String, muted: Boolean, share: Boolean, modifier: Modifier) {
    Row(
        modifier.padding(6.dp).background(Color.Black.copy(alpha = 0.55f), RoundedCornerShape(50)).padding(horizontal = 7.dp, vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        if (muted) ClIcon(ClIcons.MicOff, 10.dp, CallLook.selfRed)
        if (share) ClIcon(ClIcons.ScreenShare, 10.dp, Cl.Colors.muted)
        ClText(name, PipName, color = Color.White, maxLines = 1, modifier = Modifier.widthIn(max = 140.dp))
    }
}

@Composable
private fun PipVideo(call: CallRoom, track: VideoTrack, mirror: Boolean) {
    val holder = remember(track) { arrayOfNulls<TextureViewRenderer>(1) }
    androidx.compose.runtime.key(track) {
        AndroidView(
            // WRAP + centre inside a frame: a TextureView only letterboxes (FIT) when it may size itself to the picture — never stretched.
            factory = { ctx -> android.widget.FrameLayout(ctx).also { host -> TextureViewRenderer(ctx).also { r -> if (call.initRenderer(r)) { r.setScalingType(livekit.org.webrtc.RendererCommon.ScalingType.SCALE_ASPECT_FIT); r.setMirror(mirror); track.addRendererWhenAttached(r) }; holder[0] = r; host.addView(r, android.widget.FrameLayout.LayoutParams(-2, -2, android.view.Gravity.CENTER)) } } },
            modifier = Modifier.fillMaxSize(),
        )
    }
    DisposableEffect(track) { onDispose { holder[0]?.let { track.removeRenderer(it); it.release() } } }
}
