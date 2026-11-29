package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.ui.rememberIo
import android.Manifest
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.runtime.Composable
import androidx.compose.animation.core.tween
import androidx.compose.animation.togetherWith
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIconButtonVariant
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.flow.MutableStateFlow

/** Room the minimised call card takes under the status bar (the app's pages start below it). */
val IN_CALL_BAR_HEIGHT = 68.dp

/** A call action waiting on the mic (and, for video, camera) permission. */
object CallPermission {
    val pending = MutableStateFlow<Pair<Boolean, () -> Unit>?>(null)
    /** Runs [action] once RECORD_AUDIO (+ CAMERA when [video]) is granted. */
    fun then(video: Boolean, action: () -> Unit) { pending.value = video to action }
    /** In a call: turning the camera on asks for CAMERA first (it used to fail silently). */
    fun camera(action: () -> Unit) = then(true, action)
}

/** Drawn over the whole app: incoming ring, "Securing call…", and the call page. */
@Composable
fun CallOverlay() {
    val context = LocalContext.current
    val state by CallManager.state.collectAsState()
    val notice by CallManager.notice.collectAsState()
    val pending by CallPermission.pending.collectAsState()
    // Ask once, in context, only for what is missing (mic; + camera for video). No Bluetooth
    // prompt chained onto a call start. Denied → say why; permanently denied → Settings shortcut.
    // The request is consumed before the system dialog shows, so nothing ever re-prompts by itself.
    var denied by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<String?>(null) }
    var inFlight by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<Pair<Boolean, () -> Unit>?>(null) }
    val activity = androidx.compose.runtime.remember(context) { context.findActivity() }
    fun has(p: String) = androidx.core.content.ContextCompat.checkSelfPermission(context, p) == android.content.pm.PackageManager.PERMISSION_GRANTED
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { granted ->
        val p = inFlight; inFlight = null
        val mic = has(Manifest.permission.RECORD_AUDIO)
        if (mic) {
            if (p?.first == true && !has(Manifest.permission.CAMERA)) Toast.makeText(context, "Camera access is off — your camera stays off. You can allow it in Settings.", Toast.LENGTH_LONG).show()
            p?.second?.invoke()
        } else {
            val forever = activity != null && granted.containsKey(Manifest.permission.RECORD_AUDIO) &&
                !androidx.core.app.ActivityCompat.shouldShowRequestPermissionRationale(activity, Manifest.permission.RECORD_AUDIO)
            denied = if (forever) "settings" else "explain"
        }
    }
    LaunchedEffect(pending) {
        val p = pending ?: return@LaunchedEffect
        CallPermission.pending.value = null
        val missing = buildList {
            if (!has(Manifest.permission.RECORD_AUDIO)) add(Manifest.permission.RECORD_AUDIO)
            if (p.first && !has(Manifest.permission.CAMERA)) add(Manifest.permission.CAMERA)
        }
        if (missing.isEmpty()) { p.second(); return@LaunchedEffect }
        if (inFlight != null) return@LaunchedEffect // a dialog is already up: never stack another
        inFlight = p
        ask.launch(missing.toTypedArray())
    }
    // M-2: no dialog of this overlay opens above the Screen Lock (it comes back, with the same state, once unlocked).
    val lockUp = chat.cipherline.nativeapp.ui.ScreenLock.isLocked()
    denied?.takeIf { !lockUp }?.let { kind ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { denied = null },
            title = { ClText("Microphone access is off", Cl.Roles.title) },
            text = {
                ClText(
                    if (kind == "settings") "Calls need the microphone. Turn it on for Cipherline in Settings → Permissions → Microphone, then try again."
                    else "Calls need the microphone so others can hear you. Cipherline only uses it while you're in a call.",
                    Cl.Roles.body, ClTone.Secondary,
                )
            },
            confirmButton = {
                if (kind == "settings") ClButton("Open Settings", {
                    denied = null
                    context.startActivity(android.content.Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.fromParts("package", context.packageName, null)).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK))
                }) else ClButton("OK", { denied = null })
            },
            dismissButton = { if (kind == "settings") ClButton("Not now", { denied = null }, variant = ClButtonVariant.Ghost) },
            containerColor = Cl.Colors.deep, tonalElevation = 0.dp, shape = androidx.compose.foundation.shape.RoundedCornerShape(14.dp), modifier = Modifier.border(1.dp, Cl.Colors.border, androidx.compose.foundation.shape.RoundedCornerShape(14.dp)), // popup surface spec (member-card)
        )
    }
    // No toasts over another app while the call is in PiP: the notice waits until you are back.
    val inPipNow by Pip.inPip.collectAsState()
    LaunchedEffect(notice, inPipNow) {
        if (!inPipNow) notice?.let { Toast.makeText(context, it, Toast.LENGTH_LONG).show(); CallManager.clearNotice() }
    }
    // The ring page and the call page fade + settle in; the call page folds down into the in-app
    // bar and rises back out of it; "Securing call…" crossfades into the call (Reduce Motion: fades).
    val minimized by CallManager.minimized.collectAsState()
    androidx.lifecycle.compose.LifecycleEventEffect(androidx.lifecycle.Lifecycle.Event.ON_START) { CallManager.checkStaleOnResume() }
    val reduce = chat.cipherline.nativeapp.design.LocalReduceMotion.current
    androidx.compose.animation.AnimatedContent(
        targetState = state to minimized,
        modifier = Modifier.fillMaxSize(),
        contentKey = { (st, m) -> when (st) { CallManager.State.Idle -> 0; is CallManager.State.Ringing -> 1; is CallManager.State.Securing -> 2; is CallManager.State.InCall -> if (m) 4 else 3 } },
        transitionSpec = { callStageTransition(initialState, targetState, reduce) },
        label = "callStage",
    ) { stage ->
        when (val s = stage.first) {
            CallManager.State.Idle -> {}
            is CallManager.State.Ringing -> {
                val name = s.call.callerName ?: "Someone"
                // security-3 L-14: this page is drawn over the keyguard. With "Hide content" (and a locked phone) it names nobody and shows no
                // picture, exactly like the ring notification (Push.callNameShown). Starts hidden (fail closed) and fills in off the main thread.
                val shown by androidx.compose.runtime.produceState(false, s.call.callId) { value = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { chat.cipherline.nativeapp.core.Push.callNameShown(context) } }
                Column(
                    Modifier.fillMaxSize().background(Cl.Colors.abyss).systemBarsPadding().padding(24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    ClAvatar(if (shown) s.call.callerUserId else "", if (shown) name else "Someone", size = 112.dp)
                    Spacer(Modifier.height(20.dp))
                    ClText(if (shown) name else "Someone", Cl.Roles.title, align = TextAlign.Center)
                    ClText(if (s.call.isGroup) "Incoming group call" else "Incoming call", Cl.Roles.caption, ClTone.Secondary)
                    if (!s.call.isGroup && shown) CallerTrustBadge(s.call.callerUserId, name)
                    Spacer(Modifier.height(48.dp))
                    // Desktop's incoming-call card: 64 px round buttons with "Decline" / "Answer"
                    // under them (aria "Decline call" / "Answer call"). Labels wrap, never clip, at 1.3x.
                    Row(horizontalArrangement = Arrangement.spacedBy(48.dp), verticalAlignment = Alignment.Top) {
                        RingButton(ClIcons.PhoneHangUp, "Decline", "Decline call", Cl.Colors.flash, androidx.compose.ui.graphics.Color.White) { CallManager.decline(s.call) }
                        RingButton(ClIcons.PhoneCall, "Answer", "Answer call", Cl.OkButton.cap, Cl.OkButton.on) { CallPermission.then(false) { CallManager.accept(s.call, name) } }
                    }
                }
            }
            is CallManager.State.Securing -> {
                BackHandler { CallManager.leave() }
                Column(
                    Modifier.fillMaxSize().background(Cl.Colors.abyss).systemBarsPadding().padding(24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    ClText(s.title, Cl.Roles.title, align = TextAlign.Center)
                    Spacer(Modifier.height(8.dp))
                    // Desktop CallKeyGate copy: waiting never becomes an unencrypted call.
                    ClText(
                        if (s.stalled) "Securing the call is taking longer than usual. It will only connect once it’s end-to-end encrypted."
                        else "Securing call…",
                        Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center,
                    )
                    Spacer(Modifier.height(24.dp))
                    // Desktop JoiningControlBar: mute / deafen / leave while it is still connecting; applied on connect.
                    val jm by CallManager.joinMuted.collectAsState()
                    val jd by CallManager.joinDeafened.collectAsState()
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        ConsoleButton(if (jm || jd) ClIcons.MicOff else ClIcons.Mic, if (jm || jd) "Join muted: on" else "Join muted: off", if (jm || jd) ConsoleTone.Off else ConsoleTone.Neutral, 52.dp,
                            onClick = { if (jd) { CallManager.joinDeafened.value = false; CallManager.joinMuted.value = false } else CallManager.joinMuted.value = !jm })
                        ConsoleButton(if (jd) ClIcons.HeadphonesOff else ClIcons.Headphones, if (jd) "Join deafened: on" else "Join deafened: off", if (jd) ConsoleTone.Off else ConsoleTone.Neutral, 52.dp,
                            onClick = { CallManager.joinDeafened.value = !jd; if (!jd) CallManager.joinMuted.value = true else CallManager.joinMuted.value = false })
                        ConsoleButton(ClIcons.PhoneHangUp, "Leave Call", ConsoleTone.Danger, 52.dp, onClick = { CallManager.leave() })
                    }
                }
            }
            is CallManager.State.InCall -> {
                val min = stage.second
                // Video: free tier is audio-only (desktop useSubscription().canPublishVideo); the LiveKit
                // token is what enforces it. Server calls also need the channel's VIDEO bit.
                val paidNow by CallManager.paid.collectAsState()
                // (video, screen share) entitlement: paid AND the channel's VIDEO / SCREEN_SHARE bit. A paid account that
                // lacks the bit gets desktop's "don't have permission" copy instead of the plan upsell (CALL-027).
                val media = rememberIo(s.source, paidNow) {
                    val info = when (val src = s.source) {
                        is CallManager.Source.Huddle -> src.serverId?.let { chat.cipherline.nativeapp.core.Core.engine.callsChannelInfo(it, src.huddleId) }
                        is CallManager.Source.Voice -> src.serverId?.let { chat.cipherline.nativeapp.core.Core.engine.callsChannelInfo(it, src.channelId) }
                        else -> null
                    }
                    val paid = chat.cipherline.nativeapp.core.Core.engine.isPaid()
                    Triple(info?.canVideo ?: paid, info?.canScreenShare ?: paid, paid)
                } ?: Triple(paidNow, paidNow, false)
                val canVideo = media.first
                // Back / the chevron fold the call into the in-app bar; it ends only with Leave Call.
                if (min) InCallBar(s) { CallManager.minimized.value = false }
                // calls-3 (#6): no avatar decoration rings anywhere in a call — tiles, roster, menus, sheets (kept everywhere else).
                else androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalAvatarDecor provides null) { CallScreen(
                    s.room, s.title, canPublishVideo = canVideo, onLeave = { CallManager.leave() },
                    cameraNoPerm = media.third && !media.first, shareNoPerm = media.third && !media.second, canShare = media.second,
                    videoLockedCopy = uniffi.cl_ffi.callVideoLockedCopy(false),
                    showDeafen = true, onMinimize = { CallManager.minimized.value = true }, source = s.source,
                ) }
            }
        }
    }
    // calls-ux-2 (B4): a join that failed says so until answered, with Retry (a toast could be missed — "joining stopped working").
    val failure by CallManager.joinFailure.collectAsState()
    failure?.takeIf { !lockUp }?.let { f ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { CallManager.dismissJoinFailure() },
            title = { chat.cipherline.nativeapp.design.ClText(if (f.waitingForKey) "Still securing the call" else "Couldn’t join the call", chat.cipherline.nativeapp.design.Cl.Roles.title) },
            text = { chat.cipherline.nativeapp.design.ClText(f.message, chat.cipherline.nativeapp.design.Cl.Roles.body) },
            confirmButton = {
                when {
                    // Retry = leave this attempt (it re-asks the key on the way back in) and join again.
                    f.waitingForKey -> chat.cipherline.nativeapp.design.ClButton("Retry", { CallManager.dismissJoinFailure(); CallManager.leave(); f.retry?.invoke() })
                    f.retry != null -> chat.cipherline.nativeapp.design.ClButton("Retry", { CallManager.dismissJoinFailure(); f.retry.invoke() })
                    else -> chat.cipherline.nativeapp.design.ClButton("OK", { CallManager.dismissJoinFailure() })
                }
            },
            dismissButton = {
                if (f.waitingForKey) chat.cipherline.nativeapp.design.ClButton("Cancel", { CallManager.dismissJoinFailure(); CallManager.leave() }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost)
                else if (f.retry != null) chat.cipherline.nativeapp.design.ClButton("Cancel", { CallManager.dismissJoinFailure() }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost)
            },
            containerColor = Cl.Colors.deep, tonalElevation = 0.dp, shape = androidx.compose.foundation.shape.RoundedCornerShape(14.dp), modifier = Modifier.border(1.dp, Cl.Colors.border, androidx.compose.foundation.shape.RoundedCornerShape(14.dp)), // popup surface spec (member-card)
        )
    }
    val switching by CallManager.switchPrompt.collectAsState()
    switching?.takeIf { !lockUp }?.let { (target, go) ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { CallManager.switchPrompt.value = null },
            title = { ClText("Leave Current Call?", Cl.Roles.title) },
            text = { ClText("You're already in a call. Leave it and join $target?", Cl.Roles.body, ClTone.Secondary) },
            confirmButton = { ClButton("Leave & Join", { CallManager.switchPrompt.value = null; go() }) },
            dismissButton = { ClButton("Cancel", { CallManager.switchPrompt.value = null }, variant = ClButtonVariant.Ghost) },
            containerColor = Cl.Colors.deep, tonalElevation = 0.dp, shape = androidx.compose.foundation.shape.RoundedCornerShape(14.dp), modifier = Modifier.border(1.dp, Cl.Colors.border, androidx.compose.foundation.shape.RoundedCornerShape(14.dp)), // popup surface spec (member-card)
        )
    }
    // call-popups-dark: the Calls-channel sheet is a SERVER page's sheet (opened from a call pill on the servers page), drawn here
    // only for its z-order — it follows the theme, so it leaves the island.
    if (!lockUp) { androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides false) { chat.cipherline.nativeapp.ui.CallsChannelSheetHost() }; SoloKickDialog() }
}

