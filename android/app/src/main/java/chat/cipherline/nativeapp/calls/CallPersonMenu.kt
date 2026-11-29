package chat.cipherline.nativeapp.calls

import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.VoiceMemberFfi

/**
 * calls-3 (#9, owner: "the long-press popup wastes space"). One compact sheet instead of a list of full-width rows plus a second
 * "Moderation…" sheet:
 *  - who it is (connection + encryption) with ONE primary action at the right when there is one (Watch a share / Stop watching);
 *  - their volume as one slider row (and the screen-audio slider while you watch their share);
 *  - every per-person setting as a grid of small tiles, three a row (Focus, Pin, Hide video, Mute for me, Hush, Fit / Fill,
 *    entrance sound, profile, report…), toggles lit when on;
 *  - in a server call, the moderation itself in the same sheet: Server mute / deafen / disable video / disable share as checkbox
 *    rows (optimistic, rolled back on a refusal), then Move to… and Disconnect.
 * Gating is unchanged from TileMenuSheet + MemberCallSheet: moderation only when [mod] is given (the page passes it when the channel
 * grants MODERATE_CALL_MEDIA or MANAGE_CALL_MEMBERS and the person is on the roster), media checkboxes only with MODERATE_CALL_MEDIA,
 * Move / Disconnect only with MANAGE_CALL_MEMBERS, never on yourself. The server refuses anything not allowed.
 */
data class CallModContext(val serverId: String, val member: VoiceMemberFfi, val callId: String?, val channelId: String)

/** Which tiles the person's sheet shows, in order. Pure, unit-tested (calls-3). */
enum class PersonTile { Focus, Pin, HideVideo, MuteForMe, Hush, Fit, Entrance, Nickname, Profile, Report }

fun personTiles(t: CallRoom.Tile, canNickname: Boolean): List<PersonTile> = buildList {
    if (tileMenuHasFocus(t)) { add(PersonTile.Focus); add(PersonTile.Pin) }
    if (!t.isLocal && (t.hasCamera || t.videoHidden)) add(PersonTile.HideVideo)
    if (!t.isLocal) { add(PersonTile.MuteForMe); add(PersonTile.Hush) }
    if (t.video != null) add(PersonTile.Fit)
    if (!t.isLocal) add(PersonTile.Entrance)
    if (t.isLocal && canNickname) add(PersonTile.Nickname)
    add(PersonTile.Profile)
    if (!t.isLocal) add(PersonTile.Report)
}

private val TileLabel = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 12.sp, lineHeight = 15.sp)
private val SectionLabel = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 11.sp, lineHeight = 14.sp, letterSpacing = 0.6.sp)

