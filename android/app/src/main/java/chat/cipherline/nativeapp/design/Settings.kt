package chat.cipherline.nativeapp.design

import chat.cipherline.nativeapp.design.bright
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt

// Desktop's settings kit (`styles/settings-descent.css`, `cl-kit.css` .sel/.selm): the card, the
// row (icon tile · title + description · control), chips, the select and the slider — with
// desktop's measurements, so every pane reads the same as on desktop.

private val SdH3 = TextStyle(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(500), fontSize = 16.5.sp, lineHeight = 21.sp)
private val SdSub = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 12.5.sp, lineHeight = 17.sp)
private val SdRowTitle = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 14.sp, lineHeight = 18.sp)
private val SdRowDesc = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(400), fontSize = 12.5.sp, lineHeight = 18.sp)

/** Hands each card on a freshly opened pane its stagger slot (desktop `.sd-cardin` nth-child delays). */
class SdStagger { private var n = 0; fun next(): Int = n++ }
val LocalSdStagger = androidx.compose.runtime.staticCompositionLocalOf<SdStagger?> { null }

/**
 * `.sd-card`: deep, 1 px border, radius 20, padding 18 on a phone. A card has a title and — only when the
 * section has a consequence nobody could guess — an (i) beside it ([info]). There is no paragraph under the
 * title (settings-clean, owner 2026-11-16: "just too much text"); [footer] is at most one short line under the
 * rows. On a freshly opened pane, cards rise in staggered (desktop `.sd-cardin`).
 */
@Composable
fun SdCard(title: String? = null, danger: Boolean = false, info: String? = null, footer: String? = null, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val shape = RoundedCornerShape(20.dp)
    val stagger = LocalSdStagger.current
    val slot = remember { stagger?.next() ?: -1 }
    Column(
        modifier.then(if (slot >= 0) Modifier.sdEnter(slot) else Modifier)
            .fillMaxWidth().background(clK.tokens.colorsDeep, shape)
            .then(if (danger) Modifier.background(Brush.verticalGradient(0f to clK.tokens.colorsFlash.copy(alpha = 0.05f), 0.55f to Color.Transparent), shape) else Modifier)
            .border(1.dp, if (danger) clK.tokens.colorsFlash.copy(alpha = 0.4f) else clK.tokens.colorsBorder, shape)
            .padding(18.dp),
    ) {
        title?.let {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(bottom = 4.dp)) {
                ClText(it, SdH3, color = if (danger) clK.tokens.colorsFlash else clK.tokens.colorsText, modifier = Modifier.weight(1f, fill = false).semantics { heading() })
                info?.let { i -> SdInfoButton(it, i) }
            }
        }
        content()
        footer?.let { ClText(it, SdSub, ClTone.Secondary, modifier = Modifier.padding(top = 8.dp)) }
    }
}

/** `.sd-tile`: 36 × 36, radius 10, lume tint (dim / warm / flash variants). */
enum class SdTone { Lume, Dim, Warm, Flash }

@Composable
fun SdTile(icon: ClIconData, tone: SdTone = SdTone.Lume) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val (bg, border, fg) = when (tone) {
        SdTone.Lume -> Triple(clK.tokens.colorsLume.copy(alpha = 0.1f), clK.tokens.colorsLume.copy(alpha = 0.2f), clK.tokens.colorsLume)
        SdTone.Dim -> Triple(clK.tokens.colorsRaise, clK.tokens.colorsBorder, clK.tokens.colorsFaint)
        SdTone.Warm -> Triple(clK.tokens.colorsGlow.copy(alpha = 0.1f), clK.tokens.colorsGlow.copy(alpha = 0.25f), clK.tokens.colorsGlow)
        SdTone.Flash -> Triple(clK.tokens.colorsFlash.copy(alpha = 0.1f), clK.tokens.colorsFlash.copy(alpha = 0.25f), clK.tokens.colorsFlash)
    }
    val shape = RoundedCornerShape(10.dp)
    Box(Modifier.size(36.dp).background(bg, shape).border(1.dp, border, shape), contentAlignment = Alignment.Center) {
        ClIcon(icon, 16.dp, fg)
    }
}

