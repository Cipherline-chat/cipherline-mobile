package chat.cipherline.nativeapp.calls

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.delay

/** The tile menu offers Focus / Pin only when there is a picture to focus (calls-ux-2 L2). Pure, unit-tested. */
fun tileMenuHasFocus(t: CallRoom.Tile): Boolean = t.camera != null || t.screen != null || t.shareGate || t.video != null

/** How the stage is laid out (desktop: grid vs the fullscreen stage + strip). */
enum class CallLayout { Grid, Speaker }

/**
 * Long-press on a tile — desktop ParticipantCard's PopoverMenu as a bottom sheet: who it is (with
 * their connection and encryption), then Focus / Pin, Hide Video, the call-audio lane's per-person
 * volume ([TileVolumeSlot]), View Profile and, in a server call, the moderator menu.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TileMenuSheet(
    t: CallRoom.Tile,
    focused: Boolean,
    pinned: Boolean,
    canModerate: Boolean,
    onFocus: () -> Unit,
    onPin: () -> Unit,
    onHideVideo: (Boolean) -> Unit,
    onProfile: () -> Unit,
    onModerate: () -> Unit,
    onDismiss: () -> Unit,
    /** Desktop ScreenShareGate Watch / StopWatchingButton. */
    onWatch: () -> Unit = {},
    onStopWatching: () -> Unit = {},
    /** Desktop PopoverMenu canReport -> Report User. */
    onReport: () -> Unit = {},
    /** Desktop FillRow: true = Fill (crop to the tile), false = Fit, null = the layout default. */
    onFill: (Boolean?) -> Unit = {},
    /** Server calls: the self menu's "Change Nickname". */
    onNickname: (() -> Unit)? = null,
) {
    val name = if (t.isLocal) "You" else t.name
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 12.dp)) {
            Row(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                ClAvatar(t.identity, t.name, size = 40.dp)
                Column(Modifier.weight(1f)) {
                    ClText(if (t.isLocal) "${t.name} (you)" else t.name, Cl.Roles.rowTitle, maxLines = 1)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        SignalBars(t.quality, 12.dp)
                        Spacer(Modifier.width(6.dp))
                        ClText(qualityLabel(t.quality), Cl.Roles.caption, ClTone.Tertiary)
                        Spacer(Modifier.width(8.dp))
                        E2eeLine(t.e2ee)
                    }
                }
            }
            // calls-ux-2 (owner L2): Focus / Pin only for someone with a picture (camera or share) — nothing to focus otherwise.
            if (tileMenuHasFocus(t)) {
                MenuItem(if (focused) ClIcons.Collapse else ClIcons.Expand, if (focused) "Back to grid" else "Focus") { onFocus(); onDismiss() }
                MenuItem(if (pinned) ClIcons.PinOff else ClIcons.Pin, if (pinned) "Unpin" else "Pin") { onPin(); onDismiss() }
            }
            if (t.video != null) {
                // Desktop FillRow, per tile: Fill crops the picture to the tile, Fit shows all of it (a tick marks the one you chose).
                MenuItem(ClIcons.Expand, if (t.fill == true) "Fill Entire Tile ✓" else "Fill Entire Tile") { onFill(true); onDismiss() }
                MenuItem(ClIcons.Collapse, if (t.fill == false) "Fit to Tile ✓" else "Fit to Tile") { onFill(false); onDismiss() }
            }
            if (t.isLocal && onNickname != null) MenuItem(ClIcons.Edit, "Change Nickname") { onNickname(); onDismiss() }
            if (!t.isLocal && t.shareGate) MenuItem(ClIcons.Eye, "Watch screen share") { onWatch(); onDismiss() }
            if (!t.isLocal && t.isShare) MenuItem(ClIcons.ScreenShareOff, "Stop Watching") { onStopWatching(); onDismiss() }
            if (!t.isLocal && (t.hasCamera || t.videoHidden)) {
                val what = if (t.isShare) "Screen Share" else "Video"
                MenuItem(if (t.videoHidden) ClIcons.Eye else ClIcons.Hide, if (t.videoHidden) "Show $what" else "Hide $what") { onHideVideo(!t.videoHidden); onDismiss() }
            }
            if (!t.isLocal) TileVolumeSlot(t)
            if (!t.isLocal) chat.cipherline.nativeapp.calls.annotation.AnnotationMenuItems(t.identity, onDismiss) // lane annotation
            if (!t.isLocal && t.sharing && !t.shareGate) ShareAudioSlot(t)
            if (!t.isLocal) {
                // Desktop: "Silence one person from their menu" — their entrance sound never plays for you (`call.entrance_muted.<id>`).
                val key = "call.entrance_muted.${t.identity}"
                var silenced by remember(t.identity) { mutableStateOf(false) }
                androidx.compose.runtime.LaunchedEffect(t.identity) { silenced = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { chat.cipherline.nativeapp.core.Core.engine.setting(key) }.getOrNull() == "true" } }
                MenuItem(if (silenced) ClIcons.Volume else ClIcons.VolumeOff, if (silenced) "Play their entrance sound" else "Silence their entrance sound") {
                    silenced = !silenced
                    MainSafeSettings.set(key, silenced.toString())
                    onDismiss()
                }
            }
            MenuItem(ClIcons.You, "View Profile") { onDismiss(); onProfile() }
            if (!t.isLocal) MenuItem(ClIcons.Report, "Report User", danger = true) { onDismiss(); onReport() }
            if (canModerate && !t.isLocal) MenuItem(ClIcons.Shield, "Moderation…") { onDismiss(); onModerate() }
        }
    }
}

