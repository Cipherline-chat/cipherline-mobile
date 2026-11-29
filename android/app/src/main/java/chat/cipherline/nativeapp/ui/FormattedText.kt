package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.bright
import chat.cipherline.nativeapp.design.lumeText
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonRow
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.flow.MutableStateFlow
import uniffi.cl_ffi.FmtBlockFfi
import uniffi.cl_ffi.FmtKindFfi
import uniffi.cl_ffi.FmtLinkFfi
import uniffi.cl_ffi.FmtRunFfi
import uniffi.cl_ffi.FormattedFfi
import uniffi.cl_ffi.MessageStyleFfi

/**
 * Desktop's message formatting (components/formatting/FormattedText.tsx + FormatParts.tsx + styles/formatting.css),
 * drawn from the core's parse (`format_message`, a port of desktop markdown.ts checked against desktop's own answers).
 *
 * Shape: blocks (paragraph, heading, subtext, list item, code block) in a column; a quote is a left bar around its
 * blocks. Every run of ordinary text goes through the thread's own leaf renderer (mentions, custom emoji, `#channel`,
 * bare-URL links, invite links), so those keep working inside formatting. Headings are structure, not size; the only
 * size control is the sender's text size (whole message, or a `[small]` / `[large]` span), capped at 1.5x.
 * Masked links `[label](https://…)` ALWAYS confirm first, naming the destination (a warning when the label names
 * another site), then open through the same path as every link ([openLink]: invite links in-app, LinkGuard's
 * look-alike check, the validated external open). Spoilers are hidden and inert until tapped.
 */
object FormattedCache {
    private data class Key(val text: String, val truncated: Boolean)
    private val lru = object : LinkedHashMap<Key, FormattedFfi>(256, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Key, FormattedFfi>?) = size > 1000   // scroll-perf: 400 -> 1000
    }
    fun get(text: String, truncated: Boolean = false): FormattedFfi {
        val k = Key(text, truncated)
        synchronized(lru) { lru[k]?.let { return it } }
        val t0 = if (ScrollPerf.on && android.os.Looper.myLooper() === android.os.Looper.getMainLooper()) System.nanoTime() else 0L
        val out = uniffi.cl_ffi.formatMessage(text, truncated)
        if (t0 != 0L) ScrollPerf.record("miss.main.fmt", (System.nanoTime() - t0) / 1000)
        synchronized(lru) { lru[k] = out }
        return out
    }
}

/** The message fonts (desktop MESSAGE_FONTS), bundled latin subsets of desktop's own files (res/font/msg_*). Never fetched. */
object MessageFonts {
    private val lora by lazy { FontFamily(Font(R.font.msg_lora_400_normal, FontWeight.Normal), Font(R.font.msg_lora_400_italic, FontWeight.Normal, FontStyle.Italic), Font(R.font.msg_lora_700_normal, FontWeight.Bold), Font(R.font.msg_lora_700_italic, FontWeight.Bold, FontStyle.Italic)) }
    private val caveat by lazy { FontFamily(Font(R.font.msg_caveat_400_normal, FontWeight.Normal), Font(R.font.msg_caveat_700_normal, FontWeight.Bold)) }
    private val elite by lazy { FontFamily(Font(R.font.msg_special_elite_400_normal, FontWeight.Normal)) }
    private val marker by lazy { FontFamily(Font(R.font.msg_permanent_marker_400_normal, FontWeight.Normal)) }
    private val atkinson by lazy { FontFamily(Font(R.font.msg_atkinson_hyperlegible_400_normal, FontWeight.Normal), Font(R.font.msg_atkinson_hyperlegible_400_italic, FontWeight.Normal, FontStyle.Italic), Font(R.font.msg_atkinson_hyperlegible_700_normal, FontWeight.Bold), Font(R.font.msg_atkinson_hyperlegible_700_italic, FontWeight.Bold, FontStyle.Italic)) }
    fun family(id: String?): FontFamily? = when (id) {
        "serif" -> lora; "mono" -> Cl.Fonts.mono; "hand" -> caveat; "typewriter" -> elite; "marker" -> marker; "readable" -> atkinson
        else -> null
    }
    /** Desktop's per-face `size-adjust` (x-height matched to Nunito): Caveat 115 %, Permanent Marker 88 %. */
    fun adjust(id: String?): Float = when (id) { "hand" -> 1.15f; "marker" -> 0.88f; else -> 1f }
}

