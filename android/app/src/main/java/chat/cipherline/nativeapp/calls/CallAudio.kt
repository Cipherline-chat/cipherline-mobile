package chat.cipherline.nativeapp.calls

import android.content.Context
import android.os.PowerManager
import chat.cipherline.nativeapp.core.ClLog as Log
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.ClDark as Cl   // call-popups-dark: everything that opens over a call is a dark island
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIconButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSlider
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import com.twilio.audioswitch.AudioDevice
import io.livekit.android.audio.AudioProcessorInterface
import io.livekit.android.audio.AudioProcessorOptions
import io.livekit.android.audio.AudioSwitchHandler
import io.livekit.android.room.Room
import io.livekit.android.room.track.LocalAudioTrack
import io.livekit.android.room.track.LocalAudioTrackOptions
import io.livekit.android.room.track.RemoteAudioTrack
import io.livekit.android.room.track.Track
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.sqrt

/**
 * Call audio: the `voice.*` settings the Voice & Video pane saves, applied to the call room
 * (gap-calls A3-A8, A10, A11; gap-settings ST-30..41), plus the audio route picker, push to talk
 * and per-person volume.
 *
 * Audio engine (`voice.audio_engine` = `v2` | `legacy`, default v2; see [AudioEngineV2]):
 *  - v2: the shared Rust engine (core/cl-audio, the desktop call-audio engine: Off / Light = RNNoise / Strong = FastEnhancer B+S on a worker
 *    thread with Light as the per-frame fallback, per-device leveller with the half-lift auto gain, WebRTC AGC2 + limiter, manual noise gate)
 *    runs in the capture post-processor ([VoiceProcessor]); platform NS and AGC are OFF, platform echo cancellation is unchanged. Hooks at 32 / 16 kHz
 *    are resampled to 48 kHz and back inside the engine. The old loudness gate is gone: `voice.voice_gate_manual` is desktop's manual gate (off by default).
 *    Mic volume is the engine's manual gain (desktop slider law) only when auto gain is off.
 *  - legacy (kept for comparison): Off / Light / Strong map to the platform WebRTC noise suppressor (+ high-pass and typing-noise
 *    detection for Strong), AEC / AGC are the platform WebRTC ones, and input volume + the voice gate run in [VoiceProcessor].
 *  - Mic EQ runs after the engine in both modes when enabled. "Normalize incoming volume" (remote AGC) and per-person noise
 *    suppression: no DSP for them on mobile (the settings stay saved so a backup round-trips).
 *  - Picture adjustments are previewed in Settings; they are not applied to the outgoing video.
 */
object CallAudio {
    private const val TAG = "CallAudio"

    private fun setting(key: String): String? = MainSafeSettings.get(key)
    internal fun on(key: String, def: Boolean) = setting(key)?.toBooleanStrictOrNull() ?: def
    internal fun num(key: String, def: Float) = setting(key)?.toFloatOrNull() ?: def
    internal fun str(key: String, def: String) = setting(key) ?: def
    /** Settings > Incoming video quality ("auto" | "reduced" | "datasaver"): a cap on what the layout asks the SFU for (CallRoom.setVideoPlan). */
    fun incomingVideoMode(): String = str("voice.incoming_video_mode", "auto")

    fun pttEnabled() = on("voice.push_to_talk", false)

    /** The processor is created before the room (it has to be handed to LiveKit at create time). */
    val processor = VoiceProcessor()

    /** Capture / render rate hint for the audio device module. `dev.adm_rate` (a number) overrides for experiments; else the device's native output rate. */
    fun customizeAdm(b: livekit.org.webrtc.audio.JavaAudioDeviceModule.Builder, ctx: Context) {
        val native = runCatching { (ctx.getSystemService(Context.AUDIO_SERVICE) as android.media.AudioManager).getProperty(android.media.AudioManager.PROPERTY_OUTPUT_SAMPLE_RATE)?.toInt() }.getOrNull()
        val want = setting("dev.adm_rate")?.toIntOrNull() ?: native ?: 48_000
        Log.i(TAG, "ADM sample rate hint $want (native output ${native})")
        b.setSampleRate(want)
        // v2: never attach the vendor's hardware noise suppressor (LiveKit enables it on Android 10+); the engine does NS.
        if (AudioEngineV2.enabled()) b.setUseHardwareNoiseSuppressor(false)
        // What is actually played (post per-stream gain / mixing): one level line a second, `OutAudio`. Lets Screen Audio / Mute Stream / deafen be measured, not assumed.
        var sum = 0.0; var cnt = 0L; var t0 = 0L
        b.setPlaybackSamplesReadyCallback { smp ->
            val d = smp.data; var i = 0
            while (i + 1 < d.size) { val v = ((d[i + 1].toInt() shl 8) or (d[i].toInt() and 0xFF)).toShort() / 32768.0; sum += v * v; cnt++; i += 2 }
            val now = System.currentTimeMillis()
            if (t0 == 0L) t0 = now
            if (now - t0 >= 1000) {
                val rms = if (cnt > 0) kotlin.math.sqrt(sum / cnt) else 0.0
                Log.i("OutAudio", "level=${"%.1f".format(if (rms <= 1e-9) -90.0 else 20 * kotlin.math.log10(rms))} dB")
                sum = 0.0; cnt = 0; t0 = now
            }
        }
    }

    fun processorOptions() = AudioProcessorOptions(capturePostProcessor = processor, capturePostBypass = false)

