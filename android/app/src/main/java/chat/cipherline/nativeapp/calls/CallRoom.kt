package chat.cipherline.nativeapp.calls

import android.content.Context
import com.twilio.audioswitch.AudioDevice
import io.livekit.android.LiveKit
import io.livekit.android.audio.AudioSwitchHandler
import io.livekit.android.RoomOptions
import io.livekit.android.e2ee.BaseKeyProvider
import io.livekit.android.e2ee.E2EEOptions
import io.livekit.android.events.RoomEvent
import io.livekit.android.events.collect
import io.livekit.android.renderer.TextureViewRenderer
import io.livekit.android.room.Room
import io.livekit.android.room.participant.ConnectionQuality
import io.livekit.android.room.participant.Participant
import io.livekit.android.room.track.CameraPosition
import io.livekit.android.room.track.LocalAudioTrack
import io.livekit.android.room.track.LocalVideoTrack
import io.livekit.android.room.track.LocalVideoTrackOptions
import io.livekit.android.room.track.Track
import io.livekit.android.room.track.VideoTrack
import io.livekit.android.room.participant.VideoTrackPublishDefaults
import io.livekit.android.room.track.VideoCodec
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import io.livekit.android.e2ee.E2EEState
import livekit.org.webrtc.FrameCryptorKeyDerivationAlgorithm

/**
 * One LiveKit room for a call, always end-to-end encrypted.
 *
 * Desktop parity (apps/desktop/src/utils/e2eeActivation.ts, e2eeKeyRing.ts):
 *  - The room key is the RAW bytes of the base64 `call_key` (desktop `installE2EEKey` atob's it
 *    and hands an ArrayBuffer to `setKey`). LiveKit Android's `setSharedKey(String)` would feed
 *    the string's UTF-8 bytes instead, so we write the bytes to the RTC provider directly.
 *  - The frame key is derived with HKDF (salt `LKFrameEncryptionKey`), like livekit-client. A
 *    KDF mismatch never errors — it is a silent call — so this is not optional.
 *  - Desktop sends on key index 0 unless every peer advertises the `cl.ekr` key ring, which we
 *    don't, so a new key always lands in slot 0.
 *  - FAIL CLOSED: there is no code path that connects without a key (desktop 1.0.15 once joined
 *    in plaintext when the key was late). [connect] refuses an empty key.
 *  - Camera publishes VP8: the cryptor's clear-prefix split is unambiguous for VP8, unlike
 *    H.264 High (desktop e2eeSenderCodec.ts).
 */
class CallRoom(private val context: Context) {
    /** @Immutable (call-layouts): every field is a val and the tracks are compared by reference, so Compose may skip a tile whose
     *  Tile did not change — one person starting to talk recomposes their tile, not the whole grid. */
    @androidx.compose.runtime.Immutable
    data class Tile(
        val identity: String,
        val name: String,
        val isLocal: Boolean,
        val speaking: Boolean,
        val micMuted: Boolean,
        val video: VideoTrack?,
        /** A frame cryptor reported OK for one of this participant's tracks. False before the
         *  first frame and after a decryption failure — the UI shows "Securing…" then, never a
         *  plaintext fallback. */
        val encrypted: Boolean,
        /** Desktop CallEncryptionIndicator per person: Pending ("Securing…"), Ok, Failed (frames
         *  that will not decrypt: wrong key / an older client that cannot encrypt). */
        val e2ee: E2ee = if (encrypted) E2ee.Ok else E2ee.Pending,
        val quality: Quality = Quality.Unknown,
        /** The tile shows a screen share (else the camera). */
        val isShare: Boolean = false,
        /** Has a camera / share track this viewer chose to hide (desktop "Hide Video"). */
        val videoHidden: Boolean = false,
        /** Publishes a camera (even when hidden here). */
        val hasCamera: Boolean = false,
        /** LiveKit's last-spoke time (ms): orders big calls so the recent speakers stay in view. */
        val lastSpokeAt: Long = 0L,
        /** Draw mirrored: only this device's FRONT camera (a back camera / a share is never mirrored). */
        val mirror: Boolean = false,
        /** Participant-metadata flags (CallMeta): self-deafen and moderator state, in EVERY call kind. */
        val deafened: Boolean = false,
        val serverMutedAudio: Boolean = false,
        val serverMutedVideo: Boolean = false,
        val serverMutedScreenShare: Boolean = false,
        val serverDeafened: Boolean = false,
        /** False for phones (they cannot draw annotation strokes back onto their own share). */
        val canRenderAnnotations: Boolean = true,
        /** This person has a live screen share that this viewer has NOT chosen to watch (desktop ScreenShareGate). */
        val shareGate: Boolean = false,
        /** Identities watching THIS person's share (derived from everyone's metadata). */
        val viewers: List<String> = emptyList(),
        /** Names of [viewers], for the viewer list. */
        val viewerNames: List<String> = emptyList(),
        /** This person is sharing their screen right now (watched or not; for the local tile: this phone). */
        val sharing: Boolean = false,
        /** Per-tile Fill (true) / Fit (false) chosen from the tile menu; null = the layout's default. */
        val fill: Boolean? = null,
        /** Width / height of the picture shown for this person (camera or watched share) when LiveKit knows it. */
        val videoAspect: Float? = null,
        /** The camera track on its own (also while [video] shows their share) — a sharer keeps a camera tile (call-layouts). */
        val camera: VideoTrack? = null,
        /** The watched share track on its own. */
        val screen: VideoTrack? = null,
    ) {
        val moderated get() = serverMutedAudio || serverMutedVideo || serverMutedScreenShare || serverDeafened
    }

    /** None = they send no media at all (no mic / no camera): nothing to secure, nothing pending. */
    enum class E2ee { Pending, Ok, Failed, None }
    /** LiveKit ConnectionQuality (desktop ping / signal bars). */
    enum class Quality { Excellent, Good, Poor, Lost, Unknown }

    enum class Phase { Connecting, Connected, Reconnecting, Ended }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    // Order matters: creating the Room loads LiveKit's native WebRTC library; a BaseKeyProvider
    // built before that crashes (UnsatisfiedLinkError). E2EE is attached right after, before any
    // connect, so there is still no window in which the room can connect unencrypted.
    val room: Room = LiveKit.create(
        context.applicationContext,
        RoomOptions(
            // call-layouts: OFF. With adaptive stream on, LiveKit owns each remote video's enabled / quality state from the
            // renderer VIEW's visibility, and RemoteTrackPublication.setEnabled / setVideoQuality are silent no-ops
            // (`isAutoManaged`) — so the off-page disabling, the "Incoming video quality" setting and the black-tile nudge
            // never did anything, and a view laid out off screen inside the pager stayed "invisible" (black tile, seen
            // live). The layout now decides per tile what to receive (StageLayout.quality -> setVideoPlan).
            adaptiveStream = false,
            dynacast = true,
            videoTrackCaptureDefaults = CallAudio.cameraOptions(context),
            videoTrackPublishDefaults = VideoTrackPublishDefaults(videoCodec = VideoCodec.VP8.codecName),
            // Screen share is VP8 too (same unambiguous cryptor split as the camera).
            screenShareTrackPublishDefaults = ShareSend.publishDefaults(ShareQuality.Smooth),
            // Mic NS / AEC / AGC from Settings > Voice & Video (CallAudio.micOptions).
            audioTrackCaptureDefaults = CallAudio.micOptions(loudspeaker = false),
        ),
        // Input volume + voice gate run as a capture post-processor (CallAudio.VoiceProcessor).
        overrides = io.livekit.android.LiveKitOverrides(
            audioOptions = io.livekit.android.AudioOptions(audioProcessorOptions = CallAudio.processorOptions(), javaAudioDeviceModuleCustomizer = { b -> CallAudio.customizeAdm(b, context.applicationContext) }),
        ),
    )
    /** Route list, output volumes and the proximity screen-off for this room. */
    val audio = CallAudio.Session(room, context.applicationContext) { _speaker.value = it }
    init { DevPcmDump.dir = context.cacheDir } // dev measurement dump (no-op outside IS_DEV builds)
    private val keyProvider = BaseKeyProvider(
        ratchetSalt = "LKFrameEncryptionKey",
        ratchetWindowSize = 0,
        enableSharedKey = true,
        failureTolerance = -1,
        keyRingSize = 16,
        discardFrameWhenCryptorNotReady = true,
        keyDerivationAlgorithm = FrameCryptorKeyDerivationAlgorithm.HKDF,
    )

    init {
        room.e2eeOptions = E2EEOptions(keyProvider = keyProvider) // GCM is the default type
        // calls-ux-2 (owner L5): the router's own automatic choice = headset / Bluetooth, else the LOUDSPEAKER (AudioSwitch's
        // default prefers the earpiece over the speaker). The earpiece only when picked from the audio button.
        (room.audioHandler as? AudioSwitchHandler)?.preferredDeviceList = listOf(
            AudioDevice.BluetoothHeadset::class.java, AudioDevice.WiredHeadset::class.java, AudioDevice.Speakerphone::class.java, AudioDevice.Earpiece::class.java,
        )
    }

    private val _tiles = MutableStateFlow<List<Tile>>(emptyList())
    val tiles: StateFlow<List<Tile>> = _tiles
    private val _phase = MutableStateFlow(Phase.Connecting)
    val phase: StateFlow<Phase> = _phase
    /** Why LiveKit ended the room on its own (`DisconnectReason.name`, e.g. `DUPLICATE_IDENTITY`); null while up or when we left ourselves. Set BEFORE the phase flips to Ended. */
    @Volatile var disconnectReason: String? = null
        private set
    /** [leave] has run: media, audio and the room are released exactly once, even when LiveKit had already ended the room itself. */
    private val released = java.util.concurrent.atomic.AtomicBoolean(false)
    /**
     * conn-stability: what the screen SAYS. LiveKit reports `Reconnecting` for every signal blip (a wifi <-> mobile handover, a radio
     * nap) and the label used to flash for the second the call took to recover. The label is shown only when the media link has been
     * down for [RECONNECT_GRACE_MS] without a break, and stays up at least [RECONNECT_MIN_SHOW_MS] once shown; every other phase passes
     * straight through. Logic keeps using [phase] (it is the truth).
     */
    private val _phaseShown = MutableStateFlow(Phase.Connecting)
    val phaseShown: StateFlow<Phase> = _phaseShown
    private var shownReconnectingAt = 0L
    private var reconnectJob: kotlinx.coroutines.Job? = null
    private fun settlePhaseShown(p: Phase) {
        reconnectJob?.cancel()
        when {
            p == Phase.Reconnecting -> reconnectJob = scope.launch {
                kotlinx.coroutines.delay(RECONNECT_GRACE_MS)
                shownReconnectingAt = System.currentTimeMillis()
                _phaseShown.value = Phase.Reconnecting
            }
            _phaseShown.value == Phase.Reconnecting && p == Phase.Connected -> reconnectJob = scope.launch {
                kotlinx.coroutines.delay((RECONNECT_MIN_SHOW_MS - (System.currentTimeMillis() - shownReconnectingAt)).coerceAtLeast(0))
                _phaseShown.value = Phase.Connected
            }
            else -> _phaseShown.value = p
        }
    }
    init { scope.launch { _phase.collect { settlePhaseShown(it) } } }
    private val _micOn = MutableStateFlow(true)
    val micOn: StateFlow<Boolean> = _micOn
    private val _cameraOn = MutableStateFlow(false)
    val cameraOn: StateFlow<Boolean> = _cameraOn
    private val _screenOn = MutableStateFlow(false)
    /** True while this phone publishes its screen. */
    val screenOn: StateFlow<Boolean> = _screenOn
    private var health: Job? = null
    @Volatile private var deaf = false
    @Volatile private var screenAudio: io.livekit.android.audio.ScreenAudioCapturer? = null
    /**
     * True while this phone shares its screen WITH audio MIXED into the microphone track (the other apps' sound rides the mic buffer).
     * False in [ShareAudioMode.Helper] (the mic carries no share sound there). The focus-loss rule (CallOs.muteOnFocusLoss) keys off
     * [screenOn] instead, so a share in either mode keeps the mic live when the shared app takes audio focus (share-focus, 2026-11-23).
     */
    val sharingAudio: Boolean get() = screenAudio != null
    private val _shareAudioMode = MutableStateFlow(ShareAudioMode.Off)
    /** How the live share's audio is sent (Off when there is none). */
    val shareAudioMode: StateFlow<ShareAudioMode> = _shareAudioMode
    @Volatile private var shareConn: ShareAudioConn? = null
    private fun setScreenFlag(v: Boolean) { _screenOn.value = v; ScreenShare.sharing.value = v; audio.ownShare = v; audio.updateProximity() }
    /** Whether the room key is installed: nothing local is published without it. */
    fun hasKey() = hasKey

