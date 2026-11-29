package chat.cipherline.nativeapp.ui

import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSelect
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdOption
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ExplicitActionFfi
import uniffi.cl_ffi.ExplicitLevelFfi
import uniffi.cl_ffi.ExplicitModeFfi
import uniffi.cl_ffi.ExplicitSettingsFfi
import uniffi.cl_ffi.ExplicitViewFfi

/**
 * Explicit images, the viewer's side (desktop components/explicit/, owner decision D3a). PRIVACY: nothing here classifies, decodes
 * or loads the model. A row reads the SENDER's label from its content (`explicitView` in the core, a pure function) and applies this
 * viewer's setting and the server's rule. The sender's labelling and the refusal of explicit shared pictures happen inside the core's
 * send / upload paths. `ExplicitWiringTest` fails if any file outside the allow-list mentions the sender-side calls.
 */
object Explicit {
    val copy by lazy { uniffi.cl_ffi.explicitCopy() }

    var settings by mutableStateOf(uniffi.cl_ffi.explicitDefaultSettings())
        private set

    /** Read the stored setting (the D3a baseline until the person changes something). Called by the signed-in app shell and the
     *  settings card, never from a row's composition. */
    fun reload() { runCatching { Core.engine.explicitSettings() }.onSuccess { settings = it } }

    fun update(next: ExplicitSettingsFfi) {
        settings = next
        runCatching { Core.engine.setExplicitSettings(next) }
    }

    /** Pictures this viewer tapped Show on, for this session only (desktop verdictCache `reveal`). */
    val revealed = mutableStateListOf<String>()
    fun reveal(key: String) { if (key !in revealed) { revealed.add(key); if (revealed.size > 500) revealed.removeAt(0) } }

    /**
     * How to draw a message's picture / sticker / GIF. An unlabelled row (every row from an older app, and every clean picture) never
     * crosses into the core: the label is a top-level `"explicit"` key.
     */
    fun view(contentJson: String, serverId: String?, channelId: String?): ExplicitViewFfi {
        if (!contentJson.contains("\"explicit\"")) return ExplicitViewFfi.SHOW
        val server = if (serverId != null) runCatching { Core.engine.explicitServerAction(serverId, channelId) }.getOrNull() else null
        return uniffi.cl_ffi.explicitView(contentJson, settings, serverId != null, server)
    }

    /** The server's rule for this channel is Block: the sender's device refuses an explicit picture at send (desktop `sendIsBlocked`). */
    fun sendBlocks(serverId: String?, channelId: String?): Boolean =
        serverId != null && runCatching { Core.engine.explicitServerAction(serverId, channelId) }.getOrNull() == uniffi.cl_ffi.ExplicitServerActionFfi.BLOCK

    /** The members' "rules in this channel" line, or null. */
    fun ruleLine(serverId: String?, channelId: String?): String? =
        if (serverId == null) null else runCatching { Core.engine.explicitRuleLine(serverId, channelId) }.getOrNull()
}

