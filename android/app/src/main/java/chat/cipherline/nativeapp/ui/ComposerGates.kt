package chat.cipherline.nativeapp.ui

import kotlinx.coroutines.launch
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.delay
import uniffi.cl_ffi.ComposerGatesFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.MentionRowFfi
import uniffi.cl_ffi.MentionableFfi

/** Bumped when a server's roster was (re)loaded, so colours and nicknames re-read. */
object RosterTick { var v by mutableIntStateOf(0) }

/** Role colours for the thread's server: author names (by user id) and role pills (by role id). */
class ChannelColors(val member: Map<String, String>, val role: Map<String, String>, val secondary: Map<String, String> = emptyMap())
val LocalChannelColors = compositionLocalOf { ChannelColors(emptyMap(), emptyMap()) }

@Composable
fun rememberChannelColors(serverId: String?, seed: ChannelColors? = null): ChannelColors {
    val tick = RosterTick.v
    // speed round: three core reads, now on a worker (a seeded open starts from the prefetch's copy and skips the first read).
    val empty = remember { ChannelColors(emptyMap(), emptyMap()) }
    val skipFirst = remember(serverId) { booleanArrayOf(seed != null) }
    val state = androidx.compose.runtime.produceState(seed ?: empty, serverId, tick) {
        if (serverId == null) { value = empty; return@produceState }
        if (skipFirst[0]) { skipFirst[0] = false; return@produceState }
        value = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { ChannelColors(Core.engine.memberRoleColors(serverId), Core.engine.roleColors(serverId), Core.engine.memberRoleSecondaryColors(serverId)) }
    }
    return state.value
}

/** A core refusal as the text to show (the FFI prefixes `Failed: `). */
fun errText(t: Throwable): String = t.message?.removePrefix("Failed: ")?.takeIf { it.isNotBlank() } ?: "Couldn’t do that."

/** The viewer's gates in this conversation; re-read when the server layout (permissions) changes. */
/** The gates plus whether they have been READ yet (false only on a seed miss, for a few ms). Until then they are the closed set below. */
class GatesState(val gates: ComposerGatesFfi, val known: Boolean)

@Composable
fun rememberComposerGates(conversationId: String, seed: ComposerGatesFfi? = null): GatesState {
    // speed round: from the prefetch seed when there is one, else read on a worker (the open was a main-thread core call); until then everything
    // reads as allowed -- the same "unknown = allowed, the server enforces" the permissions word uses -- and the real gates land a few ms later.
    var g by remember(conversationId) { mutableStateOf(seed ?: ClosedGates) }
    var known by remember(conversationId) { mutableStateOf(seed != null) }
    LaunchedEffect(conversationId) {
        if (seed == null) { g = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { devSlowRead(); Core.engine.composerGates(conversationId).let { if (chat.cipherline.nativeapp.BuildConfig.IS_DEV && chat.cipherline.nativeapp.core.ClLog.isLoggable("CLGATESRO", chat.cipherline.nativeapp.core.ClLog.DEBUG)) it.copy(canSend = false) else it } }; known = true }
        Core.events.collect { e -> if (e is EngineEventFfi.ServersChanged) g = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.composerGates(conversationId) } }
    }
    return GatesState(g, known)
}

/** Fail-closed gates for the unread-yet state: nothing may be sent, attached, reacted to or mentioned; `canEmbed` stays true so no warning strip appears. */
val ClosedGates = ComposerGatesFfi(canSend = false, canAttach = false, canReact = false, canEmbed = true, canMentionEveryone = false, canManageMessages = false)

/** Holds a composer that must show (same layout, no jump) but not be used: touches are swallowed before the field sees them and it cannot take focus. */
@Composable
fun HeldComposer(held: Boolean, content: @Composable () -> Unit) {
    if (!held) { content(); return }
    Box(
        Modifier.focusProperties { canFocus = false }.pointerInput(Unit) {
            awaitPointerEventScope { while (true) awaitPointerEvent(androidx.compose.ui.input.pointer.PointerEventPass.Initial).changes.forEach { it.consume() } }
        }.semantics { disabled() },
    ) { content() }
}

/** Where the caret is in the composer (UTF-16), and a caret an app-side rewrite wants set. */
class ComposerCaret {
    var pos by mutableIntStateOf(0)
    var forced: Int? = null
}

