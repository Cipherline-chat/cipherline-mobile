@file:OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.readableNameColor
import android.widget.Toast
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import chat.cipherline.nativeapp.calls.CallLook
import chat.cipherline.nativeapp.calls.MemberStatusGlyphs
import chat.cipherline.nativeapp.calls.SpeakingAvatar
import chat.cipherline.nativeapp.calls.callDuration
import chat.cipherline.nativeapp.calls.rememberSecondTicker
import chat.cipherline.nativeapp.design.LocalReduceMotion
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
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
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.role
import androidx.compose.foundation.layout.height
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.calls.CallManager
import chat.cipherline.nativeapp.calls.CallPermission
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.clHere
import chat.cipherline.nativeapp.design.bright
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.HuddleCallFfi
import uniffi.cl_ffi.VoiceMemberFfi

/**
 * Server calls UI (docs/handoff/srv-calls.md): Calls ("huddle") channel rows with their running
 * calls (desktop HuddleButton + HuddleCallCard), legacy voice rows with the inline roster, the
 * Calls-channel sheet (opened from a `#channel` pill or a banner), the member moderation sheet,
 * and Home's "Happening now". Every gate here is a UX mirror — the server decides.
 */
object ServerCallNav {
    /** (server id, channel id) of the Calls / voice channel whose sheet is open. */
    val sheet = MutableStateFlow<Pair<String, String>?>(null)

    /** Tap on a non-text channel anywhere (pill, banner, pin): voice joins, Calls opens the sheet. */
    fun open(serverId: String, channel: ChannelFfi) {
        if (channel.kind == "voice") CallPermission.then(false) { CallManager.joinVoice(serverId, channel.channelId, channel.name) }
        else sheet.value = serverId to channel.channelId
    }

    /** By id (a `#channel` pill): finds the channel in the cached layouts. False = not a call channel. */
    fun openById(channelId: String): Boolean {
        val hit = Core.engine.servers()?.firstNotNullOfOrNull { s -> Core.engine.serverLayout(s.serverId)?.channels?.firstOrNull { it.channelId == channelId }?.let { s.serverId to it } } ?: return false
        if (hit.second.kind == "text") return false
        open(hit.first, hit.second)
        return true
    }
}

/** One voice channel's roster + join info, read once per roster event for the whole server (not once per row as it scrolls in). */
internal data class VoiceSnap(val members: List<VoiceMemberFfi>, val info: uniffi.cl_ffi.CallsChannelInfoFfi?)
private val LocalRosterTick = androidx.compose.runtime.compositionLocalOf<Int?> { null }
private val LocalRoleColors = androidx.compose.runtime.compositionLocalOf<Map<String, Color>?> { null }
private val LocalVoiceSnaps = androidx.compose.runtime.compositionLocalOf<Map<String, VoiceSnap>?> { null }

/**
 * Channel-list perf: the roster event collector, the role colours and every voice channel's roster used to be one collector
 * + one core call PER ROW (a voice row entering the viewport read the core on the main thread, and `callsChannelInfo`
 * rebuilds the whole layout). One provider per server column now does it once per event, off the main thread.
 * Rows fall back to their own read when a provider (or an entry) is missing.
 */
@Composable
internal fun ProvideRosterSnaps(serverId: String, content: @Composable () -> Unit) {
    var tick by remember(serverId) { mutableIntStateOf(0) }
    LaunchedEffect(serverId) {
        Core.events.collect { if (it is EngineEventFfi.VoiceStateChanged || it is EngineEventFfi.CallMediaState || it is EngineEventFfi.ServersChanged) tick++ }
    }
    val raw = rememberIo(serverId, tick) { runCatching { Core.engine.memberRoleColors(serverId) }.getOrDefault(emptyMap()).mapNotNull { (k, v) -> parseHexColor(v)?.let { k to it } }.toMap() }
    val colors = remember(raw) { raw?.mapValues { (_, c) -> readableNameColor(c) ?: c } }
    var snaps by remember(serverId) { mutableStateOf<Map<String, VoiceSnap>?>(null) }
    LaunchedEffect(serverId, tick) {
        snaps = withContext(Dispatchers.IO) {
            runCatching {
                Core.engine.serverLayout(serverId)?.channels.orEmpty().filter { it.kind == "voice" }
                    .associate { it.channelId to VoiceSnap(Core.engine.voiceMembers(it.channelId), Core.engine.callsChannelInfo(serverId, it.channelId)) }
            }.getOrNull()
        } ?: snaps
    }
    androidx.compose.runtime.CompositionLocalProvider(LocalRosterTick provides tick, LocalRoleColors provides colors, LocalVoiceSnaps provides snaps, content = content)
}

/** Live roster tick: re-reads on voice / media events. */
@Composable
private fun rosterTick(): Int {
    val provided = LocalRosterTick.current
    if (provided != null) return provided
    var tick by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) {
        Core.events.collect { if (it is EngineEventFfi.VoiceStateChanged || it is EngineEventFfi.CallMediaState || it is EngineEventFfi.ServersChanged) tick++ }
    }
    return tick
}

/** User ids speaking right now in the call this device is in (LiveKit's active speakers). */
@Composable
private fun speakingIds(): Set<String> {
    val st by CallManager.state.collectAsState()
    val s = st as? CallManager.State.InCall ?: return emptySet()
    val tiles by s.room.tiles.collectAsState()
    return tiles.filter { it.speaking }.map { it.identity }.toSet()
}

private val NameStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 15.sp, lineHeight = 19.sp, fontWeight = FontWeight(700))
private val SubStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 12.5.sp, lineHeight = 16.sp, fontWeight = FontWeight(600))
private val CallNameStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 14.sp, lineHeight = 18.sp, fontWeight = FontWeight(700))
private val PersonStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 14.5.sp, lineHeight = 19.sp, fontWeight = FontWeight(600))

/** Top-role colour by user id (desktop roster names are role-coloured). */
@Composable
private fun roleColors(serverId: String, tick: Int): Map<String, Color> = LocalRoleColors.current ?: rememberIo(serverId, tick) {
    runCatching { Core.engine.memberRoleColors(serverId) }.getOrDefault(emptyMap()).mapNotNull { (k, v) -> parseHexColor(v)?.let { k to it } }.toMap()
}?.mapValues { (_, c) -> readableNameColor(c) ?: c } ?: emptyMap()   // readable on this theme (desktop readableNameColor)

/** Desktop CallEncryptionIndicator on the channel row for MY call: setting up / encrypted / someone in the clear. */
private enum class MyCallLock { None, Connecting, Encrypted, Mixed }