    /**
     * Mic capture options from the saved settings. Desktop defaults: NS light, echo cancellation
     * OFF, AGC on. On a phone the loudspeaker route has no echo cover without AEC, so that route
     * forces it on regardless of the toggle (documented divergence; earpiece / headsets obey it).
     */
    fun micOptions(loudspeaker: Boolean): LocalAudioTrackOptions {
        val ns = str("voice.noise_suppression_mode", "light")
        // v2: the shared engine does noise suppression + levelling, so the platform's NS and AGC (and its high-pass / typing detector)
        // are OFF; echo cancellation is unchanged (forced on at the loudspeaker).
        if (AudioEngineV2.enabled() && !AudioEngineV2.platformFallback) return LocalAudioTrackOptions(
            noiseSuppression = false,
            echoCancellation = on("voice.echo_cancellation", false) || loudspeaker,
            autoGainControl = false,
            highPassFilter = false,
            typingNoiseDetection = false,
        )
        return LocalAudioTrackOptions(
            noiseSuppression = ns != "off",
            echoCancellation = on("voice.echo_cancellation", false) || loudspeaker,
            autoGainControl = on("voice.volume_normalization", true),
            highPassFilter = false,
            typingNoiseDetection = false,
        )
    }

    /** Camera from Settings: front/back and the quality tier (desktop `cameraQuality`; auto = the SDK default). */
    /** The tier the camera actually captures at (the pick, stepped down to what this camera does at >= 24 fps). */
    @Volatile var cameraTier = "720p"
    fun cameraOptions(ctx: android.content.Context? = null): io.livekit.android.room.track.LocalVideoTrackOptions {
        val front = str("voice.camera", "front") != "back"
        val pos = if (front) io.livekit.android.room.track.CameraPosition.FRONT else io.livekit.android.room.track.CameraPosition.BACK
        val pick = str("voice.camera_quality", "auto")
        val tier = if (ctx != null) CameraQuality.effective(pick, CameraQuality.caps(ctx, front), chat.cipherline.nativeapp.core.DeviceClass.lowEnd) else if (pick == "auto") chat.cipherline.nativeapp.core.DeviceClass.pick("1080p", "720p") else pick
        cameraTier = tier
        val (w, h) = CameraQuality.box(tier) ?: return io.livekit.android.room.track.LocalVideoTrackOptions(position = pos)
        return io.livekit.android.room.track.LocalVideoTrackOptions(position = pos, captureParams = io.livekit.android.room.track.VideoCaptureParameter(w, h, CameraQuality.FPS))
    }

    // ── per-person volume (desktop `cipherline_vol_<id>`, 0..200) ─────────────────────────────
    fun userVolume(identity: String) = num("voice.user_volume.$identity", 100f)
    fun setUserVolume(identity: String, pct: Float) {
        MainSafeSettings.set("voice.user_volume.$identity", if (pct == 100f) null else pct.toString())
        sessions.forEach { it.applyVolumes() }
    }
    /** Per-person "Reduce background noise" (desktop `cipherline_ns_enabled_<id>`): a per-person noise gate here. */
    fun userNs(identity: String) = on("voice.user_ns.$identity", false)
    fun setUserNs(identity: String, v: Boolean) {
        MainSafeSettings.set("voice.user_ns.$identity", if (v) "true" else null)
        sessions.forEach { it.applyVolumes() }
    }
    /** In-call quick sliders (desktop ControlBar mic / speaker menus): the same settings Voice & Video edits. */
    fun micVolume() = num("voice.mic_volume", 100f)
    fun setMicVolume(pct: Float) { runCatching { Core.engine.setSetting("voice.mic_volume", pct.toString()) } }
    fun speakerVolume() = num("voice.speaker_volume", 100f)
    fun setSpeakerVolume(pct: Float) { runCatching { Core.engine.setSetting("voice.speaker_volume", pct.toString()) }; sessions.forEach { it.applyVolumes() } }
    /** Screen-share audio is its own stream per person: volume 0..200 % and a mute, this phone only. */
    fun shareVolume(identity: String) = num("voice.share_volume.$identity", 100f)
    fun setShareVolume(identity: String, pct: Float) {
        runCatching { Core.engine.setSetting("voice.share_volume.$identity", if (pct == 100f) null else pct.toString()) }
        sessions.forEach { it.applyVolumes() }
    }
    fun shareMuted(identity: String) = on("voice.share_muted.$identity", false)
    fun setShareMuted(identity: String, m: Boolean) {
        runCatching { Core.engine.setSetting("voice.share_muted.$identity", if (m) "true" else null) }
        sessions.forEach { it.applyVolumes() }
    }
    fun userMuted(identity: String) = on("voice.user_muted.$identity", false)
    fun setUserMuted(identity: String, m: Boolean) {
        MainSafeSettings.set("voice.user_muted.$identity", if (m) "true" else null)
        sessions.forEach { it.applyVolumes() }
    }

    private val sessions = mutableSetOf<Session>()

    /** Whose volume sheet is open (long-press on a tile). */
    val volumeTarget = MutableStateFlow<Pair<String, String>?>(null)

    /** The audio side of one [CallRoom]: route list, output volumes, proximity screen-off. */
    class Session(private val room: Room, private val context: Context, private val onSpeaker: (Boolean) -> Unit) {
        private val _devices = MutableStateFlow<List<AudioDevice>>(emptyList())
        val devices: StateFlow<List<AudioDevice>> = _devices
        private val _selected = MutableStateFlow<AudioDevice?>(null)
        val selected: StateFlow<AudioDevice?> = _selected
        @Volatile var deaf = false
        /** A moderator deafened us: other people's MICROPHONES are silent, share audio keeps playing. */
        @Volatile var serverDeaf = false
        @Volatile var video = false
        /** Somebody else's camera / share is on, and our own share is on (ProximityPolicy inputs; set by CallRoom.refresh / setScreenFlag). */
        @Volatile var remoteVideo = false
        @Volatile var ownShare = false
        private var wake: PowerManager.WakeLock? = null

