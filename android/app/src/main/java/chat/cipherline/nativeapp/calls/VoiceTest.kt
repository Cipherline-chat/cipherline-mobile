package chat.cipherline.nativeapp.calls

import android.Manifest
import android.content.pm.PackageManager
import android.graphics.ColorMatrix
import android.graphics.ColorMatrixColorFilter
import android.graphics.Paint
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.AudioRecord
import android.media.MediaRecorder
import android.view.View
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import io.livekit.android.LiveKit
import io.livekit.android.renderer.TextureViewRenderer
import io.livekit.android.room.track.LocalVideoTrack
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import kotlin.math.log10
import kotlin.math.sqrt

/**
 * Settings > Voice & Video test tools (gap-settings ST-32 mic test, ST-40 camera preview).
 * Nothing starts on its own: the mic and the camera are only live while the person has pressed
 * Start and the control is on screen; leaving the pane stops both.
 */

private const val GATE_MIN = -80f
private const val GATE_MAX = -20f

/** Live mic level meter with the voice-gate threshold drawn on it. */
@Composable
fun MicTest(inputVolumePct: Float, gateOn: Boolean, thresholdDb: Float) {
    val ctx = LocalContext.current
    var running by remember { mutableStateOf(false) }
    var level by remember { mutableFloatStateOf(-90f) }
    var denied by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok -> if (ok) running = true else denied = true }
    fun start() {
        denied = false
        if (ContextCompat.checkSelfPermission(ctx, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) running = true
        else ask.launch(Manifest.permission.RECORD_AUDIO)
    }
    val gainPct by androidx.compose.runtime.rememberUpdatedState(inputVolumePct)
    var listen by remember { mutableStateOf(false) }
    val listenNow by androidx.compose.runtime.rememberUpdatedState(listen)

    LaunchedEffect(running) {
        if (!running) { level = -90f; return@LaunchedEffect }
        withContext(Dispatchers.IO) {
            // The level meter follows the device's native rate (like the call capture), not a fixed 16 kHz.
            val rate = runCatching { (ctx.getSystemService(android.content.Context.AUDIO_SERVICE) as android.media.AudioManager).getProperty(android.media.AudioManager.PROPERTY_OUTPUT_SAMPLE_RATE)?.toInt() }.getOrNull()?.takeIf { it in 8000..96000 } ?: 48000
            val min = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
            @Suppress("MissingPermission")
            val rec = runCatching { AudioRecord(MediaRecorder.AudioSource.VOICE_COMMUNICATION, rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, maxOf(min, 4096)) }.getOrNull()
            if (rec == null || rec.state != AudioRecord.STATE_INITIALIZED) { running = false; denied = true; return@withContext }
            val buf = ShortArray(rate / 20) // 50 ms
            rec.startRecording()
            // Desktop "Listen to mic": the mic played back through the output while the test runs (headphones advised).
            var mon: android.media.AudioTrack? = null
            try {
                while (isActive) {
                    val n = rec.read(buf, 0, buf.size)
                    if (listenNow) {
                        if (mon == null) mon = runCatching {
                            android.media.AudioTrack.Builder()
                                .setAudioAttributes(android.media.AudioAttributes.Builder().setUsage(android.media.AudioAttributes.USAGE_MEDIA).setContentType(android.media.AudioAttributes.CONTENT_TYPE_SPEECH).build())
                                .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
                                .setBufferSizeInBytes(maxOf(AudioTrack.getMinBufferSize(rate, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT), buf.size * 4))
                                .setTransferMode(android.media.AudioTrack.MODE_STREAM).build().also { it.play() }
                        }.getOrNull()
                        if (n > 0) mon?.let { t -> val g = gainValue(gainPct / 100f); val out = ShortArray(n) { i -> (buf[i] * g).toInt().coerceIn(-32768, 32767).toShort() }; t.write(out, 0, n) }
                    } else if (mon != null) { runCatching { mon!!.stop(); mon!!.release() }; mon = null }
                    if (n > 0) {
                        var sum = 0.0
                        for (i in 0 until n) { val s = buf[i] / 32768.0; sum += s * s }
                        val rms = sqrt(sum / n).toFloat() * gainValue(gainPct / 100f)
                        level = if (rms <= 0f) -90f else (20f * log10(rms)).coerceIn(-90f, 0f)
                    }
                }
            } finally { runCatching { rec.stop() }; rec.release(); runCatching { mon?.stop(); mon?.release() } }
        }
    }
    DisposableEffect(Unit) { onDispose { running = false } }

    Column(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        val density = LocalDensity.current
        var w by remember { mutableFloatStateOf(0f) }
        // -80 dB (floor) .. 0 dB across the bar; the gate threshold is a tick on it.
        fun frac(db: Float) = ((db + 80f) / 80f).coerceIn(0f, 1f)
        Box(
            Modifier.fillMaxWidth().height(14.dp).clip(RoundedCornerShape(7.dp)).background(Cl.Colors.abyss)
                .onSizeChanged { w = it.width.toFloat() }
                .semantics { contentDescription = if (running) "Microphone level ${level.toInt()} decibels" else "Microphone level meter, not running" },
        ) {
            val open = !gateOn || level >= thresholdDb
            Box(Modifier.fillMaxHeight().fillMaxWidth(frac(level)).background(if (open) Cl.Colors.lume else Cl.Colors.faint))
            if (gateOn) Box(Modifier.offset(x = with(density) { (w * frac(thresholdDb)).toDp() }).width(2.dp).fillMaxHeight().background(Cl.Colors.flash))
        }
        // srv-settings #162: two equal halves while both labels fit on one line, else one above the other (content-sized, "Test
        // sound" wrapped onto two lines beside a wider "Test microphone").
        chat.cipherline.nativeapp.design.AdaptivePair(Modifier.fillMaxWidth(), minHalf = 172.dp,
            first = { m -> ClButton(if (running) "Stop test" else "Test microphone", { if (running) running = false else start() }, m, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = if (running) ClIcons.MicOff else ClIcons.Mic, fullWidth = true) },
            second = { m -> ClButton("Test sound", { CallSounds.init(ctx); CallSounds.play(CallSounds.Cue.Join) }, m, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Volume, fullWidth = true) })
        if (running) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Column(Modifier.weight(1f)) {
                ClText("Listen to mic", Cl.Roles.body)
                ClText("Hear yourself while testing. Use headphones, or it will echo.", Cl.Roles.caption, ClTone.Tertiary)
            }
            chat.cipherline.nativeapp.design.ClToggle(listen, { listen = it })
        }
        ClText(
            when {
                denied -> "Microphone access is off. Allow it in Android settings to test."
                !running -> "Speak into your phone to see your level. Nothing is recorded or sent."
                gateOn && level < thresholdDb -> "Below the gate: this would not be sent (${level.toInt()} dB)."
                else -> "Sending: ${level.toInt()} dB"
            },
            Cl.Roles.caption, if (denied) ClTone.Warm else ClTone.Tertiary,
        )
    }
}