/** The body style with the message's own font and size (desktop `--cl-msg-scale`, the `font` field). */
fun withMessageStyle(style: TextStyle, s: MessageStyleFfi?): TextStyle {
    if (s == null || (s.font == null && s.scale == 1f)) return style
    val k = s.scale * MessageFonts.adjust(s.font)
    return style.copy(
        fontFamily = MessageFonts.family(s.font) ?: style.fontFamily,
        fontSize = style.fontSize * k,
        lineHeight = if (style.lineHeight.isSpecified()) style.lineHeight * k else style.lineHeight,
    )
}
private fun androidx.compose.ui.unit.TextUnit.isSpecified() = this != androidx.compose.ui.unit.TextUnit.Unspecified

/** A card's text alignment, letter spacing and glow on a body style (desktop: inherited from the card element). */
fun withCardInk(style: TextStyle, ink: CardInk?): TextStyle {
    if (ink == null) return style
    return style.copy(
        textAlign = ink.align,
        letterSpacing = if (ink.letterSpacing.isSpecified()) ink.letterSpacing else style.letterSpacing,
        shadow = ink.glow ?: style.shadow,
    )
}

// ── Palette (styles/formatting.css) ─────────────────────────────────────────
private val SpoilerHidden = Color(94, 107, 143).copy(alpha = 0.55f)
// App themes: getters on the theme's code / overlay tokens (desktop formatting.css reads --cl-code-* and the bright lift).
private val SpoilerShown get() = chat.cipherline.nativeapp.design.ClTheme.ext.bright.copy(alpha = 0.07f)
private val CodeWash get() = chat.cipherline.nativeapp.design.ClTheme.ext.bright.copy(alpha = 0.07f)
private val CodeInk get() = chat.cipherline.nativeapp.design.ClTheme.ext.codeText
private val HL: Map<String, Color> get() = chat.cipherline.nativeapp.design.ClTheme.ext.let { x ->
    mapOf(
        "kw" to x.codeKw, "str" to x.codeStr, "num" to x.codeNum, "lit" to x.codeLit,
        "type" to x.codeType, "prop" to x.codeType, "tag" to x.codeLit, "attr" to x.codeStr,
        "meta" to x.codeKw, "add" to x.codeAdd, "del" to x.codeDel,
    )
}


/**
 * A formatted message. [segsFor] / [leaf] / [inlineFor] are the thread's own leaf renderer (mentions, emoji, channel
 * pills, links); [pills] draws the pill frames behind a laid-out block. [baseSp]: the UNscaled body size, for size
 * spans (absolute: 15 x 0.875 / 1.5, whatever the message's own size).
 */
