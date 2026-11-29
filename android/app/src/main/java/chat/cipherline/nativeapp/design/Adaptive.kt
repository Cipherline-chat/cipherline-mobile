package chat.cipherline.nativeapp.design

import androidx.compose.runtime.Composable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.layout.ime
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

// ── Layouts that never truncate (usability2, 2026-11-15) ──────────────────────────────────────
//
// A phone is 320–430 dp wide and the user's font scale can double every label. Two rules:
//   • A row of buttons shares the width equally while every label fits on one line; the moment
//     one does not (a long label, a narrow phone, a large font), the buttons stack full-width,
//     the LAST one (the primary action, by convention) on top — and nothing is ever cut to
//     "Sync from de…".
//   • A settings row keeps its trailing control beside the text only while the text keeps a
//     readable column (≥ 55 % of the row and ≥ 112 dp × font scale); otherwise the control drops
//     under the text ("Chang / e / passw / ord" beside a Change button at 1.3× on a narrow phone).

/**
 * Buttons side by side at equal widths when they fit, else stacked full width (primary first).
 * Pass the buttons WITHOUT `Modifier.weight` / `fullWidth`; the row sizes them.
 */
@Composable
fun ClButtonRow(modifier: Modifier = Modifier, gap: Dp = 10.dp, content: @Composable () -> Unit) {
    Layout(content, modifier) { measurables, constraints ->
        val n = measurables.size
        if (n == 0) return@Layout layout(0, 0) {}
        val width = if (constraints.hasBoundedWidth) constraints.maxWidth else measurables.sumOf { it.maxIntrinsicWidth(Constraints.Infinity) }
        val gapPx = gap.roundToPx()
        val cell = (width - gapPx * (n - 1)) / n
        val fits = measurables.all { it.maxIntrinsicWidth(Constraints.Infinity) <= cell }
        if (fits) {
            val ps = measurables.map { it.measure(Constraints.fixedWidth(cell.coerceAtLeast(0))) }
            val h = ps.maxOf { it.height }
            layout(width, h) {
                var x = 0
                ps.forEach { p -> p.placeRelative(x, (h - p.height) / 2); x += cell + gapPx }
            }
        } else {
            // Stacked: primary (last) on top, then the rest in reverse, each full width.
            val ps = measurables.reversed().map { it.measure(Constraints.fixedWidth(width)) }
            val vGap = (gapPx * 0.6f).toInt()
            val h = ps.sumOf { it.height } + vGap * (n - 1)
            layout(width, h) {
                var y = 0
                ps.forEach { p -> p.placeRelative(0, y); y += p.height + vGap }
            }
        }
    }
}

/**
 * Text beside a trailing control while the text keeps ≥ [minTextFraction] of the row; else the
 * control goes under the text (left-aligned, [stackGap] below). Children: text first, control second.
 */
@Composable
fun AdaptiveTrailing(
    modifier: Modifier = Modifier,
    gap: Dp = 14.dp,
    stackGap: Dp = 10.dp,
    minTextFraction: Float = 0.55f,
    /** …and never less than this (scaled by the font size: a 1.3× font needs a 1.3× wider column). */
    minTextWidth: Dp = 112.dp,
    content: @Composable () -> Unit,
) {
    Layout(content, modifier) { ms, c ->
        require(ms.size == 2) { "AdaptiveTrailing takes exactly two children" }
        val (text, control) = ms
        val w = c.maxWidth
        val gapPx = gap.roundToPx()
        val ctrlW = control.maxIntrinsicWidth(Constraints.Infinity)
        val textRoom = w - ctrlW - gapPx
        val minText = maxOf(w * minTextFraction, minTextWidth.toPx() * fontScale)
        if (c.hasBoundedWidth && textRoom >= minText) {
            val cp = control.measure(Constraints(maxWidth = ctrlW.coerceAtMost(w)))
            val tp = text.measure(Constraints(maxWidth = textRoom.coerceAtLeast(0)))
            val h = maxOf(cp.height, tp.height)
            layout(w, h) {
                tp.placeRelative(0, (h - tp.height) / 2)
                cp.placeRelative(w - cp.width, (h - cp.height) / 2)
            }
        } else {
            val tp = text.measure(Constraints(maxWidth = w))
            val cp = control.measure(Constraints(maxWidth = w))
            val sg = stackGap.roundToPx()
            layout(w, tp.height + sg + cp.height) {
                tp.placeRelative(0, 0)
                cp.placeRelative(0, tp.height + sg)
            }
        }
    }
}

