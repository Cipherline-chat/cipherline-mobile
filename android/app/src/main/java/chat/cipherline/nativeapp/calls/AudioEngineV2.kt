package chat.cipherline.nativeapp.calls

import android.content.Context
import chat.cipherline.nativeapp.core.ClLog as Log
import com.twilio.audioswitch.AudioDevice
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/**
 * Call audio engine v2 (setting `voice.audio_engine` = `v2` | `legacy`, default `v2`): the shared Rust engine (`cl-audio`,
 * RNNoise + per-device leveller + WebRTC AGC2/limiter) runs inside LiveKit's capture post-processor hook, so the phone
 * sounds like desktop. This object owns the one native context, maps the `voice.*` rows onto it, and remembers the learned
 * gain per input route.
 *
 * Platform processing under v2 (see docs/handoff/call-audio.md): echo cancellation stays as before (incl. forced on at the
 * loudspeaker); platform noise suppression and auto gain are switched OFF ([CallAudio.micOptions], [CallAudio.customizeAdm]) so
 * they do not stack with the engine. The voice gate is not used (no loudness gate); mic volume becomes a manual gain only when
 * auto gain is off.
 *
 * Threads: the audio thread only calls [AudioEngine.process] (through [VoiceProcessor]). Settings, route changes and gain
 * persistence run on a single control thread, so the audio thread never reads the settings store or allocates.
 */
internal object AudioEngineV2 {
    private const val TAG = "AudioEngineV2"
    const val KEY = "voice.audio_engine"
    private const val GAIN_PREFIX = "dev.audio_gain."

    /** Latched while a call is attached so the mode cannot flip under a running call (micOptions re-runs on route changes). */
    @Volatile private var latched: Boolean? = null

    /**
     * `v2` (default) unless the row says `legacy`; anything unknown means v2. Read straight from the core store (one cheap read per
     * call start, not through the 3 s main-thread cache: a cold cache would answer the default and ignore an explicit `legacy`).
     */
    fun enabled(): Boolean = latched ?: (runCatching { chat.cipherline.nativeapp.core.Core.engine.setting(KEY) }.getOrNull() != "legacy")

    /**
     * What the engine is asked to do, derived from the `voice.*` rows exactly as desktop does (apps/desktop/src/utils/clAudioSettings.ts
     * `engineSettingsFor`): Off / Light -> noise 0 / 1 (a stored Strong reads as Light on phones); `voice.volume_normalization` -> auto gain; mic volume -> manual gain in
     * dB by desktop's slider law (percent / 100) ^ 1.25 (auto gain off: the engine's fixed gain; auto gain ON: a pre-gain ahead of the leveller); `voice.voice_gate_manual` + `voice.voice_gate_manual_db`
     * (default off, -55 dBFS, -80..-20) -> the manual gate; "original sound" (a true bypass) = noise off AND auto gain off AND mic 100 % AND no gate.
     * The legacy gate rows (`voice.voice_gate*`) are ignored under v2, as on desktop.
     */
    data class Params(val noise: Int, val autoGain: Boolean, val manualGainDb: Float, val original: Boolean, val gateOn: Boolean, val gateDb: Float)

    /** Mic-to-wire delay Light adds, ms: engine + the 45 samples it does not report (desktop clAudioLatency.ts, without the browser's 9 ms buffer). */
    fun lightLatencyMs(): Int = Math.round((480 + 45) / 48f)

    /**
     * Phones offer Off / Light only (owner 2026-11-25). A stored "strong" (old setting, desktop backup restore) is read as Light everywhere and never
     * rewritten, so a backup exported from this phone still carries the desktop's Strong. The engine's Strong path (core/cl-audio-ffi strong.rs) stays
     * compiled in but unreachable: [mapParams] never asks for noise 2.
     */
    fun normalizeNoiseMode(raw: String): String = if (raw == "strong") "light" else raw

    const val GATE_MIN_DB = -80f
    const val GATE_MAX_DB = -20f
    const val GATE_DEFAULT_DB = -55f
    fun clampGateDb(v: Float): Float = (if (v.isFinite()) v else GATE_DEFAULT_DB).let { Math.round(it).toFloat().coerceIn(GATE_MIN_DB, GATE_MAX_DB) }

    fun mapParams(noiseMode: String, volumeNormalization: Boolean, micVolumePct: Float, gateOn: Boolean = false, gateDb: Float = GATE_DEFAULT_DB): Params {
        val mic = if (micVolumePct.isFinite()) micVolumePct else 100f
        val db = AudioEngine.gainDbFromPercent(mic)
        return Params(
            noise = if (normalizeNoiseMode(noiseMode) == "off") 0 else 1,
            autoGain = volumeNormalization,
            manualGainDb = Math.round(db * 100f) / 100f, // auto gain on: a pre-gain ahead of the leveller (engine); off: the fixed gain
            original = noiseMode == "off" && !volumeNormalization && mic == 100f && !gateOn,
            gateOn = gateOn, gateDb = clampGateDb(gateDb),
        )
    }

