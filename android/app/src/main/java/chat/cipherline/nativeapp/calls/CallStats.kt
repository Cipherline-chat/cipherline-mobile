package chat.cipherline.nativeapp.calls

import io.livekit.android.room.Room
import io.livekit.android.room.track.Track
import livekit.org.webrtc.RTCStats
import livekit.org.webrtc.RTCStatsReport

/**
 * Call stats for the stats sheet (desktop CallStatsPill / StreamStatsHud / useCallStats): WebRTC
 * getStats per published / subscribed track, reduced to what a person can read — round trip,
 * resolution, frame rate, codec, bitrate (from two samples), loss and jitter. Read-only: nothing
 * here is sent anywhere (no metadata leaves the device).
 */
object CallStats {
    data class Stream(
        val kind: String,
        val codec: String?,
        val width: Int?,
        val height: Int?,
        val fps: Double?,
        val bytes: Long,
        val packets: Long?,
        val packetsLost: Long?,
        val jitterMs: Double?,
        val atUs: Double,
        /** Receive-side video detail (null on audio / send): what the decoder actually did — see [RxVideoDiag]. */
        val rx: Rx? = null,
    )

    /** inbound-rtp video counters (W3C stats names), as the phone's decoder reports them. */
    data class Rx(
        val framesReceived: Long, val framesDecoded: Long, val framesDropped: Long, val keyFramesDecoded: Long,
        val pli: Long, val nack: Long, val fir: Long,
        val freezeCount: Long, val freezeMs: Long,
        /** Decoder implementation name as WebRTC reports it ("MediaCodec…" / "libvpx" / "OpenH264"…). */
        val decoder: String?, val powerEfficient: Boolean?,
        /** Average jitter-buffer delay (ms) over the stream so far. */
        val jitterBufferMs: Double?,
        /** Full codec mime ("video/H264") and its fmtp (profile-level-id lives here). */
        val mime: String?, val fmtp: String?,
    )

    /** [local] / [remote] are keyed by a stable track key; remote also carries the identity. */
    data class Sample(
        val rttMs: Double?,
        val local: Map<String, Stream>,
        val remote: Map<String, Pair<String, Stream>>,
    )

    suspend fun sample(room: Room): Sample {
        var rtt: Double? = null
        val local = mutableMapOf<String, Stream>()
        val remote = mutableMapOf<String, Pair<String, Stream>>()
        for (pub in room.localParticipant.trackPublications.values) {
            val t = pub.track ?: continue
            val r = runCatching { t.getRTCStats() }.getOrNull() ?: continue
            rtt = rtt ?: roundTripMs(r)
            stream(r, outbound = true, kind = kindOf(t))?.let { local["${pub.sid}"] = it }
        }
        for (p in room.remoteParticipants.values) {
            val id = p.identity?.value ?: continue
            for (pub in p.trackPublications.values) {
                val t = pub.track ?: continue
                val r = runCatching { t.getRTCStats() }.getOrNull() ?: continue
                rtt = rtt ?: roundTripMs(r)
                stream(r, outbound = false, kind = kindOf(t))?.let { remote["${pub.sid}"] = id to it }
            }
        }
        return Sample(rtt, local, remote)
    }

    /** One outbound simulcast layer of our own camera (calls-4: what the SFU / viewers actually got, layer by layer). */
    data class TxLayer(val rid: String, val width: Int?, val height: Int?, val fps: Double, val bytes: Long, val active: Boolean?, val limit: String?, val encoder: String?)

    /** Our published camera's outbound layers, lowest first (q, h, f). Empty = no camera track / no stats. */
    suspend fun cameraLayers(room: Room): List<TxLayer> {
        val t = room.localParticipant.getTrackPublication(Track.Source.CAMERA)?.track ?: return emptyList()
        val r = runCatching { t.getRTCStats() }.getOrNull() ?: return emptyList()
        val order = listOf("q", "h", "f")
        return r.statsMap.values.filter { it.type == "outbound-rtp" && it.members["kind"] == "video" }.map {
            TxLayer(
                rid = (it.members["rid"] as? String) ?: "-", width = num(it, "frameWidth")?.toInt(), height = num(it, "frameHeight")?.toInt(),
                fps = num(it, "framesPerSecond") ?: 0.0, bytes = (num(it, "bytesSent") ?: 0.0).toLong(), active = it.members["active"] as? Boolean,
                limit = (it.members["qualityLimitationReason"] as? String)?.takeIf { w -> w != "none" }, encoder = it.members["encoderImplementation"] as? String,
            )
        }.sortedBy { order.indexOf(it.rid).let { i -> if (i < 0) 9 else i } }
    }

    /** One outbound layer of our own SCREEN SHARE with the numbers that explain a slow start (share-ramp). */
    data class ShareTxLayer(
        val rid: String, val width: Int?, val height: Int?, val fps: Double, val bytes: Long, val active: Boolean?, val limit: String?,
        val encoder: String?, val keyFrames: Long, val pli: Long, val nack: Long, val targetBps: Long?, val framesEncoded: Long,
    )