        init { synchronized(sessions) { sessions += this } }

        private val handler get() = room.audioHandler as? AudioSwitchHandler

        fun attach() {
            AudioEngineV2.start(context)
            AudioEngineV2.onFallbackChanged = { main.post { applyAec(_selected.value is AudioDevice.Speakerphone) } }
            handler?.audioDeviceChangeListener = { list, sel -> push(list, sel) }
            // Phone-network calls / other apps taking the voice focus mute the mic (CallOs).
            handler?.registerOnAudioFocusChangeListener(CallOs.focusListener)
            // calls-3: the voice focus coming back (a phone call / another app ended) can leave the route wherever that app put it.
            handler?.registerOnAudioFocusChangeListener(focusBack)
            if (android.os.Build.VERSION.SDK_INT >= 31 && commListener == null) runCatching {
                val l = android.media.AudioManager.OnCommunicationDeviceChangedListener { main.post { verifyRoute("system") } }
                am.addOnCommunicationDeviceChangedListener(context.mainExecutor, l); commListener = l
            }
            refresh()
        }

        // ── calls-3: the route the SYSTEM really uses (AudioRouteCheck.kt has the root cause) ─────────────────────────────
        private val am = context.getSystemService(Context.AUDIO_SERVICE) as android.media.AudioManager
        /** What this call asked for (the default rule, a pick from the audio button or Settings); null = never asked. */
        @Volatile private var requested: RouteKind? = null
        private val _actual = MutableStateFlow<RouteKind?>(null)
        /** Where the call audio really plays, read back from AudioManager (the indicator follows this, not the request). */
        val actual: StateFlow<RouteKind?> = _actual
        private var commListener: Any? = null
        private var reassertsLeft = 0
        private var reassertWindowStart = 0L
        private var lastLogged = ""
        private val focusBack = android.media.AudioManager.OnAudioFocusChangeListener { f -> if (f == android.media.AudioManager.AUDIOFOCUS_GAIN) main.postDelayed({ verifyRoute("focus") }, 300) }

        /** The route the system reports now: the communication device (Android 12+), else the legacy speaker / SCO / wired flags. */
        fun systemRoute(): RouteKind? =
            if (android.os.Build.VERSION.SDK_INT >= 31) runCatching { routeKindOfDeviceType(am.communicationDevice?.type) }.getOrNull()
            else @Suppress("DEPRECATION") when { am.isBluetoothScoOn -> RouteKind.Bluetooth; am.isWiredHeadsetOn -> RouteKind.Wired; am.isSpeakerphoneOn -> RouteKind.Speaker; else -> RouteKind.Earpiece }

        /** After the room connects the router (re)activates on its own thread: read the route back twice. */
        fun verifyAfterConnect() { main.postDelayed({ verifyRoute("connect") }, 1_000); main.postDelayed({ verifyRoute("connect") }, 4_000) }

        /** Requested + actual route, for the call report / stats ("speaker" / "earpiece" / …). */
        fun routeReport(): Pair<String, String> = routeWord(requested) to routeWord(_actual.value ?: systemRoute())

        /**
         * Read the real route back, show THAT, and put a mismatch right (at most 3 times in 10 s). Main thread. [why]: select /
         * connect / focus / system / recheck — kept in the call report next to both routes.
         */
        fun verifyRoute(why: String) {
            val act = systemRoute()
            _actual.value = act
            // The indicator (badge, route sheet tick, proximity) follows the system, not what was asked for.
            act?.let { k -> _devices.value.firstOrNull { routeKind(it) == k } }?.let { if (_selected.value != it) _selected.value = it }
            onSpeaker(act == RouteKind.Speaker)
            applyAec(act == RouteKind.Speaker)
            updateProximity()
            val want = requested
            val now = android.os.SystemClock.elapsedRealtime()
            if (now - reassertWindowStart > 10_000) { reassertWindowStart = now; reassertsLeft = 3 }
            val available = want != null && _devices.value.any { routeKind(it) == want }
            val fix = shouldReassertRoute(want, act, available, reassertsLeft)
            val line = "${routeWord(want)}>${routeWord(act)}"
            if (fix || line != lastLogged) {
                lastLogged = line
                RxVideoDiag.event("audio_route", mapOf("req" to routeWord(want), "actual" to routeWord(act), "why" to why, "fix" to fix, "mode" to am.mode))
                Log.i(TAG, "route requested=${routeWord(want)} actual=${routeWord(act)} why=$why fix=$fix mode=${am.mode}")
            }
            if (!fix || want == null) return
            reassertsLeft--
            runCatching {
                if (android.os.Build.VERSION.SDK_INT >= 31) {
                    am.availableCommunicationDevices.firstOrNull { routeKindOfDeviceType(it.type) == want }?.let { am.setCommunicationDevice(it) }
                } else @Suppress("DEPRECATION") { am.isSpeakerphoneOn = want == RouteKind.Speaker }
            }.onFailure { Log.w(TAG, "route re-assert failed", it) }
            main.postDelayed({ verifyRoute("recheck") }, 400)
        }

        /** Settings > Speakers (`voice.speaker_device`, an Android output label): used when that device is present. */
        fun applyPreferredOutput() {
            val want = str("voice.speaker_device", "")
            if (want.isEmpty()) return
            val pick = _devices.value.firstOrNull {
                when (it) {
                    is AudioDevice.Speakerphone -> want.contains("speaker", true)
                    is AudioDevice.Earpiece -> want.contains("earpiece", true)
                    is AudioDevice.WiredHeadset -> want.contains("wired", true)
                    is AudioDevice.BluetoothHeadset -> want.startsWith("Bluetooth")
                    else -> false
                }
            } ?: return
            select(pick)
        }