/** Desktop tile menu "Screen Audio" slider + "Mute Stream": the share's sound is its own stream, separate from the person's voice. */
@Composable
fun ShareAudioSlot(t: CallRoom.Tile) {
    var vol by remember(t.identity) { mutableStateOf(CallAudio.shareVolume(t.identity)) }
    var muted by remember(t.identity) { mutableStateOf(CallAudio.shareMuted(t.identity)) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClIcon(ClIcons.ScreenShare, 18.dp, Cl.Colors.muted)
            Box(Modifier.weight(1f)) { chat.cipherline.nativeapp.design.ClSlider(vol, { vol = it; CallAudio.setShareVolume(t.identity, it) }, 0f, 200f, 5f, resetValue = 100f, enabled = !muted, label = "${t.name} screen audio volume") }
            ClText("${vol.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(48.dp))
        }
        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                ClText("Mute Stream", Cl.Roles.body)
                ClText("Silences the screen share's sound only.", Cl.Roles.caption, ClTone.Tertiary)
            }
            chat.cipherline.nativeapp.design.ClToggle(muted, { muted = it; CallAudio.setShareMuted(t.identity, it) })
        }
    }
}

/**
 * Per-person volume / local mute lives in the call-audio lane (calls/CallAudio.kt). This is its
 * slot in the tile menu: when that lane is merged, render its per-user volume control here (and
 * drop its separate long-press sheet — long-press opens this menu now).
 */
