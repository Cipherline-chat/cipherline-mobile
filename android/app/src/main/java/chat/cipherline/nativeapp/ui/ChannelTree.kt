@file:OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
package chat.cipherline.nativeapp.ui

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layoutId
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.clAnimateItem
import chat.cipherline.nativeapp.design.clSpring
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.CategoryFfi
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.ChannelTreeFfi
import uniffi.cl_ffi.CategoryDeleteConfirmFfi
import uniffi.cl_ffi.DividerFfi
import uniffi.cl_ffi.HeaderRollupFfi
import uniffi.cl_ffi.LayoutLeafFfi
import uniffi.cl_ffi.ServerFfi

// Sub-categories + dividers in the server channel list (monorepo branch
// `channel-subcategories-dividers`: desktop ServerChannelList.tsx / ChannelDividerRow.tsx /
// DividerFormDialog.tsx / CategoryFormDialog.tsx sub mode / categoryDelete.ts). The tree and every
// rule come from the core (`server_channel_tree`, channel_layout.rs); this file draws it:
//   categories → (channels · dividers · sub-categories → channels · dividers), the Calls block
//   stays at the bottom (drawn by ServersScreen, unchanged).
// Mobile interaction: hold a row = its menu (one menu for categories and sub-categories, as on
// desktop); hold and move = drag (managers), with a drop line / "into" highlight, haptics and
// edge auto-scroll; TalkBack gets "Move…" (a sheet of destinations) instead of dragging.

private val SubStyle = TextStyle(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(500), fontSize = 14.sp, lineHeight = 18.sp)
private val CatStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 11.sp, lineHeight = 14.sp, letterSpacing = 0.99.sp)
private val DividerLabelStyle = TextStyle(fontFamily = Cl.Fonts.mono, fontWeight = FontWeight(600), fontSize = 10.5.sp, lineHeight = 14.sp, letterSpacing = 0.12.em)
private val DividerDisplayStyle = TextStyle(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(600), fontSize = 13.sp, lineHeight = 17.sp)
private val RollupCount = TextStyle(fontFamily = Cl.Fonts.mono, fontWeight = FontWeight(400), fontSize = 10.sp, lineHeight = 12.sp)

/** Writes started from a sheet / page that closes at once outlive it (the toast on refusal still shows). */
internal val TreeWrites = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + Dispatchers.Main)

/** Where a drag would land: [over]/[after] feed the core planner; [into] = a header lights up. */
internal data class DropTarget(val over: String, val after: Boolean, val into: Boolean, val catOrder: List<String>? = null, val lineKey: String = over, val lineAfter: Boolean = after)

/** What the list draws with + the callbacks it needs. */
internal class TreeUi(
    val serverId: String,
    val tree: ChannelTreeFfi,
    val collapsed: Set<String>,
    val rollups: Map<String, HeaderRollupFfi>,
    val dragKey: String?,
    val target: DropTarget?,
    val onToggle: (String) -> Unit,
    val onOpen: (ChannelFfi) -> Unit,
    /** A category's / sub-category's +: opens the Add menu for that category id (CreateMenu.kt). */
    val onCreateChannel: (String) -> Unit,
    val onMenu: (String) -> Unit,
    val onMove: (String) -> Unit,
    val row: @Composable (ChannelFfi, onMenu: () -> Unit, onMove: (() -> Unit)?) -> Unit,
)

/** Display order of the tree's draggable keys, plus which top-level category owns each. */
internal fun treeOwners(tree: ChannelTreeFfi): Map<String, String> {
    val m = HashMap<String, String>()
    tree.categories.forEach { c ->
        val id = c.category.categoryId
        m[c.key] = id
        c.items.forEach { it.leaf?.let { l -> m[l.key] = id }; it.sub?.let { s -> m[s.key] = id; s.items.forEach { l -> m[l.key] = id } } }
    }
    return m
}

/** A label for the row in your hand / screen readers. */
internal fun treeKeyLabel(tree: ChannelTreeFfi, key: String): String {
    tree.top.firstOrNull { it.key == key }?.let { return leafLabel(it) }
    tree.categories.forEach { c ->
        if (c.key == key) return c.category.name
        c.items.forEach { it.leaf?.let { l -> if (l.key == key) return leafLabel(l) }; it.sub?.let { s -> if (s.key == key) return subName(s.category); s.items.forEach { l -> if (l.key == key) return leafLabel(l) } } }
    }
    // The Calls block (Organise uses `cdiv:` for its dividers).
    val ck = if (key.startsWith("cdiv:")) "div:" + key.removePrefix("cdiv:") else key
    tree.callsRows.firstOrNull { it.key == ck }?.let { r -> return r.header?.name ?: r.channel?.name ?: r.divider?.let { d -> d.label?.let { "Divider · $it" } ?: "Divider" } ?: "" }
    return ""
}

private fun leafLabel(l: LayoutLeafFfi) = l.channel?.let { "# ${it.name}" } ?: l.divider?.let { it.label?.let { t -> "Divider · $t" } ?: "Divider" } ?: ""
internal fun subName(c: CategoryFfi) = (c.iconEmoji?.let { "$it " } ?: "") + c.name