        /**
         * Settings > Microphone (`voice.mic_device`): pins the call to the chosen headset / USB / Bluetooth device. Android routes the
         * microphone with the call's communication device, so choosing that device pins both directions; a built-in mic or "Default"
         * clears the pin and the route follows the system (Android 12+; older versions follow the system route).
         */
        fun applyPreferredInput() {
            if (android.os.Build.VERSION.SDK_INT < 31) return
            val want = str("voice.mic_device", "")
            // calls-3: NEVER clearCommunicationDevice() here. With no microphone pick saved (the default) this used to clear the
            // speaker the router had just set, and the call played from the earpiece while the button said "Speaker".
            if (want.isEmpty() || want.startsWith("Built", true) || want.contains("phone", true)) return
            val types = when {
                want.startsWith("Bluetooth", true) -> setOf(android.media.AudioDeviceInfo.TYPE_BLUETOOTH_SCO, android.media.AudioDeviceInfo.TYPE_BLE_HEADSET)
                want.startsWith("USB", true) -> setOf(android.media.AudioDeviceInfo.TYPE_USB_HEADSET, android.media.AudioDeviceInfo.TYPE_USB_DEVICE)
                want.contains("wired", true) || want.contains("headset", true) -> setOf(android.media.AudioDeviceInfo.TYPE_WIRED_HEADSET, android.media.AudioDeviceInfo.TYPE_WIRED_HEADPHONES)
                else -> return
            }
            am.availableCommunicationDevices.firstOrNull { it.type in types }?.let { runCatching { am.setCommunicationDevice(it) } }
        }

        fun refresh() { handler?.let { push(it.availableAudioDevices, it.selectedAudioDevice) } }

        /** The permission was granted mid-call: the router only sees Bluetooth devices from its next start. */
        fun restartRouting() {
            val h = handler ?: return
            runCatching { h.stop(); h.start(); attach() }
        }

        private fun push(list: List<AudioDevice>, sel: AudioDevice?) {
            _devices.value = list
            _selected.value = sel
            if (sel != null) { AudioEngineV2.retryEngine(); AudioEngineV2.onRoute(AudioEngineV2.routeKey(context, sel)) }
            onSpeaker(sel is AudioDevice.Speakerphone)
            applyAec(sel is AudioDevice.Speakerphone)
            updateProximity()
            // A headset plugged in / out: the router picks again — the request follows it, and the real route is read back.
            if (sel != null && requested != null && list.none { routeKind(it) == requested }) requested = routeKind(sel)
            if (requested != null) main.postDelayed({ verifyRoute("devices") }, 350)
        }

        fun select(d: AudioDevice) {
            requested = routeKind(d)
            handler?.selectDevice(d) // runs on the router's own thread: read the result back once it has applied
            _selected.value = d
            AudioEngineV2.retryEngine(); AudioEngineV2.onRoute(AudioEngineV2.routeKey(context, d))
            onSpeaker(d is AudioDevice.Speakerphone)
            applyAec(d is AudioDevice.Speakerphone)
            updateProximity()
            main.postDelayed({ verifyRoute("select") }, 350)
        }

        /** Re-apply AEC when the route crosses the loudspeaker boundary (see [micOptions]). */
        private fun applyAec(loud: Boolean) {
            val pub = room.localParticipant.getTrackPublication(Track.Source.MICROPHONE)
            val t = pub?.track as? LocalAudioTrack ?: return
            val want = micOptions(loud)
            if (want != t.options) runCatching { kotlinx.coroutines.runBlocking { t.applyOptions(want) } }
        }

        private val dsp = java.util.concurrent.ConcurrentHashMap<String, Pair<RemoteAudioTrack, RemoteVoiceDsp>>()
        private val shareMeters = java.util.concurrent.ConcurrentHashMap<String, Pair<RemoteAudioTrack, ShareAudioMeter>>()
        private val pending = java.util.concurrent.atomic.AtomicBoolean(false)
        private val main = android.os.Handler(android.os.Looper.getMainLooper())
        /** The per-person analysers of this room (audio health reads them). */
        fun remoteDsp(): Map<String, RemoteVoiceDsp> = dsp.mapValues { it.value.second }

        /** A sink thread asked for fresh volumes: coalesce to the main thread. */
        private fun requestVolumes() { if (pending.compareAndSet(false, true)) main.post { pending.set(false); applyVolumes() } }

        /** Attach / drop the level sinks so every remote VOICE track (not screen-share audio) is measured. */
        private fun syncDsp() {
            val live = mutableSetOf<String>()
            for (p in room.remoteParticipants.values) {
                val id = p.identity?.value ?: continue
                val t = p.getTrackPublication(Track.Source.MICROPHONE)?.track as? RemoteAudioTrack ?: continue
                live += id
                val cur = dsp[id]
                if (cur != null && cur.first === t) continue
                cur?.let { runCatching { it.first.removeSink(it.second) } }
                val d = RemoteVoiceDsp(id) { requestVolumes() }
                runCatching { t.addSink(d) }.onSuccess { dsp[id] = t to d }
            }
            val liveShare = mutableSetOf<String>()
            for (p in room.remoteParticipants.values) {
                // A phone sharer's share audio comes from its helper connection: metered and leveled as the SHARER's share audio.
                val id = p.identity?.value?.let { ShareAudioHelper.accountId(it) } ?: continue
                val t = p.getTrackPublication(Track.Source.SCREEN_SHARE_AUDIO)?.track as? RemoteAudioTrack ?: continue
                liveShare += id
                val cur = shareMeters[id]
                if (cur != null && cur.first === t) continue
                cur?.let { runCatching { it.first.removeSink(it.second) } }
                val m = ShareAudioMeter(id)
                runCatching { t.addSink(m) }.onSuccess { shareMeters[id] = t to m }
            }
            for (id in shareMeters.keys.toList()) if (id !in liveShare) shareMeters.remove(id)?.let { runCatching { it.first.removeSink(it.second) } }
            for (id in dsp.keys.toList()) if (id !in live) { dsp.remove(id)?.let { runCatching { it.first.removeSink(it.second) } }; SpeakingFast.drop(id) }
        }