/**
 * Desktop `ExplicitGuard`: wraps chat media. Show = the content as is. Blur = the content blurred and inert under a calm
 * "Possibly explicit · Show" pill; a tap reveals it for this session. Block = an opaque "Explicit image hidden" cover, no Show; the
 * content underneath keeps the box's size and is never visible. Neutral tone, never red. Below Android 12 there is no blur, so a
 * blurred picture is fully covered (still with Show).
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ExplicitGuard(view: ExplicitViewFfi, key: String, noun: String, modifier: Modifier = Modifier, onLongPress: (() -> Unit)? = null, content: @Composable () -> Unit) {
    if (view == ExplicitViewFfi.SHOW) { content(); return }
    val revealed = key in Explicit.revealed
    if (view == ExplicitViewFfi.BLUR && revealed) { content(); return }
    val canBlur = Build.VERSION.SDK_INT >= 31
    val blocked = view == ExplicitViewFfi.BLOCK
    val shape = RoundedCornerShape(12.dp)
    Box(modifier.clipToBounds(), contentAlignment = Alignment.Center) {
        // The content: blurred (or invisible) and never touched: the cover above takes its taps.
        Box(
            Modifier
                .then(if (canBlur && !blocked) Modifier.blur(26.dp).graphicsLayer { scaleX = 1.08f; scaleY = 1.08f } else Modifier.graphicsLayer { alpha = 0f })
                .semantics { contentDescription = "" },
        ) { content() }
        // The cover takes every tap (so the lightbox / sticker sheet underneath never opens) but not drags: the chat still scrolls, and
        // a long-press still opens the message menu.
        val none = remember { MutableInteractionSource() }
        if (blocked) {
            Box(Modifier.matchParentSize().background(Cl.Colors.raise, shape).combinedClickable(interactionSource = none, indication = null, onClick = {}, onLongClick = onLongPress).semantics { contentDescription = Explicit.copy.blockedLabel }, contentAlignment = Alignment.Center) {
                Row(Modifier.padding(8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    ClIcon(ClIcons.Hide, 14.dp, Cl.Colors.muted)
                    ClText(Explicit.copy.blockedLabel, Cl.Roles.caption, ClTone.Secondary)
                }
            }
        } else {
            Box(
                Modifier.matchParentSize()
                    .background(if (canBlur) androidx.compose.ui.graphics.Color.Black.copy(alpha = 0.18f) else Cl.Colors.raise, shape)
                    .semantics { role = Role.Button; contentDescription = "${Explicit.copy.showLabel} $noun. ${Explicit.copy.show}" }
                    .combinedClickable(onClick = { Explicit.reveal(key) }, onLongClick = onLongPress),
                contentAlignment = Alignment.Center,
            ) {
                Row(
                    Modifier.padding(8.dp).background(Cl.Colors.raise, RoundedCornerShape(50)).border(1.dp, Cl.Colors.border, RoundedCornerShape(50)).padding(horizontal = 12.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    ClIcon(ClIcons.Eye, 14.dp, Cl.Colors.text)
                    ClText(Explicit.copy.showLabel, Cl.Roles.caption, ClTone.Body)
                    ClText("·", Cl.Roles.caption, ClTone.Tertiary)
                    ClText(Explicit.copy.show, Cl.Roles.caption, ClTone.Body)
                }
            }
        }
    }
}

/** Settings > Privacy & Safety > "Explicit images" (desktop `ExplicitBlurSettings.tsx`, same rows, same words). */
@Composable
fun ExplicitImagesCard() {
    LaunchedEffect(Unit) { Explicit.reload() }
    val c = Explicit.copy
    val s = Explicit.settings
    val on = s.mode != ExplicitModeFfi.OFF
    SdCard(c.settingsTitle, info = c.settingsIntro) {
        SdRow(c.whereTitle, icon = ClIcons.Hide, tone = if (on) SdTone.Lume else SdTone.Dim, info = c.whereDetail, first = true, stacked = true, control = {
            ClSelect(s.mode, { Explicit.update(s.copy(mode = it)) },
                listOf(SdOption(ExplicitModeFfi.OFF, c.modeOff), SdOption(ExplicitModeFfi.SERVERS, c.modeServers), SdOption(ExplicitModeFfi.EVERYWHERE, c.modeEverywhere)),
                "Where to check for explicit images", Modifier.fillMaxWidth())
        })
        SdRow(c.actionTitle, icon = ClIcons.Lock, tone = if (on) SdTone.Lume else SdTone.Dim, info = c.actionDetail, stacked = true, enabled = on, control = {
            ClSelect(s.action, { Explicit.update(s.copy(action = it)) },
                listOf(SdOption(ExplicitActionFfi.BLUR, c.actionBlur), SdOption(ExplicitActionFfi.BLOCK, c.actionBlock)),
                "What to do with explicit images", Modifier.fillMaxWidth(), enabled = on)
        })
        SdRow(c.levelTitle, icon = ClIcons.Sliders, tone = if (on) SdTone.Lume else SdTone.Dim, info = c.levelDetail, stacked = true, enabled = on, control = {
            ClSelect(s.level, { Explicit.update(s.copy(level = it)) },
                listOf(SdOption(ExplicitLevelFfi.STANDARD, c.levelStandard), SdOption(ExplicitLevelFfi.STRICT, c.levelStrict)),
                "Blur sensitivity", Modifier.fillMaxWidth(), enabled = on)
        })
    }
}

/**
 * The one-time "Explicit-image blur isn't working on this device" notice (desktop `useExplicitUnavailableNotice`): the core emits it
 * at most once per device, when a sender-side check could not run. Mounted once by the app shell.
 */
@Composable
fun ExplicitUnavailableNotice() {
    LaunchedEffect(Unit) {
        Explicit.reload()   // the setting is per account database: re-read on every sign-in
        Core.events.collect { ev ->
            if (ev is EngineEventFfi.Live && ev.name == Explicit.copy.unavailableEvent) InAppBanner.show("explicit-blur-unavailable", Explicit.copy.settingsTitle, Explicit.copy.unavailableNotice, null)
        }
    }
}