/** Every text channel under a category or sub-category (desktop `channelsUnder`). */
internal fun channelsUnder(tree: ChannelTreeFfi, categoryId: String): List<ChannelFfi> {
    tree.categories.firstOrNull { it.category.categoryId == categoryId }?.let { c ->
        return c.items.flatMap { i -> i.leaf?.channel?.let { listOf(it) } ?: i.sub?.items?.mapNotNull { it.channel } ?: emptyList() }
    }
    tree.categories.forEach { c -> c.items.forEach { i -> i.sub?.takeIf { it.category.categoryId == categoryId }?.let { s -> return s.items.mapNotNull { it.channel } } } }
    return emptyList()
}

/** The tree's rows (everything above the Calls block). */
internal fun LazyListScope.channelTreeItems(ui: TreeUi) {
    // Perf (server-view-2): contentType lets the list REUSE a scrolled-off row's composition for the next
    // row of the same kind instead of composing it from scratch while flinging.
    ui.tree.top.forEach { leaf -> item(key = leaf.key, contentType = leafType(leaf)) { Box(clAnimateItem().dropMark(ui, leaf.key)) { Leaf(ui, leaf) } } }
    ui.tree.categories.forEach { sec ->
        val cat = sec.category
        val open = cat.categoryId !in ui.collapsed
        item(key = sec.key, contentType = "category") {
            TreeCategoryHeader(ui, cat, sec.key, !open, clAnimateItem().dropMark(ui, sec.key))
        }
        if (open) sec.items.forEach { it ->
            it.leaf?.let { leaf -> item(key = leaf.key, contentType = leafType(leaf)) { Box(clAnimateItem().dropMark(ui, leaf.key)) { Leaf(ui, leaf) } } }
            it.sub?.let { sub ->
                val subOpen = sub.category.categoryId !in ui.collapsed
                item(key = sub.key, contentType = "sub") { Box(clAnimateItem().subGuide().dropMark(ui, sub.key)) { SubHeader(ui, sub.category, sub.key, !subOpen) } }
                if (subOpen) sub.items.forEach { leaf -> item(key = leaf.key, contentType = "sub-" + leafType(leaf)) { Box(clAnimateItem().subGuide().dropMark(ui, leaf.key)) { Leaf(ui, leaf) } } }
            }
        }
    }
}

private fun leafType(l: LayoutLeafFfi): String = if (l.divider != null) "divider" else when (l.channel?.kind) { "text" -> "text"; null -> "other"; else -> "callrow" }

/** Indent + the guide line of a sub-category block; consecutive rows join into one rule. */
private fun Modifier.subGuide(): Modifier = this.padding(start = 16.dp).drawWithContent {
    drawContent()
    drawLine(Cl.Colors.border, Offset(0.5f, 0f), Offset(0.5f, size.height), 1.dp.toPx())
}

/** The drop line (above / below) or the "into" glow on the row a drag would land on; the row in your hand fades. */
private fun Modifier.dropMark(ui: TreeUi, key: String): Modifier {
    val t = ui.target
    val dragged = ui.dragKey == key
    var m = this
    if (dragged) m = m.graphicsLayer { alpha = 0.3f }
    if (t == null || ui.dragKey == null) return m
    if (t.into && t.over == key) return m.padding(horizontal = 4.dp).background(Cl.Colors.lumeTint, RoundedCornerShape(10.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.45f), RoundedCornerShape(10.dp))
    if (!t.into && t.lineKey == key) return m.drawWithContent {
        drawContent()
        val y = if (t.lineAfter) size.height - 1.5.dp.toPx() else 1.5.dp.toPx()
        drawLine(Cl.Colors.lume, Offset(8.dp.toPx(), y), Offset(size.width - 8.dp.toPx(), y), 3.dp.toPx(), cap = androidx.compose.ui.graphics.StrokeCap.Round)
    }
    return m
}

@Composable
private fun Leaf(ui: TreeUi, leaf: LayoutLeafFfi) {
    val manage = ui.tree.canManage
    leaf.channel?.let { c -> ui.row(c, { ui.onMenu(leaf.key) }, if (manage) ({ ui.onMove(leaf.key) }) else null) }
    leaf.divider?.let { d ->
        val actions = if (manage) listOf(
            CustomAccessibilityAction("Divider options") { ui.onMenu(leaf.key); true },
            CustomAccessibilityAction("Move…") { ui.onMove(leaf.key); true },
        ) else emptyList()
        // Members: purely visual, not a TalkBack stop beyond its words (desktop: no tabindex).
        Box(
            Modifier.fillMaxWidth().padding(horizontal = 6.dp)
                .then(if (manage) Modifier.combinedClickable(remember { MutableInteractionSource() }, null, onLongClickLabel = "Divider options", onClick = {}, onLongClick = { ui.onMenu(leaf.key) }) else Modifier)
                .semantics(mergeDescendants = true) {
                    contentDescription = d.a11y + if (leaf.faded) ", members only see it next to a channel they can see" else ""
                    if (actions.isNotEmpty()) customActions = actions
                },
        ) {
            DividerVisual(d.style, d.label, d.emoji, d.drawColor)
            if (leaf.faded) HiddenFromMembersMark(Modifier.align(Alignment.CenterEnd))
        }
    }
}

/**
 * Desktop ChannelDividerRow `hiddenFromMembers`: a divider members don't see (nothing visible under
 * a labelled one / beside a plain one) is shown to managers with an eye-off mark — never dimmed
 * (the colour must stay readable to judge the style). The icon set has no eye-off: the eye + a slash.
 */
