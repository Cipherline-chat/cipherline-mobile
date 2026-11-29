package chat.cipherline.nativeapp.calls.annotation

import chat.cipherline.nativeapp.calls.CallRoom
import chat.cipherline.nativeapp.calls.CallSounds
import chat.cipherline.nativeapp.core.ClLog
import io.livekit.android.events.RoomEvent
import io.livekit.android.events.collect
import io.livekit.android.room.Room
import io.livekit.android.room.participant.Participant
import io.livekit.android.room.track.DataPublishReliability
import io.livekit.android.room.track.RemoteTrackPublication
import io.livekit.android.room.track.Track
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.cl_ffi.AnnotOutboundFfi
import uniffi.cl_ffi.AnnotRequestFfi
import uniffi.cl_ffi.AnnotStateFfi
import uniffi.cl_ffi.AnnotStrokeFfi
import uniffi.cl_ffi.AnnotationSessionFfi
import uniffi.cl_ffi.annotTopic
import uniffi.cl_ffi.annotTrackKey

/**
 * In-call annotation, bound to one LiveKit room (desktop `hooks/useAnnotationTransport.ts`). This is the ONLY annotation file
 * that touches sockets; every decision — wire format, who may draw, grants, expiry, snapshots, rate limits — is the Rust core's
 * (`cl_sync::annotation`, through [AnnotationSessionFfi]). Wire-compatible with desktop on data topic `annot`, reliable.
 *
 * Confidentiality: LiveKit data-channel E2EE with the call key ([secureDataChannel]); see docs/handoff/annotation.md.
 * Authorization: the SFU-attested sender identity (the packet's participant), never the payload.
 *
 * All session calls happen on the main thread; packets go out in order through one queue.
 */
class AnnotationTransport private constructor(val call: CallRoom, appContext: android.content.Context, canRequest: Boolean) {
    /** Own scope: everything this binding started ends with the call ([stop]). */
    private val job = kotlinx.coroutines.SupervisorJob()
    private val scope = CoroutineScope(job + Dispatchers.Main)
    private val room: Room get() = call.room
    val session = AnnotationSessionFfi(me(), roomName(), kotlin.random.Random.nextLong().toULong())
    private val _version = MutableStateFlow(0L)
    /** Bumps whenever annotation state a renderer or control could show has changed. */
    val version: StateFlow<Long> = _version
    private val queue = Channel<AnnotOutboundFfi>(Channel.UNLIMITED)
    private var flushJob: Job? = null
    private var flushAt: Long? = null
    private var lastAttrs: Map<String, String> = emptyMap()
    /** The track key shown in the fullscreen viewer right now (the only place drawing exists on a phone). */
    val surfaceTrack = MutableStateFlow<String?>(null)
    /** True while a finger is down drawing a stroke: the colour bar gets out of the way (owner ask 150). */
    val penDown = MutableStateFlow(false)

    fun me(): String = room.localParticipant.identity?.value ?: ""
    fun roomName(): String = room.name ?: ""

    init {
        session.setCanRequest(canRequest)
    }

    private fun now() = System.currentTimeMillis()

    /** After every session call: send what it queued, book the batch flush, tell the UI. */
    fun pump() {
        for (o in session.takeOutbox()) queue.trySend(o)
        val due = session.flushDue()
        if (due != null && due != flushAt) {
            flushAt = due
            flushJob?.cancel()
            flushJob = scope.launch(Dispatchers.Main) {
                delay((due - now()).coerceAtLeast(0))
                flushAt = null
                session.flush(now()); pump()
            }
        }
        _version.value = session.version().toLong()
    }

    private fun start() {
        session.setIdentity(me(), roomName())
        scope.launch(Dispatchers.Main) {
            // One sender, in order: a stroke.append must never overtake its stroke.begin.
            for (o in queue) {
                val r = runCatching {
                    room.localParticipant.publishData(o.bytes, DataPublishReliability.RELIABLE, annotTopic(), o.to.map { Participant.Identity(it) })
                }
                if (r.isFailure || r.getOrNull()?.isFailure == true) ClLog.w(TAG, "publish ${o.kind} failed")
            }
        }
        scope.launch(Dispatchers.Main) {
            room.events.collect { e ->
                when (e) {
                    is RoomEvent.DataReceived -> if (e.topic == annotTopic()) onData(e.participant?.identity?.value, e.data)
                    is RoomEvent.ParticipantDisconnected -> e.participant.identity?.value?.let { session.participantLeft(it, now()); pump() }
                    else -> syncSurfaces()
                }
            }
        }
        scope.launch(Dispatchers.Main) {
            // Requests lapse, lasers age, surfaces re-sync (identity can arrive after our tracks were published).
            while (isActive) {
                delay(1_000)
                session.setIdentity(me(), roomName())
                session.tick(now())
                syncSurfaces()
            }
        }
        syncSurfaces()
        ClLog.i(TAG, "started: data-channel E2EE ${if (dataChannelEncrypted(room)) "ON" else "OFF"}")
    }

