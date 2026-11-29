package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.ime

import androidx.compose.animation.core.AnimationState
import androidx.compose.animation.core.animateDecay
import androidx.compose.animation.core.exponentialDecay
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.gestures.stopScroll
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.onClick
import androidx.compose.foundation.selection.selectable
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selectableGroup
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClHere
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Desktop `ProfileFullView`'s tabs, on a phone: Overview · Achievements · Mutual friends ·
 * Mutual servers · Integrations, in a row that sticks under the header while the panel scrolls.
 * Which tabs show follows desktop exactly:
 *   Achievements  your own profile, or anyone with unlocks or a level
 *   Mutual …      anyone but you (counts once loaded)
 *   Integrations  your own profile, or anyone with a connected account / Steam / Spotify showcase
 */
enum class ProfileTab(val label: String) {
    Overview("Overview"), Achievements("Achievements"), Friends("Mutual friends"), Servers("Mutual servers"), Integrations("Integrations"),
}

/** A tab's data: still loading, loaded, or the read failed (with a retry). */
sealed interface TabLoad<out T> {
    data object Loading : TabLoad<Nothing>
    data class Ready<T>(val value: T) : TabLoad<T>
    data class Failed(val message: String) : TabLoad<Nothing>
}

/**
 * The header + sticky tab row + paged panels. The header (banner, avatar, name, actions) scrolls
 * away first; once the tab row reaches [pinnedTop] it sticks and the panel below scrolls on its
 * own. Dragging the header itself moves it too. A finger only moves the panel (a translation:
 * nothing is re-measured per frame), so the effect layer drawn inside the header stays anchored
 * to the avatar.
 */
@Composable
fun ProfileTabsScaffold(
    pinnedTop: Dp,
    header: @Composable () -> Unit,
    tabRow: @Composable () -> Unit,
    body: @Composable () -> Unit,
    onCollapse: (Float) -> Unit,
) {
    var offset by remember { mutableFloatStateOf(0f) }
    var range by remember { mutableFloatStateOf(0f) }
    fun move(dy: Float): Float {
        val old = offset
        offset = (offset - dy).coerceIn(0f, range)
        onCollapse(if (range > 0f) offset / range else 0f)
        return old - offset
    }
    val conn = remember {
        object : NestedScrollConnection {
            // Up: the header goes first. Down: the panel scrolls to its top, then the header comes back.
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset =
                if (available.y < 0f) Offset(0f, move(available.y)) else Offset.Zero
            override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset =
                if (available.y > 0f) Offset(0f, move(available.y)) else Offset.Zero
        }
    }
    val scope = rememberCoroutineScope()
    // profile-polish #9: a field in a panel (private note, server nickname) is useless under the keyboard while the
    // header still fills the screen — when the keyboard opens, the header folds away so the panel has room.
    val imeOpen = androidx.compose.foundation.layout.WindowInsets.ime.getBottom(androidx.compose.ui.platform.LocalDensity.current) > 0
    LaunchedEffect(imeOpen, range) { if (imeOpen && range > 0f) { offset = range; onCollapse(1f) } }
    // gestures #157 ("scrolling a full-screen profile doesn't slide after I lift my finger, it just stops"). The panel used to
    // scroll itself and push the header away through nested scroll; but the panel is PLACED below the header, so while the
    // header folded the panel moved up under the finger by the very distance the finger moved. Compose measures a drag and its
    // fling velocity in the dragged node's OWN coordinates: the finger stood still relative to the moving panel, the velocity at
    // the lift was ~0 and the list stopped dead. (A drag on the header went through a `draggable` whose weak exponential decay
    // ended where the header did, and never reached the panel.) Now ONE vertical gesture on this stationary frame drives both,
    // measured in the frame's coordinates: finger up = header first, then the panel on screen; finger down = the panel to its
    // top, then the header. The release flings with the platform's own fling curve through the same split, so momentum
    // carries from the header into the panel and back. Horizontal drags (tab swipe, tab row, swipe-back) are left alone.
    val link = remember { ProfileScrollLink() }
    fun drive(d: Float): Float {
        val panel = link.panel()
        return if (d < 0f) {
            var used = move(d)
            val rest = d - used
            if (rest != 0f && panel != null) used += -panel.dispatchRawDelta(-rest)
            used
        } else {
            var used = if (panel != null) -panel.dispatchRawDelta(-d) else 0f
            used += move(d - used)
            used
        }
    }
    val scrollable = androidx.compose.foundation.gestures.rememberScrollableState { d -> drive(d) }
    val flinger = androidx.compose.foundation.gestures.ScrollableDefaults.flingBehavior()
    val pinPx = with(androidx.compose.ui.platform.LocalDensity.current) { pinnedTop.toPx() }
    val linkedBody: @Composable () -> Unit = { androidx.compose.runtime.CompositionLocalProvider(LocalProfileScrollLink provides link) { body() } }
    Layout(
        contents = listOf(header, tabRow, linkedBody),
        modifier = Modifier.fillMaxSize().nestedScroll(conn).profileScrollGesture(scrollable, flinger),
    ) { (h, t, b), c ->
        val loose = Constraints(maxWidth = c.maxWidth)
        val hp = h.map { it.measure(loose) }
        val tp = t.map { it.measure(loose) }
        val hH = hp.maxOfOrNull { it.height } ?: 0
        val tH = tp.maxOfOrNull { it.height } ?: 0
        val bodyH = (c.maxHeight - pinPx.roundToInt() - tH).coerceAtLeast(0)
        val bp = b.map { it.measure(Constraints.fixed(c.maxWidth, bodyH)) }
        range = (hH - pinPx).coerceAtLeast(0f)
        if (offset > range) offset = range
        layout(c.maxWidth, c.maxHeight) {
            val y = -offset.roundToInt()
            bp.forEach { it.place(0, hH + tH + y) }
            hp.forEach { it.place(0, y) }
            tp.forEach { it.place(0, hH + y) }
        }
    }
}

