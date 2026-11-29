package chat.cipherline.nativeapp.design

import androidx.compose.foundation.layout.fillMaxWidth

import androidx.compose.ui.semantics.contentDescription

import androidx.compose.ui.semantics.semantics

import androidx.compose.foundation.background

import androidx.compose.foundation.layout.size

import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.union

import androidx.compose.ui.Modifier
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput

import androidx.compose.ui.unit.dp

import androidx.compose.foundation.border

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetState
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

// ── Bottom sheets ────────────────────────────────────────────────────────────────────────────
//
// Motion rules for sheets (usability lane, 2026-11-14; usability2 2026-11-15):
//   • A sheet always LEAVES the way it came: it slides down. Removing a Material
//     `ModalBottomSheet` from composition (`sheetFor = null` in an item's onClick) tears its
//     window down on the next frame — the sheet and its scrim vanish in one frame (U3). Close a
//     `ClSheet` with `close()` instead; it plays the hide, then tells the owner.
//     Every sheet in the app goes through `ClSheet` (usability2): a raw `ModalBottomSheet` is
//     a bug. Inside a sheet whose content calls its owner's `onDismiss()`, shadow it with
//     `val onDismiss = closer::close` so every in-sheet "Cancel" / "Done" slides away too.
//   • One tap = one action: once `close()` has run, further taps on the sheet's items are ignored
//     while it slides away (a double tap on "Delete" used to run the action twice).
//   • Never block input elsewhere: the scrim stops intercepting the moment the hide starts.
//   • State-only actions (react, copy, save) run AT ONCE, so the result is already on screen
//     behind the sliding sheet; actions that need focus or open another overlay (reply → the
//     keyboard, "More reactions" → the picker) run AFTER the hide (`close { … }`), because focus
//     cannot move to the activity window while the sheet's window still holds it.
//   • Drag down, a scrim tap and Back (incl. predictive back on Android 14+, which Material
//     drives from the sheet itself) all play the same hide. A sheet that must not be dismissed
//     mid-task passes `canDismiss = { !busy }`.
//   • Reduce Motion (animator scale 0): Material's hide becomes instant, nothing to do here.
//   • Never open a sheet while the keyboard is up (U6): the sheet's window is laid out above the
//     keyboard and then chases it down as it closes (it jumps, and for a few frames a black band
//     shows under it). Close the keyboard first and open the sheet once it is down — see
//     `ThreadScreen`'s `openWhenKeyboardDown`. Overriding the sheet's insets is NOT a fix: with
//     the IME ignored, the sheet stayed anchored to the keyboard-shortened window, stuck at the top.

/**
 * A sheet's handle: closes it with its hide animation. Get one from [rememberClSheet] when code
 * OUTSIDE the sheet's content (an async result, a parent callback) must close it too — shadow the
 * owner's callback at the top of the function: `val sheet = rememberClSheet(onDismiss);
 * val onDismiss: () -> Unit = { sheet.close() }` — or take the one [ClSheet] hands its content.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Stable
class ClSheetCloser internal constructor(
    private val state: SheetState,
    private val scope: CoroutineScope,
    private val dismiss: State<() -> Unit>,
    internal val allow: State<() -> Boolean>,
) {
    internal var closing = false
    /** Slide the sheet away, then dismiss it and run [after]. Idempotent. */
    fun close(after: () -> Unit) {
        if (closing) return
        closing = true
        scope.launch { try { state.hide() } finally { dismiss.value(); after() } }
    }
    /** The no-argument form (`{ sheet.close() }`). */
    fun close() = close {}
    /** Run [action] now (state-only actions), then slide away. Ignored once closing. */
    fun act(action: () -> Unit) { if (!closing) { action(); close() } }
    /** Slide away first, then run [action] (focus / another overlay). Ignored once closing. */
    fun then(action: () -> Unit) = close(action)
    /** `onClick = closer.click { … }` — [act] as a lambda. */
    fun click(action: () -> Unit): () -> Unit = { act(action) }
    /** Called by the sheet when the user dismissed it (drag / scrim / Back): the hide already ran. */
    internal fun dismissedByUser() { if (!closing) { closing = true; dismiss.value() } }
    internal val sheetState: SheetState get() = state
}

