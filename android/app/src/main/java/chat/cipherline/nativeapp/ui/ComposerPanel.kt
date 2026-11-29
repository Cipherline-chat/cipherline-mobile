package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.bright
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons

/**
 * The composer's "^" panel (owner 2026-11-17: "instead of the paper clip icon it is a little up arrow that has the text
 * formatting stuff, as well as options for uploading attachments / taking a picture").
 *
 * The phone's take on desktop's FormatToolbar ("Aa ^" + the bar above the composer) merged with the old paperclip
 * sheet: a compact panel ABOVE the composer (never a full-height sheet, so the keyboard stays up and nothing jumps),
 * holding desktop's tools in desktop's groups — bold, italic, underline, strikethrough · link, bulleted list, numbered
 * list, quote · code, code block · spoiler, heading (level shown, each tap steps on) · message font · text size — and
 * the attach actions the paperclip had (photo or video, file, take photo, paste image). Tools act on the selection or,
 * with nothing selected, toggle for what is typed next (desktop composerFormat / the size picker), and are pressed when
 * on at the caret. Back and a tap on the feed close it; the arrow turns over while it is open.
 */
@Stable
class ComposerFormatState {
    var open by mutableStateOf(false)
    /** The message font picked for this message (desktop: per message, reset after a send). */
    var font by mutableStateOf<String?>(null)
    /** "font" / "size" while a picker replaces the tool rows. */
    var picker by mutableStateOf<String?>(null)
    /** The card style this message carries (msg-styles; desktop: per message, reset after a send). */
    val card = ComposerCardState()
    fun close() { open = false; picker = null }
}

/** The paperclip's replacement: a small up arrow that turns over while the panel is open (a dot when a font is set). */
@Composable
fun ComposerArrowButton(state: ComposerFormatState, shrugDeg: Float = 0f) {
    val reduce = chat.cipherline.nativeapp.design.LocalReduceMotion.current
    val turn by animateFloatAsState(if (state.open) 180f else 0f, if (reduce) tween(0) else tween(180), label = "arrow")
    Box(
        Modifier.size(44.dp).clip(CircleShape)
            .background(if (state.open) Cl.Colors.lumeTint else Color.Transparent)
            .semantics { contentDescription = if (state.open) "Hide formatting and attachments" else "Formatting and attachments"; role = Role.Button; selected = state.open }
            .clickable { if (state.open) state.close() else state.open = true },
        contentAlignment = Alignment.Center,
    ) {
        ClIcon(ClIcons.ChevronUp, 20.dp, if (state.open) Cl.Colors.lume else Cl.Colors.muted, modifier = Modifier.graphicsLayer { rotationZ = turn + shrugDeg })
        if (state.font != null || state.card.style != null) Box(Modifier.align(Alignment.TopEnd).padding(top = 9.dp, end = 9.dp).size(6.dp).background(Cl.Colors.glow, CircleShape))
    }
}

/** What the panel's attach row can do (null = not offered). */
class AttachActions(val onMedia: (() -> Unit)?, val onFiles: () -> Unit, val onCamera: () -> Unit, val onPasteImage: (() -> Unit)?)

private sealed class Tool(val id: String, val label: String) {
    class Glyph(id: String, label: String, val glyph: AnnotatedString) : Tool(id, label)
    class Icon(id: String, label: String, val icon: ClIconData) : Tool(id, label)
}

private fun g(text: String, style: SpanStyle = SpanStyle()) = buildAnnotatedString { pushStyle(style); append(text); pop() }