/** Ties [ProfileTabsScaffold]'s gesture to the scroll state of the panel on screen (gestures #157). */
@androidx.compose.runtime.Stable
class ProfileScrollLink {
    internal val panels = mutableMapOf<Int, androidx.compose.foundation.ScrollState>()
    internal var current: () -> Int = { 0 }
    internal fun panel(): androidx.compose.foundation.ScrollState? = panels[current()]
}

val LocalProfileScrollLink = androidx.compose.runtime.staticCompositionLocalOf<ProfileScrollLink?> { null }
private val LocalProfilePanelIndex = androidx.compose.runtime.staticCompositionLocalOf { 0 }

/**
 * The profile's one vertical gesture (see [ProfileTabsScaffold]). Watches on the Initial pass (before the panels): a touch stops a
 * running fling (as on any platform list); once the movement is past the touch slop and VERTICAL by the app's axis rule
 * (design/AxisLock.kt, the exact complement of what the page swipes and the tab pager take) it consumes the gesture, so the
 * panel's own scroll and the controls under the finger let go, and drives [state] in THIS node's coordinates (which never
 * move); the release flings through [fling] (the platform curve). A tap, a long press and a sideways drag are never touched.
 */
private fun Modifier.profileScrollGesture(state: androidx.compose.foundation.gestures.ScrollableState, fling: androidx.compose.foundation.gestures.FlingBehavior): Modifier =
    pointerInput(state, fling) {
        val initial = androidx.compose.ui.input.pointer.PointerEventPass.Initial
        kotlinx.coroutines.coroutineScope {
            val scope = this
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false, pass = initial)
                // A touch on a moving profile stops it and is not also a tap on whatever slid under the finger (platform lists).
                if (chat.cipherline.nativeapp.design.GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "profile down inProgress=${state.isScrollInProgress}")
                // UserInput priority: stopScroll's default priority would WAIT for the fling to finish instead of stopping it (seen live).
                if (state.isScrollInProgress) { down.consume(); scope.launch { state.stopScroll(androidx.compose.foundation.MutatePriority.UserInput) } }
                val slop = viewConfiguration.touchSlop
                val tracker = chat.cipherline.nativeapp.design.AxisTracker(slop)
                val vt = VelocityTracker()
                vt.addPosition(down.uptimeMillis, down.position)
                var first = 0f
                while (true) {
                    val ev = awaitPointerEvent(initial)
                    if (ev.changes.count { it.pressed } > 1) return@awaitEachGesture
                    val ch = ev.changes.firstOrNull { it.id == down.id } ?: return@awaitEachGesture
                    if (!ch.pressed || ch.isConsumed) return@awaitEachGesture
                    val d = ch.positionChange()
                    vt.addPosition(ch.uptimeMillis, ch.position)
                    when (tracker.add(d.x, d.y)) {
                        chat.cipherline.nativeapp.design.DragAxis.Undecided -> continue
                        chat.cipherline.nativeapp.design.DragAxis.Vertical -> { ch.consume(); first = tracker.dy - kotlin.math.sign(tracker.dy) * slop; break }
                        else -> return@awaitEachGesture
                    }
                }
                val deltas = kotlinx.coroutines.channels.Channel<Float>(kotlinx.coroutines.channels.Channel.UNLIMITED)
                val release = kotlinx.coroutines.CompletableDeferred<Float>()
                deltas.trySend(first)
                scope.launch {
                    state.scroll(androidx.compose.foundation.MutatePriority.UserInput) {
                        while (true) {
                            val r = kotlinx.coroutines.selects.select<Float?> {
                                deltas.onReceive { it }
                                release.onAwait { null }
                            }
                            if (r == null) break
                            scrollBy(r)
                        }
                        // Anything still queued, then the platform fling from the finger's own speed.
                        while (true) { val r = deltas.tryReceive().getOrNull() ?: break; scrollBy(r) }
                        val v = release.await()
                        if (chat.cipherline.nativeapp.design.GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "profile fling v=$v")
                        try { with(fling) { performFling(v) } } finally { if (chat.cipherline.nativeapp.design.GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "profile fling end") }
                    }
                }
                var v = 0f
                while (true) {
                    val ev = awaitPointerEvent(initial)
                    val ch = ev.changes.firstOrNull { it.id == down.id }
                    if (ch == null || !ch.pressed || ev.changes.count { it.pressed } > 1) {
                        if (ch != null) {
                            val dy = ch.positionChange().y
                            if (dy != 0f) deltas.trySend(dy)
                            vt.addPosition(ch.uptimeMillis, ch.position)
                            if (ev.changes.count { it.pressed } <= 1) v = runCatching { vt.calculateVelocity().y }.getOrDefault(0f)
                            ch.consume()
                        }
                        break
                    }
                    deltas.trySend(ch.positionChange().y)
                    vt.addPosition(ch.uptimeMillis, ch.position)
                    ch.consume()
                }
                release.complete(v)
            }
        }
    }

