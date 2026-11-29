package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.ui.BetaDiag
import io.livekit.android.room.Room
import io.livekit.android.room.track.Track
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import livekit.org.webrtc.RTCStats
import livekit.org.webrtc.RTCStatsReport
import org.json.JSONObject
import uniffi.cl_ffi.BetaCallSampleFfi
import uniffi.cl_ffi.BetaInboundFfi

/**
 * Closed-beta call diagnostics (desktop `BetaCallMonitor` + `CallDiagnosticsRecorder` + `callSession`).
 * Observes the live call from outside — `CallManager` only tells it WHY a call ended (`noteEnd`) and
 * when a join failed — and keeps the core's per-call accumulator fed:
 *   • a stats sample every 5 s while connected (round trip, loss over the interval, jitter, received
 *     frame rate, codecs, the sender's quality-limitation reason, the chosen ICE route type);
 *   • peers (a COUNT), time to the first remote audio, reconnects, media-decrypt failures;
 *   • one-way audio, inbound: an unmuted remote mic whose packet count stays flat for 15 s.
 * At the end of the call the core builds the summary (sent only when sharing is on; see `BetaDiag`).
 *
 * Privacy: participants and tracks are only ever map keys here — no identity, name, SID or room id is
 * handed to the core (the stall watch keys by the publication SID, which never leaves this process).
 * Everything runs off the UI thread and swallows its own failures: diagnostics never break a call.
 */
object CallBeta {
    private var room: CallRoom? = null
    private var job: Job? = null
    private var startedAt = 0L
    private var callType = "dm"

    /** Called once from `CallManager.init`. */
    fun attach(scope: CoroutineScope) {
        scope.launch {
            CallManager.state.collect { s ->
                val r = (s as? CallManager.State.InCall)?.room
                if (r === room) return@collect
                if (room != null) end()
                if (r != null) begin(scope, r, (s as CallManager.State.InCall).source)
            }
        }
    }

    /** Why the call is ending, when the caller knows (the most specific reason wins in the core). */
    fun noteEnd(reason: String) { runCatching { uniffi.cl_ffi.betaCallEndReason(reason) } }

    /** A join that never reached the room (REST refused, room connect failed). Enums only. */
    fun joinFailed(stage: String, kind: String, reason: String = "unknown") {
        BetaDiag.report("call_join_failed", mapOf("stage" to stage, "kind" to kind, "reason" to reason))
        // ...and the Diagnostics report's recent errors (Settings › Diagnostics), so a stuck join is visible there too.
        runCatching { uniffi.cl_ffi.diagRecordFailure("call_join", "call join failed: stage=$stage kind=$kind reason=$reason") }
    }

    /** calls-ux-2 (B4): why a join failed, as an enum only (no message text, no ids) for the call report. Pure, unit-tested. */
    fun reasonOf(err: Throwable): String {
        val m = (err.message ?: "").lowercase()
        return when {
            "426" in m || "upgrade" in m -> "version_426"
            "429" in m || "too many" in m || "throttl" in m -> "throttled_429"
            "403" in m || "forbidden" in m || "permission" in m -> "forbidden_403"
            "404" in m || "410" in m || "not found" in m || "ended" in m -> "gone_404"
            "409" in m || "already" in m -> "conflict_409"
            "timeout" in m || "timed out" in m -> "timeout"
            "401" in m || "unauthor" in m -> "auth_401"
            "livekit" in m || "signal" in m || "websocket" in m || Regex("\\bice\\b").containsMatchIn(m) || "peerconnection" in m -> "media_connect"
            "network" in m || "connect" in m || "unreachable" in m || "dns" in m || "host" in m -> "network"
            else -> "other"
        }
    }

    /** Mic / camera could not start (desktop `mic_failed` / `camera_failed`). */
    /** calls-3: the camera failed while the call ran (start / error / disconnected / frozen / no_frames). */
    fun cameraFailed(stage: String, detail: String?) {
        val d = mutableMapOf<String, Any>("stage" to stage)
        // An enum-ish word only (the core drops anything that looks like an id): "CameraAccessException", "Camera_is_disabled"…
        detail?.replace(Regex("[^A-Za-z0-9_.:-]+"), "_")?.trim('_')?.take(48)?.takeIf { it.isNotEmpty() }?.let { d["name"] = it }
        BetaDiag.report("camera_failed", d)
    }

    fun deviceFailed(which: String, err: Throwable) {
        BetaDiag.report(if (which == "camera") "camera_failed" else "mic_failed", mapOf("stage" to "acquire", "name" to err.javaClass.simpleName.take(48)))
    }

    private fun begin(scope: CoroutineScope, r: CallRoom, src: CallManager.Source) {
        room = r
        startedAt = System.currentTimeMillis()
        // Desktop CallPane: a server voice channel = channel, a huddle / group call = group, a DM call = dm.
        callType = when (src) { is CallManager.Source.Dm -> "dm"; is CallManager.Source.Huddle -> "group"; is CallManager.Source.Voice -> "channel" }
        runCatching { uniffi.cl_ffi.betaCallBegin(callType, true, startedAt) }
        job = scope.launch(kotlinx.coroutines.Dispatchers.Default) { runCatching { watch(r) } }
    }