        /** Output = Output volume pref (0..200 %) x per-person volume x the receive leveler / noise gate; deafened = 0. */
        fun applyVolumes() {
            syncDsp()
            val master = num("voice.speaker_volume", 100f) / 100f
            val normalize = on("voice.normalize_incoming_volume", true)
            for (p in room.remoteParticipants.values) {
                // Helper connection (a phone's share audio): volume / mute / deafen are the SHARER's ("Screen Audio" slider, "Mute Stream").
                val id = p.identity?.value?.let { ShareAudioHelper.accountId(it) } ?: continue
                val d = dsp[id]?.second
                d?.normalize = normalize; d?.gateOn = userNs(id)
                val auto = d?.volumeFactor ?: 1.0
                val v = if (deaf || serverDeaf || userMuted(id)) 0.0 else (master * userVolume(id) / 100f).toDouble() * auto
                for (pub in p.audioTrackPublications) {
                    val t = ((pub.second ?: pub.first.track) as? RemoteAudioTrack) ?: continue
                    // Screen-share sound is its own stream (desktop "Screen Audio" slider + "Mute Stream"): independent of the
                    // person's voice volume / mute; silenced by a self-deafen but NOT by a moderator deafen.
                    val isVoice = pub.first.source == Track.Source.MICROPHONE || pub.first.source == Track.Source.UNKNOWN
                    t.setVolume(if (isVoice) v else if (deaf || shareMuted(id)) 0.0 else (master * shareVolume(id) / 100f).toDouble())
                }
            }
        }


        /** Phone-at-the-ear: the system turns the screen off and locks touch while the sensor is covered. */
        fun updateProximity() {
            // Screen off at the ear only for an audio-only call on the earpiece (ProximityPolicy; owner 2026-11-20): never with any video.
            val earpiece = ProximityPolicy.mayBlank(_selected.value is AudioDevice.Earpiece, video, ownShare, remoteVideo)
            val pm = context.getSystemService(PowerManager::class.java) ?: return
            if (earpiece) {
                if (wake == null && pm.isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK)) {
                    wake = pm.newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "cipherline:call-proximity")
                }
                wake?.takeIf { !it.isHeld }?.acquire(4 * 60 * 60 * 1000L)
                Log.i(TAG, "proximity wake lock held=${wake?.isHeld}")
            } else {
                wake?.takeIf { it.isHeld }?.release()
                Log.i(TAG, "proximity wake lock released")
            }
        }

        fun release() {
            AudioEngineV2.onFallbackChanged = null
            AudioEngineV2.stop()
            runCatching { handler?.unregisterOnAudioFocusChangeListener(CallOs.focusListener) }
            runCatching { handler?.unregisterOnAudioFocusChangeListener(focusBack) }
            if (android.os.Build.VERSION.SDK_INT >= 31) (commListener as? android.media.AudioManager.OnCommunicationDeviceChangedListener)?.let { runCatching { am.removeOnCommunicationDeviceChangedListener(it) } }
            commListener = null
            main.removeCallbacksAndMessages(null)
            for ((_, v) in dsp) runCatching { v.first.removeSink(v.second) }
            dsp.clear()
            synchronized(sessions) { sessions -= this }
            runCatching { wake?.takeIf { it.isHeld }?.release() }
            wake = null
        }
    }
}

/**
 * Capture post-processor hook (LiveKit `AudioProcessorInterface`, called every 10 ms on the capture thread).
 *
 * **v2** (`voice.audio_engine` = v2, the default): the shared Rust engine ([AudioEngineV2]) processes the buffer in place, then the
 * optional Mic EQ runs after it. No gate, no mic-volume multiply (mic volume is the engine's manual gain when auto gain is off).
 * **legacy**: input volume (0..200 %), the voice gate and the Mic EQ, reading the saved settings at most once a second.
 *
 * Buffer format (verified from the libwebrtc source, docs/handoff/call-audio.md): the buffer is libwebrtc's `AudioBuffer`
 * channel 0, i.e. **FloatS16 = float32 in the int16 range (+-32768 full scale), NOT +-1.0**, post-merge full band, 160 floats
 * per band per 10 ms (480 floats at 48 kHz, `numFrames = rate / 100`). The first buffers are logged once (tag CallAudio).
 */
class VoiceProcessor : AudioProcessorInterface {
    @Volatile private var gain = 1f
    @Volatile private var gateOn = true
    @Volatile private var threshDb = -45f
    private var lastRead = 0L
    private var holdLeft = 0
    private var open = true
    private var logged = 0
    private var bypassLogged = 0
    private var preparedHookRate = 0
    private val eq = MicEq()
    private var rateHz = 16000
    private var eqOn = false
    private var eqKey = ""
    /** Latest measured level (dBFS), for the settings mic test meter and tests. */
    @Volatile var levelDb = -90f
        private set
    @Volatile var gateOpen = true
        private set

    override fun isEnabled() = true
    override fun getName() = "cipherline-voice"
    override fun initializeAudioProcessing(sampleRateHz: Int, numChannels: Int) { rateHz = sampleRateHz; eqKey = ""; Log.i("CallAudio", "processor init rate=$sampleRateHz ch=$numChannels"); AudioEngineV2.prepareRate(sampleRateHz)
        // Remember the REAL capture rate so Settings can say whether a 12 kHz EQ band means anything on this phone.
        MainSafeSettings.set("dev.capture_rate", sampleRateHz.toString())
    }
    override fun resetAudioProcessing(newRate: Int) { rateHz = newRate; eqKey = ""; Log.i("CallAudio", "processor reset rate=$newRate"); AudioEngineV2.prepareRate(newRate); MainSafeSettings.set("dev.capture_rate", newRate.toString()) }

