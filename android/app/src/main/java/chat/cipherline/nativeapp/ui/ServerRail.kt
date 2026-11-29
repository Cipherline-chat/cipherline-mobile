package chat.cipherline.nativeapp.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.clSpring
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.RailItemFfi
import uniffi.cl_ffi.ServerFfi

// The server rail (owner 2026-11-15; Edit button dropped 2026-11-16: "you can tap and hold anyway to
// move stuff around"). Desktop's
// rail model is the core's (`rail.rs` = desktop `serverFolders.ts`, one v2 layout per account):
// servers and FOLDERS interleaved in one order. On the phone a folder opens IN the rail (tap to
// expand / collapse, remembered per device) instead of desktop's popover, so its servers are rows
// you can drag like any other: the dnd keys are desktop's — `srv:` a top-level server, `fld:` a
// folder, `fsrv:` a server shown inside an open folder — and a finished drag goes through the
// core's `resolveRailDrop` + `applyRailDrop` port, so every outcome is exactly desktop's.
//
// Gestures: hold a tile and drag. Over the top /
// bottom quarter of a tile a line shows where it lands; holding over the MIDDLE of a server or a
// folder for desktop's 450 ms dwell arms a merge (the target rings and grows, a tick) = make a
// folder / put it in that folder. A hold without moving opens the tile's menu, as before. Near the
// rail's top / bottom edge the rail scrolls. Screen readers get Move up / Move down / folder
// actions on every tile instead of dragging. A folder's rename / colour / ungroup sheet opens on a
// hold-without-moving of its tile (and from its TalkBack "Folder options" action).
//
// The top of the rail (rail-banner lane, owner 2026-11-16): the open server's banner runs across
// the rail too and fades out into the rail's background ([RailTop]); the tiles themselves do NOT
// fade (owner 2026-11-16) — they scroll at full opacity and are clipped at the status bar. Both are
// stepped bands (no gradient shader: gradients in this header took the farm emulator's software
// GPU down, see docs/handoff/server-rail.md).

private const val TILE = 46
private const val GAP = 6
private const val STEP = TILE + GAP
private const val PAD = 6
/** The rail track's one corner radius: clip, fill and outline (ios-profile items 4/5). */
private const val RAIL_RADIUS = 16
private const val RAIL_W = 66
private const val EXPANDED_KEY = "rail.expanded_folders"
/** Desktop `MERGE_DWELL_MS`. */
private const val MERGE_DWELL_MS = 450L
/** Desktop `EDGE_FRACTION`: the outer quarter of a tile always means "reorder". */
private const val EDGE_FRACTION = 0.25f

private val RailBadge = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 10.sp, lineHeight = 12.sp)

/** One drawn row of the rail. [key] is the desktop dnd key. */
internal sealed class RailRow(val key: String) {
    class Top(val server: ServerFfi) : RailRow("srv:" + server.serverId)
    class Head(val folder: RailItemFfi, val open: Boolean) : RailRow("fld:" + folder.id)
    class Member(val folder: RailItemFfi, val server: ServerFfi, val last: Boolean) : RailRow("fsrv:" + server.serverId)
}

internal fun railFolderTint(color: String?): Color = when (color) {
    "lume" -> Cl.Colors.lume; "glow" -> Cl.Colors.glow; "flash" -> Cl.Colors.flash; "ok" -> Cl.Colors.ok; else -> Cl.Colors.muted
}

private fun loadExpanded(): Set<String> =
    runCatching { Core.engine.setting(EXPANDED_KEY) }.getOrNull().orEmpty().split('\n').filter { it.isNotBlank() }.toSet()

/**
 * The top of the rail. [solid]: the banner shows untouched down to here (and the list is fully
 * hidden above it); [fade]: then it fades into the rail's background over this much while the list
 * fades in; [listTop]: where the first tile sits at rest. [banner] false = no banner behind the
 * rail: the background is solid, and only the list fades (under the status bar).
 */
internal data class RailTop(val fadeTop: Dp, val fadeBottom: Dp, val maskTop: Dp, val maskBottom: Dp, val listTop: Dp, val banner: Boolean)

/** Bands in every masthead fade (rail, header, list mask): the same steps everywhere. */
internal const val MASTHEAD_BANDS = 32

/** Coverage of the surface colour at band [i] of [n] (0 → 1, the last band exactly 1).
 *  ui-4 (owner 2026-11-17, phone: "it starts off too strong — there's a clear line from where it starts to no gradient"):
 *  the old ease-out (1 − (1 − t)²) left the top at full slope — a visible edge where the darkening began. Now
 *  SMOOTHERSTEP (6t⁵ − 15t⁴ + 10t³): 0 with zero slope AND zero curvature at the top (no Mach line), the same at the
 *  bottom (it lands on the page colour with no seam), and the fade runs over the WHOLE masthead from the top of the
 *  screen (fadeTop 0), so the ramp is longer and gentler. Legibility on a white banner: the name's cap height sits at
 *  t ≈ 0.72–0.86 (cover 0.86–0.97), plus desktop's text shadow — measured in docs/handoff/ui-4.md. Band i samples its
 *  middle, so the first band is ~0, never a step. */
internal fun mastheadCover(i: Int, n: Int): Float { val t = ((i + 0.5f) / n).coerceIn(0f, 1f); return if (i >= n - 1) 1f else (t * t * t * (t * (t * 6f - 15f) + 10f)).coerceIn(0f, 1f) }