/**
 * The minimised call: desktop's FloatingHuddleCard look (the merged lume-rimmed call card that
 * follows you around the app) as a slim card under the status bar — channel icon on a lume tile,
 * the call name, a padlock + "N in call · M:SS", who is talking, then Mute and Leave as console
 * buttons. A tap anywhere else opens the call page again.
 */
@Composable
private fun InCallBar(s: CallManager.State.InCall, onOpen: () -> Unit) {
    val mic by s.room.micOn.collectAsState()
    val tiles by s.room.tiles.collectAsState()
    val since by s.room.connectedAtMs.collectAsState()
    val serverMuted by CallManager.serverMuted.collectAsState()
    val serverDeafened by CallManager.serverDeafened.collectAsState()
    val deaf by CallManager.deafened.collectAsState()
    val listenOnly by CallManager.listenOnly.collectAsState()
    val context = LocalContext.current
    val talking = tiles.filter { it.speaking }.take(3)
    val shape = androidx.compose.foundation.shape.RoundedCornerShape(14.dp)
    androidx.compose.foundation.layout.Box(Modifier.fillMaxSize().systemBarsPadding().padding(top = 4.dp, start = 10.dp, end = 10.dp), contentAlignment = Alignment.TopCenter) {
        Row(
            Modifier.fillMaxWidth().widthIn(max = 560.dp).clip(shape)
                .background(Cl.Colors.deep).background(Cl.Colors.lume.copy(alpha = 0.06f))
                .border(1.dp, Cl.Colors.lume.copy(alpha = 0.35f), shape)
                .clickable(onClick = onOpen)
                .semantics(mergeDescendants = false) { contentDescription = "${s.title}, ${tiles.size} in call. Open call" }
                .padding(start = 8.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            androidx.compose.foundation.layout.Box(
                Modifier.size(36.dp).background(Cl.Colors.lume.copy(alpha = 0.15f), androidx.compose.foundation.shape.RoundedCornerShape(10.dp)),
                contentAlignment = Alignment.Center,
            ) { chat.cipherline.nativeapp.design.ClIcon(if (s.source is CallManager.Source.Dm) ClIcons.PhoneCall else ClIcons.Volume, 18.dp, Cl.Colors.lume) }
            Column(Modifier.weight(1f)) {
                ClText(s.title, Cl.Roles.rowTitle, color = Cl.Colors.lume, maxLines = 1)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    chat.cipherline.nativeapp.design.ClIcon(ClIcons.Lock, 10.dp, Cl.Colors.faint)
                    Spacer(Modifier.width(4.dp))
                    val now = rememberSecondTicker()
                    ClText("${tiles.size} in call" + (since?.let { " · " + callDuration(it, now) } ?: ""), CallLook.timer.copy(fontWeight = androidx.compose.ui.text.font.FontWeight(400)), color = Cl.Colors.faint, maxLines = 1)
                }
            }
            if (talking.isNotEmpty()) Row(horizontalArrangement = Arrangement.spacedBy((-6).dp)) {
                talking.forEach { t -> SpeakingAvatar(t.identity, t.name, 24.dp, speaking = true, glow = 3.dp) }
            }
            if (!listenOnly) ConsoleButton(
                if (mic) ClIcons.Mic else ClIcons.MicOff, if (mic) "Mute" else "Unmute",
                if (mic) ConsoleTone.Neutral else ConsoleTone.Off, 48.dp,
                onClick = {
                    if (serverMuted && !mic) Toast.makeText(context, "You've been server muted — you can't override this", Toast.LENGTH_SHORT).show()
                    else CallManager.setMic(!mic)
                },
            )
            // Every call kind: Deafen too (desktop FloatingHuddleCard carries mute + deafen).
            ConsoleButton(
                if (deaf || serverDeafened) ClIcons.HeadphonesOff else ClIcons.Headphones, if (deaf) "Undeafen" else "Deafen",
                if (deaf || serverDeafened) ConsoleTone.Off else ConsoleTone.Neutral, 48.dp,
                onClick = {
                    if (serverDeafened) Toast.makeText(context, "You've been server deafened — you can't override this", Toast.LENGTH_SHORT).show()
                    else CallManager.setDeafened(!deaf)
                },
            )
            ConsoleButton(ClIcons.PhoneHangUp, "Leave Call", ConsoleTone.Danger, 48.dp, onClick = { CallManager.leave() })
        }
    }
}


