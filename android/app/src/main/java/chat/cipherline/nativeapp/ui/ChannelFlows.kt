package chat.cipherline.nativeapp.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.MutableStateFlow

// The channel-flows kit (docs/design/channel-flows.md): settings-style pages for creating and editing
// channels, categories and dividers on a phone. Save model, used everywhere:
//   a CHOICE applies on tap (optimistic) and says so with Undo;
//   TYPING gets a focused editor with Save above the keyboard;
//   the advanced permission matrix is a draft with a sticky "N changes · Save" bar;
//   destructive actions confirm in plain words.

/** Cross-screen asks: the server menu (ServersScreen top level) opens Organise in the server's column. */
internal object ChannelFlowsNav { val organise = MutableStateFlow<String?>(null) }

/** One snackbar for the whole app (hosted by MainActivity): "Saved · Undo", "Created #x · Create another". */
internal object FlowSnack {
    class Snack(val text: String, val action: String?, val onAction: (() -> Unit)?, val seq: Long)
    val current = MutableStateFlow<Snack?>(null)
    private var seq = 0L
    fun show(text: String, action: String? = null, onAction: (() -> Unit)? = null) { current.value = Snack(text, action, onAction, ++seq) }
    fun dismiss() { current.value = null }
}

/** Draws [FlowSnack] above the keyboard / gesture bar, over every page. */
@Composable
fun FlowSnackHost() {
    val s by FlowSnack.current.collectAsState()
    val still = LocalReduceMotion.current
    LaunchedEffect(s?.seq) {
        val now = s ?: return@LaunchedEffect
        delay(if (now.action != null) 6000 else 3500)
        if (FlowSnack.current.value?.seq == now.seq) FlowSnack.dismiss()
    }
    Box(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars).only(WindowInsetsSides.Bottom)).padding(bottom = 84.dp, start = 12.dp, end = 12.dp), contentAlignment = Alignment.BottomCenter) {
        AnimatedVisibility(s != null, enter = if (still) fadeIn() else fadeIn() + slideInVertically { it / 2 }, exit = if (still) fadeOut() else fadeOut() + slideOutVertically { it / 2 }) {
            val snack = s ?: return@AnimatedVisibility
            Row(
                Modifier.widthIn(max = 520.dp).fillMaxWidth().swipeAwayNotice({ FlowSnack.dismiss() }, snack.seq).background(Cl.Colors.raise, RoundedCornerShape(14.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp))
                    .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }
                    .padding(start = 16.dp, end = 6.dp).heightIn(min = 52.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ClText(snack.text, Cl.Roles.bodySm, modifier = Modifier.weight(1f).padding(vertical = 10.dp))
                if (snack.action != null) ClButton(snack.action, { FlowSnack.dismiss(); snack.onAction?.invoke() }, variant = ClButtonVariant.Link)
            }
        }
    }
}

/**
 * A full page: top bar, a scrolling body, and an optional bottom bar that rides ABOVE the keyboard
 * (the page pads for the IME or the gesture bar, whichever is taller).
 */
@Composable
internal fun FlowPage(
    title: String,
    subtitle: String? = null,
    onBack: () -> Unit,
    right: (@Composable () -> Unit)? = null,
    bottomBar: (@Composable () -> Unit)? = null,
    scroll: Boolean = true,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars).only(WindowInsetsSides.Bottom))) {
        ClTopBar(title, subtitle, onBack = onBack, right = right)
        Column(
            Modifier.weight(1f).fillMaxWidth().then(if (scroll) Modifier.verticalScroll(rememberScrollState()) else Modifier).padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
            content = content,
        )
        if (bottomBar != null) Column(Modifier.fillMaxWidth().background(Cl.Colors.abyss)) {
            Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
            Box(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp)) { bottomBar() }
        }
    }
}

/** A titled group of rows (settings-style card). */
@Composable
internal fun FlowGroup(title: String? = null, footer: String? = null, danger: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth()) {
        if (title != null) ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 6.dp, bottom = 6.dp).semantics { heading() })
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(Cl.Colors.deep).border(1.dp, if (danger) Cl.Colors.flash.copy(alpha = 0.35f) else Cl.Colors.border, RoundedCornerShape(16.dp)), content = content)
        if (footer != null) ClText(footer, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 6.dp, end = 6.dp, top = 6.dp))
    }
}

