package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTheme
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.glowText
import chat.cipherline.nativeapp.design.readableNameColor
import chat.cipherline.nativeapp.design.rn
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ChannelModerationFfi
import uniffi.cl_ffi.EngineEventFfi

// SLOWMODE + AGE-RESTRICTED channels and GRADIENT role names (lane desktop-gaps; desktop 0fdb6d9cc / 717ce4925).
// The server enforces slowmode and the 18+ gate; everything here is presentation. Logic + wording: core
// `channel_moderation.rs` / `role_gradient.rs`.

/** The channel's slowmode / 18+ state, re-read when the server layout changes (an admin edit arrives as ServersChanged). */
@Composable
fun rememberChannelModeration(channelId: String?): ChannelModerationFfi? {
    var m by remember(channelId) { mutableStateOf(channelId?.let { Core.engine.channelModeration(it) }) }
    LaunchedEffect(channelId) {
        if (channelId == null) return@LaunchedEffect
        Core.events.collect { e -> if (e is EngineEventFfi.ServersChanged) m = withContext(Dispatchers.IO) { Core.engine.channelModeration(channelId) } }
    }
    return m
}

/**
 * Milliseconds before you may send again in this channel (desktop's composer clock). Polled only while the channel has a
 * slowmode that applies to you; [kick] re-reads at once (a send was just queued / refused).
 */
@Composable
fun rememberSlowmodeLeft(channelId: String?, effectiveSeconds: UInt, kick: Any?): Long {
    var left by remember(channelId) { mutableLongStateOf(0L) }
    LaunchedEffect(channelId, effectiveSeconds, kick) {
        if (channelId == null) { left = 0; return@LaunchedEffect }
        // Even with no slowmode left for us, a server 429 may have set the clock: read once, then tick while it runs.
        left = Core.engine.slowmodeLeftMs(channelId).toLong()
        while (effectiveSeconds > 0u || left > 0) {
            delay(if (left > 0) 250 else 1000)
            left = Core.engine.slowmodeLeftMs(channelId).toLong()
            if (effectiveSeconds == 0u && left == 0L) break
        }
    }
    return left
}

/** Header chips after the channel name: "18+" and a clock with the slowmode ("30s"). */
@Composable
fun ModerationChips(m: ChannelModerationFfi?) {
    if (m == null || (!m.ageRestricted && m.slowmodeSeconds == 0u)) return
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        if (m.ageRestricted) ChanChip("18+", null, "Age-restricted channel (18+)")
        if (m.slowmodeSeconds > 0u) ChanChip(m.chip, ClIcons.Clock, m.chipTitle)
    }
}

@Composable
private fun ChanChip(text: String, icon: chat.cipherline.nativeapp.design.ClIconData?, description: String) {
    val shape = RoundedCornerShape(6.dp)
    Row(
        Modifier.background(Cl.Colors.glow.copy(alpha = 0.12f), shape).border(1.dp, Cl.Colors.glow.copy(alpha = 0.28f), shape)
            .padding(horizontal = 5.dp, vertical = 1.dp).semantics(mergeDescendants = true) { contentDescription = description },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        icon?.let { ClIcon(it, 10.dp, Cl.Colors.glowText) }
        ClText(text, Cl.Roles.monoSm, color = Cl.Colors.glowText, maxLines = 1)
    }
}

/** Desktop's composer strip while the window runs: "Slowmode: 0:23 — you can send again then. Keep typing." */
@Composable
fun SlowmodeStrip(leftMs: Long) {
    if (leftMs <= 0) return
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 2.dp).background(Cl.Colors.glow.copy(alpha = 0.10f), shape).border(1.dp, Cl.Colors.glow.copy(alpha = 0.20f), shape)
            .padding(horizontal = 12.dp, vertical = 6.dp).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        ClIcon(ClIcons.Clock, 12.dp, Cl.Colors.glowText)
        ClText("Slowmode: ${uniffi.cl_ffi.formatCountdown(leftMs.toULong())}", Cl.Roles.caption.copy(fontFeatureSettings = "tnum"), color = Cl.Colors.glowText, maxLines = 1)
        ClText("— you can send again then. Keep typing.", Cl.Roles.caption, color = Cl.Colors.glowText.copy(alpha = 0.7f), maxLines = 2, modifier = Modifier.weight(1f, fill = false))
    }
}