/**
 * A segmented control's track: [count] equal cells filling the width while every label fits; when
 * one does not (narrow phone, large font), cells grow to their label and the track scrolls
 * sideways — never "Sho…" / "Priv…" (usability2 #3). [cell] draws cell i with the modifier it is given.
 */
@Composable
fun ClSegmentTrack(count: Int, modifier: Modifier = Modifier, gap: Dp = 2.dp, cell: @Composable (i: Int, Modifier) -> Unit) {
    androidx.compose.foundation.layout.BoxWithConstraints(modifier) {
        val share = (maxWidth - gap * (count - 1)) / count
        androidx.compose.foundation.layout.Row(
            Modifier.horizontalScroll(androidx.compose.foundation.rememberScrollState()),
            horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(gap),
        ) {
            for (i in 0 until count) cell(i, Modifier.widthIn(min = share))
        }
    }
}

/**
 * Two equal fields side by side (Messages / Attachments retention), or one above the other when a
 * half is too narrow to show its value ("6 m…", "ATTACHMENT / S" at a large font on a small phone).
 */
@Composable
fun AdaptivePair(modifier: Modifier = Modifier, gap: Dp = 8.dp, minHalf: Dp = 120.dp, first: @Composable (Modifier) -> Unit, second: @Composable (Modifier) -> Unit) {
    androidx.compose.foundation.layout.BoxWithConstraints(modifier) {
        val fs = androidx.compose.ui.platform.LocalDensity.current.fontScale
        if ((maxWidth - gap) / 2 / fs < minHalf) {
            androidx.compose.foundation.layout.Column(verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(gap)) {
                first(Modifier.fillMaxWidth()); second(Modifier.fillMaxWidth())
            }
        } else {
            androidx.compose.foundation.layout.Row(horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(gap)) {
                first(Modifier.weight(1f)); second(Modifier.weight(1f))
            }
        }
    }
}

/**
 * Keeps a focused field (with its label and note) fully above the keyboard and any pinned action bar.
 * Compose brings a field into view when it gains focus, but that happens BEFORE the keyboard has
 * finished resizing the window, so the field ended half under "Continue" / "Create account"
 * (usertest3). This asks again each time the keyboard's height settles while [focused].
 */
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
fun Modifier.keepVisibleWhenFocused(focused: Boolean): Modifier = this.composed {
    val req = androidx.compose.runtime.remember { androidx.compose.foundation.relocation.BringIntoViewRequester() }
    val density = androidx.compose.ui.platform.LocalDensity.current
    val ime = androidx.compose.foundation.layout.WindowInsets.ime.getBottom(density)
    // verify-fixes #6: inside a sheet, reveal the field TOGETHER with the primary button (and whatever follows it) when that fits.
    val geo = LocalSheetGeometry.current
    val coords = androidx.compose.runtime.remember { arrayOfNulls<androidx.compose.ui.layout.LayoutCoordinates>(1) }
    androidx.compose.runtime.DisposableEffect(geo, focused) {
        if (focused && geo != null) geo.focused++
        onDispose { if (focused && geo != null) geo.focused-- }
    }
    androidx.compose.runtime.LaunchedEffect(focused, ime) {
        if (focused) {
            kotlinx.coroutines.delay(60)
            val c = coords[0]
            val rect = if (geo != null && c != null && c.isAttached) geo.reachRect(c, with(density) { 8.dp.toPx() }) else null
            runCatching { if (rect != null) req.bringIntoView(rect) else req.bringIntoView() }
        }
    }
    Modifier.onGloballyPositioned { coords[0] = it }.bringIntoViewRequester(req)
}