/** The scrollable tab row: 48 dp targets, counts like desktop's `pfp-tab-n`, TalkBack tabs. */
@Composable
fun ProfileTabRow(tabs: List<ProfileTab>, selected: ProfileTab, counts: Map<ProfileTab, Int>, onTab: (ProfileTab) -> Unit) {
    val scroll = rememberScrollState()
    // Keep the selected tab in view (a swipe can land on one that is off the row's edge).
    val spans = remember { mutableStateMapOf<ProfileTab, Pair<Int, Int>>() }
    LaunchedEffect(selected, spans[selected]) {
        val (x, w) = spans[selected] ?: return@LaunchedEffect
        scroll.animateScrollTo((x + w / 2 - scroll.viewportSize / 2).coerceIn(0, scroll.maxValue))
    }
    Column(Modifier.fillMaxWidth().profileBackdrop(LocalProfileLook.current)) {
        Box {
        Row(
            Modifier.fillMaxWidth().horizontalScroll(scroll).padding(horizontal = 10.dp).semantics { selectableGroup() },
            horizontalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            tabs.forEach { t ->
                val on = t == selected
                val n = counts[t]
                Column(
                    Modifier.heightIn(min = 48.dp)
                        .onGloballyPositioned { c -> spans[t] = c.positionInParent().x.roundToInt() to c.size.width }
                        .clip(RoundedCornerShape(10.dp))
                        .selectable(selected = on, role = Role.Tab, onClick = { onTab(t) })
                        .clearAndSetSemantics {
                            role = Role.Tab; this.selected = on
                            contentDescription = t.label + (n?.let { ", $it" } ?: "")
                            onClick { onTab(t); true }
                        }
                        .padding(horizontal = 12.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(vertical = 12.dp)) {
                        ClText(t.label, Cl.Roles.label, if (on) ClTone.Accent else ClTone.Secondary, maxLines = 1)
                        if (n != null) Box(Modifier.background(if (on) ClHere.Colors.lume.copy(alpha = .18f) else profileCard(), RoundedCornerShape(999.dp)).padding(horizontal = 7.dp, vertical = 1.dp)) {
                            ClText(n.toString(), Cl.Roles.caption, if (on) ClTone.Accent else ClTone.Tertiary, maxLines = 1)
                        }
                    }
                    Box(Modifier.height(2.dp).fillMaxWidth().background(if (on) ClHere.Colors.lume else Color.Transparent, RoundedCornerShape(1.dp)))
                }
            }
        }
        // B6: when the tabs genuinely don't fit, a fade at the edge says there is more to scroll to.
        val edge = profilePage()
        if (scroll.canScrollForward) Box(Modifier.align(Alignment.CenterEnd).width(28.dp).height(48.dp).background(androidx.compose.ui.graphics.Brush.horizontalGradient(listOf(Color.Transparent, edge))))
        if (scroll.canScrollBackward) Box(Modifier.align(Alignment.CenterStart).width(28.dp).height(48.dp).background(androidx.compose.ui.graphics.Brush.horizontalGradient(listOf(edge, Color.Transparent))))
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(profileBorder()))
    }
}

/**
 * The panels, side by side, swiped like a pager — except a rightward swipe on the FIRST tab is
 * left alone, so the page stack's swipe-back still closes the profile from there (a plain
 * HorizontalPager would eat it). Vertical drags belong to each panel's own scroll.
 */
@Composable
fun ProfileTabPager(pager: PagerState, modifier: Modifier = Modifier.fillMaxSize(), beyond: Int = 1, page: @Composable (Int) -> Unit) {
    val scope = rememberCoroutineScope()
    val link = LocalProfileScrollLink.current
    androidx.compose.runtime.SideEffect { link?.current = { pager.currentPage } }
    HorizontalPager(
        pager, userScrollEnabled = false, beyondViewportPageCount = beyond, verticalAlignment = Alignment.Top,
        modifier = modifier.pointerInput(pager) {
            val fling = 500.dp.toPx()
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                var dx = 0f; var dy = 0f
                val slop = viewConfiguration.touchSlop
                // Claim only a clearly horizontal drag in a direction there is a tab to go to.
                var claimed = false
                while (!claimed) {
                    val ev = awaitPointerEvent()
                    val ch = ev.changes.firstOrNull { it.id == down.id } ?: return@awaitEachGesture
                    if (!ch.pressed || ch.isConsumed || ev.changes.count { it.pressed } > 1) return@awaitEachGesture
                    val d = ch.positionChange(); dx += d.x; dy += d.y
                    if (abs(dx) < slop && abs(dy) < slop) continue
                    if (abs(dx) <= abs(dy) * 1.2f) return@awaitEachGesture
                    val toNext = dx < 0
                    if (toNext && pager.currentPage >= pager.pageCount - 1) return@awaitEachGesture
                    if (!toNext && pager.currentPage <= 0 && pager.currentPageOffsetFraction <= 0.001f) return@awaitEachGesture
                    ch.consume(); claimed = true
                }
                val start = pager.currentPage
                val vt = VelocityTracker()
                while (true) {
                    val ev = awaitPointerEvent()
                    val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                    vt.addPosition(ch.uptimeMillis, ch.position)
                    if (!ch.pressed) break
                    val d = ch.positionChange().x
                    pager.dispatchRawDelta(-d)
                    ch.consume()
                }
                val v = vt.calculateVelocity().x
                val frac = pager.currentPageOffsetFraction
                val target = when {
                    v < -fling -> start + 1
                    v > fling -> start - 1
                    else -> (pager.currentPage + frac).roundToInt()
                }.coerceIn((start - 1).coerceAtLeast(0), (start + 1).coerceAtMost(pager.pageCount - 1))
                scope.launch { pager.animateScrollToPage(target) }
            }
        },
    ) { i -> androidx.compose.runtime.CompositionLocalProvider(LocalProfilePanelIndex provides i) { page(i) } }
}

