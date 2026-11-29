package chat.cipherline.nativeapp.calls

import android.content.Context
import android.media.AudioAttributes
import android.media.MediaPlayer
import android.media.SoundPool
import chat.cipherline.nativeapp.core.ClLog as Log
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * The call cues, desktop `utils/notificationSounds.ts` + `ringback.ts` + `rareRingtone.ts`.
 *
 * Same rules as desktop's `resolve()`: one gate (`notif.sounds_enabled`) and two volumes — the
 * cue's stock level on desktop's loudness ladder (or, for the incoming ring, the "Incoming calls"
 * slider `notif.ring_volume`) times `notif.master_volume`. The per-event overrides were removed
 * from desktop Settings (2026-11-08), so there are none here either. A resolved volume of 0 stays
 * silent. The bundled files are the project's own synthesised set (apps/desktop/public/sounds,
 * generated in-house), copied unchanged into res/raw.
 *
 * Routing: in-call cues use USAGE_VOICE_COMMUNICATION so they follow the call's audio route
 * (earpiece / speaker / Bluetooth / wired, A10) like desktop's cues follow its chosen output;
 * the ring uses USAGE_NOTIFICATION_RINGTONE (the phone's ring route and volume).
 */
object CallSounds {
    private const val TAG = "CallSounds"

    /** Desktop `SoundCategory` → file + stock volume (DEFAULT_SOUND_PREFS). */
    enum class Cue(val res: Int, val volume: Float) {
        Join(R.raw.cl_join_call_sound, 0.7f),
        Leave(R.raw.cl_leave_call, 0.7f),
        Mute(R.raw.cl_mute, 0.55f),
        Unmute(R.raw.cl_unmute, 0.55f),
        Deafen(R.raw.cl_deafen, 0.55f),
        Undeafen(R.raw.cl_undeafen, 0.55f),
        CameraOn(R.raw.cl_camera_on, 0.55f),
        CameraOff(R.raw.cl_camera_off, 0.55f),
        ScreenShareOn(R.raw.cl_screenshare_started, 0.7f),
        ScreenShareOff(R.raw.cl_screenshare_ended, 0.7f),
        CallEnded(R.raw.cl_call_ended, 0.7f),
        CallMoved(R.raw.cl_reconnected, 0.7f),
        Prompt(R.raw.cl_call_prompt, 0.8f),
        ViewerJoin(R.raw.cl_stream_viewer_join, 0.7f),
        ViewerLeave(R.raw.cl_stream_viewer_leave, 0.7f),
        /** ACC-060: desktop's in-app cues for a friend request arriving / being accepted (DEFAULT_SOUND_PREFS 0.9). */
        FriendRequest(R.raw.cl_friend_request, 0.9f),
        FriendAccepted(R.raw.cl_friend_accepted, 0.9f),
        /** "Beacon": you were added to a group. "Anchor": you pinned a message (0.55). */
        Invite(R.raw.cl_invite, 0.9f),
        Pinned(R.raw.cl_pinned, 0.55f),
        /** lane annotation: someone asks to draw on your video (desktop `annotation_request` = sounds/subtle.wav, 1.0). */
        AnnotationRequest(R.raw.cl_annotation_request, 1.0f);

        /** A call cue (silent under Do Not Disturb, [CallDnd]). The social / housekeeping cues are not. */
        val isCall: Boolean get() = this !in NON_CALL
        companion object { val NON_CALL = setOf(FriendRequest, FriendAccepted, Invite, Pinned) }
    }

    private const val RING_ODDS = 1000

    private var app: Context? = null
    private var pool: SoundPool? = null
    private val ids = mutableMapOf<Cue, Int>()
    private val loaded = mutableSetOf<Int>()
    private var loop: MediaPlayer? = null
    private var loopName = ""
    /** What the last [play] / loop start decided, for tests and `adb logcat -s CallSounds`. */
    @Volatile var lastEvent: String = ""
        private set

    private fun setting(key: String): String? = MainSafeSettings.get(key)
    private fun num(key: String, def: Float) = setting(key)?.toFloatOrNull() ?: def
    private fun on(key: String, def: Boolean) = setting(key)?.toBooleanStrictOrNull() ?: def

    /** Desktop resolve(): null = stay silent. [ring] = the incoming-ring slider replaces the stock volume. */
    internal fun resolveVolume(stock: Float, ring: Boolean = false, app: Boolean = false): Float? {
        if (!on("notif.sounds_enabled", true)) return null
        // ACC-059 (desktop `sound_groups.app`): the collapsed "App sounds" row is a gate AND a volume scalar over every cue that
        // is not one of the primary categories (message / mention / incoming ring / outgoing ringback).
        if (app && !on("notif.app_sounds_enabled", true)) return null
        val grp = if (app) (num("notif.app_sounds_volume", 100f) / 100f).coerceIn(0f, 1f) else 1f
        val cat = if (ring) (num("notif.ring_volume", 70f) / 100f).coerceIn(0f, 1f) else stock
        val v = (cat * grp * (num("notif.master_volume", 80f) / 100f)).coerceIn(0f, 1f)
        return if (v == 0f) null else v
    }

    @Synchronized
    fun init(context: Context) {
        if (pool != null) return
        MainSafeSettings.warm("notif.app_sounds_enabled", "notif.app_sounds_volume", "notif.ringback_enabled")
        val c = context.applicationContext
        app = c
        val attrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build()
        val p = SoundPool.Builder().setMaxStreams(4).setAudioAttributes(attrs).build()
        p.setOnLoadCompleteListener { _, id, status -> if (status == 0) synchronized(loaded) { loaded += id } }
        for (cue in Cue.entries) ids[cue] = p.load(c, cue.res, 1)
        pool = p
    }

    /** One-shot cue. Silent (and logged) when the prefs say so. */
    fun play(cue: Cue) {
        if (cue.isCall && CallDnd.active()) { lastEvent = "dnd:${cue.name}"; Log.i(TAG, lastEvent); return }
        val vol = resolveVolume(cue.volume, app = true)
        if (vol == null) { lastEvent = "silent:${cue.name}"; Log.i(TAG, lastEvent); return }
        val p = pool ?: return
        val id = ids[cue] ?: return
        val ready = synchronized(loaded) { id in loaded }
        if (!ready) { lastEvent = "notloaded:${cue.name}"; Log.i(TAG, lastEvent); return }
        p.play(id, vol, vol, 1, 0, 1f)
        lastEvent = "play:${cue.name}@${"%.2f".format(vol)}"
        Log.i(TAG, lastEvent)
    }

    private fun startLoop(name: String, res: Int, vol: Float, usage: Int) {
        stopLoop()
        val c = app ?: return
        val mp = MediaPlayer()
        runCatching {
            mp.setAudioAttributes(AudioAttributes.Builder().setUsage(usage).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
            c.resources.openRawResourceFd(res).use { mp.setDataSource(it.fileDescriptor, it.startOffset, it.length) }
            mp.isLooping = true
            mp.setVolume(vol, vol)
            mp.prepare()
            mp.start()
            loop = mp; loopName = name
            lastEvent = "loop:$name@${"%.2f".format(vol)}"
            Log.i(TAG, lastEvent)
        }.onFailure { runCatching { mp.release() }; Log.w(TAG, "loop $name failed: $it") }
    }

    fun stopLoop() {
        val mp = loop ?: return
        loop = null
        runCatching { mp.stop() }; runCatching { mp.release() }
        lastEvent = "loopstop:$loopName"
        Log.i(TAG, lastEvent)
    }

    /**
     * The incoming-call ringtone: `call_sound.wav` looping until [stopLoop], at the ring slider's
     * volume. About one call in 1000 rings with the alternate tune (rareRingtone.ts). Returns
     * whether it is ringing (false = muted / ring 0%), so the notification can stay audible.
     */
    /** Dev (adb `cl_dev_rare`): the next ring takes the 1-in-1000 alternate tune (the roll is simulated; playback and the egg credit are the real path). */
    @Volatile var devForceRare = false
    fun startRing(rare: Boolean = devForceRare.also { devForceRare = false } || (Math.random() * RING_ODDS).toInt() == 0): Boolean {
        if (CallDnd.active()) { lastEvent = "dnd:ring"; Log.i(TAG, lastEvent); return false }
        val vol = resolveVolume(1f, ring = true) ?: run { lastEvent = "silent:ring"; Log.i(TAG, lastEvent); return false }
        startLoop(if (rare) "ring_rare" else "ring", if (rare) R.raw.cl_call_sound_rare else R.raw.cl_call_sound, vol, AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
        // Egg (desktop rareRingtone): counted when the alternate tune actually starts playing, not when it is rolled.
        if (rare && loop != null) chat.cipherline.nativeapp.ui.Eggs.found("rare-ringtone")
        return loop != null
    }

    /** Stops only the incoming ring (never the ringback of a call we are in). */
    fun stopRing() { if (loopName.startsWith("ring") && !loopName.startsWith("ringback")) stopLoop() }
    fun stopRingback() { if (loopName == "ringback") stopLoop() }

    /** Outgoing ringback (`ringing.wav`, category `ringing`, 0.7 × master). The caller caps it at 15 s. */
    fun startRingback() {
        if (CallDnd.active()) { lastEvent = "dnd:ringback"; Log.i(TAG, lastEvent); return }
        // Desktop's own `ringing` category: its own on/off (a primary row, not part of "App sounds").
        val vol = (if (on("notif.ringback_enabled", true)) resolveVolume(0.7f) else null) ?: run { lastEvent = "silent:ringback"; Log.i(TAG, lastEvent); return }
        startLoop("ringback", R.raw.cl_ringing, vol, AudioAttributes.USAGE_VOICE_COMMUNICATION)
    }

    /** Settings "Test" button: one burst of the ring at the slider's volume (desktop plays `call`). */
    fun testRing(ctx: Context, ringPct: Float, masterPct: Float, durationMs: Long = 2500) {
        init(ctx)
        val v = (ringPct / 100f * masterPct / 100f).coerceIn(0f, 1f)
        if (v == 0f) return
        startLoop("ring_test", R.raw.cl_call_sound, v, AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
        val mp = loop
        android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({ if (loop === mp) stopLoop() }, durationMs)
    }
}

/**
 * The room-level cues, desktop `CallPane.tsx`: a join cue when you connect; join / leave cues as
 * the roster changes (not for the first 2 s, while LiveKit discovers who is already there); and
 * for a call you started, the ringback (`ringing.wav`) until someone joins — at most 15 s, and
 * never again once anyone has been there (`ringbackWanted`, `createRingbackDriver`).
 */
object CallCues {
    const val RINGBACK_MAX_MS = 15_000L
    const val SETTLE_MS = 2_000L
    var SOLO_MS = 15 * 60 * 1000L
    const val SOLO_GRACE_MS = 10_000L

    /** Collects until the room ends; call from the manager's scope. */
    fun watch(scope: kotlinx.coroutines.CoroutineScope, room: CallRoom, outgoing: Boolean) = scope.launch {
        CallSounds.play(CallSounds.Cue.Join)
        val t0 = System.currentTimeMillis()
        var prev = room.tiles.value.size
        var everConnected = false
        var ringbackSpent = false
        var ringbackJob: kotlinx.coroutines.Job? = null
        val seen = mutableSetOf<String>()
        val solo = SoloTimer(SOLO_MS, SOLO_GRACE_MS)
        // Everything below is a CHILD of this coroutine, and the whole thing ends with the room: the alone-timeout used to run in the
        // manager's scope and outlived a call you had LEFT ("you're the only one here — leaving in 10 seconds" after hanging up).
        val watcher = this // the whole watch: `this@launch` inside the child below would name the CHILD, not this coroutine
        launch { room.phase.first { it == CallRoom.Phase.Ended }; solo.cancel(); watcher.cancel() }
        launch {
            while (true) {
                delay(1_000)
                if (room.phase.value == CallRoom.Phase.Ended) { solo.cancel(); break }
                when (solo.poll(System.currentTimeMillis())) {
                    SoloTimer.Action.Warn -> { CallSounds.play(CallSounds.Cue.Prompt); CallManager.announce("You’re the only one here — leaving this call in 10 seconds") }
                    SoloTimer.Action.Leave -> { if ((CallManager.state.value as? CallManager.State.InCall)?.room === room) CallManager.leave(); break }
                    SoloTimer.Action.None -> {}
                }
            }
        }
        room.tiles.collect { tiles ->
            val n = tiles.size
            // Entrance sounds: each remote seen after the settle window (desktop useEntranceSounds).
            val settled = System.currentTimeMillis() - t0 > SETTLE_MS
            seen.retainAll(tiles.map { it.identity }.toSet()) // someone who left and comes back is a new join
            for (t in tiles) if (!t.isLocal && seen.add(t.identity) && settled) launch { EntranceSounds.onJoin(t.identity) }
            // L18: alone for 15 min -> call_prompt cue + 10 s countdown notice, then leave (desktop solo kick). Someone joining cancels it.
            solo.update(n, System.currentTimeMillis())
            when (CallCueRules.rosterCue(prev, n, System.currentTimeMillis() - t0)) {
                CallCueRules.Roster.Join -> CallSounds.play(CallSounds.Cue.Join)
                CallCueRules.Roster.Leave -> CallSounds.play(CallSounds.Cue.Leave)
                null -> {}
            }
            prev = n
            if (n > 1) everConnected = true
            val wanted = outgoing && room.phase.value == CallRoom.Phase.Connected && n <= 1 && !everConnected && !ringbackSpent
            if (wanted && ringbackJob == null) {
                CallSounds.startRingback()
                ringbackJob = launch {
                    delay(RINGBACK_MAX_MS); ringbackSpent = true; CallSounds.stopRingback()
                }
            } else if (!wanted && ringbackJob != null) {
                ringbackJob?.cancel(); ringbackJob = null; CallSounds.stopRingback()
            }
        }
    }.also { job -> job.invokeOnCompletion { CallSounds.stopRingback() } }
}

/** Which join / leave cue a roster change earns (desktop CallPane CallAudioEffects). Pure, so it is unit-tested. */
object CallCueRules {
    enum class Roster { Join, Leave }
    fun rosterCue(previous: Int, now: Int, sinceConnectMs: Long): Roster? = when {
        now > previous && now > 1 && sinceConnectMs > CallCues.SETTLE_MS -> Roster.Join
        now < previous -> Roster.Leave
        else -> null
    }
}

/**
 * The alone-in-a-call timer (desktop solo kick) as a pure state machine, so its lifecycle is testable without coroutines:
 * arms when you are the only person for [soloMs]; warns once; leaves [graceMs] after the warning; ANY other person joining, or
 * [cancel] (the call ended / you left), disarms it for good until [update] sees you alone again. A cancelled timer never fires.
 */
class SoloTimer(private val soloMs: Long, private val graceMs: Long) {
    enum class Action { None, Warn, Leave }
    private var aloneSince: Long? = null
    private var warnedAt: Long? = null
    private var dead = false
    fun update(people: Int, now: Long) {
        if (dead) return
        if (people <= 1) { if (aloneSince == null) aloneSince = now } else { aloneSince = null; warnedAt = null }
    }
    fun poll(now: Long): Action {
        if (dead) return Action.None
        val w = warnedAt
        if (w != null) return if (now - w >= graceMs) { dead = true; Action.Leave } else Action.None
        val a = aloneSince ?: return Action.None
        if (now - a >= soloMs) { warnedAt = now; return Action.Warn }
        return Action.None
    }
    /** The call is over (left, ended, moved, kicked, dropped): nothing may fire any more. */
    fun cancel() { dead = true; aloneSince = null; warnedAt = null }
}
