package chat.cipherline.nativeapp.calls

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationCompat
import chat.cipherline.nativeapp.MainActivity
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * SENDING the phone's screen into a call (gap-calls V7).
 *
 * Android 10-17: MediaProjection. LiveKit's own `ScreenCaptureService` is the `mediaProjection`
 * foreground service (declared in its manifest, merged into ours) and it shows the notification
 * built here: "You're sharing your screen" with a Stop action. The frames go through the same
 * LiveKit E2EE frame cryptor as the camera (the room's key provider covers every local track), so
 * nothing is published without the call key — [CallRoom.setScreenShare] also refuses without one.
 *
 * Share audio: Android 10+ `AudioPlaybackCapture` (LiveKit `ScreenAudioCapturer`). With a server that issues a
 * helper grant it rides its OWN E2EE connection ([ShareAudioConn], [ShareAudioMode.Helper]): viewers hear it only after
 * pressing Watch and your mic mute does not touch it. Otherwise it is mixed into the microphone track's buffer
 * ([ShareAudioMode.Mixed]) — the same encrypted audio path, and so silent while you are muted. Apps that opt out of playback capture (most DRM / call / banking apps) stay
 * silent by the platform's rule. Android 9 and below: video only.
 *
 * The CallScreen hooks (one line each, owned by lane calls-ui): `ScreenShareButton(...)` in the
 * console capsule and `ScreenShareChip()` above it.
 */
object ScreenShare {
    /** True while this phone is publishing its screen. */
    val sharing = MutableStateFlow(false)
    private const val CHANNEL = "call_screen_share"
    const val NOTIFICATION_ID = 0xCA13
    const val EXTRA_STOP = "stop_screen_share"

    fun notification(context: Context): Notification {
        val nm = context.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Screen sharing", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(
            context, 20, chat.cipherline.nativeapp.core.PendingActions.intent(context) { putExtra(CallService.EXTRA_SHOW_CALL, true) },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val stop = PendingIntent.getBroadcast(
            context, 21, Intent(context, ScreenShareReceiver::class.java).putExtra(EXTRA_STOP, true),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle("You're sharing your screen")
            .setContentText("Everyone in the call can see it. Tap Stop to end.")
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(NotificationCompat.CATEGORY_SERVICE)
            .setContentIntent(open)
            .addAction(0, "Stop sharing", stop)
            .build()
    }
}

class ScreenShareReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.getBooleanExtra(ScreenShare.EXTRA_STOP, false)) CallManager.stopScreenShare()
    }
}

/**
 * What "Smooth" and "Sharp" mean for a screen share, the same on both phones (owner 2026-11-20; iOS `SharePreset`):
 * Smooth = motion (frame rate first), Sharp = text (resolution first).
 *   Smooth: long edge 1280 px, up to 30 fps, 2.5 Mbit/s ceiling, when squeezed keeps the frame rate.
 *   Sharp : long edge 1920 px, up to 15 fps, 4 Mbit/s ceiling,   when squeezed keeps the resolution.
 */
enum class ShareQuality(
    val label: String, val sub: String, val spec: String, val hint: String,
    val longEdge: Int, val shortEdge: Int, val fps: Int, val maxBitrateBps: Int, val maintainFramerate: Boolean,
) {
    Smooth("Smooth", "Up to 30 fps, up to 1280 px — scrolling, video and games", "Up to 30 fps, up to 1280 px", "Scrolling, video and games", 1280, 720, 30, 2_500_000, true),
    Sharp("Sharp", "Up to 15 fps, up to 1920 px — small text and documents", "Up to 15 fps, up to 1920 px", "Small text and documents", 1920, 1080, 15, 4_000_000, false);

    /** What the sender keeps when the network or the encoder has to give: Smooth the frame rate, Sharp the resolution. */
    val degradation: livekit.org.webrtc.RtpParameters.DegradationPreference
        get() = if (maintainFramerate) livekit.org.webrtc.RtpParameters.DegradationPreference.MAINTAIN_FRAMERATE
        else livekit.org.webrtc.RtpParameters.DegradationPreference.MAINTAIN_RESOLUTION
}