/** One panel's frame: its own vertical scroll (nested into the header), side padding, insets. */
@Composable
fun ProfilePanel(content: @Composable () -> Unit) {
    val bottom = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
    val scroll = rememberScrollState()
    // gestures #157: the scaffold's one gesture scrolls the panel on screen (in a fixed frame, so the fling keeps its speed).
    val link = LocalProfileScrollLink.current
    val index = LocalProfilePanelIndex.current
    if (link != null) androidx.compose.runtime.DisposableEffect(link, index, scroll) {
        link.panels[index] = scroll
        onDispose { if (link.panels[index] === scroll) link.panels.remove(index) }
    }
    Column(
        // profile-polish #9: the keyboard (private note, nickname) shrinks the panel so the field scrolls into view.
        Modifier.fillMaxSize().imePadding().verticalScroll(scroll).padding(horizontal = 16.dp).padding(top = 14.dp, bottom = bottom + 32.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) { content() }
}

/** Loading / error states shared by every tab (desktop `pfp-empty` / `pcd-error`). */
@Composable
fun PanelLoading(text: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = 24.dp).semantics(mergeDescendants = true) { contentDescription = text },
        horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
        androidx.compose.material3.CircularProgressIndicator(Modifier.size(18.dp), color = ClHere.Colors.lume, strokeWidth = 2.dp)
        Spacer(Modifier.width(10.dp))
        ClText(text, Cl.Roles.body, ClTone.Tertiary)
    }
}

@Composable
fun PanelError(text: String, onRetry: () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(vertical = 20.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        ClIcon(ClIcons.Warning, 22.dp, ClHere.Colors.muted)
        ClText(text, Cl.Roles.body, ClTone.Secondary)
        ClButton("Try again", onRetry, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
    }
}

@Composable
fun PanelEmpty(text: String) {
    ClText(text, Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp), align = androidx.compose.ui.text.style.TextAlign.Center)
}

// ── Mutual friends / servers (desktop `MutualsPanel`) ───────────────────────────────────────

@Composable
fun MutualFriendsPanel(state: TabLoad<uniffi.cl_ffi.MutualsFfi>, onRetry: () -> Unit, onOpen: (String) -> Unit) = ProfilePanel {
    when (state) {
        TabLoad.Loading -> PanelLoading("Loading…")
        is TabLoad.Failed -> PanelError("Couldn’t load mutual friends.", onRetry)
        is TabLoad.Ready -> if (state.value.friends.isEmpty()) PanelEmpty("No mutual friends yet.") else Column {
            state.value.friends.forEach { f ->
                val tag = f.discriminator?.let { "#" + it.toString().padStart(4, '0') }
                MutualRow(
                    title = f.username, subtitle = tag, label = "${f.username}: open profile",
                    leading = { ClAvatar(f.userId, f.username, 40.dp) }, onClick = { onOpen(f.userId) },
                )
            }
        }
    }
}

@Composable
fun MutualServersPanel(state: TabLoad<uniffi.cl_ffi.MutualsFfi>, onRetry: () -> Unit, onOpen: (String) -> Unit) = ProfilePanel {
    when (state) {
        TabLoad.Loading -> PanelLoading("Loading…")
        is TabLoad.Failed -> PanelError("Couldn’t load mutual servers.", onRetry)
        is TabLoad.Ready -> if (state.value.servers.isEmpty()) PanelEmpty("No servers in common yet.") else Column {
            val mine = remember { runCatching { Core.engine.servers() }.getOrNull().orEmpty().associateBy { it.serverId } }
            state.value.servers.forEach { s ->
                MutualRow(
                    title = s.name, subtitle = null, label = "${s.name}: go to server",
                    leading = { ServerIconImage(s.serverId, s.name, mine[s.serverId]?.iconAttachment, 40.dp, 12.dp) }, onClick = { onOpen(s.serverId) },
                )
            }
        }
    }
}

@Composable
private fun MutualRow(title: String, subtitle: String?, label: String, leading: @Composable () -> Unit, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(12.dp)).clickable(onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = label; role = Role.Button }.padding(horizontal = 6.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        leading()
        Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClText(title, Cl.Roles.rowTitle, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
            subtitle?.let { ClText(it, Cl.Roles.monoSm, ClTone.Tertiary, maxLines = 1) }
        }
        ClIcon(ClIcons.ChevronRight, 18.dp, ClHere.Colors.faint)
    }
}

// ── Achievements (desktop `LevelProgress` + `AchievementsSheet`, embedded) ─────────────────

/** Desktop achievement units, for your own progress line ("3 / 10 h"). */
private fun progressText(cur: Double, target: Double, unit: String): String {
    val c = minOf(cur, target)
    fun n(v: Double) = if (unit == "hours") (if (v < 10) String.format(java.util.Locale.US, "%.1f", v) else v.toLong().toString()) else v.toLong().toString()
    val suffix = when (unit) { "hours" -> " h"; "minutes" -> " min"; "days" -> " days"; "people" -> " people"; else -> "" }
    return "${n(c)} / ${n(target)}$suffix"
}