@Composable
fun CallPersonSheet(
    t: CallRoom.Tile,
    focused: Boolean,
    pinned: Boolean,
    mod: CallModContext?,
    onFocus: () -> Unit,
    onPin: () -> Unit,
    onHideVideo: (Boolean) -> Unit,
    onProfile: () -> Unit,
    onDismiss: () -> Unit,
    onWatch: () -> Unit,
    onStopWatching: () -> Unit,
    onReport: () -> Unit,
    onFill: (Boolean?) -> Unit,
    onNickname: (() -> Unit)?,
) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    val context = LocalContext.current
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            // Who — and the one primary action, when there is one.
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                ClAvatar(t.identity, t.name, size = 40.dp)
                Column(Modifier.weight(1f)) {
                    ClText(if (t.isLocal) "${t.name} (you)" else t.name, Cl.Roles.rowTitle, maxLines = 1)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        SignalBars(t.quality, 12.dp); Spacer(Modifier.width(6.dp))
                        ClText(qualityLabel(t.quality), Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                        Spacer(Modifier.width(8.dp)); E2eeLineCompact(t.e2ee)
                    }
                }
                when {
                    !t.isLocal && t.shareGate -> ClButton("Watch", { onWatch(); onDismiss() }, size = ClButtonSize.Sm)
                    !t.isLocal && t.isShare -> ClButton("Stop watching", { onStopWatching(); onDismiss() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    else -> {}
                }
            }
            if (!t.isLocal) VolumeRow(t)
            if (!t.isLocal && t.sharing && !t.shareGate) ShareVolumeRow(t)
            // Per-person settings: a compact grid of tiles.
            var muted by remember(t.identity) { mutableStateOf(CallAudio.userMuted(t.identity)) }
            var quiet by remember(t.identity) { mutableStateOf(CallAudio.userNs(t.identity)) }
            val entranceKey = "call.entrance_muted.${t.identity}"
            var silenced by remember(t.identity) { mutableStateOf(false) }
            LaunchedEffect(t.identity) { if (!t.isLocal) silenced = withContext(Dispatchers.IO) { runCatching { Core.engine.setting(entranceKey) }.getOrNull() == "true" } }
            val tiles = personTiles(t, onNickname != null)
            TileGrid(tiles.size) { i ->
                when (tiles[i]) {
                    PersonTile.Focus -> ActionTile(if (focused) ClIcons.Collapse else ClIcons.Expand, if (focused) "Back to grid" else "Focus", on = focused) { onFocus(); onDismiss() }
                    PersonTile.Pin -> ActionTile(if (pinned) ClIcons.PinOff else ClIcons.Pin, if (pinned) "Unpin" else "Pin", on = pinned) { onPin(); onDismiss() }
                    PersonTile.HideVideo -> {
                        val what = if (t.isShare) "share" else "video"
                        ActionTile(if (t.videoHidden) ClIcons.Eye else ClIcons.Hide, if (t.videoHidden) "Show $what" else "Hide $what", on = t.videoHidden) { onHideVideo(!t.videoHidden); onDismiss() }
                    }
                    PersonTile.MuteForMe -> ActionTile(if (muted) ClIcons.VolumeOff else ClIcons.Volume, "Mute for me", on = muted, toggle = true) { muted = !muted; CallAudio.setUserMuted(t.identity, muted) }
                    PersonTile.Hush -> ActionTile(ClIcons.MicOff, "Noise suppression", on = quiet, toggle = true) { quiet = !quiet; CallAudio.setUserNs(t.identity, quiet) }
                    // Desktop FillRow as one tile: Fit ⇄ Fill for this tile (the default follows the layout).
                    PersonTile.Fit -> ActionTile(if (t.fill == true) ClIcons.Collapse else ClIcons.Expand, if (t.fill == true) "Fit to tile" else "Fill tile", on = t.fill == true) { onFill(t.fill != true); onDismiss() }
                    PersonTile.Entrance -> ActionTile(if (silenced) ClIcons.VolumeOff else ClIcons.Volume, "Entrance sound", on = !silenced, toggle = true) {
                        silenced = !silenced; MainSafeSettings.set(entranceKey, silenced.toString())
                    }
                    PersonTile.Nickname -> ActionTile(ClIcons.Edit, "Nickname") { onNickname?.invoke(); onDismiss() }
                    PersonTile.Profile -> ActionTile(ClIcons.You, "Profile") { onDismiss(); onProfile() }
                    PersonTile.Report -> ActionTile(ClIcons.Report, "Report", danger = true) { onDismiss(); onReport() }
                }
            }
            if (mod != null && !t.isLocal) ModerationSection(mod, t.name, onDone = onDismiss, toast = { Toast.makeText(context, it, Toast.LENGTH_LONG).show() })
        }
    }
}

@Composable
private fun E2eeLineCompact(e: CallRoom.E2ee) {
    val (icon, text, tint) = when (e) {
        CallRoom.E2ee.Ok -> Triple(ClIcons.Lock, "Encrypted", Cl.Colors.lume)
        CallRoom.E2ee.Pending -> Triple(ClIcons.Lock, "Securing…", Cl.Colors.glow)
        CallRoom.E2ee.Failed -> Triple(ClIcons.ShieldAlert, "Can't decrypt", Cl.Colors.danger)
        CallRoom.E2ee.None -> Triple(ClIcons.Lock, "No media", Cl.Colors.faint)
    }
    ClIcon(icon, 11.dp, tint); Spacer(Modifier.width(3.dp)); ClText(text, Cl.Roles.caption, color = tint, maxLines = 1)
}

@Composable
private fun VolumeRow(t: CallRoom.Tile) {
    var vol by remember(t.identity) { mutableStateOf(CallAudio.userVolume(t.identity)) }
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        ClIcon(ClIcons.Volume, 18.dp, Cl.Colors.muted)
        Box(Modifier.weight(1f)) { chat.cipherline.nativeapp.design.ClSlider(vol, { vol = it; CallAudio.setUserVolume(t.identity, it) }, 0f, 200f, 5f, resetValue = 100f, enabled = !CallAudio.userMuted(t.identity), label = "${t.name} volume") }
        ClText("${vol.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(44.dp))
    }
}

