package chat.cipherline.nativeapp.calls

import android.content.Context
import chat.cipherline.nativeapp.core.ClLog as Log
import io.livekit.android.AudioOptions
import io.livekit.android.LiveKit
import io.livekit.android.LiveKitOverrides
import io.livekit.android.audio.AudioBufferCallback
import io.livekit.android.audio.NoAudioHandler
import io.livekit.android.audio.ScreenAudioCapturer
import io.livekit.android.e2ee.BaseKeyProvider
import io.livekit.android.e2ee.E2EEOptions
import io.livekit.android.events.RoomEvent
import io.livekit.android.room.Room
import io.livekit.android.room.participant.AudioTrackPublishOptions
import io.livekit.android.room.track.LocalAudioTrackOptions
import io.livekit.android.room.track.Track
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import io.livekit.android.events.collect
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import livekit.org.webrtc.FrameCryptorKeyDerivationAlgorithm
import java.nio.ByteBuffer

/**
 * The phone's SECOND LiveKit connection, used only to send the screen share's AUDIO (docs/specs/share-audio-connection.md).
 *
 * Why a second connection: livekit-android 2.29.2 feeds every local audio track of a connection from that connection's one
 * audio device module, and has no custom audio source, so a second track in the SAME Room would carry the same (mic) mix.
 * `LiveKit.create` builds its own peer-connection factory and audio device module, so this Room's "microphone" can be
 * replaced by AudioPlaybackCapture without touching the call's own mic.
 *
 * Properties, all required by the spec:
 *  - E2EE with the SAME call key as the call (`setKey` is mirrored on every rotation); refuses to connect without it.
 *  - Publish-only: the server's grant allows SCREEN_SHARE_AUDIO only (no subscribe / data / video), and this class never subscribes.
 *  - Its audio is playback capture ONLY (the mic samples this connection's device module records are zeroed first), so the
 *    call's mic mute / PTT / voice gate have no say over it and no voice leaks into it.
 *  - Any failure leaves the caller free to fall back to the mixed mode; a failure later never ends the call.
 */