/** One quality choice: icon, name, the numbers, what it is for. Chosen = lume rim + tinted card + a check badge. */
@Composable
private fun ShareQualityTile(q: ShareQuality, on: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val shape = RoundedCornerShape(16.dp)
    androidx.compose.foundation.layout.Box(
        modifier.heightIn(min = 120.dp).clip(shape)
            .background(if (on) Cl.Colors.lumeTint else Cl.Colors.surface)
            .border(if (on) 2.dp else 1.dp, if (on) Cl.Colors.lume else Cl.Colors.border, shape)
            .clickable(onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = "${q.label}, ${q.sub}"; role = Role.RadioButton; selected = on }
            .padding(14.dp),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            androidx.compose.foundation.layout.Box(
                Modifier.size(36.dp).background(if (on) Cl.Colors.lume.copy(alpha = 0.18f) else Cl.Colors.raise, RoundedCornerShape(10.dp)),
                contentAlignment = Alignment.Center,
            ) { ClIcon(if (q == ShareQuality.Smooth) ClIcons.Signal else ClIcons.Eye, 18.dp, if (on) Cl.Colors.lume else Cl.Colors.muted) }
            Spacer(Modifier.height(4.dp))
            ClText(q.label, Cl.Roles.bodyStrong, if (on) ClTone.Body else ClTone.Secondary)
            ClText(q.spec, Cl.Roles.caption, color = if (on) Cl.Colors.lume else Cl.Colors.muted)
            ClText(q.hint, Cl.Roles.caption, ClTone.Tertiary)
        }
        if (on) androidx.compose.foundation.layout.Box(
            Modifier.align(Alignment.TopEnd).size(22.dp).background(Cl.Colors.lume, androidx.compose.foundation.shape.CircleShape),
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Check, 13.dp, Cl.Colors.onLume) }
    }
}

/**
 * The share-screen console button. Free tier: the button stays, locked; a tap opens the Pro
 * explainer (`Billing.promptUpgrade("screenshare")`) — the LiveKit token is what really enforces it.
 */