@Composable
private fun ShareVolumeRow(t: CallRoom.Tile) {
    var vol by remember(t.identity) { mutableStateOf(CallAudio.shareVolume(t.identity)) }
    var muted by remember(t.identity) { mutableStateOf(CallAudio.shareMuted(t.identity)) }
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        // The icon is the share's own "Mute Stream" (desktop): tap to silence the share's sound only.
        Box(Modifier.size(40.dp).clip(CircleShape).clickable(onClickLabel = if (muted) "Unmute stream" else "Mute stream") { muted = !muted; CallAudio.setShareMuted(t.identity, muted) }
            .semantics { role = Role.Switch; stateDescription = if (muted) "Stream muted" else "Stream on"; contentDescription = "Screen share sound" },
            contentAlignment = Alignment.Center) { ClIcon(if (muted) ClIcons.VolumeOff else ClIcons.ScreenShare, 18.dp, if (muted) Cl.Colors.flash else Cl.Colors.muted) }
        Box(Modifier.weight(1f)) { chat.cipherline.nativeapp.design.ClSlider(vol, { vol = it; CallAudio.setShareVolume(t.identity, it) }, 0f, 200f, 5f, resetValue = 100f, enabled = !muted, label = "${t.name} screen audio volume") }
        ClText("${vol.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(44.dp))
    }
}

/** Three tiles a row; the last row keeps the same tile width. */
@Composable
private fun TileGrid(count: Int, tile: @Composable androidx.compose.foundation.layout.RowScope.(Int) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (r in 0 until (count + 2) / 3) Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (c in 0 until 3) { val i = r * 3 + c; if (i < count) tile(i) else Spacer(Modifier.weight(1f)) }
        }
    }
}

@Composable
private fun androidx.compose.foundation.layout.RowScope.ActionTile(icon: ClIconData, label: String, on: Boolean = false, danger: Boolean = false, toggle: Boolean = false, onClick: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    val tint = when { danger -> Cl.Colors.flash; on -> Cl.Colors.lume; else -> Cl.Colors.text }
    Column(
        Modifier.weight(1f).heightIn(min = 64.dp).clip(shape)
            .background(if (on) Cl.Colors.lume.copy(alpha = 0.14f) else Color.White.copy(alpha = 0.05f))
            .border(1.dp, if (on) Cl.Colors.lume.copy(alpha = 0.45f) else Color.White.copy(alpha = 0.06f), shape)
            .clickable(onClick = onClick)
            .semantics(mergeDescendants = true) { role = if (toggle) Role.Switch else Role.Button; if (toggle) stateDescription = if (on) "On" else "Off" }
            .padding(horizontal = 4.dp, vertical = 8.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterVertically),
    ) {
        ClIcon(icon, 19.dp, tint)
        ClText(label, TileLabel, color = if (danger) Cl.Colors.flash else Cl.Colors.text, maxLines = 2, align = TextAlign.Center)
    }
}