/**
 * The handle of a sheet about to be shown with [ClSheet]. [onDismiss] runs once it is gone.
 * [canDismiss] false (a restore running, a request in flight) ignores drag / scrim / Back.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun rememberClSheet(onDismiss: () -> Unit, skipPartiallyExpanded: Boolean = true, canDismiss: () -> Boolean = { true }): ClSheetCloser {
    val allow = rememberUpdatedState(canDismiss)
    val dismiss = rememberUpdatedState(onDismiss)
    val holder = remember { arrayOfNulls<ClSheetCloser>(1) }
    val state = rememberModalBottomSheetState(
        skipPartiallyExpanded = skipPartiallyExpanded,
        // A programmatic close() always goes through; only the user's drag / scrim / Back asks.
        confirmValueChange = { it != SheetValue.Hidden || holder[0]?.closing == true || allow.value() },
    )
    val scope = rememberCoroutineScope()
    return remember { ClSheetCloser(state, scope, dismiss, allow).also { holder[0] = it } }
}

/**
 * The house bottom sheet: Material `ModalBottomSheet` with the Cipherline surface and scrim,
 * skipping the half-open state (a half-open sheet reads as stuck), closing with its animation.
 * [onDismiss] runs once the sheet is gone (drag down, scrim tap, Back, or [ClSheetCloser.close]).
 */
@Composable
fun ClSheet(
    onDismiss: () -> Unit,
    skipPartiallyExpanded: Boolean = true,
    canDismiss: () -> Boolean = { true },
    containerColor: Color = clHere.tokens.colorsDeep,
    content: @Composable ColumnScope.(ClSheetCloser) -> Unit,
) = ClSheet(rememberClSheet(onDismiss, skipPartiallyExpanded, canDismiss), containerColor, content)

/** [ClSheet] with a handle from [rememberClSheet]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ClSheet(sheet: ClSheetCloser, containerColor: Color = clHere.tokens.colorsDeep, content: @Composable ColumnScope.(ClSheetCloser) -> Unit) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    // member-card lane: every sheet is the app's ONE popup surface (desktop `.ctxm`: --deep over the page's
    // --abyss, 1 px --border hairline) — the hairline along the top edge is what separates it from a page
    // of nearly the same tone; no bright slabs, no Material tonal tint.
    val shape = androidx.compose.foundation.shape.RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp)
    val finger = remember { mutableStateOf(false) }
    ModalBottomSheet(
        onDismissRequest = { if (sheet.allow.value() || sheet.closing) sheet.dismissedByUser() },
        sheetState = sheet.sheetState,
        containerColor = containerColor,
        scrimColor = clK.tokens.glassSheetScrim,
        shape = shape,
        tonalElevation = 0.dp,
        dragHandle = { SheetTopEdge() },
        modifier = Modifier.watchFinger(finger),
    ) {
        ReleaseWindowWhileHiding(sheet, finger)
        SheetBarTone(containerColor, LocalClIsland.current)
        // Keyboard / small-screen cap: the sheet's box already ends at the keyboard (adjustResize + the sheet's own IME
        // padding), but its content was measured against that WHOLE box, so a form taller than the room above the keyboard
        // grew past the box and its top slid under the status bar. Cap the content one status bar short of the box: a sheet is only as tall as its content, never taller than the room, and the forms that own a
        // verticalScroll (status, channel create, server flows…) now scroll inside the sheet instead of under the clock.
        // A form with no scroll of its own that still does not fit gets one (SheetBody); sheets that fill (lists, pickers) keep
        // the bounded constraints they were built for.
        val density = androidx.compose.ui.platform.LocalDensity.current
        val statusTop = with(density) { androidx.compose.foundation.layout.WindowInsets.statusBars.getTop(this).toDp() }
        androidx.compose.foundation.layout.BoxWithConstraints {
            val room = (maxHeight - statusTop).coerceAtLeast(120.dp)
            // The sheet's box already ends at the keyboard, and the keyboard covers the navigation bar: tell the forms inside so
            // their own `imePadding()` / `navigationBarsPadding()` (several have both) add nothing a second time — that was the
            // empty strip between a sheet's last button and the keyboard.
            val imeUp = androidx.compose.foundation.layout.WindowInsets.ime.getBottom(density) > 0
            val consumed = if (imeUp) androidx.compose.foundation.layout.WindowInsets.ime.union(androidx.compose.foundation.layout.WindowInsets.navigationBars)
                else androidx.compose.foundation.layout.WindowInsets.ime
            SheetBody(room, Modifier.consumeWindowInsets(consumed)) { content(sheet) }
        }
    }
}


/**
 * call-popups-dark: the sheet is its own window, and Material set ITS status / navigation bar icons from the SYSTEM dark mode
 * (`!isSystemInDarkTheme()`), not from the app theme or the sheet — a call sheet (dark island) on a phone in system light mode
 * got dark gesture-bar icons on its dark bottom, and a Light-theme sheet on a phone in system dark mode white ones. Material only
 * sets them when the window is created, so this runs once after it: navigation-bar icons read on the sheet's own colour; the
 * status bar (the scrim over the page) is light over a dark island, else it follows the theme's ground like a page does.
 */