    /** Our published share's outbound layers, lowest first (q, h, f). Empty = not sharing / no stats. */
    suspend fun shareLayers(room: Room): List<ShareTxLayer> {
        val t = room.localParticipant.getTrackPublication(Track.Source.SCREEN_SHARE)?.track ?: return emptyList()
        val r = runCatching { t.getRTCStats() }.getOrNull() ?: return emptyList()
        val order = listOf("q", "h", "f")
        return r.statsMap.values.filter { it.type == "outbound-rtp" && it.members["kind"] == "video" }.map {
            ShareTxLayer(
                rid = (it.members["rid"] as? String) ?: "-", width = num(it, "frameWidth")?.toInt(), height = num(it, "frameHeight")?.toInt(),
                fps = num(it, "framesPerSecond") ?: 0.0, bytes = (num(it, "bytesSent") ?: 0.0).toLong(), active = it.members["active"] as? Boolean,
                limit = (it.members["qualityLimitationReason"] as? String)?.takeIf { w -> w != "none" }, encoder = it.members["encoderImplementation"] as? String,
                keyFrames = (num(it, "keyFramesEncoded") ?: 0.0).toLong(), pli = (num(it, "pliCount") ?: 0.0).toLong(), nack = (num(it, "nackCount") ?: 0.0).toLong(),
                targetBps = num(it, "targetBitrate")?.toLong(), framesEncoded = (num(it, "framesEncoded") ?: 0.0).toLong(),
            )
        }.sortedBy { order.indexOf(it.rid).let { i -> if (i < 0) 9 else i } }
    }

    /**
     * The layers as short words for the call report ("q 160x284@15", "h off"): a layer that sends no frames is "off" (the SFU paused it
     * because nobody asked for that size — dynacast — or the capturer delivers nothing; the report's `capturer` field tells which).
     */
    fun layerWords(layers: List<TxLayer>): List<String> = layers.map { l ->
        if (l.fps <= 0.0 || l.width == null || l.height == null) "${l.rid} off" + (if (l.active == false) " paused" else "")
        else "${l.rid} ${l.width}x${l.height}@${Math.round(l.fps)}"
    }

    /** kbit/s between two samples of the same stream, or null. */
    fun kbps(prev: Stream?, cur: Stream): Int? {
        if (prev == null) return null
        val dt = (cur.atUs - prev.atUs) / 1_000_000.0
        if (dt <= 0.2) return null
        return (((cur.bytes - prev.bytes).coerceAtLeast(0) * 8) / dt / 1000).toInt()
    }

    private fun kindOf(t: Track) = if (t.kind == Track.Kind.VIDEO) "video" else "audio"

    private fun num(s: RTCStats, k: String): Double? = (s.members[k] as? Number)?.toDouble()

    private fun roundTripMs(r: RTCStatsReport): Double? =
        r.statsMap.values.firstOrNull { it.type == "candidate-pair" && it.members["state"] == "succeeded" && it.members["nominated"] == true }
            ?.let { num(it, "currentRoundTripTime") }?.let { it * 1000 }

    private fun stream(r: RTCStatsReport, outbound: Boolean, kind: String): Stream? {
        val type = if (outbound) "outbound-rtp" else "inbound-rtp"
        // Simulcast sends several layers: the one with the most bytes is the one people see most.
        val rtp = r.statsMap.values.filter { it.type == type && it.members["kind"] == kind }
            .maxByOrNull { num(it, if (outbound) "bytesSent" else "bytesReceived") ?: 0.0 } ?: return null
        val codec = (rtp.members["codecId"] as? String)?.let { r.statsMap[it] }?.members?.get("mimeType") as? String
        val codecStats = (rtp.members["codecId"] as? String)?.let { r.statsMap[it] }
        val rx = if (!outbound && kind == "video") Rx(
            framesReceived = (num(rtp, "framesReceived") ?: 0.0).toLong(),
            framesDecoded = (num(rtp, "framesDecoded") ?: 0.0).toLong(),
            framesDropped = (num(rtp, "framesDropped") ?: 0.0).toLong(),
            keyFramesDecoded = (num(rtp, "keyFramesDecoded") ?: 0.0).toLong(),
            pli = (num(rtp, "pliCount") ?: 0.0).toLong(), nack = (num(rtp, "nackCount") ?: 0.0).toLong(), fir = (num(rtp, "firCount") ?: 0.0).toLong(),
            freezeCount = (num(rtp, "freezeCount") ?: 0.0).toLong(), freezeMs = ((num(rtp, "totalFreezesDuration") ?: 0.0) * 1000).toLong(),
            decoder = rtp.members["decoderImplementation"] as? String,
            powerEfficient = rtp.members["powerEfficientDecoder"] as? Boolean,
            jitterBufferMs = num(rtp, "jitterBufferDelay")?.let { d -> num(rtp, "jitterBufferEmittedCount")?.takeIf { it > 0 }?.let { d / it * 1000 } },
            mime = codecStats?.members?.get("mimeType") as? String,
            fmtp = codecStats?.members?.get("sdpFmtpLine") as? String,
        ) else null
        val remoteIn = if (outbound) r.statsMap.values.firstOrNull { it.type == "remote-inbound-rtp" && it.members["kind"] == kind } else null
        return Stream(
            kind = kind,
            codec = codec?.substringAfter('/'),
            width = num(rtp, "frameWidth")?.toInt(),
            height = num(rtp, "frameHeight")?.toInt(),
            fps = num(rtp, "framesPerSecond"),
            bytes = (num(rtp, if (outbound) "bytesSent" else "bytesReceived") ?: 0.0).toLong(),
            packets = num(rtp, if (outbound) "packetsSent" else "packetsReceived")?.toLong(),
            packetsLost = (if (outbound) remoteIn?.let { num(it, "packetsLost") } else num(rtp, "packetsLost"))?.toLong(),
            jitterMs = (if (outbound) remoteIn?.let { num(it, "jitter") } else num(rtp, "jitter"))?.let { it * 1000 },
            atUs = rtp.timestampUs,
            rx = rx,
        )
    }
}