/** Server-call moderation, in the same sheet (it used to be "Moderation…" → a second sheet). Same gating and calls as MemberCallSheet. */
@Composable
private fun ModerationSection(mod: CallModContext, name: String, onDone: () -> Unit, toast: (String) -> Unit) {
    val m = mod.member
    val me = remember { Core.me }
    if (m.userId == me) return
    val info = remember(mod.serverId, mod.channelId) { runCatching { Core.engine.callsChannelInfo(mod.serverId, mod.channelId) }.getOrNull() }
    if (info == null || (!info.canModerateMedia && !info.canManageMembers)) return
    val scope = rememberCoroutineScope()
    val modState = remember(mod.serverId, m.userId) { runCatching { Core.engine.voiceModerationOf(mod.serverId, m.userId) }.getOrNull() }
    LaunchedEffect(mod.serverId) { if (info.canModerateMedia) runCatching { withContext(Dispatchers.IO) { Core.engine.voiceModerationRefresh(mod.serverId) } } }
    val session = mod.callId ?: (CallManager.activeSource() as? CallManager.Source.Voice)?.takeIf { it.channelId == mod.channelId }?.sessionId
    var confirm by remember { mutableStateOf(false) }
    var moveOpen by remember { mutableStateOf(false) }
    fun run(ok: String, block: suspend () -> Unit) {
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { block() } }
                .onSuccess { toast(ok); onDone() }
                .onFailure { toast(it.message ?: "Couldn't do that") }
        }
    }
    Column {
        Box(Modifier.fillMaxWidth().padding(vertical = 4.dp).height(1.dp).background(Cl.Colors.border))
        ClText("MODERATION", SectionLabel, color = Cl.Colors.faint, modifier = Modifier.padding(top = 6.dp, bottom = 2.dp))
        if (info.canModerateMedia) {
            ModCheckRow(ClIcons.MicOff, "Server mute", m.serverMuted || (modState?.mutedUntilMs ?: 0) > 0, toast) { on -> Core.engine.serverCallMute(mod.serverId, m.userId, "audio", on, session) }
            ModCheckRow(ClIcons.HeadphonesOff, "Server deafen", m.serverDeafened || (modState?.deafenedUntilMs ?: 0) > 0, toast) { on -> Core.engine.serverCallMute(mod.serverId, m.userId, "deafen", on, session) }
            if (m.camera) ModCheckRow(ClIcons.VideoOff, "Disable video", false, toast) { on -> Core.engine.serverCallMute(mod.serverId, m.userId, "video", on, session) }
            if (m.screenShare) ModCheckRow(ClIcons.ScreenShareOff, "Disable screen share", false, toast) { on -> Core.engine.serverCallMute(mod.serverId, m.userId, "screenshare", on, session) }
        }
        if (info.canManageMembers) {
            if (mod.callId != null) ModActionRow(ClIcons.Forward, "Move to…") { moveOpen = !moveOpen }
            if (moveOpen && mod.callId != null) MoveTargets(mod.serverId, mod.callId) { dest, newIn -> run("Moved $name") { Core.engine.callMoveMember(m.userId, dest, newIn) } }
            ModActionRow(ClIcons.PhoneHangUp, "Disconnect", danger = true) { confirm = true }
        }
    }
    if (confirm) {
        val copy = remember(name) { uniffi.cl_ffi.callDisconnectCopy(name) }
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { confirm = false },
            title = { ClText(copy[0], Cl.Roles.title) },
            text = { ClText(copy[1], Cl.Roles.body, ClTone.Secondary) },
            confirmButton = { ClButton(copy[2], { confirm = false; run("Disconnected $name") { Core.engine.callDisconnectMember(m.userId, mod.callId, if (mod.callId == null) mod.channelId else null) } }, variant = ClButtonVariant.Danger) },
            dismissButton = { ClButton("Cancel", { confirm = false }, variant = ClButtonVariant.Ghost) },
            containerColor = Cl.Colors.deep, tonalElevation = 0.dp, shape = RoundedCornerShape(14.dp),
            modifier = Modifier.border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp)),
        )
    }
}

/** A moderation state as a checkbox row, toggled in place: optimistic, rolled back on a refusal. */
@Composable
private fun ModCheckRow(icon: ClIconData, label: String, checked: Boolean, toast: (String) -> Unit, apply: suspend (Boolean) -> Unit) {
    val scope = rememberCoroutineScope()
    var on by remember(checked) { mutableStateOf(checked) }
    var busy by remember { mutableStateOf(false) }
    fun toggle() {
        if (busy) return
        val prev = on; on = !on; busy = true
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { apply(on) } }.onFailure { on = prev; toast(it.message?.removePrefix("Failed: ") ?: "Couldn't do that") }
            busy = false
        }
    }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(10.dp)).clickable { toggle() }
            .semantics(mergeDescendants = true) { role = Role.Checkbox; stateDescription = if (on) "On" else "Off" }.padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ClIcon(icon, 18.dp, if (on) Cl.Colors.flash else Cl.Colors.muted)
        ClText(label, Cl.Roles.body, modifier = Modifier.weight(1f))
        chat.cipherline.nativeapp.design.ClCheckbox(on, { toggle() }, enabled = !busy)
    }
}

@Composable
private fun ModActionRow(icon: ClIconData, label: String, danger: Boolean = false, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(10.dp)).clickable(onClick = onClick).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ClIcon(icon, 18.dp, if (danger) Cl.Colors.flash else Cl.Colors.muted)
        ClText(label, Cl.Roles.body, color = if (danger) Cl.Colors.flash else null)
    }
}

/** desktop callMoveDestinations: every other running call in the server, then "New call in <Calls channel>". */
@Composable
private fun MoveTargets(serverId: String, fromCallId: String, onPick: (String?, String?) -> Unit) {
    val huddles = remember(serverId) { runCatching { Core.engine.serverLayout(serverId) }.getOrNull()?.channels.orEmpty().filter { it.kind == "huddle" } }
    Column(Modifier.padding(start = 30.dp)) {
        huddles.forEach { h ->
            Core.engine.huddleCalls(h.channelId).filter { it.callId != fromCallId }.forEach { c ->
                ModActionRow(ClIcons.Volume, "${c.name.ifBlank { h.name }} (${c.members.size})") { onPick(c.callId, null) }
            }
            ModActionRow(ClIcons.Plus, "New call in ${h.name}") { onPick(null, h.channelId) }
        }
    }
}
