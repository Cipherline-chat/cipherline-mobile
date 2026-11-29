package chat.cipherline.nativeapp.calls

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import chat.cipherline.nativeapp.core.ClLog as Log
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONObject
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin

/**
 * Entrance sounds (desktop utils/entranceSounds.ts, entranceJoin.ts, entranceSoundGate.ts): the ten
 * built-in cues a person picks to be played to everyone in a call when they join, synthesised here
 * from the same recipes (no files). The joiner's CURRENT choice is read from
 * GET /v1/personalization?ids=<id> (`entrance_sound`). A `custom:<id>` choice plays the sound that
 * reached this device in the call (EntranceTransport, verified), else the default (bubble-pop) rather
 * than silence, as desktop does when a custom sound does not arrive in time. Listener rules: the switch `call.play_entrance_sounds`
 * (default on), per-person mute `call.entrance_muted.<id>`, a 30 s rejoin window per person and a
 * 2 s global gap. Volume 0.6 x master, through the call route like the other cues.
 */
object EntranceSounds {
    private const val TAG = "EntranceSounds"
    private const val SR = 24000
    const val DEFAULT_ID = "bubble-pop"
    private const val REJOIN_MS = 30_000L
    private const val GAP_MS = 2_000L
    val IDS = listOf("bubble-pop", "sonar-ping", "tide-chime", "glass-drop", "kelp-pluck", "wave-swell", "deep-bell", "coral-arp", "lantern-twinkle", "soft-knock")

    private val lastPlayed = mutableMapOf<String, Long>()
    private var lastAny = 0L
    private val cache = mutableMapOf<String, ShortArray>()

    private fun alloc(sec: Double) = FloatArray((sec * SR).toInt())
    private fun note(b: FloatArray, startS: Double, freq: Double, durS: Double, amp: Double, decay: Double, partials: List<Pair<Double, Double>> = listOf(1.0 to 1.0), attack: Double = 0.004) {
        val start = (startS * SR).toInt(); val n = (durS * SR).toInt()
        var i = 0
        while (i < n && start + i < b.size) {
            val t = i.toDouble() / SR
            val env = min(1.0, t / attack) * exp(-decay * t)
            var s = 0.0
            for ((m, a) in partials) s += a * sin(2 * PI * freq * m * t)
            b[start + i] += (amp * env * s).toFloat(); i++
        }
    }
    private fun lcg(seed: Int): () -> Double { var x = seed.toLong() and 0xffffffffL; return { x = (x * 1664525L + 1013904223L) and 0xffffffffL; x / 2147483648.0 - 1 } }

