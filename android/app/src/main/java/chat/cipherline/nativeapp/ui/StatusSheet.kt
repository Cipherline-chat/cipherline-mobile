package chat.cipherline.nativeapp.ui

import androidx.compose.ui.graphics.compositeOver
import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClSelect
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdOption
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.OwnStatusFfi
import java.time.LocalDate
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter

// Desktop `StatusPicker` + `CustomStatusInline` + `utils/customStatus.ts`: your status
// (Online / Idle / Do Not Disturb / Offline = appear offline) and a custom status with an emoji
// and a "Clear after". Reads and writes the server's copy (`GET /auth/me`, `PATCH /auth/status`),
// so a change made on the desktop shows here and the other way round.

/** The signed-in user's own status, as the server last said it. */
object OwnStatus {
    var value by mutableStateOf<OwnStatusFfi?>(null)
        private set

    fun clear() { value = null }

    fun cached(): OwnStatusFfi = value ?: runCatching { Core.engine.ownStatusCached() }.getOrNull().also { value = it } ?: OwnStatusFfi("online", null, null, null)

    suspend fun refresh() {
        withContext(Dispatchers.IO) { runCatching { Core.engine.ownStatus() } }.getOrNull()?.let { value = it }
    }

    suspend fun save(status: String, text: String?, emoji: String?, clearMode: Int, expiresAtMs: Long): OwnStatusFfi {
        val o = Core.engine.setOwnStatus(status, text, emoji, clearMode.toUByte(), expiresAtMs)
        value = o
        return o
    }
}

fun presenceOfStatus(s: String) = chat.cipherline.nativeapp.design.clPresenceOf(s)

private val STATUS_ROWS = listOf(
    Triple("online", "Online", "People see you’re around."),
    Triple("away", "Idle", "Shows you as away."),
    Triple("dnd", "Do Not Disturb", "You’re shown as busy and notifications pause."),
    Triple("offline", "Offline", "Appear offline. You can still use everything."),
)

private val CLEAR_OPTIONS = listOf(SdOption("never", "Don’t clear"), SdOption("30m", "30 minutes"), SdOption("1h", "1 hour"), SdOption("4h", "4 hours"), SdOption("today", "Today"))

private fun endOfTodayMs(): Long = LocalDate.now().atTime(23, 59, 59, 999_000_000).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()

private fun whenLabel(iso: String): String? = runCatching {
    val z = ZonedDateTime.parse(iso).withZoneSameInstant(ZoneId.systemDefault())
    val today = ZonedDateTime.now().toLocalDate() == z.toLocalDate()
    (if (today) "today at " else z.format(DateTimeFormatter.ofPattern("MMM d")) + " at ") + chat.cipherline.nativeapp.design.A11y.clockText(z)
}.getOrNull()

