package chat.cipherline.nativeapp.calls

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.design.ClDark as Cl   // call-popups-dark: everything that opens over a call is a dark island
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.delay
import uniffi.cl_ffi.VoiceMemberFfi

/**
 * The desktop call look, shared by the channel list, the in-call page and the minimised bar
 * (desktop SpeakingRing, ParticipantStatusIcons, ControlBar `.cl-console`, HuddleCallCard timer).
 * Colours come from the design tokens; the few desktop literals that have no token are named here.
 */
object CallLook {
    /** Desktop `border-white/[0.11]` … `[0.16]` hairlines and `bg-white/[0.04]` washes. */
    val hairline = Color.White.copy(alpha = 0.11f)
    val hairlineLive = Color.White.copy(alpha = 0.15f)
    val wash = Color.White.copy(alpha = 0.04f)
    /** Text on cards: desktop `text-white/80` / `/85`. */
    val cardText = Color.White.copy(alpha = 0.85f)
    /** Desktop's server-moderation red (`text-red-500`) vs the self mute / deafen red (`red-400` ≈ flash). */
    val serverRed = Cl.Colors.danger
    val selfRed = Cl.Colors.flash
    val timer = TextStyle(fontFamily = Cl.Fonts.mono, fontWeight = FontWeight(600), fontSize = 12.sp, lineHeight = 16.sp)
    val joinPill = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 11.sp, lineHeight = 13.sp, letterSpacing = 0.8.sp)
}

/** Desktop formatDuration: M:SS, or H:MM:SS past an hour. */
fun callDuration(sinceMs: Long, nowMs: Long = System.currentTimeMillis()): String {
    val s = ((nowMs - sinceMs) / 1000).coerceAtLeast(0)
    return if (s >= 3600) "%d:%02d:%02d".format(s / 3600, s / 60 % 60, s % 60) else "%d:%02d".format(s / 60, s % 60)
}

/** Wall-clock ms, ticking once a second (for live call timers). */
@Composable
fun rememberSecondTicker(): Long {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) { while (true) { delay(1000 - System.currentTimeMillis() % 1000); now = System.currentTimeMillis() } }
    return now
}

/**
 * An avatar inside desktop's SpeakingRing: a 2 dp green ring plus a soft glow while they talk, a
 * faint white hairline when idle. [dimmed] = muted / deafened (desktop drops the avatar to 50 %).
 * The ring fades (motion token `press`); Reduce Motion switches it without a fade.
 */
@Composable
fun SpeakingAvatar(userId: String, name: String, size: Dp, speaking: Boolean, modifier: Modifier = Modifier, dimmed: Boolean = false, glow: Dp = 6.dp) {
    val reduce = LocalReduceMotion.current
    val on by animateFloatAsState(if (speaking) 1f else 0f, if (reduce) tween(0) else tween(Cl.Timings.viewEnter.toInt()), label = "speak")
    androidx.compose.runtime.LaunchedEffect(userId) { CallPersonalization.request(listOf(userId)) } // batched with everyone else on screen
    val ring = CallPersonalization.ringColor(userId) // the colour they chose (lifted if too dark), else the stock green
    Box(
        modifier.size(size).drawBehind {
            val r = this.size.minDimension / 2
            // calls-ux-2 (owner: "I don't like the green speaking text and illumination"): a thin ring in the person's ring
            // colour, no glow. `glow` is kept in the signature for callers; it no longer draws anything.
            if (on > 0f) drawCircle(ring.copy(alpha = 0.85f * on), radius = r + 1.dp.toPx(), style = Stroke(2.dp.toPx()))
            // calls-3 (#6, owner: "remove the decoration ring around profile pictures in calls"): no idle hairline ring either —
            // only the speaking ring (above) ever circles a picture in a call.
        },
        contentAlignment = Alignment.Center,
    ) {
        ClAvatar(userId, name, size = size, modifier = Modifier.alpha(if (dimmed) 0.5f else 1f))
    }
}

/** Desktop ParticipantStatusIcons, same order and colours: server mute / deafen (red-500),
 *  self deafen / mute (red-400), then screen share and camera (muted). */