@Composable
private fun myCallLock(channelId: String): MyCallLock {
    val st by CallManager.state.collectAsState()
    return when (val s = st) {
        is CallManager.State.Securing -> if (s.source.let { (it as? CallManager.Source.Huddle)?.huddleId == channelId || (it as? CallManager.Source.Voice)?.channelId == channelId }) MyCallLock.Connecting else MyCallLock.None
        is CallManager.State.InCall -> {
            val mine = (s.source as? CallManager.Source.Huddle)?.huddleId == channelId || (s.source as? CallManager.Source.Voice)?.channelId == channelId
            if (!mine) MyCallLock.None else {
                val tiles by s.room.tiles.collectAsState()
                if (tiles.any { !it.isLocal && it.e2ee == chat.cipherline.nativeapp.calls.CallRoom.E2ee.Failed }) MyCallLock.Mixed else MyCallLock.Encrypted
            }
        }
        else -> MyCallLock.None
    }
}

/** This device's call (huddle call id or voice channel id), or null. */
@Composable
private fun myCall(): CallManager.Source? {
    val st by CallManager.state.collectAsState()
    return if (st is CallManager.State.InCall) CallManager.activeSource() else null
}

/**
 * A Calls channel in the channel list — desktop HuddleButton: a card with the channel icon on a
 * lume tile, the name, "N calls · M in voice", a "+" to start a call, and the running calls under
 * it (HuddleCallCard). While you are in one of its calls the row and its calls merge into one
 * lume-rimmed card (desktop "merged teal"). Touch: a tap on a busy channel shows / hides its calls
 * (never starts a second call by accident — "+" does that); on an idle one it starts a call.
 */
@Composable
fun CallsChannelRow(serverId: String, c: ChannelFfi, onLongPress: (() -> Unit)? = null) {
    val tick = rosterTick()
    val info = rememberIo(c.channelId, tick, c.permissions) { Core.engine.callsChannelInfo(serverId, c.channelId) }
    val calls = rememberIo(c.channelId, tick) { Core.engine.huddleCalls(c.channelId).sortedBy { it.spawnedAtMs ?: 0L } } ?: emptyList()
    val mineSrc = myCall() as? CallManager.Source.Huddle
    val mine = mineSrc != null && calls.any { it.callId == mineSrc.callId }
    val context = LocalContext.current
    val canJoin = info?.canJoin ?: true
    val atLimit = info?.atCallLimit ?: false
    val canSpawn = canJoin && (info?.canStart ?: true) && !atLimit
    val startBlocked = canJoin && info?.canStart == false
    val live = calls.isNotEmpty()
    val lock = myCallLock(c.channelId)
    var expanded by rememberSaveable(c.channelId) { mutableStateOf(true) }
    fun start() {
        when {
            !canJoin -> Toast.makeText(context, "You don't have permission to connect", Toast.LENGTH_SHORT).show()
            atLimit -> Toast.makeText(context, info?.limitMessage ?: "This Calls channel has reached its call limit", Toast.LENGTH_SHORT).show()
            info?.canStart == false -> Toast.makeText(context, info.startDeniedMessage, Toast.LENGTH_SHORT).show()
            else -> CallPermission.then(false) { CallManager.startHuddle(serverId, c.channelId, c.name) }
        }
    }
    val shape = RoundedCornerShape(12.dp)
    val card = when {
        mine -> Modifier.clip(shape).background(Cl.Colors.lume.copy(alpha = 0.05f)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.35f), shape)
        live -> Modifier.clip(shape).background(Cl.Colors.surface).border(1.dp, Cl.Colors.bright.copy(alpha = 0.15f), shape)
        else -> Modifier.clip(shape).background(Cl.Colors.deep).border(1.dp, Cl.Colors.bright.copy(alpha = 0.12f), shape)
    }
    // A jump from the live-calls summary briefly rings the channels that have calls.
    val flash = LocalCallsFlash.current
    val glow = remember { androidx.compose.animation.core.Animatable(0f) }
    val still = LocalReduceMotion.current
    LaunchedEffect(flash) {
        if (flash > 0 && live) {
            glow.snapTo(1f)
            if (still) { kotlinx.coroutines.delay(1200); glow.snapTo(0f) } else glow.animateTo(0f, tween(1400))
        }
    }
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp).then(card).border(2.dp, Cl.Colors.lume.copy(alpha = 0.8f * glow.value), shape).alpha(if (canJoin) 1f else 0.5f)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 56.dp)
                // dividers-roles (owner 2026-11-19): a hold opens the channel's menu (desktop right-click).
                .combinedClickable(onLongClickLabel = if (onLongPress != null) "Calls channel options" else null, onLongClick = onLongPress) { if (live) expanded = !expanded else start() }
                .semantics(mergeDescendants = true) { contentDescription = "${c.name}, Calls channel, ${info?.statusLine ?: ""}" + if (live) if (expanded) ", calls shown" else ", calls hidden" else "" }
                .padding(start = if (live) 4.dp else 12.dp, end = 6.dp, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (live) {
                val turn by animateFloatAsState(if (expanded) 0f else -90f, label = "chev")
                ClIcon(ClIcons.ChevronDown, 14.dp, Cl.Colors.faint, modifier = Modifier.graphicsLayer { rotationZ = turn })
            }
            // Icon tile: lume when idle or yours; neutral grey when it is someone else's live call.
            val neutral = live && !mine
            Box(
                Modifier.size(36.dp).background(if (neutral) Cl.Colors.bright.copy(alpha = 0.12f) else Cl.Colors.lume.copy(alpha = 0.15f), RoundedCornerShape(10.dp)),
                contentAlignment = Alignment.Center,
            ) {
                if (channelIconOf(c.iconName) != null) ClIcon(channelIconOf(c.iconName)!!, 18.dp, if (neutral) Cl.Colors.muted else Cl.Colors.lume)
                else if (c.iconEmoji != null) ClText(c.iconEmoji!!, TextStyle(fontSize = 17.sp, lineHeight = 20.sp))
                else ClIcon(ClIcons.Volume, 18.dp, if (neutral) Cl.Colors.muted else Cl.Colors.lume)
            }
            Column(Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ClText(c.name, NameStyle, color = Cl.Colors.text.copy(alpha = 0.85f), maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                    if (!canJoin) { Spacer(Modifier.width(5.dp)); ClIcon(ClIcons.Lock, 12.dp, Cl.Colors.faint) }
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ClText(info?.statusLine ?: "", SubStyle, color = Cl.Colors.faint, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                    // Only your own call may show a padlock: this device never connects without the
                    // room key, so "in it" means encrypted. Someone else's call shows nothing (desktop).
                    when (lock) {
                        MyCallLock.Encrypted -> { Spacer(Modifier.width(5.dp)); ClIcon(ClIcons.Lock, 11.dp, Cl.Colors.faint, modifier = Modifier.semantics { contentDescription = "End-to-end encrypted" }) }
                        MyCallLock.Connecting -> { Spacer(Modifier.width(5.dp)); androidx.compose.material3.CircularProgressIndicator(Modifier.size(10.dp).semantics { contentDescription = "Setting up encryption" }, color = Cl.Colors.lume, strokeWidth = 1.5.dp) }
                        MyCallLock.Mixed -> { Spacer(Modifier.width(5.dp)); ClIcon(ClIcons.ShieldAlert, 12.dp, Cl.Colors.danger, modifier = Modifier.semantics { contentDescription = "Someone's media can't be decrypted" }) }
                        MyCallLock.None -> {}
                    }
                }
            }
            // "+" (start a call), hidden while you are in a call here; disabled-looking for
            // join-only so the member sees WHY (desktop huddle-start-disabled).
            if (!mine && (canSpawn || (startBlocked && !atLimit))) {
                Box(
                    Modifier.size(48.dp).clip(RoundedCornerShape(10.dp)).clickable { start() }
                        .semantics { contentDescription = if (canSpawn) "Start a call in ${c.name}" else "Start a call (not allowed)" },
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        Modifier.size(34.dp).background(if (canSpawn) Cl.Colors.lume.copy(alpha = 0.15f) else Cl.Colors.bright.copy(alpha = 0.06f), RoundedCornerShape(9.dp)),
                        contentAlignment = Alignment.Center,
                    ) { ClIcon(ClIcons.Plus, 16.dp, if (canSpawn) Cl.Colors.lume else Cl.Colors.faint.copy(alpha = 0.6f)) }
                }
            }
        }
        androidx.compose.animation.AnimatedVisibility(
            visible = live && expanded,
            enter = if (LocalReduceMotion.current) fadeIn(tween(Cl.Timings.viewEnter.toInt())) else expandVertically(tween(Cl.Timings.viewEnter.toInt())) + fadeIn(tween(Cl.Timings.viewEnter.toInt())),
            exit = if (LocalReduceMotion.current) fadeOut(tween(Cl.Timings.plainExit.toInt())) else shrinkVertically(tween(Cl.Timings.modalExit.toInt())) + fadeOut(tween(Cl.Timings.plainExit.toInt())),
        ) {
            Column(
                Modifier.fillMaxWidth().padding(start = if (mine) 0.dp else 14.dp, end = if (mine) 0.dp else 8.dp, bottom = if (mine) 4.dp else 8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                val colors = roleColors(serverId, tick)
                calls.forEach { call -> CallCard(serverId, c, call, mineSrc?.callId == call.callId, canJoin, info?.canManageMembers == true || info?.canModerateMedia == true, tick, colors) }
            }
        }
    }
}

