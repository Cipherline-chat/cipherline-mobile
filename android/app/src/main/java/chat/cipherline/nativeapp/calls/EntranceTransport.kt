package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.core.ClLog as Log
import chat.cipherline.nativeapp.core.Core
import uniffi.cl_ffi.EntranceReceiverFfi
import uniffi.cl_ffi.EntrancePlannerFfi
import uniffi.cl_ffi.entranceCustomId
import uniffi.cl_ffi.entranceDeriveKey
import uniffi.cl_ffi.entranceListenerGain
import uniffi.cl_ffi.entranceSeal
import uniffi.cl_ffi.entranceTopic
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Custom entrance sounds, device to device inside the call (desktop `EntranceSoundTransport.tsx`). One per call.
 *
 * SEND: once connected and YOUR server personalization says `custom:<id>` and this device holds that sound, it is
 * sent - sealed in the core under a key derived from the call key - to every peer that does not have it yet: everyone
 * present when you connect, then each person who joins. Deduped and rate-limited by the core planner. No call key,
 * no send. RECEIVE: packets on the entrance topic go through the core receiver (rate limit, AES-GCM, bounded
 * reassembly, hash == id), then the id must equal the one in the sender's server personalization, it must decode, and its
 * listener gain is measured; only then it is cached for [EntranceSounds.onJoin].
 */
class EntranceTransport private constructor(private val room: CallRoom, private val scope: CoroutineScope) {
    private val receiver = EntranceReceiverFfi()
    private val planner = EntrancePlannerFfi()
    private var kick: Job? = null
    private var sending = false
    private var known = emptySet<String>()
    @Volatile private var keyFor: Pair<ByteArray, ByteArray?>? = null

    private fun me() = room.room.localParticipant.identity?.value

    /** The entrance-sound key for the CURRENT call key (re-derived when it rotates). */
    private fun key(): ByteArray? {
        val ck = room.callKey ?: return null
        keyFor?.let { if (it.first.contentEquals(ck)) return it.second }
        val k = runCatching { entranceDeriveKey(android.util.Base64.encodeToString(ck, android.util.Base64.NO_WRAP)) }.getOrNull()
        keyFor = ck to k
        return k
    }

    private fun start() {
        scope.launch {
            room.dataEvents.collect { e ->
                if (e.topic != entranceTopic()) return@collect
                val sender = e.participant?.identity?.value ?: return@collect
                launch(Dispatchers.Default) { onPacket(sender, e.data) }
            }
        }
        // Joins / leaves: ask again on every roster change (a leaver is remembered by the planner, not re-sent within 30 s).
        scope.launch {
            room.tiles.collect { tiles ->
                val ids = tiles.filter { !it.isLocal }.map { it.identity }.toSet()
                (known - ids).forEach { receiver.forget(it); planner.left(it) }
                val joined = ids - known
                known = ids
                if (joined.isNotEmpty()) schedule(150)
            }
        }
        // Your own sound changed (picked, replaced, removed) or the personalization landed: try again.
        scope.launch { OwnEntranceSound.version.collect { schedule(150) } }
        scope.launch { delay(1_500); schedule(0) } // a second look in case the roster filled in after Connected
    }

    private fun schedule(ms: Long) {
        kick?.cancel()
        kick = scope.launch(Dispatchers.Default) { delay(ms); run() }
    }

    private suspend fun run() {
        if (sending || room.phase.value != CallRoom.Phase.Connected) return
        val self = me() ?: return
        CallPersonalization.request(listOf(self))
        // What your profile says NOW, not what was cached.
        val mine = runCatching { CallPersonalization.readStrict(self, 5_000) }.getOrNull()?.sound
        val id = entranceCustomId(mine ?: "") ?: return
        val peers = room.room.remoteParticipants.values.mapNotNull { it.identity?.value }.filterNot { ShareAudioHelper.isHelper(it) }
        if (peers.isEmpty()) return
        val own = OwnEntranceSound.current()
        if (own?.id != id) return // this device does not hold the sound you chose
        val plan = planner.plan(peers, id, System.currentTimeMillis())
        when (plan.action) {
            "retry" -> { schedule(plan.retryInMs); return }
            "send" -> {}
            else -> return
        }
        val key = key() ?: return // never send without the call key
        val bytes = withContext(Dispatchers.IO) { Core.engine.ownEntranceSoundBytes() } ?: return
        sending = true
        try {
            val packets = entranceSeal(key, id, bytes, self)
            for (p in packets) if (!room.publishData(p, entranceTopic(), plan.to)) { Log.w(TAG, "send failed"); return }
            planner.markSent(plan.to, id, System.currentTimeMillis())
            Log.i(TAG, "sent:${id.take(8)} to ${plan.to.size} (${packets.size} packets)")
        } finally { sending = false }
    }

    private suspend fun onPacket(sender: String, payload: ByteArray) {
        val r = receiver.onPacket(sender, payload, key(), System.currentTimeMillis())
        if (r.status != "complete") { if (r.status != "pending" && r.status != "have" && r.status != "duplicate") Log.i(TAG, "rx:${r.status}"); return }
        val id = r.id ?: return
        val bytes = r.bytes ?: return
        // It must be the sound the SENDER chose (their server personalization), so nobody can push one for someone who did not.
        var expected = runCatching { CallPersonalization.readStrict(sender).sound }.getOrNull()?.let { entranceCustomId(it) }
        // They may have just changed their sound (the cached read is older than that): look once more, fresh, before refusing.
        if (expected != id) expected = runCatching { CallPersonalization.readStrict(sender, 0).sound }.getOrNull()?.let { entranceCustomId(it) }
        if (expected != id) { Log.i(TAG, "rx:not-expected"); return }
        val pcm = EntranceAudio.decodeBytes(bytes, RECEIVE_MAX_SECONDS) ?: run { Log.i(TAG, "rx:undecodable"); return }   // security-3 L-4: the sender cap is 2.5 s, not 30
        val gain = entranceListenerGain(EntranceAudio.toBytes(pcm.samples), 1u, pcm.rate.toUInt())
        if (!(gain > 0.0)) { Log.i(TAG, "rx:silent"); return }
        ReceivedSounds.put(ReceivedSounds.Sound(id, pcm.samples, pcm.rate, gain))
        receiver.markHave(id)
        Log.i(TAG, "rx:stored ${id.take(8)} gain=${"%.2f".format(gain)} from $sender")
    }

    companion object {
        private const val TAG = "EntranceTransport"
        /** A received clip is at most the sender cap (2.5 s) plus slack; anything longer is refused before it is decoded to PCM. */
        const val RECEIVE_MAX_SECONDS = 3.0
        fun start(room: CallRoom, scope: CoroutineScope): EntranceTransport = EntranceTransport(room, scope).also { it.start() }
    }
}
