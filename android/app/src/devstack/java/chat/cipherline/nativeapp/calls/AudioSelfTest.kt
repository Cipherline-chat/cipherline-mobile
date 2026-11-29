package chat.cipherline.nativeapp.calls

import android.util.Log
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

/**
 * Debug-only self-test of the JNI audio path (`adb shell am start ... --es page audioselftest`; the emulator microphone is silent, so
 * the audio is synthesised). Loads libcl_ffi, pushes 10 s of speech-like audio through [AudioEngineJni] in 10 ms frames exactly as
 * LiveKit's capture hook does (a direct ByteBuffer of 480 FloatS16 floats), and checks finite output, level, bypass rules and the
 * timing per frame. Results go to the screen and to logcat (tag AudioSelfTest).
 */
object AudioSelfTest {
    data class Line(val ok: Boolean, val text: String)

    private class Reso(f: Double, bw: Double, sr: Double) {
        val r = exp(-PI * bw / sr); val a1 = 2 * r * cos(2 * PI * f / sr); val a2 = -r * r; val g = 1 - r; var z1 = 0.0; var z2 = 0.0
        fun p(x: Double): Double { val y = g * x + a1 * z1 + a2 * z2; z2 = z1; z1 = y; return y }
    }

    /** `secs` of speech-like audio at 48 kHz with voiced RMS about [dbfs], returned in FloatS16 (x 32768). Deterministic. */
    fun speech(secs: Double, dbfs: Double, seed: Long = 1): FloatArray {
        val sr = 48_000.0; val n = (secs * sr).toInt()
        val rng = java.util.Random(seed)
        val res = listOf(Reso(700.0, 110.0, sr), Reso(1220.0, 120.0, sr), Reso(2600.0, 160.0, sr))
        var phase = 0.0
        val x = DoubleArray(n)
        for (i in 0 until n) {
            val t = i / sr
            phase += (120 + 25 * sin(2 * PI * 0.7 * t)) / sr
            val pulse = if (phase >= 1.0) { phase -= 1.0; 1.0 } else 0.0
            val env = (0.5 + 0.5 * sin(2 * PI * 3.0 * t)).pow(0.6)
            x[i] = res.sumOf { it.p(pulse + 0.02 * (rng.nextDouble() * 2 - 1)) } * env + 0.002 * (rng.nextDouble() * 2 - 1)
        }
        val rms = sqrt(x.sumOf { it * it } / n).coerceAtLeast(1e-9)
        val g = 10.0.pow(dbfs / 20) / rms * 32768.0
        return FloatArray(n) { (x[it] * g).toFloat() }
    }

    private fun db(x: FloatArray, from: Int, to: Int): Double { var s = 0.0; for (i in from until to) s += x[i].toDouble() * x[i]; val r = sqrt(s / (to - from)) / 32768.0; return 20 * log10(r.coerceAtLeast(1e-9)) }