    private fun reload() {
        val now = System.currentTimeMillis()
        if (now - lastRead < 1000) return
        lastRead = now
        gain = (CallAudio.num("voice.mic_volume", 100f) / 100f).coerceIn(0f, 2f)
        gateOn = CallAudio.on("voice.voice_gate", true)
        threshDb = if (CallAudio.on("voice.voice_gate_auto", true)) -45f else CallAudio.num("voice.voice_gate_threshold", -45f)
        // Mic EQ (settings: `voice.eq_enabled`, `voice.eq_band_<80|250|1k|4k|12k>` in dB).
        eqOn = CallAudio.on("voice.eq_enabled", false)
        val bands = FloatArray(5) { CallAudio.num("voice.eq_band_${MicEq.KEYS[it]}", 0f) }
        val key = "$eqOn$rateHz${bands.joinToString(",")}"
        if (key != eqKey) { eqKey = key; eq.configure(rateHz, bands, eqOn) }
    }

    override fun processAudio(numBands: Int, numFrames: Int, buffer: ByteBuffer) {
        if (AudioEngineV2.active) AudioEngineV2.current()?.let { processV2(it, numBands, numFrames, buffer) } // v2 but the engine is still being created: untouched
        else processLegacy(numBands, numFrames, buffer)
        // LAST stage, after the engine / manual gate / EQ / legacy gain and gate, whichever path ran (or none): the screen-share sound of the mixed
        // fallback is ADDED here, so it never meets noise suppression, AGC, the gate or the mic gain (ShareMixer.kt). No share = one volatile read.
        ShareMixing.mixer?.let { m -> if (numFrames > 0 && numFrames * 4 <= buffer.capacity()) m.mix(buffer, numFrames, numFrames * 100) }
    }

    private fun processV2(e: AudioEngine, numBands: Int, numFrames: Int, buffer: ByteBuffer) {
        gateOpen = true
        val n = buffer.capacity() / 4
        if (logged < 3) { logged++; Log.i("CallAudio", "v2 hook buf bands=$numBands frames=$numFrames floats=$n rate=$rateHz") }
        // The engine is a 48 kHz / 10 ms-frame engine. libwebrtc's APM runs the hook at 32 kHz while software AEC / NS are active and at 16 kHz for a
        // 16 kHz microphone: those frames (rate / 100 floats) are resampled to 48 kHz and back inside the engine once their rate was prepared
        // (initializeAudioProcessing -> AudioEngineV2.prepareRate, on the control thread). Until then, and for any other size, the frame passes
        // through untouched, counted and logged; a long run of those flips the call back to the platform NS / AGC (AudioEngineV2.hookFrame).
        val st = if (n == numFrames) e.process(buffer, n, true) else { e.noteBypass(2); -1 }
        AudioEngineV2.hookFrame(st == 0)
        // refused because that rate has no resamplers yet (the init callback may have been missed): ask for them once per rate, from the control thread
        if (st == 1 && n != FRAME_48K && n * 100 != preparedHookRate) { preparedHookRate = n * 100; AudioEngineV2.prepareRate(preparedHookRate) }
        if (st != 0) {
            if (bypassLogged++ == 0 || bypassLogged % 3000 == 0) Log.w("CallAudio", "v2 engine bypassed: hook gives frames=$numFrames floats=$n bands=$numBands (rate $rateHz) status=$st; bypass count $bypassLogged")
            return
        }
        levelDb = max(e.levelDb(), -90f)
        SpeakingFast.feedDb(SpeakingFast.LOCAL, levelDb, 10.0) // speaking-fast: our own ring, from the post-engine mic level
        gateOpen = e.gateOpen()
        // Mic EQ stays after the engine when enabled (config handed over by the control thread)
        AudioEngineV2.eqPending.getAndSet(null)?.let { c -> eqOn = c.on; eq.configure(numFrames * 100, c.bands, c.on) }
        if (eqOn && eq.active) eq.process(buffer.order(ByteOrder.nativeOrder()).asFloatBuffer(), n, 32767f)
    }

    private fun processLegacy(numBands: Int, numFrames: Int, buffer: ByteBuffer) {
        reload()
        val fb = buffer.order(ByteOrder.nativeOrder()).asFloatBuffer()
        val n = fb.remaining()
        if (n == 0) return
        var sum = 0.0
        var peak = 0f
        for (i in 0 until n) { val s = fb.get(i); sum += s.toDouble() * s; val a = if (s < 0) -s else s; if (a > peak) peak = a }
        // FloatS16 (+-32768 full scale): normalise to dBFS. (The first version of this code assumed +-1.0, which read every
        // mic 90 dB too loud, so the gate never closed and the EQ clamped to +-1.)
        val rms = (sqrt(sum / n) / S16_FULL_SCALE).toFloat()
        val db = if (rms <= 0f) -90f else (20f * log10(rms))
        levelDb = db
        if (logged < 3) { logged++; Log.i("CallAudio", "legacy hook buf bands=$numBands frames=$numFrames floats=$n peak=$peak rms=${rms * S16_FULL_SCALE} dBFS=$db") }
        val g = gain
        var passing = true
        if (gateOn) {
            if (db >= threshDb) { open = true; holdLeft = 30 } // ~300 ms of 10 ms buffers
            else if (holdLeft > 0) holdLeft-- else open = false
            passing = open
        } else open = true
        gateOpen = passing
        // speaking-fast: what is actually sent (gate closed = silence; else the level after the input volume)
        SpeakingFast.feedDb(SpeakingFast.LOCAL, if (passing && g > 0f) db + 20f * log10(g) else -90f, 10.0)
        if (!passing) { for (i in 0 until n) fb.put(i, 0f); return }
        if (eqOn && eq.active) eq.process(fb, n, 32767f)
        if (g != 1f) for (i in 0 until n) fb.put(i, (fb.get(i) * g).coerceIn(-32768f, 32767f))
    }