@Composable
private fun RowSep(first: Boolean) { if (!first) Box(Modifier.padding(start = 14.dp).fillMaxWidth().height(1.dp).background(Cl.Colors.border.copy(alpha = 0.6f))) }

/**
 * Owner 2026-11-16 ("most things in there don't need a description"): rows are titles only; an (i)
 * opens the explanation only where a consequence can't be guessed from the title.
 */
@Composable
internal fun InfoDot(title: String, text: String) {
    var open by remember { mutableStateOf(false) }
    Box(Modifier.size(40.dp).clip(CircleShape).clickable(onClickLabel = "What is $title?") { open = true }.semantics { contentDescription = "About $title" }, contentAlignment = Alignment.Center) {
        ClIcon(ClIcons.Info, 16.dp, Cl.Colors.faint)
    }
    if (open) androidx.compose.ui.window.Dialog(onDismissRequest = { open = false }) {
        Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(18.dp)).padding(18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(title, Cl.Roles.modalTitle)
            ClText(text, Cl.Roles.bodySm, ClTone.Secondary)
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) { ClButton("Got it", { open = false }, variant = ClButtonVariant.Link) }
        }
    }
}

/** A small uppercase section label with an optional trailing control (an (i)). */
@Composable
internal fun FlowLabel(text: String, trailing: (@Composable () -> Unit)? = null) {
    Row(Modifier.fillMaxWidth().heightIn(min = 24.dp).padding(start = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        ClText(text, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.weight(1f, fill = false).semantics { heading() })
        trailing?.invoke()
    }
}

/** A settings row: icon · title (+ sub) · current value · chevron. 48 dp min, the whole row taps. */
@Composable
internal fun FlowItem(
    title: String,
    value: String? = null,
    sub: String? = null,
    icon: ClIconData? = null,
    first: Boolean = false,
    danger: Boolean = false,
    chevron: Boolean = true,
    enabled: Boolean = true,
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    onClick: (() -> Unit)? = null,
) {
    RowSep(first)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp)
            .then(if (onClick != null && enabled) Modifier.clickable(onClickLabel = title, onClick = onClick) else Modifier)
            .semantics(mergeDescendants = true) { if (value != null) stateDescription = value }
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        leading?.invoke() ?: icon?.let { ClIcon(it, 20.dp, if (danger) Cl.Colors.flash else if (enabled) Cl.Colors.muted else Cl.Colors.faint) }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText(title, Cl.Roles.rowTitle, if (danger) ClTone.Careful else if (enabled) ClTone.Body else ClTone.Tertiary)
            if (sub != null) ClText(sub, Cl.Roles.rowSub, ClTone.Tertiary)
        }
        if (value != null) ClText(value, Cl.Roles.bodySm, ClTone.Secondary, maxLines = 1, modifier = Modifier.widthIn(max = 160.dp))
        trailing?.invoke()
        if (chevron && onClick != null) ClIcon(ClIcons.ChevronRight, 18.dp, Cl.Colors.faint)
    }
}

/** One choice of a single-select list: title + description, a check when picked. Applies on tap. */
@Composable
internal fun FlowChoice(title: String, sub: String? = null, selected: Boolean, first: Boolean = false, enabled: Boolean = true, icon: ClIconData? = null, onClick: () -> Unit) {
    RowSep(first)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp)
            .then(if (enabled) Modifier.clickable(onClick = onClick) else Modifier)
            .semantics(mergeDescendants = true) { role = Role.RadioButton; this.selected = selected }
            .padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        icon?.let { ClIcon(it, 20.dp, if (selected) Cl.Colors.lume else Cl.Colors.muted) }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText(title, Cl.Roles.rowTitle, if (!enabled) ClTone.Tertiary else if (selected) ClTone.Accent else ClTone.Body)
            if (sub != null) ClText(sub, Cl.Roles.rowSub, ClTone.Tertiary)
        }
        Box(Modifier.size(22.dp).clip(CircleShape).border(2.dp, if (selected) Cl.Colors.lume else Cl.Colors.border, CircleShape).background(if (selected) Cl.Colors.lume else Color.Transparent), contentAlignment = Alignment.Center) {
            if (selected) ClIcon(ClIcons.Check, 13.dp, Cl.Colors.onLume, strokeWidth = 3f)
        }
    }
}