@Composable
fun TileVolumeSlot(t: CallRoom.Tile) {
    // call-audio's per-person playback chain (CallAudio.userVolume / userMuted): only changes what
    // you hear, remembered on this phone.
    var vol by remember(t.identity) { mutableStateOf(CallAudio.userVolume(t.identity)) }
    var muted by remember(t.identity) { mutableStateOf(CallAudio.userMuted(t.identity)) }
    var quiet by remember(t.identity) { mutableStateOf(CallAudio.userNs(t.identity)) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClIcon(ClIcons.Volume, 18.dp, Cl.Colors.muted)
            Box(Modifier.weight(1f)) { chat.cipherline.nativeapp.design.ClSlider(vol, { vol = it; CallAudio.setUserVolume(t.identity, it) }, 0f, 200f, 5f, resetValue = 100f, enabled = !muted, label = "${t.name} volume") }
            ClText("${vol.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(48.dp))
        }
        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                ClText("Mute for me", Cl.Roles.body)
                ClText("They still hear you.", Cl.Roles.caption, ClTone.Tertiary)
            }
            chat.cipherline.nativeapp.design.ClToggle(muted, { muted = it; CallAudio.setUserMuted(t.identity, it) })
        }
        // Desktop tile menu "Noise Suppression" (per person, this device only).
        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                ClText("Noise suppression", Cl.Roles.body)
                ClText("Silences them between words. Only on this phone.", Cl.Roles.caption, ClTone.Tertiary)
            }
            chat.cipherline.nativeapp.design.ClToggle(quiet, { quiet = it; CallAudio.setUserNs(t.identity, it) })
        }
    }
}

@Composable
private fun E2eeLine(e: CallRoom.E2ee) {
    val (icon, text, tint) = when (e) {
        CallRoom.E2ee.Ok -> Triple(ClIcons.Lock, "Encrypted", Cl.Colors.lume)
        CallRoom.E2ee.Pending -> Triple(ClIcons.Lock, "Securing…", Cl.Colors.glow)
        CallRoom.E2ee.Failed -> Triple(ClIcons.ShieldAlert, "Can't decrypt", Cl.Colors.danger)
        CallRoom.E2ee.None -> Triple(ClIcons.Lock, "No media", Cl.Colors.faint)
    }
    ClIcon(icon, 11.dp, tint); Spacer(Modifier.width(3.dp)); ClText(text, Cl.Roles.caption, color = tint, maxLines = 1)
}

/** What the call's ⋮ menu offers (calls-ux-2 L10/L11). Pure, unit-tested. */
enum class MoreEntry { AudioOutput, ShareScreen, ShareQuality, CameraQuality, Volumes, ServerCall, Stats, Report }

/**
 * Owner 2026-11-17: "too many options — remove flip camera, voice and video settings, everyone in call, rotate screen". Flip is on
 * your own picture; everyone is the header's people button; rotation follows the phone; the Grid | Focus switch is in the header
 * (so the layout radio left this menu too). What stays: the audio route (also a long-press on the audio button), screen share when
 * the console had no room for it, share quality while sharing, camera quality (it had no in-call home), the two volume sliders,
 * the server call's own options (server calls: rename, end, move… — one entry instead of more buttons), call stats, report.
 */
