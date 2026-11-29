package chat.cipherline.nativeapp.calls

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioManager
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Build
import chat.cipherline.nativeapp.core.ClLog as Log
import android.view.KeyEvent
import androidx.core.content.ContextCompat
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch

/**
 * The calls-os glue (gap-calls N1 / N5 / N7 / N6): everything the OS sees of a call that is not a
 * pixel in the app.
 *
 *  - **Headset / Bluetooth buttons** (N7): a framework [MediaSession] is active while a call rings
 *    or is up, so the system routes `KEYCODE_HEADSETHOOK` / play-pause to us instead of a music app.
 *    Ringing: press = answer, end-call / stop = decline. In a call: press = mute / unmute (a stray
 *    tap on earbuds must not hang up — Discord / Teams behave the same), end-call / stop = leave.
 *  - **Audio focus** (N7): a phone-network call (or any app taking the voice-communication focus)
 *    mutes the mic for its duration and un-mutes after, only if we muted it. LiveKit's handler owns
 *    the focus request; we listen to it.
 *  - **Lock screen** (N1): the activity shows over the keyguard and turns the screen on while a
 *    call rings, and shows over it while one is up; it never does for anything else (the app's
 *    messages must not appear on a locked phone).
 *  - **Telecom (N5)**: not used. A self-managed `ConnectionService` would give car / watch
 *    integration, but it forces the system to own call state and audio routing, which fights
 *    LiveKit's AudioSwitch; the Bluetooth headset path above covers the real need.
 */
object CallOs {
    private const val TAG = "CallOs"
    private var session: MediaSession? = null
    private lateinit var app: Context
    @Volatile private var mutedByFocus = false

    fun attach(context: Context, scope: CoroutineScope) {
        app = context.applicationContext
        scope.launch {
            CallManager.state.collect { st ->
                when (st) {
                    CallManager.State.Idle -> stopSession()
                    else -> startSession()
                }
                if (st !is CallManager.State.InCall) mutedByFocus = false
            }
        }
        // PiP eligibility follows the call's media (camera / share / someone else's video).
        scope.launch {
            CallManager.state.flatMapLatest { st ->
                val r = (st as? CallManager.State.InCall)?.room
                if (r == null) flowOf(false)
                else combine(r.cameraOn, r.screenOn, r.tiles, CallManager.minimized, r.stageMain) { cam, scr, tiles, _, main -> (cam || scr || tiles.any { !it.isLocal && it.video != null }) to main }
            }.collect { Pip.refresh() }
        }
    }

    // ── headset buttons ──────────────────────────────────────────────────────────────────────

    private fun startSession() {
        if (session != null) return
        val ms = MediaSession(app, "cipherline-call")
        ms.setCallback(object : MediaSession.Callback() {
            override fun onMediaButtonEvent(mediaButtonIntent: Intent): Boolean {
                val ev = if (Build.VERSION.SDK_INT >= 33) mediaButtonIntent.getParcelableExtra(Intent.EXTRA_KEY_EVENT, KeyEvent::class.java)
                else @Suppress("DEPRECATION") mediaButtonIntent.getParcelableExtra(Intent.EXTRA_KEY_EVENT)
                if (ev == null || ev.action != KeyEvent.ACTION_DOWN || ev.repeatCount != 0) return true
                Log.i(TAG, "media button ${KeyEvent.keyCodeToString(ev.keyCode)}")
                onButton(ev.keyCode)
                return true
            }
        })
        ms.setPlaybackState(
            PlaybackState.Builder().setState(PlaybackState.STATE_PLAYING, 0, 1f)
                .setActions(PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_STOP).build(),
        )
        ms.isActive = true
        session = ms
    }

    private fun stopSession() {
        session?.let { runCatching { it.isActive = false; it.release() } }
        session = null
    }

    private fun onButton(code: Int) {
        val press = code == KeyEvent.KEYCODE_HEADSETHOOK || code == KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE || code == KeyEvent.KEYCODE_MEDIA_PLAY || code == KeyEvent.KEYCODE_MEDIA_PAUSE
        val end = code == KeyEvent.KEYCODE_ENDCALL || code == KeyEvent.KEYCODE_MEDIA_STOP
        when (val st = CallManager.state.value) {
            is CallManager.State.Ringing -> when {
                press -> answer(st.call)
                end -> CallManager.decline(st.call)
            }
            is CallManager.State.InCall -> when {
                press -> { val want = !st.room.micOn.value; if (CallLockPolicy.micChangeAllowed(want, chat.cipherline.nativeapp.ui.ScreenLock.isLocked())) CallManager.setMic(want) }
                end -> CallManager.leave()
            }
            else -> {}
        }
    }