@Composable
internal fun HiddenFromMembersMark(modifier: Modifier = Modifier) {
    Box(modifier.padding(end = 6.dp).size(14.dp).drawWithContent {
        drawContent()
        drawLine(Cl.Colors.faint, Offset(1.5.dp.toPx(), 1.5.dp.toPx()), Offset(size.width - 1.5.dp.toPx(), size.height - 1.5.dp.toPx()), 1.6.dp.toPx(), cap = androidx.compose.ui.graphics.StrokeCap.Round)
    }) { ClIcon(ClIcons.Eye, 14.dp, Cl.Colors.faint) }
}

/**
 * `ChannelDividerVisual` (desktop ChannelDividerRow.tsx, 2026-11-16 round). The label is drawn
 * EXACTLY as typed (no added sparkles, no forced capitals), in the divider's colour:
 *   label   centred between two fading rules (mono)
 *   header  left-aligned (display face), one rule running to the right edge
 *   pill    a tinted capsule centred on a rule
 *   text    tinted text only, centred, no rule
 * line (hairline), dots (• • •), space (blank room). An unknown style draws as a line.
 * [emoji] is ignored: free divider emoji are retired (an emoji lives in the label now).
 */
@Composable
internal fun DividerVisual(style: String, label: String?, @Suppress("UNUSED_PARAMETER") emoji: String?, color: String, compact: Boolean = false) {
    val c = hexColor(color) ?: Cl.Colors.glow
    val text = label?.takeIf { it.isNotEmpty() }
    val vTop = if (compact) 4.dp else 12.dp
    val vBottom = if (compact) 4.dp else 5.dp
    when (style) {
        "label" -> {
            val rule = Brush.horizontalGradient(listOf(Color.Transparent, c.copy(alpha = 0.55f), Color.Transparent))
            CappedRuleRow(0.8f, 10.dp, Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = if (compact) 4.dp else 14.dp, bottom = if (compact) 4.dp else 6.dp),
                left = { Box(Modifier.fillMaxWidth().height(1.dp).background(rule)) },
                label = text?.let { t -> { ClText(t, DividerLabelStyle, color = c, maxLines = 1) } },
                right = if (text != null) ({ Box(Modifier.fillMaxWidth().height(1.dp).background(rule)) }) else null)
        }
        "header" -> CappedRuleRow(0.75f, 8.dp, Modifier.fillMaxWidth().padding(start = 10.dp, end = 10.dp, top = vTop, bottom = vBottom),
            left = null,
            label = text?.let { t -> { ClText(t, DividerDisplayStyle, color = c, maxLines = 1) } },
            right = { Box(Modifier.fillMaxWidth().height(1.dp).background(Brush.horizontalGradient(listOf(c.copy(alpha = 0.6f), c.copy(alpha = 0.08f))))) })
        "pill" -> CappedRuleRow(0.78f, 8.dp, Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = vTop, bottom = if (compact) 4.dp else 6.dp),
            left = { Box(Modifier.fillMaxWidth().height(1.dp).background(c.copy(alpha = 0.35f))) },
            label = text?.let { t -> { ClText(t, DividerLabelStyle, color = c, maxLines = 1,
                modifier = Modifier.background(c.copy(alpha = 0.14f), RoundedCornerShape(50)).border(1.dp, c.copy(alpha = 0.45f), RoundedCornerShape(50)).padding(horizontal = 10.dp, vertical = 2.dp)) } },
            right = if (text != null) ({ Box(Modifier.fillMaxWidth().height(1.dp).background(c.copy(alpha = 0.35f))) }) else null)
        "text" -> ClText(text ?: "", DividerDisplayStyle.copy(textAlign = TextAlign.Center), color = c, maxLines = 1,
            modifier = Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = if (compact) 6.dp else 12.dp, bottom = vBottom))
        "dots" -> ClText("• • •", TextStyle(fontSize = 10.sp, lineHeight = 14.sp, letterSpacing = 0.6.em, textAlign = TextAlign.Center), color = Cl.Colors.faint,
            modifier = Modifier.fillMaxWidth().padding(vertical = if (compact) 4.dp else 6.dp))
        "space" -> if (compact) Box(Modifier.fillMaxWidth().height(24.dp).drawWithContent {
            drawRoundRect(Cl.Colors.border, style = Stroke(1.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 3.dp.toPx()))), cornerRadius = androidx.compose.ui.geometry.CornerRadius(5.dp.toPx()))
        }) else Spacer(Modifier.height(14.dp))
        else -> Box(Modifier.fillMaxWidth().padding(horizontal = if (compact) 6.dp else 10.dp, vertical = if (compact) 12.dp else 10.dp).height(1.dp).background(Cl.Colors.border))
    }
}

/**
 * A divider row: an optional rule, the label (capped at [cap] of the width, ellipsised), an optional
 * rule; the rules share what the label leaves (min 12 dp each), vertically centred. A plain Layout (not
 * BoxWithConstraints) so it also works inside rows that ask for intrinsic sizes (Organise's rows do).
 */