/** The countdown that replaces Send while the window runs (desktop `slowmode-chip`). 48 dp so the composer row keeps its size. */
@Composable
fun SlowmodeSendChip(leftMs: Long) {
    val t = uniffi.cl_ffi.formatCountdown(leftMs.toULong())
    Box(Modifier.size(width = 48.dp, height = 44.dp).semantics { contentDescription = "Slowmode, $t left" }, contentAlignment = Alignment.Center) {
        ClText(t, Cl.Roles.monoSm, color = Cl.Colors.glowText, maxLines = 1)
    }
}

/**
 * The full-screen gate shown INSTEAD of an age-restricted channel until this ACCOUNT confirmed 18+ (desktop `AgeGatePane`).
 * A self-attestation remembered on the account (every device agrees), never a date of birth. While it shows, nothing of the
 * channel is fetched, decrypted or notified (core). Buttons stack like desktop's narrow layout: confirm, then "Go back"; system back = Go back.
 */
@Composable
fun AgeGateScreen(channelName: String, onBack: () -> Unit, confirm: suspend () -> Unit = { Core.engine.confirmAgeGate() }) {
    val copy = remember { uniffi.cl_ffi.moderationCopy() }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    androidx.activity.compose.BackHandler(enabled = !busy) { onBack() }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        chat.cipherline.nativeapp.design.ClTopBar("# $channelName", null, onBack = { if (!busy) onBack() })
        Column(
            Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).background(Cl.Colors.deep).padding(horizontal = 24.dp, vertical = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
        ) {
            Box(Modifier.size(56.dp).background(Cl.Colors.glow.copy(alpha = 0.10f), RoundedCornerShape(16.dp)).border(1.dp, Cl.Colors.glow.copy(alpha = 0.25f), RoundedCornerShape(16.dp)), contentAlignment = Alignment.Center) {
                ClIcon(ClIcons.ShieldAlert, 26.dp, Cl.Colors.glowText)
            }
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                ClText(copy.gateTitle, Cl.Roles.modalTitle, align = TextAlign.Center, modifier = Modifier.semantics { heading() })
                ClText("#$channelName", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1, align = TextAlign.Center)
            }
            ClText(copy.gateBody, Cl.Roles.bodySm, ClTone.Secondary, align = TextAlign.Center, modifier = Modifier.widthIn(max = 440.dp))
            error?.let { e ->
                val shape = RoundedCornerShape(10.dp)
                Box(Modifier.widthIn(max = 440.dp).fillMaxWidth().background(Cl.Colors.flash.copy(alpha = 0.10f), shape).border(1.dp, Cl.Colors.flash.copy(alpha = 0.30f), shape)
                    .padding(horizontal = 12.dp, vertical = 8.dp).semantics { liveRegion = LiveRegionMode.Assertive }) {
                    ClText(e, Cl.Roles.caption, ClTone.Careful)
                }
            }
            Column(Modifier.widthIn(max = 440.dp).fillMaxWidth().padding(top = 4.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton(if (busy) "Saving…" else if (error != null) "Try again" else copy.gateConfirm, {
                    if (busy) return@ClButton
                    busy = true; error = null
                    scope.launch {
                        // Success flips every restricted channel to confirmed (ServersChanged): the channel screen swaps the gate for the thread.
                        runCatching { confirm() }.onFailure { error = errText(it); busy = false }
                    }
                }, fullWidth = true, loading = busy)
                ClButton("Go back", { if (!busy) onBack() }, variant = ClButtonVariant.Ghost, fullWidth = true, enabled = !busy)
            }
        }
        Box(Modifier.navigationBarsPadding())
    }
}

// ── channel settings: the "Moderation" group (text channels; create + edit) ──────────────