// Desktop TOOL_GROUPS, in order (FormatToolbar). Glyphs where the icon set has none.
private val ROW1 = listOf(
    Tool.Glyph("bold", "Bold", g("B", SpanStyle(fontWeight = FontWeight(800)))),
    Tool.Glyph("italic", "Italic", g("I", SpanStyle(fontStyle = FontStyle.Italic, fontWeight = FontWeight(600)))),
    Tool.Glyph("underline", "Underline", g("U", SpanStyle(textDecoration = TextDecoration.Underline, fontWeight = FontWeight(600)))),
    Tool.Glyph("strike", "Strikethrough", g("S", SpanStyle(textDecoration = TextDecoration.LineThrough, fontWeight = FontWeight(600)))),
    Tool.Icon("link", "Link", ClIcons.Link),
    Tool.Glyph("bullet", "Bulleted list", g("•≡", SpanStyle(fontWeight = FontWeight(700)))),
    Tool.Glyph("number", "Numbered list", g("1≡", SpanStyle(fontWeight = FontWeight(700)))),
)
private val ROW2 = listOf(
    Tool.Glyph("quote", "Quote", g("❝", SpanStyle(fontWeight = FontWeight(700)))),
    Tool.Glyph("code", "Code", g("</>", SpanStyle(fontFamily = Cl.Fonts.mono, fontSize = 0.82.em))),
    Tool.Glyph("codeBlock", "Code block", g("{ }", SpanStyle(fontFamily = Cl.Fonts.mono, fontSize = 0.82.em))),
    Tool.Icon("spoiler", "Spoiler", ClIcons.Hide),
    Tool.Glyph("heading", "Heading", g("H1", SpanStyle(fontWeight = FontWeight(800)))),
)

/**
 * The panel. [field] is the composer's own value (text + selection); [onEdit] applies a new one (text and selection).
 * Rendered by the composer above its text row.
 */
@Composable
fun ComposerPanel(state: ComposerFormatState, field: TextFieldValue, onEdit: (TextFieldValue) -> Unit, attach: AttachActions?, canFormat: Boolean = true, onStyles: (() -> Unit)? = null) {
    androidx.activity.compose.BackHandler(enabled = state.open) { if (state.picker != null) state.picker = null else state.close() }
    val sel = field.selection
    val active = remember(field.text, sel) { runCatching { uniffi.cl_ffi.formatActive(field.text, sel.min.toUInt(), sel.max.toUInt()) }.getOrNull() }
    fun apply(action: String) {
        val r = uniffi.cl_ffi.formatCompose(field.text, sel.min.toUInt(), sel.max.toUInt(), action)
        onEdit(TextFieldValue(r.value, TextRange(r.selStart.toInt(), r.selEnd.toInt())))
    }
    fun size(id: String?) {
        val r = uniffi.cl_ffi.formatSetSize(field.text, sel.min.toUInt(), sel.max.toUInt(), id)
        onEdit(TextFieldValue(r.value, TextRange(r.selStart.toInt(), r.selEnd.toInt())))
    }
    val shape = RoundedCornerShape(14.dp)
    Column(
        Modifier.fillMaxWidth().padding(bottom = 6.dp).clip(shape).background(Cl.Colors.deep).border(1.5.dp, Cl.Colors.border, shape).padding(4.dp)
            .semantics { contentDescription = "Formatting and attachments" },
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        when (state.picker) {
            "font" -> FontPicker(state) { state.font = it; state.picker = null }
            "size" -> SizePicker(active?.size ?: "normal") { size(it); state.picker = null }
            else -> if (canFormat) {
                Row(Modifier.fillMaxWidth()) { for (t in ROW1) ToolKey(t, active, Modifier.weight(1f)) { apply(t.id) } }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    for (t in ROW2) ToolKey(t, active, Modifier.weight(1f)) { apply(t.id) }
                    val fontLabel = uniffi.cl_ffi.messageFontOptions().firstOrNull { it.id == state.font }?.label ?: "Default"
                    PickerKey("Aa", "Message font: $fontLabel", state.font != null, Modifier.weight(1f)) { state.picker = "font" }
                    val sz = active?.size ?: "normal"
                    PickerKey(buildAnnotatedString { pushStyle(SpanStyle(fontSize = 0.72.em)); append("A"); pop(); append("A") }, "Text size: ${sizeLabel(sz)}", sz != "normal", Modifier.weight(1f)) { state.picker = "size" }
                }
            }
        }
        if ((attach != null || onStyles != null) && state.picker == null) {
            Box(Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 2.dp).height(1.dp).background(Cl.Colors.border))
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                if (attach != null) {
                    attach.onMedia?.let { AttachKey(ClIcons.Image, "Photo or video", Modifier.weight(1f)) { state.close(); it() } }
                    AttachKey(ClIcons.Attach, if (attach.onMedia != null) "File" else "Photo or file", Modifier.weight(1f)) { state.close(); attach.onFiles() }
                    AttachKey(ClIcons.Camera, "Take photo", Modifier.weight(1f)) { state.close(); attach.onCamera() }
                } else repeat(3) { Box(Modifier.weight(1f)) }   // editing: only Styles applies; it keeps its slot in the row
                // Owner 2026-11-18: "Styles" sits right of Take photo (the row is four wide). Where styling is not allowed
                // (a server channel without Style Messages, or styles Off) the key is not offered.
                if (onStyles != null) AttachKey(CardStyleIcon, "Styles", Modifier.weight(1f), on = state.card.style != null) { state.close(); onStyles() }
                else if (attach != null) Box(Modifier.weight(1f))
                attach?.onPasteImage?.let { AttachKey(ClIcons.Copy, "Paste image", Modifier.weight(1f)) { state.close(); it() } }
            }
        }
    }
}