@Composable
private fun CappedRuleRow(cap: Float, gap: androidx.compose.ui.unit.Dp, modifier: Modifier, left: (@Composable () -> Unit)?, label: (@Composable () -> Unit)?, right: (@Composable () -> Unit)?) {
    androidx.compose.ui.layout.Layout(content = {
        Box(Modifier.layoutId("l")) { left?.invoke() }
        Box(Modifier.layoutId("t")) { label?.invoke() }
        Box(Modifier.layoutId("r")) { right?.invoke() }
    }, modifier = modifier) { ms, cs ->
        val w = if (cs.hasBoundedWidth) cs.maxWidth else 600.dp.roundToPx()
        val g = gap.roundToPx()
        val minRule = 12.dp.roundToPx()
        val t = ms.first { it.layoutId == "t" }.measure(androidx.compose.ui.unit.Constraints(maxWidth = if (label == null) 0 else (w * cap).toInt()))
        val rules = listOfNotNull(left?.let { "l" }, right?.let { "r" })
        val gaps = if (label == null) 0 else rules.size * g
        val each = if (rules.isEmpty()) 0 else ((w - t.width - gaps) / rules.size).coerceAtLeast(minRule)
        val l = ms.first { it.layoutId == "l" }.measure(androidx.compose.ui.unit.Constraints.fixedWidth(if (left != null) each else 0))
        val r = ms.first { it.layoutId == "r" }.measure(androidx.compose.ui.unit.Constraints.fixedWidth(if (right != null) each else 0))
        val h = maxOf(t.height, l.height, r.height)
        layout(w, h) {
            var x = 0
            l.placeRelative(x, (h - l.height) / 2); if (left != null) x += l.width + (if (label != null) g else 0)
            t.placeRelative(x, (h - t.height) / 2); if (label != null) x += t.width + (if (right != null) g else 0)
            r.placeRelative(x, (h - r.height) / 2)
        }
    }
}

internal fun hexColor(hex: String?): Color? {
    val h = hex?.takeIf { it.length == 7 && it[0] == '#' }?.substring(1)?.toLongOrNull(16) ?: return null
    return Color(0xFF000000 or h)
}

@Composable
private fun RollupMark(r: HeaderRollupFfi?) {
    if (r == null) return
    Box(Modifier.size(7.dp).background(when (r.kind.toInt()) { 2 -> Cl.Colors.flash; 1 -> Cl.Colors.lume; else -> Cl.Colors.faint }, CircleShape))
    if (r.count > 0u) ClText(if (r.count > 99u) "99+" else r.count.toString(), RollupCount, color = Cl.Colors.faint)
}

private fun rollupWords(r: HeaderRollupFfi?) = when { r == null -> ""; r.kind.toInt() == 2 -> ", ${r.count} mention${if (r.count == 1u) "" else "s"}"; r.kind.toInt() == 1 -> ", unread"; else -> "" }

@Composable
private fun TreeCategoryHeader(ui: TreeUi, cat: CategoryFfi, key: String, isCollapsed: Boolean, modifier: Modifier) {
    val r = if (isCollapsed) ui.rollups[cat.categoryId] else null
    val manage = ui.tree.canManage
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.Bottom) {
        Row(
            Modifier.weight(1f).heightIn(min = 48.dp).combinedClickable(onClickLabel = if (isCollapsed) "Expand" else "Collapse", onLongClickLabel = "Category options", onClick = { ui.onToggle(cat.categoryId) }, onLongClick = { ui.onMenu(key) })
                .semantics(mergeDescendants = true) {
                    heading()
                    contentDescription = "${cat.name}, category${rollupWords(r)}"
                    stateDescription = if (isCollapsed) "Collapsed" else "Expanded"
                }
                .padding(start = if (cat.headerStyle != null) 8.dp else 14.dp, end = if (cat.headerStyle != null) 6.dp else 14.dp, top = if (cat.headerStyle != null) 8.dp else 14.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            CategoryHeading(cat, isCollapsed, r)
        }
        if (manage) Box(
            Modifier.padding(end = 6.dp).size(40.dp).clip(CircleShape).clickable(onClickLabel = "Add to ${cat.name}") { ui.onCreateChannel(cat.categoryId) }
                .semantics { contentDescription = "Add to ${cat.name}" },
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Plus, 16.dp, Cl.Colors.muted) }
    }
}

/**
 * Desktop CategoryHeading: the inside of a TOP-LEVEL category header (channel list AND the Calls
 * block). An ordinary category: its uppercase label, the turning chevron, the rollup. A DIVIDER
 * CATEGORY (`headerStyle` set, owner 2026-11-17): a chevron in the divider colour, then the
 * labelled divider itself carrying the category's name, then the rollup.
 */
@Composable
internal fun androidx.compose.foundation.layout.RowScope.CategoryHeading(cat: CategoryFfi, isCollapsed: Boolean, r: HeaderRollupFfi?, icon: ClIconData? = null) {
    val turn by animateFloatAsState(if (isCollapsed) -90f else 0f, clSpring(Cl.Springs.Snappy.stiffness, Cl.Springs.Snappy.damping), label = "chevron")
    val look = cat.headerStyle
    if (look != null) {
        val c = hexColor(cat.headerDrawColor) ?: Cl.Colors.glow
        ClIcon(ClIcons.ChevronDown, 14.dp, c.copy(alpha = 0.85f), modifier = Modifier.graphicsLayer { rotationZ = turn })
        Box(Modifier.weight(1f)) { DividerVisual(look, cat.name, null, cat.headerDrawColor, compact = true) }
        RollupMark(r)
        return
    }
    icon?.let { ClIcon(it, 12.dp, Cl.Colors.faint) }
    val muted = rememberCategoryMuted(cat.categoryId)   // timed mute: dimmed label + the bell-off glyph (desktop CategoryHeading)
    ClText(cat.name, CatStyle, ClTone.Tertiary, uppercase = true, maxLines = 1, modifier = Modifier.weight(1f, fill = false).then(if (muted) Modifier.graphicsLayer { alpha = 0.6f } else Modifier))
    if (muted) MutedGlyph(12)
    ClIcon(ClIcons.ChevronDown, 12.dp, Cl.Colors.faint, modifier = Modifier.graphicsLayer { rotationZ = turn })
    RollupMark(r)
}