/**
 * THE masthead fade (owner 2026-11-16: "I want the server rail to fade into it the same way the top
 * of the channel list does"): the banner dissolves into the surface colour from [top] to [bottom]
 * in [MASTHEAD_BANDS] stepped bands (no gradient shader — see the header note), solid below if
 * [fillBelow]. The header and the rail both call this with the same top / bottom, so the fade is one
 * line across the whole width.
 */
internal fun androidx.compose.ui.graphics.drawscope.DrawScope.drawMastheadFade(top: Float, bottom: Float, color: Color, fillBelow: Boolean) {
    // ui-3 (owner 2026-11-17, white banner): 32 bands left visible grey steps over a ~200 px fade. One band per
    // pixel row now — still plain rects (no gradient shader), so the software-GPU note above holds; no visible steps.
    val n = maxOf(MASTHEAD_BANDS, kotlin.math.ceil(bottom - top).toInt()); val band = (bottom - top) / n
    for (i in 0 until n) drawBand(top, band, i, color.copy(alpha = mastheadCover(i, n)))
    if (fillBelow && size.height > bottom) drawRect(color, Offset(0f, kotlin.math.round(bottom)), Size(size.width, size.height - kotlin.math.round(bottom)))
}

/**
 * Band [i] of a stepped fade starting at [y0], [band] px each, snapped to whole pixels so
 * neighbours abut exactly (overlapping translucent bands drew a darker line at every seam).
 */
internal fun androidx.compose.ui.graphics.drawscope.DrawScope.drawBand(y0: Float, band: Float, i: Int, color: Color, blend: BlendMode = BlendMode.SrcOver) {
    val top = kotlin.math.round(y0 + i * band); val bottom = kotlin.math.round(y0 + (i + 1) * band)
    if (bottom > top) drawRect(color, Offset(0f, top), Size(size.width, bottom - top), blendMode = blend)
}