@Composable
private fun SheetBarTone(container: Color, island: Boolean) {
    val view = androidx.compose.ui.platform.LocalView.current
    val navDark = StatusBarTone.wantsDarkIcons(container.luminance())
    val statusDark = !island && StatusBarTone.surfaceWantsDark
    LaunchedEffect(navDark, statusDark) {
        val window = generateSequence(view.parent) { it.parent }.filterIsInstance<androidx.compose.ui.window.DialogWindowProvider>().firstOrNull()?.window
            ?: return@LaunchedEffect
        val c = androidx.core.view.WindowCompat.getInsetsController(window, window.decorView)
        c.isAppearanceLightNavigationBars = navDark
        c.isAppearanceLightStatusBars = statusDark
    }
}

/** [finger] = a finger is down on the sheet (Initial pass, consumes nothing). */
private fun Modifier.watchFinger(finger: androidx.compose.runtime.MutableState<Boolean>): Modifier = pointerInput(Unit) {
    awaitEachGesture {
        awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
        finger.value = true
        // smooth-android: the sheet is its own window, so the activity never sees this finger; it asks for the high refresh rate here.
        FrameRate.finger(true)
        try { do { val ev = awaitPointerEvent(PointerEventPass.Initial) } while (ev.changes.any { it.pressed }) } finally { finger.value = false; FrameRate.finger(false) }
    }
}

/**
 * gestures #159 (sheet over a page): once the sheet is sliding away — Back, a committed drag, a scrim tap or [ClSheetCloser.close]
 * — its window stops taking touches AND focus. The sheet is its own window; it used to hold every touch and the Back key until
 * the hide animation had finished and the owner removed it, so a back swipe or Back right after closing a sheet was dropped.
 * Now the next Back / back swipe goes straight to the page under it, while the sheet is still on its way down. A finger still
 * dragging the sheet keeps it (the drag decides; only the release starts the hide). Undone if the sheet comes back up.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ReleaseWindowWhileHiding(sheet: ClSheetCloser, finger: State<Boolean>) {
    val view = androidx.compose.ui.platform.LocalView.current
    LaunchedEffect(sheet) {
        val window = generateSequence(view.parent) { it.parent }.filterIsInstance<androidx.compose.ui.window.DialogWindowProvider>().firstOrNull()?.window
            ?: return@LaunchedEffect
        val flags = android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
        var through = false
        androidx.compose.runtime.snapshotFlow { Triple(sheet.sheetState.targetValue, sheet.sheetState.currentValue, finger.value) }.collect { (target, current, down) ->
            if (GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "sheet target=$target current=$current finger=$down closing=${sheet.closing}")
            val want = when {
                target != SheetValue.Hidden -> false
                through -> true
                else -> current != SheetValue.Hidden && (sheet.closing || !down)
            }
            if (want != through) {
                through = want
                if (want) window.addFlags(flags) else window.clearFlags(flags)
            }
        }
    }
}

/**
 * A sheet driven by a nullable item ([item] non-null = open). When the owner clears [item]
 * itself (an action that sets `menuFor = null`, an async result), the sheet still slides away
 * with the last item instead of vanishing — so call sites that cannot route every close through
 * the closer stay smooth.
 */
@Composable
fun <T : Any> ClSheetFor(
    item: T?,
    onDismiss: () -> Unit,
    skipPartiallyExpanded: Boolean = true,
    canDismiss: () -> Boolean = { true },
    containerColor: Color = clHere.tokens.colorsDeep,
    content: @Composable ColumnScope.(T, ClSheetCloser) -> Unit,
) {
    var shown by remember { mutableStateOf(item) }
    if (item != null && item != shown) shown = item
    val s = shown ?: return
    val current = rememberUpdatedState(item)
    val closerRef = remember { arrayOfNulls<ClSheetCloser>(1) }
    // The owner dropped the item: play the hide, then let go of it.
    LaunchedEffect(item == null) { if (item == null) closerRef[0]?.close() ?: run { shown = null } }
    ClSheet(
        onDismiss = { shown = null; closerRef[0] = null; if (current.value != null) onDismiss() },
        skipPartiallyExpanded = skipPartiallyExpanded, canDismiss = canDismiss, containerColor = containerColor,
    ) { closer ->
        closerRef[0] = closer
        content(s, closer)
    }
}

/** [ClSheetFor] for a plain flag: `ClSheetIf(open, { open = false }) { closer -> … }`. */
@Composable
fun ClSheetIf(
    open: Boolean,
    onDismiss: () -> Unit,
    skipPartiallyExpanded: Boolean = true,
    canDismiss: () -> Boolean = { true },
    containerColor: Color = clHere.tokens.colorsDeep,
    content: @Composable ColumnScope.(ClSheetCloser) -> Unit,
) = ClSheetFor(if (open) Unit else null, onDismiss, skipPartiallyExpanded, canDismiss, containerColor) { _, c -> content(c) }


