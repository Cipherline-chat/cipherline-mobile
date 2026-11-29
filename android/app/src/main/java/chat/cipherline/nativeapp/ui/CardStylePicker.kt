package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.clickable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selectableGroup
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIconPath
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSectionLabel
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.rn
import uniffi.cl_ffi.CardChoiceFfi
import uniffi.cl_ffi.CardFfi

/** A styled card (rounded box, a stripe down its left edge, two text lines): the composer's Styles key and menu glyph. */
val CardStyleIcon = ClIconData(listOf(
    ClIconPath("M5 5L19 5C20.105 5 21 5.895 21 7L21 17C21 18.105 20.105 19 19 19L5 19C3.895 19 3 18.105 3 17L3 7C3 5.895 3.895 5 5 5Z", false, true),
    ClIconPath("M7 9L7 15", false, true),
    ClIconPath("M10.5 10L17 10M10.5 14L15 14", false, true),
))

/**
 * The card style the message being written carries (desktop composerCardStyle.ts): a deliberate, PER-MESSAGE choice that
 * resets after the send (like the font). While editing, it starts as the message's own style and is sent only if changed
 * ([touched]: desktop cardStyleEditField).
 */
@Stable
class ComposerCardState {
    /** Canonical style JSON, or null = plain. */
    var style by mutableStateOf<String?>(null)
        private set
    /** The resolved card the composer draws (the SAME renderer as the posted row). */
    var preview by mutableStateOf<CardFfi?>(null)
        private set
    var touched by mutableStateOf(false)
    /** The pre-edit choice, put back when an edit is cancelled (desktop preEditCardRef). */
    private var beforeEdit: String? = null

    fun set(json: String?, conversationId: String, touch: Boolean = true) {
        style = json
        preview = json?.let { runCatching { Core.engine.cardStylePreview(it, conversationId) }.getOrNull() }
        if (touch) touched = true
    }
    fun startEdit(own: String?, conversationId: String) { beforeEdit = style; set(own, conversationId, touch = false); touched = false }
    fun cancelEdit(conversationId: String) { set(beforeEdit, conversationId, touch = false); touched = false; beforeEdit = null }
    fun clear() { style = null; preview = null; touched = false; beforeEdit = null }
}

/**
 * "Style this message": None, desktop's templates and the user's "My styles", as a two-column grid of even tiles. Each
 * tile is the REAL card (static) holding a short sample message, so its stripe, gradient, alignment and text colour show;
 * the name sits under it. Styles are created and edited on desktop; the phone only picks one.
 *
 * [sample]: the text to preview in the tiles (the draft being written, or the message being restyled); blank = each
 * template's own sample.
 */
@Composable
fun CardStylePickerSheet(conversationId: String, current: String?, title: String = "Style this message", sample: String? = null, onPick: (String?) -> Unit, onDismiss: () -> Unit) {
    val choices = remember(conversationId) { runCatching { Core.engine.cardStyleChoices(conversationId) }.getOrNull() }
    val own = remember(sample) { sample?.let(::sampleOf) }
    val haptics = LocalHapticFeedback.current
    chat.cipherline.nativeapp.design.ClSheet(onDismiss = onDismiss) { closer ->
        val maxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.8f).dp
        fun pick(json: String?) = closer.click { haptics.performHapticFeedback(HapticFeedbackType.SegmentTick); onPick(json) }()
        Column(
            Modifier.fillMaxWidth().heightIn(max = maxH).verticalScroll(rememberScrollState()).navigationBarsPadding()
                .padding(horizontal = 16.dp).padding(bottom = 16.dp).semantics { selectableGroup() },
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                ClText(title, Cl.Roles.modalTitle)
                ClText("For this message only.", Cl.Roles.caption, ClTone.Secondary)
            }
            if (choices == null || !choices.allowed) {
                ClText(choices?.reason ?: "Styles aren’t available here.", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.padding(vertical = 12.dp))
                return@ClSheet
            }
            NoneTile(own, current == null) { pick(null) }
            // One tile height for every card in the sheet (the tallest card chrome + the sample's lines), so rows are even.
            val density = LocalDensity.current
            val chrome = remember(choices) {
                (choices.templates + choices.library).maxOfOrNull { c -> c.card?.let { it.padV * 2 + it.borderWidths.let { b -> if (b.size == 4) b[0] + b[2] else 0f } } ?: 0f } ?: 0f
            }
            // From the 15 sp body size (line heights keep their ratio to it): Android 14's non-linear font scaling grows a
            // 15 sp line more than a bigger sp value would, so a summed sp block would come out short.
            val tileH = with(density) { chrome.dp + 15.sp.toDp() * ((21.5f + 2 * 20.5f) / 15f) + 6.dp }
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                // Two columns, or one when a column would be too narrow for the text size (large font / narrow screen).
                val cols = if (maxWidth / LocalDensity.current.fontScale < 280.dp) 1 else 2
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(Modifier.padding(top = 4.dp)) { ClSectionLabel("Templates", padded = false) }
                    StyleGrid(choices.templates, cols, tileH, current, own, ::pick)
                    Box(Modifier.padding(top = 8.dp)) { ClSectionLabel("My styles", padded = false) }
                    if (choices.library.isEmpty()) ClText("Created on desktop — Settings → Message styles", Cl.Roles.caption, ClTone.Tertiary)
                    else StyleGrid(choices.library, cols, tileH, current, own, ::pick)
                }
            }
        }
    }
}