@Composable
private fun SubHeader(ui: TreeUi, cat: CategoryFfi, key: String, isCollapsed: Boolean) {
    val r = if (isCollapsed) ui.rollups[cat.categoryId] else null
    val manage = ui.tree.canManage
    val actions = buildList {
        if (manage) add(CustomAccessibilityAction("Move…") { ui.onMove(key); true })
    }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Row(
            Modifier.weight(1f).heightIn(min = 48.dp).padding(start = 4.dp).clip(RoundedCornerShape(8.dp))
                .combinedClickable(onClickLabel = if (isCollapsed) "Expand" else "Collapse", onLongClickLabel = "Sub-category options", onClick = { ui.onToggle(cat.categoryId) }, onLongClick = { ui.onMenu(key) })
                .semantics(mergeDescendants = true) {
                    contentDescription = "${cat.name}, sub-category${rollupWords(r)}"
                    stateDescription = if (isCollapsed) "Collapsed" else "Expanded"
                    customActions = actions
                }
                .padding(start = 8.dp, end = 10.dp, top = 8.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            ClIcon(if (isCollapsed) ClIcons.ChevronRight else ClIcons.ChevronDown, 12.dp, Cl.Colors.faint)
            // An approved icon (current API); a left-over free emoji still shows until it is cleared.
            channelIconOf(cat.iconName)?.let { ClIcon(it, 14.dp, if (isCollapsed) Cl.Colors.faint else Cl.Colors.muted) } ?: cat.iconEmoji?.let { ClText(it, TextStyle(fontSize = 14.sp, lineHeight = 18.sp)) }
            val muted = rememberCategoryMuted(cat.categoryId)
            ClText(cat.name, SubStyle, color = if (isCollapsed) Cl.Colors.faint else Cl.Colors.muted, maxLines = 1, modifier = Modifier.weight(1f, fill = false).then(if (muted) Modifier.graphicsLayer { alpha = 0.6f } else Modifier))
            if (muted) MutedGlyph(12)
            RollupMark(r)
        }
        if (manage) Box(
            Modifier.padding(end = 6.dp).size(40.dp).clip(CircleShape).clickable(onClickLabel = "Add to ${cat.name}") { ui.onCreateChannel(cat.categoryId) }
                .semantics { contentDescription = "Add to ${cat.name}" },
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Plus, 15.dp, Cl.Colors.faint) }
    }
}

// ── quick-action sheets (hold a row; docs/design/channel-flows.md §4) ──────────────────────
// Arranging lives in Organise (ChannelOrganise.kt); these sheets are the short list of what a
// person does to ONE row, members see only what they can use.

/** What the list's sheets / pages need to do. */
internal class TreeActions(
    val createChannel: (String?) -> Unit,
    val createCategory: () -> Unit,
    val createSub: (String) -> Unit,
    val addDivider: (String?) -> Unit,
    val editCategory: (CategoryFfi, Boolean) -> Unit,
    val editDivider: (DividerFfi) -> Unit,
    val move: (String) -> Unit,
    val delete: (CategoryFfi) -> Unit,
    val deleteDivider: (DividerFfi) -> Unit,
    val organise: () -> Unit = {},
    val createCallsChannel: (String?) -> Unit = {},
    val createCallsCategory: () -> Unit = {},
    /** A divider in the Calls block: at its top (null) or in a Calls category. */
    val addCallsDivider: (String?) -> Unit = {},
)

/** A quick-action sheet: a small title, then groups of rows. */
@Composable
internal fun QuickSheet(title: String, onDismiss: () -> Unit, content: @Composable androidx.compose.foundation.layout.ColumnScope.(go: (() -> Unit) -> Unit) -> Unit) {
    chat.cipherline.nativeapp.design.ClSheetIf(true, onDismiss = onDismiss) { closer ->
        val maxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.85f).dp
        Column(Modifier.fillMaxWidth().heightIn(max = maxH).verticalScroll(rememberScrollState()).padding(horizontal = 14.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, modifier = Modifier.padding(start = 6.dp))
            content { f -> closer.close(); f() }
        }
    }
}

/**
 * Hold a category or sub-category. Everyone: Mark as Read, Copy ID. Managers: add here (channel /
 * sub-category / divider), its settings, Organise, delete. Moving and nesting are in Organise and
 * in the settings' "Sits in".
 */