private val TIER_RANK = mapOf("gold" to 3, "silver" to 2, "bronze" to 1)
private fun tierLabel(t: String) = when (t) { "gold" -> "Gold"; "silver" -> "Silver"; else -> "Bronze" }

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun AchievementsPanel(
    name: String, isSelf: Boolean, level: Int?, serverPoints: Int?, eggCount: Int?,
    state: TabLoad<List<Pair<String, String?>>>, onRetry: () -> Unit,
) = ProfilePanel {
    val unlocked = (state as? TabLoad.Ready)?.value
    val months = remember(unlocked) { unlocked.orEmpty().toMap() }
    // Your own progress toward locked ones (counted on this phone, never sent).
    val progress = remember(isSelf) {
        if (!isSelf) emptyMap() else runCatching {
            val arr = org.json.JSONObject(Core.engine.achSnapshot()).optJSONArray("items")
            (0 until (arr?.length() ?: 0)).mapNotNull { arr?.optJSONObject(it) }.associate { it.optString("id") to Triple(it.optDouble("current", 0.0), it.optDouble("target", 0.0), it.optString("unit")) }
        }.getOrDefault(emptyMap())
    }
    // Level (desktop LevelProgress): the server's level; "not shared" when it sent none.
    if (level == null) {
        Row(Modifier.fillMaxWidth().background(profileCard(), RoundedCornerShape(14.dp)).padding(14.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            ClIcon(ClIcons.Lock, 18.dp, ClHere.Colors.muted)
            Column { ClText("Level not shared", Cl.Roles.rowTitle); ClText("$name doesn’t share their level with you.", Cl.Roles.caption, ClTone.Tertiary) }
        }
    } else {
        val m = remember(level, serverPoints, unlocked, eggCount) {
            uniffi.cl_ffi.profileLevelProgress(level.toULong(), serverPoints?.toULong(), unlocked?.map { it.first }, (eggCount ?: 0).toULong())
        }
        Column(Modifier.fillMaxWidth().background(profileCard(), RoundedCornerShape(14.dp)).padding(14.dp).semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(Modifier.size(40.dp).border(3.dp, ClHere.Colors.lume, CircleShape), contentAlignment = Alignment.Center) { ClText(m.level.toString(), Cl.Roles.rowTitle) }
                ClText("Level ${m.level}" + if (m.max) " · Max" else "", Cl.Roles.rowTitle, modifier = Modifier.weight(1f).semantics { heading() })
                m.toGo?.let { ClText(it, Cl.Roles.caption, ClTone.Accent) }
            }
            ClText(m.line, Cl.Roles.body, ClTone.Secondary)
            Box(Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(3.dp)).background(profileWell())) {
                Box(Modifier.fillMaxWidth(m.fraction.toFloat()).height(6.dp).background(ClHere.Colors.lume))
            }
            val src = buildList {
                (unlocked?.size)?.let { add("$it achievement${if (it == 1) "" else "s"}") }
                eggCount?.takeIf { it > 0 }?.let { add("$it easter egg${if (it == 1) "" else "s"} found") }
            }
            if (src.isNotEmpty()) ClText(src.joinToString("  ·  "), Cl.Roles.caption, ClTone.Secondary)
            ClText(m.how, Cl.Roles.caption, ClTone.Tertiary)
        }
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        ClText("Achievements", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.weight(1f).semantics { heading() })
        ClText("${months.size} of ${ACHIEVEMENTS.size}", Cl.Roles.caption, ClTone.Tertiary)
    }
    when (state) {
        TabLoad.Loading -> PanelLoading("Loading achievements…")
        is TabLoad.Failed -> PanelError("Couldn’t load achievements right now.", onRetry)
        is TabLoad.Ready -> {
            var filter by remember { mutableStateOf(if (months.isNotEmpty() || !isSelf) "unlocked" else "locked") }
            Row(Modifier.fillMaxWidth().background(profileWell(), RoundedCornerShape(12.dp)).padding(3.dp).semantics { selectableGroup() }) {
                listOf("unlocked" to "Unlocked · ${months.size}", "locked" to "Locked · ${ACHIEVEMENTS.size - months.size}").forEach { (f, label) ->
                    val on = filter == f
                    Box(Modifier.weight(1f).heightIn(min = 48.dp).clip(RoundedCornerShape(10.dp)).background(if (on) profileCard() else Color.Transparent)
                        .clickable { filter = f }.semantics { role = Role.Tab; selected = on }, contentAlignment = Alignment.Center) {
                        ClText(label, Cl.Roles.label, if (on) ClTone.Body else ClTone.Tertiary, maxLines = 1)
                    }
                }
            }
            val list = if (filter == "unlocked") ACHIEVEMENTS.filter { it.id in months }.sortedWith(compareByDescending<Achievement> { TIER_RANK[it.tier] ?: 0 }.thenByDescending { months[it.id] ?: "" })
            else ACHIEVEMENTS.filter { it.id !in months }.let { locked ->
                if (!isSelf) locked else {
                    fun frac(a: Achievement) = progress[a.id]?.let { (c, t, _) -> if (t > 0) minOf(1.0, c / t) else 0.0 } ?: 0.0
                    locked.sortedWith(compareBy<Achievement> { it.secret }.thenByDescending { it.starter }.thenByDescending { if (it.secret) 0.0 else frac(it) })
                }
            }
            if (list.isEmpty()) PanelEmpty(if (filter == "unlocked") (if (isSelf) "Nothing unlocked yet. Check Locked to see what to aim for." else "Nothing unlocked yet.") else "Every achievement is unlocked.")
            else Column {
                list.forEach { a ->
                    val on = a.id in months
                    val p = if (isSelf && !on && !a.secret) progress[a.id]?.takeIf { it.second > 0 } else null
                    val month = months[a.id]?.let { uniffi.cl_ffi.formatYearMonth(it) }
                    Column(Modifier.semantics(mergeDescendants = true) {
                        stateDescription = "${tierLabel(a.tier)}, " + (if (on) "unlocked" + (month?.let { " $it" } ?: "") else "locked")
                    }) {
                        AchievementMedal(a, on, month?.let { "${tierLabel(a.tier)} · Unlocked $it" } ?: if (on) tierLabel(a.tier) else null)
                        if (p != null) {
                            Row(Modifier.padding(start = 52.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Box(Modifier.weight(1f).height(4.dp).clip(RoundedCornerShape(2.dp)).background(profileWell())) {
                                    Box(Modifier.fillMaxWidth(minOf(1.0, p.first / p.second).toFloat()).height(4.dp).background(ClHere.Colors.lume))
                                }
                                ClText(progressText(p.first, p.second, p.third), Cl.Roles.caption, ClTone.Tertiary)
                            }
                        }
                    }
                }
            }
        }
    }
}