@Composable
internal fun FormattedMessage(
    fmt: FormattedFfi,
    style: TextStyle,
    baseSp: Float,
    modifier: Modifier,
    segsFor: (String) -> List<uniffi.cl_ffi.ChatSegmentFfi>,
    leaf: AnnotatedString.Builder.(List<uniffi.cl_ffi.ChatSegmentFfi>) -> Unit,
    inlineFor: (List<uniffi.cl_ffi.ChatSegmentFfi>, TextStyle) -> Map<String, androidx.compose.foundation.text.InlineTextContent>,
    pills: (AnnotatedString, () -> TextLayoutResult?) -> Modifier,
) {
    // Revealed spoilers, for this message on screen (desktop: per render; a re-render hides them again).
    val revealed = remember(fmt) { mutableStateListOf<UInt>() }
    val links = fmt.links.associateBy { it.id }
    // Group consecutive blocks of one quote.
    val groups = remember(fmt) {
        val out = ArrayList<Pair<UInt, List<FmtBlockFfi>>>()
        for (b in fmt.blocks) {
            val last = out.lastOrNull()
            if (last != null && last.first == b.quote) out[out.size - 1] = last.first to (last.second + b) else out += b.quote to listOf(b)
        }
        out
    }
    val ink = LocalCardInk.current
    // In a card: blocks follow the card's alignment, headings its heading alignment (desktop data-card-heading-align).
    fun hAlign(a: androidx.compose.ui.text.style.TextAlign?) = when (a) { androidx.compose.ui.text.style.TextAlign.Center -> Alignment.CenterHorizontally; androidx.compose.ui.text.style.TextAlign.End -> Alignment.End; else -> Alignment.Start }
    @Composable fun ColumnScope.Aligned(b: FmtBlockFfi) {
        if (ink == null || (ink.align == androidx.compose.ui.text.style.TextAlign.Start && ink.headingAlign == null)) { Block(b, style, baseSp, revealed, links, segsFor, leaf, inlineFor, pills); return }
        val a = if (b.kind is FmtKindFfi.Heading) ink.headingAlign ?: ink.align else ink.align
        Box(Modifier.align(hAlign(a))) { Block(b, style.copy(textAlign = a), baseSp, revealed, links, segsFor, leaf, inlineFor, pills) }
    }
    // In a card (fit-content, desktop `width: fit-content`), a full-width piece (the h1 rule, a code block) spans the card's
    // widest line instead of pushing the card to the column's full width.
    Column(modifier.then(if (ink != null) Modifier.width(IntrinsicSize.Max) else Modifier), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        for ((q, blocks) in groups) {
            if (q == 0u) for (b in blocks) Aligned(b)
            else Row(Modifier.height(IntrinsicSize.Min).padding(vertical = 2.dp)) {
                // .cl-fmt-quote: 3 px bar in --cl-border, 11 px gap (a card's text colour at 45 %).
                Box(Modifier.width(3.dp).fillMaxHeight().background(ink?.color?.copy(alpha = 0.45f) ?: Cl.Colors.border, RoundedCornerShape(2.dp)))
                Column(Modifier.padding(start = 11.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    for (b in blocks) Aligned(b)
                }
            }
        }
    }
}

@Composable
private fun Block(
    b: FmtBlockFfi, style: TextStyle, baseSp: Float, revealed: MutableList<UInt>, links: Map<UInt, FmtLinkFfi>,
    segsFor: (String) -> List<uniffi.cl_ffi.ChatSegmentFfi>,
    leaf: AnnotatedString.Builder.(List<uniffi.cl_ffi.ChatSegmentFfi>) -> Unit,
    inlineFor: (List<uniffi.cl_ffi.ChatSegmentFfi>, TextStyle) -> Map<String, androidx.compose.foundation.text.InlineTextContent>,
    pills: (AnnotatedString, () -> TextLayoutResult?) -> Modifier,
) {
    when (val k = b.kind) {
        is FmtKindFfi.Code -> CodeBlock(k, style)
        is FmtKindFfi.Para -> RunsText(b.runs, style, baseSp, revealed, links, segsFor, leaf, inlineFor, pills, trailingBlank = k.pad)
        is FmtKindFfi.Heading -> {
            // Headings are structure, not size (styles/formatting.css .cl-fmt-h1/2/3).
            val hs = when (k.level.toInt()) {
                1 -> style.copy(fontFamily = if (style.fontFamily == Cl.Roles.body.fontFamily || style.fontFamily == Cl.Fonts.nunito) Cl.Fonts.fredoka else style.fontFamily, fontWeight = FontWeight(600), letterSpacing = 0.012.em, color = Cl.Colors.text)
                2 -> style.copy(fontWeight = FontWeight(800), color = Cl.Colors.lumeText)
                else -> style.copy(fontWeight = FontWeight(800), color = Cl.Colors.muted, letterSpacing = 0.07.em)
            }
            // A card's heading alignment (desktop data-card-heading-align) centres the title over the h1 rule too.
            Column(Modifier.padding(top = 4.dp), horizontalAlignment = when (style.textAlign) { androidx.compose.ui.text.style.TextAlign.Center -> Alignment.CenterHorizontally; androidx.compose.ui.text.style.TextAlign.End -> Alignment.End; else -> Alignment.Start }) {
                RunsText(b.runs, hs, baseSp, revealed, links, segsFor, leaf, inlineFor, pills, upper = k.level.toInt() == 3, color = hs.color)
                if (k.level.toInt() == 1) Box(Modifier.fillMaxWidth().padding(top = 2.dp).height(1.dp).background(Cl.Colors.bright.copy(alpha = 0.08f)))
            }
        }
        is FmtKindFfi.Subtext -> RunsText(b.runs, style.copy(fontWeight = FontWeight(600)), baseSp, revealed, links, segsFor, leaf, inlineFor, pills, color = LocalCardInk.current?.color?.copy(alpha = 0.7f) ?: Cl.Colors.faint)
        is FmtKindFfi.Item -> Row(Modifier.padding(start = (k.depth.toInt() * 20).dp)) {
            // ul: disc / circle / square by depth; ol: the item's number. Marker in --cl-muted.
            val marker = if (k.ordered) "${k.number}." else when (k.depth.toInt() % 3) { 0 -> "•"; 1 -> "◦"; else -> "▪" }
            androidx.compose.material3.Text(marker, style = style, color = LocalCardInk.current?.color?.copy(alpha = 0.7f) ?: Cl.Colors.muted, modifier = Modifier.widthIn(min = 20.dp).padding(end = 4.dp))
            RunsText(b.runs, style, baseSp, revealed, links, segsFor, leaf, inlineFor, pills)
        }
    }
}

@Composable
private fun RunsText(
    runs: List<FmtRunFfi>, style: TextStyle, baseSp: Float, revealed: MutableList<UInt>, links: Map<UInt, FmtLinkFfi>,
    segsFor: (String) -> List<uniffi.cl_ffi.ChatSegmentFfi>,
    leaf: AnnotatedString.Builder.(List<uniffi.cl_ffi.ChatSegmentFfi>) -> Unit,
    inlineFor: (List<uniffi.cl_ffi.ChatSegmentFfi>, TextStyle) -> Map<String, androidx.compose.foundation.text.InlineTextContent>,
    pills: (AnnotatedString, () -> TextLayoutResult?) -> Modifier,
    trailingBlank: Boolean = false, upper: Boolean = false, color: Color = LocalCardInk.current?.color ?: Cl.Colors.text.copy(alpha = 0.9f),
) {
    // A card with its own text colour: code, links and spoilers derive from it (desktop message-card.css, data-card-fg).
    val ink = LocalCardInk.current?.color
    val context = androidx.compose.ui.platform.LocalContext.current
    val allSegs = remember(runs) { runs.map { r -> if (r.code || r.link != 0u) emptyList() else segsFor(r.text) } }
    val revealKey = revealed.toList()
    val annotated = remember(runs, revealKey, upper, ink, chat.cipherline.nativeapp.design.A11y.prefs.underlineLinks, chat.cipherline.nativeapp.design.ClTheme.palette) {   // palette: a theme switch rebuilds the spans
        buildAnnotatedString {
            runs.forEachIndexed { i, r ->
                val hidden = r.spoilers.firstOrNull { it !in revealed }
                var sp = SpanStyle()
                if (r.bold) sp = sp.merge(SpanStyle(fontWeight = FontWeight(800)))
                if (r.italic) sp = sp.merge(SpanStyle(fontStyle = FontStyle.Italic))
                val deco = listOfNotNull(if (r.underline || r.link != 0u) TextDecoration.Underline else null, if (r.strike) TextDecoration.LineThrough else null)
                if (deco.isNotEmpty()) sp = sp.merge(SpanStyle(textDecoration = TextDecoration.combine(deco)))
                if (r.strike) sp = sp.merge(SpanStyle(color = color.copy(alpha = color.alpha * 0.85f)))
                r.size?.let { z -> sp = sp.merge(SpanStyle(fontSize = (baseSp * (if (z == "small") 0.875f else 1.5f)).sp)) }
                if (r.code) sp = sp.merge(SpanStyle(fontFamily = Cl.Fonts.mono, fontSize = 0.86.em, background = ink?.copy(alpha = 0.12f) ?: CodeWash, color = ink ?: Cl.Colors.text))
                if (r.link != 0u) sp = sp.merge(SpanStyle(color = ink ?: Cl.Colors.lumeText))
                if (r.spoilers.isNotEmpty()) sp = sp.merge(SpanStyle(background = if (hidden != null) ink?.copy(alpha = 0.55f) ?: SpoilerHidden else ink?.copy(alpha = 0.10f) ?: SpoilerShown))
                if (hidden != null) sp = sp.merge(SpanStyle(color = Color.Transparent))
                val text = if (upper) r.text.uppercase() else r.text
                val body: AnnotatedString.Builder.() -> Unit = {
                    withStyle(sp) {
                        when {
                            // Hidden: inert, no pills / images / links inside (desktop `inert`); the words stay out of sight.
                            hidden != null -> append(uniffi.cl_ffi.formatPlain(text))
                            r.code -> append(text)
                            // A masked link's label is text only, never another link.
                            r.link != 0u -> append(uniffi.cl_ffi.formatPlain(text))
                            else -> { if (upper) append(uniffi.cl_ffi.formatPlain(text)) else leaf(allSegs[i]) }
                        }
                    }
                }
                when {
                    hidden != null -> withLink(LinkAnnotation.Clickable("spoiler:$hidden") { revealed.add(hidden) }) { body() }
                    r.link != 0u -> links[r.link]?.let { l -> withLink(LinkAnnotation.Clickable("mlink:${l.id}", TextLinkStyles(SpanStyle(color = ink ?: Cl.Colors.lumeText))) { openLink(context, l.url, label = l.label) }) { body() } } ?: body()
                    else -> body()
                }
            }
            if (trailingBlank) append("\n")
        }
    }
    val inline = remember(allSegs, style) { allSegs.fold(emptyMap<String, androidx.compose.foundation.text.InlineTextContent>()) { m, s -> m + inlineFor(s, style) } }
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val spoilerHint = runs.any { r -> r.spoilers.any { it !in revealed } }
    androidx.compose.material3.Text(
        annotated,
        pills(annotated) { layout }.then(if (spoilerHint) Modifier.semantics { contentDescription = "Spoiler, hidden. Tap to reveal." } else Modifier),
        color = color, style = style, inlineContent = inline, onTextLayout = { layout = it },
    )
}

/** Desktop CodeBlock: a dark well, language + Copy row, highlighted, scrolls sideways and never wraps. */
@Composable
private fun CodeBlock(k: FmtKindFfi.Code, style: TextStyle) {
    val context = LocalContext.current
    var copied by remember { mutableStateOf(false) }
    androidx.compose.runtime.LaunchedEffect(copied) { if (copied) { kotlinx.coroutines.delay(1400); copied = false } }
    val scale = (style.fontSize.value / Cl.Roles.body.fontSize.value).coerceIn(0.8f, 1.6f)
    val annotated = remember(k, chat.cipherline.nativeapp.design.ClTheme.palette) {
        buildAnnotatedString {
            for (s in k.segs) {
                val c = s.kind?.let { HL[it] }
                when (s.kind) {
                    "com" -> withStyle(SpanStyle(color = Cl.Colors.faint, fontStyle = FontStyle.Italic)) { append(s.text) }
                    "fn" -> withStyle(SpanStyle(color = Cl.Colors.lumeText)) { append(s.text) }
                    "add" -> withStyle(SpanStyle(color = c!!, background = Color(74, 222, 128).copy(alpha = 0.08f))) { append(s.text) }
                    "del" -> withStyle(SpanStyle(color = c!!, background = Color(255, 92, 122).copy(alpha = 0.08f))) { append(s.text) }
                    else -> if (c != null) withStyle(SpanStyle(color = c)) { append(s.text) } else append(s.text)
                }
            }
        }
    }
    val shape = RoundedCornerShape(10.dp)
    val ink = LocalCardInk.current?.color
    Column(Modifier.fillMaxWidth().padding(vertical = 4.dp).clip(shape).background(ink?.copy(alpha = 0.07f) ?: Cl.Colors.abyss).border(1.dp, ink?.copy(alpha = 0.18f) ?: Cl.Colors.bright.copy(alpha = 0.07f), shape)) {
        Row(Modifier.fillMaxWidth().padding(start = 11.dp, end = 4.dp, top = 2.dp), verticalAlignment = Alignment.CenterVertically) {
            androidx.compose.material3.Text((k.lang ?: "code").uppercase(), style = TextStyle(fontFamily = Cl.Fonts.mono, fontSize = (10.5f * scale).sp, letterSpacing = 0.06.em), color = Cl.Colors.faint, modifier = Modifier.weight(1f))
            // A collapsed preview holds only the first lines: copy from the full view.
            if (!k.clipped) Box(
                Modifier.size(40.dp).clip(RoundedCornerShape(8.dp)).semantics { contentDescription = if (copied) "Copied" else "Copy code" }.clickable {
                    val cm = context.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
                    cm.setPrimaryClip(android.content.ClipData.newPlainText("Code", k.code)); copied = true
                },
                contentAlignment = Alignment.Center,
            ) { ClIcon(if (copied) ClIcons.Check else ClIcons.Copy, 15.dp, if (copied) Cl.Colors.lume else Cl.Colors.faint) }
        }
        androidx.compose.material3.Text(
            annotated, softWrap = false, color = CodeInk,
            style = TextStyle(fontFamily = Cl.Fonts.mono, fontSize = (12.5f * scale).sp, lineHeight = (12.5f * scale * 1.55f).sp, fontFeatureSettings = "liga 0, calt 0"),
            modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(start = 12.dp, end = 12.dp, top = 2.dp, bottom = 10.dp),
        )
    }
}