/** One running call under a Calls channel — desktop HuddleCallCard: live dot, name, "N in call",
 *  the duration timer and a Join pill (always shown on touch; desktop reveals it on hover), then
 *  the people in it. Yours sits borderless inside the merged card; a tap opens the call page. */
@Composable
private fun CallCard(serverId: String, huddle: ChannelFfi, call: HuddleCallFfi, mine: Boolean, canConnect: Boolean, canModerate: Boolean, tick: Int, colors: Map<String, Color>) {
    val speaking = speakingIds()
    val me = remember { Core.me }
    val context = LocalContext.current
    var modFor by remember { mutableStateOf<VoiceMemberFfi?>(null) }
    var moreOpen by remember { mutableStateOf(false) }
    modFor?.let { m -> MemberCallSheet(serverId, m, callId = call.callId, channelId = huddle.channelId, onDismiss = { modFor = null }) }
    val card = rememberIo(call.callId, tick, call.members.size) { runCatching { Core.engine.huddleCallCard(serverId, huddle.channelId, call.callId) }.getOrNull() }
    val full = card?.full == true && !mine
    val now = rememberSecondTicker()
    val name = call.name.ifBlank { huddle.name }
    fun open() {
        if (mine) CallManager.minimized.value = false
        else if (full) Toast.makeText(context, card?.fullMessage ?: "This call is full", Toast.LENGTH_SHORT).show()
        else if (canConnect) CallPermission.then(false) { CallManager.joinHuddle(serverId, huddle.channelId, call.callId, name) }
        // Can see the call but not connect (rail-banner calls round): say why instead of doing nothing (desktop HuddleButton wording).
        else Toast.makeText(context, "You don't have permission to connect", Toast.LENGTH_SHORT).show()
    }
    if (moreOpen) CallCardSheet(serverId, huddle, call, name, mine, canConnect && !full, card, onJoin = { open() }) { moreOpen = false }
    val outer = RoundedCornerShape(topStart = 8.dp, topEnd = 8.dp, bottomStart = 12.dp, bottomEnd = 12.dp)
    Column(
        Modifier.fillMaxWidth().then(if (mine || call.members.isEmpty()) Modifier else Modifier.clip(outer).background(Cl.Colors.bright.copy(alpha = 0.04f)).border(1.dp, Cl.Colors.bright.copy(alpha = 0.07f), outer)),
    ) {
        val inner = RoundedCornerShape(8.dp)
        Row(
            Modifier.fillMaxWidth().heightIn(min = 52.dp)
                .then(if (mine) Modifier else Modifier.clip(inner).background(Cl.Colors.deep).border(1.dp, Cl.Colors.bright.copy(alpha = 0.11f), inner))
                .combinedClickable(onClick = { open() }, onLongClick = { moreOpen = true }, onLongClickLabel = "Call options")
                .semantics(mergeDescendants = true) { contentDescription = "$name, ${card?.countLine ?: "${call.members.size} in call"}" + (card?.endsNote?.let { ", $it" } ?: "") + if (mine) ", your call, open" else if (!canConnect) ", you don't have permission to connect" else if (full) ", full" else ", join" }
                .padding(start = 12.dp, end = 0.dp, top = 7.dp, bottom = 7.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (!mine) Box(Modifier.size(7.dp).background(Cl.Colors.speakingRing.copy(alpha = 0.6f), CircleShape))
            Column(Modifier.weight(1f)) {
                ClText(name, CallNameStyle, color = if (mine) Cl.Colors.lume else Cl.Colors.bright.copy(alpha = 0.8f), maxLines = 1)
                ClText(card?.countLine ?: ("${call.members.size} in call" + if (call.spawnerUserId == me) " · you started this" else ""), SubStyle, color = Cl.Colors.faint, maxLines = 1)
                card?.endsNote?.let { note ->
                    // Desktop: a quiet, always-visible line so the call ending is never a surprise.
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.size(4.dp).background(Cl.Colors.flash.copy(alpha = 0.7f), CircleShape)); Spacer(Modifier.width(5.dp))
                        ClText(note, SubStyle, color = Cl.Colors.faint, maxLines = 2)
                    }
                }
            }
            call.spawnedAtMs?.let { ClText(callDuration(it, now), CallLook.timer, color = Cl.Colors.faint) }
            if (!mine && canConnect) {
                Box(Modifier.background(if (full) Cl.Colors.bright.copy(alpha = 0.06f) else Cl.Colors.lume.copy(alpha = 0.15f), RoundedCornerShape(6.dp)).padding(horizontal = 8.dp, vertical = 4.dp)) {
                    ClText(if (full) "FULL" else "JOIN", CallLook.joinPill, color = if (full) Cl.Colors.faint else Cl.Colors.lume)
                }
            } else if (!mine) ClIcon(ClIcons.Lock, 13.dp, Cl.Colors.faint)
            // Desktop's "More" dot → the call's options sheet (rename / copy id / end).
            Box(
                Modifier.size(40.dp, 48.dp).clip(RoundedCornerShape(8.dp)).clickable { moreOpen = true }.semantics { contentDescription = "More options for $name" },
                contentAlignment = Alignment.Center,
            ) { ClIcon(ClIcons.MoreVertical, 16.dp, Cl.Colors.faint) }
        }
        // Big calls: the channel list shows the first few (speakers first) and a "Show all N" row,
        // so a 25-person call does not push every other channel off the screen.
        var all by rememberSaveable(call.callId) { mutableStateOf(false) }
        val ordered = call.members.sortedByDescending { it.userId in speaking }
        // 3+ live calls in the server (LocalCompactCalls): each call is an avatar stack + count until tapped open.
        var peopleOpen by rememberSaveable(call.callId) { mutableStateOf(false) }
        if (LocalCompactCalls.current && !mine && !peopleOpen && ordered.isNotEmpty()) {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(onClickLabel = "Show people") { peopleOpen = true }
                    .semantics(mergeDescendants = true) { contentDescription = "${ordered.size} in this call: " + ordered.take(4).joinToString { it.name ?: "Someone" } + ". Double tap to list everyone" }
                    .padding(horizontal = 12.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                AvatarStack(ordered.map { it.userId to (it.name ?: "Someone") }, 24.dp)
                ClText(peopleCount(ordered.size), SubStyle, color = Cl.Colors.muted, maxLines = 1, modifier = Modifier.weight(1f))
                ClIcon(ClIcons.ChevronDown, 14.dp, Cl.Colors.faint)
            }
            return@Column
        }
        val cap = 6
        (if (all || ordered.size <= cap + 1) ordered else ordered.take(cap)).forEach { m -> MemberRow(m, m.userId in speaking, isMe = m.userId == me, onLongPress = if (canModerate || m.userId != me) ({ modFor = m }) else null, nameColor = colors[m.userId]) }
        if (ordered.size > cap + 1) Row(
            Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable { all = !all }.padding(horizontal = 14.dp, vertical = 8.dp)
                .semantics(mergeDescendants = true) { contentDescription = if (all) "Show fewer people" else "Show all ${ordered.size} people in this call" },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ClIcon(if (all) ClIcons.ChevronUp else ClIcons.ChevronDown, 14.dp, Cl.Colors.faint)
            ClText(if (all) "Show fewer" else "Show all ${ordered.size}", SubStyle, color = Cl.Colors.muted)
        }
    }
}