/** Where a drag would land right now. */
private data class Target(val overKey: String?, val after: Boolean, val merge: Boolean, val lineIndex: Int?, val lineAfter: Boolean)

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
internal fun ServerRailPane(
    servers: List<ServerFfi>,
    items: List<RailItemFfi>,
    selectedId: String?,
    bottom: Dp,
    top: RailTop,
    onSelect: (String) -> Unit,
    onPlus: () -> Unit,
    onMenu: (ServerFfi) -> Unit,
    onFolder: (String) -> Unit,
    onChanged: () -> Unit,
    onMenuCancel: () -> Unit = {},
) {
    val byId = remember(servers) { servers.associateBy { it.serverId } }
    var expanded by remember { mutableStateOf(loadExpanded()) }
    fun setExpanded(next: Set<String>) {
        expanded = next
        runCatching { Core.engine.setSetting(EXPANDED_KEY, next.joinToString("\n")) }
    }
    // Drag state (null = not dragging).
    var dragKey by remember { mutableStateOf<String?>(null) }
    var dragY by remember { mutableStateOf(0f) }        // pointer, in the rail viewport (px)
    var grabDy by remember { mutableStateOf(0f) }       // pointer − tile top at pick-up (px)
    var target by remember { mutableStateOf<Target?>(null) }
    var mergeArmedKey by remember { mutableStateOf<String?>(null) }

    // Desktop order, with each open folder's members shown under it.
    // While a folder is dragged its members fold away so it moves as one tile.
    val draggingFolder = dragKey?.removePrefix("fld:")?.takeIf { dragKey?.startsWith("fld:") == true }
    val rows: List<RailRow> = remember(items, byId, expanded, draggingFolder) {
        val src = items.filter { it.kind == "folder" || byId.containsKey(it.id) }
            .ifEmpty { servers.map { RailItemFfi("server", it.serverId, "srv:" + it.serverId, "", null, emptyList(), 0u, false) } }
        buildList {
            for (it in src) {
                if (it.kind == "folder") {
                    val members = it.serverIds.mapNotNull { id -> byId[id] }
                    val open = it.id in expanded && it.id != draggingFolder
                    add(RailRow.Head(it, open))
                    if (open) members.forEachIndexed { i, s -> add(RailRow.Member(it, s, i == members.lastIndex)) }
                } else byId[it.id]?.let { s -> add(RailRow.Top(s)) }
            }
        }
    }
    val rowsNow by rememberUpdatedState(rows)
    val selIndex = rows.indexOfFirst {
        when (it) {
            is RailRow.Top -> it.server.serverId == selectedId
            is RailRow.Member -> it.server.serverId == selectedId
            is RailRow.Head -> !it.open && selectedId in it.folder.serverIds
        }
    }

    val still = LocalReduceMotion.current
    val haptics = LocalHapticFeedback.current
    val density = LocalDensity.current
    val stepPx = with(density) { STEP.dp.toPx() }
    val tilePx = with(density) { TILE.dp.toPx() }
    val scroll = rememberScrollState()
    val scope = rememberCoroutineScope()
    var boxCoords by remember { mutableStateOf<LayoutCoordinates?>(null) }
    var rowsCoords by remember { mutableStateOf<LayoutCoordinates?>(null) }
    var viewportH by remember { mutableStateOf(0f) }

    /** Pointer (rail viewport px) → y inside the rows block (px). */
    fun rowsY(viewY: Float): Float? {
        val b = boxCoords ?: return null
        val r = rowsCoords ?: return null
        if (!b.isAttached || !r.isAttached) return null
        return r.localPositionOf(b, Offset(0f, viewY)).y
    }

    fun rowAt(viewY: Float): Int? {
        val y = rowsY(viewY) ?: return null
        val i = (y / stepPx).toInt()
        return if (y >= 0 && i in rowsNow.indices && y - i * stepPx <= tilePx) i else null
    }

    fun isServerKey(k: String) = k.startsWith("srv:") || k.startsWith("fsrv:")
    fun idOf(k: String) = k.substringAfter(':')

    /** Desktop `canMerge`: only a server merges; not into its own folder; not onto itself. */
    fun canMerge(active: String, over: RailRow): Boolean {
        if (!isServerKey(active)) return false
        val aid = idOf(active)
        return when (over) {
            is RailRow.Top -> over.server.serverId != aid
            is RailRow.Head -> aid !in over.folder.serverIds
            is RailRow.Member -> false
        }
    }

    /** What the pointer is over: a merge candidate (centre zone) or a reorder line. */
    fun computeTarget(active: String, viewY: Float): Target {
        val rs = rowsNow
        val y = rowsY(viewY) ?: return Target(null, false, false, null, false)
        if (rs.isEmpty()) return Target(null, false, false, null, false)
        val lastTop = rs.indexOfLast { it !is RailRow.Member }
        if (y < 0) return Target(rs.first().key, after = false, merge = false, lineIndex = 0, lineAfter = false)
        val i = (y / stepPx).toInt()
        if (i > rs.lastIndex) {
            // Below every row: after the last top-level item (desktop `move` after it).
            return Target(rs[lastTop].key, after = true, merge = false, lineIndex = rs.lastIndex, lineAfter = true)
        }
        val row = rs[i]
        if (row.key == active) return Target(null, false, false, null, false)
        val rel = ((y - i * stepPx) / tilePx).coerceIn(0f, 1.2f)
        val zone = when { rel < EDGE_FRACTION -> -1; rel > 1 - EDGE_FRACTION -> 1; else -> 0 }
        if (zone == 0 && canMerge(active, row)) return Target(row.key, after = false, merge = true, lineIndex = null, lineAfter = false)
        val after = if (zone == 0) rel >= 0.5f else zone > 0
        // A folder is ONE item at the top level, and members can't hold a folder: dragging a
        // folder over an open folder's member means "next to that folder".
        if (active.startsWith("fld:") && row is RailRow.Member) {
            val head = rs.indexOfFirst { it is RailRow.Head && it.folder.id == row.folder.id }
            return if (after && row.last) Target("fld:" + row.folder.id, after = true, merge = false, lineIndex = i, lineAfter = true)
            else Target("fld:" + row.folder.id, after = false, merge = false, lineIndex = head, lineAfter = false)
        }
        // "After" an OPEN folder's header is the slot above its first member: into the folder, first.
        if (after && row is RailRow.Head && row.open && !active.startsWith("fld:")) {
            val first = rs.getOrNull(i + 1)
            if (first is RailRow.Member) return Target(first.key, after = false, merge = false, lineIndex = i, lineAfter = true)
        }
        return Target(row.key, after = after, merge = false, lineIndex = i, lineAfter = after)
    }

    fun drop() {
        val active = dragKey ?: return
        val t = target
        val armed = t?.merge == true && mergeArmedKey == t.overKey
        val over = t?.overKey
        dragKey = null; target = null; mergeArmedKey = null
        if (t == null || over == null || (t.merge && !armed)) return
        scope.launch {
            val changed = withContext(Dispatchers.IO) { runCatching { Core.engine.railApplyDrop(active, over, t.after, armed) }.getOrDefault(false) }
            if (changed) {
                haptics.performHapticFeedback(HapticFeedbackType.Confirm)
                // A new / grown folder opens so you can see what went in.
                if (armed && over.startsWith("fld:")) setExpanded(expanded + over.removePrefix("fld:"))
                onChanged()
            }
        }
    }

    // Merge dwell: armed only after the pointer has rested on the same centre for 450 ms.
    LaunchedEffect(target?.overKey, target?.merge) {
        mergeArmedKey = null
        val t = target ?: return@LaunchedEffect
        if (!t.merge) return@LaunchedEffect
        delay(MERGE_DWELL_MS)
        if (target?.overKey == t.overKey && target?.merge == true) {
            mergeArmedKey = t.overKey
            haptics.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate)
        }
    }
    // A tick each time the landing spot moves.
    LaunchedEffect(target?.lineIndex, target?.lineAfter) { if (dragKey != null && target?.lineIndex != null) haptics.performHapticFeedback(HapticFeedbackType.SegmentTick) }
    // Auto-scroll while dragging near the rail's top / bottom edge.
    // The top edge is where the list becomes visible (under the banner's fade), not the screen's top.
    val edgePx = with(density) { 56.dp.toPx() }
    // ios-profile item 5: the track now runs under the nav pill; the drag scrolls before the finger reaches the pill.
    val bottomPx = with(density) { bottom.toPx() }
    val topEdgePx = with(density) { top.maskBottom.toPx() } + edgePx
    LaunchedEffect(dragKey) {
        val active = dragKey ?: return@LaunchedEffect
        while (dragKey == active) {
            val speed = when {
                dragY < topEdgePx -> -((topEdgePx - dragY) / edgePx).coerceIn(0f, 1f) * 18f
                dragY > viewportH - bottomPx - edgePx -> ((dragY - (viewportH - bottomPx - edgePx)) / edgePx).coerceIn(0f, 1f) * 18f
                else -> 0f
            }
            if (speed != 0f) { scroll.scrollBy(with(density) { speed.dp.toPx() } / 3f); target = computeTarget(active, dragY) }
            delay(16)
        }
    }

    val holdMs = LocalViewConfiguration.current.longPressTimeoutMillis
    val holdNow by rememberUpdatedState(holdMs)
    val topNow by rememberUpdatedState(top)

    Box(
        Modifier.width(RAIL_W.dp).fillMaxHeight()
            .drawBehind {
                // The banner dissolves into the rail exactly as into the channel list (same fade).
                if (!top.banner) drawRect(Cl.Colors.abyss) else drawMastheadFade(top.fadeTop.toPx(), top.fadeBottom.toPx(), Cl.Colors.abyss, fillBelow = true)
                // The hairline at the rail's edge stops where the banner is: it runs on across.
                val lineTop = if (top.banner) top.fadeBottom.toPx() else 0f
                drawLine(Cl.Colors.border, Offset(size.width - 0.5f, lineTop), Offset(size.width - 0.5f, size.height), 1f)
            }
            .onGloballyPositioned { boxCoords = it; viewportH = it.size.height.toFloat() }
            .pointerInput(Unit) {
                // Everything runs on the Initial pass: once a tile is picked up the moves and the
                // release are consumed here, so the scroll doesn't move and the tile's own tap
                // doesn't fire. Before that nothing is consumed — taps and scrolls work as usual.
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                    // A tile scrolled up under the banner is (all but) invisible: a tap there must not
                    // open it. The release is consumed, which cancels the tile's click; a scroll that
                    // starts there still scrolls.
                    if (down.position.y < topNow.listTop.toPx()) {
                        while (true) {
                            val ev = awaitPointerEvent(PointerEventPass.Initial)
                            val c = ev.changes.firstOrNull { it.id == down.id } ?: break
                            if (!c.pressed) { c.consume(); break }
                        }
                        return@awaitEachGesture
                    }
                    val idx = rowAt(down.position.y) ?: return@awaitEachGesture
                    val row = rowsNow.getOrNull(idx) ?: return@awaitEachGesture
                    val slop = viewConfiguration.touchSlop
                    var released = false
                    val beforeHold = withTimeoutOrNull(holdNow) {
                        while (true) {
                            val ev = awaitPointerEvent(PointerEventPass.Initial)
                            val c = ev.changes.firstOrNull { it.id == down.id } ?: return@withTimeoutOrNull true
                            if (!c.pressed) { released = true; return@withTimeoutOrNull true }
                            if (c.isConsumed || (c.position - down.position).getDistance() > slop) return@withTimeoutOrNull true
                        }
                        @Suppress("UNREACHABLE_CODE") true
                    }
                    if (beforeHold != null) return@awaitEachGesture // a tap, or a scroll — not ours
                    // Held: the tile's menu opens NOW (owner 2026-11-17: "long pressing on a server should give you
                    // the same options it does on the desktop") and the tile is picked up; moving past the
                    // slop turns it into a drag and the menu goes away again.
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                    when (row) {
                        is RailRow.Head -> onFolder(row.folder.id)
                        is RailRow.Top -> onMenu(row.server)
                        is RailRow.Member -> onMenu(row.server)
                    }
                    val tileTop = (rowsY(down.position.y) ?: 0f).let { it - (it / stepPx).toInt() * stepPx }
                    grabDy = tileTop
                    dragY = down.position.y
                    dragKey = row.key
                    target = null
                    var moved = false
                    while (true) {
                        val ev = awaitPointerEvent(PointerEventPass.Initial)
                        val c = ev.changes.firstOrNull { it.id == down.id }
                        if (c == null) break
                        ev.changes.forEach { it.consume() }
                        if (!c.pressed) { released = true; break }
                        if (!moved && (c.position - down.position).getDistance() > slop) { moved = true; onMenuCancel() }
                        dragY = c.position.y
                        if (moved) target = computeTarget(row.key, dragY)
                    }
                    if (!moved) {
                        // A hold without a drag: the menu opened at the hold stays.
                        dragKey = null; target = null
                    } else if (released) drop() else { dragKey = null; target = null }
                }
            },
    ) {
        // Owner 2026-11-17: "the server rail is kind of floating, it has rounded corners at the top … when
        // I scroll those corners go away" — the track (the floating rounded container) is now FIXED from
        // [top.listTop] to just above the nav pill; only the tiles scroll, clipped to its rounded shape
        // (the selection blob and folder wells included). The + to join / create is the last item inside.
        val track = RoundedCornerShape(RAIL_RADIUS.dp)
        // ios-profile item 5 (owner 2026-11-20: "the server rail should just go all the way down and not stop 7/8 down"): the
        // track used to END above the nav pill (`padding(bottom = bottom)`, the pill's clearance). It now runs to the bottom of
        // the screen and on past it by its corner radius, so its bottom corners are off screen — square into the screen edge,
        // like the channel list beside it (iOS: the same). The tiles and + scroll clear of the pill (a spacer of `bottom`).
        Box(Modifier.fillMaxSize().padding(top = top.listTop), contentAlignment = Alignment.TopCenter) {
        Column(
            Modifier.width((TILE + 2 * PAD).dp).fillMaxHeight()
                .layout { m, c ->
                    val extra = RAIL_RADIUS.dp.roundToPx()
                    val h = if (c.hasBoundedHeight) c.maxHeight + extra else c.maxHeight
                    val pl = m.measure(c.copy(minHeight = h, maxHeight = h))
                    layout(pl.width, c.maxHeight) { pl.place(0, 0) }
                }
                .clip(track).background(Cl.Colors.sink)
                .drawWithContent {
                    drawContent()
                    // light-server-chrome (owner 2026-11-21: "light mode has a dark spot at the top of the server rail"): the panel
                    // used to carry a hard-coded "sunk lip" here — a 2 dp black (0.7) strip across its top (and a 0.05 white one at
                    // its now off-screen bottom). In Dark it vanished into the near-black panel; in Light / High contrast light / a
                    // light custom theme it was a dark crescent inside the cream panel's rounded top. Gone: the panel is ONE themed
                    // shape (the `sink` fill + the `border` outline below) from its rounded top to the bottom of the screen.
                    // Owner 2026-11-17: "I want the border to also be there at the top too" — a 1 dp hairline
                    // (the border token, like the rail's side edge) all round the panel, rounded top included,
                    // drawn OVER the scrolling tiles / blob / folder wells so nothing ever covers it.
                    val bw = 1.dp.toPx()
                    drawRoundRect(Cl.Colors.border, Offset(bw / 2, bw / 2), Size(size.width - bw, size.height - bw),
                        androidx.compose.ui.geometry.CornerRadius(RAIL_RADIUS.dp.toPx() - bw / 2), style = Stroke(bw))
                }
                // The tiles are clipped at an inset line PAD below the panel's top (variant B, owner preview
                // 2026-11-17): the panel keeps the same dark lip above the first tile at rest and at any
                // scroll offset, so its silhouette never changes; a tile scrolling up meets a short hard
                // edge inside the panel instead of being shaved by the rounded corners.
                .drawWithContent { clipRect(top = PAD.dp.toPx()) { this@drawWithContent.drawContent() } }
                .verticalScroll(scroll, enabled = dragKey == null)
                .padding(PAD.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (rows.isNotEmpty()) {
                Box {
                    val h by animateDpAsState((rows.size * STEP - GAP).dp, if (still) snap() else clSpring(), label = "railH")
                    Box(Modifier.width(TILE.dp).height(h).onGloballyPositioned { rowsCoords = it }) {
                        // Open folders: one tinted well behind the header and its servers.
                        var i = 0
                        while (i < rows.size) {
                            val r = rows[i]
                            if (r is RailRow.Head && r.open) {
                                val n = rows.drop(i + 1).takeWhile { it is RailRow.Member && it.folder.id == r.folder.id }.size
                                key("well-" + r.folder.id) { FolderWell(r.folder, i, n, still) }
                            }
                            i++
                        }
                        // The selection blob (owner 2026-11-16: "the same blob animation … moving around
                        // indicating what is selected"): desktop's rail membrane (railMembrane.ts) — ONE
                        // indicator whose top and bottom edges chase the selected tile on separate springs.
                        SelectionMembrane(if (selIndex < 0) 0 else selIndex, visible = selIndex >= 0 && dragKey == null, still = still)
                        val live = liveCallServers()
                        rows.forEachIndexed { idx, r ->
                            key(r.key) {
                                val y by animateDpAsState((idx * STEP).dp, if (still) snap() else clSpring(), label = "rowY")
                                val isDragged = r.key == dragKey
                                val armed = mergeArmedKey == r.key
                                val candidate = target?.merge == true && target?.overKey == r.key
                                val scale by animateFloatAsState(if (armed) 1.12f else if (candidate) 1.04f else 1f, if (still) snap() else clSpring(), label = "armed")
                                Box(
                                    Modifier.offset(y = y).size(TILE.dp)
                                        .graphicsLayer { alpha = if (isDragged) 0.25f else 1f; scaleX = scale; scaleY = scale }
                                        .then(if (armed) Modifier.border(2.dp, Cl.Colors.lume, RoundedCornerShape((Cl.Radii.md + 2).dp)) else Modifier),
                                ) {
                                    RailRowTile(r, byId, live,
                                        onTap = {
                                            when (r) {
                                                is RailRow.Top -> onSelect(r.server.serverId)
                                                is RailRow.Member -> onSelect(r.server.serverId)
                                                is RailRow.Head -> setExpanded(if (r.folder.id in expanded) expanded - r.folder.id else expanded + r.folder.id)
                                            }
                                        },
                                        a11y = railActions(r, onMenu, onFolder, onChanged),
                                    )
                                }
                            }
                        }
                    }
                }
            }
            Box(
                Modifier.size(TILE.dp).clip(RoundedCornerShape(Cl.Radii.md.dp)).background(Cl.Colors.surface)
                    .clickable(onClick = onPlus)
                    .semantics { contentDescription = "Join or create a server" },
                contentAlignment = Alignment.Center,
            ) { ClIcon(ClIcons.Plus, 20.dp, Cl.Colors.lume) }
            // ios-profile item 5: the last tile and the + scroll clear of the nav pill and the off-screen corners.
            Spacer(Modifier.height(bottom + RAIL_RADIUS.dp))
        }
        }
        // The tile in your hand, floating over the rail at the finger.
        dragKey?.let { k ->
            rows.firstOrNull { it.key == k }?.let { r ->
                val topPx = dragY - grabDy
                Box(
                    Modifier.align(Alignment.TopCenter).offset(y = with(density) { topPx.toDp() }).size(TILE.dp)
                        .graphicsLayer { scaleX = 1.1f; scaleY = 1.1f }
                        .shadow(10.dp, RoundedCornerShape(Cl.Radii.md.dp)),
                ) { RailRowTile(r, byId, emptySet(), onTap = {}, a11y = emptyList()) }
            }
        }
        // Where it will land: a lume line between tiles, drawn over the tile in your hand.
        val t = target
        val b = boxCoords
        val rc = rowsCoords
        if (dragKey != null && t != null && !t.merge && t.lineIndex != null && b != null && rc != null && b.isAttached && rc.isAttached) {
            val lyPx = t.lineIndex * stepPx + (if (t.lineAfter) tilePx + with(density) { (GAP / 2).dp.toPx() } else -with(density) { (GAP / 2).dp.toPx() })
            val viewY = b.localPositionOf(rc, Offset(0f, lyPx)).y
            Box(
                Modifier.align(Alignment.TopCenter).offset(y = with(density) { viewY.toDp() } - 2.dp).width((TILE + 8).dp).height(4.dp)
                    .shadow(3.dp, CircleShape).background(Cl.Colors.lume, CircleShape),
            )
        }
    }
}