    private fun answer(call: uniffi.cl_ffi.IncomingCallFfi) {
        val name = call.callerName ?: "Call"
        // A-05: with the Screen Lock up this takes the same road as the on-screen Answer button: the app is brought up and the answer waits for the unlock.
        val micOk = ContextCompat.checkSelfPermission(app, android.Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        if (CallLockPolicy.answerImmediately(chat.cipherline.nativeapp.ui.ScreenLock.isLocked(), micOk)) CallManager.accept(call, name)
        else app.startActivity(chat.cipherline.nativeapp.core.PendingActions.intent(app) { putExtra(IncomingCallNotifier.EXTRA_ANSWER, call.callId) })
    }

    /** Pure (unit-tested): does losing audio focus mute the mic? Always, except while sharing the screen and no phone call is on. */
    fun muteOnFocusLoss(sharingScreen: Boolean, audioMode: Int): Boolean =
        !sharingScreen || audioMode == AudioManager.MODE_IN_CALL || audioMode == AudioManager.MODE_RINGTONE || audioMode == AudioManager.MODE_CALL_SCREENING

    // ── audio focus (phone-network calls) ────────────────────────────────────────────────────

    /** Wired to LiveKit's audio handler by [CallAudio.Session.attach]. */
    val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        val st = CallManager.state.value as? CallManager.State.InCall ?: return@OnAudioFocusChangeListener
        when (change) {
            AudioManager.AUDIOFOCUS_LOSS, AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                // android-calls-3 (owner: "screenshare audio pauses when I start playing another app's audio"): the shared audio is
                // mixed into the MICROPHONE track, so muting the mic on a focus loss silenced the share the moment another app
                // started playing. While sharing with audio, only a real phone call (the system's call audio modes) mutes.
                // share-focus (owner 2026-11-23, separate share audio = Helper mode): "when I start a screenshare and open an app with audio it
                // says that call paused another app took the audio, but when I unmute in cipherline it works fine". Opening the app you are
                // sharing is the point of a share, in either audio mode: while this phone shares its screen, only a real phone call mutes.
                val mode = (app.getSystemService(Context.AUDIO_SERVICE) as AudioManager).mode
                if (!muteOnFocusLoss(st.room.screenOn.value, mode)) { Log.i(TAG, "audio focus lost ($change) while sharing the screen: mic stays live"); return@OnAudioFocusChangeListener }
                Log.i(TAG, "audio focus lost ($change): muting the mic")
                if (st.room.micOn.value) { mutedByFocus = true; CallManager.setMic(false, cue = false); CallManager.announce("Call paused — another call or app took the audio.") }
            }
            AudioManager.AUDIOFOCUS_GAIN -> if (mutedByFocus) {
                Log.i(TAG, "audio focus back: restoring the mic")
                mutedByFocus = false; CallManager.setMic(true, cue = false)
            }
        }
    }

    // ── lock screen ──────────────────────────────────────────────────────────────────────────

    /**
     * Whether the activity may be drawn over the keyguard (security-3 P-05). Only the pages made for it: the ring page, "Securing call…" and the
     * FULL call page. Folded into the in-app bar the activity shows Home, the threads and settings underneath, so a locked phone must put the
     * keyguard back over it (with the in-app Screen Lock off nothing else would).
     */
    internal fun showOverKeyguard(ringing: Boolean, securing: Boolean, inCall: Boolean, minimized: Boolean): Boolean = ringing || securing || (inCall && !minimized)

    /** Called from the activity: show over the keyguard only while a call rings or its full page is up. */
    fun bindLockScreen(activity: Activity, scope: CoroutineScope) {
        scope.launch {
            kotlinx.coroutines.flow.combine(CallManager.state, CallManager.minimized) { st, min -> st to min }.collect { (st, min) ->
                val ringing = st is CallManager.State.Ringing
                if (Build.VERSION.SDK_INT >= 27) {
                    activity.setShowWhenLocked(showOverKeyguard(ringing, st is CallManager.State.Securing, st is CallManager.State.InCall, min))
                    activity.setTurnScreenOn(ringing)
                }
            }
        }
    }
}