/**
 * `.sd-row`: tile · title · control. There is NO description parameter: the title has to carry the meaning
 * (settings-clean, owner 2026-11-16 — "90% of them don't need that"). What a row may still show:
 *  - [value]: the current state in one quiet line ("On · 6-digit PIN", "3 left", "2.1 MB") — never prose;
 *  - [info]: an (i) beside the title that opens a small popover, only for a consequence nobody could guess
 *    from the title (a privacy/security trade-off, a cost, an irreversible effect, something that leaves the
 *    phone or affects other people). TalkBack hears it as the row's hint;
 *  - [note]: an always-visible line kept ONLY for a warning, an error or a needs-attention state ([noteTone]:
 *    Warm / Flash; Dim for a server-sent status sentence that must not be cut to one line, e.g. the plan).
 * Rows after the first get the hairline divider. On a phone a wide control drops under the text ([stacked]).
 */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
fun SdRow(
    title: String,
    icon: ClIconData? = null,
    tone: SdTone = SdTone.Lume,
    value: String? = null,
    info: String? = null,
    note: String? = null,
    noteTone: SdTone = SdTone.Warm,
    first: Boolean = false,
    enabled: Boolean = true,
    stacked: Boolean = false,
    badge: (@Composable () -> Unit)? = null,
    control: (@Composable () -> Unit)? = null,
) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    Column(Modifier.fillMaxWidth().graphicsLayer { alpha = if (enabled) 1f else 0.5f }) {
        if (!first) Box(Modifier.fillMaxWidth().height(1.dp).background(clK.tokens.colorsBorder.copy(alpha = 0.5f)))
        BoxWithConstraints(Modifier.fillMaxWidth()) {
        // On a narrow phone or a large font the decorative icon tile gives its width to the words.
        val compact = maxWidth.value / LocalDensity.current.fontScale < 250f
        // srv-settings #162: one vertical rhythm for every row (it was 4 dp with an (i), 10 dp without), and a stacked control
        // spans the row's full width UNDER the icon tile and the title — it used to sit indented beside the empty tile column
        // (the microphone / speaker / camera pickers, "Sign out others", Report, Delete account…).
        Column(Modifier.fillMaxWidth().padding(vertical = 10.dp)) {
        Row(Modifier.fillMaxWidth().heightIn(min = 36.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(if (compact) 10.dp else 14.dp)) {
            if (!compact) icon?.let { SdTile(it, tone) }
            val text: @Composable () -> Unit = {
                Column {
                    if (badge == null) Row(verticalAlignment = Alignment.CenterVertically) {
                        ClText(title, SdRowTitle, color = clK.tokens.colorsText, modifier = (if (info != null) Modifier.weight(1f, fill = false) else Modifier)
                            .then(if (info != null) Modifier.semantics { stateDescription = info } else Modifier))
                        info?.let { SdInfoButton(title, it) }
                    } else {
                        // srv-settings: with a badge ("THIS DEVICE"), title and badge FLOW — a badge that does not fit after the title
                        // drops under it. Squeezed into one row, a long unbroken device name ("sdk_gphone64_x86_64") was broken
                        // wherever the column ended, down to one character on the last line.
                        androidx.compose.foundation.layout.FlowRow(verticalArrangement = Arrangement.spacedBy(4.dp), itemVerticalAlignment = Alignment.CenterVertically) {
                            ClText(title, SdRowTitle, color = clK.tokens.colorsText, modifier = Modifier.padding(end = 8.dp)
                                .then(if (info != null) Modifier.semantics { stateDescription = info } else Modifier))
                            info?.let { SdInfoButton(title, it) }
                            badge()
                        }
                    }
                    value?.let { ClText(it, SdRowDesc, color = clK.tokens.colorsMuted, maxLines = 1, modifier = Modifier.padding(top = 2.dp)) }
                    note?.let { ClText(it, SdRowDesc, color = when (noteTone) { SdTone.Flash -> clK.tokens.colorsFlash; SdTone.Dim -> clK.tokens.colorsMuted; else -> clK.tokens.colorsGlow }, modifier = Modifier.padding(top = 2.dp)) }
                }
            }
            // usability2 #3: a trailing control keeps the title readable — at a large font or on a narrow
            // phone it drops under the text instead of crushing it.
            if (stacked || control == null) Box(Modifier.weight(1f)) { text() }
            else AdaptiveTrailing(Modifier.weight(1f)) { text(); androidx.compose.runtime.CompositionLocalProvider(LocalControlLabel provides title) { control() } }
        }
        if (stacked && control != null) Box(Modifier.fillMaxWidth().padding(top = 10.dp)) { androidx.compose.runtime.CompositionLocalProvider(LocalControlLabel provides title) { control() } }
        }
        }
    }
}