/** The tinted well behind an open folder: its header and members. */
@Composable
private fun FolderWell(f: RailItemFfi, headIndex: Int, members: Int, still: Boolean) {
    val y by animateDpAsState((headIndex * STEP).dp - 3.dp, if (still) snap() else clSpring(), label = "wellY")
    // Opening grows the well from the header tile down with the rows (it used to appear full size
    // while the rows were still sliding in).
    val target = ((members + 1) * STEP - GAP).dp + 6.dp
    val hAnim = remember { androidx.compose.animation.core.Animatable(if (still) target.value else (TILE + 6).toFloat()) }
    LaunchedEffect(target, still) { if (still) hAnim.snapTo(target.value) else hAnim.animateTo(target.value, clSpring()) }
    val h = hAnim.value.dp
    val tint = railFolderTint(f.color)
    val shape = RoundedCornerShape((Cl.Radii.md + 3).dp)
    // rail-banner #2 ("the folder outline is off centered when expanded"): the well is 6 dp WIDER
    // than the 46 dp column it sits in, and a plain `width()` is clamped to the parent's 46 dp — so
    // it came out 46 wide, shifted 3 dp left (and 3 dp short at the bottom when the open folder was
    // the whole list). Unbounded, it gets its real size and the offset centres it: 3 dp each side.
    Box(
        Modifier.wrapContentSize(Alignment.TopStart, unbounded = true).offset(x = (-3).dp, y = y).width((TILE + 6).dp).height(h)
            .background(tint.copy(alpha = 0.12f), shape).border(1.dp, tint.copy(alpha = 0.35f), shape),
    )
}