    private fun recipe(id: String): FloatArray? = when (id) {
        "bubble-pop" -> alloc(0.28).also { b ->
            var ph = 0.0
            for (i in 0 until (0.12 * SR).toInt()) { val t = i.toDouble() / SR; ph += 2 * PI * (320 + 900 * (t / 0.12)) / SR; b[i] += (sin(ph) * exp(-14 * t)).toFloat() }
            note(b, 0.1, 880.0, 0.15, 0.35, 22.0)
        }
        "sonar-ping" -> alloc(1.15).also { note(it, 0.0, 1318.5, 0.7, 1.0, 6.5); note(it, 0.36, 1318.5, 0.7, 0.32, 7.5) }
        "tide-chime" -> alloc(0.95).also { val bell = listOf(1.0 to 1.0, 2.01 to 0.35, 3.9 to 0.12); note(it, 0.0, 659.3, 0.6, 0.8, 5.5, bell); note(it, 0.17, 987.8, 0.75, 0.8, 4.5, bell) }
        "glass-drop" -> alloc(0.5).also { note(it, 0.0, 2093.0, 0.4, 0.7, 11.0, listOf(1.0 to 1.0, 1.5 to 0.4, 2.76 to 0.18), 0.001); note(it, 0.045, 3136.0, 0.3, 0.35, 15.0, listOf(1.0 to 1.0), 0.001) }
        "kelp-pluck" -> alloc(0.7).also { b ->
            val period = (SR / 196.0).roundToInt(); val rnd = lcg(7)
            val line = FloatArray(period) { rnd().toFloat() }
            for (i in b.indices) { val j = i % period; val cur = line[j]; b[i] = cur; line[j] = 0.5f * (cur + line[(j + 1) % period]) * 0.996f }
        }
        "wave-swell" -> alloc(1.3).also { b ->
            val rnd = lcg(11); var lp = 0.0
            for (i in b.indices) { val x = i.toDouble() / b.size; val swell = sin(PI * x).pow(2); lp += (rnd() - lp) * (0.04 + 0.14 * swell); b[i] = (lp * swell).toFloat() }
        }
        "deep-bell" -> alloc(1.45).also { note(it, 0.0, 220.0, 1.4, 0.9, 2.6, listOf(1.0 to 1.0, 2.0 to 0.5, 2.76 to 0.3, 5.4 to 0.12), 0.006) }
        "coral-arp" -> alloc(0.62).also { b -> listOf(523.25, 659.25, 783.99, 1046.5).forEachIndexed { k, f -> note(b, k * 0.085, f, 0.3, 0.7, 11.0, listOf(1.0 to 1.0, 2.0 to 0.2)) } }
        "lantern-twinkle" -> alloc(0.8).also { b -> listOf(0.0 to 2637.0, 0.09 to 3136.0, 0.19 to 2349.0, 0.3 to 3951.0, 0.43 to 3136.0).forEachIndexed { k, (s, f) -> note(b, s, f, 0.25, 0.5 - k * 0.04, 14.0, listOf(1.0 to 1.0, 2.0 to 0.12), 0.001) } }
        "soft-knock" -> alloc(0.4).also { b ->
            for (start in listOf(0.0, 0.15)) {
                var ph = 0.0; val s0 = (start * SR).toInt()
                for (i in 0 until (0.1 * SR).toInt()) { val t = i.toDouble() / SR; ph += 2 * PI * (170 - 700 * t) / SR; b[s0 + i] += (sin(ph) * exp(-38 * t) * (if (start > 0) 0.8 else 1.0)).toFloat() }
            }
        }
        else -> null
    }

    /** Desktop finish(): edge fades, then normalise the peak to 0.8. */
    private fun render(id: String): ShortArray? = cache.getOrPut(id) {
        val b = recipe(id) ?: return null
        val fade = (0.012 * SR).toInt()
        for (i in 0 until min(fade, b.size)) { b[b.size - 1 - i] *= i.toFloat() / fade; b[i] *= min(1f, i / 24f) }
        var peak = 0f; for (v in b) peak = max(peak, abs(v))
        val g = if (peak > 0) 0.8f / peak else 1f
        ShortArray(b.size) { (b[it] * g * 32767).coerceIn(-32767f, 32767f).toInt().toShort() }
    }

    /** A value this build can show: a built-in id or `custom:<32 hex>`. Anything else reads as "none" (desktop isEntranceSoundValue). */
    fun isValue(v: String?) = v != null && (v in IDS || customId(v) != null)
    /** `custom:<id>` -> `<id>`. */
    fun customId(v: String?): String? = v?.let { CUSTOM_RE.matchEntire(it)?.groupValues?.get(1) }
    private val CUSTOM_RE = Regex("^custom:([0-9a-f]{32})$")

    /** Desktop customEntranceVolume: the built-in level times the listener gain measured on decode, so a custom sound is never louder than a built-in. */
    fun customVolume(gain: Double) = (0.6 * gain.coerceIn(0.0, 1.0)).toFloat()

    /** Someone else's verified custom sound, through the same path as a built-in (switch / master volume). False when silent. */
    fun playCustom(s: ReceivedSounds.Sound): Boolean {
        val vol = CallSounds.resolveVolume(customVolume(s.gain)) ?: return false
        EntranceAudio.play(s.pcm, s.rate, vol, "custom:${s.id.take(8)}")
        return true
    }