    private companion object {
        const val FRAME_48K = 480
        const val S16_FULL_SCALE = 32768.0
    }
}

// ── UI: self-contained pieces CallScreen hooks in with one line each ──────────────────────────

internal fun routeLabel(d: AudioDevice?) = when (d) {
    null -> "Speaker"
    is AudioDevice.Speakerphone -> "Speaker"
    is AudioDevice.Earpiece -> "Phone earpiece"
    is AudioDevice.BluetoothHeadset -> d.name.ifBlank { "Bluetooth" }
    is AudioDevice.WiredHeadset -> "Wired headset"
    else -> d.name
}

private fun routeSub(d: AudioDevice) = when (d) {
    is AudioDevice.Speakerphone -> "Loud, hands-free"
    is AudioDevice.Earpiece -> "Private; the screen turns off at your ear"
    is AudioDevice.BluetoothHeadset -> "Bluetooth"
    is AudioDevice.WiredHeadset -> "Plugged in"
    else -> ""
}

/** The speaker button: tap opens the audio-route bottom sheet (speaker / earpiece / Bluetooth / wired). */
@Composable
fun AudioRouteButton(call: CallRoom, modifier: Modifier = Modifier) {
    val sel by call.audio.selected.collectAsState()
    var open by remember { mutableStateOf(false) }
    val loud = sel is AudioDevice.Speakerphone
    ClIconButton(
        if (loud) ClIcons.Speaker else ClIcons.SpeakerOff,
        onClick = { call.audio.refresh(); open = true },
        contentDescription = "Audio output: ${sel?.let(::routeLabel) ?: "default"}",
        modifier = modifier, variant = ClIconButtonVariant.Filled, active = loud,
    )
    if (open) AudioRouteSheet(call) { open = false }
}

/**
 * "Nearby devices" (Android 12+ BLUETOOTH_CONNECT) is what lets the phone see a paired headset and send call audio to it.
 * It is NEVER asked at call start. It is offered here, in the audio-route sheet, with a one-line reason, only when a Bluetooth
 * audio output is actually connected and the permission is missing, and only once; calls work fully without it (speaker / earpiece / wired).
 */
internal object BluetoothAsk {
    private const val ASKED = "call.bluetooth_asked"
    fun granted(c: Context) = android.os.Build.VERSION.SDK_INT < 31 ||
        androidx.core.content.ContextCompat.checkSelfPermission(c, android.Manifest.permission.BLUETOOTH_CONNECT) == android.content.pm.PackageManager.PERMISSION_GRANTED
    /** A Bluetooth headset is connected (the audio framework lists it without the permission). */
    fun headsetPresent(c: Context): Boolean {
        val am = c.getSystemService(Context.AUDIO_SERVICE) as android.media.AudioManager
        return am.getDevices(android.media.AudioManager.GET_DEVICES_OUTPUTS).any {
            it.type == android.media.AudioDeviceInfo.TYPE_BLUETOOTH_SCO || it.type == android.media.AudioDeviceInfo.TYPE_BLUETOOTH_A2DP ||
                (android.os.Build.VERSION.SDK_INT >= 31 && it.type == android.media.AudioDeviceInfo.TYPE_BLE_HEADSET)
        }
    }
    fun shouldOffer(c: Context) = !granted(c) && headsetPresent(c) &&
        runCatching { chat.cipherline.nativeapp.core.Core.engine.setting(ASKED) }.getOrNull() == null
    fun markAsked() { runCatching { chat.cipherline.nativeapp.core.Core.engine.setSetting(ASKED, "1") } }
}

@Composable
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
fun AudioRouteSheet(call: CallRoom, onDismiss: () -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    val devices by call.audio.devices.collectAsState()
    val sel by call.audio.selected.collectAsState()
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val askBt = androidx.activity.compose.rememberLauncherForActivityResult(androidx.activity.result.contract.ActivityResultContracts.RequestPermission()) { ok ->
        if (ok) call.audio.restartRouting()
        onDismiss()
    }
    val offerBt = remember { BluetoothAsk.shouldOffer(ctx) }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp, vertical = 8.dp)) {
            ClText("Audio output", Cl.Roles.title)
            ClText("Where call audio plays. Your choice sticks for this call.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 2.dp, bottom = 12.dp))
            if (devices.isEmpty()) ClText("No outputs found.", Cl.Roles.body, ClTone.Secondary)
            devices.forEach { d ->
                val on = d == sel
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(12.dp))
                        .background(if (on) Cl.Colors.lume.copy(alpha = 0.12f) else androidx.compose.ui.graphics.Color.Transparent)
                        .clickable { call.audio.select(d); onDismiss() }
                        .semantics { contentDescription = routeLabel(d) + if (on) ", selected" else "" }
                        .padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ClIcon(if (d is AudioDevice.Speakerphone) ClIcons.Speaker else if (d is AudioDevice.Earpiece) ClIcons.Phone else ClIcons.Headphones, 20.dp, if (on) Cl.Colors.lume else Cl.Colors.faint)
                    Spacer(Modifier.width(12.dp))
                    Column(Modifier.weight(1f)) {
                        ClText(routeLabel(d), Cl.Roles.bodyStrong)
                        routeSub(d).takeIf { it.isNotEmpty() }?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
                    }
                    if (on) ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume)
                }
            }
            if (offerBt) {
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(12.dp))
                        .clickable { BluetoothAsk.markAsked(); askBt.launch(android.Manifest.permission.BLUETOOTH_CONNECT) }
                        .semantics { contentDescription = "Use your Bluetooth headset. Asks for the Nearby devices permission." }
                        .padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ClIcon(ClIcons.Headphones, 20.dp, Cl.Colors.lume)
                    Spacer(Modifier.width(12.dp))
                    Column(Modifier.weight(1f)) {
                        ClText("Use your Bluetooth headset", Cl.Roles.bodyStrong)
                        ClText("Allow “Nearby devices” so call audio can go to it. Calls work fine without it.", Cl.Roles.caption, ClTone.Tertiary)
                    }
                }
            }
            Spacer(Modifier.size(12.dp))
        }
    }
}