/** A person in a call (desktop huddle / voice roster row): 32 dp avatar in the speaking ring,
 *  the name (+ " (you)"), and the status glyphs. Tap = profile, long-press = the call menu. */
@Composable
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
fun MemberRow(m: VoiceMemberFfi, speaking: Boolean, onLongPress: (() -> Unit)?, isMe: Boolean = false, nameColor: Color? = null) {
    val name = m.name ?: "Someone"
    val desc = buildString {
        append(name); if (isMe) append(" (you)")
        if (speaking) append(", speaking")
        if (m.serverMuted) append(", server muted") else if (m.muted) append(", muted")
        if (m.serverDeafened) append(", server deafened") else if (m.deafened) append(", deafened")
        if (m.camera) append(", camera on")
        if (m.screenShare) append(", sharing screen")
    }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp)
            .combinedClickable(onClick = { ProfileNav.open(m.userId) }, onLongClick = onLongPress)
            .semantics(mergeDescendants = true) { contentDescription = desc }.padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        SpeakingAvatar(m.userId, name, 32.dp, speaking, dimmed = m.deafened || m.serverDeafened)
        ClText(name + if (isMe) " (you)" else "", PersonStyle, color = nameColor ?: Cl.Colors.bright.copy(alpha = 0.8f), maxLines = 1, modifier = Modifier.weight(1f))
        MemberStatusGlyphs(m)
    }
}

/** A legacy voice channel — desktop "Voice Channels" card: green wash while live (stronger when it
 *  is yours), "● Live" / the head count / "Join" on the right, the people listed under it. */