private fun sameStyle(current: String?, c: CardChoiceFfi) = current != null && current == c.styleJson

/** The sample a tile holds: an optional title line (21.5 sp) and up to two body lines (20.5 sp; three without a title). */
private data class Sample(val heading: String?, val body: String)

/** Each template's own little message (its purpose at a glance); "My styles" use a neutral one. */
private fun templateSample(id: String): Sample = when (id) {
    "rules" -> Sample("Server rules", "Be kind to all.")
    "announcement" -> Sample("Big news", "v2 is live!")
    "info" -> Sample("How to join", "Tap the link.")
    "welcome" -> Sample("Welcome!", "Say hi!")
    "notice" -> Sample("Heads up", "Down at 9 PM.")
    "event" -> Sample("Game night", "Friday · 8 PM")
    "success" -> Sample("Deployed", "All green.")
    "failure" -> Sample("Build failed", "3 tests broke.")
    else -> Sample("Hello there", "How it looks.")
}

/** The user's own text as a sample: a leading `#` line becomes the title, the next lines the body (markers dropped). */
private fun sampleOf(text: String): Sample? {
    val lines = text.lineSequence().map { it.trim() }.filter { it.isNotEmpty() }.take(4).map { l ->
        listOf("**", "__", "~~", "||", "`").fold(l) { acc, m -> acc.replace(m, "") }.take(120)
    }.toList()
    if (lines.isEmpty()) return null
    val first = lines[0]
    return if (first.startsWith("#") || first.startsWith("-# ")) {
        val h = first.trimStart('#', '-').trim()
        Sample(h.ifEmpty { null }, lines.drop(1).joinToString("\n"))
    } else Sample(null, lines.joinToString("\n"))
}

@Composable
private fun StyleGrid(items: List<CardChoiceFfi>, cols: Int, tileH: Dp, current: String?, own: Sample?, onPick: (String?) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        for (row in items.chunked(cols)) Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            for (c in row) StyleTile(c, tileH, sameStyle(current, c), own ?: templateSample(c.id), Modifier.weight(1f)) { onPick(c.styleJson) }
            repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
        }
    }
}

private val TileShape = RoundedCornerShape(16.dp)

/**
 * The lume selection ring (2 dp, 4 dp clear of the card) and its check badge; the same frame for every tile. Nothing
 * clips the card (its glow may spill into the gaps); only the press ripple is clipped to the tile.
 */