/**
 * Owner bug 2026-11-17: after a suggestion (@mention, #channel, :emoji) was picked the list stayed up, because the
 * completed token still matched its own trigger (`@Name ` allows spaces; the caret had not moved yet). A pick records the
 * token it wrote; every suggestion list stays closed while the trigger at that start is still exactly that token, and
 * opens again as soon as the person types a new trigger (or edits that one).
 */
object SuggestionGate {
    private var start by androidx.compose.runtime.mutableIntStateOf(-1)
    private var token by androidx.compose.runtime.mutableStateOf("")
    fun picked(draftAfter: String, at: Int, end: Int) {
        val a = at.coerceIn(0, draftAfter.length); val b = end.coerceIn(a, draftAfter.length)
        start = a; token = draftAfter.substring(a, b)
    }
    /** True when the trigger starting at [at] is the token just completed by a pick. */
    fun closed(draft: String, at: Int): Boolean =
        at == start && token.isNotEmpty() && draft.length >= at + token.length && draft.regionMatches(at, token, 0, token.length)
}

/** Seconds until another send is allowed; ticks while it is above zero (desktop `cooldownSecs`). */
@Composable
fun rememberCooldown(trigger: Any?): Int {
    var secs by remember { mutableIntStateOf(0) }
    LaunchedEffect(trigger, secs > 0) {
        // (speed round: worker reads; this effect starts on every thread open, and it was a main-thread core call.)
        secs = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.sendCooldownSecs().toInt() }
        while (secs > 0) { delay(500); secs = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.sendCooldownSecs().toInt() } }
    }
    return secs
}

/** Desktop: no SEND_MESSAGES = the composer is replaced by the italic reason. */
@Composable
fun ReadOnlyComposer() {
    val shape = RoundedCornerShape(22.dp)
    Row(
        Modifier.fillMaxWidth().background(Cl.Colors.abyss).navigationBarsPadding().padding(horizontal = 10.dp, vertical = 8.dp)
            .background(Cl.Colors.surface, shape).border(1.5.dp, Cl.Colors.border, shape).padding(horizontal = 16.dp, vertical = 13.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        ClIcon(ClIcons.Lock, 15.dp, Cl.Colors.faint)
        ClText(uniffi.cl_ffi.composerPlaceholder(false, false, false), Cl.Roles.fieldInput.copy(fontStyle = FontStyle.Italic), ClTone.Tertiary)
    }
}

/** The amber strips above the composer: rate-limit cooldown, and the EMBED_LINKS warning. */
@Composable
fun ComposerStrips(draft: String, gates: ComposerGatesFfi, cooldown: Int) {
    val shape = RoundedCornerShape(12.dp)
    if (cooldown > 0) Row(
        Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 2.dp).background(Cl.Colors.glow.copy(alpha = 0.10f), shape).border(1.dp, Cl.Colors.glow.copy(alpha = 0.20f), shape)
            .padding(horizontal = 12.dp, vertical = 6.dp).semantics { liveRegion = androidx.compose.ui.semantics.LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        ClText("⚡ Slow down", Cl.Roles.caption, ClTone.Warm)
        ClText("— you can send again in ${cooldown}s", Cl.Roles.caption, color = Cl.Colors.glow.copy(alpha = 0.7f))
    }
    if (!gates.canEmbed && uniffi.cl_ffi.textHasUrl(draft)) {
        val (title, body) = uniffi.cl_ffi.noEmbedStrip().let { it[0] to it[1] }
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 2.dp).background(Cl.Colors.glow.copy(alpha = 0.08f), shape).border(1.dp, Cl.Colors.glow.copy(alpha = 0.20f), shape)
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ClIcon(ClIcons.Lock, 14.dp, Cl.Colors.glow)
            Column(Modifier.weight(1f)) {
                ClText(title, Cl.Roles.caption, ClTone.Warm)
                ClText(body, Cl.Roles.caption, color = Cl.Colors.glow.copy(alpha = 0.6f))
            }
        }
    }
}

