package chat.cipherline.nativeapp.calls

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlin.coroutines.resume
import kotlin.coroutines.suspendCoroutine

/**
 * Audio health (gap-calls A9; desktop `audioHealth.ts`, `audioSilenceWatchdog.ts`, `e2eeAudioLag.ts`):
 * the three ways a call goes quietly wrong, measured every 2 s from the real media —
 *  - **our mic is not sending**: the mic is on (not gated, not muted) but the sender's `bytesSent`
 *    has not moved for 8 s (desktop `no_rtp`). Read from the publisher's WebRTC stats.
 *  - **they are not reaching us**: a remote person's mic is on but no decoded audio has arrived from
 *    them for 6 s (the per-track sink in [RemoteVoiceDsp]).
 *  - **we cannot decrypt them**: their audio is there but the frame cryptor never reported OK (6 s).
 * Plus the numbers Settings shows: mic level, gate, send bitrate, each person's level and the
 * leveler's gain. "Output silence recovery / audio unlock" are browser-autoplay problems that do not
 * exist on Android.
 */
object AudioHealth {
    data class Peer(val identity: String, val name: String, val levelDb: Double, val gainDb: Double, val receiving: Boolean, val decrypting: Boolean)
    data class Snapshot(
        val at: Long = 0, val micDb: Float = -90f, val gateOpen: Boolean = true, val sendKbps: Float? = null,
        val peers: List<Peer> = emptyList(), val problem: String? = null,
    )
    val snapshot = MutableStateFlow(Snapshot())

    private const val SEND_TRIP_MS = 8_000L
    private const val RECV_TRIP_MS = 6_000L
    private var lastBytes = -1.0
    private var lastBytesAt = 0L
    private var lastMoved = 0L
    private val badSince = mutableMapOf<String, Long>()

    fun start(room: CallRoom, scope: CoroutineScope): Job = scope.launch {
        lastBytes = -1.0; lastMoved = System.currentTimeMillis(); badSince.clear()
        snapshot.value = Snapshot()
        while (true) {
            delay(2_000)
            val now = System.currentTimeMillis()
            val kbps = outboundKbps(room, now)
            val micOn = room.micOn.value
            val tiles = room.tiles.value
            val dsps = room.audio.remoteDsp()
            val peers = tiles.filter { !it.isLocal }.map { t ->
                val d = dsps[t.identity]
                Peer(t.identity, t.name, d?.levelDb ?: -90.0, d?.leveler?.gainDb ?: 0.0, d != null && now - d.lastDataMs < RECV_TRIP_MS, t.encrypted)
            }
            var problem: String? = null
            // Outbound: enabled + connected + a moving gate, yet no bytes.
            if (micOn && room.phase.value == CallRoom.Phase.Connected && CallAudio.processor.gateOpen && kbps != null && kbps <= 0f && now - lastMoved > SEND_TRIP_MS)
                problem = "Your microphone isn't sending audio"
            for (t in tiles.filter { !it.isLocal && !it.micMuted }) {
                val p = peers.firstOrNull { it.identity == t.identity } ?: continue
                val key = t.identity
                val bad = if (!p.receiving) "recv" else if (!p.decrypting) "e2ee" else null
                if (bad == null) { badSince.remove(key); continue }
                val since = badSince.getOrPut(key) { now }
                if (now - since > RECV_TRIP_MS && problem == null) problem = if (bad == "recv") "Not hearing ${t.name} — their audio stopped arriving" else "Can't decrypt ${t.name}'s audio yet"
            }
            snapshot.value = Snapshot(now, CallAudio.processor.levelDb, CallAudio.processor.gateOpen, kbps, peers, problem)
            chat.cipherline.nativeapp.core.ClLog.i("AudioHealth", "mic=${"%.0f".format(CallAudio.processor.levelDb)}dB gate=${CallAudio.processor.gateOpen} send=${kbps?.let { "%.0f".format(it) }}kbps problem=$problem peers=" +
                peers.joinToString { "${it.name}:${"%.0f".format(it.levelDb)}dB/gain${"%+.1f".format(it.gainDb)}/recv=${it.receiving}/dec=${it.decrypting}" })
        }
    }

    fun stop() { snapshot.value = Snapshot() }

    private suspend fun outboundKbps(room: CallRoom, now: Long): Float? = suspendCoroutine { cont ->
        var done = false
        runCatching {
            room.room.getPublisherRTCStats { report ->
                if (done) return@getPublisherRTCStats; done = true
                val out = report.statsMap.values.firstOrNull { it.type == "outbound-rtp" && it.members["kind"] == "audio" }
                val bytes = (out?.members?.get("bytesSent") as? Number)?.toDouble()
                var kbps: Float? = null
                if (bytes != null) {
                    if (lastBytes >= 0 && now > lastBytesAt) kbps = ((bytes - lastBytes) * 8.0 / (now - lastBytesAt)).toFloat()
                    if (bytes > lastBytes) lastMoved = now
                    lastBytes = bytes; lastBytesAt = now
                }
                cont.resume(kbps)
            }
        }.onFailure { if (!done) { done = true; cont.resume(null) } }
    }

    /** The multi-line text of Settings > Voice > Audio health (live while a call is up). */
    @Composable
    fun summaryText(): String {
        val s by snapshot.collectAsState()
        if (s.at == 0L) return "No data yet — join a call to see live numbers."
        return buildString {
            append("Mic ${"%.0f".format(s.micDb)} dB").append(if (s.gateOpen) " · open" else " · gated")
            s.sendKbps?.let { append(" · sending ${"%.0f".format(it)} kbps") }
            if (s.peers.isEmpty()) append("\nNobody else to hear yet.")
            s.peers.forEach { p -> append("\n${p.name}: ").append(if (!p.receiving) "no audio" else "${"%.0f".format(p.levelDb)} dB (gain ${"%+.1f".format(p.gainDb)} dB)").append(if (p.decrypting) "" else " · securing") }
            s.problem?.let { append("\n⚠ ").append(it) }
        }
    }
}

/** A small amber pill when the health watchdog has tripped; nothing otherwise. */
@Composable
fun AudioHealthChip() {
    val s by AudioHealth.snapshot.collectAsState()
    val p = s.problem ?: return
    Row(
        Modifier.clip(RoundedCornerShape(50)).background(Color(0x33FFB020)).padding(horizontal = 12.dp, vertical = 6.dp)
            .semantics { contentDescription = "Audio problem: $p" },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ClIcon(ClIcons.Volume, 14.dp, Color(0xFFFFB020))
        ClText("  $p", Cl.Roles.caption, maxLines = 2)
    }
}