    fun readParams(): Params = mapParams(
        CallAudio.str("voice.noise_suppression_mode", "light"), CallAudio.on("voice.volume_normalization", true), CallAudio.num("voice.mic_volume", 100f),
        CallAudio.on("voice.voice_gate_manual", false), CallAudio.num("voice.voice_gate_manual_db", GATE_DEFAULT_DB),
    )

    /** Stable id of the capture route the learned gain belongs to: `builtin` (speaker + earpiece share the phone's mic path), `wired`, `usb`, `bt:<name>`. */
    fun routeKey(context: Context, d: AudioDevice?): String {
        if (android.os.Build.VERSION.SDK_INT >= 31) {
            val t = runCatching { (context.getSystemService(Context.AUDIO_SERVICE) as android.media.AudioManager).communicationDevice?.type }.getOrNull()
            if (t == android.media.AudioDeviceInfo.TYPE_USB_HEADSET || t == android.media.AudioDeviceInfo.TYPE_USB_DEVICE) return "usb"
        }
        return when (d) {
            is AudioDevice.BluetoothHeadset -> "bt:" + d.name.lowercase().replace(Regex("[^a-z0-9]+"), "-").trim('-').take(40).ifEmpty { "headset" }
            is AudioDevice.WiredHeadset -> "wired"
            else -> "builtin"
        }
    }

    @Volatile private var engine: AudioEngine? = null
    /** Latched at call start: the processor runs the engine only when this is set and the native engine exists. */
    @Volatile var active = false
        private set
    @Volatile private var route: String? = null
    private var applied: Params? = null
    private var exec: ScheduledExecutorService? = null
    private var lastPersist = 0L
    private var lastLog = 0L
    private var lastEqKey = ""

    /** Mic EQ settings picked up by the audio thread at the start of its next frame (config changes are rare). */
    class EqConfig(val on: Boolean, val bands: FloatArray)
    val eqPending = AtomicReference<EqConfig?>(null)

    /**
     * libwebrtc's APM runs at 48 kHz only while no multi-band software module is active; with one (software AEC3, NS, AGC1, high-pass) its
     * default cap is 32 kHz, and a 16 kHz microphone stays 16 kHz. The hook then gives 320 / 160 floats and the engine cannot run. Platform NS and
     * AGC were switched off for the engine, so in that state the call would have NO noise suppression or levelling at all: after [FALLBACK_AFTER]
     * consecutive non-48 kHz frames this flag asks [CallAudio.micOptions] for the legacy platform NS / AGC again (the hook stays non-48 kHz, the
     * engine stays bypassed, the user hears what legacy would give). It is retried on every route change. See docs/handoff/audio-engine.md.
     */
    @Volatile var platformFallback = false
        private set
    /** Posted by the Session: re-run the mic options (applyAec) when [platformFallback] flips. */
    @Volatile var onFallbackChanged: (() -> Unit)? = null
    private var nonFrameRun = 0
    private const val FALLBACK_AFTER = 100

    /** Audio thread, once per hook call: whether the engine processed it. Counters only, no allocation. */
    fun hookFrame(processed: Boolean) {
        if (processed) { nonFrameRun = 0; return }
        if (++nonFrameRun == FALLBACK_AFTER && !platformFallback) { platformFallback = true; Log.w(TAG, "engine could not process the hook frames (rate not supported): platform NS/AGC back on for this route"); onFallbackChanged?.invoke() }
    }

    /** The hook's real rate (initializeAudioProcessing / reset): 48 kHz needs nothing, 16 / 24 / 32 kHz get resamplers built on the control thread. */
    @Volatile private var hookRate = 0
    fun prepareRate(rateHz: Int) {
        hookRate = rateHz
        if (rateHz == 48_000) return
        exec?.execute { runCatching { engine?.let { e -> Log.i(TAG, "hook rate $rateHz Hz: resamplers ${if (e.prepareRate(rateHz)) "ready" else "not available"}") } }.onFailure { t -> Log.w(TAG, "prepareRate: $t") } }
    }

    /** Route changed: try the engine configuration again (the rate depends on which platform modules are active). */
    fun retryEngine() { nonFrameRun = 0; platformFallback = false }

    /** The native engine for the audio thread, or null while it is still being created / in legacy mode. Never creates one. */
    fun current(): AudioEngine? = if (active) engine else null

    /** Create (once per process) the native context off the audio thread. Null when the library is missing. */
    @Synchronized private fun ensureEngine(): AudioEngine? {
        engine?.let { return it }
        val e = AudioEngine.create(48_000) ?: return null
        engine = e
        return e
    }