    private fun onData(sender: String?, payload: ByteArray) {
        session.setIdentity(me(), roomName())
        val r = session.onData(sender, payload, now())
        if (r.drop != null && r.drop != "own echo") ClLog.i(TAG, "rx drop: ${r.drop}")
        if (r.queuedRequest) CallSounds.play(CallSounds.Cue.AnnotationRequest)
        pump()
    }

    /** Our live surfaces and the remote ones we receive, recomputed from the room (cheap: a few map reads). */
    fun syncSurfaces() {
        val id = me()
        val owned = mutableListOf<String>()
        var sharing = false
        if (id.isNotEmpty()) {
            for (pub in room.localParticipant.trackPublications.values) {
                when (pub.source) {
                    // A camera that is off is MUTED, not unpublished: it is no surface (desktop syncOwnedSurfaces).
                    Track.Source.CAMERA -> if (!pub.muted) owned += annotTrackKey(id, SOURCE_CAMERA)
                    // Owner 2026-11-23: no drawing on an Android screen share (it would need "display over other apps"), so our share is
                    // never an annotation surface; viewers are told so through `cl.annot_ovl=off` below.
                    Track.Source.SCREEN_SHARE -> sharing = true
                    else -> {}
                }
            }
        }
        session.syncOwnedSurfaces(owned, now())
        val remote = mutableListOf<String>()
        for (p in room.remoteParticipants.values) {
            val pid = p.identity?.value ?: continue
            for (pub in p.trackPublications.values) {
                val src = when (pub.source) { Track.Source.CAMERA -> SOURCE_CAMERA; Track.Source.SCREEN_SHARE -> SOURCE_SHARE; else -> null } ?: continue
                if ((pub as? RemoteTrackPublication)?.subscribed == true && !pub.muted) remote += annotTrackKey(pid, src)
            }
        }
        session.syncRemoteSurfaces(remote)
        publishOverlayAttributes(sharing)
        pump()
    }

    /**
     * Desktop's sharer-overlay protocol (utils/annotationOverlayCapture.ts) for OUR screen share: Android has no sharer overlay,
     * so `cl.annot_ovl=off` while we share tells a viewer the sharer won't see drawing on it.
     */
    private fun publishOverlayAttributes(sharing: Boolean) {
        val next = mapOf(ATTR_CAPTURED to "", ATTR_OVERLAY to if (sharing) "off" else "")
        if (next == lastAttrs) return
        lastAttrs = next
        runCatching { room.localParticipant.updateAttributes(next) }.onFailure { ClLog.w(TAG, "attributes", it) }
    }

    // ── what the UI reads ──

    fun state(): AnnotStateFfi = session.state(now())
    fun strokes(track: String, onlyBy: String?): List<AnnotStrokeFfi> = session.strokes(track, now(), onlyBy)
    fun visibleRequests(): List<AnnotRequestFfi> =
        session.visibleRequests(room.remoteParticipants.values.mapNotNull { it.identity?.value }.filterNot { chat.cipherline.nativeapp.calls.ShareAudioHelper.isHelper(it) }, now())
    fun nameOf(identity: String): String =
        call.tiles.value.firstOrNull { it.identity == identity && !it.isLocal }?.name
            ?: room.remoteParticipants.values.firstOrNull { it.identity?.value == identity }?.name?.takeIf { it.isNotBlank() } ?: "Someone"
    private fun attr(identity: String, key: String): String? =
        room.remoteParticipants.values.firstOrNull { it.identity?.value == identity }?.attributes?.get(key)
    /** The sharer's overlay is captured into their share: draw only our own strokes on it. */
    fun overlayCaptured(identity: String): Boolean = attr(identity, ATTR_CAPTURED) == "1"
    /** "choose" / "off" when the sharer's desktop cannot show what we draw, else null. */
    fun overlayState(identity: String): String? = attr(identity, ATTR_OVERLAY)?.takeIf { it == "choose" || it == "off" }

    // ── the local user's actions (each narrates itself to the room) ──

    fun requestAccess(track: String) { session.requestAccess(track, now()); pump() }
    fun grant(track: String, identity: String) { session.grant(track, identity, now()); pump() }
    fun deny(track: String, identity: String) { session.deny(track, identity, now()); pump() }
    fun revoke(track: String, identity: String) { session.revoke(track, identity, now()); pump() }
    fun revokeAllFrom(identity: String) { session.revokeAllFrom(identity, now()); pump() }
    fun grantOnOwnedSurface(identity: String) { session.grantOnOwnedSurface(identity, now()); pump() }
    fun setEnabled(on: Boolean) { session.setEnabled(on); pump() }
    fun setColor(c: String) { session.setColor(c); pump() }
    /** No pump unless something was spent: the fullscreen layer calls this on every version change. */
    fun consumeApproval(track: String): Boolean = session.consumeApproval(track, now()).also { if (it) pump() }
    fun begin(track: String, x: Double, y: Double): String? = session.beginStroke(track, x, y, now()).also { pump() }
    fun append(track: String, id: String, x: Double, y: Double): Boolean = session.appendPoint(track, id, x, y, now()).also { pump() }
    fun end(track: String, id: String) { session.endStroke(track, id, now()); pump() }
    fun remove(track: String, id: String) { session.removeStroke(track, id); pump() }