/** A selectable chip (≥ 48 dp tall touch area). */
@Composable
internal fun FlowChip(label: String, selected: Boolean, enabled: Boolean = true, icon: ClIconData? = null, radio: Boolean = false, onClick: () -> Unit) {
    Box(Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(24.dp)).then(if (enabled) Modifier.clickable(onClick = onClick) else Modifier)
        .semantics(mergeDescendants = true) { role = if (radio) Role.RadioButton else Role.Checkbox; this.selected = selected }, contentAlignment = Alignment.Center) {
        Row(Modifier.background(if (selected) Cl.Colors.lumeTint else Cl.Colors.surface, RoundedCornerShape(18.dp))
            .border(if (selected) 1.5.dp else 1.dp, if (selected) Cl.Colors.lume else Cl.Colors.border, RoundedCornerShape(18.dp)).padding(horizontal = 12.dp, vertical = 7.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            icon?.let { ClIcon(it, 15.dp, if (selected) Cl.Colors.lume else Cl.Colors.muted) }
            ClText(label, Cl.Roles.label, if (!enabled && !selected) ClTone.Tertiary else if (selected) ClTone.Accent else ClTone.Secondary, maxLines = 1)
        }
    }
}

/**
 * The text field these pages use: auto-focus, keyboard action Done, optional multi-line and counter.
 * [counter] = "n/max" under it; [note] (accent) / [error] (red) replace the helper.
 */
@Composable
internal fun FlowField(
    value: String,
    onChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    label: String? = null,
    prefix: String? = null,
    helper: String? = null,
    note: String? = null,
    error: String? = null,
    counter: String? = null,
    multiline: Boolean = false,
    autoFocus: Boolean = false,
    capitalization: KeyboardCapitalization = KeyboardCapitalization.None,
    onDone: (() -> Unit)? = null,
) {
    val fr = remember { FocusRequester() }
    var focused by remember { mutableStateOf(false) }
    LaunchedEffect(autoFocus) { if (autoFocus) runCatching { delay(250); fr.requestFocus() } }
    val shape = RoundedCornerShape(14.dp)
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (label != null) ClText(label, Cl.Roles.fieldLabel, if (error != null) ClTone.Careful else if (focused) ClTone.Accent else ClTone.Secondary)
        Row(
            Modifier.fillMaxWidth().background(Cl.Colors.surface, shape)
                .border(if (focused) 1.5.dp else 1.dp, if (error != null) Cl.Colors.flash else if (focused) Cl.Colors.lume else Cl.Colors.border, shape)
                .heightIn(min = if (multiline) 104.dp else 52.dp)
                // A tap anywhere in the box focuses the field (a multi-line box is taller than its one-line text field: taps below it did nothing).
                .clickable(remember { androidx.compose.foundation.interaction.MutableInteractionSource() }, null) { runCatching { fr.requestFocus() } }
                .padding(horizontal = 14.dp, vertical = 13.dp),
            verticalAlignment = if (multiline) Alignment.Top else Alignment.CenterVertically,
        ) {
            if (prefix != null) ClText(prefix, Cl.Roles.fieldInput, ClTone.Tertiary, modifier = Modifier.padding(end = 4.dp))
            Box(Modifier.weight(1f)) {
                if (value.isEmpty()) ClText(placeholder, Cl.Roles.fieldInput, ClTone.Tertiary, maxLines = if (multiline) 3 else 1)
                BasicTextField(
                    value, onChange, singleLine = !multiline, minLines = 1,
                    textStyle = Cl.Roles.fieldInput.copy(color = Cl.Colors.text),
                    cursorBrush = SolidColor(Cl.Colors.lume),
                    keyboardOptions = KeyboardOptions(capitalization = capitalization, imeAction = if (multiline) ImeAction.Default else ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { onDone?.invoke() }),
                    modifier = Modifier.fillMaxWidth().focusRequester(fr).onFocusChanged { focused = it.isFocused }
                        .semantics { if (label == null) contentDescription = placeholder },
                )
            }
        }
        val msg = error ?: note ?: helper
        if (msg != null || counter != null) Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText(msg ?: "", Cl.Roles.fieldNote, if (error != null) ClTone.Careful else if (note != null) ClTone.Accent else ClTone.Tertiary, modifier = Modifier.weight(1f))
            if (counter != null) ClText(counter, Cl.Roles.fieldNote, ClTone.Tertiary)
        }
    }
}