private fun stageOf(p: Pair<CallManager.State, Boolean>) = when (p.first) {
    CallManager.State.Idle -> 0; is CallManager.State.Ringing -> 1; is CallManager.State.Securing -> 2; is CallManager.State.InCall -> if (p.second) 4 else 3
}

private fun callStageTransition(from: Pair<CallManager.State, Boolean>, to: Pair<CallManager.State, Boolean>, reduce: Boolean): androidx.compose.animation.ContentTransform {
    val a = stageOf(from); val b = stageOf(to)
    val d = Cl.Timings.viewEnter.toInt()
    val ease = chat.cipherline.nativeapp.design.ClEase.decelerate
    if (reduce) return androidx.compose.animation.fadeIn(tween(d)) togetherWith androidx.compose.animation.fadeOut(tween(Cl.Timings.plainExit.toInt()))
    val enter = when {
        b == 3 && a == 4 -> androidx.compose.animation.slideInVertically(tween(Cl.Timings.drift.toInt(), easing = chat.cipherline.nativeapp.design.ClEase.glide)) { it } + androidx.compose.animation.fadeIn(tween(d))
        b == 3 && a == 0 -> androidx.compose.animation.slideInVertically(tween(Cl.Timings.drift.toInt(), easing = chat.cipherline.nativeapp.design.ClEase.glide)) { it / 3 } + androidx.compose.animation.fadeIn(tween(d))
        b == 4 -> androidx.compose.animation.slideInVertically(tween(d, easing = ease)) { -it / 8 } + androidx.compose.animation.fadeIn(tween(d, delayMillis = 120))
        b == 1 -> androidx.compose.animation.scaleIn(tween(Cl.Timings.drift.toInt(), easing = ease), initialScale = 0.94f) + androidx.compose.animation.fadeIn(tween(d))
        b == 0 -> androidx.compose.animation.EnterTransition.None
        else -> androidx.compose.animation.fadeIn(tween(d))
    }
    val exit = when {
        a == 3 && b == 4 -> androidx.compose.animation.slideOutVertically(tween(Cl.Timings.drift.toInt(), easing = chat.cipherline.nativeapp.design.ClEase.glide)) { it } + androidx.compose.animation.fadeOut(tween(Cl.Timings.drift.toInt()))
        a == 4 -> androidx.compose.animation.fadeOut(tween(Cl.Timings.plainExit.toInt()))
        b == 0 -> androidx.compose.animation.fadeOut(tween(Cl.Timings.modalExit.toInt())) + androidx.compose.animation.scaleOut(tween(Cl.Timings.modalExit.toInt()), targetScale = 0.97f)
        else -> androidx.compose.animation.fadeOut(tween(Cl.Timings.modalExit.toInt()))
    }
    // The page that is leaving downwards draws over the bar rising in.
    return (enter togetherWith exit).apply { targetContentZIndex = if (a == 3 && b == 4) -1f else 0f }
}


/** One incoming-call action: a 64 dp round button with its label under it, read as one button. */
@Composable
private fun RingButton(icon: chat.cipherline.nativeapp.design.ClIconData, label: String, description: String, bg: androidx.compose.ui.graphics.Color, glyph: androidx.compose.ui.graphics.Color, onClick: () -> Unit) {
    Column(
        Modifier.widthIn(min = 88.dp, max = 120.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(16.dp))
            .clickable(onClickLabel = description, role = androidx.compose.ui.semantics.Role.Button, onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = description }
            .padding(vertical = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        androidx.compose.foundation.layout.Box(Modifier.size(64.dp).background(bg, androidx.compose.foundation.shape.CircleShape), contentAlignment = Alignment.Center) {
            chat.cipherline.nativeapp.design.ClIcon(icon, 26.dp, glyph)
        }
        Spacer(Modifier.height(8.dp))
        ClText(label, Cl.Roles.caption, ClTone.Secondary, align = TextAlign.Center)
    }
}