    private fun stop() {
        publishOverlayAttributes(false)
        session.flushAll(now())
        for (o in session.takeOutbox()) queue.trySend(o)
        queue.close()
        session.reset()
        if (current.value === this) current.value = null
        job.cancel()
    }

    companion object {
        private const val TAG = "Annotation"
        const val SOURCE_CAMERA = "camera"
        const val SOURCE_SHARE = "screen_share"
        const val ATTR_CAPTURED = "cl.annot_cap"
        const val ATTR_OVERLAY = "cl.annot_ovl"

        /** The live call's annotation binding (null outside a call). */
        val current = MutableStateFlow<AnnotationTransport?>(null)

        /** Start for a connected room. [canRequest]: DM / group calls true; server channels = ANNOTATE. */
        fun start(call: CallRoom, appContext: android.content.Context, canRequest: Boolean): AnnotationTransport {
            current.value?.takeIf { it.call !== call }?.stop()
            val t = AnnotationTransport(call, appContext.applicationContext, canRequest)
            current.value = t
            t.start()
            t.scope.launch { call.phase.collect { if (it == CallRoom.Phase.Ended) t.stop() } }
            return t
        }

        /**
         * Turn on LiveKit data-channel E2EE for this room (all of OUR publishData payloads are AES-GCM'd with the room key,
         * like desktop's `encryption:` option). Must run after connect (the E2EE manager is created by connect).
         */
        @OptIn(io.livekit.android.annotations.Beta::class)
        fun secureDataChannel(room: Room) {
            val m = room.e2eeManager
            if (m == null) { ClLog.w(TAG, "no E2EE manager: data packets would be plaintext"); return }
            // DEV builds only — the negative control for docs/handoff/annotation.md (`--es cl_dev_setting dev.annot_plain_dc=true`):
            // leave data packets in the clear so a keyless eavesdropper can be shown reading them. Never in a release to users.
            if (chat.cipherline.nativeapp.BuildConfig.IS_DEV && runCatching { chat.cipherline.nativeapp.core.Core.engine.setting("dev.annot_plain_dc") }.getOrNull() == "true") {
                ClLog.w(TAG, "DEV negative control: data-channel E2EE left OFF"); return
            }
            m.dataChannelEncryptionEnabled = true
            attributeDecryptedToSfuSender(room, m)
            ClLog.i(TAG, "data-channel E2EE enabled=${m.isDataChannelEncryptionEnabled()}")
        }

        /**
         * livekit-android 2.29.2 loses the sender of every ENCRYPTED data packet: it decrypts with the SFU-attested outer identity,
         * then rebuilds the packet from the decrypted payload and looks the sender up by the payload's `participant_sid` — which
         * livekit-client (desktop) never fills in. RoomEvent.DataReceived then arrives with `participant = null` and nothing could
         * be attributed (seen live: every desktop packet "rx drop: server"). Desktop's rule is that authorship is the SFU-attested
         * sender, never the payload, so we wrap the SDK's data cryptor: after a successful decrypt with the OUTER identity, the
         * user packet's sid / identity are overwritten with that identity's participant — what the sender claimed is discarded.
         */
        private fun attributeDecryptedToSfuSender(room: Room, m: io.livekit.android.e2ee.E2EEManager) {
            runCatching {
                val inner = m.javaClass.getMethod("getDataPacketCryptorManager\$livekit_android_sdk_release").invoke(m) as? io.livekit.android.e2ee.DataPacketCryptorManager ?: return
                if (inner is SfuAttributingCryptor) return
                val wrapped = SfuAttributingCryptor(inner, room)
                m.javaClass.getMethod("setDataPacketCryptorManager\$livekit_android_sdk_release", io.livekit.android.e2ee.DataPacketCryptorManager::class.java).invoke(m, wrapped)
                ClLog.i(TAG, "decrypted data packets attributed to the SFU-attested sender")
            }.onFailure { ClLog.w(TAG, "could not wrap the data cryptor: encrypted packets from desktop will have no sender", it) }
        }

        fun dataChannelEncrypted(room: Room): Boolean = room.e2eeManager?.isDataChannelEncryptionEnabled() == true
    }

    private class SfuAttributingCryptor(private val inner: io.livekit.android.e2ee.DataPacketCryptorManager, private val room: Room) : io.livekit.android.e2ee.DataPacketCryptorManager {
        override fun encrypt(participantId: Participant.Identity, keyIndex: Int, payload: ByteArray): io.livekit.android.e2ee.EncryptedPacket? = inner.encrypt(participantId, keyIndex, payload)
        override fun dispose() = inner.dispose()
        override fun decrypt(participantId: Participant.Identity, packet: io.livekit.android.e2ee.EncryptedPacket): ByteArray? {
            val plain = inner.decrypt(participantId, packet) ?: return null
            val sid = room.remoteParticipants.values.firstOrNull { it.identity == participantId }?.sid?.value ?: ""
            return ProtoAttribution.reattribute(plain, sid, participantId.value) ?: plain
        }
    }
}