@Composable
fun VoiceChannelRow(serverId: String, c: ChannelFfi, onLongPress: (() -> Unit)? = null) {
    val tick = rosterTick()
    val snap = LocalVoiceSnaps.current?.get(c.channelId)
    val members = snap?.members ?: remember(tick, c.channelId) { Core.engine.voiceMembers(c.channelId) }
    val info = if (snap != null) snap.info else remember(tick, c.channelId, c.permissions) { Core.engine.callsChannelInfo(serverId, c.channelId) }
    val speaking = speakingIds()
    val me = remember { Core.me }
    val canJoin = info?.canJoin ?: true
    val mine = (myCall() as? CallManager.Source.Voice)?.channelId == c.channelId
    val active = members.isNotEmpty()
    var modFor by remember { mutableStateOf<VoiceMemberFfi?>(null) }
    modFor?.let { m -> MemberCallSheet(serverId, m, callId = null, channelId = c.channelId, onDismiss = { modFor = null }) }
    val context = LocalContext.current
    val green = Cl.Colors.ok
    val shape = RoundedCornerShape(12.dp)
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp).clip(shape)
            .background(if (mine) green.copy(alpha = 0.08f) else if (active) green.copy(alpha = 0.04f) else Color.Transparent),
    ) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 52.dp).alpha(if (canJoin) 1f else 0.4f)
                .combinedClickable(onLongClickLabel = if (onLongPress != null) "Voice channel options" else null, onLongClick = onLongPress) {
                    when {
                        mine -> CallManager.minimized.value = false
                        !canJoin -> Toast.makeText(context, "You don't have permission to connect", Toast.LENGTH_SHORT).show()
                        else -> CallPermission.then(false) { CallManager.joinVoice(serverId, c.channelId, c.name) }
                    }
                }
                .semantics(mergeDescendants = true) { contentDescription = "${c.name}, voice channel" + (if (active) ", ${members.size} in voice" else "") + if (mine) ", you are connected" else "" }
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Box(Modifier.width(24.dp), contentAlignment = Alignment.Center) {
                if (c.iconEmoji != null) ClText(c.iconEmoji!!, TextStyle(fontSize = 17.sp, lineHeight = 20.sp))
                else ClIcon(ClIcons.Volume, 18.dp, if (mine) green else if (active) green.copy(alpha = 0.7f) else Cl.Colors.faint)
            }
            ClText(c.name, NameStyle, color = if (mine) green else if (active) green.copy(alpha = 0.85f) else Cl.Colors.muted, maxLines = 1, modifier = Modifier.weight(1f))
            when {
                mine -> ClText("● Live", SubStyle.copy(fontWeight = FontWeight(800)), color = green)
                active -> ClText("${members.size}", SubStyle, color = green.copy(alpha = 0.6f))
                canJoin -> ClText("Join", SubStyle, color = Cl.Colors.faint)
                else -> ClIcon(ClIcons.Lock, 12.dp, Cl.Colors.faint)
            }
        }
        val colors = roleColors(serverId, tick)
        members.forEach { m -> MemberRow(m, m.userId in speaking, isMe = m.userId == me, onLongPress = { modFor = m }, nameColor = colors[m.userId]) }
    }
}

/** Drawn by the call overlay: the sheet of a Calls channel (from a pill, a banner, a busy row). */
@Composable
fun CallsChannelSheetHost() {
    val open by ServerCallNav.sheet.collectAsState()
    // usability2 #4: closing (from anywhere: a Join, the nav) slides the sheet away with its last channel.
    chat.cipherline.nativeapp.design.ClSheetFor(open, onDismiss = { ServerCallNav.sheet.value = null }) { o, _ ->
    val (sid, cid) = o
    val ch = remember(sid, cid) { Core.engine.serverLayout(sid)?.channels?.firstOrNull { it.channelId == cid } }
    if (ch == null) { LaunchedEffect(Unit) { ServerCallNav.sheet.value = null }; return@ClSheetFor }
    LaunchedEffect(cid) { runCatching { Core.engine.huddleRefresh(cid) } }
    run {
        Column(Modifier.fillMaxWidth().heightIn(max = 560.dp).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 16.dp)) {
            val server = remember(sid) { Core.engine.servers()?.firstOrNull { it.serverId == sid }?.name ?: "" }
            ClText(server.uppercase(), Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 20.dp))
            if (ch.kind == "huddle") CallsChannelRow(sid, ch) else VoiceChannelRow(sid, ch)
        }
    }
    }
}

/** Long-press on someone in a call: the moderator menu (desktop ParticipantCard context menu),
 *  gated by MANAGE_CALL_MEMBERS / MODERATE_CALL_MEDIA. The server refuses anything not allowed. */
@Composable
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
fun MemberCallSheet(serverId: String, m: VoiceMemberFfi, callId: String?, channelId: String, onDismiss: () -> Unit) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val info = remember(serverId, channelId) { Core.engine.callsChannelInfo(serverId, channelId) }
    val me = remember { Core.me }
    val name = m.name ?: "Someone"
    var confirm by remember { mutableStateOf(false) }
    var moveOpen by remember { mutableStateOf(false) }
    val mod = remember(serverId, m.userId) { Core.engine.voiceModerationOf(serverId, m.userId) }
    LaunchedEffect(serverId) { if (info?.canModerateMedia == true) runCatching { Core.engine.voiceModerationRefresh(serverId) } }
    fun run(ok: String, block: suspend () -> Unit) {
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { block() } }
                .onSuccess { Toast.makeText(context, ok, Toast.LENGTH_SHORT).show(); onDismiss() }
                .onFailure { Toast.makeText(context, it.message ?: "Couldn't do that", Toast.LENGTH_LONG).show() }
        }
    }
    if (confirm) {
        val copy = remember(name) { uniffi.cl_ffi.callDisconnectCopy(name) }
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { confirm = false },
            title = { ClText(copy[0], Cl.Roles.title) },
            text = { ClText(copy[1], Cl.Roles.body, ClTone.Secondary) },
            confirmButton = { ClButton(copy[2], { confirm = false; run("Disconnected $name") { Core.engine.callDisconnectMember(m.userId, callId, if (callId == null) channelId else null) } }, variant = ClButtonVariant.Danger) },
            dismissButton = { ClButton("Cancel", { confirm = false }, variant = ClButtonVariant.Ghost) },
            containerColor = clK.tokens.colorsDeep,   // member-card lane: the one popup surface (was the brighter raise)
        )
    }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 12.dp)) {
            Row(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                ClAvatar(m.userId, name, size = 36.dp)
                Column {
                    ClText(name, Cl.Roles.rowTitle)
                    val now = System.currentTimeMillis()
                    val line = listOfNotNull(
                        mod?.takeIf { it.mutedUntilMs > 0 }?.let { uniffi.cl_ffi.describeVoiceModeration(false, it.mutedUntilMs, now) } ?: if (m.serverMuted) "Server muted" else null,
                        mod?.takeIf { it.deafenedUntilMs > 0 }?.let { uniffi.cl_ffi.describeVoiceModeration(true, it.deafenedUntilMs, now) } ?: if (m.serverDeafened) "Server deafened" else null,
                    ).joinToString(" · ")
                    if (line.isNotEmpty()) ClText(line, Cl.Roles.caption, color = clK.tokens.colorsFlash)
                }
            }
            SheetItem(ClIcons.You, "Profile") { onDismiss(); ProfileNav.open(m.userId) }
            // ui-3 #12: the same role list as the member card (MANAGE_ROLES; the server enforces the hierarchy).
            if (MemberCardNav.canManageRoles(serverId)) SheetItem(ClIcons.Shield, "Roles") { onDismiss(); MemberCardNav.roles(serverId, m.userId) }
            if (m.userId != me && info?.canModerateMedia == true) {
                // member-card lane: on/off moderation states are CHECKBOX rows (desktop's checked menu items), toggled in
                // place with an optimistic tick and a rollback if the server refuses; timed / destructive actions stay actions.
                Box(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp).height(1.dp).background(clK.tokens.colorsBorder))
                val now = System.currentTimeMillis()
                ModCheck(ClIcons.MicOff, "Server Mute", m.serverMuted || (mod?.mutedUntilMs ?: 0) > 0) { on -> Core.engine.serverCallMute(serverId, m.userId, "audio", on, callId ?: activeSession(channelId)) }
                ModCheck(ClIcons.HeadphonesOff, "Server Deafen", m.serverDeafened || (mod?.deafenedUntilMs ?: 0) > 0) { on -> Core.engine.serverCallMute(serverId, m.userId, "deafen", on, callId ?: activeSession(channelId)) }
                // Video / screen: this phone only knows they were turned off when it did it (desktop reads LiveKit metadata).
                if (m.camera) ModCheck(ClIcons.VideoOff, "Disable Video", false) { on -> Core.engine.serverCallMute(serverId, m.userId, "video", on, callId ?: activeSession(channelId)) }
                if (m.screenShare) ModCheck(ClIcons.ScreenShareOff, "Disable Screen Share", false) { on -> Core.engine.serverCallMute(serverId, m.userId, "screenshare", on, callId ?: activeSession(channelId)) }
            }
            if (m.userId != me && info?.canManageMembers == true) {
                if (callId != null) SheetItem(ClIcons.Forward, "Move to…") { moveOpen = !moveOpen }
                if (moveOpen && callId != null) MoveDestinations(serverId, callId) { dest, newIn ->
                    run("Moved $name") { Core.engine.callMoveMember(m.userId, dest, newIn) }
                }
                SheetItem(ClIcons.PhoneHangUp, "Disconnect", danger = true) { confirm = true }
            }
        }
    }
}