fun callMoreEntries(shareMoved: Boolean, sharing: Boolean, cameraAllowed: Boolean, serverCall: Boolean, canReport: Boolean): List<MoreEntry> = buildList {
    add(MoreEntry.AudioOutput)
    if (shareMoved) add(MoreEntry.ShareScreen)
    if (sharing) add(MoreEntry.ShareQuality)
    if (cameraAllowed) add(MoreEntry.CameraQuality)
    add(MoreEntry.Volumes)
    if (serverCall) add(MoreEntry.ServerCall)
    add(MoreEntry.Stats)
    if (canReport) add(MoreEntry.Report)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CallMoreSheet(
    entries: List<MoreEntry>,
    onAudioOutput: () -> Unit,
    onShare: () -> Unit,
    onShareQuality: () -> Unit,
    onCameraQuality: () -> Unit,
    onServerCall: () -> Unit,
    onStats: () -> Unit,
    onReport: () -> Unit,
    onDismiss: () -> Unit,
) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 12.dp)) {
            for (e in entries) when (e) {
                MoreEntry.AudioOutput -> MenuItem(ClIcons.Volume, "Audio output…") { onDismiss(); onAudioOutput() }
                MoreEntry.ShareScreen -> {
                    val sharing by chat.cipherline.nativeapp.calls.ScreenShare.sharing.collectAsState()
                    MenuItem(if (sharing) ClIcons.ScreenShareOff else ClIcons.ScreenShare, if (sharing) "Stop sharing your screen" else "Share your screen") { onDismiss(); onShare() }
                }
                MoreEntry.ShareQuality -> MenuItem(ClIcons.Sliders, "Adjust share quality") { onDismiss(); onShareQuality() }
                MoreEntry.CameraQuality -> MenuItem(ClIcons.Video, "Camera quality…") { onDismiss(); onCameraQuality() }
                MoreEntry.Volumes -> {
                    // Desktop ControlBar mic / speaker menus: volume without leaving the call.
                    var mv by remember { mutableStateOf(CallAudio.micVolume()) }
                    var ov by remember { mutableStateOf(CallAudio.speakerVolume()) }
                    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            ClIcon(ClIcons.Mic, 18.dp, Cl.Colors.muted)
                            Box(Modifier.weight(1f)) { chat.cipherline.nativeapp.design.ClSlider(mv, { mv = it; CallAudio.setMicVolume(it) }, 0f, 200f, 5f, resetValue = 100f, label = "Microphone volume") }
                            ClText("${mv.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(48.dp))
                        }
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            ClIcon(ClIcons.Volume, 18.dp, Cl.Colors.muted)
                            Box(Modifier.weight(1f)) { chat.cipherline.nativeapp.design.ClSlider(ov, { ov = it; CallAudio.setSpeakerVolume(it) }, 0f, 200f, 5f, resetValue = 100f, label = "Output volume") }
                            ClText("${ov.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(48.dp))
                        }
                    }
                }
                MoreEntry.ServerCall -> MenuItem(ClIcons.Settings, "Call options…") { onDismiss(); onServerCall() }
                MoreEntry.Stats -> MenuItem(ClIcons.Signal, "Call stats") { onDismiss(); onStats() }
                MoreEntry.Report -> MenuItem(ClIcons.Send, "Report call quality…") { onDismiss(); onReport() }
            }
        }
    }
}

@Composable
private fun LayoutChoice(icon: ClIconData, title: String, sub: String, selected: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(onClick = onClick)
            .semantics(mergeDescendants = true) { role = Role.RadioButton; this.selected = selected }
            .padding(horizontal = 20.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        ClIcon(icon, 18.dp, if (selected) Cl.Colors.lume else Cl.Colors.muted)
        Column(Modifier.weight(1f)) {
            ClText(title, Cl.Roles.body, color = if (selected) Cl.Colors.lume else null)
            ClText(sub, Cl.Roles.caption, ClTone.Tertiary)
        }
        if (selected) ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume)
    }
}