private fun railActions(r: RailRow, onMenu: (ServerFfi) -> Unit, onFolder: (String) -> Unit, onChanged: () -> Unit): List<CustomAccessibilityAction> {
    fun act(label: String, f: () -> Unit) = CustomAccessibilityAction(label) { f(); onChanged(); true }
    return when (r) {
        is RailRow.Top -> listOf(
            act("Move up") { runCatching { Core.engine.railMoveBy(r.key, -1) } },
            act("Move down") { runCatching { Core.engine.railMoveBy(r.key, 1) } },
            CustomAccessibilityAction("Group or add to a folder") { onMenu(r.server); true },
        )
        is RailRow.Member -> listOf(
            act("Move up in folder") { runCatching { Core.engine.railMoveInFolder(r.folder.id, r.server.serverId, -1) } },
            act("Move down in folder") { runCatching { Core.engine.railMoveInFolder(r.folder.id, r.server.serverId, 1) } },
            act("Remove from folder") { runCatching { Core.engine.railRemoveFromFolder(r.server.serverId) } },
            CustomAccessibilityAction("Server options") { onMenu(r.server); true },
        )
        is RailRow.Head -> listOf(
            act("Move folder up") { runCatching { Core.engine.railMoveBy(r.key, -1) } },
            act("Move folder down") { runCatching { Core.engine.railMoveBy(r.key, 1) } },
            CustomAccessibilityAction("Folder options") { onFolder(r.folder.id); true },
        )
    }
}