/** A voice channel's LiveKit room is its session id — known when this device is in it. */
private fun activeSession(channelId: String): String? =
    (CallManager.activeSource() as? CallManager.Source.Voice)?.takeIf { it.channelId == channelId }?.sessionId

/** desktop callMoveDestinations: every other running call in the server, then "New call in <Calls channel>". */
@Composable
private fun MoveDestinations(serverId: String, fromCallId: String, onPick: (String?, String?) -> Unit) {
    val layout = remember(serverId) { Core.engine.serverLayout(serverId) }
    val huddles = layout?.channels.orEmpty().filter { it.kind == "huddle" }
    Column(Modifier.padding(start = 40.dp)) {
        huddles.forEach { h ->
            Core.engine.huddleCalls(h.channelId).filter { it.callId != fromCallId }.forEach { c ->
                SheetItem(ClIcons.Volume, "${c.name.ifBlank { h.name }} (${c.members.size})") { onPick(c.callId, null) }
            }
            SheetItem(ClIcons.Plus, "New call in ${h.name}") { onPick(null, h.channelId) }
        }
    }
}

/** A moderation state as a checkbox row (label + box), 48 dp, toggled in place: optimistic, rolled back on a refusal. */
@Composable
private fun ModCheck(icon: chat.cipherline.nativeapp.design.ClIconData, label: String, checked: Boolean, apply: suspend (Boolean) -> Unit) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var on by remember(checked) { mutableStateOf(checked) }
    var busy by remember { mutableStateOf(false) }
    fun toggle() {
        if (busy) return
        val prev = on; on = !on; busy = true
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { apply(on) } }
                .onFailure { on = prev; Toast.makeText(context, it.message?.removePrefix("Failed: ") ?: "Couldn't do that", Toast.LENGTH_LONG).show() }
            busy = false
        }
    }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).semantics(mergeDescendants = true) { this.role = androidx.compose.ui.semantics.Role.Checkbox; stateDescription = if (on) "On" else "Off" }
            .clickable { toggle() }.padding(horizontal = 20.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        ClIcon(icon, 18.dp, if (on) clK.tokens.colorsFlash else clK.tokens.colorsMuted)
        ClText(label, Cl.Roles.body, modifier = Modifier.weight(1f))
        chat.cipherline.nativeapp.design.ClCheckbox(on, { toggle() }, enabled = !busy)
    }
}

@Composable
private fun SheetItem(icon: chat.cipherline.nativeapp.design.ClIconData, label: String, danger: Boolean = false, onClick: () -> Unit) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 20.dp, vertical = 13.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        ClIcon(icon, 18.dp, if (danger) clK.tokens.colorsFlash else clK.tokens.colorsMuted)
        ClText(label, Cl.Roles.body, color = if (danger) clK.tokens.colorsFlash else null)
    }
}

/** "Happening now" at the top of the channel list: live calls in the OPEN server only (see [scopeHappeningNow]). */
@Composable
fun HappeningNow(onOpenServer: (String) -> Unit, openServerId: String, summarised: Boolean = false) {
    val tick = rosterTick()
    val context = LocalContext.current
    var all by remember { androidx.compose.runtime.mutableStateOf(emptyList<uniffi.cl_ffi.HappeningNowFfi>()) }
    // Calls this member can SEE but not CONNECT to (CallsChannelInfo.canJoin — the existing UX mirror;
    // the server still decides): their row shows a lock instead of Join, and a tap says why.
    var locked by remember { androidx.compose.runtime.mutableStateOf(emptySet<String>()) }
    LaunchedEffect(tick) {
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
            all = runCatching { Core.engine.happeningNow() }.getOrDefault(emptyList())
            locked = all.filter { runCatching { Core.engine.callsChannelInfo(it.serverId, it.channelId)?.canJoin == false }.getOrDefault(false) }.map { it.channelId }.toSet()
        }
    }
    // Only the open server's calls (3+ of them are summed up in CallsSummaryRow instead of listed here).
    val rows = scopeHappeningNow(all, openServerId, summarised) { it.serverId }
    if (rows.isEmpty()) return
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        ClText("HAPPENING NOW", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 4.dp))
        rows.forEach { r ->
            val shape = RoundedCornerShape(12.dp)
            Row(
                Modifier.fillMaxWidth().clip(shape).background(Cl.Colors.surface).clickable { onOpenServer(r.serverId) }.padding(10.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Box(Modifier.size(8.dp).background(Cl.Colors.ok, CircleShape))
                Column(Modifier.weight(1f)) {
                    ClText(r.title, Cl.Roles.rowTitle, maxLines = 1)
                    ClText("${r.serverName} · ${r.members.size} in call", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                }
                Row(horizontalArrangement = Arrangement.spacedBy((-6).dp)) {
                    r.members.take(3).forEach { m -> ClAvatar(m.userId, m.name ?: "Someone", size = 22.dp) }
                }
                val noConnect = !r.mine && r.channelId in locked
                if (noConnect) Box(
                    Modifier.size(48.dp).clip(RoundedCornerShape(10.dp)).clickable { Toast.makeText(context, "You don't have permission to connect", Toast.LENGTH_SHORT).show() }
                        .semantics { contentDescription = "You don't have permission to connect" },
                    contentAlignment = Alignment.Center,
                ) { ClIcon(ClIcons.Lock, 16.dp, Cl.Colors.faint) }
                else ClButton(
                    if (r.mine) "Return" else "Join",
                    {
                        if (r.mine) CallManager.minimized.value = false
                        else CallPermission.then(false) {
                            val cid = r.callId
                            if (r.kind == "huddle" && cid != null) CallManager.joinHuddle(r.serverId, r.channelId, cid, r.title)
                            else CallManager.joinVoice(r.serverId, r.channelId, r.channelName)
                        }
                    },
                    variant = if (r.mine) ClButtonVariant.Ghost else ClButtonVariant.Primary, size = ClButtonSize.Sm,
                )
            }
        }
    }
}