/**
 * Call stats — desktop CallStatsPill + StreamStatsHud as a sheet: your connection (quality, round
 * trip), what you send, and per person what you receive (resolution, frame rate, codec, bitrate,
 * loss, jitter) with their connection and encryption. Sampled every 2 s while open; local only.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CallStatsSheet(call: CallRoom, onDismiss: () -> Unit) {
    val tiles by call.tiles.collectAsState()
    var prev by remember { mutableStateOf<CallStats.Sample?>(null) }
    var cur by remember { mutableStateOf<CallStats.Sample?>(null) }
    LaunchedEffect(call) {
        while (true) {
            val s = runCatching { call.statsSample() }.getOrNull()
            if (s != null) { prev = cur; cur = s }
            delay(2_000)
        }
    }
    val me = tiles.firstOrNull { it.isLocal }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Call stats", Cl.Roles.title)
            val s = cur
            Section("YOUR CONNECTION") {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SignalBars(me?.quality ?: CallRoom.Quality.Unknown, 16.dp)
                    ClText(qualityLabel(me?.quality ?: CallRoom.Quality.Unknown), Cl.Roles.bodyStrong)
                    Spacer(Modifier.weight(1f))
                    ClText(s?.rttMs?.let { "${it.toInt()} ms" } ?: "— ms", CallLook.timer, color = pingColor(s?.rttMs))
                }
                if (s == null) ClText("Measuring…", Cl.Roles.caption, ClTone.Tertiary)
                s?.local?.forEach { (k, st) -> StreamLine(if (st.kind == "video") "Sending video" else "Sending audio", st, CallStats.kbps(prev?.local?.get(k), st)) }
                // calls-3 (#2/#3): where the sound really plays (read back from the system) vs what was asked for; a camera failure.
                val actualRoute by call.audio.actual.collectAsState()
                val (asked, _) = remember(actualRoute, cur) { call.audio.routeReport() }
                ClText("Audio output: ${routeWord(actualRoute).replaceFirstChar { it.uppercase() }}" + (if (asked != routeWord(actualRoute) && asked != "unknown") " (asked for $asked)" else ""), Cl.Roles.caption, if (asked != routeWord(actualRoute) && asked != "unknown") ClTone.Careful else ClTone.Secondary)
                call.cameraProblem?.let { ClText("Camera: $it", Cl.Roles.caption, color = Cl.Colors.flash) }
            }
            tiles.filter { !it.isLocal }.forEach { t ->
                Section(t.name.uppercase()) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        SignalBars(t.quality, 14.dp); ClText(qualityLabel(t.quality), Cl.Roles.caption, ClTone.Secondary)
                        Spacer(Modifier.weight(1f)); E2eeLine(t.e2ee)
                    }
                    val mine = s?.remote?.filter { it.value.first == t.identity }.orEmpty()
                    if (mine.isEmpty()) ClText("No media received yet", Cl.Roles.caption, ClTone.Tertiary)
                    mine.forEach { (k, v) -> StreamLine(if (v.second.kind == "video") "Video" else "Audio", v.second, CallStats.kbps(prev?.remote?.get(k)?.second, v.second)) }
                }
            }
            if (tiles.none { !it.isLocal }) ClText("Nobody else is in the call yet.", Cl.Roles.caption, ClTone.Tertiary)
            ClText("Stats stay on this device.", Cl.Roles.caption, ClTone.Tertiary)
        }
    }
}

/** Desktop `pingColor` (hooks/useCallStats.ts): green under 80 ms, yellow under 200, else red. */
internal fun pingColor(ms: Double?): Color = when {
    ms == null -> Cl.Colors.faint
    ms < 80 -> Cl.Colors.ok
    ms < 200 -> Cl.Colors.glow
    else -> Cl.Colors.danger
}

@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
    Column(
        Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(12.dp)).border(1.dp, Color.White.copy(alpha = 0.06f), RoundedCornerShape(12.dp)).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        ClText(title, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
        content()
    }
}

@Composable
private fun StreamLine(label: String, s: CallStats.Stream, kbps: Int?) {
    val parts = buildList {
        if (s.width != null && s.height != null && s.width > 0) add("${s.width}×${s.height}")
        s.fps?.let { add("${it.toInt()} fps") }
        s.codec?.let { add(it) }
        kbps?.let { add(if (it >= 1000) "%.1f Mbps".format(it / 1000.0) else "$it kbps") }
        val lost = s.packetsLost; val total = s.packets
        if (lost != null && total != null && total + lost > 0) add("%.1f%% loss".format(lost * 100.0 / (total + lost)))
        s.jitterMs?.let { add("${it.toInt()} ms jitter") }
    }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Top) {
        ClText(label, Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.width(112.dp))
        ClText(parts.joinToString(" · ").ifEmpty { "—" }, Cl.Roles.monoSm, modifier = Modifier.weight(1f))
    }
    // share-rx: what the decoder did (the evidence a frozen / distorted picture needs; also in the call report).
    s.rx?.let { rx ->
        val prof = Regex("profile-level-id=([0-9a-fA-F]{6})").find(rx.fmtp ?: "")?.groupValues?.get(1)
        val detail = listOfNotNull(
            prof?.let { "profile $it" }, rx.decoder, rx.powerEfficient?.let { if (it) "hardware" else "software" },
            "rcv ${rx.framesReceived} · dec ${rx.framesDecoded} · drop ${rx.framesDropped}", "key ${rx.keyFramesDecoded}",
            "pli ${rx.pli} nack ${rx.nack}", if (rx.freezeCount > 0) "${rx.freezeCount} freezes (${rx.freezeMs / 1000}s)" else null,
            rx.jitterBufferMs?.let { "jb ${it.toInt()} ms" },
        )
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Top) {
            Spacer(Modifier.width(112.dp))
            ClText(detail.joinToString(" · "), Cl.Roles.monoSm, ClTone.Tertiary, modifier = Modifier.weight(1f))
        }
    }
}