@Composable
fun ScreenShareButton(call: CallRoom, canShare: Boolean, size: Dp, lockedCopy: String = "Screen sharing isn’t on your plan", inMenu: Boolean = false, menuRequest: Int = 0, blocked: String? = null) {
    val sharing by ScreenShare.sharing.collectAsState()
    var confirm by remember { mutableStateOf(false) }
    val ctx = LocalContext.current
    // usability2: on a narrow phone the console has no room for Share (Leave was clipped); the More
    // sheet's "Share your screen" bumps [menuRequest] and runs the same action from here.
    if (inMenu) {
        androidx.compose.runtime.LaunchedEffect(menuRequest) {
            if (menuRequest == 0) return@LaunchedEffect
            if (blocked != null && !sharing) android.widget.Toast.makeText(ctx, blocked, android.widget.Toast.LENGTH_SHORT).show()
            else if (!canShare) chat.cipherline.nativeapp.ui.Billing.promptUpgrade("screenshare")
            else if (sharing) CallManager.stopScreenShare()
            else if (!CallManager.hasKeyForShare()) android.widget.Toast.makeText(ctx, "Waiting for the call to be secured…", android.widget.Toast.LENGTH_SHORT).show()
            else confirm = true
        }
        if (confirm) ShareSheet(onDismiss = { confirm = false })
        return
    }
    ConsoleButton(
        if (sharing) ClIcons.ScreenShareOff else ClIcons.ScreenShare,
        if (blocked != null && !sharing) blocked else if (!canShare) lockedCopy else if (sharing) "Stop sharing your screen" else "Share your screen",
        if (sharing) ConsoleTone.Live else if (blocked != null) ConsoleTone.Off else ConsoleTone.Neutral, size,
        onClick = {
            if (blocked != null && !sharing) android.widget.Toast.makeText(ctx, blocked, android.widget.Toast.LENGTH_SHORT).show()
            else if (!canShare) chat.cipherline.nativeapp.ui.Billing.promptUpgrade("screenshare")
            else if (sharing) CallManager.stopScreenShare()
            else if (!CallManager.hasKeyForShare()) android.widget.Toast.makeText(ctx, "Waiting for the call to be secured…", android.widget.Toast.LENGTH_SHORT).show()
            else confirm = true
        },
    )
    if (confirm) ShareSheet(onDismiss = { confirm = false })
}

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun ShareSheet(onDismiss: () -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    val ctx = LocalContext.current
    var audio by remember { mutableStateOf(Build.VERSION.SDK_INT >= 29) }
    var quality by remember { mutableStateOf(ShareQuality.Smooth) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        val data = r.data
        if (r.resultCode == Activity.RESULT_OK && data != null) CallManager.startScreenShare(data, audio && Build.VERSION.SDK_INT >= 29, quality)
        onDismiss()
    }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClIcon(ClIcons.ScreenShare, 22.dp, Cl.Colors.lume); Spacer(Modifier.width(10.dp))
                ClText("Share your screen", Cl.Roles.title)
            }
            ClText("Everyone in the call sees what is on your screen — including notifications that pop up. The picture is end-to-end encrypted like the call itself.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(bottom = 6.dp))
            // android-call-2 (owner 2026-11-20: the chooser should look like Cipherline): two picture-first choice tiles in the
            // house card style (deep card, hairline, lume rim when chosen), not a settings list.
            chat.cipherline.nativeapp.design.ClSectionLabel("Quality", padded = false)
            // Same height at every font size: the row is as tall as the taller tile and both fill it.
            Row(Modifier.fillMaxWidth().padding(top = 2.dp).height(androidx.compose.foundation.layout.IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ShareQuality.entries.forEach { q -> ShareQualityTile(q, on = q == quality, Modifier.weight(1f).fillMaxHeight()) { quality = q } }
            }
            if (Build.VERSION.SDK_INT >= 29) {
                Row(
                    Modifier.fillMaxWidth().padding(top = 8.dp).clip(RoundedCornerShape(16.dp)).background(Cl.Colors.surface)
                        .border(1.dp, Cl.Colors.border, RoundedCornerShape(16.dp)).padding(horizontal = 14.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    ClIcon(ClIcons.Volume, 20.dp, if (audio) Cl.Colors.lume else Cl.Colors.muted)
                    Column(Modifier.weight(1f)) {
                        ClText("Also share sound", Cl.Roles.bodyStrong)
                        ClText("What plays on your phone. Apps that block capture stay silent.", Cl.Roles.caption, ClTone.Tertiary)
                    }
                    ClToggle(audio, { audio = it })
                }
            } else {
                ClText("Sound can't be shared on Android 9 and older; the picture can.", Cl.Roles.caption, ClTone.Tertiary)
            }
            Spacer(Modifier.height(8.dp))
            ClButton(
                "Start sharing",
                onClick = {
                    val mpm = ctx.getSystemService(MediaProjectionManager::class.java)
                    ask.launch(mpm.createScreenCaptureIntent())
                },
                fullWidth = true,
            )
            ClButton("Not now", onClick = onDismiss, variant = ClButtonVariant.Ghost, fullWidth = true)
            Spacer(Modifier.size(8.dp))
        }
    }
}