/** Reactions the server refused or that could not be sent (desktop's red chip + popover). */
@Composable
fun FailedReactionsStrip(conversationId: String) {
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var list by remember(conversationId) { mutableStateOf(emptyList<uniffi.cl_ffi.FailedReactionFfi>()) }
    LaunchedEffect(conversationId) {
        list = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.failedReactions(conversationId) }
        Core.events.collect { e -> if (e is EngineEventFfi.MessagesChanged && conversationId in e.conversationIds) list = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.failedReactions(conversationId) } }
    }
    val shape = RoundedCornerShape(12.dp)
    for (f in list) Column(
        Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 2.dp).background(Cl.Colors.flash.copy(alpha = 0.10f), shape).border(1.dp, Cl.Colors.flash.copy(alpha = 0.35f), shape).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        ClText("${f.emoji}  ${f.title}", Cl.Roles.bodyStrong, ClTone.Careful)
        if (f.reason.isNotBlank()) ClText(f.reason, Cl.Roles.caption, ClTone.Secondary)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClButton("Retry", { scope.launch(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.retryFailedReaction(f.messageId, f.emoji) }; list = Core.engine.failedReactions(conversationId) } }, size = ClButtonSize.Sm)
            ClButton(if (f.add) "Remove" else "Keep", { Core.engine.discardFailedReaction(f.messageId, f.emoji); list = Core.engine.failedReactions(conversationId) }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
        }
    }
}

/** Desktop EveryoneConfirmDialog: asked before an @everyone / @here goes to a big server. */
@Composable
fun EveryoneConfirmDialog(ask: uniffi.cl_ffi.EveryoneAskFfi, onConfirm: () -> Unit, onCancel: () -> Unit) {
    Dialog(onDismissRequest = onCancel) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(ask.title, Cl.Roles.modalTitle)
            ClText(ask.message, Cl.Roles.body, ClTone.Secondary)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", onCancel, variant = ClButtonVariant.Ghost)
                ClButton(ask.confirm, onConfirm)
            }
        }
    }
}

/**
 * The composer's @ list (desktop trigger + ranking, in the core): caret-aware, spaces allowed
 * (32 chars), 10 rows, matches username or server nickname, look-alikes told apart.
 * `onPick(mentionable, newText, newCaret)`.
 */
@Composable
fun MentionAutocomplete(conversationId: String, draft: String, caret: ComposerCaret, offered: List<MentionableFfi>, onPick: (MentionableFfi, String, Int) -> Unit) {
    val trig = remember(draft, caret.pos) { uniffi.cl_ffi.mentionTrigger(draft, caret.pos.toUInt()) } ?: return
    if (SuggestionGate.closed(draft, trig.start.toInt())) return
    val rows = rememberIoKeyed(trig.query, offered) { Core.engine.mentionRows(conversationId, offered, trig.query) } ?: return
    if (rows.isEmpty()) return
    val shape = RoundedCornerShape(14.dp)
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp).heightIn(max = 240.dp)
            .background(Cl.Colors.raise, shape).border(1.dp, Cl.Colors.border, shape).verticalScroll(rememberScrollState()).padding(vertical = 6.dp),
    ) {
        ClText("MEMBERS", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 14.dp, vertical = 4.dp))
        for (r in rows) {
            Row(
                Modifier.fillMaxWidth().clickable {
                    val token = when (r.kind) { "everyone" -> "@everyone"; "here" -> "@here"; else -> "@" + r.label }
                    val ins = uniffi.cl_ffi.mentionInsert(draft, trig.start, trig.end, token)
                    SuggestionGate.picked(ins.text, trig.start.toInt(), ins.caret.toInt())
                    onPick(MentionableFfi(r.kind, r.id, r.label, r.color), ins.text, ins.caret.toInt())
                }.padding(horizontal = 14.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                when (r.kind) {
                    "user" -> ClAvatar(r.id, r.primary, 26.dp)
                    else -> Box(Modifier.size(26.dp).background((parseHexColor(r.color) ?: Cl.Colors.lume).copy(alpha = 0.15f), CircleShape), contentAlignment = Alignment.Center) { ClText("@", Cl.Roles.caption, color = parseHexColor(r.color) ?: Cl.Colors.lume) }
                }
                Column(Modifier.weight(1f)) {
                    ClText(if (r.kind == "user") r.primary else "@" + r.primary, Cl.Roles.body, color = parseHexColor(r.color) ?: Cl.Colors.text, maxLines = 1)
                    val sub = r.secondary ?: r.hint
                    if (sub != null) ClText(sub, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                }
                if (r.secondary != null && r.hint != null) ClText(r.hint!!, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
            }
        }
    }
}