/** The picker, as a bottom sheet. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun StatusSheet(onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val cur = OwnStatus.cached()
    var status by remember { mutableStateOf(cur.status) }
    var text by remember { mutableStateOf(cur.text ?: "") }
    // A "My Emojis" status is kept as its `cl:p_<id>` reference (desktop `statusEmojiRef`); the picture itself never goes to the server.
    var emoji by remember { mutableStateOf(cur.emoji ?: "") }
    var clear by remember { mutableStateOf(if (cur.expiresAt != null) "keep" else "never") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var picking by remember { mutableStateOf(false) }
    // Egg (desktop statusFlap): six status CHANGES inside a minute and the "Set your status" label asks if you're still deciding for 4 s.
    var flips by remember { mutableStateOf<List<Long>>(emptyList()) }
    var flapMsg by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(flapMsg) { if (flapMsg != null) { kotlinx.coroutines.delay(4000); flapMsg = null } }
    LaunchedEffect(Unit) { OwnStatus.refresh() }
    val hadStatus = cur.text != null || cur.emoji != null
    val issue = runCatching { Core.engine.statusTextError(text) }.getOrNull()
    val dirty = text != (cur.text ?: "") || emoji != (cur.emoji ?: "") || clear != (if (cur.expiresAt != null) "keep" else "never")
    val empty = text.isEmpty() && emoji.isEmpty()
    // Something custom (text / emoji / clear time) is waiting to be saved. A presence row applies on tap, so with nothing custom to
    // save the button is "Done" (it closes the sheet) instead of a greyed-out Save that looked like the tap had not counted.
    val pending = dirty && (!empty || hadStatus)
    val canSave = if (pending) issue == null && !busy else !busy

    fun run(block: suspend () -> Unit) { scope.launch { busy = true; error = null; runCatching { block() }.onFailure { error = it.say("Couldn’t save your status.") }; busy = false } }
    fun expiry(): Pair<Int, Long> = when (clear) {
        "keep" -> 0 to 0L
        "never" -> 1 to 0L
        else -> 2 to Core.engine.clearAfterMs(clear, System.currentTimeMillis(), endOfTodayMs())
    }

    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onClose)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onClose: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().imePadding().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
            ClText(flapMsg ?: "Set your status", Cl.Roles.title, modifier = Modifier.padding(start = 4.dp, bottom = 8.dp))
            STATUS_ROWS.forEach { (id, label, sub) ->
                val on = status == id
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(12.dp)).background(if (on) Cl.Colors.lume.copy(alpha = 0.1f) else androidx.compose.ui.graphics.Color.Transparent)
                        .clickable(enabled = !busy) {
                            if (on) return@clickable
                            val prev = status; status = id
                            val nowMs = System.currentTimeMillis()
                            val flap = uniffi.cl_ffi.eggFlapStep(flips, nowMs); flips = flap.times
                            if (flap.fire) {
                                val before = runCatching { Core.engine.eggSeenCount("status-flap") }.getOrDefault(0uL).toInt()
                                if (runCatching { Core.engine.eggClaim("status-flap", nowMs, null, 300_000L) }.getOrDefault(false)) {
                                    val pool = uniffi.cl_ffi.eggPool("status_flap"); flapMsg = pool[before % pool.size]; Eggs.found("status-flap")
                                }
                            }
                            // The custom status rides along unchanged (desktop `setStatus` preserves it).
                            run { runCatching { OwnStatus.save(id, cur.text, cur.emoji, 0, 0L) }.onFailure { status = prev; throw it } }
                        }.padding(horizontal = 12.dp, vertical = 8.dp).semantics { contentDescription = "$label${if (on) ", selected" else ""}" },
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    // Backing = the row under it (desktop StatusPicker sets --status-backing per option).
                    chat.cipherline.nativeapp.design.ClStatusDot(presenceOfStatus(id), 12.dp, backing = if (on) Cl.Colors.lume.copy(alpha = 0.1f).compositeOver(Cl.Colors.deep) else Cl.Colors.deep)
                    Column(Modifier.weight(1f)) { ClText(label, Cl.Roles.rowTitle, if (on) ClTone.Accent else ClTone.Body); ClText(sub, Cl.Roles.caption, ClTone.Tertiary) }
                    if (on) ClIcon(ClIcons.Check, 14.dp, Cl.Colors.lume, strokeWidth = 2.6f)
                }
            }
            ClText("Custom status", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 4.dp, top = 16.dp, bottom = 6.dp))
            Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(
                    Modifier.size(48.dp).clip(RoundedCornerShape(13.dp)).background(Cl.Colors.surface).border(1.5.dp, Cl.Colors.border, RoundedCornerShape(13.dp))
                        .clickable { picking = true }.semantics { contentDescription = if (emoji.isNotEmpty()) "Change status emoji" else "Add a status emoji" },
                    contentAlignment = Alignment.Center,
                ) {
                    val pid = StatusEmoji.personalId(emoji)
                    when {
                        pid != null -> PersonalEmojiImage(pid, "status", 30.dp)
                        emoji.isNotEmpty() -> ClText(emoji, Cl.Roles.title)
                        else -> ClIcon(ClIcons.Emoji, 20.dp, Cl.Colors.faint)
                    }
                }
                Box(Modifier.weight(1f)) {
                    ClInput(text, { text = it.take(100); error = null }, placeholder = "What’s happening?", error = issue)
                }
            }
            ClText("${text.length}/100", Cl.Roles.monoSm, ClTone.Tertiary, modifier = Modifier.padding(start = 4.dp, top = 4.dp))
            Row(Modifier.padding(top = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText("Clear after", Cl.Roles.caption, ClTone.Tertiary)
                val opts = if (cur.expiresAt != null) listOf(SdOption("keep", "Keep (${whenLabel(cur.expiresAt!!) ?: "current"})")) + CLEAR_OPTIONS else CLEAR_OPTIONS
                Box(Modifier.weight(1f)) { ClSelect(clear, { clear = it }, opts, "Clear after", Modifier.fillMaxWidth()) }
            }
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(top = 8.dp)) }
            Row(Modifier.padding(top = 14.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton(if (pending) "Save" else "Done", {
                    if (!pending) onClose() else run {
                        val (mode, at) = expiry()
                        OwnStatus.save(status, text.takeIf { it.isNotEmpty() }, emoji.takeIf { it.isNotEmpty() }, if (empty) 1 else mode, at)
                        StatusEmojiShare.refresh()
                        onClose()
                    }
                }, enabled = canSave, loading = busy)
                if (hadStatus) ClButton("Clear status", { run { OwnStatus.save(status, null, null, 1, 0L); text = ""; emoji = ""; clear = "never"; onClose() } }, variant = ClButtonVariant.Ghost, enabled = !busy)
            }
        }
    }
    if (picking) EmojiPickerSheet(serverId = null, onDismiss = { picking = false }, allowGifs = false) { _, v ->
        // A unicode emoji is kept as is; a "My Emojis" pick becomes `cl:<id>` unless its type cannot be a status
        // (desktop `statusEmojiFromSelection`: PNG / WebP / GIF only); a server emoji is ignored.
        val ref = if (v.startsWith("<:")) StatusEmoji.refOfToken(v) else null
        when {
            !v.startsWith("<:") -> { emoji = v; error = null }
            ref == null -> {}
            Core.engine.personalEmojiImage(ref.removePrefix("cl:"))?.mime?.let { it !in StatusEmoji.MIMES } == true -> error = "That emoji cannot be used in a status. Pick a PNG, WebP or GIF one."
            else -> { emoji = ref; error = null }
        }
    }
}

/**
 * Hands the picture behind a "My Emojis" custom status to the accepted friends who lack it, end-to-end encrypted, device to
 * device (desktop `useStatusEmojiShare`; the core's per-friend 30-day ledger makes a repeat a no-op, and it is the same
 * delivery the keepsake emoji uses). Runs when the status is saved, on connect and when friends change.
 */