    fun run(context: android.content.Context): List<Line> {
        val out = ArrayList<Line>()
        fun add(ok: Boolean, s: String) { out += Line(ok, s); Log.i("AudioSelfTest", (if (ok) "PASS " else "FAIL ") + s) }
        add(AudioEngineJni.loaded, "libcl_ffi loaded, ABIs ${android.os.Build.SUPPORTED_ABIS.joinToString()}")
        if (!AudioEngineJni.loaded) return out
        // The synthetic voice below is not a person to the engine's speech detector; the leveller only learns from speech, so say it is (this thread only).
        AudioEngineJni.nTestAssumeSpeech(1)
        val t0 = System.nanoTime()
        val e = AudioEngine.create(48_000)
        add(e != null, "engine created in ${"%.1f".format((System.nanoTime() - t0) / 1e6)} ms (models warmed)")
        if (e == null) return out
        // mapping
        val m1 = AudioEngineV2.mapParams("strong", false, 50f); val m2 = AudioEngineV2.mapParams("off", true, 200f)
        val m3 = AudioEngineV2.mapParams("off", false, 100f); val m4 = AudioEngineV2.mapParams("off", false, 100f, gateOn = true, gateDb = -99f)
        add(m1.noise == 1 && !m1.autoGain && abs(m1.manualGainDb + 7.53f) < 0.05f && m2.noise == 0 && m2.autoGain && abs(m2.manualGainDb - 7.53f) < 0.05f && m3.original && !m4.original && m4.gateDb == -80f,
            "settings map (desktop engineSettingsFor): strong->Light (1), mic 50% -> ${m1.manualGainDb} dB (slider law ^1.25) when AGC off, the same pre-gain when AGC on (${m2.manualGainDb} dB at 200%), original sound only without a gate, gate clamped to -80")

        val dbuf = ByteBuffer.allocateDirect(480 * 4).order(ByteOrder.nativeOrder())
        val fv = dbuf.asFloatBuffer()
        val frame = FloatArray(480)
        fun runClip(x: FloatArray, collect: LongArray?): FloatArray {
            val y = FloatArray(x.size)
            var k = 0; var i = 0
            while (i + 480 <= x.size) {
                System.arraycopy(x, i, frame, 0, 480); fv.position(0); fv.put(frame); fv.position(0)
                val t = System.nanoTime()
                val st = e.process(dbuf, 480, true)
                val dt = System.nanoTime() - t
                if (collect != null && k < collect.size) collect[k] = dt
                if (st != 0) throw IllegalStateException("status $st at frame $k")
                fv.position(0); fv.get(frame); System.arraycopy(frame, 0, y, i, 480)
                i += 480; k++
            }
            return y
        }

        // 1) 10 s of speech at -30 dBFS: finite, level in range, timings
        val x = speech(10.0, -30.0)
        val times = LongArray(x.size / 480)
        val y = runClip(x, times)
        val finite = y.all { it.isFinite() && abs(it) <= 32768f }
        add(finite, "10 s speech @ -30 dBFS through JNI in 480-float direct buffers: all output finite and within int16 range")
        val inDb = db(x, 48_000, x.size); val outDb = db(y, 48_000, y.size)
        add(outDb in -40.0..-8.0 && abs(outDb - inDb) > 0.01, "level in ${"%.1f".format(inDb)} dBFS -> out ${"%.1f".format(outDb)} dBFS (engine acted; sane range -40..-8)")
        val sorted = times.sorted()
        val mean = times.average() / 1e6; val p99 = sorted[(sorted.size * 0.99).toInt()] / 1e6; val mx = sorted.last() / 1e6
        add(p99 < 10.0, "ms per 10 ms frame: mean ${"%.3f".format(mean)}  p99 ${"%.3f".format(p99)}  max ${"%.3f".format(mx)}  (${"%.1f".format(10.0 / mean)}x real time, ${android.os.Build.SUPPORTED_ABIS[0]}, ${if (isEmulator()) "EMULATOR: indicative only" else "device"})")

        // 2) quiet voice: the leveller lifts it and learns a positive device gain
        e.deviceChanged(null)
        val q = speech(12.0, -55.0, 2)
        val qy = runClip(q, null)
        val qin = db(q, 6 * 48_000, q.size); val qout = db(qy, 6 * 48_000, qy.size)
        val gain = e.deviceGainDb()
        add(gain > 5f && qout > qin + 5, "quiet mic -55 dBFS: out ${"%.1f".format(qout)} dBFS (+${"%.1f".format(qout - qin)} dB), learned device gain ${"%.1f".format(gain)} dB")

        // 3) restore: a new engine started with the persisted gain begins near level
        val e2 = AudioEngine.create(48_000)!!
        e2.setInitialGain(gain)
        add(abs(e2.deviceGainDb() - gain) < 0.1f, "persisted gain restores into a fresh engine (${"%.1f".format(e2.deviceGainDb())} dB)")
        e2.close()

        // 4) bypass rules: not a multiple of 480 / not direct / garbage
        val small = ByteBuffer.allocateDirect(160 * 4).order(ByteOrder.nativeOrder())
        add(e.process(small, 160, true) != 0, "160 floats (16 kHz hook) is refused and left untouched")
        val heap = ByteBuffer.allocate(480 * 4)
        add(e.process(heap, 480, true) != 0, "a non-direct buffer is refused (no crash)")
        for (i in 0 until 480) fv.put(i, if (i % 3 == 0) Float.NaN else if (i % 3 == 1) 1e30f else Float.POSITIVE_INFINITY)
        val st = e.process(dbuf, 480, true); fv.position(0); fv.get(frame)
        add(st == 0 && frame.all { it.isFinite() && abs(it) <= 32768f }, "NaN / Inf / 1e30 input: status $st, output finite and limited")

        // 4b) a hook that is not 48 kHz: after 30 consecutive frames platform NS/AGC come back (legacy options); a route change retries the engine
        var flips = 0
        AudioEngineV2.onFallbackChanged = { flips++ }
        AudioEngineV2.retryEngine()
        repeat(99) { AudioEngineV2.hookFrame(false) }
        val before = AudioEngineV2.platformFallback
        AudioEngineV2.hookFrame(true); repeat(99) { AudioEngineV2.hookFrame(false) } // a good frame resets the run
        val stillOff = !AudioEngineV2.platformFallback
        repeat(1) { AudioEngineV2.hookFrame(false) }
        val on = AudioEngineV2.platformFallback
        val o = CallAudio.micOptions(loudspeaker = false)
        AudioEngineV2.retryEngine()
        val o2 = CallAudio.micOptions(loudspeaker = false)
        AudioEngineV2.onFallbackChanged = null
        add(!before && stillOff && on && flips == 1 && !o2.noiseSuppression && !o2.autoGainControl && o.noiseSuppression == (CallAudio.str("voice.noise_suppression_mode", "light") != "off"),
            "non-48 kHz hook: fallback after 100 frames (not 99, a good frame resets), platform NS/AGC options restored (${o.noiseSuppression}/${o.autoGainControl}), v2 options (NS ${o2.noiseSuppression}, AGC ${o2.autoGainControl}) again after a route change")

        // 4c) the real hook class + controller (what LiveKit calls), end to end: start, route, quiet speech through processAudio, persist, restore
        val proc = CallAudio.processor
        proc.initializeAudioProcessing(48_000, 1) // what LiveKit does first
        val gainKey = "dev.audio_gain.builtin"
        MainSafeSettings.set(gainKey, null); Thread.sleep(200)
        AudioEngineV2.start(context)
        val t1 = System.nanoTime()
        while (AudioEngineV2.current() == null && System.nanoTime() - t1 < 3_000_000_000L) Thread.sleep(10)
        add(AudioEngineV2.active && AudioEngineV2.current() != null, "AudioEngineV2.start: v2 active, native engine created on the control thread in ${(System.nanoTime() - t1) / 1_000_000} ms")
        AudioEngineV2.onRoute("builtin"); Thread.sleep(300)
        val hq = speech(10.0, -50.0, 4)
        val hy = FloatArray(hq.size)
        var i = 0
        while (i + 480 <= hq.size) {
            System.arraycopy(hq, i, frame, 0, 480); fv.position(0); fv.put(frame); fv.position(0)
            proc.processAudio(3, 480, dbuf)
            fv.position(0); fv.get(frame); System.arraycopy(frame, 0, hy, i, 480); i += 480
        }
        val hin = db(hq, 5 * 48_000, hq.size); val hout = db(hy, 5 * 48_000, hy.size)
        add(hout > hin + 6 && hy.all { it.isFinite() } && proc.gateOpen && proc.levelDb > -60f, "VoiceProcessor.processAudio (v2) on -50 dBFS speech: ${"%.1f".format(hin)} -> ${"%.1f".format(hout)} dBFS, no gate (gateOpen=${proc.gateOpen}), meter ${"%.1f".format(proc.levelDb)} dBFS")
        // 4d) SHARE SOUND ORDER (owner 2026-11-24): through the REAL VoiceProcessor + JNI + native mixer, with the engine's manual gate SHUT on room noise,
        // the share tone must come out exact (it is added after the engine and the gate), while the gate does silence the microphone.
        run {
            val eng = AudioEngineV2.current()
            val mx = ShareMixer.create(0)
            if (eng == null || mx == null) { add(false, "share order self-test: engine=${eng != null} mixer=${mx != null}"); return@run }
            eng.setGate(true, -20f); Thread.sleep(200)
            ShareMixing.attachForTest(mx)
            val sh = ByteBuffer.allocateDirect(480 * 2).order(ByteOrder.LITTLE_ENDIAN)
            val tone = ShortArray(480 * 120) { (3000.0 * sin(2 * Math.PI * 1000.0 * it / 48_000.0)).toInt().toShort() } // -20.8 dBFS peak, steady
            val noise = java.util.Random(5)
            var worst = 0f; var micOnlyPeak = 0f; var checked = 0
            for (k in 0 until 120) {
                sh.clear(); for (j in 0 until 480) sh.putShort(tone[k * 480 + j]); sh.rewind()
                mx.push(sh, 960, 48_000)
                for (j in 0 until 480) frame[j] = (noise.nextGaussian() * 30.0).toFloat() // about -60 dBFS room noise (FloatS16)
                fv.position(0); fv.put(frame); fv.position(0)
                proc.processAudio(3, 480, dbuf)
                fv.position(0); fv.get(frame)
                if (k >= 60) { // past the gate's hold time
                    checked++
                    for (j in 0 until 480) worst = max(worst, abs(frame[j] - tone[k * 480 + j].toFloat()))
                }
            }
            // the same noise with NO share: the gate leaves (near) silence, so what we saw above is the share and only the share
            ShareMixing.stop()
            for (k in 0 until 20) { for (j in 0 until 480) frame[j] = (noise.nextGaussian() * 30.0).toFloat(); fv.position(0); fv.put(frame); fv.position(0); proc.processAudio(3, 480, dbuf); fv.position(0); fv.get(frame); if (k >= 10) for (j in 0 until 480) micOnlyPeak = max(micOnlyPeak, abs(frame[j])) }
            val st = mx.stats()
            eng.setGate(false, -55f)
            add(checked == 60 && worst <= 1.5f && micOnlyPeak < 2f && !proc.gateOpen, "SHARE ORDER (real VoiceProcessor + JNI): gate shut on noise, share tone comes out exact (worst deviation ${"%.2f".format(worst)} LSB over $checked frames); mic alone under the same gate peaks at ${"%.2f".format(micOnlyPeak)}; mixer pushed=${st[0]} mixed=${st[2]} underruns=${st[3]} clipped=${st[5]}")
        }
        AudioEngineV2.stop(); Thread.sleep(400)
        val saved = Core.engine.setting(gainKey)?.toFloatOrNull()
        add(saved != null && saved > 5f, "learned gain persisted for the route: $gainKey = $saved dB")
        AudioEngineV2.start(context)
        val t2 = System.nanoTime()
        while (AudioEngineV2.current() == null && System.nanoTime() - t2 < 3_000_000_000L) Thread.sleep(10)
        AudioEngineV2.onRoute("builtin"); Thread.sleep(500)
        val restored = AudioEngineV2.current()?.deviceGainDb()
        add(saved != null && restored != null && abs(restored - saved) < 1f, "next call starts settled: restored ${restored?.let { "%.1f".format(it) }} dB (saved $saved dB)")
        // a 16 kHz-shaped hook call (160 floats) through the real VoiceProcessor: the first one is refused (no resamplers yet) and the hook asks for them
        // once; after that the frames are processed in place at 16 kHz and the platform NS/AGC fallback never comes on
        val d160 = ByteBuffer.allocateDirect(160 * 4).order(ByteOrder.nativeOrder()); val f160 = d160.asFloatBuffer()
        fun fill160() { for (k in 0 until 160) f160.put(k, 3000f * sin(k * 0.3).toFloat()) }
        fill160(); val ref = FloatArray(160) { f160.get(it) }
        proc.processAudio(1, 160, d160)
        val firstUntouched = (0 until 160).all { f160.get(it) == ref[it] }
        Thread.sleep(400)
        var processed = false
        repeat(60) { fill160(); proc.processAudio(1, 160, d160); if ((0 until 160).any { abs(f160.get(it) - ref[it]) > 1f }) processed = true }
        add(firstUntouched && processed && !AudioEngineV2.platformFallback, "VoiceProcessor with a 160-float (16 kHz) hook: first frame refused and left untouched, the hook asked for resamplers, then frames are processed in place; no platform fallback")
        AudioEngineV2.retryEngine()
        AudioEngineV2.stop()
        MainSafeSettings.set(gainKey, null)

        // 5a) a 16 kHz hook after prepareRate: resampled to 48 kHz, processed, resampled back, in place (what a 32 / 16 kHz LiveKit hook now gets)
        val e3 = AudioEngine.create(48_000)!!
        val x16 = speech(6.0, -40.0, 5).let { s48 -> FloatArray(s48.size / 3) { (s48[3 * it] + s48[3 * it + 1] + s48[3 * it + 2]) / 3f } }
        val d16 = ByteBuffer.allocateDirect(160 * 4).order(ByteOrder.nativeOrder()); val f16 = d16.asFloatBuffer()
        f16.put(0, 1f)
        val refused = e3.process(d16, 160, true) != 0
        val prepared = e3.prepareRate(16000)
        var okFrames = 0; var changed = false; var fin = true
        var k16 = 0
        while (k16 + 160 <= x16.size) {
            for (j in 0 until 160) f16.put(j, x16[k16 + j]); f16.position(0)
            if (e3.process(d16, 160, true) == 0) okFrames++
            for (j in 0 until 160) { val v = f16.get(j); if (!v.isFinite() || abs(v) > 32768f) fin = false; if (abs(v - x16[k16 + j]) > 1f) changed = true }
            k16 += 160
        }
        add(refused && prepared && okFrames == x16.size / 160 && changed && fin, "16 kHz hook: refused before prepareRate, after it $okFrames/${x16.size / 160} frames processed in place (resampled 16 -> 48 -> 16 kHz), output finite")
        e3.close()

        // 5b) Strong through JNI (FastEnhancer B+S on the worker thread, Light as the per-frame fallback), paced like a call, then the manual gate
        run {
            val es = AudioEngine.create(48_000)!!
            val t0 = System.nanoTime()
            val set = es.setSettings(2, true, 0f)
            var st0 = es.stats()
            while (st0.strongState == 1 && System.nanoTime() - t0 < 30_000_000_000L) { Thread.sleep(20); st0 = es.stats() }
            add(set && st0.strongState != 1, "Strong worker ready in ${(System.nanoTime() - t0) / 1_000_000} ms (state ${st0.strongState}; the engine and 2 FastEnhancer models are built on the worker, the call plays Light meanwhile)")
            val sp = speech(12.0, -35.0, 6)
            val tm = LongArray(sp.size / 480); var kk = 0; var o = 0
            val cpu0 = android.os.Process.getElapsedCpuTime(); val w0 = System.nanoTime()
            var fin2 = true
            while (o + 480 <= sp.size) {
                System.arraycopy(sp, o, frame, 0, 480); fv.position(0); fv.put(frame); fv.position(0)
                val a = System.nanoTime(); val rc = es.process(dbuf, 480, true); tm[kk++] = System.nanoTime() - a
                if (rc != 0) fin2 = false
                fv.position(0); fv.get(frame); if (!frame.all { it.isFinite() }) fin2 = false
                o += 480
                val due = w0 + kk * 10_000_000L; while (System.nanoTime() < due) Thread.sleep(1)
            }
            val cpuMs = android.os.Process.getElapsedCpuTime() - cpu0; val wallMs = (System.nanoTime() - w0) / 1e6
            val ss = es.stats(); val srt = tm.sorted()
            add(fin2 && (ss.strongState == 2 || ss.strongState == 3), "Strong 12 s paced: state ${ss.strongState} (2 on, 3 paused to Light), ${ss.strongNative} frames from Strong, ${ss.strongLight} from Light, ${ss.strongLate} late, ${ss.strongPauses} pauses, delay ${ss.totalDelaySamples} samples (${"%.0f".format(ss.totalDelaySamples / 48.0)} ms)")
            add(srt[(srt.size * 0.99).toInt()] < 5_000_000L, "Strong audio-thread cost per 10 ms frame: median ${"%.3f".format(srt[srt.size / 2] / 1e6)} ms  p99 ${"%.3f".format(srt[(srt.size * 0.99).toInt()] / 1e6)} ms  max ${"%.3f".format(srt.last() / 1e6)} ms; whole process ${"%.0f".format(cpuMs / wallMs * 100)} % of one core (audio thread + worker + the test)")
            // gate: -40 dBFS threshold, a -60 dBFS room: closed; speech at -20: open
            es.setSettings(1, true, 0f); es.setGate(true, -40f)
            val room = speech(2.0, -60.0, 7); val loud = speech(2.0, -20.0, 8)
            fun feed(x: FloatArray) { var q2 = 0; while (q2 + 480 <= x.size) { System.arraycopy(x, q2, frame, 0, 480); fv.position(0); fv.put(frame); fv.position(0); es.process(dbuf, 480, true); q2 += 480 } }
            feed(room); val closed = !es.gateOpen()
            feed(loud); val open2 = es.gateOpen()
            es.setGate(false, -40f)
            add(closed && open2 && es.gateOpen(), "manual gate -40 dBFS: closed on -60 dBFS room noise ($closed), open on speech ($open2), open again with the gate off")
            es.close()
        }

        // 5) stats
        val s = e.stats()
        add(s.processed > 1000 && s.bypassArgs >= 2 && s.panics == 0L && !s.failed, "stats: processed ${s.processed} frames, bypass args ${s.bypassArgs}, rate ${s.bypassRate}, busy ${s.bypassBusy}, fail ${s.bypassFailed}, panics ${s.panics}, bad samples ${s.badSamples}, delay ${s.delaySamples} samples")
        e.close()
        return out
    }

