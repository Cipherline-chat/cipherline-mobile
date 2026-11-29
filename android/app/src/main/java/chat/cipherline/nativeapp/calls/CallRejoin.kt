package chat.cipherline.nativeapp.calls

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.ClDark as Cl   // call-popups-dark: everything that opens over a call is a dark island
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.CallRejoinFfi

/**
 * Crash / kill / network-drop "Rejoin call?" (gap-calls L14, desktop `CallRejoinBanner` +
 * `callRejoinPolicy`). The core owns the record (`rejoin_save` / `rejoin_load`, SQLCipher, <= 150 s
 * old, DM key included, never a LiveKit token); this object heartbeats it while a call is live,
 * deletes it on every normal way out, and on launch (or on an involuntary disconnect) confirms the
 * call is still going before offering the banner. Never an automatic re-entry: the mic only opens
 * when the person taps Rejoin.
 */
object CallRejoin {
    /** The call the banner offers to rejoin. */
    val offer = MutableStateFlow<CallRejoinFfi?>(null)
    /** True while the banner's Rejoin is in flight. */
    val busy = MutableStateFlow(false)
    /** Why the banner is up: a restart ("Cipherline restarted while…") or a lost connection. */
    val dropped = MutableStateFlow(false)
    private var beat: Job? = null
    private var checked = false

    /** Persist the live call now (connect, key rotation). */
    fun save() {
        val d = CallManager.rejoinSnapshot() ?: return
        // Off the main thread (the heartbeat and connect both call this from the call scope).
        kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.Dispatchers.IO).launch { runCatching { Core.engine.rejoinSave(d) } }
    }

    /** A call just connected: write the record now, then every heartbeat. */
    fun begin(scope: CoroutineScope) {
        beat?.cancel()
        offer.value = null
        save()
        beat = scope.launch {
            val every = withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.rejoinHeartbeatMs() }.getOrDefault(30_000L) }
            while (true) { delay(every); save() }
        }
    }

    /** Any normal way out (Leave, call ended, removed, moved): the record goes. */
    fun end() {
        beat?.cancel(); beat = null
        runCatching { Core.engine.rejoinClear() }
    }

    /** The connection was lost while in the call: keep the record, confirm the call is still going, offer. */
    fun lost(title: String) {
        beat?.cancel(); beat = null
        val d = runCatching { Core.engine.rejoinLoad() }.getOrNull() ?: CallManager.rejoinSnapshot() ?: return
        dropped.value = true
        scope.launch { confirm(d) }
    }

    private val scope = CoroutineScope(kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.Main)

    /** On launch: a fresh record + a call that is still live = the banner. */
    fun check() {
        if (checked) return
        checked = true
        if (CallManager.state.value !is CallManager.State.Idle) return
        scope.launch {
            val d = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.rejoinLoad() }.getOrNull() } ?: return@launch
            dropped.value = false
            confirm(d)
        }
    }

    /** `decide_rejoin_offer`: only an explicit answer decides; a failed check retries for 30 s, then discards. */
    private suspend fun confirm(d: CallRejoinFfi) {
        val started = System.currentTimeMillis()
        while (true) {
            val active = runCatching { Core.engine.callStatus(d.sessionId) }.getOrNull()?.let { if (it.error) null else it.active }
            when (Core.engine.decideRejoinOffer(active, System.currentTimeMillis() - started)) {
                "offer" -> { if (CallManager.state.value is CallManager.State.Idle) offer.value = d; return }
                "discard" -> { runCatching { Core.engine.rejoinClear() }; return }
                else -> delay(runCatching { Core.engine.rejoinStatusRetryMs() }.getOrDefault(3_000L))
            }
        }
    }

    fun rejoin() {
        val d = offer.value ?: return
        busy.value = true
        CallPermission.then(false) {
            CallManager.rejoin(d)
            offer.value = null; busy.value = false
        }
    }

    fun dismiss() {
        offer.value = null; busy.value = false
        runCatching { Core.engine.rejoinClear() }
    }
}

/** The "Rejoin" banner (desktop CallRejoinBanner copy). Hook: one line in MainActivity next to `CallWaitingBanner()`. */
@Composable
fun CallRejoinBanner() = androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) { CallRejoinBannerIsland() }   // call-popups-dark: a call surface = dark island

@Composable
private fun CallRejoinBannerIsland() {
    LaunchedEffect(Unit) { CallRejoin.check() }
    val offer by CallRejoin.offer.collectAsState()
    val busy by CallRejoin.busy.collectAsState()
    val lost by CallRejoin.dropped.collectAsState()
    val state by CallManager.state.collectAsState()
    val d = offer
    if (d == null || state !is CallManager.State.Idle) return
    val target = Core.engine.describeRejoinTarget(d.kind, d.title)
    val shape = RoundedCornerShape(14.dp)
    Box(Modifier.fillMaxWidth().statusBarsPadding().padding(top = 8.dp, start = 10.dp, end = 10.dp), contentAlignment = Alignment.TopCenter) {
        Row(
            Modifier.fillMaxWidth().widthIn(max = 560.dp).clip(shape).background(Cl.Colors.deep).background(Cl.Colors.lume.copy(alpha = 0.06f))
                .border(1.dp, Cl.Colors.lume.copy(alpha = 0.35f), shape)
                .semantics(mergeDescendants = false) { contentDescription = "Rejoin call" }
                .padding(start = 12.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ClIcon(ClIcons.PhoneCall, 18.dp, Cl.Colors.lume)
            Column(Modifier.weight(1f)) {
                ClText(if (lost) "You were disconnected from $target." else "Cipherline restarted while you were in $target.", Cl.Roles.rowTitle, maxLines = 3)
                ClText("It's still going — rejoin?", Cl.Roles.caption, ClTone.Tertiary)
            }
            ClButton("Rejoin", onClick = { CallRejoin.rejoin() }, loading = busy, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm)
            ClIconButton(ClIcons.Close, onClick = { CallRejoin.dismiss() }, contentDescription = "Dismiss", enabled = !busy)
        }
    }
}