/** Desktop `ChannelModerationSection`: Slowmode (a picker) and Age-restricted (a toggle), each with desktop's hint. */
@Composable
internal fun ChannelModerationGroup(slowmode: UInt, ageRestricted: Boolean, enabled: Boolean, onSlowmode: () -> Unit, onAgeRestricted: (Boolean) -> Unit) {
    val copy = remember { uniffi.cl_ffi.moderationCopy() }
    FlowGroup("Moderation") {
        // Title + value on the row; desktop's hint runs full width under it (a long hint beside the value squeezed both).
        FlowItem("Slowmode", uniffi.cl_ffi.slowmodeLabel(slowmode), icon = ClIcons.Clock, first = true, enabled = enabled) { onSlowmode() }
        ClText(copy.slowmodeHint, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 46.dp, end = 14.dp, bottom = 10.dp))
        FlowItem("Age-restricted", icon = ClIcons.ShieldAlert, enabled = enabled, chevron = false, trailing = {
            ClToggle(ageRestricted, onAgeRestricted, enabled = enabled, modifier = Modifier.semantics { contentDescription = "Age-restricted" })
        })
        ClText(copy.ageRestrictedHint, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 46.dp, end = 14.dp, bottom = 10.dp))
    }
}

/** The slowmode ladder as a single-select sheet (desktop's select). Applies on tap. */
@Composable
internal fun SlowmodeSheet(current: UInt, onPick: (UInt) -> Unit, onDismiss: () -> Unit) {
    chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("Slowmode", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 6.dp).semantics { heading() })
            ClText(remember { uniffi.cl_ffi.moderationCopy().slowmodeHint }, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 6.dp))
            FlowGroup {
                remember { uniffi.cl_ffi.slowmodeOptions() }.forEachIndexed { i, o ->
                    FlowChoice(o.label, null, o.seconds == current, first = i == 0, icon = if (o.seconds == 0u) ClIcons.Close else ClIcons.Clock) { onPick(o.seconds); closer.close() }
                }
            }
        }
    }
}

// ── gradient role names ─────────────────────────────────────────────────────────────────

/**
 * Desktop `roleNameStyle`: a role-coloured NAME. Solid as before without a gradient; with one, a left-to-right text gradient
 * from the readable primary to the readable secondary. High-contrast themes keep the solid primary (desktop's accessible
 * fallback). Returns the style to merge (brush) or null = draw solid [primary].
 */
fun roleNameBrush(primary: Color?, secondary: Color?, island: Boolean = false): Brush? {
    if (primary == null || secondary == null) return null
    val p = (if (island) ClTheme.island else ClTheme.palette)
    if (p.highContrast || p.nameMinContrast >= 8f) return null
    val a = readableNameColor(primary, island) ?: return null
    val b = readableNameColor(secondary, island) ?: a
    if (a == b) return null
    return Brush.horizontalGradient(listOf(a, b))
}

/** A role-coloured name: [base] style, solid [color] or the gradient. */
@Composable
fun RoleNameText(text: String, base: TextStyle, color: Color, primary: Color?, secondary: Color?, modifier: Modifier = Modifier, maxLines: Int = 1, island: Boolean = false) {
    val brush = remember(primary, secondary, island, ClTheme.palette) { roleNameBrush(primary, secondary, island) }
    if (brush == null) ClText(text, base, color = color, maxLines = maxLines, modifier = modifier)
    else androidx.compose.material3.Text(text, modifier, style = base.rn().copy(brush = brush), maxLines = maxLines, overflow = TextOverflow.Ellipsis)
}

/** Desktop `roleSwatchBackground`: a swatch dot / chip — 135° gradient when the role has one, else solid. */
fun roleSwatchBrush(primary: Color, secondary: Color?): Brush =
    if (secondary == null || secondary == primary) androidx.compose.ui.graphics.SolidColor(primary)
    else Brush.linearGradient(listOf(primary, secondary), start = androidx.compose.ui.geometry.Offset.Zero, end = androidx.compose.ui.geometry.Offset.Infinite)