@Composable
private fun RailRowTile(r: RailRow, byId: Map<String, ServerFfi>, live: Set<String>, onTap: () -> Unit, a11y: List<CustomAccessibilityAction>) {
    when (r) {
        is RailRow.Top -> ServerTileFace(r.server, (TILE - 6).dp, r.server.serverId in live, onTap, a11y, null)
        is RailRow.Member -> ServerTileFace(r.server, (TILE - 10).dp, r.server.serverId in live, onTap, a11y, "in folder ${r.folder.name}")
        is RailRow.Head -> FolderFace(r.folder, r.open, byId, onTap, a11y)
    }
}

@Composable
private fun ServerTileFace(s: ServerFfi, icon: Dp, live: Boolean, onTap: () -> Unit, a11y: List<CustomAccessibilityAction>, where: String?) {
    val unread = s.badgeCount.toInt()
    val current = chat.cipherline.nativeapp.design.LocalCurrentServerId.current == s.serverId
    Box(
        Modifier.size(TILE.dp).clip(RoundedCornerShape(Cl.Radii.md.dp)).clickable(onClick = onTap)
            // One node per tile for TalkBack (the icon inside would otherwise read the name twice).
            .clearAndSetSemantics {
                contentDescription = s.name + (where?.let { ", $it" } ?: "") + (if (unread > 0) ", $unread unread" else "") + if (live) ", call in progress" else ""
                role = Role.Button
                selected = current   // a11y baseline: TalkBack says which server is open
                onClick { onTap(); true }
                if (a11y.isNotEmpty()) customActions = a11y
            },
        contentAlignment = Alignment.Center,
    ) {
        ServerIconImage(s.serverId, s.name, s.iconAttachment, icon)
        if (live) Box(
            Modifier.align(Alignment.BottomEnd).padding(1.dp).size(14.dp).background(Cl.Colors.ok, CircleShape).border(2.dp, Cl.Colors.sink, CircleShape),
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Volume, 8.dp, Cl.Colors.abyss) }
        if (unread > 0) Badge(if (unread > 99) "99+" else "$unread", s.badgeQuiet, Modifier.align(Alignment.TopEnd))
    }
}