    private fun end() {
        job?.cancel(); job = null
        val ended = room; room = null
        if (ended == null) return
        BetaDiag.callEnded(System.currentTimeMillis())
    }

    private suspend fun watch(r: CallRoom) {
        var connectedAt = 0L
        var remoteSeenAt = 0L
        var firstAudioDone = false
        var wasReconnecting = false
        val failed = HashSet<String>()
        val prev = HashMap<String, LongArray>()   // pub sid -> [received, lost]
        var lastSampleAt = 0L
        var stallDone = false
        while (true) {
            delay(1_000L)
            val now = System.currentTimeMillis()
            val phase = r.phase.value
            if (phase == CallRoom.Phase.Ended) return
            if (phase == CallRoom.Phase.Reconnecting) { if (!wasReconnecting) { wasReconnecting = true; runCatching { uniffi.cl_ffi.betaCallEvent("reconnecting", null, now) } } }
            else if (wasReconnecting && phase == CallRoom.Phase.Connected) { wasReconnecting = false; runCatching { uniffi.cl_ffi.betaCallEvent("reconnected", null, now) } }
            if (phase != CallRoom.Phase.Connected) continue
            if (connectedAt == 0L) { connectedAt = now; runCatching { uniffi.cl_ffi.betaCallEvent("call_join", null, now) } }
            val tiles = r.tiles.value
            val peers = tiles.count { !it.isLocal && !it.isShare }
            runCatching { uniffi.cl_ffi.betaCallPeers(peers.toUInt()) }
            if (peers > 0 && remoteSeenAt == 0L) remoteSeenAt = now
            // Media that will not decrypt: count each tile once when it flips to Failed.
            for (t in tiles) if (!t.isLocal && t.e2ee == CallRoom.E2ee.Failed && failed.add(t.identity)) runCatching { uniffi.cl_ffi.betaCallEvent("e2ee_decrypt_error", null, now) }
            val lk = r.room
            val remoteAudio = remoteAudioReadings(lk)
            // Time to the first remote audio (measured from when we were both in the room).
            if (!firstAudioDone && remoteAudio.any { it.packets > 0uL }) {
                firstAudioDone = true
                val ms = (now - maxOf(connectedAt, remoteSeenAt)).coerceAtLeast(0)
                runCatching { uniffi.cl_ffi.betaCallFirstAudio(ms.toULong()) }
                if (ms >= 3_000) BetaDiag.report("call_first_audio_slow", mapOf("ms" to ms))
            }
            if (!stallDone && remoteAudio.isNotEmpty()) {
                val st = runCatching { uniffi.cl_ffi.betaCallInbound(remoteAudio, now) }.getOrNull()
                if (st != null) {
                    stallDone = true
                    BetaDiag.report("call_one_way_audio", mapOf("direction" to "in", "cause" to "rtp_flat", "sfu_hears" to st[0], "other_flowing" to st[1]))
                    runCatching { uniffi.cl_ffi.betaCallEvent("audio_in_stall", JSONObject(mapOf("cause" to "rtp_flat", "sfu_hears" to st[0])).toString(), now) }
                }
            }
            if (now - lastSampleAt >= 5_000) {
                lastSampleAt = now
                val s = runCatching { sample(lk, prev, r) }.getOrNull() ?: continue
                runCatching { uniffi.cl_ffi.betaCallSample(s, now) }
            }
        }
    }

    private suspend fun remoteAudioReadings(room: Room): List<BetaInboundFfi> {
        val out = ArrayList<BetaInboundFfi>()
        for (p in room.remoteParticipants.values.take(8)) {
            val pub = p.getTrackPublication(Track.Source.MICROPHONE) ?: continue
            val t = pub.track ?: continue
            val rep = runCatching { t.getRTCStats() }.getOrNull() ?: continue
            val rtp = rep.statsMap.values.firstOrNull { it.type == "inbound-rtp" && it.members["kind"] == "audio" } ?: continue
            out.add(BetaInboundFfi(key = pub.sid, unmuted = !pub.muted, packets = (num(rtp, "packetsReceived") ?: 0.0).toLong().toULong(), sfuSpeaking = p.isSpeaking, otherPackets = null))
        }
        return out
    }

    private fun num(s: RTCStats, k: String): Double? = (s.members[k] as? Number)?.toDouble()