@Composable
fun MenuItem(icon: ClIconData, label: String, danger: Boolean = false, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(onClick = onClick).padding(horizontal = 20.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        ClIcon(icon, 18.dp, if (danger) Cl.Colors.flash else Cl.Colors.muted)
        ClText(label, Cl.Roles.body, color = if (danger) Cl.Colors.flash else null)
    }
}

/**
 * The strip above the stage for states that need words (desktop puts them where "Reconnecting…"
 * sits): reconnecting, listen-only, and someone whose media cannot be decrypted (named — "someone"
 * is not actionable; desktop CallEncryptionIndicator 'mixed').
 */
@Composable
fun CallNotices(reconnecting: Boolean, listenOnly: Boolean, undecryptable: List<String>, speakDenied: String) {
    if (reconnecting) Notice(ClIcons.Refresh, "Reconnecting… your call will pick up where it left off.", Cl.Colors.glow)
    if (listenOnly) Notice(ClIcons.MicOff, "Listen only — $speakDenied.", Cl.Colors.muted)
    if (undecryptable.isNotEmpty()) {
        val who = when (undecryptable.size) { 1 -> undecryptable[0]; 2 -> "${undecryptable[0]} and ${undecryptable[1]}"; else -> "${undecryptable[0]} and ${undecryptable.size - 1} others" }
        Notice(ClIcons.ShieldAlert, "Can't decrypt $who's audio or video. Nothing unencrypted is ever played — ask them to rejoin.", Cl.Colors.danger)
    }
}

@Composable
private fun Notice(icon: ClIconData, text: String, tint: Color) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp).background(Cl.Colors.deep, RoundedCornerShape(12.dp))
            .border(1.dp, tint.copy(alpha = 0.3f), RoundedCornerShape(12.dp)).padding(horizontal = 12.dp, vertical = 9.dp)
            .semantics(mergeDescendants = true) { contentDescription = text },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        ClIcon(icon, 14.dp, tint)
        ClText(text, Cl.Roles.caption, color = Cl.Colors.muted, modifier = Modifier.weight(1f))
    }
}

/** Desktop SoloKickDialog. */
@Composable
fun SoloKickDialog() {
    val show by CallManager.soloKicked.collectAsState()
    if (!show) return
    androidx.compose.material3.AlertDialog(
        onDismissRequest = { CallManager.soloKicked.value = false },
        icon = { Box(Modifier.size(40.dp).background(Cl.Colors.flash.copy(alpha = 0.15f), CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.PhoneHangUp, 18.dp, Cl.Colors.flash) } },
        title = { ClText("Call ended", Cl.Roles.title) },
        text = { ClText("You were removed from the call because you were alone for 15 minutes.", Cl.Roles.body, ClTone.Secondary) },
        confirmButton = { ClButton("Got it", { CallManager.soloKicked.value = false }) },
        containerColor = Cl.Colors.deep, tonalElevation = 0.dp, shape = androidx.compose.foundation.shape.RoundedCornerShape(14.dp), modifier = Modifier.border(1.dp, Cl.Colors.border, androidx.compose.foundation.shape.RoundedCornerShape(14.dp)), // popup surface spec (member-card)
    )
}
