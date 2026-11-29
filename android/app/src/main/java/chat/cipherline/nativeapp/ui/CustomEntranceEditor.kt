package chat.cipherline.nativeapp.ui

import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.calls.CallPersonalization
import chat.cipherline.nativeapp.calls.EntranceAudio
import chat.cipherline.nativeapp.calls.EntranceSounds
import chat.cipherline.nativeapp.calls.OwnEntranceSound
import chat.cipherline.nativeapp.core.Core
import uniffi.cl_ffi.entranceBitrates
import uniffi.cl_ffi.entranceCheckInputFile
import uniffi.cl_ffi.entranceErrorText
import uniffi.cl_ffi.entranceLimits
import uniffi.cl_ffi.entranceListenerGain
import uniffi.cl_ffi.entranceMuxWebm
import uniffi.cl_ffi.entranceProcessClip
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClSlider
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.Locale

private const val BARS = 160

private class Source(val name: String, val pcm: ShortArray, val rate: Int, val seconds: Double, val peaks: FloatArray)
private class Built(val window: String, val webm: ByteArray, val durationMs: Long, val gain: Double, val lufs: Double, val pcm: ShortArray, val rate: Int)

private fun fmtTime(s: Double): String { val m = (Math.max(0.0, s) / 60).toInt(); val r = Math.max(0.0, s) - m * 60; return "%d:%04.1f".format(Locale.US, m, r) }
private fun fmtSecs(ms: Long) = "%.1f s".format(Locale.US, ms / 1000.0)
private fun fmtSize(b: Int) = if (b < 1024) "$b B" else "${Math.round(b / 1024.0)} KB"

/**
 * Settings > Activity & Style > Calls > Entrance sound > Custom (desktop `CustomEntranceSound.tsx`): pick an audio file,
 * choose up to 2.5 s of it on a waveform strip (drag / tap the strip, or the Start + Length sliders), Preview what the
 * others will hear, then Use it. Decode, trim, loudness normalise (-16 LUFS), true-peak limit (-1.5 dBTP), fade and
 * the WebM mux all run on this device (the Rust core); the Opus encode is MediaCodec. The sound is kept on your
 * devices only; the server learns just `custom:<content id>`.
 */