private fun sizeLabel(id: String) = when (id) { "small" -> "Small"; "large" -> "Large"; "mixed" -> "Mixed"; else -> "Normal" }

@Composable
private fun ToolKey(t: Tool, active: uniffi.cl_ffi.FormatActiveFfi?, modifier: Modifier, onClick: () -> Unit) {
    val on = active?.actions?.contains(t.id) == true
    val tint = if (on) Cl.Colors.lume else Cl.Colors.muted
    // The heading key shows the level at the caret; each tap steps on (# -> ## -> ### -> none).
    val headingLevel = if (t.id == "heading" && on) active?.headingLevel?.toInt() ?: 1 else 1
    Box(
        modifier.height(48.dp).padding(2.dp).clip(RoundedCornerShape(9.dp)).background(if (on) Cl.Colors.lumeTint else Color.Transparent)
            .semantics { contentDescription = t.label; role = Role.Button; selected = on }
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        when (t) {
            is Tool.Icon -> ClIcon(t.icon, 18.dp, tint)
            is Tool.Glyph -> androidx.compose.material3.Text(
                if (t.id == "heading") g("H$headingLevel", SpanStyle(fontWeight = FontWeight(800))) else t.glyph,
                style = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 16.sp, lineHeight = 18.sp), color = tint, maxLines = 1,
            )
        }
    }
}

@Composable
private fun PickerKey(text: Any, label: String, on: Boolean, modifier: Modifier, onClick: () -> Unit) {
    Box(
        modifier.height(48.dp).padding(2.dp).clip(RoundedCornerShape(9.dp)).background(if (on) Cl.Colors.lumeTint else Color.Transparent)
            .semantics { contentDescription = label; role = Role.Button }.clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            val st = TextStyle(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(600), fontSize = 15.sp, lineHeight = 17.sp)
            if (text is AnnotatedString) androidx.compose.material3.Text(text, style = st, color = if (on) Cl.Colors.lume else Cl.Colors.muted)
            else androidx.compose.material3.Text(text.toString(), style = st, color = if (on) Cl.Colors.lume else Cl.Colors.muted)
            ClIcon(ClIcons.ChevronDown, 10.dp, Cl.Colors.faint)
        }
    }
}

