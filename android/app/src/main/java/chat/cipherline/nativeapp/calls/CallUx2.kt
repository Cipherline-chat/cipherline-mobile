package chat.cipherline.nativeapp.calls

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIconPath
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import com.twilio.audioswitch.AudioDevice

/** Call-only glyphs the design system does not have (absolute M/L/C/Z, 24-unit grid, stroked like the rest). */
object CallIcons {
    /** Front ⇄ back camera (the standard "switch camera" mark) — owner L4: the old circular-arrows icon read as "rotate the screen". */
    val SwitchCamera = ClIconData(listOf(
        ClIconPath("M11 19L4 19C2.9 19 2 18.1 2 17L2 7C2 5.9 2.9 5 4 5L9 5", false, true),
        ClIconPath("M13 5L20 5C21.1 5 22 5.9 22 7L22 17C22 18.1 21.1 19 20 19L15 19", false, true),
        ClIconPath("M15 12C15 13.66 13.66 15 12 15C10.34 15 9 13.66 9 12C9 10.34 10.34 9 12 9C13.66 9 15 10.34 15 12Z", false, true),
        ClIconPath("M18 22L15 19L18 16", false, true),
        ClIconPath("M6 2L9 5L6 8", false, true),
    ))
    val Bluetooth = ClIconData(listOf(ClIconPath("M7 7L17 17L12 22L12 2L17 7L7 17", false, true)))
}

/** The glyph for where call audio plays (the badge on the audio button). */
fun routeIcon(d: AudioDevice?): ClIconData = when (d) {
    null, is AudioDevice.Speakerphone -> ClIcons.Speaker
    is AudioDevice.Earpiece -> ClIcons.Phone
    is AudioDevice.BluetoothHeadset -> CallIcons.Bluetooth
    else -> ClIcons.Headphones
}

/**
 * The output a call starts on (owner L5: "speaker phone on by default"): a wired headset or Bluetooth device when one is connected,
 * else the loudspeaker. The earpiece only when you pick it. Your pick sticks for that call; the next call starts from this rule
 * again (desktop keeps no per-call output memory either; its default device is a Settings choice). Pure, unit-tested.
 */
fun defaultRoute(available: List<AudioDevice>): AudioDevice? = defaultRouteOf(available, ::routeKind)

enum class RouteKind { Wired, Bluetooth, Speaker, Earpiece }
fun routeKind(d: AudioDevice): RouteKind = when (d) {
    is AudioDevice.WiredHeadset -> RouteKind.Wired
    is AudioDevice.BluetoothHeadset -> RouteKind.Bluetooth
    is AudioDevice.Speakerphone -> RouteKind.Speaker
    else -> RouteKind.Earpiece
}
/** The rule itself, over any device type (unit-tested; AudioSwitch's device constructors are internal). */
fun <T> defaultRouteOf(available: List<T>, kind: (T) -> RouteKind): T? =
    available.firstOrNull { kind(it) == RouteKind.Wired } ?: available.firstOrNull { kind(it) == RouteKind.Bluetooth }
        ?: available.firstOrNull { kind(it) == RouteKind.Speaker } ?: available.firstOrNull()

/**
 * calls-ux-2 (B1): a just-subscribed camera / share that the layout's plan does not name YET is left alone (on, the SDK default)
 * instead of being switched off by the stale plan — the "off" reached the SFU first and the "on" that followed did not bring frames
 * back (live: ~13 s of avatar). Only while [freshUntil] is ahead of [now]; a deliberate off (hidden, screen off, background) always wins.
 */
fun holdFreshSubscription(want: StageLayout.Quality, missingFromPlan: Boolean, deliberateOff: Boolean, freshUntil: Long?, now: Long): Boolean =
    want == StageLayout.Quality.Off && missingFromPlan && !deliberateOff && (freshUntil ?: 0L) > now

/** call-audio-crash: what turning the mic on / off has to do (see CallRoom.setMicSafely). Pure, unit-tested. */
enum class MicStep { PublishWithoutPrewarm, Toggle }
fun micStep(published: Boolean, on: Boolean): MicStep = when {
    published -> MicStep.Toggle
    // Not published yet: publish it ourselves (never through LiveKit's prewarm), even for a muted / push-to-talk join, so the
    // first unmute later is a plain toggle and never a first publish.
    else -> MicStep.PublishWithoutPrewarm
}

/** In-call camera quality (it had no home in the call; Settings › Voice & Video keeps the same choice). Applies to the running camera. */
@Composable
fun CameraQualitySheet(call: CallRoom, onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    val front by call.cameraFront.collectAsState()
    val caps = remember(front) { CameraQuality.caps(ctx, front) }
    var pick by remember { mutableStateOf(MainSafeSettings.get("voice.camera_quality") ?: "auto") }
    val options = listOf("auto" to "Auto (best your camera does)") + CameraQuality.tiers.map { it.first }.filter { caps.supported[it] != false }.map { it to it }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp, vertical = 8.dp)) {
            ClText("Camera quality", Cl.Roles.title)
            ClText("Higher sizes use more battery and data. Auto steps down by itself when the phone is hot or the connection is poor.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 2.dp, bottom = 12.dp))
            for ((id, label) in options) {
                val on = id == pick
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(12.dp))
                        .background(if (on) Cl.Colors.lume.copy(alpha = 0.12f) else Color.Transparent)
                        .clickable { pick = id; MainSafeSettings.set("voice.camera_quality", id); call.applyCameraQuality(ctx); onDismiss() }
                        .semantics { contentDescription = label + if (on) ", selected" else "" }
                        .padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ClText(label, Cl.Roles.bodyStrong, modifier = Modifier.weight(1f))
                    if (on) ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume)
                }
            }
            Spacer(Modifier.width(1.dp).heightIn(min = 8.dp))
        }
    }
}