/** Hold-to-talk replacement for the mic button when Settings > Voice & Video > Push to talk is on. */
@Composable
fun PushToTalkButton(modifier: Modifier = Modifier) {
    val st by CallManager.state.collectAsState()
    val room = (st as? CallManager.State.InCall)?.room
    val mic = room?.micOn?.collectAsState()?.value ?: false
    Box(
        modifier.size(56.dp).clip(CircleShape)
            .background(if (mic) Cl.Colors.lume else Cl.Colors.surface)
            .semantics { contentDescription = "Push to talk. Hold to transmit"; role = Role.Button }
            .pointerInput(Unit) {
                detectTapGestures(onPress = {
                    CallManager.setMic(true, cue = false)
                    try { tryAwaitRelease() } finally { CallManager.setMic(false, cue = false) }
                })
            },
        contentAlignment = Alignment.Center,
    ) { ClIcon(if (mic) ClIcons.Mic else ClIcons.MicOff, 24.dp, if (mic) Cl.Colors.abyss else Cl.Colors.faint) }
}

/** Long-press a participant tile to open their volume sheet. */
fun Modifier.participantVolumeOnLongPress(identity: String, name: String, isLocal: Boolean): Modifier =
    if (isLocal) this else this.pointerInput(identity) {
        detectTapGestures(onLongPress = { CallAudio.volumeTarget.value = identity to name })
    }

/** Place once at the root of the call page: shows the per-person volume sheet when one is requested. */
@Composable
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
fun CallAudioSheets() {
    val target by CallAudio.volumeTarget.collectAsState()
    // usability2 #4: slides away when closed from anywhere (the target cleared), never vanishes.
    chat.cipherline.nativeapp.design.ClSheetFor(target, onDismiss = { CallAudio.volumeTarget.value = null }) { t, _ ->
    val (id, name) = t
    var vol by remember(id) { mutableStateOf(CallAudio.userVolume(id)) }
    var muted by remember(id) { mutableStateOf(CallAudio.userMuted(id)) }
    var quiet by remember(id) { mutableStateOf(CallAudio.userNs(id)) }
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp, vertical = 8.dp)) {
            ClText(name, Cl.Roles.title, maxLines = 1)
            ClText("Only changes what you hear. Remembered on this phone.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 2.dp, bottom = 12.dp))
            ClText("Volume", Cl.Roles.bodyStrong)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(Modifier.weight(1f)) { ClSlider(vol, { vol = it; CallAudio.setUserVolume(id, it) }, 0f, 200f, 5f, resetValue = 100f, enabled = !muted, label = "$name volume") }
                ClText("${vol.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(48.dp))
            }
            Row(Modifier.fillMaxWidth().heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    ClText("Mute for me", Cl.Roles.bodyStrong)
                    ClText("They still hear you.", Cl.Roles.caption, ClTone.Tertiary)
                }
                ClToggle(muted, { muted = it; CallAudio.setUserMuted(id, it) })
            }
            Row(Modifier.fillMaxWidth().heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    ClText("Noise suppression", Cl.Roles.bodyStrong)
                    ClText("Silences them between words so their room noise stays out. Only on this phone.", Cl.Roles.caption, ClTone.Tertiary)
                }
                ClToggle(quiet, { quiet = it; CallAudio.setUserNs(id, it) })
            }
            Spacer(Modifier.size(12.dp))
        }
    }
}

/**
 * A second call ringing while you are in one (desktop keeps ringing over an active call; Accept asks
 * "Leave Current Call?"). Top banner over everything; place once next to CallOverlay.
 */
@Composable
fun CallWaitingBanner() = androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) { CallWaitingBannerIsland() }   // call-popups-dark: a call surface = dark island

@Composable
private fun CallWaitingBannerIsland() {
    val call by CallManager.waiting.collectAsState()
    val c = call ?: return
    val name = c.callerName ?: "Someone"
    Box(Modifier.fillMaxWidth().androidx_statusBarsPadding().padding(12.dp)) {
        Row(
            Modifier.fillMaxWidth().clip(androidx.compose.foundation.shape.RoundedCornerShape(16.dp)).background(Cl.Colors.deep)
                .padding(12.dp).semantics { contentDescription = "$name is calling you" },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(Modifier.weight(1f)) {
                ClText(name, Cl.Roles.bodyStrong, maxLines = 1)
                ClText(if (c.isGroup) "Incoming group call" else "Incoming call", Cl.Roles.caption, ClTone.Secondary)
            }
            chat.cipherline.nativeapp.design.ClButton("Decline", { CallManager.decline(c) }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Danger, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm)
            chat.cipherline.nativeapp.design.ClButton("Accept", { CallManager.accept(c, name) }, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm)
        }
    }
}

private fun Modifier.androidx_statusBarsPadding(): Modifier = this.then(Modifier.statusBarsPadding())