@Composable
private fun SelectFrame(on: Boolean, label: String, hint: String, modifier: Modifier, onClick: () -> Unit, content: @Composable () -> Unit) {
    // One node for TalkBack (label, radio role, selected, click); the ripple is drawn by an overlay clipped to the tile.
    val press = remember { MutableInteractionSource() }
    Box(
        modifier.semantics(mergeDescendants = true) { contentDescription = if (hint.isEmpty()) label else "$label. $hint"; role = Role.RadioButton; selected = on }
            .clickable(interactionSource = press, indication = null, onClick = onClick),
    ) {
        Box(Modifier.border(2.dp, if (on) Cl.Colors.lume else Color.Transparent, TileShape).padding(6.dp)) { content() }
        Box(Modifier.matchParentSize().clip(TileShape).indication(press, LocalIndication.current))
        if (on) Box(
            Modifier.align(Alignment.TopEnd).offset(x = 4.dp, y = (-4).dp).size(20.dp).background(Cl.Colors.lume, CircleShape),
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Check, 14.dp, Cl.Colors.onLume) }
    }
}

/** One style: the real card, static, filling an even tile, a sample message inside; its name under it. */
@Composable
private fun StyleTile(c: CardChoiceFfi, tileH: Dp, on: Boolean, sample: Sample, modifier: Modifier, onClick: () -> Unit) {
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        SelectFrame(on, c.label, c.hint, Modifier.fillMaxWidth(), onClick) {
            // Static (no animation in a grid); no shadow frame: the tile is the frame, the glow may spill into the gaps.
            MessageCard(c.card?.copy(animation = null, reach = emptyList()), Modifier.fillMaxWidth().height(tileH)) {
                SampleText(sample, Modifier.fillMaxSize())
            }
        }
        ClText(
            c.label, Cl.Roles.rowSub, color = if (on) Cl.Colors.lume else Cl.Colors.muted, maxLines = 2,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 6.dp).clearAndSetSemantics { },
        )
    }
}

/** "None": a compact, full-width tile with the sample as a plain message (dashed outline = no card). */
@Composable
private fun NoneTile(own: Sample?, on: Boolean, onClick: () -> Unit) {
    SelectFrame(on, "None", "A plain message", Modifier.fillMaxWidth(), onClick) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 44.dp)
                .drawBehind {
                    val r = 10.dp.toPx(); val w = 1.dp.toPx()
                    drawRoundRect(Cl.Colors.border, topLeft = Offset(w / 2, w / 2), size = Size(size.width - w, size.height - w), cornerRadius = CornerRadius(r),
                        style = Stroke(w, pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 3.dp.toPx()))))
                }
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ClText("None", Cl.Roles.rowTitle, color = if (on) Cl.Colors.lume else Cl.Colors.text)
            val plain = own?.let { listOfNotNull(it.heading, it.body.takeIf { b -> b.isNotEmpty() }).joinToString(" ") } ?: "A plain message"
            ClText(plain, Cl.Roles.body, ClTone.Secondary, maxLines = 1, modifier = Modifier.weight(1f))
        }
    }
}

/** The sample inside a card: the card's ink (text colour, alignment, title alignment, spacing, glow), centred vertically. */
@Composable
private fun SampleText(s: Sample, modifier: Modifier) {
    val ink = LocalCardInk.current
    val ink0 = ink?.color ?: Cl.Colors.text
    val body = withCardInk(SampleBody, ink)
    val headAlign = ink?.headingAlign ?: ink?.align ?: TextAlign.Start
    Column(modifier, verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.CenterVertically)) {
        if (s.heading != null) Text(
            s.heading, Modifier.fillMaxWidth(), color = ink0, maxLines = 1, overflow = TextOverflow.Ellipsis,
            style = body.copy(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(600), lineHeight = 21.5.sp, textAlign = headAlign),
        )
        if (s.body.isNotEmpty()) Text(
            s.body, Modifier.fillMaxWidth(), color = ink0.copy(alpha = if (ink?.color != null) 0.92f else 0.86f),
            maxLines = if (s.heading != null) 2 else 3, overflow = TextOverflow.Ellipsis, style = body,
        )
    }
}

/** The row's body text (ThreadScreen BodyStyle), so a tile reads like the posted message. */
private val SampleBody = Cl.Roles.body.copy(lineHeight = 20.5.sp).rn()