private fun gainValue(g: Float) = g.coerceIn(0f, 2f)

/** Brightness / contrast / saturation (0..200, 100 = unchanged) as a colour filter. */
private fun adjustFilter(brightness: Float, contrast: Float, saturation: Float): ColorMatrixColorFilter {
    val sat = ColorMatrix().apply { setSaturation(saturation / 100f) }
    val c = contrast / 100f
    val b = (brightness / 100f - 1f) * 255f
    val cm = ColorMatrix(floatArrayOf(
        c, 0f, 0f, 0f, b + 128f * (1f - c),
        0f, c, 0f, 0f, b + 128f * (1f - c),
        0f, 0f, c, 0f, b + 128f * (1f - c),
        0f, 0f, 0f, 1f, 0f,
    ))
    sat.postConcat(cm)
    return ColorMatrixColorFilter(sat)
}

/** Camera preview with the picture adjustments applied. Starts only on Start; stops on Stop / leaving. */
@Composable
fun CameraPreview(brightness: Float, contrast: Float, saturation: Float) {
    val ctx = LocalContext.current
    var running by remember { mutableStateOf(false) }
    var denied by remember { mutableStateOf(false) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok -> if (ok) running = true else denied = true }
    fun start() {
        denied = false
        if (ContextCompat.checkSelfPermission(ctx, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) running = true
        else ask.launch(Manifest.permission.CAMERA)
    }
    Column(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (running) {
            val holder = remember { arrayOfNulls<Triple<io.livekit.android.room.Room, LocalVideoTrack, TextureViewRenderer>>(1) }
            Box(Modifier.fillMaxWidth().aspectRatio(3f / 4f).clip(RoundedCornerShape(16.dp)).background(Cl.Colors.deep).semantics { contentDescription = "Camera preview" }) {
                AndroidView(
                    factory = { c ->
                        val room = LiveKit.create(c.applicationContext)
                        val track = room.localParticipant.createVideoTrack("preview", CallAudio.cameraOptions())
                        val view = TextureViewRenderer(c)
                        room.initVideoRenderer(view)
                        view.setMirror(CallAudio.str("voice.camera", "front") != "back")
                        track.addRenderer(view)
                        track.startCapture()
                        holder[0] = Triple(room, track, view)
                        view
                    },
                    update = { v ->
                        val paint = Paint().apply { colorFilter = adjustFilter(brightness, contrast, saturation) }
                        v.setLayerType(View.LAYER_TYPE_HARDWARE, paint)
                    },
                    modifier = Modifier.fillMaxWidth().fillMaxHeight(),
                )
            }
            DisposableEffect(Unit) {
                onDispose {
                    holder[0]?.let { (room, track, view) ->
                        runCatching { track.stopCapture() }; runCatching { track.removeRenderer(view) }
                        runCatching { view.release() }; runCatching { track.dispose() }; runCatching { room.release() }
                    }
                    holder[0] = null
                }
            }
        }
        ClButton(if (running) "Stop preview" else "Start preview", { if (running) running = false else start() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = if (running) ClIcons.VideoOff else ClIcons.Video)
        if (denied) ClText("Camera access is off. Allow it in Android settings to preview.", Cl.Roles.caption, ClTone.Warm)
        else if (running) ClText("Brightness, contrast and saturation apply to the camera you send in calls too.", Cl.Roles.caption, ClTone.Tertiary)
    }
}