@Composable
private fun Badge(text: String, quiet: Boolean, modifier: Modifier) {
    Box(
        modifier.padding(1.dp).heightIn(min = 17.dp).widthIn(min = 17.dp)
            .background(if (quiet) Cl.Colors.faint else Cl.Colors.flash, CircleShape).border(2.dp, Cl.Colors.sink, CircleShape).padding(horizontal = 3.dp),
        contentAlignment = Alignment.Center,
    ) { ClText(text, RailBadge, color = Cl.Colors.onFlash) }
}

/** A folder: closed = a 2x2 of its first servers' icons on a tinted tile + one aggregated badge
 *  (desktop `aggregateFolderBadge`); open = the folder glyph heading its servers. */
@Composable
private fun FolderFace(f: RailItemFfi, open: Boolean, byId: Map<String, ServerFfi>, onTap: () -> Unit, a11y: List<CustomAccessibilityAction>) {
    val unread = f.badgeCount.toInt()
    val tint = railFolderTint(f.color)
    Box(
        Modifier.size(TILE.dp).clip(RoundedCornerShape(Cl.Radii.md.dp))
            .clickable(onClickLabel = if (open) "Collapse" else "Expand", onClick = onTap)
            .clearAndSetSemantics {
                contentDescription = "Folder ${f.name}, ${f.serverIds.size} servers" + if (unread > 0 && !open) ", $unread unread" else ""
                stateDescription = if (open) "Expanded" else "Collapsed"
                role = Role.Button
                onClick(if (open) "Collapse" else "Expand") { onTap(); true }
                if (a11y.isNotEmpty()) customActions = a11y
            },
        contentAlignment = Alignment.Center,
    ) {
        if (open) {
            ClIcon(ClIcons.DsFolder, 22.dp, tint)
        } else {
            Box(Modifier.size((TILE - 6).dp).background(tint.copy(alpha = 0.22f), RoundedCornerShape(Cl.Radii.sm.dp)).border(1.dp, tint.copy(alpha = 0.5f), RoundedCornerShape(Cl.Radii.sm.dp)).padding(3.dp)) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    f.serverIds.take(4).chunked(2).forEach { pair ->
                        androidx.compose.foundation.layout.Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) { pair.forEach { id -> byId[id]?.let { ServerIconImage(it.serverId, it.name, it.iconAttachment, 16.dp, 4.dp) } } }
                    }
                }
            }
            if (unread > 0) Badge(if (f.badgeQuiet) "•" else if (unread > 99) "99+" else "$unread", f.badgeQuiet, Modifier.align(Alignment.TopEnd))
        }
    }
}


// ── Selection membrane: a port of desktop components/rail/railMembrane.ts ──────────────────────
// Two edges (top / bottom) chase the selected tile's top on their own springs: the nearer edge
// leads (stiff), the farther trails (loose), so the indicator stretches in flight and is exact at
// rest by construction. A separate, under-damped "bounce" spring drives only width and corner
// radius (the landing squash). Integrated in CLOSED FORM (desktop's stepSpring), so it is stable at
// any frame time — the emulator's 100 ms frames included. Reduce Motion: it jumps.

private const val LEAD_K = 1100f; private const val LEAD_C = 68f
private const val TRAIL_K = 260f; private const val TRAIL_C = 34f
private const val BOUNCE_K = 430f; private const val BOUNCE_C = 15f

private data class Membrane(val a: Float, val b: Float, val va: Float = 0f, val vb: Float = 0f, val sq: Float = 0f, val vsq: Float = 0f)