/** The title of the [SdRow] a control sits in: a control without its own label speaks it (TalkBack heard a bare "Switch"). */
val LocalControlLabel = androidx.compose.runtime.compositionLocalOf<String?> { null }

/** `.sd-chip` (+ `--lume`, `--flash`). */
@Composable
fun SdChip(text: String, tone: SdTone = SdTone.Dim) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val (bg, fg) = when (tone) {
        SdTone.Lume -> clK.tokens.colorsLume.copy(alpha = 0.14f) to clK.tokens.colorsLume
        SdTone.Flash -> clK.tokens.colorsFlash.copy(alpha = 0.14f) to clK.tokens.colorsFlash
        else -> clK.ext.bright.copy(alpha = 0.06f) to clK.tokens.colorsMuted   // light-theme sweep: ink wash on light themes (white was invisible)
    }
    val upper = tone == SdTone.Lume || tone == SdTone.Flash
    ClText(
        if (upper) text.uppercase() else text,
        TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = if (upper) 9.5.sp else 10.5.sp, lineHeight = 12.sp, letterSpacing = if (upper) 0.8.sp else 0.4.sp),
        color = fg,
        maxLines = 1,
        modifier = Modifier.background(bg, RoundedCornerShape(6.dp)).padding(horizontal = 7.dp, vertical = 3.dp),
    )
}

data class SdOption<T>(val value: T, val label: String)

/**
 * `ClSelect`: the `.selt` trigger (surface, 1.5 px border inset, radius 13, 14/700, chevron) and the
 * `.selm` menu — on a phone, a sheet with desktop's item style (13.5/700 muted, the picked one lume
 * with a check).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun <T> ClSelect(value: T, onChange: (T) -> Unit, options: List<SdOption<T>>, label: String, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    var open by remember { mutableStateOf(false) }
    SdPickerField(options.firstOrNull { it.value == value }?.label ?: "Select…", label, modifier, enabled = enabled, open = open) { open = true }
    if (open) {
        // Picking an option applies it at once and slides the sheet away (ClSheet), instead of
        // removing it in one frame.
        ClSheet(onDismiss = { open = false }) { closer ->
            Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 12.dp).padding(bottom = 12.dp)) {
                ClText(label, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 12.dp, bottom = 6.dp))
                for (o in options) {
                    val on = o.value == value
                    Row(
                        Modifier.fillMaxWidth().clip(RoundedCornerShape(9.dp)).background(if (on) clK.tokens.colorsLume.copy(alpha = 0.1f) else Color.Transparent)
                            .clickable(onClick = closer.click { if (!on) onChange(o.value) }).padding(horizontal = 12.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        ClText(o.label, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 13.5.sp, lineHeight = 18.sp), color = if (on) clK.tokens.colorsLume else clK.tokens.colorsMuted, modifier = Modifier.weight(1f))
                        if (on) ClIcon(ClIcons.Check, 13.dp, clK.tokens.colorsLume, strokeWidth = 2.6f)
                    }
                }
            }
        }
    }
}

/**
 * The `.selt` trigger every picker shares (ClSelect, the channel picker): surface, 1.5 px border (lume while its
 * sheet is open), radius 13, 48 dp tall so it lines up with buttons and fields, value 14/700 + chevron.
 * [leading] = a small glyph before the value (a channel's #); [dim] = the value is a "none" state.
 */
