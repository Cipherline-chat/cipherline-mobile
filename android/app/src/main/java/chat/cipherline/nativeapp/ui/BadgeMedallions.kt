package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClHere
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone

// ── Profile badges as small medallions (ui-3 #1, owner 2026-11-17) ───────────────────────────
//
// Desktop `ProfileBadgeRow` / `ProfileBadgeStrip`: every badge is the same round medallion — tinted
// fill, hairline rim, centred glyph — whatever it is (the level ring, Pro, an admin badge, the egg
// hunter badge with its count bubble). No labels on the row: a tap says what it is in a small
// themed popup (desktop's tooltip / popover: the name and one line about it). The level opens
// Achievements when the caller gives [onLevel], like desktop's level medallion.

/** How many hidden easter eggs exist (core `achievements::eggs::EGG_IDS`, desktop `EGG_IDS`). */
private const val EGG_TOTAL = 57

/** What a medallion's popup says. */
private class BadgeInfo(val title: String, val lines: List<String>, val faint: String? = null, val progress: Float? = null)

private fun proLine(proSince: String?): String {
    val ym = proSince?.let { runCatching { java.time.YearMonth.parse(it) }.getOrNull() } ?: return "Supports Cipherline with Pro."
    val now = java.time.YearMonth.now(java.time.ZoneOffset.UTC)
    val months = ((now.year - ym.year) * 12 + (now.monthValue - ym.monthValue)).coerceAtLeast(0)
    fun plural(n: Int, w: String) = "$n $w${if (n == 1) "" else "s"}"
    val dur = when {
        months < 1 -> "less than a month"
        months < 12 -> plural(months, "month")
        months % 12 == 0 -> plural(months / 12, "year")
        else -> "${plural(months / 12, "year")}, ${plural(months % 12, "month")}"
    }
    val label = ym.format(java.time.format.DateTimeFormatter.ofPattern("MMMM yyyy", java.util.Locale.getDefault()))
    return "Pro since $label, $dur."
}

private fun badgeInfo(b: ProfileBadge): BadgeInfo = when {
    b.icon.startsWith("egg-tier-") || b.id == "egg-hunter" -> {
        val n = minOf(b.count ?: 0, EGG_TOTAL)
        BadgeInfo(b.label.ifBlank { "Egg hunter" }, listOf("Found $n of $EGG_TOTAL hidden easter eggs."), "Where they are stays a secret.", n.toFloat() / EGG_TOTAL)
    }
    // Founder (wire id stays 'early-adopter'): no number is ever shown.
    b.id == "early-adopter" -> BadgeInfo("Founder", listOf("One of Cipherline's first 10,000 subscribers."), "A permanent badge.")
    else -> BadgeInfo(b.label, listOf("A badge from the Cipherline team."))
}

/**
 * The profile's badge row as medallions: level, Pro, then legacy text badges ([plain], shown only
 * when the server sent no rich badges) and the admin / egg badges ([rich]). Nothing to show = nothing drawn.
 * [size] is the medallion's drawn size; each sits in a [hit] touch target.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun BadgeMedallionRow(
    level: Int?, isPro: Boolean, proSince: String?, plain: List<String>, rich: List<ProfileBadge>,
    modifier: Modifier = Modifier, onLevel: (() -> Unit)? = null, size: Dp = 26.dp, hit: Dp = 40.dp,
) {
    if ((level == null || level <= 0) && !isPro && plain.isEmpty() && rich.isEmpty()) return
    FlowRow(modifier, horizontalArrangement = Arrangement.spacedBy(0.dp), verticalArrangement = Arrangement.spacedBy(0.dp)) {
        if (level != null && level > 0) {
            val label = if (level >= MAX_LEVEL) "Profile level $level (max)" else "Profile level $level of $MAX_LEVEL"
            Medallion(if (onLevel != null) "$label. Shows achievement progress" else label, size, hit, ClHere.Colors.lume,
                info = if (onLevel == null) BadgeInfo(label, listOf("Earned by using Cipherline: messages, calls, friends and more.")) else null, onActivate = onLevel) {
                LevelRing(level, size)
            }
        }
        if (isPro) Medallion(proSince?.let { "Cipherline Pro, " + proLine(it) } ?: "Cipherline Pro", size, hit, ClHere.Colors.glow, BadgeInfo("Cipherline Pro", listOf(proLine(proSince)))) {
            LucideIcon("crown", size * 0.5f, ClHere.Colors.glow, 2.25f)
        }
        plain.forEach { p ->
            Medallion(p, size, hit, ClHere.Colors.lume, BadgeInfo(p, listOf("A badge from the Cipherline team."))) { LucideIcon("badge", size * 0.5f, ClHere.Colors.lume, 2.25f) }
        }
        rich.forEach { b ->
            val c = badgeColor(b.color)
            val egg = b.icon.startsWith("egg-tier-")
            Medallion(b.label, size, hit, c, badgeInfo(b), bubble = if (egg) b.count else null) {
                LucideIcon(if (egg) "egg" else b.icon, size * 0.5f, c, 2.25f)
            }
        }
    }
}

/** Desktop `LevelMedallion`: the number inside a ring that is level / MAX_LEVEL full. */
@Composable
private fun LevelRing(level: Int, size: Dp) {
    Box(Modifier.size(size), contentAlignment = Alignment.Center) {
        val track = ClHere.Colors.border; val fill = ClHere.Colors.lume   // profile cards are dark islands: Dark there, the theme elsewhere
        Canvas(Modifier.size(size)) {
            val w = 2.dp.toPx()
            val inset = w / 2f + 1.dp.toPx()
            val arc = Size(this.size.width - inset * 2, this.size.height - inset * 2)
            drawArc(track, 0f, 360f, false, Offset(inset, inset), arc, style = Stroke(w))
            drawArc(fill, -90f, 360f * (level.coerceIn(0, MAX_LEVEL).toFloat() / MAX_LEVEL), false, Offset(inset, inset), arc, style = Stroke(w, cap = StrokeCap.Round))
        }
        ClText(level.toString(), Cl.Roles.caption.copy(fontSize = (size.value * 0.42f).sp, fontWeight = FontWeight.Bold, lineHeight = (size.value * 0.5f).sp), ClTone.Body)
    }
}