object StatusEmojiShare {
    suspend fun refresh() = withContext(Dispatchers.IO) {
        val id = StatusEmoji.personalId(OwnStatus.value?.emoji ?: OwnStatus.cached().emoji) ?: return@withContext
        runCatching { Core.engine.shareKeepsakeEmoji(id) }
    }
}

// ── Auto-Away: presence:idle ─────────────────────────────────────────────────────────────────

/** The pure idle decisions (no Android types, so unit tests can load it). */
object PresenceIdlePolicy {
    /**
     * Pure (unit-tested). Things that mean "the user is here" without a touch reaching the activity (owner 2026-11-21: phones show
     * Idle too often): an active call (a 10-minute call on speaker), media playing, the soft keyboard up (typing never reaches
     * dispatchTouchEvent / onUserInteraction), or a dialog / sheet / menu window holding focus (its touches go to its own window,
     * not the activity). Only asked while the app is in the foreground; background = never touched, so it still goes idle.
     */
    fun engaged(inCall: Boolean, mediaPlaying: Boolean, imeVisible: Boolean, otherWindowFocused: Boolean): Boolean =
        inCall || mediaPlaying || imeVisible || otherWindowFocused
    fun isIdle(now: Long, lastTouch: Long, limitMs: Long): Boolean = now - lastTouch >= limitMs
}