@Composable
internal fun CategoryMenuSheet(serverId: String, tree: ChannelTreeFfi, cat: CategoryFfi, act: TreeActions, onDismiss: () -> Unit) {
    val calls = cat.kind == "huddle"
    // A Calls category is never in the text tree: it is top-level, not a sub-category.
    val isSub = !calls && tree.categories.none { it.category.categoryId == cat.categoryId }
    val noun = if (isSub) "sub-category" else "category"
    val inside = remember(tree, cat.categoryId) { channelsUnder(tree, cat.categoryId) }
    val hasUnread = inside.any { it.unread > 0u || it.mentions > 0u }
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    val manage = tree.canManage
    val v2 = tree.layoutSupported
    QuickSheet(if (isSub) "${subName(cat)} · sub-category" else cat.name.uppercase(), onDismiss) { go ->
        FlowGroup {
            FlowItem("Mark as Read", icon = ClIcons.Check, first = true, chevron = false, enabled = hasUnread) { go { inside.forEach { Core.engine.markChannelRead(it.channelId) } } }
            FlowItem("Copy ${noun} ID", icon = ClIcons.Copy, chevron = false) { go { clipboard.setText(androidx.compose.ui.text.AnnotatedString(cat.categoryId)); FlowSnack.show("ID copied") } }
        }
        // Desktop "Mute Category" / "Mute Sub-category" ▸ durations; muted: "Unmute …" + "Muted until 3:45 PM".
        FlowGroup { MuteRows(cat.categoryId, if (isSub) "Sub-category" else "Category", first = true) }
        if (manage) {
            // The same entries as the header's + (CreateMenu.kt).
            CreateHereGroup(serverId, "cat:${cat.categoryId}", act, go)
            FlowGroup {
                FlowItem(if (isSub) "Sub-category settings" else "Category settings", icon = ClIcons.Sliders, first = true) { go { act.editCategory(cat, false) } }
                FlowItem("Organise channels", icon = ClIcons.Expand) { go { act.organise() } }
            }
            FlowGroup(danger = true) { FlowItem("Delete $noun", icon = ClIcons.Delete, first = true, danger = true, chevron = false) { go { act.delete(cat) } } }
        }
    }
}

/** Hold a divider (managers only). */
@Composable
internal fun DividerMenuSheet(d: DividerFfi, act: TreeActions, onDismiss: () -> Unit) {
    QuickSheet(d.label?.let { "Divider · $it" } ?: "Divider", onDismiss) { go ->
        FlowGroup {
            FlowItem("Edit divider", icon = ClIcons.Edit, first = true) { go { act.editDivider(d) } }
            FlowItem("Move to…", icon = ClIcons.Expand) { go { act.move("div:" + d.dividerId) } }
        }
        FlowGroup(danger = true) { FlowItem("Delete divider", icon = ClIcons.Delete, first = true, danger = true, chevron = false) { go { act.deleteDivider(d) } } }
    }
}

/** The server menu's "Create…" (managers): the top-level Add entries (CreateMenu.kt), and Organise. */
@Composable
internal fun CreateMenuSheet(tree: ChannelTreeFfi, serverId: String, act: TreeActions, onDismiss: () -> Unit) {
    CreateHereSheet(serverId, "top", "Create", act, onDismiss) { go ->
        FlowGroup { FlowItem("Organise channels", icon = ClIcons.Expand, first = true) { go { act.organise() } } }
    }
}