/**
 * A focused "edit one text value" page (rename, topic, label): the field is focused, Save rides above
 * the keyboard, keyboard Done saves, Back with edits asks "Discard changes?". [save] returns an error
 * message or null; the page closes on success.
 */
@Composable
internal fun FlowTextEditPage(
    title: String,
    subtitle: String?,
    initial: String,
    placeholder: String,
    onDismiss: () -> Unit,
    onDirty: (Boolean) -> Unit = {},
    prefix: String? = null,
    helper: String? = null,
    multiline: Boolean = false,
    maxLen: Int = 50,
    allowEmpty: Boolean = false,
    transform: (String) -> String = { it },
    noteFor: (raw: String, kept: String) -> String? = { _, _ -> null },
    errorFor: (String) -> String? = { null },
    save: suspend (String) -> String?,
) {
    var text by remember { mutableStateOf(initial) }
    var note by remember { mutableStateOf<String?>(null) }
    var serverError by remember { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val trimmed = text.trim()
    val localError = errorFor(trimmed)
    val dirty = trimmed != initial.trim()
    val can = dirty && !saving && localError == null && (allowEmpty || trimmed.isNotEmpty())
    val leave = rememberDiscardGuard(dirty, onDirty, onDismiss)
    fun submit() {
        if (!can) return
        scope.launch {
            saving = true; serverError = null
            val err = save(trimmed)
            saving = false
            if (err == null) { onDirty(false); onDismiss() } else serverError = err
        }
    }
    FlowPage(title, subtitle, onBack = leave, bottomBar = {
        ClButton(if (saving) "Saving…" else "Save", { submit() }, Modifier.fillMaxWidth(), enabled = can, loading = saving, fullWidth = true)
    }) {
        FlowField(
            text, { raw -> val kept = transform(raw).take(maxLen); note = noteFor(raw, kept); text = kept; serverError = null },
            placeholder, prefix = prefix, helper = helper, note = note, error = serverError ?: localError,
            counter = "${text.length}/$maxLen", multiline = multiline, autoFocus = true, onDone = { submit() },
        )
    }
}


/** A bottom confirm sheet for destructive actions: what happens, in words, then the red button. */
@Composable
internal fun FlowConfirmSheet(title: String, message: String, confirm: String, hint: String? = null, onConfirm: () -> Unit, onDismiss: () -> Unit) {
    chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) { closer ->
        Column(Modifier.fillMaxWidth().padding(horizontal = 18.dp).padding(bottom = 18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(title, Cl.Roles.modalTitle)
            ClText(message, Cl.Roles.bodySm, ClTone.Secondary)
            hint?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
            Spacer(Modifier.height(4.dp))
            ClButton(confirm, { closer.close(); onConfirm() }, Modifier.fillMaxWidth(), variant = ClButtonVariant.Danger, fullWidth = true)
            ClButton("Cancel", { closer.close() }, Modifier.fillMaxWidth(), variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}

/** Header card of a settings hub: icon tile, big name, a line saying what it is and where. */
@Composable
internal fun FlowHeaderCard(name: String, line: String, icon: @Composable () -> Unit) {
    Row(Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(16.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(16.dp)).padding(14.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        Box(Modifier.size(52.dp).background(Cl.Colors.surface, RoundedCornerShape(14.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp)), contentAlignment = Alignment.Center) { icon() }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText(name, Cl.Roles.spaceTitle, maxLines = 2)
            ClText(line, Cl.Roles.rowSub, ClTone.Tertiary)
        }
    }
}

/** Spacer that keeps the last rows clear of the bottom bar / pill. */
@Composable
internal fun FlowEndSpace() = Spacer(Modifier.height(24.dp).width(1.dp))