@Composable
private fun Medallion(
    label: String, size: Dp, hit: Dp, color: Color, info: BadgeInfo?, bubble: Int? = null,
    onActivate: (() -> Unit)? = null, glyph: @Composable () -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Box(
        Modifier.size(hit).clip(CircleShape)
            .semantics(mergeDescendants = true) { contentDescription = label; role = Role.Button }
            .clickable { if (onActivate != null) onActivate() else open = !open },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(size).background(color.copy(alpha = .16f), CircleShape).border(1.dp, color.copy(alpha = .38f), CircleShape), contentAlignment = Alignment.Center) { glyph() }
        // The egg count sits on the medallion as a small bubble (desktop `.pbm-count`).
        if (bubble != null) Box(
            Modifier.align(Alignment.Center).padding(start = size * 0.62f, top = size * 0.55f)
                .background(ClHere.Colors.deep, CircleShape).border(1.dp, color.copy(alpha = .5f), CircleShape).padding(horizontal = 4.dp),
        ) { ClText(bubble.toString(), Cl.Roles.caption.copy(fontSize = 9.sp, lineHeight = 12.sp), ClTone.Secondary) }
        if (open && info != null) BadgePopup(info) { open = false }
    }
}

/** Centred under its medallion, kept on screen, flipped above when there is no room below. */
private class UnderAnchor(private val gap: Int, private val margin: Int) : PopupPositionProvider {
    override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize): IntOffset {
        val x = (anchorBounds.center.x - popupContentSize.width / 2).coerceIn(margin, (windowSize.width - popupContentSize.width - margin).coerceAtLeast(margin))
        val below = anchorBounds.bottom + gap
        val y = if (below + popupContentSize.height + margin <= windowSize.height) below else (anchorBounds.top - gap - popupContentSize.height).coerceAtLeast(margin)
        return IntOffset(x, y)
    }
}

/** The house popup surface: deep, 1 dp border hairline, 14 dp corners, no tonal tint. */
@Composable
private fun BadgePopup(info: BadgeInfo, onDismiss: () -> Unit) {
    val d = androidx.compose.ui.platform.LocalDensity.current
    val provider = remember(d) { with(d) { UnderAnchor(6.dp.roundToPx(), 12.dp.roundToPx()) } }
    Popup(popupPositionProvider = provider, onDismissRequest = onDismiss, properties = PopupProperties(focusable = true)) {
        Surface(
            color = ClHere.Colors.deep, border = BorderStroke(1.dp, ClHere.Colors.border), shape = RoundedCornerShape(14.dp), tonalElevation = 0.dp,
            modifier = Modifier.width(232.dp).semantics(mergeDescendants = true) { },
        ) {
            Column(Modifier.padding(horizontal = 14.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                ClText(info.title, Cl.Roles.rowTitle)
                info.lines.forEach { ClText(it, Cl.Roles.bodySm, ClTone.Secondary) }
                info.progress?.let { p ->
                    Box(Modifier.padding(vertical = 4.dp).fillMaxWidth().height(4.dp).background(ClHere.Colors.border, CircleShape)) {
                        Box(Modifier.fillMaxWidth(p.coerceIn(0f, 1f)).height(4.dp).background(ClHere.Colors.lume, CircleShape))
                    }
                }
                info.faint?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
            }
        }
    }
}

/**
 * ui-3 #7: the DM header's chat-info button is a person (lucide `user`), not an (i). Absolute
 * M/L/C/Z only — the icon parser takes nothing else.
 */
val DmPersonIcon = chat.cipherline.nativeapp.design.ClIconData(listOf(
    chat.cipherline.nativeapp.design.ClIconPath("M19 21L19 19C19 16.791 17.209 15 15 15L9 15C6.791 15 5 16.791 5 19L5 21", false, true),
    chat.cipherline.nativeapp.design.ClIconPath("M16 7C16 9.209 14.209 11 12 11C9.791 11 8 9.209 8 7C8 4.791 9.791 3 12 3C14.209 3 16 4.791 16 7Z", false, true),
))