@Composable
fun MemberStatusGlyphs(m: VoiceMemberFfi, size: Dp = 14.dp) {
    Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
        if (m.serverMuted) ClIcon(ClIcons.MicOff, size, CallLook.serverRed)
        if (m.serverDeafened) ClIcon(ClIcons.HeadphonesOff, size, CallLook.serverRed)
        if (m.deafened && !m.serverDeafened) ClIcon(ClIcons.HeadphonesOff, size, CallLook.selfRed)
        if (m.muted && !m.serverMuted && !m.deafened) ClIcon(ClIcons.MicOff, size, CallLook.selfRed)
        if (m.screenShare) ClIcon(ClIcons.ScreenShare, size, Cl.Colors.muted)
        if (m.camera) ClIcon(ClIcons.Video, size, Cl.Colors.muted)
    }
}

/** Desktop `.cl-ctrlbtn` tones. */
enum class ConsoleTone { Neutral, Off, Live, Danger }

/**
 * One control of the call console (desktop ControlBar): a circle with no fill and a hairline rim
 * (neutral), a red wash (off: muted / deafened), solid lume (live: camera on), or solid red (Leave).
 * [label] widens it into a pill (desktop's Leave grows a label when there is room).
 */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun ConsoleButton(
    icon: ClIconData,
    contentDescription: String,
    tone: ConsoleTone,
    size: Dp,
    onClick: () -> Unit,
    label: String? = null,
    enabled: Boolean = true,
    iconRotation: Float = 0f,
    /** calls-ux-2: a long-press action (the audio button's output picker). */
    onLongClick: (() -> Unit)? = null,
    longClickLabel: String? = null,
) {
    val (bg, fg) = when (tone) {
        ConsoleTone.Neutral -> Color.Transparent to Color.White.copy(alpha = 0.92f)
        ConsoleTone.Off -> Cl.Colors.flash.copy(alpha = 0.16f) to Cl.Colors.flash
        ConsoleTone.Live -> Cl.Colors.lume to Cl.Colors.onLume
        ConsoleTone.Danger -> Cl.Colors.flash to Color.White
    }
    val shape = CircleShape
    val haptic = androidx.compose.ui.platform.LocalHapticFeedback.current
    val ringed = tone == ConsoleTone.Neutral || tone == ConsoleTone.Off
    Row(
        Modifier.height(size).then(if (label == null) Modifier.width(size) else Modifier)
            .background(if (enabled) bg else Color.White.copy(alpha = 0.035f), RoundedCornerShape(50))
            .then(if (ringed) Modifier.border(1.dp, Color.White.copy(alpha = if (tone == ConsoleTone.Off) 0.06f else 0.14f), shape) else Modifier)
            .then(if (onLongClick != null) Modifier.combinedClickable(enabled = enabled, onClick = onClick, onLongClick = { haptic.performHapticFeedback(androidx.compose.ui.hapticfeedback.HapticFeedbackType.LongPress); onLongClick() }, onLongClickLabel = longClickLabel) else Modifier.clickable(enabled = enabled, onClick = onClick))
            .semantics { this.contentDescription = contentDescription; role = Role.Button }
            .padding(horizontal = if (label == null) 0.dp else size * 0.36f),
        horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically,
    ) {
        ClIcon(icon, size * 0.42f, if (enabled) fg else Color.White.copy(alpha = 0.28f), modifier = Modifier.graphicsLayer { rotationZ = iconRotation })
        if (label != null) ClText(label, Cl.Roles.label, color = fg, maxLines = 1)
    }
}

/** The hairline between console groups (audio | video | leave). */
@Composable
fun ConsoleSep(controlSize: Dp, wide: Boolean = false, vertical: Boolean = false) {
    if (vertical) Box(Modifier.padding(vertical = if (wide) 6.dp else 3.dp).height(1.dp).width(controlSize * 0.5f).background(Color.White.copy(alpha = 0.16f), RoundedCornerShape(1.dp)))
    else Box(Modifier.padding(horizontal = if (wide) 6.dp else 3.dp).width(1.dp).height(controlSize * 0.5f).background(Color.White.copy(alpha = 0.16f), RoundedCornerShape(1.dp)))
}