/** The sheet's top: a 1 dp hairline that follows the rounded top edge (desktop `.ctxm` border) and the drag handle. */
@Composable
private fun SheetTopEdge() {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    androidx.compose.foundation.layout.Box(Modifier.fillMaxWidth().height(22.dp), contentAlignment = androidx.compose.ui.Alignment.Center) {
        androidx.compose.foundation.Canvas(Modifier.fillMaxWidth().height(22.dp)) {
            val r = 24.dp.toPx(); val w = size.width; val sw = 1.dp.toPx()
            val path = androidx.compose.ui.graphics.Path().apply {
                moveTo(0f, r); arcTo(androidx.compose.ui.geometry.Rect(0f, 0f, 2 * r, 2 * r), 180f, 90f, false)
                lineTo(w - r, 0f); arcTo(androidx.compose.ui.geometry.Rect(w - 2 * r, 0f, w, 2 * r), 270f, 90f, false)
            }
            drawPath(path, clK.tokens.colorsBorder, style = androidx.compose.ui.graphics.drawscope.Stroke(sw * 2))
        }
        androidx.compose.foundation.layout.Box(Modifier.size(width = 36.dp, height = 4.dp).background(clK.tokens.colorsFaint.copy(alpha = 0.5f), androidx.compose.foundation.shape.RoundedCornerShape(2.dp))
            .semantics { contentDescription = "Drag handle" })
    }
}


/**
 * The sheet's content, capped at [room]. Content whose natural height fits is untouched. Content that is really taller than
 * the room (small phone, keyboard up, large font) gets a vertical scroll so its last button stays reachable; lists and
 * pickers (their intrinsics are refused) keep the bounded constraints they were built for. The scroll is added on the
 * following frame (state set during measure) and the content is then measured with a finite height, never infinite, so a
 * LazyColumn / verticalScroll inside cannot trip Compose's "scrollable in a scrollable" check.
 */
@Composable
private fun SheetBody(room: androidx.compose.ui.unit.Dp, modifier: Modifier, content: @Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit) {
    val scroll = androidx.compose.foundation.rememberScrollState()
    var scrolls by remember { mutableStateOf(false) }
    // verify-fixes #6: where the sheet's content / viewport / primary button are, for "field + primary button in view" and the pin.
    val geo = remember { SheetGeometry() }
    Box(modifier) {
    androidx.compose.ui.layout.Layout(
        content = {
            androidx.compose.runtime.CompositionLocalProvider(LocalSheetGeometry provides geo) {
                androidx.compose.foundation.layout.Column(Modifier.fillMaxWidth().onGloballyPositioned { geo.content = it }) { content() }
            }
        },
        modifier = Modifier.fillMaxWidth().heightIn(max = room)
            .onGloballyPositioned { geo.viewport = it; geo.viewportBottom = it.boundsInRoot().bottom }
            .then(if (scrolls) Modifier.verticalScroll(scroll) else Modifier),
    ) { measurables, c ->
        val m = measurables.single()
        val roomPx = room.roundToPx()
        val inf = androidx.compose.ui.unit.Constraints.Infinity
        val p = if (c.maxHeight == inf) {
            // Under our own scroll: the content gets a generous FINITE height (a nested LazyColumn would throw on infinite).
            m.measure(androidx.compose.ui.unit.Constraints(c.minWidth, c.maxWidth, 0, roomPx * 8))
        } else {
            // A Measurable may be measured only once, so ask for its natural height first (intrinsics; lists / subcompose
            // layouts refuse and stay on the bounded path).
            val natural = try { m.maxIntrinsicHeight(c.maxWidth) } catch (e: IllegalStateException) { -1 }
            if (natural > roomPx && !scrolls) scrolls = true
            m.measure(androidx.compose.ui.unit.Constraints(c.minWidth, c.maxWidth, 0, roomPx))
        }
        layout(p.width, p.height) { p.place(0, 0) }
    }
        // The primary button, pinned at the keyboard's edge while a field has focus and the real one is below the fold.
        val info = geo.pinnedInfo
        if (info != null && geo.pinVisible(0f)) {
            val d = androidx.compose.ui.platform.LocalDensity.current
            Box(Modifier.align(androidx.compose.ui.Alignment.BottomStart).padding(start = with(d) { geo.pinnedLeft.toDp() }).width(with(d) { geo.pinnedWidth.toDp() }).padding(bottom = 4.dp)
                .background(Brush.verticalGradient(listOf(Color.Transparent, Cl.Colors.deep, Cl.Colors.deep)))) {
                androidx.compose.runtime.CompositionLocalProvider(LocalSheetGeometry provides null) {
                    ClButton(info.text, info.onClick, fullWidth = true, size = info.size, enabled = info.enabled, loading = info.loading, icon = info.icon)
                }
            }
        }
    }
}