// ── Integrations (desktop `ProfileIntegrationsSection` + `ProfileIntegrationsPanels`) ──────

/** A connected account card (desktop `ProfileConnection`). */
data class ProfileConnection(val platform: String, val name: String, val verified: Boolean, val url: String?)

/** Pictures by art ref, fetched once per session THROUGH our API (never Steam / Spotify). */
object IntegrationArt {
    private val cache = mutableStateMapOf<String, ImageBitmap?>()
    @Composable
    fun Image(refs: List<String>, size: Dp, radius: Dp, fallback: @Composable () -> Unit) {
        val key = refs.joinToString("|")
        LaunchedEffect(key) {
            for (r in refs) {
                if (cache.containsKey(r)) { if (cache[r] != null) return@LaunchedEffect else continue }
                val bmp = withContext(Dispatchers.Default) {
                    runCatching { Core.engine.integrationArt(r) }.getOrNull()?.let { b -> chat.cipherline.nativeapp.core.ImageGuard.decode(b, 2048)?.asImageBitmap() }
                }
                cache[r] = bmp
                if (bmp != null) return@LaunchedEffect
            }
        }
        val bmp = refs.firstNotNullOfOrNull { cache[it] }
        Box(Modifier.size(size).clip(RoundedCornerShape(radius)).background(profileWell()), contentAlignment = Alignment.Center) {
            if (bmp != null) androidx.compose.foundation.Image(bmp, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) else fallback()
        }
    }
}

@Composable
fun IntegrationsPanel(
    isSelf: Boolean,
    connections: List<ProfileConnection>,
    steam: TabLoad<uniffi.cl_ffi.SteamCardFfi?>,
    spotify: TabLoad<List<uniffi.cl_ffi.SpotifyItemFfi>>,
    onRetry: () -> Unit,
    onConnect: () -> Unit,
) = ProfilePanel {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    if (connections.isEmpty()) PanelEmpty(if (isSelf) "You have not connected any accounts yet." else "No connected accounts to show.")
    connections.forEach { c ->
        val label = LINK_RULES[c.platform]?.label ?: if (c.platform == "steam") "Steam" else c.platform.replaceFirstChar { it.uppercase() }
        Row(
            Modifier.fillMaxWidth().heightIn(min = 56.dp).background(profileCard(), RoundedCornerShape(14.dp)).clip(RoundedCornerShape(14.dp))
                .let { m -> c.url?.let { u -> m.clickable { openExternalLink(ctx, u) } } ?: m }
                .semantics(mergeDescendants = true) { contentDescription = "${c.name} on $label" + (if (c.verified) ", verified" else "") + (if (c.url != null) ". Opens in your browser." else "") }
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            LucideIcon(platformIcon(c.platform), 20.dp, ClHere.Colors.lume)
            Column(Modifier.weight(1f)) {
                ClText(c.name, Cl.Roles.rowTitle, maxLines = 1)
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    ClText(label, Cl.Roles.caption, ClTone.Tertiary)
                    if (c.verified) { ClIcon(ClIcons.Verified, 12.dp, ClHere.Colors.ok); ClText("Verified", Cl.Roles.caption, ClTone.Tertiary) }
                }
            }
            if (c.url != null) ClIcon(ClIcons.External, 16.dp, ClHere.Colors.faint)
        }
    }
    when (steam) {
        TabLoad.Loading -> {}
        is TabLoad.Failed -> PanelError("Couldn’t load the Steam showcase.", onRetry)
        is TabLoad.Ready -> steam.value?.let { card -> card.activity?.let { SteamShowcase(card, it) } }
    }
    (spotify as? TabLoad.Ready)?.value?.takeIf { it.isNotEmpty() }?.let { SpotifyShowcase(it) }
    if (isSelf) ClButton("Connect accounts", onConnect, variant = ClButtonVariant.Ghost, icon = ClIcons.Plus)
}

private fun platformIcon(p: String) = when (p) {
    "steam" -> "gamepad-2"; "github" -> "code"; "twitch", "youtube", "medal" -> "camera"; "spotify" -> "music"; "discord" -> "headphones"; "bluesky" -> "feather"; else -> "globe"
}