    /**
     * Call start (room attach). Safe to call again. [active] is true from here until [stop]; the native context is created on the control
     * thread (a few ms of model warm-up must not land on the main thread), and until it exists the hook passes audio through untouched.
     */
    @Synchronized fun start(context: Context) {
        latched = null
        val want = enabled()
        latched = want
        active = false
        if (!want) { Log.i(TAG, "audio engine = legacy (voice.audio_engine)"); return }
        if (!AudioEngineJni.loaded) { Log.w(TAG, "native engine unavailable: falling back to the legacy path"); return }
        route = null; applied = null; lastEqKey = ""
        retryEngine()
        active = true
        exec?.shutdownNow()
        // Everything that creates the engine or reads the settings store runs on the control thread (a main-thread read would answer from a cold cache).
        exec = Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "cl-audio-ctl").apply { isDaemon = true } }.also {
            it.execute {
                runCatching {
                    val e = ensureEngine()
                    if (e == null) { active = false; Log.w(TAG, "native engine could not be created: legacy path") }
                    else {
                        applyParams(e, force = true); Log.i(TAG, "audio engine = v2 params=$applied")
                        // the hook may have announced its rate before the engine existed
                        hookRate.takeIf { r -> r != 0 && r != 48_000 }?.let { r -> Log.i(TAG, "hook rate $r Hz: resamplers ${if (e.prepareRate(r)) "ready" else "not available"}") }
                    }
                }.onFailure { t -> Log.w(TAG, "first apply: $t") }
            }
            it.scheduleWithFixedDelay({ runCatching { tick() }.onFailure { t -> Log.w(TAG, "tick: $t") } }, 1, 1, TimeUnit.SECONDS)
        }
    }

    /** Call end (room release): store the learned gain for the current route and stop the control thread. The native context stays for the next call. */
    @Synchronized fun stop() {
        exec?.shutdownNow(); exec = null
        if (active) runCatching { persistGain() }
        active = false
        latched = null
        route = null
    }

    private fun applyParams(e: AudioEngine, force: Boolean = false) {
        val p = readParams()
        if (!force && p == applied) return
        val before = applied
        if (e.setSettings(p.noise, p.autoGain, p.manualGainDb, p.original)) { applied = p; Log.i(TAG, "settings applied $p") } else Log.w(TAG, "settings rejected $p")
        if (applied == p && (force || before?.gateOn != p.gateOn || before.gateDb != p.gateDb)) e.setGate(p.gateOn, p.gateDb)
    }

    private fun tick() {
        val e = engine ?: return
        if (!active) return
        applyParams(e)
        // Mic EQ (kept after the engine when enabled): pass the config to the audio thread only when it changed
        val on = CallAudio.on("voice.eq_enabled", false)
        val bands = FloatArray(5) { CallAudio.num("voice.eq_band_${MicEq.KEYS[it]}", 0f) }
        val key = "$on${bands.joinToString(",")}"
        if (key != lastEqKey) { lastEqKey = key; eqPending.set(EqConfig(on, bands)) }
        val now = android.os.SystemClock.elapsedRealtime()
        if (now - lastPersist > 30_000) { lastPersist = now; persistGain() }
        if (now - lastLog > 5_000) {
            lastLog = now
            val s = e.stats()
            Log.i(TAG, "frames=${s.frames} processed=${s.processed} bypass(args=${s.bypassArgs} rate=${s.bypassRate} busy=${s.bypassBusy} fail=${s.bypassFailed}) panics=${s.panics} " +
                "noise=${s.effectiveNoise} strong=${s.strongState}(native=${s.strongNative} light=${s.strongLight} late=${s.strongLate} pauses=${s.strongPauses}) gate=${if (s.gateOn) (if (s.gateOpen) "open" else "closed") else "off"} delay=${s.totalDelaySamples} gain=${"%.1f".format(s.deviceGainDb)}dB in=${"%.1f".format(s.inputLevelDb)}dB out=${"%.1f".format(s.outLevelDb)}dB muted=${s.mutedAtDevice} clips=${s.inputClips} route=$route")
        }
    }

    /** The audio route changed (Session.push / select). A different capture device relearns; speaker <-> earpiece (same mic path) does not. */
    fun onRoute(key: String) {
        if (!active) return
        exec?.execute { runCatching { routeOnControl(key) }.onFailure { t -> Log.w(TAG, "route: $t") } }
    }

    private fun routeOnControl(key: String) {
        val e = engine ?: return
        if (!active) return
        synchronized(this) {
            val old = route
            if (old == key) return
            if (old != null) persistGain()
            route = key
            val saved = savedGain(key)
            if (old == null) { if (saved != null) e.setInitialGain(saved) } else e.deviceChanged(saved)
            Log.i(TAG, "route $old -> $key restored gain=${saved?.let { "%.1f".format(it) }}")
        }
    }

    private fun savedGain(key: String): Float? = CallAudio.str(GAIN_PREFIX + key, "").toFloatOrNull()?.takeIf { it.isFinite() }

    /** Store the learned device gain for the current route, only once the leveller actually heard speech (an unused mic must not overwrite a good value with 0). */
    fun persistGain() {
        val e = engine ?: return
        val r = route ?: return
        val s = runCatching { e.stats() }.getOrNull() ?: return
        if (s.inputLevelDb <= -119f || !s.deviceGainDb.isFinite()) return
        MainSafeSettings.set(GAIN_PREFIX + r, "%.2f".format(java.util.Locale.ROOT, s.deviceGainDb))
    }
}