internal class ShareAudioConn(private val context: Context, private val onLost: () -> Unit) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var room: Room? = null
    private var capturer: ScreenAudioCapturer? = null
    private var keyProvider: BaseKeyProvider? = null
    private var events: Job? = null
    @Volatile private var stopped = false

    val isLive: Boolean get() = room != null && !stopped

    /** Zeroes what this connection's device module recorded from the microphone, then lets the capturer mix playback capture into silence. */
    private class CaptureOnly(private val cap: ScreenAudioCapturer) : AudioBufferCallback {
        override fun onBuffer(audioBuffer: ByteBuffer, audioFormat: Int, channelCount: Int, sampleRate: Int, bytesRead: Int, captureTimeNs: Long): Long {
            val n = bytesRead.coerceAtMost(audioBuffer.capacity())
            for (i in 0 until n) audioBuffer.put(i, 0)
            return cap.onBuffer(audioBuffer, audioFormat, channelCount, sampleRate, bytesRead, captureTimeNs)
        }
    }

    /**
     * Ask the server for a helper grant, connect, and publish the capture. True = the share audio now rides this connection.
     * [shareVideoTrack] is the live screen-share track (its MediaProjection feeds the playback capture); [roomName] the main room's name.
     */
    suspend fun start(roomName: String, shareVideoTrack: Track, key: ByteArray, ringIndex: Int): ShareAudioHelper.StartResult {
        val no = ShareAudioHelper.StartResult.Mixed
        if (android.os.Build.VERSION.SDK_INT < 29 || key.isEmpty()) return no
        val reply = withContext(Dispatchers.IO) { runCatching { Core.engine.apiJson("POST", "/calls/$roomName/share-audio-token", "{}") } }
        reply.exceptionOrNull()?.let { ex ->
            val transient = ShareAudioHelper.tokenFailureIsTransient(ex is uniffi.cl_ffi.ClException.Network, ex.message)
            // One request per attempt; a 404 (route absent / flag off) or any other refusal is final: stay mixed, no retry.
            Log.i(TAG, "share-audio token refused (${if (transient) "transient" else "final"}): ${ex.message?.take(80)}")
            return if (transient) ShareAudioHelper.StartResult.Retry else no
        }
        val grant = ShareAudioHelper.parseGrant(reply.getOrNull())
        if (grant == null) { Log.i(TAG, "unusable share-audio grant: mixed mode"); return no }
        if (!chat.cipherline.nativeapp.ui.LinkGuard.liveKitUrl(grant.url, chat.cipherline.nativeapp.core.ApiEnv.BASE) && !chat.cipherline.nativeapp.BuildConfig.IS_DEV) {
            Log.w(TAG, "grant carries an unexpected LiveKit address: mixed mode"); return no
        }
        val cap = ScreenAudioCapturer.createFromScreenShareTrack(shareVideoTrack) ?: run { Log.w(TAG, "no playback capture for this share: mixed mode"); return no }
        // Order matters (same as CallRoom): the Room loads the native WebRTC library; the key provider is built after it.
        val r = LiveKit.create(
            context.applicationContext,
            overrides = LiveKitOverrides(audioOptions = AudioOptions(
                audioHandler = NoAudioHandler(), // this connection never touches the audio route / focus: the call's own handler owns them
                disableAudioPrewarming = true, // same recorder-race as CallRoom.setMicSafely: only WebRTC's own StartRecording starts the thread
                javaAudioDeviceModuleCustomizer = { b -> b.setUseHardwareAcousticEchoCanceler(false); b.setUseHardwareNoiseSuppressor(false) },
            )),
        )
        val kp = BaseKeyProvider(
            ratchetSalt = "LKFrameEncryptionKey", ratchetWindowSize = 0, enableSharedKey = true, failureTolerance = -1, keyRingSize = 16,
            discardFrameWhenCryptorNotReady = true, keyDerivationAlgorithm = FrameCryptorKeyDerivationAlgorithm.HKDF,
        )
        r.e2eeOptions = E2EEOptions(keyProvider = kp)
        if (ringIndex != 0) kp.rtcKeyProvider.setSharedKey(ringIndex, key)
        kp.rtcKeyProvider.setSharedKey(0, key)
        check(r.e2eeOptions != null) { "refusing to send share audio without E2EE" }
        room = r; keyProvider = kp; capturer = cap
        return try {
            val target = if (chat.cipherline.nativeapp.BuildConfig.IS_DEV) chat.cipherline.nativeapp.BuildConfig.DEV_LIVEKIT else grant.url
            r.connect(target, grant.token)
            val lp = r.localParticipant
            val t = lp.createAudioTrack("screen-audio", LocalAudioTrackOptions(noiseSuppression = false, echoCancellation = false, autoGainControl = false, highPassFilter = false, typingNoiseDetection = false))
            t.setAudioBufferCallback(CaptureOnly(cap))
            val ok = lp.publishAudioTrack(t, AudioTrackPublishOptions(name = "screen-audio", audioBitrate = 64_000, dtx = false, red = false, source = Track.Source.SCREEN_SHARE_AUDIO))
            if (!ok) error("publish refused")
            events = scope.launch {
                r.events.collect { e -> if (e is RoomEvent.Disconnected && !stopped) { Log.w(TAG, "share-audio connection lost: ${e.reason}"); scope.launch { onLost() } } }
            }
            Log.i(TAG, "share audio rides its own connection (${grant.identity})")
            ShareAudioHelper.StartResult.Up
        } catch (t: Throwable) {
            Log.w(TAG, "share-audio connection failed: ${t.message}: mixed mode")
            stop()
            no
        }
    }

    /** Mirror every call-key install / rotation so the helper's frames stay decryptable by the viewers. */
    fun setKey(raw: ByteArray, ringIndex: Int) {
        val rtc = keyProvider?.rtcKeyProvider ?: return
        if (ringIndex != 0) rtc.setSharedKey(ringIndex, raw)
        rtc.setSharedKey(0, raw)
    }

    /** Idempotent: leave the room, release the capture, drop everything. */
    fun stop() {
        if (stopped) return
        stopped = true
        events?.cancel()
        runCatching { capturer?.releaseAudioResources() }; capturer = null
        val r = room; room = null
        if (r != null) {
            runCatching { r.localParticipant.getTrackPublication(Track.Source.SCREEN_SHARE_AUDIO)?.track?.let { (it as? io.livekit.android.room.track.LocalAudioTrack)?.setAudioBufferCallback(null) } }
            runCatching { r.disconnect() }
            runCatching { r.release() }
        }
        keyProvider = null
        scope.cancel()
    }

    private companion object { const val TAG = "ShareAudioConn" }
}