/** Desktop auto-away: no input in this app for the "Idle timeout" (Settings → Notifications) = idle. */
object PresenceIdle {
    private var lastTouch = SystemClock.elapsedRealtime()
    private var idle = false
    /** Returns early with the new state only when it changed (the server also rate-limits flips). */
    fun touch() { lastTouch = SystemClock.elapsedRealtime(); if (idle) set(false) }
    private val io = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.IO)
    @Volatile private var limitMs = 5 * 60_000L
    private fun set(v: Boolean) { if (idle == v) return; idle = v; io.launch { runCatching { Core.engine.reportIdle(v) } } }
    /** The idle window is read on IO and used on the next tick: no engine call on the UI thread. */
    fun check(engaged: Boolean = false) {
        io.launch { limitMs = runCatching { Core.engine.idleMinutes() }.getOrDefault(5u).toLong() * 60_000L }
        if (engaged) { touch(); return }
        if (!idle && PresenceIdlePolicy.isIdle(SystemClock.elapsedRealtime(), lastTouch, limitMs)) set(true)
    }

    /** MainActivity: does the activity's own window hold focus? False while a dialog / popup / sheet window is on top. */
    @Volatile var windowFocused = true
    fun resume() { lastTouch = SystemClock.elapsedRealtime(); set(false) }
    /** A fresh connection starts "not idle" on the server: say so again if we still are. */
    fun resend() { if (idle) io.launch { runCatching { Core.engine.reportIdle(true) } } }
}

@Composable
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
fun PresenceIdleHost() {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle) {
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_START) PresenceIdle.resume() }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs) }
    }
    LaunchedEffect(Unit) { OwnStatus.refresh() }
    LaunchedEffect(Unit) {
        var lastRefresh = 0L
        Core.events.collect { e ->
            // SOC-066: your own status changed on another device (the server is the source of truth): adopt it.
            if (e is uniffi.cl_ffi.EngineEventFfi.Live && e.name == "presence:self") { OwnStatus.refresh(); StatusEmojiShare.refresh() }
            if (e is uniffi.cl_ffi.EngineEventFfi.Connection) { PresenceIdle.resend(); OwnStatus.refresh(); StatusEmojiShare.refresh() }
            // Another device may have changed it; at most one read per 20 s however chatty presence is.
            if (e is uniffi.cl_ffi.EngineEventFfi.FriendsChanged && SystemClock.elapsedRealtime() - lastRefresh > 20_000) { lastRefresh = SystemClock.elapsedRealtime(); OwnStatus.refresh(); StatusEmojiShare.refresh() }
        }
    }
    val ime = androidx.compose.foundation.layout.WindowInsets.isImeVisible
    val imeNow = androidx.compose.runtime.rememberUpdatedState(ime)
    val ctx = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(ime) { if (ime) PresenceIdle.touch() }
    WhileStarted {
        while (true) {
            delay(15_000)
            val st = chat.cipherline.nativeapp.calls.CallManager.state.value
            val inCall = st is chat.cipherline.nativeapp.calls.CallManager.State.InCall || st is chat.cipherline.nativeapp.calls.CallManager.State.Securing
            val media = runCatching { (ctx.getSystemService(android.content.Context.AUDIO_SERVICE) as android.media.AudioManager).isMusicActive }.getOrDefault(false)
            val resumed = lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)
            PresenceIdle.check(PresenceIdlePolicy.engaged(inCall, media, imeNow.value, resumed && !PresenceIdle.windowFocused))
        }
    }
}