/** Servers with someone in a call (the rail badge). */
@Composable
fun liveCallServers(): Set<String> {
    val tick = rosterTick()
    val live = remember { androidx.compose.runtime.mutableStateOf(emptySet<String>()) }
    // Off the UI thread: the call here waits for the store lock (the rail asked on every call event).
    androidx.compose.runtime.LaunchedEffect(tick) { live.value = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.serverCallPresence().map { it.serverId }.toSet() }.getOrDefault(emptySet()) } }
    return live.value
}

/**
 * A running call's options — desktop HuddleCallCard context / "More" menu as a sheet: Join or
 * Leave, Rename (starter when the channel allows it, or MANAGE_CHANNELS; desktop RenameCallDialog),
 * Copy Call ID, and End call for everyone (the starter or MANAGE_CHANNELS — the server's
 * `destroyCall` rule; destructive, so it confirms).
 */
@Composable
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
private fun CallCardSheet(
    serverId: String,
    huddle: ChannelFfi,
    call: HuddleCallFfi,
    name: String,
    mine: Boolean,
    canJoin: Boolean,
    card: uniffi.cl_ffi.HuddleCallCardFfi?,
    onJoin: () -> Unit,
    onDismiss: () -> Unit,
) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var renaming by remember { mutableStateOf(false) }
    var ending by remember { mutableStateOf(false) }
    fun run(ok: String?, block: suspend () -> Unit) {
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { block() } }
                .onSuccess { ok?.let { Toast.makeText(context, it, Toast.LENGTH_SHORT).show() }; runCatching { Core.engine.huddleRefresh(huddle.channelId) }; onDismiss() }
                .onFailure { Toast.makeText(context, it.message ?: "Couldn't do that", Toast.LENGTH_LONG).show() }
        }
    }
    if (renaming) {
        var draft by remember { mutableStateOf(call.name) }
        val trimmed = draft.trim()
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { renaming = false },
            title = { ClText("Rename call", Cl.Roles.title) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClText("Everyone in the call sees the new name.", Cl.Roles.body, ClTone.Secondary)
                    chat.cipherline.nativeapp.design.ClInput(
                        draft, { if (it.codePointCount(0, it.length) <= 60) draft = it },
                        label = "Call name", placeholder = "Call name", note = "${trimmed.length}/60",
                    )
                }
            },
            confirmButton = { ClButton("Rename", { renaming = false; run("Call renamed") { Core.engine.huddleRename(call.callId, trimmed) } }, enabled = trimmed.isNotEmpty() && trimmed != call.name) },
            dismissButton = { ClButton("Cancel", { renaming = false }, variant = ClButtonVariant.Ghost) },
            containerColor = clK.tokens.colorsDeep,   // member-card lane: the one popup surface (was the brighter raise)
        )
    }
    if (ending) {
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { ending = false },
            title = { ClText("End call for everyone?", Cl.Roles.title) },
            text = { ClText("Everyone in $name will be disconnected.", Cl.Roles.body, ClTone.Secondary) },
            confirmButton = { ClButton("End Call", { ending = false; run("Call ended") { Core.engine.huddleEnd(call.callId); withContext(Dispatchers.Main) { CallManager.endedForEveryone(call.callId, byMe = true) } } }, variant = ClButtonVariant.Danger) }, // calls-3: the ender leaves too
            dismissButton = { ClButton("Cancel", { ending = false }, variant = ClButtonVariant.Ghost) },
            containerColor = clK.tokens.colorsDeep,   // member-card lane: the one popup surface (was the brighter raise)
        )
    }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(bottom = 12.dp)) {
            Column(Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) {
                ClText(name, Cl.Roles.rowTitle, maxLines = 1)
                ClText("${huddle.name} · ${card?.countLine ?: "${call.members.size} in call"}", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
            }
            if (mine) SheetItem(ClIcons.SignOut, "Leave call") { onDismiss(); CallManager.leave() }
            else if (canJoin) SheetItem(ClIcons.PhoneCall, "Join call") { onDismiss(); onJoin() }
            if (card?.canRename == true) SheetItem(ClIcons.Edit, "Rename") { renaming = true }
            SheetItem(ClIcons.Link, "Copy Call ID") {
                val cm = context.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
                cm.setPrimaryClip(android.content.ClipData.newPlainText("Call ID", call.callId))
                if (android.os.Build.VERSION.SDK_INT < 33) Toast.makeText(context, "Call ID copied", Toast.LENGTH_SHORT).show()
                onDismiss()
            }
            if (card?.canEnd == true) SheetItem(ClIcons.PhoneHangUp, "End call for everyone", danger = true) { ending = true }
        }
    }
}


// ── Live-calls summary (rail-banner lane, owner 2026-11-16) ─────────────────────────────────────
// "if there's more than 2 calls active, instead of showing a huge list of people in calls just have
// something at the top that shows like some members' icons saying like '5 users in calls' and you can
// tap it to jump down". Everything here is presentation over data the server ALREADY filtered: a
// channel this member cannot VIEW is not in the tree, and its calls never reach this device — so
// there is deliberately NO client-side permission check deciding visibility (desktop
// utils/serverCallPresence.ts makes the same point). Join gating (view but not connect, full) is the
// existing per-call UX mirror in CallCard.