/** "You're sharing your screen · Stop" — the in-app stop control, shown above the console while sharing. */
@Composable
fun ScreenShareChip(modifier: Modifier = Modifier) {
    val sharing by ScreenShare.sharing.collectAsState()
    if (!sharing) return
    Row(
        modifier.clip(RoundedCornerShape(50)).background(Cl.Colors.flash.copy(alpha = 0.18f))
            .clickable { CallManager.stopScreenShare() }
            .semantics { contentDescription = "You're sharing your screen. Stop sharing"; role = Role.Button }
            .padding(start = 14.dp, end = 6.dp, top = 4.dp, bottom = 4.dp)
            .height(40.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        ClIcon(ClIcons.ScreenShare, 16.dp, Cl.Colors.flash)
        ClText("You're sharing your screen", Cl.Roles.bodyStrong, maxLines = 1)
        Box48 { ClText("Stop", Cl.Roles.bodyStrong, color = Cl.Colors.flash) }
    }
}

@Composable
private fun Box48(content: @Composable () -> Unit) {
    androidx.compose.foundation.layout.Box(Modifier.height(40.dp).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) { content() }
}

/** The status pills above the console: the sharing chip and the audio-health warning (calls-os hook, one line in CallScreen). */
@Composable
fun CallOsStatus() {
    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        ScreenShareChip()
        AudioHealthChip()
    }
}

/**
 * Desktop "Adjust Quality" on a live share (ControlBar.tsx: presets Low / Default / High, resolution, frame rate), applied
 * at once with no Apply step and no new screen-capture consent: the capture format of the running share is changed in place.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun ShareQualitySheet(call: CallRoom, onDismiss: () -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    val ctx = LocalContext.current
    var res by remember { mutableStateOf(720) }
    var fps by remember { mutableStateOf(15) }
    var note by remember { mutableStateOf<String?>(null) }
    fun apply(r: Int, f: Int) {
        res = r; fps = f
        val dm = ctx.resources.displayMetrics
        val long = maxOf(dm.widthPixels, dm.heightPixels).toFloat(); val short = minOf(dm.widthPixels, dm.heightPixels).toFloat()
        val h = r; val w = ((h * long / short) / 2).toInt() * 2 // the share keeps the screen's shape (portrait: height is the long side)
        val portrait = dm.heightPixels >= dm.widthPixels
        val bitrate = ((when (r) { 480 -> 900_000; 720 -> 1_800_000; 1080 -> 3_600_000; else -> 6_000_000 }) * (if (f >= 60) 1.6 else if (f >= 30) 1.25 else 1.0)).toInt()
        val ok = if (portrait) call.adjustShareQuality(h, w, f, bitrate) else call.adjustShareQuality(w, h, f, bitrate)
        note = if (ok) null else "Couldn’t change the quality of this share."
    }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp).navigationBarsPadding().padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("Adjust share quality", Cl.Roles.title)
            ClText("Change resolution or frame rate while you share. Applied at once.", Cl.Roles.caption, ClTone.Tertiary)
            ClText("PRESET", Cl.Roles.caption, ClTone.Tertiary)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("Low" to (480 to 15), "Default" to (720 to 15), "High" to (1080 to 30)).forEach { (n, p) ->
                    chat.cipherline.nativeapp.design.ClButton(n, { apply(p.first, p.second) }, variant = if (res == p.first && fps == p.second) chat.cipherline.nativeapp.design.ClButtonVariant.Primary else chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm)
                }
            }
            ClText("RESOLUTION", Cl.Roles.caption, ClTone.Tertiary)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf(480, 720, 1080).forEach { r -> chat.cipherline.nativeapp.design.ClButton("${r}p", { apply(r, fps) }, variant = if (res == r) chat.cipherline.nativeapp.design.ClButtonVariant.Primary else chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm) }
            }
            ClText("FRAME RATE", Cl.Roles.caption, ClTone.Tertiary)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf(15, 30, 60).forEach { f -> chat.cipherline.nativeapp.design.ClButton("$f fps", { apply(res, f) }, variant = if (fps == f) chat.cipherline.nativeapp.design.ClButtonVariant.Primary else chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm) }
            }
            note?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        }
    }
}