/** "Move to…": every place the item can go without dragging (core `layout_move_targets`), in words. */
@Composable
internal fun MoveSheet(serverId: String, key: String, title: String, onDismiss: () -> Unit) {
    var targets by remember(key) { mutableStateOf<List<uniffi.cl_ffi.MoveTargetFfi>?>(null) }
    LaunchedEffect(key) { targets = withContext(Dispatchers.IO) { Core.engine.layoutMoveTargets(serverId, key) } }
    QuickSheet("Move $title", onDismiss) { go ->
        when (val t = targets) {
            null -> ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(8.dp))
            else -> if (t.isEmpty()) ClText("There's nowhere else this can go.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(8.dp))
            else FlowGroup {
                t.forEachIndexed { i, m ->
                    FlowItem(m.label, icon = if (m.label == "Move up") ClIcons.ChevronUp else if (m.label == "Move down") ClIcons.ChevronDown else ClIcons.ChevronRight, first = i == 0, chevron = false) {
                        go {
                            TreeWrites.launch {
                                runCatching { Core.engine.applyLayoutDrop(serverId, key, m.over, m.after) }
                                    .onSuccess { FlowSnack.show("Moved") }
                                    .onFailure { FlowSnack.show(it.adminMessage("Couldn't move that. It's back where it was.")) }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Divider delete: "Only the divider goes; channels stay where they are." */
@Composable
internal fun DividerDeleteSheet(serverId: String, d: DividerFfi, onDeleted: () -> Unit = {}, onDismiss: () -> Unit) {
    FlowConfirmSheet(d.label?.let { "Delete the \"$it\" divider?" } ?: "Delete this divider?", "Only the divider goes; channels stay where they are.", "Delete divider", onConfirm = {
        TreeWrites.launch { runCatching { Core.engine.deleteDivider(serverId, d.dividerId) }.onFailure { FlowSnack.show(it.adminMessage("Couldn't delete that divider. It's back in the list.")) } }
        onDeleted()
    }, onDismiss = onDismiss)
}

// ── the divider page (DividerFormDialog, phone-shaped) ─────────────────────────────────────

/** [calls] = a divider for the Calls block (desktop: `list_kind: calls`). */
internal data class DividerEditTarget(val container: String?, val containerName: String?, val divider: DividerFfi?, val calls: Boolean = false)

/** Desktop DividerFormDialog's names, in its tile order. */
internal val STYLE_NAMES = listOf("label" to "Centred", "header" to "Header", "pill" to "Pill", "text" to "Text", "line" to "Line", "dots" to "Dots", "space" to "Blank space")

/**
 * Style tiles, each its own live preview (a radio group for TalkBack), [perRow] to a row. Shared
 * by the divider page (all seven) and the category page's divider look (the four label styles).
 */
@Composable
internal fun DividerStyleTiles(styles: List<Pair<String, String>>, selected: String, color: String, onPick: (String) -> Unit, perRow: Int = 4, sample: String? = null) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        styles.chunked(perRow).forEach { row ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { (id, name) ->
                    val on = selected == id
                    Column(
                        Modifier.weight(1f).heightIn(min = 72.dp).clip(RoundedCornerShape(12.dp)).background(if (on) Cl.Colors.lumeTint else Cl.Colors.deep)
                            .border(if (on) 2.dp else 1.dp, if (on) Cl.Colors.lume else Cl.Colors.border, RoundedCornerShape(12.dp))
                            .clickable { onPick(id) }
                            .semantics(mergeDescendants = true) { contentDescription = "$name style"; stateDescription = if (on) "Selected" else "Not selected" }
                            .padding(6.dp),
                        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Box(Modifier.fillMaxWidth().heightIn(min = 30.dp), contentAlignment = Alignment.Center) {
                            DividerVisual(id, if (uniffi.cl_ffi.isLabelDividerStyle(id)) (sample ?: "Label") else null, null, color, compact = true)
                        }
                        ClText(name, Cl.Roles.caption, if (on) ClTone.Accent else ClTone.Tertiary, maxLines = 1)
                    }
                }
                repeat(perRow - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

/** The colour presets + custom `#rrggbb` (desktop LayoutColorPicker), Glow gold = default (null). */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun DividerColorGroup(color: String?, onColor: (String?) -> Unit, title: String = "Colour") {
    val presets = remember { uniffi.cl_ffi.dividerColorPresets() }
    val default = presets.first()
    var custom by remember { mutableStateOf(false) }
    if (custom) CustomColorDialog(color ?: default, onPick = { onColor(it.takeIf { c -> c != default }); custom = false }, onDismiss = { custom = false })
    FlowGroup(title) {
        FlowRow(Modifier.padding(10.dp), horizontalArrangement = Arrangement.spacedBy(2.dp)) {
            presets.forEach { hex ->
                val current = (color ?: default) == hex
                Box(
                    Modifier.size(48.dp).clip(CircleShape).clickable { onColor(if (hex == default) null else hex) }
                        .semantics { contentDescription = "Colour $hex" + if (hex == default) " (default)" else ""; stateDescription = if (current) "Selected" else "" },
                    contentAlignment = Alignment.Center,
                ) {
                    Box(Modifier.size(32.dp).background(hexColor(hex) ?: Cl.Colors.glow, CircleShape).border(2.5.dp, if (current) Cl.Colors.text else Color.Transparent, CircleShape), contentAlignment = Alignment.Center) {
                        if (current) ClIcon(ClIcons.Check, 14.dp, Cl.Colors.abyss, strokeWidth = 3f)
                    }
                }
            }
        }
        val isCustom = color != null && color !in presets
        FlowItem(if (isCustom) "Custom colour $color" else "Custom colour…", icon = ClIcons.Edit) { custom = true }
        if (color != null) FlowItem("Back to the default colour", icon = ClIcons.Refresh, chevron = false) { onColor(null) }
    }
}

/** Live preview on top (never under the keyboard), seven style tiles, then label + colour for the label styles. */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun DividerEditorPage(server: ServerFfi, target: DividerEditTarget, onDismiss: () -> Unit, onDirty: (Boolean) -> Unit = {}) {
    val sid = server.serverId
    val d = target.divider
    var style by remember { mutableStateOf(d?.style ?: "label") }
    var label by remember { mutableStateOf(d?.label ?: "") }
    var color by remember { mutableStateOf(d?.color) }
    var confirmDelete by remember { mutableStateOf(false) }
    val presets = remember { uniffi.cl_ffi.dividerColorPresets() }
    val default = presets.first()
    val labelled = uniffi.cl_ffi.isLabelDividerStyle(style)
    val trimmed = label.trim()
    val labelError = if (labelled) uniffi.cl_ffi.dividerLabelError(trimmed) else null
    val graphemes = remember(label) { java.text.BreakIterator.getCharacterInstance().let { it.setText(label); var n = 0; while (it.next() != java.text.BreakIterator.DONE) n++; n } }
    val values = if (labelled) listOf(style, trimmed.ifEmpty { null }, color) else listOf(style, null, null)
    val dirty = d == null || values != listOf(d.style, d.label, d.color)
    val canSubmit = labelError == null && dirty
    val leave = rememberDiscardGuard(d != null && dirty, onDirty, onDismiss)
    if (confirmDelete && d != null) DividerDeleteSheet(sid, d, onDeleted = { onDirty(false); onDismiss() }) { confirmDelete = false }
    fun submit() {
        if (!canSubmit) return
        val (st, lb, co) = values
        onDirty(false); onDismiss()
        TreeWrites.launch {
            runCatching {
                if (d == null) Core.engine.createDivider(sid, target.container, st!!, lb, null, co, target.calls)
                else Core.engine.updateDivider(sid, d.dividerId, st!!, lb, null, co)
            }.onSuccess { FlowSnack.show(if (d == null) "Divider added" else "Divider saved") }
             .onFailure { FlowSnack.show(it.adminMessage(if (d == null) "Couldn't add that divider." else "Couldn't save that divider. It's back as it was.")) }
        }
    }
    FlowPage(if (d != null) "Edit divider" else "Add a divider", target.containerName?.let { "In $it" } ?: if (d == null) (if (target.calls) "At the top of Calls" else "At the top of the list") else null, onBack = leave, bottomBar = {
        ClButton(if (d != null) "Save divider" else "Add divider", { submit() }, Modifier.fillMaxWidth(), enabled = canSubmit, fullWidth = true)
    }) {
        // The live preview, between two sample channels.
        Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(16.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.3f), RoundedCornerShape(16.dp)).padding(vertical = 8.dp)
            .semantics(mergeDescendants = true) { contentDescription = "Preview" }) {
            ClText(if (target.calls) "🔊 lounge" else "# announcements", Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp))
            DividerVisual(style, if (labelled) trimmed.ifEmpty { null } else null, null, color ?: default)
            ClText(if (target.calls) "🔊 squad" else "# general", Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp))
        }
        // Seven style tiles (desktop order), each its own live preview.
        DividerStyleTiles(STYLE_NAMES, style, color ?: default, { style = it }, perRow = 3)
        if (labelled) {
            // The label is drawn exactly as typed; an emoji goes in the label itself (free divider emoji are retired).
            FlowField(label, { v ->
                // Refuse the 33rd character instead of erroring after it (shared display-name rule: 32 graphemes).
                val it2 = java.text.BreakIterator.getCharacterInstance(); it2.setText(v); var n = 0; var end = 0
                while (true) { val nx = it2.next(); if (nx == java.text.BreakIterator.DONE) break; n++; if (n > 32) break; end = nx }
                label = if (n > 32) v.substring(0, end) else v
            }, "✨ Community (optional)", Modifier.fillMaxWidth(), label = "Label", error = labelError, counter = "$graphemes/32")
            DividerColorGroup(color, { color = it })
        }
        if (d != null) FlowGroup(danger = true) { FlowItem("Delete divider", icon = ClIcons.Delete, first = true, danger = true, chevron = false) { confirmDelete = true } }
        FlowEndSpace()
    }
}

/** The single-emoji field (desktop LayoutEmojiField): tap to pick, a small "×" clears. */
@Composable
internal fun EmojiFieldButton(value: String?, label: String, onPick: () -> Unit, onClear: () -> Unit) {
    Box(
        Modifier.size(52.dp).clip(RoundedCornerShape(14.dp)).background(Cl.Colors.surface).border(1.dp, Cl.Colors.border, RoundedCornerShape(14.dp))
            .clickable(onClickLabel = "Pick an emoji", onClick = onPick)
            .semantics { contentDescription = "$label: ${value ?: "none"}"; if (value != null) customActions = listOf(CustomAccessibilityAction("Remove emoji") { onClear(); true }) },
        contentAlignment = Alignment.Center,
    ) {
        if (value != null) ClText(value, TextStyle(fontSize = 22.sp, lineHeight = 26.sp)) else ClIcon(ClIcons.Emoji, 22.dp, Cl.Colors.muted)
        if (value != null) Box(Modifier.align(Alignment.TopEnd).size(20.dp).clip(CircleShape).background(Cl.Colors.raise).clickable(onClick = onClear), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Close, 10.dp, Cl.Colors.muted) }
    }
}

/** A custom colour: the app's own colour picker (saturation square, hue, hex — ProfileTheme.kt `ColourPicker`,
 *  desktop's ColourSwatchButton), stored as desktop stores it (strict `#rrggbb`, normalizeDividerColor). */
@Composable
private fun CustomColorDialog(initial: String, onPick: (String) -> Unit, onDismiss: () -> Unit) {
    var hex by remember { mutableStateOf(uniffi.cl_ffi.normalizeDividerColor(initial) ?: "#ffc94d") }
    val ok = uniffi.cl_ffi.normalizeDividerColor(hex.trim())
    androidx.compose.ui.window.Dialog(onDismissRequest = onDismiss) {
        Column(Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(18.dp)).padding(18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Divider colour", Cl.Roles.modalTitle)
            // Live preview in the colour being picked.
            Box(Modifier.fillMaxWidth()) { DividerVisual("pill", "Label", null, ok ?: "#ffc94d", compact = true) }
            ColourPicker(ok ?: "#ffc94d", "Divider colour") { hex = it }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                ClButton("Use colour", { ok?.let(onPick) }, enabled = ok != null, size = ClButtonSize.Sm)
            }
        }
    }
}

/** The row in your hand while dragging. */
@Composable
internal fun DragGhost(label: String, modifier: Modifier) {
    Row(
        modifier.padding(horizontal = 10.dp).heightIn(min = 48.dp).widthIn(max = 300.dp)
            .background(Cl.Colors.raise, RoundedCornerShape(12.dp)).border(1.5.dp, Cl.Colors.lume, RoundedCornerShape(12.dp)).padding(horizontal = 16.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) { ClText(label, Cl.Roles.rowTitle, maxLines = 1) }
}