    /** Preview YOUR custom sound in Settings: always audible, at the master level, same cap. */
    fun previewCustom(pcm: ShortArray, rate: Int, gain: Double) {
        val vol = customVolume(gain) * (runCatching { Core.engine.setting("notif.master_volume") }.getOrNull()?.toFloatOrNull()?.div(100f) ?: 0.8f)
        if (vol > 0f) EntranceAudio.play(pcm, rate, vol, "preview")
    }

    /** Plays a built-in entrance sound at 0.6 x master; false when silent or unknown. */
    fun play(id: String): Boolean {
        val vol = CallSounds.resolveVolume(0.6f) ?: return false
        val pcm = render(id) ?: return false
        val track = AudioTrack.Builder()
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build())
            .setAudioFormat(AudioFormat.Builder().setSampleRate(SR).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
            .setBufferSizeInBytes(pcm.size * 2).setTransferMode(AudioTrack.MODE_STATIC).build()
        track.write(pcm, 0, pcm.size)
        track.setVolume(vol)
        track.setNotificationMarkerPosition(pcm.size)
        track.setPlaybackPositionUpdateListener(object : AudioTrack.OnPlaybackPositionUpdateListener {
            override fun onMarkerReached(t: AudioTrack) { t.release() }
            override fun onPeriodicNotification(t: AudioTrack) {}
        })
        track.play()
        Log.i(TAG, "play:$id@${"%.2f".format(vol)}")
        return true
    }

    private fun on(k: String, d: Boolean) = runCatching { Core.engine.setting(k) }.getOrNull()?.toBooleanStrictOrNull() ?: d

    /**
     * One observed join of [userId] (never yourself): desktop entranceJoin.ts. The listener switch / mute first, then their
     * CURRENT choice (a failed read is retried inside 1.5 s, then the default plays: "unknown" never reads as "none"; a
     * read that succeeds with no sound is silence). A `custom:<id>` plays only if that exact sound already reached this
     * device, verified; a transfer under way gets 1.5 s from the join to land, then the default plays (never silence).
     * Only a person with something playable goes through the rejoin window / global gap.
     */
    suspend fun onJoin(userId: String) {
        if (CallDnd.active()) { Log.i(TAG, "skip:$userId dnd"); return } // no call sound under Do Not Disturb
        if (!on("call.play_entrance_sounds", true) || on("call.entrance_muted.$userId", false)) { Log.i(TAG, "skip:$userId disabled/muted"); return }
        val joinedAt = System.currentTimeMillis()
        var choice: String? = DEFAULT_ID
        var read = false
        for (d in listOf(0L, 200L, 400L, 700L)) {
            delay(d)
            val e = runCatching { CallPersonalization.readStrict(userId) }.getOrNull()
            if (e != null) { read = true; choice = e.sound; break }
            if (System.currentTimeMillis() + 200 - joinedAt > 1_500) break
        }
        if (!read) { Log.i(TAG, "selection unavailable for $userId: default"); choice = DEFAULT_ID }
        if (choice == null) { Log.i(TAG, "skip:$userId has no entrance sound"); return }
        var play: () -> Boolean
        val custom = customId(choice)
        if (custom != null) {
            val got = ReceivedSounds.waitFor(custom, maxOf(0L, joinedAt + 1_500L - System.currentTimeMillis()))
            if (got != null && got.gain > 0.0) play = { playCustom(got) }
            else { Log.i(TAG, "custom sound did not arrive in time for $userId: default"); play = { play(DEFAULT_ID) } }
        } else if (choice in IDS) { val id = choice; play = { play(id) } }
        else { Log.i(TAG, "skip:$userId unknown sound"); return }
        val now = System.currentTimeMillis()
        synchronized(this) {
            if (now - (lastPlayed[userId] ?: 0L) < REJOIN_MS) { Log.i(TAG, "skip:$userId rejoin"); return }
            if (now - lastAny < GAP_MS) { Log.i(TAG, "skip:$userId busy"); return }
            lastPlayed[userId] = now; lastAny = now
        }
        if (!play()) synchronized(this) { lastPlayed.remove(userId) }
    }
}