    private suspend fun sample(room: Room, prev: HashMap<String, LongArray>, call: CallRoom? = null): BetaCallSampleFfi {
        // calls-3: our own camera's real output (a camera can be published and send nothing — the owner's report showed only the codec).
        var sFps: Double? = null; var sFrames: Long? = null; var sW: Int? = null; var sH: Int? = null; var sBytesDelta: Long? = null
        var rtt: Double? = null
        var audioCodec: String? = null
        var sentCodec: String? = null
        var recvCodec: String? = null
        var sentVideo = false
        var share = false
        var limitation: String? = null
        var route: Pair<String, Boolean>? = null
        var jitter: Double? = null
        var fps: Double? = null
        var dRecv = 0L
        var dLost = 0L
        fun codecOf(r: RTCStatsReport, rtp: RTCStats) = ((rtp.members["codecId"] as? String)?.let { r.statsMap[it] }?.members?.get("mimeType") as? String)?.substringAfter('/')
        fun candidate(r: RTCStatsReport) {
            val pair = r.statsMap.values.firstOrNull { it.type == "candidate-pair" && it.members["state"] == "succeeded" && it.members["nominated"] == true } ?: return
            rtt = rtt ?: num(pair, "currentRoundTripTime")?.let { it * 1000 }
            if (route == null) {
                val local = (pair.members["localCandidateId"] as? String)?.let { r.statsMap[it] }
                val type = local?.members?.get("candidateType") as? String
                val proto = (local?.members?.get("relayProtocol") as? String) ?: (local?.members?.get("protocol") as? String)
                if (proto != null) route = proto to (type == "relay")
            }
        }
        for (pub in room.localParticipant.trackPublications.values) {
            val t = pub.track ?: continue
            val r = runCatching { t.getRTCStats() }.getOrNull() ?: continue
            candidate(r)
            val video = t.kind == Track.Kind.VIDEO
            val rtp = r.statsMap.values.filter { it.type == "outbound-rtp" && it.members["kind"] == (if (video) "video" else "audio") }.maxByOrNull { num(it, "bytesSent") ?: 0.0 } ?: continue
            if (video) {
                if (pub.source == Track.Source.SCREEN_SHARE) share = true else {
                    sentVideo = true
                    // Simulcast: the largest layer that is actually sending frames gives fps / frames / size (the SFU may only take
                    // the low one); if none sends, the busiest layer (fps 0 = the camera delivers nothing). Bytes summed over every layer.
                    val layers = r.statsMap.values.filter { it.type == "outbound-rtp" && it.members["kind"] == "video" }
                    val top = layers.filter { (num(it, "framesPerSecond") ?: 0.0) > 0.0 }.maxByOrNull { num(it, "frameWidth") ?: 0.0 } ?: rtp
                    sFps = num(top, "framesPerSecond") ?: 0.0
                    sFrames = layers.sumOf { num(it, "framesEncoded") ?: 0.0 }.toLong()
                    sW = num(top, "frameWidth")?.toInt(); sH = num(top, "frameHeight")?.toInt()
                    val bytes = layers.sumOf { num(it, "bytesSent") ?: 0.0 }.toLong()
                    val key = "out:" + pub.sid
                    prev[key]?.let { sBytesDelta = (bytes - it[0]).coerceAtLeast(0) }
                    prev[key] = longArrayOf(bytes, 0)
                }
                sentCodec = codecOf(r, rtp) ?: sentCodec
                val why = rtp.members["qualityLimitationReason"] as? String
                if (why == "cpu" || why == "bandwidth") limitation = why
            } else audioCodec = codecOf(r, rtp) ?: audioCodec
        }
        for (p in room.remoteParticipants.values) {
            for (pub in p.trackPublications.values) {
                val t = pub.track ?: continue
                val r = runCatching { t.getRTCStats() }.getOrNull() ?: continue
                candidate(r)
                val video = t.kind == Track.Kind.VIDEO
                val rtp = r.statsMap.values.filter { it.type == "inbound-rtp" && it.members["kind"] == (if (video) "video" else "audio") }.maxByOrNull { num(it, "bytesReceived") ?: 0.0 } ?: continue
                if (video) {
                    num(rtp, "framesPerSecond")?.let { fps = maxOf(fps ?: 0.0, it) }
                    recvCodec = codecOf(r, rtp) ?: recvCodec
                } else {
                    audioCodec = audioCodec ?: codecOf(r, rtp)
                    num(rtp, "jitter")?.let { jitter = maxOf(jitter ?: 0.0, it * 1000) }
                    val recv = (num(rtp, "packetsReceived") ?: 0.0).toLong()
                    val lost = (num(rtp, "packetsLost") ?: 0.0).toLong().coerceAtLeast(0)
                    val before = prev[pub.sid]
                    if (before != null) { dRecv += (recv - before[0]).coerceAtLeast(0); dLost += (lost - before[1]).coerceAtLeast(0) }
                    prev[pub.sid] = longArrayOf(recv, lost)
                }
            }
        }
        val loss = if (dRecv + dLost > 0) dLost * 100.0 / (dRecv + dLost) else null
        return BetaCallSampleFfi(
            rttMs = rtt, lossPct = loss, jitterMs = jitter, fps = fps, audioCodec = audioCodec, videoCodecSent = sentCodec, videoCodecRecv = recvCodec,
            sentVideo = sentVideo, screenShare = share, limitation = limitation, routeProtocol = route?.first, routeRelay = route?.second ?: false,
            sentFps = sFps, sentFramesEncoded = sFrames?.toULong(), sentWidth = sW?.toUInt(), sentHeight = sH?.toUInt(), sentBytesDelta = sBytesDelta?.toULong(),
            capturer = if (sentVideo) call?.capturerState() else null,
        )
    }
}