@Composable
fun SdPickerField(value: String, label: String, modifier: Modifier = Modifier, enabled: Boolean = true, open: Boolean = false, leading: ClIconData? = null, dim: Boolean = false, onClick: () -> Unit) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val chev by animateFloatAsState(if (open) 180f else 0f, label = "chev")
    val shape = RoundedCornerShape(13.dp)
    Row(
        modifier.heightIn(min = 48.dp).clip(shape).background(clK.tokens.colorsSurface)
            .border(1.5.dp, if (open) clK.tokens.colorsLume else clK.tokens.colorsBorder, shape)
            .clFocusRing().clickable(enabled = enabled, role = androidx.compose.ui.semantics.Role.Button, onClick = onClick)
            .semantics { contentDescription = "$label: $value" }
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        leading?.let { ClIcon(it, 15.dp, clK.tokens.colorsFaint) }
        ClText(value, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 14.sp, lineHeight = 18.sp), color = if (dim) clK.tokens.colorsMuted else clK.tokens.colorsText, maxLines = 1, modifier = Modifier.weight(1f))
        ClIcon(ClIcons.ChevronDown, 14.dp, clK.tokens.colorsFaint, strokeWidth = 2.6f, modifier = Modifier.rotate(chev))
    }
}

/**
 * A two-to-four-way choice as one segmented track (equal cells while every label fits, else each grows to its label and
 * the track scrolls — ClSegmentTrack). 48 dp tall: the same height as fields and pickers in a settings card.
 */
@Composable
fun SdSegmented(options: List<String>, selected: Int, onPick: (Int) -> Unit, label: String, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    ClSegmentTrack(options.size, modifier.fillMaxWidth().background(clK.tokens.colorsSurface, RoundedCornerShape(13.dp)).border(1.dp, clK.tokens.colorsBorder, RoundedCornerShape(13.dp)).padding(3.dp)) { i, cellMod ->
        val on = i == selected
        Box(
            cellMod.heightIn(min = 42.dp).clip(RoundedCornerShape(10.dp)).background(if (on) clK.tokens.colorsLume.copy(alpha = .16f) else Color.Transparent)
                .clFocusRing(10.dp).clickable(enabled = enabled, role = androidx.compose.ui.semantics.Role.Tab) { if (!on) onPick(i) }
                .semantics { this.selected = on; contentDescription = "$label: ${options[i]}" },
            contentAlignment = Alignment.Center,
        ) {
            ClText(options[i], Cl.Roles.label, if (on) ClTone.Accent else ClTone.Secondary, maxLines = 1, modifier = Modifier.padding(horizontal = 10.dp))
        }
    }
}