@Composable
fun CustomEntranceSheet(userId: String, onDone: (String) -> Unit, onCancel: () -> Unit, onError: (String) -> Unit) {
    ClSheet(onDismiss = onCancel) { closer ->
        val ctx = LocalContext.current
        val scope = rememberCoroutineScope()
        val limits = remember { entranceLimits() }
        val maxClip = limits[0]; val minClip = limits[1]; val maxSource = limits[3]
        var phase by remember { mutableStateOf("idle") } // idle | reading | ready | working | saving
        var src by remember { mutableStateOf<Source?>(null) }
        var start by remember { mutableStateOf(0.0) }
        var len by remember { mutableStateOf(maxClip) }
        var built by remember { mutableStateOf<Built?>(null) }
        var msg by remember { mutableStateOf("") }
        val windowKey = "%.3f|%.3f".format(Locale.US, start, len)
        val current = built?.takeIf { it.window == windowKey }
        val busy = phase == "reading" || phase == "working" || phase == "saving"

        fun onFile(uri: Uri?) {
            if (uri == null) return
            msg = ""
            var name = uri.lastPathSegment ?: "audio"; var size = -1L
            runCatching { ctx.contentResolver.query(uri, null, null, null, null)?.use { c -> if (c.moveToFirst()) {
                val ni = c.getColumnIndex(OpenableColumns.DISPLAY_NAME); val si = c.getColumnIndex(OpenableColumns.SIZE)
                if (ni >= 0) name = c.getString(ni) ?: name; if (si >= 0 && !c.isNull(si)) size = c.getLong(si)
            } } }
            val bad = entranceCheckInputFile(name, ctx.contentResolver.getType(uri) ?: "", size.coerceAtLeast(1).toULong())
            if (bad != null) { msg = entranceErrorText(bad); return }
            phase = "reading"
            scope.launch {
                try {
                    val pcm = EntranceAudio.decodeUri(ctx, uri, maxSource)
                    if (pcm.seconds < minClip) throw EntranceAudio.Failure("window too short")
                    src = Source(name, pcm.samples, pcm.rate, pcm.seconds, EntranceAudio.waveform(pcm.samples, BARS))
                    start = 0.0; len = Math.min(maxClip, pcm.seconds); built = null; phase = "ready"
                } catch (f: EntranceAudio.Failure) { msg = entranceErrorText(f.code); phase = if (src != null) "ready" else "idle" }
            }
        }
        val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { onFile(it) }
        fun pick() = picker.launch(arrayOf("audio/*", "video/webm", "application/ogg"))

        /** Process + encode the current window (cached until the window changes). */
        suspend fun build(): Built? {
            val s = src ?: return null
            current?.let { return it }
            phase = "working"; msg = ""
            try {
                val from = (start * s.rate).toInt().coerceIn(0, s.pcm.size)
                val to = (from + len * s.rate).toInt().coerceAtMost(s.pcm.size)
                val clip = withContext(Dispatchers.Default) { entranceProcessClip(EntranceAudio.toBytes(s.pcm, from, to), s.rate.toUInt(), 0.0, (to - from).toDouble() / s.rate) }
                var webm: ByteArray? = null
                var tooBig = false
                for (br in entranceBitrates()) {
                    val enc = EntranceAudio.encodeOpus(clip.pcmS16le, br.toInt()) ?: run { msg = entranceErrorText("encode_failed"); return null }
                    val out = withContext(Dispatchers.Default) { entranceMuxWebm(enc.packets, enc.timestampsUs, enc.opusHead, clip.durationMs.toDouble()) }
                    if (out.size <= limits[4]) { webm = out; tooBig = false; break } else tooBig = true
                }
                if (webm == null) { msg = entranceErrorText(if (tooBig) "too_large" else "encode_failed"); return null }
                // Must play back before we keep it.
                val dec = EntranceAudio.decodeBytes(webm) ?: run { msg = entranceErrorText("encode_failed"); return null }
                val gain = entranceListenerGain(EntranceAudio.toBytes(dec.samples), 1u, dec.rate.toUInt())
                return Built(windowKey, webm, clip.durationMs, gain, clip.outputLufs, dec.samples, dec.rate).also { built = it }
            } catch (e: Exception) {
                msg = entranceErrorText((e.message ?: "").removePrefix("Failed: ").let { if (it == "silent" || it == "window too short") it else "" }); return null
            } finally { phase = "ready" }
        }

        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                ClText(src?.name ?: "Your own entrance sound", Cl.Roles.bodyStrong, modifier = Modifier.weight(1f))
                src?.let { ClText(fmtTime(it.seconds), Cl.Roles.caption, ClTone.Tertiary) }
            }
            val s = src
            if (s == null) {
                ClText("MP3, OGG, WAV, M4A or WebM, up to ${(limits[2] / (1024 * 1024)).toInt()} MB. You choose up to $maxClip seconds of it. It is processed and kept on your devices only.", Cl.Roles.caption, ClTone.Tertiary)
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClButton("Choose a file", { pick() }, size = ClButtonSize.Md, loading = phase == "reading", icon = ClIcons.Upload)
                    ClButton("Cancel", { closer.close() }, variant = ClButtonVariant.Ghost, enabled = !busy)
                }
            } else {
                val maxLen = Math.min(maxClip, s.seconds)
                val maxStart = Math.max(0.0, s.seconds - len)
                // The strip: a pointer shortcut for Start (tap or drag centres the window there); the sliders are the precise path.
                Canvas(
                    Modifier.fillMaxWidth().height(72.dp).clip(RoundedCornerShape(12.dp)).background(Cl.Colors.surface)
                        .semantics { contentDescription = "Waveform. Tap or drag to move the chosen part." }
                        .pointerInput(s, len, busy) {
                            if (busy) return@pointerInput
                            fun at(x: Float) { start = Math.min(maxStart, Math.max(0.0, (x / size.width) * s.seconds - len / 2)) }
                            detectTapGestures { at(it.x) }
                        }
                        .pointerInput(s, len, busy) {
                            if (busy) return@pointerInput
                            detectDragGestures { c, _ -> start = Math.min(maxStart, Math.max(0.0, (c.position.x / size.width) * s.seconds - len / 2)) }
                        },
                ) {
                    val bw = size.width / BARS
                    val a = (start / s.seconds * size.width).toFloat(); val b = ((start + len) / s.seconds * size.width).toFloat()
                    drawRoundRect(Cl.Colors.lume.copy(alpha = 0.14f), Offset(a, 0f), Size(b - a, size.height), CornerRadius(8.dp.toPx()))
                    for (i in 0 until BARS) {
                        val h = Math.max(2.dp.toPx(), s.peaks[i] * size.height * 0.9f)
                        val t = (i + 0.5) / BARS * s.seconds
                        val inside = t >= start && t <= start + len
                        drawRoundRect(if (inside) Cl.Colors.lume else Cl.Colors.faint.copy(alpha = 0.6f), Offset(i * bw + bw * 0.15f, (size.height - h) / 2), Size(Math.max(1f, bw * 0.7f), h), CornerRadius(bw * 0.3f))
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    ClText("Start ${fmtTime(start)}", Cl.Roles.caption, ClTone.Secondary)
                    ClText("Length ${"%.2f".format(Locale.US, len)} s", Cl.Roles.caption, ClTone.Secondary)
                }
                ClSlider(Math.min(start, maxStart).toFloat(), { start = it.toDouble().coerceIn(0.0, maxStart) }, min = 0f, max = Math.max(0.01, maxStart).toFloat(), step = 0.05f, resetValue = 0f, enabled = !busy && maxStart > 0, label = "Start of the clip")
                ClSlider(len.toFloat(), { v -> len = v.toDouble().coerceIn(minClip, maxLen); if (start + len > s.seconds) start = Math.max(0.0, s.seconds - len) }, min = minClip.toFloat(), max = Math.max(minClip + 0.01, maxLen).toFloat(), step = 0.05f, resetValue = maxLen.toFloat(), enabled = !busy, label = "Length of the clip")
                ClText(
                    when {
                        phase == "working" -> "Processing on this device…"
                        phase == "saving" -> "Saving…"
                        current != null -> "Ready: ${fmtSecs(current.durationMs)}, ${fmtSize(current.webm.size)}, leveled to ${Math.round(current.lufs)} LUFS."
                        else -> "${fmtTime(start)} to ${fmtTime(start + len)}. Preview to hear what the others will hear."
                    },
                    Cl.Roles.caption, ClTone.Tertiary,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                    ClButton("Preview", { scope.launch { build()?.let { EntranceSounds.previewCustom(it.pcm, it.rate, it.gain) } } }, variant = ClButtonVariant.Ghost, enabled = !busy, icon = ClIcons.Volume, modifier = Modifier.weight(1f))
                    ClButton("Use this sound", {
                        scope.launch {
                            val r = build() ?: return@launch
                            phase = "saving"
                            val id = try { withContext(Dispatchers.IO) { Core.engine.ownEntranceSoundSet(r.webm, r.durationMs) } } catch (e: Exception) { msg = entranceErrorText("encode_failed"); phase = "ready"; return@launch }
                            OwnEntranceSound.changed()
                            try { CallPersonalization.saveOwn(userId, sound = "custom:$id"); onDone("Entrance sound: your custom sound, ${fmtSecs(r.durationMs)}"); closer.close() }
                            catch (e: Exception) { onError("Your sound is saved on this device, but it could not be turned on for calls. Check your connection and pick Custom again."); closer.close() }
                        }
                    }, loading = phase == "saving" || phase == "working", enabled = !busy, modifier = Modifier.weight(1f))
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Other file", { pick() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !busy)
                    ClButton("Cancel", { closer.close() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !busy)
                }
            }
            if (msg.isNotEmpty()) ClText(msg, Cl.Roles.caption, ClTone.Careful)
        }
    }
}