    private fun isEmulator() = android.os.Build.FINGERPRINT.contains("generic") || android.os.Build.HARDWARE.contains("ranchu") || android.os.Build.HARDWARE.contains("goldfish")
}

@Composable
fun AudioSelfTestScreen() {
    var lines by remember { mutableStateOf<List<AudioSelfTest.Line>?>(null) }
    val ctx = androidx.compose.ui.platform.LocalContext.current.applicationContext
    LaunchedEffect(Unit) { lines = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) { runCatching { AudioSelfTest.run(ctx) }.getOrElse { listOf(AudioSelfTest.Line(false, "crashed: $it")) } } }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, top = 72.dp, bottom = 32.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text("audio engine self-test (JNI)", color = Cl.Colors.text, fontSize = 20.sp)
        val l = lines
        if (l == null) Text("Running...", color = Cl.Colors.faint, fontSize = 14.sp)
        else {
            val bad = l.count { !it.ok }
            Text(if (bad == 0) "${l.size} of ${l.size} pass" else "$bad FAILED", color = if (bad == 0) Cl.Colors.ok else Cl.Colors.flash, fontSize = 17.sp)
            l.forEach { Text((if (it.ok) "PASS  " else "FAIL  ") + it.text, color = if (it.ok) Cl.Colors.muted else Cl.Colors.flash, fontSize = 12.sp) }
        }
    }
}