@Composable
private fun RowScope.AttachKey(icon: ClIconData, label: String, modifier: Modifier, on: Boolean = false, onClick: () -> Unit) {
    Column(
        modifier.height(52.dp).clip(RoundedCornerShape(9.dp)).background(if (on) Cl.Colors.lumeTint else Color.Transparent)
            .semantics(mergeDescendants = true) { contentDescription = if (on) "$label, a style is set for this message" else label; role = Role.Button; selected = on }.clickable(onClick = onClick).padding(top = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        ClIcon(icon, 18.dp, if (on) Cl.Colors.lume else Cl.Colors.text)
        androidx.compose.material3.Text(label, style = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 10.5.sp, lineHeight = 12.sp), color = if (on) Cl.Colors.lume else Cl.Colors.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** Desktop's "Message font" menu: each face named in itself; the whole message (Default = no field). */
@Composable
private fun FontPicker(state: ComposerFormatState, onPick: (String?) -> Unit) {
    val opts = remember { uniffi.cl_ffi.messageFontOptions() }
    PickerHeader("Message font") { state.picker = null }
    for (row in opts.chunked(4)) Row(Modifier.fillMaxWidth()) {
        for (o in row) {
            val on = o.id == state.font
            Column(
                Modifier.weight(1f).height(52.dp).padding(2.dp).clip(RoundedCornerShape(9.dp)).background(if (on) Cl.Colors.lumeTint else Color.Transparent)
                    .semantics(mergeDescendants = true) { contentDescription = "${o.label}, ${o.hint}"; selected = on; role = Role.RadioButton }.clickable { onPick(o.id) },
                horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
            ) {
                androidx.compose.material3.Text(o.label, style = TextStyle(fontFamily = MessageFonts.family(o.id) ?: Cl.Fonts.nunito, fontSize = (12.5f * MessageFonts.adjust(o.id)).sp, lineHeight = 18.sp), color = if (on) Cl.Colors.lume else Cl.Colors.text, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(horizontal = 2.dp))
            }
        }
        repeat(4 - row.size) { Box(Modifier.weight(1f)) }
    }
}

/** Desktop's "Text size" menu: the selection, or what is typed next. */
@Composable
private fun SizePicker(current: String, onPick: (String?) -> Unit) {
    val opts = remember { uniffi.cl_ffi.messageSizeOptions() }
    PickerHeader("Text size · the selected text, or what you type next") { onPick(if (current == "normal" || current == "mixed") null else current) }
    Row(Modifier.fillMaxWidth()) {
        for (o in opts) {
            val on = (o.id ?: "normal") == current
            Column(
                Modifier.weight(1f).height(60.dp).padding(2.dp).clip(RoundedCornerShape(9.dp)).background(if (on) Cl.Colors.lumeTint else Color.Transparent)
                    .semantics(mergeDescendants = true) { contentDescription = "${o.label}, ${o.hint}"; selected = on; role = Role.RadioButton }.clickable { onPick(o.id) },
                horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
            ) {
                androidx.compose.material3.Text(o.label, style = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = (15f * o.scale).sp, lineHeight = (15f * o.scale * 1.2f).sp), color = if (on) Cl.Colors.lume else Cl.Colors.text, maxLines = 1)
                androidx.compose.material3.Text(o.hint, style = TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 10.5.sp, lineHeight = 13.sp), color = Cl.Colors.faint, maxLines = 1)
            }
        }
    }
}

@Composable
private fun PickerHeader(title: String, onBack: () -> Unit) {
    Row(Modifier.fillMaxWidth().height(36.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(36.dp).clip(CircleShape).semantics { contentDescription = "Back to formatting" }.clickable(onClick = onBack), contentAlignment = Alignment.Center) {
            ClIcon(ClIcons.ChevronLeft, 16.dp, Cl.Colors.muted)
        }
        androidx.compose.material3.Text(title.uppercase(), style = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 10.5.sp, letterSpacing = 0.08.em), color = Cl.Colors.faint, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/**
 * The composer's own text, styled in place (the phone's answer to desktop's WYSIWYG box): what the markup MEANS is
 * drawn — bold is bold, a spoiler shaded, code in mono, a size span at its size — while the syntax characters stay
 * visible but faint, so the caret, selection and keyboard behave exactly as in any text field (identity offsets).
 */
class FormatVisual(private val font: String?) : VisualTransformation {
    private var lastText: String? = null
    private var last: List<uniffi.cl_ffi.FieldSpanFfi> = emptyList()
    override fun filter(text: AnnotatedString): TransformedText {
        val t = text.text
        if (t != lastText) { last = runCatching { uniffi.cl_ffi.formatFieldSpans(t) }.getOrDefault(emptyList()); lastText = t }
        if (last.isEmpty()) return TransformedText(text, OffsetMapping.Identity)
        val out = AnnotatedString.Builder(text)
        for (s in last) {
            val a = s.start.toInt().coerceIn(0, t.length); val b = s.end.toInt().coerceIn(a, t.length)
            if (a >= b) continue
            val st = when (s.style) {
                "marker" -> SpanStyle(color = Cl.Colors.faint.copy(alpha = 0.6f), fontWeight = FontWeight(400), fontStyle = FontStyle.Normal, fontFamily = null)
                "bold" -> SpanStyle(fontWeight = FontWeight(800))
                "italic" -> SpanStyle(fontStyle = FontStyle.Italic)
                "underline" -> SpanStyle(textDecoration = TextDecoration.Underline)
                "strike" -> SpanStyle(textDecoration = TextDecoration.LineThrough)
                "spoiler" -> SpanStyle(background = Color(94, 107, 143).copy(alpha = 0.55f))
                "code", "codeBlock" -> SpanStyle(fontFamily = Cl.Fonts.mono, background = Cl.Colors.bright.copy(alpha = 0.07f), fontSize = 0.9.em)
                "link" -> SpanStyle(color = Cl.Colors.lume)
                "small" -> SpanStyle(fontSize = 0.875.em)
                "large" -> SpanStyle(fontSize = 1.5.em)
                "h1" -> SpanStyle(fontWeight = FontWeight(700), fontFamily = if (font == null) Cl.Fonts.fredoka else null)
                "h2" -> SpanStyle(fontWeight = FontWeight(800), color = Cl.Colors.lume)
                "h3" -> SpanStyle(fontWeight = FontWeight(800), color = Cl.Colors.muted)
                "subtext" -> SpanStyle(color = Cl.Colors.faint, fontWeight = FontWeight(600))
                "quote" -> SpanStyle(color = Cl.Colors.muted)
                else -> null
            } ?: continue
            out.addStyle(st, a, b)
        }
        // Markers last, so they stay faint inside a styled span.
        for (s in last) if (s.style == "marker") {
            val a = s.start.toInt().coerceIn(0, t.length); val b = s.end.toInt().coerceIn(a, t.length)
            if (a < b) out.addStyle(SpanStyle(color = Cl.Colors.faint.copy(alpha = 0.6f)), a, b)
        }
        return TransformedText(out.toAnnotatedString(), OffsetMapping.Identity)
    }
    override fun equals(other: Any?) = other is FormatVisual && other.font == font
    override fun hashCode() = font.hashCode()
}

/**
 * The newline key on a list line continues the list (desktop Shift+Enter, composerFormat continueList): on a phone the
 * keyboard's newline key IS the newline, so a single "\n" typed at the caret on a `- ` / `1. ` line adds the next item
 * (an empty item ends the list). Returns null when [next] is not that.
 */
fun continueListOnNewline(prev: TextFieldValue, next: TextFieldValue): TextFieldValue? {
    if (!next.selection.collapsed || next.text.length != prev.text.length + 1) return null
    val at = next.selection.start
    if (at < 1 || next.text[at - 1] != '\n' || !prev.selection.collapsed || prev.selection.start != at - 1) return null
    if (next.text.removeRange(at - 1, at) != prev.text) return null
    val r = uniffi.cl_ffi.formatContinueList(prev.text, (at - 1).toUInt(), (at - 1).toUInt()) ?: return null
    return TextFieldValue(r.value, TextRange(r.selStart.toInt(), r.selEnd.toInt()))
}

/** Hardware-keyboard shortcuts (desktop shortcutAction): Ctrl+B / I / U / E / K, Ctrl+Shift+X / C. */
fun formatShortcut(e: androidx.compose.ui.input.key.KeyEvent): String? {
    if (e.type != androidx.compose.ui.input.key.KeyEventType.KeyDown || !e.isCtrlPressed || e.isAltPressed || e.isMetaPressed) return null
    val k = e.key
    if (e.isShiftPressed) return when (k) { androidx.compose.ui.input.key.Key.X -> "strike"; androidx.compose.ui.input.key.Key.C -> "codeBlock"; else -> null }
    return when (k) {
        androidx.compose.ui.input.key.Key.B -> "bold"; androidx.compose.ui.input.key.Key.I -> "italic"; androidx.compose.ui.input.key.Key.U -> "underline"
        androidx.compose.ui.input.key.Key.E -> "code"; androidx.compose.ui.input.key.Key.K -> "link"; else -> null
    }
}