/** Desktop `stepSpring`: the exact damped-oscillator step over [dt]. */
private fun stepSpring(pos: Float, vel: Float, target: Float, k: Float, c: Float, dt: Float): Pair<Float, Float> {
    val u0 = (pos - target).toDouble(); val v0 = vel.toDouble(); val t = dt.toDouble(); val cc = c.toDouble()
    val disc = cc * cc - 4 * k
    return if (disc > 1e-9) {
        val sq = kotlin.math.sqrt(disc); val r1 = (-cc + sq) / 2; val r2 = (-cc - sq) / 2
        val a = (v0 - r2 * u0) / (r1 - r2); val b = (r1 * u0 - v0) / (r1 - r2)
        val e1 = kotlin.math.exp(r1 * t); val e2 = kotlin.math.exp(r2 * t)
        (target + a * e1 + b * e2).toFloat() to (a * r1 * e1 + b * r2 * e2).toFloat()
    } else if (disc < -1e-9) {
        val w = kotlin.math.sqrt(-disc) / 2; val z = -cc / 2
        val a = u0; val b = (v0 - z * u0) / w
        val e = kotlin.math.exp(z * t); val cs = kotlin.math.cos(w * t); val sn = kotlin.math.sin(w * t)
        (target + e * (a * cs + b * sn)).toFloat() to (e * ((z * a + w * b) * cs + (z * b - w * a) * sn)).toFloat()
    } else {
        val r = -cc / 2; val a = u0; val b = v0 - r * u0; val e = kotlin.math.exp(r * t)
        (target + (a + b * t) * e).toFloat() to ((b + r * (a + b * t)) * e).toFloat()
    }
}

private fun stepMembrane(s: Membrane, target: Float, restH: Float, dt: Float): Membrane {
    val leadIsA = kotlin.math.abs(target - s.a) <= kotlin.math.abs(target - s.b)
    val (a, va) = stepSpring(s.a, s.va, target, if (leadIsA) LEAD_K else TRAIL_K, if (leadIsA) LEAD_C else TRAIL_C, dt)
    val (b, vb) = stepSpring(s.b, s.vb, target, if (leadIsA) TRAIL_K else LEAD_K, if (leadIsA) TRAIL_C else LEAD_C, dt)
    val stretch = if (restH > 0) kotlin.math.abs(a - b) / restH else 0f
    val (sq, vsq) = stepSpring(s.sq, s.vsq, stretch, BOUNCE_K, BOUNCE_C, dt)
    return Membrane(a, b, va, vb, sq, vsq)
}

private fun settled(s: Membrane, target: Float, px: Float) =
    kotlin.math.abs(s.a - target) < 0.3f * px && kotlin.math.abs(s.b - target) < 0.3f * px &&
        kotlin.math.abs(s.va) < 8f * px && kotlin.math.abs(s.vb) < 8f * px && kotlin.math.abs(s.sq) < 0.004f && kotlin.math.abs(s.vsq) < 0.12f

@Composable
private fun SelectionMembrane(index: Int, visible: Boolean, still: Boolean) {
    val density = LocalDensity.current
    val stepPx = with(density) { STEP.dp.toPx() }
    val tilePx = with(density) { TILE.dp.toPx() }
    // Desktop's constants are in CSS px; the springs are scale-free in time, so only the
    // settle thresholds take the density.
    val target = index * stepPx
    var m by remember { mutableStateOf(Membrane(target, target)) }
    LaunchedEffect(target, still) {
        if (still) { m = Membrane(target, target); return@LaunchedEffect }
        var last = androidx.compose.runtime.withFrameNanos { it }
        while (true) {
            val now = androidx.compose.runtime.withFrameNanos { it }
            val dt = ((now - last) / 1e9f).coerceAtLeast(0f); last = now
            val next = stepMembrane(m, target, tilePx, dt)
            if (settled(next, target, density.density)) { m = Membrane(target, target); break }
            m = next
        }
    }
    val shown by animateFloatAsState(if (visible) 1f else 0f, label = "selShown")
    val radius = with(density) { Cl.Radii.md.dp.toPx() }
    val stroke = with(density) { 1.5.dp.toPx() }
    Box(Modifier.width(TILE.dp).fillMaxHeight().graphicsLayer { alpha = shown }.drawBehind {
        val top = minOf(m.a, m.b)
        val height = tilePx + (maxOf(m.a, m.b) - top)
        val stretch = (height - tilePx) / tilePx
        val bounce = (m.sq - stretch).coerceIn(-0.6f, 0.6f)
        val width = tilePx * (1f - minOf(stretch, 1.6f) * 0.16f - bounce * 0.20f)
        val maxCap = minOf(width, height) / 2f
        val reach = minOf(stretch + kotlin.math.abs(bounce), 1f)
        fun cap(amount: Float) = minOf(radius + (maxCap - radius) * reach * amount, maxCap)
        val lead = cap(0.95f); val trail = cap(0.30f)
        val leadIsBottom = target >= (m.a + m.b) / 2f
        val (tr, br) = if (leadIsBottom) trail to lead else lead to trail
        val left = (size.width - width) / 2f
        val rr = androidx.compose.ui.geometry.RoundRect(left, top, left + width, top + height,
            topLeftCornerRadius = androidx.compose.ui.geometry.CornerRadius(tr), topRightCornerRadius = androidx.compose.ui.geometry.CornerRadius(tr),
            bottomRightCornerRadius = androidx.compose.ui.geometry.CornerRadius(br), bottomLeftCornerRadius = androidx.compose.ui.geometry.CornerRadius(br))
        val path = androidx.compose.ui.graphics.Path().apply { addRoundRect(rr) }
        drawPath(path, Cl.Colors.lumeTint)
        drawPath(path, Cl.Colors.lume.copy(alpha = 0.45f), style = Stroke(stroke))
    })
}