    /** Deafen: every remote voice plays at volume 0 (new tracks too) until undeafened. Published to the room
     *  as `deafened` in the participant metadata (desktop: every client reads it for the deafen badge). */
    fun setDeafened(on: Boolean) {
        deaf = on
        applyDeafen()
        publishMeta(); refresh()
    }

    /** A moderator deafened this phone: other people's MICROPHONES stop playing; share audio and video keep going (desktop localServerDeafen). */
    fun setServerDeafened(on: Boolean) {
        audio.serverDeaf = on
        audio.applyVolumes()
    }

    private fun applyDeafen() { audio.deaf = deaf; audio.applyVolumes() }

    // ── participant metadata (CallMeta) ─────────────────────────────────────────────

    /** Our profile picture id, written as `avatar_url` like desktop's avatar sync (peers without a friend/server avatar for us use it). */
    @Volatile private var ownAvatar: String? = null
    private val _watching = MutableStateFlow<Set<String>>(emptySet())
    /** Publisher identities whose screen share this phone chose to watch (published as `watching_shares`). */
    val watching: StateFlow<Set<String>> = _watching
    private val _ownMeta = MutableStateFlow(CallMeta.EMPTY)
    /** This phone's own metadata as the room has it (carries the moderator's `server_*` flags for the buttons). */
    val ownMeta: StateFlow<CallMeta> = _ownMeta
    private val viewerCues = ViewerCues()
    private val shareLostSince = mutableMapOf<String, Long>()