/** Bumped by the summary's jump: the live Calls cards ring briefly. */
val LocalCallsFlash = androidx.compose.runtime.compositionLocalOf { 0 }

/** 3+ live calls in the open server: call cards show an avatar stack instead of the roster. */
val LocalCompactCalls = androidx.compose.runtime.staticCompositionLocalOf { false }

/** Live calls in the open server: how many, and who (deduplicated, call order). */
data class ServerCallStats(val calls: Int, val people: List<Pair<String, String>>)

/** Threshold: the owner's "more than 2 calls active". */
const val CALLS_SUMMARY_MIN = 3

/** Over the server's visible call channels (the tree's Calls block), live with voice-state events. */
@Composable
fun rememberServerCallStats(channels: List<ChannelFfi>): ServerCallStats {
    val tick = rosterTick()
    val ids = channels.map { it.channelId to it.kind }
    return rememberIo(ids, tick) {
        var calls = 0
        val people = LinkedHashMap<String, String>()
        for ((id, kind) in ids) {
            if (kind == "voice") {
                val m = runCatching { Core.engine.voiceMembers(id) }.getOrDefault(emptyList())
                if (m.isNotEmpty()) { calls++; m.forEach { people.putIfAbsent(it.userId, it.name ?: "Someone") } }
            } else runCatching { Core.engine.huddleCalls(id) }.getOrDefault(emptyList()).forEach { c ->
                if (c.members.isNotEmpty()) { calls++; c.members.forEach { people.putIfAbsent(it.userId, it.name ?: "Someone") } }
            }
        }
        ServerCallStats(calls, people.map { it.key to it.value })
    } ?: ServerCallStats(0, emptyList())
}

internal fun peopleCount(n: Int) = if (n == 1) "1 person" else "$n people"

/** "5 in calls · 3 calls" (grammar for one of each). */
internal fun callsSummaryLine(s: ServerCallStats) =
    "${s.people.size} in ${if (s.calls == 1) "a call" else "calls"} · ${if (s.calls == 1) "1 call" else "${s.calls} calls"}"

/** Up to 4 overlapping avatars, then "+N". */
@Composable
fun AvatarStack(people: List<Pair<String, String>>, size: androidx.compose.ui.unit.Dp, max: Int = 4, showRest: Boolean = true) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    Row(verticalAlignment = Alignment.CenterVertically) {
        Row(horizontalArrangement = Arrangement.spacedBy(-(size / 3))) {
            people.take(max).forEach { (id, name) ->
                Box(Modifier.size(size + 4.dp).background(clK.tokens.colorsAbyss, CircleShape), contentAlignment = Alignment.Center) { chat.cipherline.nativeapp.design.ClAvatar(id, name, size) }
            }
        }
        if (showRest && people.size > max) { Spacer(Modifier.width(4.dp)); ClText("+${people.size - max}", SubStyle, color = clK.tokens.colorsMuted) }
    }
}

/**
 * The one compact row at the top of the channel list when [CALLS_SUMMARY_MIN]+ calls are live: a live
 * dot, the avatar stack, "5 in calls · 3 calls"; a tap jumps to the Calls block. 48 dp+, one TalkBack node.
 */
@Composable
fun CallsSummaryRow(stats: ServerCallStats, onJump: () -> Unit) {
    val label = "${peopleCount(stats.people.size)} in ${if (stats.calls == 1) "1 call" else "${stats.calls} calls"}. Double tap to jump to calls"
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp).heightIn(min = 48.dp)
            .clip(RoundedCornerShape(12.dp)).background(Cl.Colors.ok.copy(alpha = 0.06f)).border(1.dp, Cl.Colors.ok.copy(alpha = 0.22f), RoundedCornerShape(12.dp))
            .clickable(onClickLabel = "Jump to calls", onClick = onJump)
            .semantics(mergeDescendants = true) { contentDescription = label }
            .padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        // ONE line always (owner round 3: "6 in calls · 6 calls" wrapped): the people count is the line;
        // the call count is a small chip, dropped when it adds nothing (one call each). Ellipsis last.
        Box(Modifier.size(8.dp).background(Cl.Colors.speakingRing, CircleShape))
        // Large text: one avatar fewer, so "12 in calls" + its chip still fit on the line.
        val big = androidx.compose.ui.platform.LocalDensity.current.fontScale > 1.15f
        AvatarStack(stats.people, 22.dp, max = if (big) 2 else 3, showRest = false)
        // The text + chip share the remaining width; the text gives way (ellipsis) only if even that is too narrow.
        Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("${stats.people.size} in calls", NameStyle.copy(fontSize = 14.sp), color = Cl.Colors.text.copy(alpha = 0.85f), maxLines = 1, modifier = Modifier.weight(1f, fill = false))
            if (stats.calls != stats.people.size) Box(Modifier.background(Cl.Colors.bright.copy(alpha = 0.08f), RoundedCornerShape(99.dp)).padding(horizontal = 7.dp, vertical = 2.dp)) {
                ClText(if (stats.calls == 1) "1 call" else "${stats.calls} calls", SubStyle.copy(fontSize = 11.5.sp), color = Cl.Colors.muted, maxLines = 1)
            }
        }
        ClIcon(ClIcons.ChevronDown, 14.dp, Cl.Colors.muted)
    }
}

/**
 * calls-ux-2 (owner L11): the server call's own options (rename, end for everyone, members, invite…) from inside the call — one
 * "Call options…" entry in the call's ⋮ instead of extra buttons on the call screen. The same sheet the server pane's ⋮ opens.
 */
@Composable
fun InCallServerCallSheet(serverId: String, huddleId: String, callId: String, onDismiss: () -> Unit) {
    val found = rememberIo(serverId, huddleId, callId) {
        val huddle = Core.engine.serverLayout(serverId)?.channels?.firstOrNull { it.channelId == huddleId } ?: return@rememberIo null
        val call = Core.engine.huddleCalls(huddleId).firstOrNull { it.callId == callId } ?: return@rememberIo null
        val card = runCatching { Core.engine.huddleCallCard(serverId, huddleId, callId) }.getOrNull()
        Triple(huddle, call, card)
    }
    if (found == null) return
    val (huddle, call, card) = found
    CallCardSheet(serverId, huddle, call, call.name.ifBlank { huddle.name }, mine = true, canJoin = false, card = card, onJoin = {}, onDismiss = onDismiss)
}