@Composable
private fun SectionCard(title: String, content: @Composable () -> Unit) {
    Column(Modifier.fillMaxWidth().background(profileCard(), RoundedCornerShape(14.dp)).padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        ClText(title, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.semantics { heading() })
        content()
    }
}

private fun parseColor(h: String?) = h?.let { runCatching { Color(android.graphics.Color.parseColor(it)) }.getOrNull() }

/** Desktop `SteamShowcase`. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SteamShowcase(card: uniffi.cl_ffi.SteamCardFfi, a: uniffi.cl_ffi.SteamActivityFfi) = SectionCard("Steam") {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val avatar = remember(card.avatar) { card.avatar?.let { b -> chat.cipherline.nativeapp.core.ImageGuard.decode(b, 2048)?.asImageBitmap() } }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.size(44.dp).clip(RoundedCornerShape(10.dp)).background(profileWell()), contentAlignment = Alignment.Center) {
            if (avatar != null) Image(avatar, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) else LucideIcon("gamepad-2", 20.dp, ClHere.Colors.muted)
        }
        Column(Modifier.weight(1f)) {
            ClText(card.personaName ?: "Steam", Cl.Roles.rowTitle, maxLines = 1)
            ClText(a.memberLine, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
        }
        a.level?.let { lvl ->
            val c = parseColor(a.levelColor) ?: ClHere.Colors.muted
            Box(Modifier.size(36.dp).border(2.dp, c, CircleShape).semantics { contentDescription = "Steam level $lvl" }, contentAlignment = Alignment.Center) { ClText(lvl.toString(), Cl.Roles.label) }
        }
    }
    val into = a.xpIntoLevel; val span = a.xpLevelSpan; val next = a.xpToNext
    if (a.level != null && into != null && span != null && next != null && span > 0uL) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.semantics(mergeDescendants = true) { contentDescription = "%,d XP to level %d".format(next.toLong(), a.level!!.toLong() + 1) }) {
            Box(Modifier.weight(1f).height(5.dp).clip(RoundedCornerShape(3.dp)).background(profileWell())) {
                Box(Modifier.fillMaxWidth((into.toFloat() / span.toFloat()).coerceIn(0f, 1f)).height(5.dp).background(ClHere.Colors.lume))
            }
            ClText("%,d XP to %d".format(next.toLong(), a.level!!.toLong() + 1), Cl.Roles.caption, ClTone.Tertiary)
        }
    }
    if (a.stats.isNotEmpty()) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        a.stats.forEach { s ->
            Column(Modifier.background(profileWell(), RoundedCornerShape(10.dp)).padding(horizontal = 12.dp, vertical = 8.dp).semantics(mergeDescendants = true) {}) {
                ClText(s.value, Cl.Roles.rowTitle); ClText(s.label, Cl.Roles.caption, ClTone.Tertiary)
            }
        }
    }
    a.privacyText?.let { t ->
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { ClIcon(ClIcons.Hide, 14.dp, ClHere.Colors.muted); ClText(t, Cl.Roles.caption, ClTone.Secondary) }
    }
    a.nowPlaying?.let { g ->
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            IntegrationArt.Image(g.artRefs, 44.dp, 8.dp) { ClIcon(ClIcons.Gamepad, 16.dp, ClHere.Colors.muted) }
            Column { ClText("Playing now", Cl.Roles.caption, ClTone.Accent); ClText(g.name, Cl.Roles.rowTitle, maxLines = 1) }
        }
    }
    if (a.topGames.isNotEmpty()) {
        ClText("Most played", Cl.Roles.caption, ClTone.Tertiary)
        val peak = a.topGames.maxOf { it.minutesTotal }.coerceAtLeast(1uL)
        a.topGames.forEach { g ->
            val h = uniffi.cl_ffi.formatSteamHours(g.minutesTotal)
            SteamGameRow(g, h, "all time", g.minutesTotal.toFloat() / peak.toFloat(), "$h played in total") { openExternalLink(ctx, g.storeUrl) }
        }
    }
    if (a.recent.isNotEmpty()) {
        ClText("Last two weeks", Cl.Roles.caption, ClTone.Tertiary)
        val peak = a.recent.maxOf { it.minutes2w }.coerceAtLeast(1uL)
        a.recent.forEach { g ->
            val two = uniffi.cl_ffi.formatSteamPlaytime(g.minutes2w); val all = uniffi.cl_ffi.formatSteamPlaytime(g.minutesTotal)
            SteamGameRow(g, two, "$all total", g.minutes2w.toFloat() / peak.toFloat(), "$two in the last two weeks, $all in total") { openExternalLink(ctx, g.storeUrl) }
        }
    }
    a.achievements?.let { ach ->
        ClText("Achievements in ${ach.game}", Cl.Roles.caption, ClTone.Tertiary)
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.semantics(mergeDescendants = true) { contentDescription = "${ach.unlocked} of ${ach.total} achievements" }) {
            Box(Modifier.weight(1f).height(5.dp).clip(RoundedCornerShape(3.dp)).background(profileWell())) {
                Box(Modifier.fillMaxWidth((ach.unlocked.toFloat() / ach.total.toFloat()).coerceIn(0f, 1f)).height(5.dp).background(ClHere.Colors.glow))
            }
            ClText("${ach.unlocked} / ${ach.total}", Cl.Roles.caption, ClTone.Secondary)
        }
        ach.recent.forEach { r ->
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                IntegrationArt.Image(listOfNotNull(r.iconRef), 32.dp, 6.dp) { ClIcon(ClIcons.Star, 14.dp, ClHere.Colors.muted) }
                Column(Modifier.weight(1f)) { ClText(r.name, Cl.Roles.body, maxLines = 1); r.description?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary, maxLines = 2) } }
                r.unlockedOn?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
            }
        }
    }
    a.nothingText?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary) }
}

@Composable
private fun SteamGameRow(g: uniffi.cl_ffi.SteamGameFfi, big: String, small: String, meter: Float, label: String, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(10.dp)).clickable(onClick = onClick)
            .semantics(mergeDescendants = true) { contentDescription = "${g.name}: $label. Opens the Steam store page." }.padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        IntegrationArt.Image(g.artRefs, 64.dp, 6.dp) { ClIcon(ClIcons.Gamepad, 16.dp, ClHere.Colors.muted) }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            ClText(g.name, Cl.Roles.body, maxLines = 1)
            Box(Modifier.fillMaxWidth().height(3.dp).clip(RoundedCornerShape(2.dp)).background(profileWell())) {
                Box(Modifier.fillMaxWidth(meter.coerceIn(0.02f, 1f)).height(3.dp).background(ClHere.Colors.lume))
            }
        }
        Column(horizontalAlignment = Alignment.End) { ClText(big, Cl.Roles.label); ClText(small, Cl.Roles.caption, ClTone.Tertiary) }
    }
}

/** Desktop `SpotifyShowcase`: a row per playlist / album; tapping one opens it out with "Open in Spotify". */
@Composable
fun SpotifyShowcase(items: List<uniffi.cl_ffi.SpotifyItemFfi>) = SectionCard("Spotify") {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    var open by remember { mutableStateOf<String?>(null) }
    items.forEach { it ->
        val kind = if (it.kind == "album") "Album" else "Playlist"
        val isOpen = open == it.id
        Row(
            Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(10.dp)).clickable { open = if (isOpen) null else it.id }
                .semantics(mergeDescendants = true) { stateDescription = if (isOpen) "Expanded" else "Collapsed" }.padding(vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            IntegrationArt.Image(listOfNotNull(it.coverRef), 44.dp, 6.dp) { LucideIcon("music", 18.dp, ClHere.Colors.muted) }
            Column(Modifier.weight(1f)) { ClText(it.title, Cl.Roles.rowTitle, maxLines = 1); ClText("$kind on Spotify", Cl.Roles.caption, ClTone.Tertiary) }
            ClIcon(if (isOpen) ClIcons.ChevronUp else ClIcons.ChevronDown, 16.dp, ClHere.Colors.faint)
        }
        if (isOpen) Row(Modifier.fillMaxWidth().padding(bottom = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            IntegrationArt.Image(listOfNotNull(it.coverRef), 112.dp, 10.dp) { LucideIcon("music", 28.dp, ClHere.Colors.muted) }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                ClText(kind, Cl.Roles.caption, ClTone.Accent); ClText(it.title, Cl.Roles.rowTitle)
                ClButton("Open in Spotify", { openExternalLink(ctx, it.url) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.External)
            }
        }
    }
}

/** The overview's one-row Steam summary (desktop `SteamHighlight`); tapping opens Integrations. */
@Composable
fun SteamHighlightRow(a: uniffi.cl_ffi.SteamActivityFfi, onOpen: (() -> Unit)?) {
    val title = a.highlightTitle ?: return
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).background(profileCard(), RoundedCornerShape(12.dp)).clip(RoundedCornerShape(12.dp))
            .let { m -> if (onOpen != null) m.clickable(onClick = onOpen) else m }.padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        a.level?.let { lvl -> val c = parseColor(a.levelColor) ?: ClHere.Colors.muted
            Box(Modifier.size(28.dp).border(2.dp, c, CircleShape).semantics { contentDescription = "Steam level $lvl" }, contentAlignment = Alignment.Center) { ClText(lvl.toString(), Cl.Roles.caption) } }
        LucideIcon("gamepad-2", 16.dp, ClHere.Colors.lume)
        Column(Modifier.weight(1f)) {
            ClText((if (a.highlightLive) "Playing " else "") + title, Cl.Roles.body, if (a.highlightLive) ClTone.Accent else ClTone.Body, maxLines = 1)
            a.highlightSubtitle?.takeIf { it.isNotBlank() }?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1) }
        }
        if (onOpen != null) ClIcon(ClIcons.ChevronRight, 16.dp, ClHere.Colors.faint)
    }
}

/** Desktop `MostPlayedPanel`: the week's top three as quiet bars. */
@Composable
fun MostPlayedSection(games: List<uniffi.cl_ffi.PlayedGameFfi>) {
    if (games.isEmpty()) return
    val top = games.maxOf { it.minutes }.coerceAtLeast(1.0)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            ClIcon(ClIcons.Gamepad, 12.dp, ClHere.Colors.faint)
            ClText("Most played this week", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.semantics { heading() })
        }
        games.forEach { g ->
            Column(Modifier.semantics(mergeDescendants = true) { contentDescription = "${g.game}: ${g.label} this week" }, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Row { ClText(g.game, Cl.Roles.body, maxLines = 1, modifier = Modifier.weight(1f)); ClText(g.label, Cl.Roles.caption, ClTone.Tertiary) }
                Box(Modifier.fillMaxWidth().height(4.dp).clip(RoundedCornerShape(2.dp)).background(profileWell())) {
                    Box(Modifier.fillMaxWidth((g.minutes / top).toFloat().coerceIn(0.02f, 1f)).height(4.dp).background(ClHere.Colors.lume))
                }
            }
        }
    }
}