/** `ClSlider`: a 4 pt surface track, lume fill, 18 pt thumb; snaps to [step]; double-tap resets. */
@Composable
fun ClSlider(value: Float, onChange: (Float) -> Unit, min: Float = 0f, max: Float = 100f, step: Float = 1f, resetValue: Float? = null, enabled: Boolean = true, label: String = "", modifier: Modifier = Modifier, onPastMax: (() -> Unit)? = null,
    /** What TalkBack says for the value ("125 percent"); default the rounded number. */
    valueText: ((Float) -> String)? = null) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val density = LocalDensity.current
    val valueNow = androidx.compose.runtime.rememberUpdatedState(value)
    // profile-polish B2: the gesture handlers live across recompositions (keyed on enabled / width only), so they
    // must call the CURRENT onChange — a stale one wrote into state the caller had already replaced (the custom
    // colour's hue slider stopped changing anything after the first save).
    val onChangeNow = androidx.compose.runtime.rememberUpdatedState(onChange)
    // The 200 % volume sliders all carry the ceiling egg (desktop wraps them in VolumeCeilingWatch).
    val pastMax: (() -> Unit)? = onPastMax ?: if (max == 200f) ({ chat.cipherline.nativeapp.ui.VolumeCeiling.push() }) else null
    BoxWithConstraints(modifier.fillMaxWidth().height(28.dp).graphicsLayer { alpha = if (enabled) 1f else 0.5f }.semantics {
        // a11y baseline: an adjustable control — TalkBack's swipe up / down (and volume keys) step it, and it reads the value.
        contentDescription = label
        stateDescription = valueText?.invoke(value) ?: "${value.roundToInt()}"
        progressBarRangeInfo = androidx.compose.ui.semantics.ProgressBarRangeInfo(value.coerceIn(min, max), min..max, (((max - min) / step).roundToInt() - 1).coerceAtLeast(0))
        if (enabled) setProgress { v -> onChangeNow.value(((v / step).roundToInt() * step).coerceIn(min, max)); true }
    }) {
        val widthPx = with(density) { maxWidth.toPx() }
        val thumb = with(density) { 18.dp.toPx() }
        fun valueAt(x: Float): Float {
            val f = ((x - thumb / 2) / (widthPx - thumb)).coerceIn(0f, 1f)
            val raw = min + f * (max - min)
            return ((raw / step).roundToInt() * step).coerceIn(min, max)
        }
        val frac = ((value - min) / (max - min)).coerceIn(0f, 1f)
        Box(
            Modifier.fillMaxWidth().height(28.dp)
                .pointerInput(enabled, widthPx) {
                    if (!enabled) return@pointerInput
                    detectTapGestures(onDoubleTap = { resetValue?.let { onChangeNow.value(it) } }, onTap = { o -> onChangeNow.value(valueAt(o.x)) })
                }
                .pointerInput(enabled, widthPx) {
                    if (!enabled) return@pointerInput
                    // Egg (desktop VolumeCeilingWatch): a drag that carries on past the right end while the slider already sits at its max is a "push".
                    var pushed = false
                    detectHorizontalDragGestures(onDragStart = { pushed = false }) { change, _ ->
                        onChangeNow.value(valueAt(change.position.x))
                        if (pastMax != null && !pushed && valueNow.value >= max && change.position.x > widthPx + 24.dp.toPx()) { pushed = true; pastMax() }
                    }
                },
            contentAlignment = Alignment.CenterStart,
        ) {
            Box(Modifier.fillMaxWidth().height(4.dp).clip(CircleShape).background(clK.tokens.colorsSurface)) {
                Box(Modifier.fillMaxWidth(frac).height(4.dp).background(clK.tokens.colorsLume))
            }
            Box(Modifier.offset(x = with(density) { ((widthPx - thumb) * frac).toDp() }).size(18.dp).background(clK.tokens.colorsText, CircleShape).border(3.dp, clK.tokens.colorsLume, CircleShape))
        }
    }
}

/** `.sx-disc` — "More options": a quiet disclosure row that reveals the rest of a card. */
@Composable
fun SdDisclosure(title: String, content: @Composable () -> Unit) {
    var open by remember { mutableStateOf(false) }
    val chev by animateFloatAsState(if (open) 180f else 0f, label = "disc")
    Column(Modifier.fillMaxWidth()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border.copy(alpha = 0.5f)))
        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(onClickLabel = if (open) "Collapse" else "Expand") { open = !open }.padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            ClText(title, TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 13.sp, lineHeight = 17.sp), ClTone.Secondary, modifier = Modifier.weight(1f))
            ClIcon(ClIcons.ChevronDown, 14.dp, Cl.Colors.faint, modifier = Modifier.rotate(chev))
        }
        if (open) Column(Modifier.padding(start = 8.dp)) { content() }
    }
}