    /** Read-modify-write of our blob; keeps every key we do not own (the API's `server_*`). */
    private fun publishMeta() {
        if (_phase.value == Phase.Ended) return
        val lp = room.localParticipant
        val next = CallMeta.merged(lp.metadata, deaf, _watching.value, ownAvatar, shareAudioMixed = _shareAudioMode.value == ShareAudioMode.Mixed && _screenOn.value) ?: return
        runCatching { lp.updateMetadata(next) }.onFailure { chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "metadata publish failed", it) }
    }

    private val shareSources = listOf(Track.Source.SCREEN_SHARE, Track.Source.SCREEN_SHARE_AUDIO)

    private fun setShareSubscribed(p: Participant, on: Boolean) {
        // The sharer's share-audio helper (phones) follows the sharer's Watch: same subscription, other participant.
        p.identity?.value?.let { id -> room.remoteParticipants.values.firstOrNull { it.identity?.value == ShareAudioHelper.helperIdentity(id) } }
            ?.let { h -> (h.getTrackPublication(Track.Source.SCREEN_SHARE_AUDIO) as? io.livekit.android.room.track.RemoteTrackPublication)?.let { pub -> if (pub.subscribed != on) runCatching { pub.setSubscribed(on) } } }
        for (src in shareSources) (p.getTrackPublication(src) as? io.livekit.android.room.track.RemoteTrackPublication)?.let { pub ->
            if (pub.subscribed != on) runCatching { pub.setSubscribed(on) }
        }
    }

    /** "Watch" (desktop ScreenShareGate.handleWatch): subscribe to the share (+ its audio) and tell the room. */
    fun watchShare(identity: String) {
        _watching.value = _watching.value + identity
        room.remoteParticipants.values.firstOrNull { it.identity?.value == identity }?.let { setShareSubscribed(it, true) }
        publishMeta(); audio.applyVolumes(); refresh()
    }

    /** "Stop Watching" (desktop StopWatchingButton): drop the share's video and audio. */
    fun stopWatching(identity: String) {
        declinedAutoWatch = declinedAutoWatch + identity // an on-purpose stop sticks for that share (see autoWatchMixedShares)
        _watching.value = _watching.value - identity
        room.remoteParticipants.values.firstOrNull { it.identity?.value == identity }?.let { setShareSubscribed(it, false) }
        publishMeta(); refresh()
    }
    private var events: Job? = null
    private var hasKey = false
    /** Per participant: the latest frame-cryptor state LiveKit reported for one of their tracks. */
    /** Per participant, per track sid: the latest frame-cryptor state. Per TRACK because a video
     *  this device disabled (off-screen in a big call) can report NEW / no frames while that
     *  person's audio is decrypting fine — one track must not overwrite another's OK. */
    private val e2ee = mutableMapOf<String, MutableMap<String, E2EEState>>()

    /**
     * Install (or replace) the room key. Bytes are the decoded `call_key`. Desktop (e2eeKeyRing.ts)
     * installs every epoch at its ring slot AND at index 0, and sends at index 0 unless every peer
     * advertises the `cl.ekr` ring — which this client doesn't, so sending stays on 0.
     */
    fun setKey(raw: ByteArray, ringIndex: Int = 0) {
        require(raw.isNotEmpty()) { "empty call key" }
        val rtc = keyProvider.rtcKeyProvider
        if (ringIndex != 0) rtc.setSharedKey(ringIndex, raw)
        rtc.setSharedKey(0, raw)
        callKey = raw.copyOf()
        callKeyRing = ringIndex
        hasKey = true
        shareConn?.setKey(raw, ringIndex) // the share-audio connection's viewers decrypt with the same key
    }

    /** The current call key (the one sent on), for the entrance-sound transfer's own key derivation. Null before it is installed. */
    @Volatile var callKey: ByteArray? = null
        private set
    /** Ring slot the latest [callKey] was installed at (the share-audio helper re-applies it once it is up, see [startShareAudio]). */
    @Volatile private var callKeyRing = 0

    /** Data-channel packets from other participants (custom entrance sounds ride them, sealed by the core). */
    val dataEvents = kotlinx.coroutines.flow.MutableSharedFlow<RoomEvent.DataReceived>(extraBufferCapacity = 64, onBufferOverflow = kotlinx.coroutines.channels.BufferOverflow.DROP_OLDEST)

    /** Reliable data packet to [identities] only (empty = nobody). */
    suspend fun publishData(data: ByteArray, topic: String, identities: List<String>): Boolean =
        runCatching { room.localParticipant.publishData(data, io.livekit.android.room.track.DataPublishReliability.RELIABLE, topic, identities.map { io.livekit.android.room.participant.Participant.Identity(it) }) }.getOrNull()?.isSuccess == true

    /** LiveKit identities are user ids; the core needs the roster to answer key requests. */
    fun participantUserIds(): List<String> =
        listOfNotNull(room.localParticipant.identity?.value) + room.remoteParticipants.values.mapNotNull { it.identity?.value }.filterNot { ShareAudioHelper.isHelper(it) }

    /** Connects with mic on and, when [video] (and the account may publish video), camera on.
     *  [publishMic] false = listen-only (CONNECT without SPEAK: the token has no microphone grant,
     *  and publishing it would make LiveKit fail the whole join — desktop CallPane.listenOnly). */
    suspend fun connect(url: String, token: String, video: Boolean, publishMic: Boolean = true) {
        check(hasKey) { "refusing to join a call without its key" }
        // L-8: the LiveKit address comes from the server. wss only, on this deployment's own domain; anything else is refused (dev's fault-injection address excepted).
        check(chat.cipherline.nativeapp.ui.LinkGuard.liveKitUrl(url, chat.cipherline.nativeapp.core.ApiEnv.BASE) || (chat.cipherline.nativeapp.BuildConfig.IS_DEV && url.contains(FAULT_HOST))) { "refusing to join a call on an unexpected server" }
        check(room.e2eeOptions != null) { "refusing to join a call without E2EE" }
        events = scope.launch { room.events.collect { onEvent(it) } }
        SpeakingFast.enabled = !devFlag("dev.speaking_slow")
        SpeakingFast.clear(); SpeakingFast.listener = ::onFastSpeaking
        // Re-evaluate time-based tile state (the decrypt stall) even when no event arrives.
        scope.launch { while (true) { kotlinx.coroutines.delay(2_000); refresh() } }
        scope.launch { CallRx.run(this@CallRoom) } // dev builds: receive summary in logcat when dev.call_rx_log is on
        runCatching {
            val f = android.content.IntentFilter().apply { addAction(android.content.Intent.ACTION_SCREEN_OFF); addAction(android.content.Intent.ACTION_SCREEN_ON) }
            androidx.core.content.ContextCompat.registerReceiver(context.applicationContext, screenReceiver, f, androidx.core.content.ContextCompat.RECEIVER_NOT_EXPORTED)
            screenReceiverOn = true
        }
        // DEV builds (API at 10.0.2.2): the emulator cannot trust the dev box's local CA for
        // wss://rtc.cipherline.chat, so signal straight to LiveKit on the host's loopback.
        // (The dev fault-injection address — CallManager's "LiveKit unreachable" — is kept as given.)
        val target = if (chat.cipherline.nativeapp.BuildConfig.IS_DEV && !url.contains(FAULT_HOST)) chat.cipherline.nativeapp.BuildConfig.DEV_LIVEKIT else url
        room.connect(target, token)
        // lane annotation: encrypt our DATA packets with the room key too (LiveKit data-channel E2EE — desktop's `encryption:` room
        // option does this for every publishData). Off by default in livekit-android 2.29.2 (a @Beta flag); before this, everything
        // the phone published on the data channel crossed the SFU in the clear. Receiving already decrypts either way.
        chat.cipherline.nativeapp.calls.annotation.AnnotationTransport.secureDataChannel(room)
        ownAvatar = withContext(Dispatchers.IO) { runCatching { chat.cipherline.nativeapp.core.Core.engine.avatarId(chat.cipherline.nativeapp.core.Core.me ?: "") }.getOrNull()?.takeIf { it.isNotBlank() } }
        publishMeta() // can_render_annotations + deafened, before anyone reads us


        // Push to talk: the mic exists but starts closed; the hold button opens it. Listen-only:
        // never publish the mic (the token has no microphone grant).
        val ptt = CallAudio.pttEnabled()
        val micOpen = publishMic && !ptt
        var micOk = micOpen
        if (publishMic) runCatching { setMicSafely(micOpen) }.onFailure {
            // Desktop callMediaDeviceErrors: joined muted so you can still listen.
            chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "microphone unavailable", it)
            micOk = false
            CallManager.announce(if (it is SecurityException) "Microphone permission is off. You joined the call muted, so you can still listen. Allow it in Settings, then unmute."
                else "No microphone found. You joined the call muted, so you can still listen. Pick another in Settings → Voice & Video, then unmute.")
        }
        _micOn.value = micOk
        audio.video = video
        audio.attach()
        if (video) setCamera(true, "join")
        // calls-ux-2 (owner L5): every call starts on a connected headset / Bluetooth device, else the LOUDSPEAKER (the earpiece
        // only by choice — long-press the audio button). The choice sticks for this call only.
        (room.audioHandler as? AudioSwitchHandler)?.let { h -> defaultRoute(h.availableAudioDevices)?.let { audio.select(it) } }
        audio.refresh(); audio.applyPreferredOutput(); audio.applyPreferredInput()
        audio.applyVolumes()
        audio.verifyAfterConnect() // calls-3: the indicator = the route the system really uses; a lost speaker pick is put back
        _phase.value = Phase.Connected
        health = AudioHealth.start(this, scope)
        startRxWatch()
        refresh()
    }

    /**
     * When the call really connected for this device: in the room AND someone else is in it (the
     * in-call timer, the ongoing notification's chronometer). Never while it still says "Calling…" /
     * "Waiting for others to join…" (ux-polish #2; desktop counts a call from when it connects).
     */
    val connectedAtMs = MutableStateFlow<Long?>(null)

    /** Dev stress tool only (dev API builds; MainActivity `cl_dev_call aecflip:N`). */
    fun devFlipAec(n: Int) {
        if (!chat.cipherline.nativeapp.BuildConfig.IS_DEV) return
        scope.launch(Dispatchers.IO) {
            val t = room.localParticipant.getTrackPublication(Track.Source.MICROPHONE)?.track as? LocalAudioTrack ?: return@launch
            repeat(n) { i -> runCatching { t.applyOptions(CallAudio.micOptions(loudspeaker = i % 2 == 0)) }; kotlinx.coroutines.delay(150) }
        }
    }

    suspend fun setMic(on: Boolean) {
        setMicSafely(on); _micOn.value = on; refresh()
    }

    /**
     * call-audio-crash: turn the mic on / off WITHOUT LiveKit's first-publish "prewarm".
     *
     * `LocalParticipant.setMicrophoneEnabled(true)` on a mic that is not published yet calls `LocalAudioTrack.prewarm()` →
     * `JavaAudioDeviceModule.prewarmRecording()`, which starts the AudioRecord thread BEFORE WebRTC's native recorder is initialised.
     * When publishing then makes WebRTC call `InitRecording`, the Java `initRecording` sets its "native wants data" flag before the
     * native side has stored `frames_per_buffer_` (still 0 on a fresh audio device module). If the already-running thread delivers a
     * buffer inside that window, WebRTC hands a ZERO-frame capture to `AudioTransportImpl::RecordedDataIsAvailable` →
     * `RemixAndResample` → `PushResampler::Resample`, which indexes an empty span: SIGABRT "span:521 ... index out of range" on the
     * AudioRecordJava thread (tombstone 2026-11-17 04:19, ~1 join in 8 under load). Publishing the track ourselves skips the prewarm:
     * the recorder thread is then only started by WebRTC's own `StartRecording`, after `InitRecording` has finished.
     */
    private suspend fun setMicSafely(on: Boolean) {
        val lp = room.localParticipant
        when (micStep(published = lp.getTrackPublication(Track.Source.MICROPHONE) != null, on = on)) {
            MicStep.Toggle -> lp.setMicrophoneEnabled(on)
            MicStep.PublishWithoutPrewarm -> {
                val track = lp.getOrCreateDefaultAudioTrack() // the same default track setMicrophoneEnabled would use
                track.enabled = on // a muted / push-to-talk join never sends a single open-mic frame
                lp.publishAudioTrack(track, io.livekit.android.room.participant.AudioTrackPublishOptions(name = null, source = Track.Source.MICROPHONE))
                if (!on) lp.setMicrophoneEnabled(false) // push-to-talk / muted join: published, closed
            }
        }
    }

    /**
     * calls-3 (owner: "own camera stopped working and stays dead after turning it off/on again"). Camera OFF now stops, unpublishes and
     * DISPOSES the track; ON always builds a brand-new capturer + track (it used to be `setCameraEnabled`, which only restarted the
     * SAME capturer — a capturer whose session died, e.g. taken away by the system while the call was in the background, was restarted
     * as-is and stayed dead). Start / run-time failures are no longer swallowed: the capturer's own events are watched, a camera that
     * delivers no frame is rebuilt once, and if that fails too the camera is turned off with the reason on screen and in the reports.
     */
    suspend fun setCamera(on: Boolean, why: String = "user") {
        val lp = room.localParticipant
        cameraWatch?.cancel(); cameraWatch = null
        // calls-4: who turned the camera off / on is in the call report (the owner's reports showed the camera track vanish for 150 s and
        // come back with nothing saying whether the person, the watchdog or the system did it).
        RxVideoDiag.event("camera_state", mapOf("on" to on, "why" to why))
        if (!on) {
            torchOff()
            dropCameraTrack()
            _cameraOn.value = false; cameraPausedInBackground = false
            audio.video = false; audio.updateProximity()
            refresh(); return
        }
        runCatching {
            dropCameraTrack() // never two: a leftover publication (an earlier failure) goes first
            // The first time on, the processor is on the capture path from its first frame (Settings > Picture adjustments apply to
            // what is sent, like desktop); every later time too — each "on" is a fresh track.
            CallOrientation.start(context) // L9: the sent picture follows how the phone is held, even with rotation locked
            val base = CallAudio.cameraOptions(context)
            // Keep the side you flipped to; the very first time, Settings > Camera decides (it used to mirror a back camera).
            val pos = cameraSide ?: base.position ?: CameraPosition.FRONT
            cameraSide = pos; _cameraFront.value = pos == CameraPosition.FRONT
            pictureProcessor.lastFrameAt = 0L; pictureProcessor.startedOk = null; cameraSendingSince = null; capState = "capturing"
            val track = lp.createVideoTrack("camera", base.copy(position = pos), pictureProcessor)
            watchCameraEvents(track)
            track.startCapture()
            // Top layer bitrate from desktop's pixel-count table (2.0 Mbps at 720p, 3.5 at 1080p, 5.5 at 1440p); LiveKit builds the lower simulcast layers.
            val (cw, ch) = CameraQuality.box(CallAudio.cameraTier) ?: (1280 to 720)
            lp.publishVideoTrack(track, io.livekit.android.room.participant.VideoTrackPublishOptions(name = "camera", videoCodec = VideoCodec.VP8.codecName, source = Track.Source.CAMERA,
                videoEncoding = io.livekit.android.room.track.VideoEncoding(CameraQuality.layerBitrate(cw, ch), CameraQuality.FPS)))
            cameraGuard(track)
        }.onFailure {
            chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "camera unavailable", it)
            cameraFailed("start", it.javaClass.simpleName, if (it is SecurityException) "Camera permission is off. Allow it in Settings, then turn the camera on again." else null)
            return
        }
        _cameraOn.value = true
        audio.video = true; audio.updateProximity()
        // A camera service can take the foreground-service CAMERA type only when the service says so: a call that started audio-only
        // ran with MICROPHONE alone, and Android 14+ cuts the camera of such an app the moment it is not on top (PiP, home, lock).
        CallManager.cameraChanged(true)
        watchFirstFrames("start")
        refresh()
    }

    /** The side the camera is on now (null until the first start: Settings > Camera decides). */
    @Volatile private var cameraSide: CameraPosition? = null
    private var cameraWatch: Job? = null
    private var cameraEvents: Pair<io.livekit.android.room.track.video.CameraEventsDispatchHandler, livekit.org.webrtc.CameraVideoCapturer.CameraEventsHandler>? = null
    @Volatile private var cameraRebuilds = 0
    fun resetCameraRetries() { cameraRebuilds = 0 }
    /** calls-3: the last camera failure, for the call stats / report ("start: CameraAccessException"…). */
    @Volatile var cameraProblem: String? = null; private set

    private fun dropCameraTrack() {
        val lp = room.localParticipant
        val pub = lp.getTrackPublication(Track.Source.CAMERA)
        val track = pub?.track as? LocalVideoTrack ?: return
        cameraEvents?.let { (d, h) -> runCatching { d.unregisterHandler(h) } }; cameraEvents = null
        runCatching { track.stopCapture() }
        runCatching { lp.unpublishTrack(track) }
        runCatching { track.dispose() }
        removeThermalGuard()
    }

    /** The capturer's own events (open errors, disconnects, freezes) — WebRTC only logs them; we act on them. */
    private fun watchCameraEvents(track: LocalVideoTrack) {
        val d = (track.capturer as? io.livekit.android.room.track.video.CameraCapturerWithSize)?.cameraEventsDispatchHandler ?: return
        val h = object : livekit.org.webrtc.CameraVideoCapturer.CameraEventsHandler {
            override fun onCameraError(error: String?) { scope.launch { onCameraTrouble("error", error) } }
            override fun onCameraDisconnected() { scope.launch { onCameraTrouble("disconnected", null) } }
            override fun onCameraFreezed(error: String?) { scope.launch { onCameraTrouble("frozen", error) } }
            override fun onCameraOpening(name: String?) {}
            override fun onFirstFrameAvailable() {}
            override fun onCameraClosed() {}
        }
        d.registerHandler(h); cameraEvents = d to h
    }

    /**
     * calls-3 follow-up: the camera watchdog runs for as long as the camera is on (not only after a start). It judges the captured
     * FRAMES (CameraHealth): published + enabled but no frame for 3 s (5 s grace after a start / flip / coming back) = dead, even
     * with no error callback at all — exactly the owner's reports. First time: rebuild the capturer; again: off + the reason shown
     * and reported. 30 s of healthy frames earns the rebuild back (a long call may need it twice, far apart).
     */
    private fun watchFirstFrames(stage: String, ms: Long = CameraHealth.START_GRACE_MS) {
        cameraWatch?.cancel()
        val started = android.os.SystemClock.elapsedRealtime()
        cameraWatch = scope.launch {
            var healthySince = 0L
            while (_cameraOn.value && _phase.value != Phase.Ended) {
                kotlinx.coroutines.delay(1_000)
                if (cameraPausedInBackground) { capState = "paused"; healthySince = 0L; continue }
                val now = android.os.SystemClock.elapsedRealtime()
                devCameraFault(now)
                when (CameraHealth.verdict(now, pictureProcessor.lastFrameAt, started, ms)) {
                    CameraHealth.Verdict.Ok -> {
                        capState = "capturing"
                        if (healthySince == 0L) healthySince = now
                        if (now - healthySince > 30_000 && cameraRebuilds > 0) cameraRebuilds = 0
                    }
                    CameraHealth.Verdict.Starting -> {}
                    CameraHealth.Verdict.Dead -> {
                        capState = "no_frames"
                        val age = if (pictureProcessor.lastFrameAt == 0L) "never" else "${(now - pictureProcessor.lastFrameAt) / 1000}s"
                        // Its own coroutine: the rebuild cancels this watch (setCamera starts a new one).
                        scope.launch { onCameraTrouble("no_frames", "$stage, last frame $age, started=${pictureProcessor.startedOk}") }
                        return@launch
                    }
                }
            }
        }
    }

    /** The capturer as the call report shows it (`capturing` / `no_frames` / `paused` / `restarting` / `failed`). */
    @Volatile private var capState = "capturing"
    fun capturerState(): String? = if (_cameraOn.value) capState else null
    /** True while the capturer delivered a frame in the last 2 s (the local preview watchdog reads it). */
    fun cameraFramesFresh(): Boolean = _cameraOn.value && pictureProcessor.lastFrameAt > 0 && android.os.SystemClock.elapsedRealtime() - pictureProcessor.lastFrameAt < 2_000

    /**
     * DEV builds only — fault injection for the case above: `cl_dev_setting dev.camera_fault_stop=once` stops the capturer UNDERNEATH
     * a published, enabled track 4 s after it started sending (the app is not told), once per call; `=always` does it to every new
     * capturer (so the rebuild fails too and the "couldn't start" path shows).
     */
    private var faultedTrack: Any? = null
    private var faultOnceDone = false
    private fun devCameraFault(now: Long) {
        if (!chat.cipherline.nativeapp.BuildConfig.IS_DEV) return
        val mode = runCatching { chat.cipherline.nativeapp.core.Core.engine.setting("dev.camera_fault_stop") }.getOrNull() ?: return
        if (mode != "once" && mode != "always") return
        if (mode == "once" && faultOnceDone) return
        val track = room.localParticipant.getTrackPublication(Track.Source.CAMERA)?.track as? LocalVideoTrack ?: return
        if (track === faultedTrack || pictureProcessor.lastFrameAt == 0L) return
        if (now - pictureProcessor.lastFrameAt > 1_000) return
        val sending = cameraSendingSince ?: now.also { cameraSendingSince = it }
        if (now - sending < 4_000) return
        faultedTrack = track; faultOnceDone = true; cameraSendingSince = null
        chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "DEV fault: stopping the capturer under a published camera ($mode)")
        runCatching { track.stopCapture() }
    }
    private var cameraSendingSince: Long? = null

    private suspend fun onCameraTrouble(kind: String, detail: String?) {
        if (!_cameraOn.value || _phase.value == Phase.Ended) return
        if (cameraPausedInBackground && kind != "no_frames") return // we stopped it ourselves; it is rebuilt on the way back
        chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "camera trouble: $kind ${detail ?: ""} (rebuilds so far $cameraRebuilds)")
        RxVideoDiag.event("camera_problem", mapOf("kind" to kind, "rebuild" to cameraRebuilds))
        if (cameraRebuilds < 1) {
            cameraRebuilds++
            capState = "restarting"
            CallManager.announce("Your camera stopped — restarting it…")
            setCamera(true, "rebuild") // a fresh capturer
            return
        }
        cameraFailed(kind, detail, if (kind == "no_frames") "Your camera stopped sending pictures and couldn't be restarted. Turn it off and on again, or check that no other app is using it." else null)
    }

    /** The camera could not run: off, the reason on screen, and in the beta report + the call-problem report. */
    private fun cameraFailed(stage: String, detail: String?, copy: String?) {
        cameraProblem = "$stage${detail?.let { ": " + it.take(60) } ?: ""}"
        capState = "failed"
        RxVideoDiag.event("camera_failed", mapOf("stage" to stage))
        CallBeta.cameraFailed(stage, detail)
        CallManager.announce(copy ?: "Your camera couldn't start" + (detail?.let { " ($it)" } ?: "") + ". Try turning it on again, or check that no other app is using it.")
        scope.launch { runCatching { torchOff(); dropCameraTrack() }; _cameraOn.value = false; audio.video = false; audio.updateProximity(); CallManager.cameraChanged(false); refresh() }
    }

    /**
     * Start / stop sending this phone's screen (V7). Needs the MediaProjection consent result and a
     * foreground notification ([ScreenShare.notification]). E2EE: the room key provider wraps every
     * local track, and this refuses outright without a key. [onSystemStop] fires when the person stops
     * it from the system "Stop sharing" chip.
     */
    suspend fun setScreenShare(on: Boolean, consent: android.content.Intent? = null, withAudio: Boolean = false, quality: ShareQuality = ShareQuality.Smooth, onSystemStop: () -> Unit = {}) {
        if (!on) {
            shareAudioJob?.cancel(); shareAudioJob = null
            stopShareAudioConn()
            runCatching { screenAudio?.releaseAudioResources() }; screenAudio = null
            ShareMixing.stop()
            runCatching { (room.localParticipant.getTrackPublication(Track.Source.MICROPHONE)?.track as? LocalAudioTrack)?.setAudioBufferCallback(null) }
            _shareAudioMode.value = ShareAudioMode.Off
            runCatching { room.localParticipant.setScreenShareEnabled(false) }
            setScreenFlag(false); publishMeta(); refresh(); return
        }
        check(hasKey && room.e2eeOptions != null) { "refusing to share the screen without the call key" }
        requireNotNull(consent) { "screen capture permission missing" }
        room.localParticipant.screenShareTrackCaptureDefaults = io.livekit.android.room.track.LocalVideoTrackOptions(
            isScreencast = true,
            captureParams = io.livekit.android.room.track.VideoCaptureParameter(quality.longEdge, quality.shortEdge, quality.fps),
        )
        // share-ramp: the layers are desktop's rule (ShareSend), NOT LiveKit's default 3 fps / half-size "lighter copy" (a viewer's
        // small tile asked the SFU for that one: blocky and frozen until the person enlarged the tile).
        room.localParticipant.screenShareTrackPublishDefaults = ShareSend.publishDefaults(quality)
        room.localParticipant.setScreenShareEnabled(
            true,
            io.livekit.android.room.track.screencapture.ScreenCaptureParams(consent, ScreenShare.NOTIFICATION_ID, ScreenShare.notification(context), onSystemStop),
        )
        setScreenFlag(true)
        // Smooth keeps the frame rate when squeezed, Sharp keeps the resolution (the publish options carry no such field).
        runCatching {
            val t = room.localParticipant.getTrackPublication(Track.Source.SCREEN_SHARE)?.track
            val sender = t?.javaClass?.getMethod("getSender\$livekit_android_sdk_release")?.invoke(t) as? livekit.org.webrtc.RtpSender
            sender?.let { snd -> val p = snd.parameters; p.degradationPreference = quality.degradation; snd.parameters = p }
        }
        if (ShareAudioMode.choose(withAudio, android.os.Build.VERSION.SDK_INT, helperReady = false) != ShareAudioMode.Off) {
            // The share's video is already up. Its audio goes on its own connection when the server issues a helper grant (the viewers'
            // Watch then gates it and your mic mute does not touch it); otherwise it is mixed into the microphone as before.
            // Decided in the background so a server without the route never delays the share.
            shareAudioJob?.cancel()
            shareAudioJob = scope.launch { startShareAudio() }
        }
        refresh()
    }

    private var shareAudioJob: Job? = null

    /** Sharers whose mixed-audio share this phone stopped watching on purpose: not auto-watched again until that share ends. */
    @Volatile private var declinedAutoWatch: Set<String> = emptySet()

    /**
     * Mixed-audio fallback: a sharer whose sound rides its microphone (metadata `share_audio_mixed`) cannot be gated by Watch, so its
     * share is watched automatically instead of showing a click-to-watch button (owner 2026-11-23). Runs on every refresh; idempotent.
     */
    private fun autoWatchMixedShares() {
        val live = mutableSetOf<String>()
        for (p in room.remoteParticipants.values) {
            val id = p.identity?.value ?: continue
            if (ShareAudioHelper.isHelper(id)) continue
            val sharing = p.getTrackPublication(Track.Source.SCREEN_SHARE) != null
            val mixed = CallMeta.parse(p.metadata).shareAudioMixed
            if (sharing && mixed) live += id
            if (ShareAutoWatch.shouldAutoWatch(mixed, sharing, id in _watching.value, id in declinedAutoWatch)) {
                chat.cipherline.nativeapp.core.ClLog.i("CallRoom", "share audio is mixed into the mic: watching ${id.take(8)}'s share automatically")
                watchShare(id)
            }
        }
        declinedAutoWatch = ShareAutoWatch.keepDeclined(declinedAutoWatch, live)
    }

    private fun shareVideoTrack(): Track? = room.localParticipant.getTrackPublication(Track.Source.SCREEN_SHARE)?.track

    private suspend fun startShareAudio() {
        val track = shareVideoTrack() ?: return
        val key = callKey
        val name = room.name
        var helper = false
        if (key != null && !name.isNullOrBlank()) {
            // The server lists our screen share a moment after we publish it: a refusal right away is retried, not believed.
            for (attempt in 0 until 3) {
                if (!_screenOn.value) return
                val conn = ShareAudioConn(context) { onShareAudioLost() }
                shareConn = conn
                val r = conn.start(name, track, key, 0)
                if (r == ShareAudioHelper.StartResult.Up) {
                    helper = true
                    // A key that rotated while start() was in flight reached no key provider yet (setKey is a no-op until it exists): re-apply the latest.
                    callKey?.let { k -> conn.setKey(k, callKeyRing) }
                    break
                }
                if (shareConn === conn) shareConn = null
                if (r == ShareAudioHelper.StartResult.Mixed) break // not supported / refused for good: stay mixed now, ask once
                kotlinx.coroutines.delay(800)
            }
        }
        if (!_screenOn.value) { stopShareAudioConn(); return }
        when (ShareAudioMode.choose(true, android.os.Build.VERSION.SDK_INT, helperReady = helper)) {
            ShareAudioMode.Helper -> { _shareAudioMode.value = ShareAudioMode.Helper; chat.cipherline.nativeapp.core.ClLog.i("CallRoom", "share audio: own connection") }
            ShareAudioMode.Mixed -> runCatching {
                val mic = room.localParticipant.getTrackPublication(Track.Source.MICROPHONE)?.track as? LocalAudioTrack
                if (mic != null) {
                    val cap = io.livekit.android.audio.ScreenAudioCapturer.createFromScreenShareTrack(track) ?: return@runCatching
                    // The playback capture is read on the side and ADDED by the capture post-processor after all voice processing (ShareMixer.kt):
                    // it is NOT the mic buffer callback's mixer any more, which would run it through NS / AGC / the gate / the mic gain first.
                    // DEV ONLY (IS_DEV builds; never in staging / prod): `dev.share_mixed_pre_voice=true` restores the OLD wiring (the capturer is the mic buffer
                    // callback's mixer, i.e. BEFORE the voice processing) so the same APK can measure before / after.
                    val cb = if (chat.cipherline.nativeapp.BuildConfig.IS_DEV && MainSafeSettings.get("dev.share_mixed_pre_voice") == "true") { chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "DEV: share sound mixed into the mic BEFORE voice processing (old wiring)"); cap } else ShareMixing.start(cap)
                    if (cb == null) { runCatching { cap.releaseAudioResources() }; chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "share audio: no native mixer, share goes out without sound"); return@runCatching }
                    mic.setAudioBufferCallback(cb)
                    screenAudio = cap
                    _shareAudioMode.value = ShareAudioMode.Mixed
                    publishMeta() // tell viewers the sound is in the voice stream: they start watching on their own
                }
            }
            ShareAudioMode.Off -> {}
        }
        refresh()
    }

    private fun stopShareAudioConn() { shareConn?.stop(); shareConn = null }

    /** The helper connection dropped while the share is live: one fresh attempt; failing that the share goes on without sound (the call is untouched). */
    private fun onShareAudioLost() {
        if (!_screenOn.value || _shareAudioMode.value != ShareAudioMode.Helper) return
        stopShareAudioConn()
        _shareAudioMode.value = ShareAudioMode.Off
        publishMeta()
        shareAudioJob?.cancel()
        shareAudioJob = scope.launch {
            kotlinx.coroutines.delay(2_000)
            startShareAudio()
            if (_shareAudioMode.value == ShareAudioMode.Off && _screenOn.value) CallManager.announce("Screen sharing sound stopped. Stop and start the share to get it back.")
        }
    }

    /**
     * Desktop "Adjust Quality" on a live share. The capture format is changed in place on the running screen capturer
     * (no new MediaProjection consent) and the sender is capped to the preset's bitrate / frame rate.
     */
    fun adjustShareQuality(widthPx: Int, heightPx: Int, fps: Int, bitrateBps: Int): Boolean {
        val track = room.localParticipant.getTrackPublication(Track.Source.SCREEN_SHARE)?.track as? LocalVideoTrack ?: return false
        val cap = track.capturer as? livekit.org.webrtc.ScreenCapturerAndroid ?: return false
        return runCatching {
            cap.changeCaptureFormat(widthPx, heightPx, fps)
            // The RtpSender is internal to the SDK; best-effort bitrate / fps cap through it.
            val sender = track.javaClass.getMethod("getSender\$livekit_android_sdk_release").invoke(track) as? livekit.org.webrtc.RtpSender
            sender?.let { snd ->
                val p = snd.parameters
                p.encodings.forEach { e -> e.maxBitrateBps = bitrateBps; e.maxFramerate = fps }
                snd.parameters = p
            }
            true
        }.getOrElse { chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "adjustShareQuality failed", it); false }
    }

    /**
     * Camera quality guard (owner 2026-11-16, 1440p): keep the sender on desktop's `balanced` degradation preference (WebRTC lowers
     * resolution OR frame rate when the encoder is CPU-bound or the uplink is poor, and raises it again), and on top of that step the
     * CAPTURE down one tier when the phone reports thermal status SEVERE or worse, back up after a cool 60 s.
     */
    private var thermalListener: Any? = null
    private fun cameraGuard(track: LocalVideoTrack) {
        runCatching {
            val sender = track.javaClass.getMethod("getSender\$livekit_android_sdk_release").invoke(track) as? livekit.org.webrtc.RtpSender
            sender?.let { s -> val p = s.parameters; p.degradationPreference = livekit.org.webrtc.RtpParameters.DegradationPreference.BALANCED; s.parameters = p }
        }
        if (android.os.Build.VERSION.SDK_INT < 29) return
        val pm = context.getSystemService(Context.POWER_SERVICE) as android.os.PowerManager
        var steppedFrom: String? = null
        var coolSince = 0L
        val l = android.os.PowerManager.OnThermalStatusChangedListener { status ->
            val cap = track.capturer as? livekit.org.webrtc.CameraVideoCapturer ?: return@OnThermalStatusChangedListener
            val now = CallAudio.cameraTier
            if (status >= android.os.PowerManager.THERMAL_STATUS_SEVERE) {
                val next = CameraQuality.stepDown(now) ?: return@OnThermalStatusChangedListener
                (CameraQuality.box(next))?.let { (w, h) -> runCatching { cap.changeCaptureFormat(w, h, CameraQuality.FPS) }; if (steppedFrom == null) steppedFrom = now; CallAudio.cameraTier = next; chat.cipherline.nativeapp.core.ClLog.i("CallRoom", "thermal $status: camera $now -> $next") }
            } else if (status <= android.os.PowerManager.THERMAL_STATUS_LIGHT && steppedFrom != null) {
                if (coolSince == 0L) coolSince = System.currentTimeMillis()
                if (System.currentTimeMillis() - coolSince > 60_000) {
                    CameraQuality.box(steppedFrom!!)?.let { (w, h) -> runCatching { cap.changeCaptureFormat(w, h, CameraQuality.FPS) }; CallAudio.cameraTier = steppedFrom!!; chat.cipherline.nativeapp.core.ClLog.i("CallRoom", "cooled: camera back to $steppedFrom") }
                    steppedFrom = null; coolSince = 0L
                }
            } else coolSince = 0L
        }
        removeThermalGuard()
        pm.addThermalStatusListener(l); thermalListener = l
    }

    private fun removeThermalGuard() {
        if (android.os.Build.VERSION.SDK_INT < 29) return
        (thermalListener as? android.os.PowerManager.OnThermalStatusChangedListener)?.let { runCatching { (context.getSystemService(Context.POWER_SERVICE) as android.os.PowerManager).removeThermalStatusListener(it) } }
        thermalListener = null
    }

    /** In-call camera quality (calls-ux-2): re-read the tier and change the running capture in place. */
    fun applyCameraQuality(ctx: Context) {
        CallAudio.cameraOptions(ctx) // recomputes CallAudio.cameraTier from the saved pick + this camera's abilities
        val track = room.localParticipant.getTrackPublication(Track.Source.CAMERA)?.track as? LocalVideoTrack ?: return
        val cap = track.capturer as? livekit.org.webrtc.CameraVideoCapturer ?: return
        CameraQuality.box(CallAudio.cameraTier)?.let { (w, h) -> runCatching { cap.changeCaptureFormat(w, h, CameraQuality.FPS) } }
    }

    fun flipCamera() {
        val track = room.localParticipant.getTrackPublication(Track.Source.CAMERA)?.track as? LocalVideoTrack ?: return
        val next = if (_cameraFront.value) CameraPosition.BACK else CameraPosition.FRONT
        torchOff() // owner calls-3 #8: the torch goes off when the camera flips (it belongs to the back camera)
        runCatching { track.switchCamera(position = next) }.onFailure { chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "flip failed", it); RxVideoDiag.event("camera_problem", mapOf("kind" to "flip")) }
        _cameraFront.value = next == CameraPosition.FRONT
        cameraSide = next
        watchFirstFrames("flip")
        refresh()
    }

    // ── calls-3 (owner #8): the torch of the BACK camera, while it is the one sending ───────────────────────────────────────
    private val _torch = MutableStateFlow(false)
    val torchOn: StateFlow<Boolean> = _torch
    /** True when the camera sending now is the back one AND it has a flash unit. */
    fun torchAvailable(): Boolean {
        if (_cameraFront.value || !_cameraOn.value) return false
        val track = room.localParticipant.getTrackPublication(Track.Source.CAMERA)?.track as? LocalVideoTrack ?: return false
        return CameraTorch.available(context, track)
    }
    fun setTorch(on: Boolean): Boolean {
        val track = room.localParticipant.getTrackPublication(Track.Source.CAMERA)?.track as? LocalVideoTrack ?: return false
        if (on && _cameraFront.value) return false
        val ok = CameraTorch.set(track, on)
        _torch.value = on && ok
        return ok
    }
    private fun torchOff() { if (_torch.value) { (room.localParticipant.getTrackPublication(Track.Source.CAMERA)?.track as? LocalVideoTrack)?.let { CameraTorch.set(it, false) }; _torch.value = false } }

    private val pictureProcessor = PictureProcessor { CallOrientation.fixNow(_cameraFront.value) }
    private val _cameraFront = MutableStateFlow(true)
    /** Which camera publishes: self-view is mirrored for the FRONT camera only (like every phone). */
    val cameraFront: StateFlow<Boolean> = _cameraFront

    /** False when the room is already over (its EGL context released): seen live, a tile composed in the last frame after the
     *  call was taken over by another device crashed the app with "Invalid sharedContext". */
    fun initRenderer(view: TextureViewRenderer): Boolean {
        if (_phase.value == Phase.Ended) return false
        return runCatching { room.initVideoRenderer(view) }.onFailure { chat.cipherline.nativeapp.core.ClLog.w("CallRoom", "renderer init failed", it) }.isSuccess
    }

    private val _speaker = MutableStateFlow(false)
    /** True while audio plays from the loudspeaker (vs earpiece / headset). */
    val speaker: StateFlow<Boolean> = _speaker

    /** Loudspeaker on/off. Off picks a headset or Bluetooth device when one is there, else the earpiece. */
    fun setSpeaker(on: Boolean) {
        val h = room.audioHandler as? AudioSwitchHandler ?: return
        val devices = h.availableAudioDevices
        val pick = if (on) devices.firstOrNull { it is AudioDevice.Speakerphone }
        else devices.firstOrNull { it is AudioDevice.BluetoothHeadset || it is AudioDevice.WiredHeadset }
            ?: devices.firstOrNull { it is AudioDevice.Earpiece }
        pick?.let { audio.select(it) }
    }

    fun leave() {
        // Not `phase == Ended`: a room LiveKit ended itself (DUPLICATE_IDENTITY, a lost connection) is Ended too, and still holds
        // the microphone, the audio route and its scope until this runs.
        if (!released.compareAndSet(false, true)) return
        _phase.value = Phase.Ended
        shareAudioJob?.cancel(); stopShareAudioConn()
        if (_screenOn.value) { setScreenFlag(false); runCatching { screenAudio?.releaseAudioResources() }; ShareMixing.stop() }
        health?.cancel(); AudioHealth.stop()
        CallOrientation.stop()
        if (screenReceiverOn) { runCatching { context.applicationContext.unregisterReceiver(screenReceiver) }; screenReceiverOn = false }
        if (android.os.Build.VERSION.SDK_INT >= 29) (thermalListener as? android.os.PowerManager.OnThermalStatusChangedListener)?.let { runCatching { (context.getSystemService(Context.POWER_SERVICE) as android.os.PowerManager).removeThermalStatusListener(it) } }
        SpeakingFast.listener = null; fastWatchdog?.cancel(); SpeakingFast.clear()
        audio.release()
        runCatching { room.disconnect() }
        events?.cancel()
        runCatching { room.release() }
        scope.cancel()
    }

    private fun onEvent(e: RoomEvent) {
        when (e) {
            is RoomEvent.Reconnecting -> { RxVideoDiag.event("reconnecting"); _phase.value = Phase.Reconnecting }
            is RoomEvent.Reconnected -> { RxVideoDiag.event("reconnected"); rxWatches.values.forEach { it.reset() }; _phase.value = Phase.Connected; cuesReadyAt = System.currentTimeMillis() + 3_000 }
            is RoomEvent.Disconnected -> { disconnectReason = e.reason.name; _phase.value = Phase.Ended }
            is RoomEvent.DataReceived -> dataEvents.tryEmit(e)
            is RoomEvent.TrackE2EEStateEvent -> e.participant.identity?.value?.let {
                val prevState = e2ee.getOrPut(it) { mutableMapOf() }.put(e.publication.sid, e.state)
                if (prevState != e.state) RxVideoDiag.event("e2ee_state", mapOf("p" to RxVideoDiag.person(it), "k" to trackWord(e.publication.source, e.publication.kind), "s" to e.state.name.lowercase()))
            }
            // A rejoin starts over: never carry an old "encrypted" into a new session.
            is RoomEvent.ParticipantDisconnected -> e.participant.identity?.value?.let { e2ee.remove(it); pendingSince.remove(it) }
            // Our own blob changed (the API wrote a moderator flag, or the avatar / deafen echo landed): re-assert our keys.
            is RoomEvent.ParticipantMetadataChanged -> if (e.participant === room.localParticipant) publishMeta()
            is RoomEvent.TrackSubscribed -> {
                // Screen shares are opt-in to VIEW (desktop ScreenShareGate): LiveKit auto-subscribes, so drop an unwatched one at once.
                val sid = e.participant.identity?.value?.let { ShareAudioHelper.accountId(it) }
                if (e.publication.source in shareSources && sid != null && sid !in _watching.value) {
                    (e.publication as? io.livekit.android.room.track.RemoteTrackPublication)?.let { runCatching { it.setSubscribed(false) } }
                }
                audio.applyVolumes()
                if (e.publication.source in shareSources) (e.track as? VideoTrack)?.let { ShareTracks.mark(it) }
                if (e.track is VideoTrack) e.participant.identity?.value?.let { RxVideoDiag.event("rx_subscribed", mapOf("p" to RxVideoDiag.person(it), "k" to trackWord(e.publication.source, e.publication.kind))) }
                // A new camera / share gets the layout's decision at once (off screen = off, thumbnail = low layer).
                // calls-ux-2 (B1): NOT switched off while the layout has not seen it yet. Before, the plan of a moment ago (which did
                // not know this camera) said Off, the SFU got "disabled" for a brand-new subscription, dynacast paused the publisher's
                // layers, and the "enabled" that followed ~0.7 s later (once the tile existed) did not bring frames back: seen live,
                // a sharer's camera turned on mid-call stayed an avatar for ~13 s until the third first-frame nudge.
                if (e.track is VideoTrack) {
                    val sid = e.publication.sid
                    applied.remove(sid); forceSend += sid
                    freshUntil[sid] = System.currentTimeMillis() + FRESH_MS
                    applyVideoEnabled()
                    scope.launch { kotlinx.coroutines.delay(FRESH_MS + 100); freshUntil.remove(sid); applyVideoEnabled() }
                }
            }
            else -> {}
        }
        refresh()
    }

    private fun tile(p: Participant, local: Boolean): Tile {
        // A screen share wins the tile over the camera (phones only watch shares).
        val share = p.getTrackPublication(Track.Source.SCREEN_SHARE)
        val cam = p.getTrackPublication(Track.Source.CAMERA)
        val id = p.identity?.value ?: ""
        val hidden = !local && id in _hiddenVideo.value
        val watched = id in _watching.value
        val shareTrack = if (!local && watched && share?.muted == false) share.track as? VideoTrack else null
        val camTrack = if (cam?.muted == false) cam.track as? VideoTrack else null
        val video = if (hidden) null else shareTrack ?: camTrack
        val states = e2ee[id]?.values.orEmpty()
        val ok = states.any { it == E2EEState.OK || it == E2EEState.KEY_RATCHETED }
        val st = states.firstOrNull { it == E2EEState.DECRYPTION_FAILED || it == E2EEState.MISSING_KEY || it == E2EEState.INTERNAL_ERROR || it == E2EEState.ENCRYPTION_FAILED }
        // The cryptor never reports failure with failureTolerance -1 (kept for rotation races), so a
        // remote whose media has been arriving for STALL_MS without one decrypted frame is shown as
        // failed (negative control, live: a wrong-key peer's frames are dropped, never played).
        // A muted mic / camera sends no frames, so it can never prove its key: only unmuted media
        // counts (else a silent person in a big call was flagged "Not everyone is encrypted").
        // Only AUDIO proves a key: a camera can be subscribed and unmuted yet send nothing here
        // (off-page, adaptive stream / dynacast pause, the first seconds after a reconnect) — seen
        // live: after a network drop a muted person on camera was flagged "Can't decrypt" while
        // their video was simply not flowing yet. A wrong-key peer talking is still caught.
        val receiving = !local && p.trackPublications.values.any { it.track != null && !it.muted && it.track is io.livekit.android.room.track.AudioTrack }
        if (ok || !receiving) pendingSince.remove(id) else pendingSince.putIfAbsent(id, System.currentTimeMillis())
        val stalled = pendingSince[id]?.let { System.currentTimeMillis() - it > STALL_MS } == true
        val failed = stalled || st == E2EEState.DECRYPTION_FAILED || st == E2EEState.MISSING_KEY || st == E2EEState.INTERNAL_ERROR || st == E2EEState.ENCRYPTION_FAILED
        val meta = CallMeta.parse(p.metadata)
        val viewerIds = if (id.isEmpty()) emptyList() else room.remoteParticipants.values.mapNotNull { r ->
            val rid = r.identity?.value
            if (rid != null && rid != id && id in CallMeta.parse(r.metadata).watching) rid else null
        }.let { v -> if (!local && id in _watching.value) v + (room.localParticipant.identity?.value ?: "") else v }.filter { it.isNotEmpty() }.sorted()
        return Tile(
            identity = id,
            name = p.name ?: p.identity?.value ?: "",
            isLocal = local,
            speaking = fastSpeaking(id, local, p.isSpeaking),
            micMuted = !p.isMicrophoneEnabled,
            video = video,
            encrypted = ok,
            e2ee = if (local) E2ee.Ok else if (ok) E2ee.Ok else if (failed) E2ee.Failed else if (!receiving) E2ee.None else E2ee.Pending,
            quality = when (p.connectionQuality) {
                ConnectionQuality.EXCELLENT -> Quality.Excellent
                ConnectionQuality.GOOD -> Quality.Good
                ConnectionQuality.POOR -> Quality.Poor
                ConnectionQuality.LOST -> Quality.Lost
                else -> Quality.Unknown
            },
            isShare = video != null && video === shareTrack,
            videoHidden = hidden && (shareTrack != null || camTrack != null),
            hasCamera = camTrack != null || shareTrack != null,
            lastSpokeAt = p.lastSpokeAt ?: 0L,
            mirror = local && video != null && video !== shareTrack && _cameraFront.value,
            deafened = if (local) deaf else meta.deafened,
            serverMutedAudio = meta.serverMutedAudio,
            serverMutedVideo = meta.serverMutedVideo,
            serverMutedScreenShare = meta.serverMutedScreenShare,
            serverDeafened = meta.serverDeafened,
            canRenderAnnotations = if (local) false else meta.canRenderAnnotations,
            shareGate = !local && share != null && !watched,
            viewers = viewerIds,
            viewerNames = viewerIds.map { v -> if (v == room.localParticipant.identity?.value) "You" else room.remoteParticipants.values.firstOrNull { it.identity?.value == v }?.name ?: "Unknown" },
            sharing = if (local) _screenOn.value else share != null,
            fill = _fill.value[id],
            videoAspect = (if (video != null && video === shareTrack) share else cam)?.dimensions?.let { d -> if (d.width > 0 && d.height > 0) d.width.toFloat() / d.height else null },
            camera = if (hidden) null else camTrack,
            screen = if (hidden) null else shareTrack,
        )
    }

    // ── speaking-fast: the ring follows the audio (SpeakingFast), the SFU's smoothed flag is only the fallback ──────────────────
    private val fastPosted = java.util.concurrent.atomic.AtomicBoolean(false)
    private val mainHandler = android.os.Handler(android.os.Looper.getMainLooper())
    private var fastWatchdog: kotlinx.coroutines.Job? = null
    private val lastSfu = HashMap<String, Boolean>()

    /** The speaking verdict for one person: their audio when it is being read, else LiveKit's flag [sfu]. */
    private fun fastSpeaking(id: String, local: Boolean, sfu: Boolean): Boolean {
        if (lastSfu[id] != sfu) { lastSfu[id] = sfu; chat.cipherline.nativeapp.core.ClLog.d("SpeakFast", "sfu ${if (local) "local" else id.take(4)} ${if (sfu) "on" else "off"}") }
        return SpeakingFast.effective(if (local) SpeakingFast.LOCAL else id, sfu)
    }

    /** Audio thread: somebody's state changed. Coalesced to one main-thread pass. */
    private fun onFastSpeaking() { if (fastPosted.compareAndSet(false, true)) mainHandler.post { fastPosted.set(false); applyFastSpeaking() } }

    /** Main thread: copy the current verdicts onto the existing tiles (no full rebuild, so it costs one small list copy per transition). */
    private fun applyFastSpeaking() {
        if (_phase.value == Phase.Ended) return
        var changed = false
        val next = _tiles.value.map { t ->
            val sfu = if (t.isLocal) room.localParticipant.isSpeaking else room.remoteParticipants.values.firstOrNull { it.identity?.value == t.identity }?.isSpeaking ?: false
            val s = SpeakingFast.effective(if (t.isLocal) SpeakingFast.LOCAL else t.identity, sfu)
            if (s != t.speaking) { changed = true; chat.cipherline.nativeapp.core.ClLog.d("SpeakFast", "fast ${if (t.isLocal) "local" else t.identity.take(4)} ${if (s) "on" else "off"}"); t.copy(speaking = s) } else t
        }
        if (changed) _tiles.value = next
        // Audio that stopped arriving (muted / paused track) sends no windows to release the ring: watch only while somebody is lit.
        if (SpeakingFast.anySpeaking() && fastWatchdog?.isActive != true) {
            fastWatchdog = scope.launch { while (SpeakingFast.anySpeaking()) { kotlinx.coroutines.delay(50); if (SpeakingFast.pollAll()) applyFastSpeaking() } }
        }
    }

    private val _fill = MutableStateFlow<Map<String, Boolean>>(emptyMap())
    /** Desktop FillRow, per tile: Fill crops the picture to the tile; Fit shows all of it. */
    fun setFill(identity: String, fill: Boolean?) { _fill.value = if (fill == null) _fill.value - identity else _fill.value + (identity to fill); refresh() }

    private val _hiddenVideo = MutableStateFlow<Set<String>>(emptySet())
    private val pendingSince = mutableMapOf<String, Long>()
    private val STALL_MS = 8_000L
    private val GRACE_MS = 20_000L
    companion object {
        const val FAULT_HOST = "10.255.255.1"
        /** Same numbers as the app connection (core conn_judge GRACE_MS / MIN_SHOW_MS). */
        const val RECONNECT_GRACE_MS = 4_500L
        const val RECONNECT_MIN_SHOW_MS = 3_000L
    }

    /** Desktop "Hide Video": stop receiving this person's camera / share here only (they are not
     *  told; nothing is sent). The publication is disabled so the bandwidth is saved too. */
    fun setVideoHidden(identity: String, hidden: Boolean) {
        _hiddenVideo.value = if (hidden) _hiddenVideo.value + identity else _hiddenVideo.value - identity
        applyVideoEnabled()
        refresh()
    }

    /** null = every video visible (small calls). Else only these identities receive video. */
    @Volatile private var visibleVideo: Set<String>? = null
    /** call-layouts: per item key ("<identity>|Camera" / "<identity>|Share") what to receive; null = no plan yet (everything low). */
    @Volatile private var videoPlan: Map<String, StageLayout.Quality>? = null
    /** The app is not visible (home, screen off): no video at all except the PiP item. */
    @Volatile private var background = false

    /** The layout's decision of what each tile receives (StageLayout.quality). Anything not in the map is switched off on the SFU. */
    fun setVideoPlan(plan: Map<String, StageLayout.Quality>?) {
        pageGrace?.cancel(); pageGrace = null
        if (plan == videoPlan && visibleVideo == null) return
        videoPlan = plan; visibleVideo = null
        applyVideoEnabled()
    }

    /**
     * calls-ux-2 (B2): leaving the call page (minimised to the pill, another page). Before, everything was switched off at once, so
     * coming back waited for the SFU to resume a paused dynacast layer + a keyframe, AND for new renderers (measured in
     * docs/handoff/calls-ux-2.md). Now what was on screen keeps flowing at the LOW layer for [GRACE_MS]; coming back inside that
     * window only steps the layer up, and the new renderer's first frame is the next decoded one. After the grace: off, as before.
     */
    fun leavePage() {
        if (devFlag("dev.call_no_grace")) { setVideoPlan(emptyMap()); return }
        val kept = (videoPlan ?: emptyMap()).filterValues { it != StageLayout.Quality.Off }.mapValues { StageLayout.Quality.Low }
        videoPlan = kept; visibleVideo = null
        applyVideoEnabled()
        pageGrace?.cancel()
        pageGrace = scope.launch { kotlinx.coroutines.delay(GRACE_MS); pageGrace = null; videoPlan = emptyMap(); applyVideoEnabled() }
    }
    @Volatile private var pageGrace: kotlinx.coroutines.Job? = null
    /** Same grace for the app going to the background (home / recents; never for screen off, nobody can see it). */
    @Volatile private var bgGraceUntil = 0L
    private fun devFlag(key: String) = chat.cipherline.nativeapp.BuildConfig.IS_DEV && runCatching { chat.cipherline.nativeapp.core.Core.engine.setting(key) }.getOrNull() == "true" // direct read: MainSafeSettings answers null on a main-thread cache miss

    /** Shares whose decoder cannot keep up with the full layer (share-rx lane's backlog verdict): capped at the low layer. */
    private val shareLow = java.util.Collections.synchronizedSet(HashSet<String>())
    /** Hook for the share-rx lane (ShareTracks.preferLow): ask for this person's lighter share layer from now on. */
    fun setShareLow(identity: String, on: Boolean) { if (if (on) shareLow.add(identity) else shareLow.remove(identity)) applyVideoEnabled() }

    /** App hidden / screen off (not PiP): stop every remote video; audio keeps playing. */
    fun setBackground(on: Boolean) {
        if (on == background) return
        background = on
        if (on && !devFlag("dev.call_no_grace")) {
            bgGraceUntil = System.currentTimeMillis() + GRACE_MS
            scope.launch { kotlinx.coroutines.delay(GRACE_MS + 50); if (background) applyVideoEnabled() }
        }
        applyVideoEnabled()
        pauseCameraForBackground(on)
    }

    /**
     * call-pip: the system takes the camera away from an app in the background (seen live after closing the PiP window: Camera2
     * disconnected, and coming back left your picture black for good — the capturer never restarted). Pause it ourselves (the
     * publication is muted, so nobody watches a frozen frame) and start it again when you are back.
     */
    @Volatile private var cameraPausedInBackground = false
    private fun pauseCameraForBackground(bg: Boolean) {
        val pub = room.localParticipant.getTrackPublication(Track.Source.CAMERA) as? io.livekit.android.room.track.LocalTrackPublication ?: return
        val track = pub.track as? LocalVideoTrack ?: return
        if (bg && _cameraOn.value && !cameraPausedInBackground) {
            cameraPausedInBackground = true
            torchOff()
            runCatching { pub.muted = true; track.stopCapture() }
            RxVideoDiag.event("camera_state", mapOf("on" to false, "why" to "background"))
            chat.cipherline.nativeapp.core.ClLog.i("CallRoom", "background: camera paused")
        } else if (!bg && cameraPausedInBackground) {
            cameraPausedInBackground = false
            // calls-4: the two steps are separate. One runCatching around both left the publication MUTED for good when the capturer
            // refused to start (another app holds the camera): peers saw "muted", our button said "on". Unmute always; a capturer that
            // would not start is rebuilt by the watchdog below (first miss) or turns the camera off honestly (second).
            val started = runCatching { track.startCapture() }.isSuccess
            runCatching { pub.muted = false }
            RxVideoDiag.event("camera_state", mapOf("on" to true, "why" to if (started) "foreground" else "foreground_start_failed"))
            chat.cipherline.nativeapp.core.ClLog.i("CallRoom", "foreground: camera resumed (capturer started=$started)")
            watchFirstFrames("resume") // calls-3: a capturer the system killed meanwhile restarts dead — rebuild it
            if (!started) scope.launch { onCameraTrouble("resume_failed", null) }
            refresh()
        }
    }

    /** Screen off (even with the call in PiP): no remote video at all — nobody can see it. Audio continues. */
    @Volatile private var screenOff = false
    private val screenReceiver = object : android.content.BroadcastReceiver() {
        override fun onReceive(c: Context, i: android.content.Intent) {
            val off = i.action == android.content.Intent.ACTION_SCREEN_OFF
            if (off != screenOff) { screenOff = off; chat.cipherline.nativeapp.core.ClLog.i("CallRoom", "screen ${if (off) "off: video paused" else "on"}"); applyVideoEnabled() }
        }
    }
    private var screenReceiverOn = false

    /** Settings > Incoming video quality (desktop wording in SettingsScreen): see StageLayout.incomingMode. */
    private fun cap(q: StageLayout.Quality): StageLayout.Quality = StageLayout.incomingMode(q, CallAudio.incomingVideoMode())

    private val forceSend = java.util.Collections.synchronizedSet(HashSet<String>())
    /** B1: track sid -> until when a just-subscribed video is not switched off for being missing from a stale plan. */
    private val freshUntil = java.util.concurrent.ConcurrentHashMap<String, Long>()
    private val FRESH_MS = 6_000L
    /** Last applied state per publication sid, so a re-apply sends nothing when nothing changed (no signalling per frame / tick). */
    private val applied = HashMap<String, StageLayout.Quality>()

    /**
     * Large calls: only the tiles on screen receive video. Off-screen cameras / shares are
     * disabled on the SFU (no forwarding, no decode) and come back when their tile scrolls / pages
     * in. Adaptive stream already sizes the visible ones to their views (RoomOptions).
     */
    fun setVisibleVideo(ids: Set<String>?) {
        if (ids == visibleVideo && videoPlan == null) return
        visibleVideo = ids; videoPlan = null
        applyVideoEnabled()
    }

    /** call-layouts: the stage's main item key ("<id>|Camera" / "<id>|Share") — what PiP shows. */
    val stageMain = MutableStateFlow<String?>(null)

    /** The person the PiP window shows: receives video even when their tile is off-page. */
    @Volatile private var pipVideo: String? = null
    fun setPipVideo(id: String?) { if (id == pipVideo) return; pipVideo = id; applyVideoEnabled() }

    // ── calls-4: which layer of a watched share to ask for ───────────────────────────────────────────────────────────────────
    /** Per share track sid: the picture's short side in device pixels as its tile shows it (null = not measured: the full layer). */
    private val shareNeed = java.util.concurrent.ConcurrentHashMap<String, Int>()
    /** The layer index (0 = the sharer's lighter copy) last asked for, per share track sid — the hysteresis memory. */
    private val shareIdx = java.util.concurrent.ConcurrentHashMap<String, Int>()
    /** Shares whose lighter copy delivered nothing (the sharer switched it off): the full layer for the rest of the share (desktop ShareLossFallback). */
    private val shareFull = java.util.Collections.synchronizedSet(HashSet<String>())
    /** When the lighter copy was asked for and the bytes it delivered stopped: per share track sid. */
    private val shareLowQuietSince = java.util.concurrent.ConcurrentHashMap<String, Long>()

    /** The simulcast layers the sharer advertised for [pub], ascending: (quality, width, height). Empty = unknown / a single layer. */
    private fun shareLayers(pub: io.livekit.android.room.track.RemoteTrackPublication): List<Triple<io.livekit.android.room.track.VideoQuality, Int, Int>> = runCatching {
        // TrackInfo is a protobuf-lite class that is not on the app's compile classpath: read it by reflection (as the sender is, below).
        val info = pub.javaClass.getMethod("getTrackInfo\$livekit_android_sdk_release").invoke(pub) ?: return@runCatching emptyList()
        (info.javaClass.getMethod("getLayersList").invoke(info) as List<*>).mapNotNull { l ->
            l ?: return@mapNotNull null
            val c = l.javaClass
            val q = when ((c.getMethod("getQuality").invoke(l) as Enum<*>).name) {
                "LOW" -> io.livekit.android.room.track.VideoQuality.LOW
                "MEDIUM" -> io.livekit.android.room.track.VideoQuality.MEDIUM
                "HIGH" -> io.livekit.android.room.track.VideoQuality.HIGH
                else -> return@mapNotNull null
            }
            Triple(q, c.getMethod("getWidth").invoke(l) as Int, c.getMethod("getHeight").invoke(l) as Int)
        }.sortedBy { it.second.toLong() * it.third }
    }.getOrDefault(emptyList())

    /**
     * What [want] means for a share: (the Quality to remember as applied, the exact SFU layer to ask for), or null = leave it to the
     * plain mapping (a single-layer share, or the layers are unknown). Low = the lighter copy; High = the full layer; Medium = the layer
     * that fits the picture as shown ([ShareLayerPick], desktop's rule). A share whose lighter copy went quiet stays on the full layer.
     */
    private fun chooseShareLayer(pub: io.livekit.android.room.track.RemoteTrackPublication, want: StageLayout.Quality): Pair<StageLayout.Quality, io.livekit.android.room.track.VideoQuality>? {
        val layers = shareLayers(pub)
        if (layers.size < 2) return null
        val top = layers.lastIndex
        val idx = when {
            pub.sid in shareFull -> top
            want == StageLayout.Quality.High -> top
            want == StageLayout.Quality.Low -> 0
            else -> ShareLayerPick.pick(layers.map { minOf(it.second, it.third) }, shareNeed[pub.sid], fullscreen = false, current = shareIdx[pub.sid], dataSaver = CallAudio.incomingVideoMode() == "datasaver")
        }
        shareIdx[pub.sid] = idx
        val q = when (idx) { 0 -> StageLayout.Quality.Low; top -> StageLayout.Quality.High; else -> StageLayout.Quality.Medium }
        return q to layers[idx].first
    }

    /** Shares whose lighter copy has delivered something since it was asked for (so a later silence is a still screen / a stopped copy, not "never encoded"). */
    private val shareLowDelivered = java.util.Collections.synchronizedSet(HashSet<String>())
    /** share track sid -> until when the full layer is forced after the lighter copy went quiet (Long.MAX_VALUE = for the rest of the share). */
    private val shareFullUntil = java.util.concurrent.ConcurrentHashMap<String, Long>()

    /**
     * Desktop ShareLossFallback's "no lower layer" rule, for the phone's own request: while the lighter copy is what this phone asked for
     * and NO bytes arrive for [LOW_QUIET_MS], the sharer is not encoding it (it can be switched off, and then the SFU forwards nothing — a
     * frozen picture). Ask for the full layer instead: for good when the copy never delivered, for [LOW_RETRY_MS] when it had (a still
     * screen, or the copy stopped) and then try the lighter one again.
     */
    private fun shareLowTick(sid: String, id: String, kbps: Int?, now: Long = System.currentTimeMillis()) {
        shareFullUntil[sid]?.let { until -> if (until != Long.MAX_VALUE && now >= until) { shareFullUntil.remove(sid); shareFull.remove(sid); shareLowQuietSince.remove(sid); applied.remove(sid); applyVideoEnabled() } }
        if (applied[sid] != StageLayout.Quality.Low || sid in shareFull || id in shareLow || kbps == null) { shareLowQuietSince.remove(sid); return }
        if (kbps > 20) { shareLowDelivered += sid; shareLowQuietSince.remove(sid); return }
        val since = shareLowQuietSince.getOrPut(sid) { now }
        if (now - since < LOW_QUIET_MS) return
        val delivered = sid in shareLowDelivered
        shareLowQuietSince.remove(sid)
        shareFull += sid; shareFullUntil[sid] = if (delivered) now + LOW_RETRY_MS else Long.MAX_VALUE
        applied.remove(sid)
        RxVideoDiag.event("rx_full_layer", mapOf("p" to RxVideoDiag.person(id), "k" to "share", "delivered" to delivered))
        applyVideoEnabled()
    }
    private val LOW_QUIET_MS = 4_000L
    private val LOW_RETRY_MS = 60_000L

    /** A share tile's size on screen (px): re-pick the layer when the picture it shows changed enough to matter. */
    fun reportShareSize(trackSid: String?, viewW: Int, viewH: Int) {
        if (trackSid == null) return
        val aspect = room.remoteParticipants.values.firstNotNullOfOrNull { p -> (p.getTrackPublication(Track.Source.SCREEN_SHARE))?.takeIf { it.sid == trackSid }?.dimensions?.let { d -> if (d.height > 0) d.width.toFloat() / d.height else null } }
        val need = ShareLayerPick.need(viewW, viewH, aspect) ?: return
        val before = shareNeed.put(trackSid, need)
        if (before == null || (before - need).let { it > 24 || it < -24 }) applyVideoEnabled()
    }

    private fun applyVideoEnabled() {
        val vis = visibleVideo
        val plan = videoPlan
        for (p in room.remoteParticipants.values) {
            val id = p.identity?.value ?: continue
            for (src in listOf(Track.Source.CAMERA, Track.Source.SCREEN_SHARE)) {
                val pub = p.getTrackPublication(src) as? io.livekit.android.room.track.RemoteTrackPublication ?: continue
                val key = StageLayout.key(id, if (src == Track.Source.CAMERA) StageLayout.Kind.Camera else StageLayout.Kind.Share)
                val pip = pipVideo == id && (src == Track.Source.SCREEN_SHARE || p.getTrackPublication(Track.Source.SCREEN_SHARE)?.subscribed != true)
                val planned = when {
                    plan != null -> plan[key] ?: StageLayout.Quality.Off
                    vis == null || id in vis -> StageLayout.Quality.Low
                    else -> StageLayout.Quality.Off
                }
                var want = when {
                    id in _hiddenVideo.value -> StageLayout.Quality.Off
                    screenOff -> StageLayout.Quality.Off
                    background -> if (pip) StageLayout.Quality.Low
                        else if (System.currentTimeMillis() < bgGraceUntil && planned != StageLayout.Quality.Off) StageLayout.Quality.Low
                        else StageLayout.Quality.Off
                    else -> planned
                }
                if (pip && want == StageLayout.Quality.Off && !screenOff) want = StageLayout.Quality.Low
                // B1: a fresh subscription the plan has not caught up with yet keeps the SDK's default (on) until the plan names it.
                if (holdFreshSubscription(want, plan != null && key !in plan, id in _hiddenVideo.value || screenOff || background, freshUntil[pub.sid], System.currentTimeMillis())) continue
                want = cap(want)
                if (src == Track.Source.SCREEN_SHARE && id in shareLow && want.ordinal > StageLayout.Quality.Low.ordinal) want = StageLayout.Quality.Low
                // calls-4: a share on the stage asks for the layer that FITS the picture as shown (ShareLayerPick), not always the full one.
                var shareQ: io.livekit.android.room.track.VideoQuality? = null
                if (src == Track.Source.SCREEN_SHARE && want != StageLayout.Quality.Off) {
                    val c = chooseShareLayer(pub, want)
                    if (c != null) { want = c.first; shareQ = c.second }
                }
                if (applied[pub.sid] == want) continue
                applied[pub.sid] = want
                runCatching {
                    // A (re)subscribed track: the SDK keeps the quality it last sent and skips an equal one, while the SFU starts the
                    // new subscription on its default (high) layer — seen live after the stall recovery's resubscribe. Move the
                    // SDK's idea first so the real request goes out.
                    val vq = shareQ ?: when (want) {
                        StageLayout.Quality.Low -> io.livekit.android.room.track.VideoQuality.LOW
                        StageLayout.Quality.Medium -> io.livekit.android.room.track.VideoQuality.MEDIUM
                        StageLayout.Quality.High -> io.livekit.android.room.track.VideoQuality.HIGH
                        StageLayout.Quality.Off -> null
                    }
                    if (forceSend.remove(pub.sid) && vq != null && vq != io.livekit.android.room.track.VideoQuality.HIGH) pub.setVideoQuality(io.livekit.android.room.track.VideoQuality.HIGH)
                    pub.setEnabled(want != StageLayout.Quality.Off)
                    vq?.let { pub.setVideoQuality(it) }
                }
                if (CallRx.log) chat.cipherline.nativeapp.core.ClLog.i("CallRx", "want ${p.name ?: id} ${src.name.lowercase()} -> $want${shareQ?.let { " ($it)" } ?: ""}")
            }
        }
    }

    /**
     * A remote camera / share whose tile has drawn no frame yet: switch its subscription off and
     * on, which makes the SFU resume the publisher's layer and send a keyframe. Seen live: after
     * this phone dropped out and rejoined, a dynacast publisher (desktop runs dynacast) stayed
     * paused and the tile stayed black until something else changed the subscription.
     */
    fun nudgeVideo(track: VideoTrack) {
        val (id, pub) = room.remoteParticipants.values.firstNotNullOfOrNull { p ->
            p.videoTrackPublications.firstOrNull { it.second === track }?.let { (p.identity?.value ?: "") to (it.first as? io.livekit.android.room.track.RemoteTrackPublication) }
        } ?: return
        if (pub == null || id in _hiddenVideo.value) return
        val vis = visibleVideo
        if (vis != null && id !in vis && id != pipVideo) return
        if (applied[pub.sid] == StageLayout.Quality.Off) return // the layout switched it off on purpose
        chat.cipherline.nativeapp.core.ClLog.i("CallRoom", "no frame from $id's video: nudging the subscription")
        // share-rx found setEnabled a no-op on an auto-managed (adaptive stream) track and took the renderer off / on instead.
        // call-layouts turned adaptive stream OFF (the layout owns each track's enabled + layer), so the toggle reaches the SFU
        // again. The renderer off / on is NOT used any more: seen live, a renderer taken off while its tile moved was never put
        // back (`resume` only re-adds an attached view) and the tile stayed blank for good while the track decoded 15 fps.
        scope.launch { pub.setEnabled(false); kotlinx.coroutines.delay(300); if (id !in _hiddenVideo.value && applied[pub.sid] != StageLayout.Quality.Off) pub.setEnabled(true) }
    }

    // ── receive-side video health (share-rx lane) ───────────────────────────────────────────
    private val rxWatches = mutableMapOf<String, RxVideoWatch>()
    private val _rxStates = MutableStateFlow<Map<String, RxVideoWatch.State>>(emptyMap())
    /** Per remote video track (by track sid): Ok, or covered with an honest notice (RxVideoWatch). */
    val rxStates: StateFlow<Map<String, RxVideoWatch.State>> = _rxStates
    private var rxPrev: CallStats.Sample? = null
    /** (track, attach?) — the call page's renderer cache takes the renderer off / puts it back (see [nudgeVideo]). */
    val renderOps = kotlinx.coroutines.flow.MutableSharedFlow<Pair<VideoTrack, Boolean>>(extraBufferCapacity = 8)

    private fun trackWord(src: Track.Source, kind: Track.Kind) = when {
        kind != Track.Kind.VIDEO -> "audio"
        src == Track.Source.SCREEN_SHARE -> "share"
        else -> "cam"
    }

    private var txSig = ""
    private var txAt = 0L
    /**
     * calls-4: every layer of our own camera in the call report (`tx_layers`), when it changes and at least every 60 s. The report's
     * outbound row shows the largest layer that sends — 160x284 for most of the owner's call, because the SFU asked the phone for the
     * smallest layer only (the viewer had the camera as a strip tile, dynacast paused the rest) — which read like a postage stamp
     * "most of the time". This says which layers exist, which send, and whether anything limits them.
     */
    private suspend fun txLayersEvent() {
        if (!_cameraOn.value) { txSig = ""; return }
        val layers = runCatching { CallStats.cameraLayers(room) }.getOrNull().orEmpty()
        if (layers.isEmpty()) return
        val words = CallStats.layerWords(layers)
        val sig = words.joinToString("|") { it.substringBefore('@') } + layers.firstNotNullOfOrNull { it.limit }
        val now = android.os.SystemClock.elapsedRealtime()
        if (sig == txSig && now - txAt < 60_000) return
        txSig = sig; txAt = now
        val d = LinkedHashMap<String, Any>()
        d["n"] = layers.size
        words.take(3).forEachIndexed { i, w -> d["l${i + 1}"] = w }
        layers.firstNotNullOfOrNull { it.limit }?.let { d["lim"] = it }
        layers.firstNotNullOfOrNull { it.encoder }?.let { d["enc"] = it.take(24).replace(Regex("[^A-Za-z0-9_.-]"), "_") }
        d["cap"] = capState
        RxVideoDiag.event("tx_layers", d)
    }

    private var shareTxSince = 0L
    private var shareTxPrev: Map<String, Pair<Long, Long>> = emptyMap()
    /**
     * share-ramp: what OUR screen share sends, layer by layer, every 2 s for the first 90 s of a share and then every 30 s: size,
     * fps, kbit/s, the encoder's target, key frames, PLI / NACK counts and the quality-limit reason. The question it answers is
     * "what did viewers get while it looked blocky": a low layer (3 fps / 360 px), a slow BWE ramp, or a keyframe that never came.
     * Log line `ShareTx` + the call-report row `tx_share` (at 6 / 16 / 30 / 60 / 90 s into the share, then every 5 min).
     */
    private var shareTxReported = 0
    private suspend fun shareTxEvent() {
        if (!_screenOn.value) { shareTxSince = 0L; shareTxPrev = emptyMap(); shareTxReported = 0; return }
        val now = android.os.SystemClock.elapsedRealtime()
        if (shareTxSince == 0L) shareTxSince = now
        val age = (now - shareTxSince) / 1000
        if (age > 90 && now - shareTxLastLog < 30_000) return
        val layers = runCatching { CallStats.shareLayers(room) }.getOrNull().orEmpty()
        if (layers.isEmpty()) return
        shareTxLastLog = now
        val prev = shareTxPrev
        val cur = HashMap<String, Pair<Long, Long>>()
        val words = layers.map { l ->
            val (pb, pt) = prev[l.rid] ?: (l.bytes to now)
            cur[l.rid] = l.bytes to now
            val dtS = ((now - pt) / 1000.0).coerceAtLeast(0.001)
            val kbps = if (prev[l.rid] == null) 0 else (((l.bytes - pb).coerceAtLeast(0) * 8) / dtS / 1000).toInt()
            "${l.rid} ${l.width}x${l.height}@${Math.round(l.fps)} ${kbps}k tgt=${(l.targetBps ?: 0) / 1000}k key=${l.keyFrames} pli=${l.pli} nack=${l.nack}" + (l.limit?.let { " lim=$it" } ?: "") + (if (l.active == false) " paused" else "")
        }
        shareTxPrev = cur
        chat.cipherline.nativeapp.core.ClLog.i("ShareTx", "t=${age}s " + words.joinToString(" | ") + " enc=" + layers.firstNotNullOfOrNull { it.encoder })
        val marks = intArrayOf(6, 16, 30, 60, 90)
        val due = (shareTxReported < marks.size && age >= marks[shareTxReported]) || (shareTxReported >= marks.size && age >= 90 + 300L * (shareTxReported - marks.size + 1))
        if (due) {
            shareTxReported++
            val d = LinkedHashMap<String, Any>()
            d["t"] = age
            words.take(3).forEachIndexed { i, w -> d["l${i + 1}"] = w }
            layers.firstNotNullOfOrNull { it.encoder }?.let { d["enc"] = it.take(24).replace(Regex("[^A-Za-z0-9_.-]"), "_") }
            RxVideoDiag.event("tx_share", d)
        }
    }
    private var shareTxLastLog = 0L

    /** Samples every remote video track every 2 s: feeds the diagnostics timeline, and acts on a stalled decoder. */
    private fun startRxWatch() {
        RxVideoDiag.reset()
        RxVideoDiag.logSink = { chat.cipherline.nativeapp.core.ClLog.i("RxVideo", it) }
        RxVideoCaps.log()
        scope.launch {
            while (true) {
                kotlinx.coroutines.delay(2_000)
                if (_phase.value != Phase.Connected) continue
                val cur = runCatching { CallStats.sample(room) }.getOrNull() ?: continue
                val prev = rxPrev; rxPrev = cur
                txLayersEvent()
                shareTxEvent()
                val exists = mutableSetOf<String>()
                for (p in room.remoteParticipants.values) {
                    val id = p.identity?.value ?: continue
                    for ((pub, tr) in p.videoTrackPublications) {
                        val rpub = pub as? io.livekit.android.room.track.RemoteTrackPublication ?: continue
                        exists += pub.sid
                        // Mid-resubscribe (or not watched): no track, no stats. The episode is KEPT — only a track nobody looks at is forgotten.
                        val track = tr as? VideoTrack ?: continue
                        val st = cur.remote[pub.sid]?.second ?: continue
                        decodingFps[pub.sid] = st.fps ?: 0.0
                        val rx = st.rx ?: continue
                        val share = pub.source == Track.Source.SCREEN_SHARE
                        if (share) shareLowTick(pub.sid, id, CallStats.kbps(prev?.remote?.get(pub.sid)?.second, st))
                        val states = e2ee[id]?.get(pub.sid)?.name?.lowercase()
                        RxVideoDiag.sample(pub.sid, id, share, st, CallStats.kbps(prev?.remote?.get(pub.sid)?.second, st), states)
                        // A track nobody is looking at (hidden / off page / switched off by the layout) legitimately decodes nothing.
                        val vis = visibleVideo
                        val shown = id !in _hiddenVideo.value && applied[pub.sid] != StageLayout.Quality.Off && (vis == null || id in vis || id == pipVideo)
                        if (!shown) { rxWatches[pub.sid]?.reset(); continue }
                        if (!rpub.subscribed) continue
                        val w = rxWatches.getOrPut(pub.sid) { RxVideoWatch { n, d -> RxVideoDiag.event(n, d + mapOf("p" to RxVideoDiag.person(id), "k" to if (share) "share" else "cam")) } }
                        val v = w.observe(RxVideoWatch.Counters(System.currentTimeMillis(), st.bytes, rx.framesDecoded, rx.framesDropped, rx.keyFramesDecoded))
                        when (v.action) {
                            RxVideoWatch.Action.Nudge -> { RxVideoDiag.event("rx_nudge", mapOf("p" to RxVideoDiag.person(id), "k" to if (share) "share" else "cam")); nudgeVideo(track) }
                            RxVideoWatch.Action.Resubscribe -> {
                                // The decoder cannot keep up with the full layer: ask for the sharer's lighter copy from now on.
                                if (share && v.backlog) { ShareTracks.preferLow(track, true); setShareLow(id, true); RxVideoDiag.event("rx_low_layer", mapOf("p" to RxVideoDiag.person(id))) }
                                RxVideoDiag.event("rx_resubscribe", mapOf("p" to RxVideoDiag.person(id), "k" to if (share) "share" else "cam"))
                                scope.launch { runCatching { rpub.setSubscribed(false) }; kotlinx.coroutines.delay(500); runCatching { rpub.setSubscribed(true) } }
                            }
                            null -> {}
                        }
                    }
                }
                rxWatches.keys.retainAll(exists)
                val next = rxWatches.mapValues { it.value.state }
                if (next != _rxStates.value) _rxStates.value = next
            }
        }
    }

    /** Frames per second each remote video is DECODING (from the 2 s receive watch): the call page compares it with what its
     *  renderer actually draws, to replace a renderer whose surface died (decoded, never drawn). */
    private val decodingFps = java.util.concurrent.ConcurrentHashMap<String, Double>()
    fun decodingFps(track: VideoTrack): Double = track.sid?.let { decodingFps[it] } ?: 0.0

    /**
     * The received audio level (linear 0..1, WebRTC `inbound-rtp.audioLevel`) of a remote person right now, or null when it cannot be
     * read. Unlike [Tile.speaking] (the SFU's smoothed active-speaker flag, which lingers ~1 s after the voice stops) this is the
     * audio itself; PiP's "speaking for a full second" is measured on it.
     */
    suspend fun remoteAudioLevel(identity: String): Double? {
        val p = room.remoteParticipants.values.firstOrNull { it.identity?.value == identity } ?: return null
        val t = p.getTrackPublication(Track.Source.MICROPHONE)?.track ?: return null
        val rep = runCatching { t.getRTCStats() }.getOrNull() ?: return null
        val rtp = rep.statsMap.values.firstOrNull { it.type == "inbound-rtp" && it.members["kind"] == "audio" } ?: return null
        return (rtp.members["audioLevel"] as? Number)?.toDouble()
    }

    /** One stats sample (the call stats sheet polls it): WebRTC getStats per track. */

    suspend fun statsSample(): CallStats.Sample = CallStats.sample(room)

    private fun refresh() {
        if (_phase.value == Phase.Ended) return
        _ownMeta.value = CallMeta.parse(room.localParticipant.metadata)
        pruneWatching()
        autoWatchMixedShares()
        // A phone sharer's share-audio helper connection is part of the sharer, never a tile / a head-count / a join cue.
        _tiles.value = listOf(tile(room.localParticipant, true)) +
            room.remoteParticipants.values.filterNot { ShareAudioHelper.isHelper(it.identity?.value) }.map { tile(it, false) }
        val rv = _tiles.value.any { !it.isLocal && (it.hasCamera || it.sharing) }
        if (rv != audio.remoteVideo) { audio.remoteVideo = rv; audio.updateProximity() }
        sharerCues()
        remoteTrackCues()
        longCall()
        if (connectedAtMs.value == null && _phase.value == Phase.Connected && room.remoteParticipants.values.any { !ShareAudioHelper.isHelper(it.identity?.value) })
            connectedAtMs.value = System.currentTimeMillis()
    }

    /** Someone we watch stopped sharing / left: forget the watch after a grace (a republish — change source, quality — must not drop it). */
    private fun pruneWatching() {
        val now = System.currentTimeMillis()
        for (id in _watching.value.toList()) {
            val p = room.remoteParticipants.values.firstOrNull { it.identity?.value == id }
            if (p != null && p.getTrackPublication(Track.Source.SCREEN_SHARE) != null) { shareLostSince.remove(id); continue }
            val since = shareLostSince.getOrPut(id) { now }
            if (now - since > WATCH_PRUNE_GRACE_MS) { shareLostSince.remove(id); _watching.value = _watching.value - id; publishMeta() }
        }
    }

    /** Streamer-only: a chime when somebody starts / stops watching OUR share (desktop reduceViewerCues). */
    private fun sharerCues() {
        val me = room.localParticipant.identity?.value ?: return
        val sid = room.localParticipant.getTrackPublication(Track.Source.SCREEN_SHARE)?.sid
        val epoch = if (_screenOn.value) "${sid ?: "pending"}:${if (_phase.value == Phase.Reconnecting) "recon" else "live"}" else ""
        val viewers = room.remoteParticipants.values.mapNotNull { r -> r.identity?.value?.takeIf { me in CallMeta.parse(r.metadata).watching } }
        for (c in viewerCues.reduce(epoch, viewers, System.currentTimeMillis())) {
            CallSounds.play(if (c == ViewerCues.Cue.Start) CallSounds.Cue.ViewerJoin else CallSounds.Cue.ViewerLeave)
        }
    }

    private val WATCH_PRUNE_GRACE_MS = 6_000L

    // Desktop CallMilestones: "Three hours in. Maybe stretch?", once per call, client clock only.
    private var longCallFired = false
    private fun longCall() {
        val at = connectedAtMs.value ?: return
        if (!longCallFired && _phase.value == Phase.Connected && System.currentTimeMillis() - at >= LONG_CALL_MS) {
            longCallFired = true
            CallManager.announce("Three hours in. Maybe stretch?")
            CallSounds.play(CallSounds.Cue.Prompt)
        }
    }
    internal var LONG_CALL_MS = 3 * 60 * 60 * 1000L

    // ── remote camera / share cues (desktop callTrackCues + CallPane TrackCueController) ────
    /** No cues before this (join storm: everything already on reads as "just published"; reconnect replay). */
    @Volatile private var cuesReadyAt = Long.MAX_VALUE
    private val seenCam = mutableMapOf<String, Boolean>()
    private val seenShare = mutableMapOf<String, Boolean>()
    private val shareGoneSince = mutableMapOf<String, Long>()
    private val SHARE_OFF_GRACE_MS = 1_500L

    private fun remoteTrackCues() {
        val now = System.currentTimeMillis()
        if (cuesReadyAt == Long.MAX_VALUE && _phase.value == Phase.Connected) cuesReadyAt = now + 1_500
        val ready = now >= cuesReadyAt
        val ids = mutableSetOf<String>()
        for (p in room.remoteParticipants.values) {
            val id = p.identity?.value ?: continue
            ids += id
            val cam = p.getTrackPublication(Track.Source.CAMERA)?.let { !it.muted } == true
            val share = p.getTrackPublication(Track.Source.SCREEN_SHARE) != null
            val prevCam = seenCam.put(id, cam)
            if (ready && prevCam != null && prevCam != cam) CallSounds.play(if (cam) CallSounds.Cue.CameraOn else CallSounds.Cue.CameraOff)
            val prevShare = seenShare[id]
            if (share) {
                shareGoneSince.remove(id); seenShare[id] = true
                if (ready && prevShare == false) CallSounds.play(CallSounds.Cue.ScreenShareOn)
            } else if (prevShare == true) {
                // A republish (change source / quality) drops the publication for a moment: only a share gone for a while ended.
                val since = shareGoneSince.getOrPut(id) { now }
                if (now - since >= SHARE_OFF_GRACE_MS) { shareGoneSince.remove(id); seenShare[id] = false; if (ready) CallSounds.play(CallSounds.Cue.ScreenShareOff) }
            } else seenShare[id] = false
        }
        seenCam.keys.retainAll(ids); seenShare.keys.retainAll(ids); shareGoneSince.keys.retainAll(ids)
    }
}
