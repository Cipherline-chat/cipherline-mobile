package chat.cipherline.nativeapp.calls

import java.util.concurrent.ConcurrentHashMap

/**
 * Instant "is this person speaking?" from the audio itself (speaking-fast, owner 2026-11-24: "speaking indicators on the mobile app are
 * really slow, I want them to be instant for both ends").
 *
 * LiveKit's `Participant.isSpeaking` is the SFU's active-speaker list (smoothed, updated ~1 s apart; a local flag that polls stats), so
 * the ring used to light late and linger. Desktop reads the audio: `apps/desktop/src/utils/speakingAnalyser.ts`, shared by every call
 * surface through `components/call/VideoTile.tsx` (`subscribeFastSpeaking` / `useFastIsSpeaking`):
 *   - RMS of the track's samples against ONE fixed threshold, 0.001 linear = -60 dBFS ("if you can hear them, their ring is lit");
 *   - ATTACK is instant (the first window over the threshold lights it); RELEASE is 300 ms after the first quiet window, and a loud
 *     window inside that gap cancels the release;
 *   - polled every 30 ms over a window longer than the poll (2048 samples = 43 ms), so no sound falls between two polls;
 *   - local = the published mic track (post processing), remote = the decoded track; the UI then hides it for muted / deafened people.
 * Desktop ORs this with LiveKit's flag; on a phone the flag is only a FALLBACK for a person whose audio we are not reading (no track
 * yet / not subscribed): ORing would hold every ring on for the SFU's ~1 s lag after the voice stopped.
 *
 * Phones feed [Source.feedEnergy] with the decoded remote PCM (the `RemoteVoiceDsp` sink the receive leveler already runs: no second
 * analyser) and with the capture hook's post-engine level of OUR mic ([LOCAL]). A window is [WINDOW_MS] of audio (the 30 ms poll).
 * Nothing allocates per frame; the logic is a handful of arithmetic ops on the audio thread.
 *
 * Kept in Kotlin + Swift (mirrored, same tests) rather than in the Rust core: it is ~25 lines of state and the alternative is one
 * uniffi / JNI call per 10 ms frame per participant, which costs more than the logic.
 */
object SpeakingFast {
    /** RMS (linear, full scale 1) above which the ring is lit: -60 dBFS. Desktop `SPEAKING_THRESHOLD`. */
    const val THRESHOLD = 0.001
    /** Desktop `RELEASE_MS`. */
    const val RELEASE_MS = 300L
    /** Desktop `POLL_MS`: a window is at least this much audio, so the verdict is never older than ~30 ms. */
    const val WINDOW_MS = 30.0
    /** No audio for this long = nothing is being heard from this person (a muted / paused track): treated as quiet windows. */
    const val SILENT_AFTER_MS = 60L
    /** No audio for this long = this person's audio is not being read at all: the SFU flag decides ([effective]). */
    const val UNAVAILABLE_AFTER_MS = 1_500L
    /** The key of our own microphone. */
    const val LOCAL = "\u0000local"
    /** Dev builds only (`dev.speaking_slow=true`): switch the whole path off to measure the old SFU-flag behaviour on the same build. */
    @Volatile var enabled = true

    /** Pure state machine: threshold, instant attack, [releaseMs] hang. Time is injected. */
    class Detector(private val threshold: Double = THRESHOLD, private val releaseMs: Long = RELEASE_MS) {
        var speaking = false; private set
        private var quietSince = -1L

        /** One analysed window. Returns the speaking state after it. */
        fun update(rms: Double, nowMs: Long): Boolean {
            if (rms > threshold) { quietSince = -1L; speaking = true }
            else if (speaking) {
                if (quietSince < 0) quietSince = nowMs
                if (nowMs - quietSince >= releaseMs) { speaking = false; quietSince = -1L }
            }
            return speaking
        }

        fun reset() { speaking = false; quietSince = -1L }
    }

    /** One person's audio: windows the incoming energy and runs a [Detector]. Called from audio threads; the lock is uncontended. */
    class Source(private val clock: () -> Long = System::currentTimeMillis) {
        private val d = Detector()
        private var sumSq = 0.0; private var count = 0L; private var winMs = 0.0
        @Volatile var lastFrameMs = 0L; private set
        @Volatile var speaking = false; private set

        /** [sumSq] over [samples] samples (full scale 1) that together last [durMs] ms. Returns true when [speaking] changed. */
        @Synchronized fun feedEnergy(sumSq: Double, samples: Int, durMs: Double): Boolean {
            if (!enabled || samples <= 0 || durMs <= 0.0) return false
            val now = clock()
            lastFrameMs = now
            this.sumSq += sumSq; count += samples; winMs += durMs
            if (winMs < WINDOW_MS) return false
            val rms = Math.sqrt(this.sumSq / count)
            this.sumSq = 0.0; count = 0; winMs = 0.0
            return apply(d.update(rms, now))
        }

        /** A level in dBFS for [durMs] ms of audio (the capture hook's engine meter). */
        fun feedDb(db: Float, durMs: Double): Boolean = feedEnergy(Math.pow(10.0, db / 10.0), 1, durMs)

        /** No frames are arriving: after [SILENT_AFTER_MS] that is silence, so the release can run. Returns true when [speaking] changed. */
        @Synchronized fun poll(nowMs: Long = clock()): Boolean {
            if (!speaking || nowMs - lastFrameMs < SILENT_AFTER_MS) return false
            return apply(d.update(0.0, nowMs))
        }

        /** Whether this person's audio is being read right now. */
        fun available(nowMs: Long = clock()): Boolean = lastFrameMs != 0L && nowMs - lastFrameMs <= UNAVAILABLE_AFTER_MS

        @Synchronized fun reset() { d.reset(); sumSq = 0.0; count = 0; winMs = 0.0; lastFrameMs = 0L; speaking = false }

        private fun apply(now: Boolean): Boolean { val changed = now != speaking; speaking = now; return changed }
    }

    private val sources = ConcurrentHashMap<String, Source>()
    /** Called (on an audio thread) whenever anyone's state changed: the call coalesces it to the main thread. */
    @Volatile var listener: (() -> Unit)? = null

    fun source(key: String): Source = sources.getOrPut(key) { Source() }
    fun drop(key: String) { sources.remove(key)?.let { if (it.speaking) { it.reset(); listener?.invoke() } } }
    fun clear() { sources.clear() }

    /** Feed a decoded 16-bit little-endian PCM block of [key] (a remote voice track, or our mic). */
    fun feed(key: String, sumSq: Double, samples: Int, durMs: Double) { if (source(key).feedEnergy(sumSq, samples, durMs)) listener?.invoke() }
    fun feedDb(key: String, db: Float, durMs: Double) { if (source(key).feedDb(db, durMs)) listener?.invoke() }

    /** Anyone lit right now (the call runs a watchdog only while this is true). */
    fun anySpeaking(): Boolean = sources.values.any { it.speaking }

    /** Release anyone whose audio stopped arriving. Returns true when something changed. */
    fun pollAll(nowMs: Long = System.currentTimeMillis()): Boolean { var c = false; for (s in sources.values) if (s.poll(nowMs)) c = true; return c }

    /** The verdict for [key]: the audio when it is being read, else the SFU's flag [sfuFlag]. */
    fun effective(key: String, sfuFlag: Boolean, nowMs: Long = System.currentTimeMillis()): Boolean {
        if (!enabled) return sfuFlag
        val s = sources[key] ?: return sfuFlag
        return if (s.available(nowMs)) s.speaking else sfuFlag
    }
}
