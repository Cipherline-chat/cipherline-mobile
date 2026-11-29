package chat.cipherline.nativeapp.design

import android.os.Build
import android.view.HapticFeedbackConstants
import android.view.View
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalContext
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.currentCompositionLocalContext
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusManager
import androidx.compose.ui.focus.focusProperties
import androidx.compose.foundation.focusGroup
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.AwaitPointerEventScope
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.pointerInput
import chat.cipherline.nativeapp.ui.scrollTracePointers
import androidx.compose.ui.input.pointer.positionChangeIgnoreConsumed
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.first
import kotlin.math.abs

// ── The page stack ──────────────────────────────────────────────────────────────────────────
//
// Every full-screen page (thread, channel, settings and its panes, profile, chat / channel info,
// member lists, server management…) is a layer in one stack drawn by `PageStackHost` at the app
// root. A page is declared where its state lives — `PushPage(visible) { ChatInfoScreen(…) }` in
// the thread — and rendered by the host, so the page below can be moved without moving the page
// on top of it:
//
//   push  the page slides in from the right; the one below shifts left (PARALLAX) and dims.
//   pop   the reverse.
//   swipe left → right ANYWHERE on a pushed page drags it back 1:1 (the page below follows with
//         the parallax and the dim), commits past COMMIT_FRACTION or on a fling, else springs
//         back. Android 14+ predictive back drives the same animation.
//   Reduce Motion: pushes and pops are a short crossfade; a swipe still tracks the finger, but
//         without parallax.
//
// Only translation, alpha and a drawn scrim change per frame (graphicsLayer / drawWithContent),
// so a transition never re-measures or recomposes the pages.

/** Page motion, derived from the house tokens (`Cl.Timings`, `Cl.Easings`, `Cl.Springs`). */
object ClPageMotion {
    /** How far the page below moves left while covered, as a fraction of the width (iOS ≈ 0.3). */
    const val PARALLAX = 0.28f
    /** The scrim over a fully covered page. */
    const val DIM = 0.45f
    /**
     * Release past this much of the width commits a swipe (gestures #158: was 0.35 — a slow drag had to cover a third of the
     * screen, the owner "had to swipe harder than I want"). See [SwipeCommit] (design/AxisLock.kt) for the whole decision.
     */
    const val COMMIT_FRACTION = SwipeCommit.FRACTION
    /** A fling faster than this (dp/s) commits however short the swipe (was 650; the platform's pagers and drawers use 400). */
    const val FLING_DPS = SwipeCommit.FLING_DPS
    fun push(): AnimationSpec<Float> = tween(Cl.Timings.drift.toInt(), easing = ClEase.glide)
    fun pop(): AnimationSpec<Float> = tween((Cl.Timings.drift * 0.85f).toInt(), easing = ClEase.glide)
    /** After a finger lets go: the snappy spring's stiffness, critically damped (no bounce on a page). */
    fun settle(): AnimationSpec<Float> = spring(dampingRatio = 1f, stiffness = Cl.Springs.Snappy.stiffness)
    /** Reduce Motion: a short crossfade instead of a slide. */
    fun fade(): AnimationSpec<Float> = tween(Cl.Timings.viewEnter.toInt(), easing = ClEase.standard)
}

/** One pushed page. [progress] 0 = gone (off to the right, or transparent), 1 = in place. */
@Stable
class PageLayer internal constructor() {
    internal val id = nextId++
    internal var progress by mutableFloatStateOf(0f)
    /** A finger (or the predictive back gesture) is driving [progress]. */
    internal var tracking by mutableStateOf(false)
    /** Reduce Motion crossfade instead of the slide. */
    internal var fade by mutableStateOf(false)
    /** Where [progress] is heading (1 = shown, 0 = leaving). State: a leaving page lets go of input. */
    internal var target by mutableFloatStateOf(0f)
    internal var job: Job? = null
    internal var shown = false
    internal var content: (@Composable () -> Unit) by mutableStateOf({})
    internal var locals: CompositionLocalContext? by mutableStateOf(null)
    internal var onBack: () -> Unit = {}
    internal var swipeBack by mutableStateOf(true)
    /**
     * Pre-composed but not shown (speed-pass): the page waits off-screen at progress 0 so a swipe-to-open does not compose it mid-gesture.
     * A warm layer takes NO part in the stack: it is never the top page (Back and swipe-back belong to the page below), draws nothing
     * (alpha 0), is invisible to accessibility, cannot take focus and has no gesture area.
     */
    internal var warm by mutableStateOf(false)
    /**
     * Popped and sliding away (Back, a committed swipe, a button) — no finger on it. A leaving page is NOT the top any more
     * (gestures #159): Back, the predictive back gesture and swipe-back belong to the page below AT ONCE, while the exit
     * animation is still running. It used to stay "top" until its slide finished, and its full-screen gesture layer kept
     * covering the page below, so a second back swipe inside that window (~0.4 s) was dropped.
     */
    internal val leaving: Boolean get() = !warm && target == 0f && !tracking
    /** Fingers that went down on what is left of this page while it was leaving: it stays in the stack until they lift. */
    internal var holds by androidx.compose.runtime.mutableIntStateOf(0)
    private companion object { var nextId = 1L }
}

@Stable
class PageStack {
    internal val layers = mutableStateListOf<PageLayer>()
    internal var scope: CoroutineScope? = null
    internal var reduce = false
    internal var view: View? = null
    internal var focus: FocusManager? = null

    /** How many pages are pushed (0 = the root is showing). */
    val depth: Int get() = layers.count { !it.warm }

    /** The page Back and swipe-back act on: the last layer that is really on screen and staying there (not warm, not leaving). */
    internal val top: PageLayer? get() = layers.lastOrNull { !it.warm && !it.leaving }

    internal fun above(layer: PageLayer?): PageLayer? {
        if (layer == null) return layers.firstOrNull()
        val i = layers.indexOf(layer)
        return if (i < 0) null else layers.getOrNull(i + 1)
    }

    /** Animate [layer] to [target]; `gesture` = it continues a finger (velocity in progress/s). */
    internal fun settle(layer: PageLayer, target: Float, velocity: Float = 0f, gesture: Boolean = false, freshPush: Boolean = false): Job? {
        val scope = scope ?: run { layer.progress = target; return null }
        // smooth-android: a slide asks for the panel's top refresh rate for its length (design/FrameRate.kt); a finger already holds it.
        FrameRate.pulse()
        layer.job?.cancel()
        layer.target = target
        if (!gesture) layer.fade = reduce
        val spec = when {
            gesture -> ClPageMotion.settle()
            reduce -> ClPageMotion.fade()
            target >= 1f -> ClPageMotion.push()
            else -> ClPageMotion.pop()
        }
        val from = layer.progress
        // Reduce Motion is the system animator scale 0, which would cut every Compose animation;
        // the short crossfade keeps its own 1x clock (owner rule: pushes become a crossfade).
        val ctx = if (reduce && !gesture) FullSpeed else kotlin.coroutines.EmptyCoroutineContext
        return scope.launch(ctx) {
            // smooth-android (dev only, `log.tag.CLRECOMP`): the first frames of every slide, to see whether the first one jumps.
            var n = 0
            if (chat.cipherline.nativeapp.core.Recomp.on) chat.cipherline.nativeapp.core.Recomp.note("slide layer=${layer.id} from=$from to=$target gesture=$gesture")
            // smooth-android: a page that was NOT composed yet (a plain push: the chat, a channel, Settings, a profile) composes in the
            // slide's first frame, and the next frame or two are often heavy as well (its first effects, its first draw). The slide's
            // clock counted those long frames as animation time, so the first frame anyone SAW had the page already a quarter to half
            // of the way in (a jump, then the glide). For a fresh push the first [PushWait.EARLY] frames now advance the clock by at
            // most one refresh period each: a long early frame makes the slide pause for that frame, never jump; it starts on the
            // same frame as before (no added latency). A pre-composed page (warm / swipe-to-open) and finger-driven settles are untouched.
            if (freshPush) PushWait.await()
            val onFrame: (Float) -> Unit = { v ->
                layer.progress = v
                if (chat.cipherline.nativeapp.core.Recomp.on && n < 8) { chat.cipherline.nativeapp.core.Recomp.note("slide layer=${layer.id} f$n p=${"%.3f".format(v)}"); n++ }
            }
            if (freshPush && PushWait.capEarly) PushWait.animateCapped(from, target, velocity, spec, view, onFrame)
            else animate(from, target, velocity, spec) { v, _ -> onFrame(v) }
        }.also { layer.job = it }
    }

    /** Swipe / predictive back committed: slide away and tell the page's owner. */
    internal fun commitBack(layer: PageLayer, velocity: Float, gesture: Boolean) {
        if (gesture) haptic()
        focus?.clearFocus(force = true)
        val job = settle(layer, 0f, velocity, gesture)
        layer.onBack()
        // The owner refused to close (it handled back itself): come back in.
        scope?.launch { job?.join(); if (layer.shown && layer.target == 0f) settle(layer, 1f) }
    }

    internal fun haptic() {
        val v = view ?: return
        v.performHapticFeedback(if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.GESTURE_END else HapticFeedbackConstants.CLOCK_TICK)
    }
}

private object FullSpeed : androidx.compose.ui.MotionDurationScale { override val scaleFactor = 1f }

/** How a fresh push starts (see [PageStack.settle]). Dev-stack builds can switch it for A/B runs (`setprop log.tag.<X> DEBUG`):
 *  `CLPUSHNOCAP` = no early-frame cap (with no wait: the original behaviour), `CLPUSHWAIT1` / `CLPUSHWAIT2` = also wait one / two frames
 *  before the clock starts (`CLPUSHWAIT1` + `CLPUSHNOCAP` = this branch's first version). */
internal object PushWait {
    private fun dev(tag: String) = chat.cipherline.nativeapp.BuildConfig.IS_DEV && runCatching { chat.cipherline.nativeapp.core.ClLog.isLoggable(tag, chat.cipherline.nativeapp.core.ClLog.DEBUG) }.getOrDefault(false)   // (the platform logger is not mocked in JVM unit tests)
    private val frames: Int = when { dev("CLPUSHWAIT1") -> 1; dev("CLPUSHWAIT2") -> 2; else -> 0 }
    val capEarly: Boolean = !dev("CLPUSHNOCAP")
    /** Frames at the start of a fresh push whose clock advance is capped to one refresh period. */
    const val EARLY = 4

    suspend fun await() = repeat(frames) { androidx.compose.runtime.withFrameNanos { } }

    /**
     * [animate] with the first [EARLY] frames' time steps capped at one refresh period: the slide's clock counts at most one frame for
     * each of them however long it really took. Same spec, same end value, same velocity hand-over; respects the coroutine's
     * [androidx.compose.ui.MotionDurationScale] (0 = jump to the end, as animate does).
     */
    suspend fun animateCapped(from: Float, target: Float, velocity: Float, spec: AnimationSpec<Float>, view: android.view.View?, block: (Float) -> Unit) {
        val scale = kotlin.coroutines.coroutineContext[androidx.compose.ui.MotionDurationScale]?.scaleFactor ?: 1f
        if (scale == 0f) { block(target); return }
        val anim = androidx.compose.animation.core.TargetBasedAnimation(spec, Float.VectorConverter, from, target, androidx.compose.animation.core.AnimationVector1D(velocity))
        val hz = view?.display?.refreshRate?.takeIf { it > 1f } ?: 60f
        val cap = (1e9 / hz).toLong()
        var play = 0L
        var last = -1L
        var frame = 0
        while (true) {
            val done = androidx.compose.runtime.withFrameNanos { now ->
                val dt = if (last < 0) 0L else ((now - last) / scale).toLong()
                last = now
                play += if (frame < EARLY) minOf(dt, cap) else dt
                frame++
                block(anim.getValueFromNanos(play))
                anim.isFinishedFromNanos(play)
            }
            if (done) return
        }
    }
}

val LocalPageStack = staticCompositionLocalOf<PageStack?> { null }

/**
 * True while nothing is stacked above this page (smooth-android): no page sliding in or out over it and no swipe in progress. Work that
 * rebuilds a screen (re-reading and re-sorting the chat list, a server layout) waits for it instead of landing in the frames of a
 * swipe-back. `null` outside a page stack: treated as settled.
 */
val LocalPageSettled = staticCompositionLocalOf<androidx.compose.runtime.State<Boolean>?> { null }

/**
 * True inside a page the stack hosts: the stack owns Back there (with the predictive animation),
 * so a page's own catch-all `BackHandler(onBack = onClose)` steps aside —
 * `BackHandler(enabled = !LocalInPushPage.current)`. Handlers for a page's inner states (an open
 * sub-pane, a selection) stay enabled and win, as they are registered after the stack's.
 */
val LocalInPushPage = staticCompositionLocalOf { false }

@Composable
fun rememberPageStack(): PageStack = remember { PageStack() }

/** Draws [root] and every pushed page over it. Provide [stack] as [LocalPageStack] around both. */
@Composable
fun PageStackHost(stack: PageStack, modifier: Modifier = Modifier, root: @Composable () -> Unit) {
    stack.scope = rememberCoroutineScope()
    stack.reduce = LocalReduceMotion.current
    stack.view = LocalView.current
    stack.focus = LocalFocusManager.current
    // gestures #159 (hammered: 5 rapid backs on 3 pages): while ANY page is still in the stack — the last one may be sliding out —
    // a Back that no page took is absorbed here instead of falling through to the activity and closing the app mid-animation.
    // Registered first, so every page's own callback and every in-app BackHandler composed later wins over it; once the last page
    // has finished leaving it switches off and Back at the root behaves normally again.
    StackBackGuard(stack)
    // scrollTracePointers: silent unless `setprop log.tag.CLSCROLL DEBUG` — logs every touch (consumed or not) for scripts/dev/scroll-fling-test.sh.
    TrackForeground()
    Box(modifier.fillMaxSize().scrollTracePointers()) {
        PageFrame(stack, null, root)
        for (layer in stack.layers) key(layer.id) {
            PageFrame(stack, layer) {
                val locals = layer.locals
                // The carried-over locals come from where the page was DECLARED — often inside another
                // page, whose LocalPageVisible goes false as soon as this page covers it. Re-provide THIS
                // page's own visibility, or ambient motion on a nested page (a Settings pane) never runs.
                val visible = LocalPageVisible.current
                val settled = LocalPageSettled.current
                if (locals != null) CompositionLocalProvider(locals) {
                    CompositionLocalProvider(LocalInPushPage provides true, LocalPageVisible provides visible, LocalPageSettled provides settled) { layer.content() }
                }
            }
        }
    }
}

@Composable
private fun PageFrame(stack: PageStack, layer: PageLayer?, content: @Composable () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("PageFrame")
    val shadow = with(LocalDensity.current) { 18.dp.toPx() }
    val coords = remember { CoordsRef() }
    // The direction lock of this page (design/AxisGate.kt): sideways swipes beat the lists under them.
    val gate = remember { AxisGate() }
    // Swipe-back takes a rightwards sideways drag while this is the top, settled page that allows it.
    if (layer != null) gate.RegisterTaker { dir -> dir > 0 && layer.swipeBack && stack.top === layer && layer.target >= 1f }
    // A LEAVING page (popped by Back / a button; not a finger-driven swipe) drops its full-screen
    // gesture area at once (usability U2). That area sits outside the moving layer, so it used to
    // keep covering the whole screen for the ~360 ms of the pop: a tap on the page underneath —
    // the next chat, the tab you are going to — was swallowed until the slide finished. Now only
    // the sliding page's own content (where it still is) takes touches; everything it has
    // uncovered goes to the page below. Motion never blocks input meant for where the user is
    // going. (While a page slides IN, the area stays: the page below must not take a second tap.)
    val warm = layer?.warm == true
    val leaving = layer?.leaving == true
    val gesture = if (layer == null || leaving || warm) Modifier else Modifier
        .onPlaced { coords.c = it }
        .pointerInput(layer) { detectSwipeBack(stack, layer, gate) { coords.c } }
    val inner = remember { CoordsRef() }
    Box(
        Modifier.fillMaxSize()
            // Gestures sit OUTSIDE the moving layer, so the finger is measured in screen space.
            // gestures #159: a LEAVING page has no full-screen gate either. The gate's pointer input sits outside the moving layer,
            // so it kept the whole screen (and every finger that went down on it) for the length of the exit animation: the page
            // below could not take the second back swipe until the slide was over.
            .then(if (warm || leaving) Modifier else Modifier.axisGate(gate))
            .then(gesture)
            .then(if (warm) Modifier.clearAndSetSemantics { }.focusProperties { onEnter = { cancelFocusChange() } }.focusGroup() else Modifier)
            .graphicsLayer {
                if (layer?.warm == true) { alpha = 0f; translationX = size.width; return@graphicsLayer }
                val w = size.width
                val next = stack.above(layer)
                val cover = next?.progress ?: 0f
                val parallax = if (stack.reduce || next?.fade == true) 0f else -ClPageMotion.PARALLAX * w * cover
                if (layer == null) translationX = parallax
                else if (layer.fade && !layer.tracking) { alpha = layer.progress; translationX = parallax }
                else translationX = (1f - layer.progress) * w + parallax
                // Fully covered and settled: not drawn at all.
                if (next != null && cover >= 1f && !next.tracking) alpha = 0f
            }
            .drawWithContent {
                drawContent()
                val next = stack.above(layer)
                val dim = next?.progress ?: 0f
                if (dim > 0f) drawRect(Color.Black, alpha = ClPageMotion.DIM * dim)
                // The sliding page's soft left edge.
                if (layer != null && !(layer.fade && !layer.tracking) && layer.progress < 1f) drawRect(
                    Brush.horizontalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = 0.32f)), startX = -shadow, endX = 0f),
                    topLeft = Offset(-shadow, 0f), size = Size(shadow, size.height),
                )
            }
            // …while the part of the leaving page still on screen takes nothing: this sits INSIDE
            // the moving layer, so it covers only where the page still is, and a stray tap on it
            // (a message row would toggle Save) is swallowed instead of acting on a closing page.
            // gestures #159: except a rightward swipe, which is the NEXT back swipe: it drives the page below (the new top).
            .then(if (leaving) Modifier.onPlaced { inner.c = it }.pointerInput(Unit) { leavingArea(stack, layer!!) { inner.c } } else Modifier),
    ) {
        if (layer != null) PageBack(stack, layer)
        // Ambient motion (design/Ambient.kt) stops under a page that fully covers this one: a covered
        // page stays composed, but must not keep the window redrawing.
        val visible = remember(stack, layer) { derivedStateOf { val next = stack.above(layer); !(next != null && next.progress >= 1f && !next.tracking) } }
        // smooth-android: no page at all above this one (none sliding in or out, none held by a finger, warm ones aside). Refreshes that
        // re-read and re-lay a whole screen wait for this, so they land after a swipe-back / pop, never in its frames.
        val settled = remember(stack, layer) { derivedStateOf { val i = if (layer == null) -1 else stack.layers.indexOf(layer); stack.layers.drop(i + 1).none { !it.warm } } }
        CompositionLocalProvider(LocalPageVisible provides visible, LocalPageSettled provides settled, LocalAxisGate provides gate) { content() }
    }
}

/** System Back for the top page — on Android 14+ the predictive gesture drives the slide. */
@Composable
private fun PageBack(stack: PageStack, layer: PageLayer) {
    val top = stack.top === layer
    val dispatcher = androidx.activity.compose.LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher ?: return
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    // gestures #159: a plain OnBackPressedCallback, not PredictiveBackHandler. PredictiveBackHandler finishes a back in a coroutine
    // that resumes a frame later, and a NEW back gesture that starts before it resumed cancels it: on a slow frame the first page
    // sprang back in and two back swipes 50-100 ms apart popped one page (measured). These callbacks run synchronously.
    // Which callback is enabled also follows the stack only after the next recomposition, so a back that still reaches a page
    // that is already leaving drives the page now on top; with no page left on top it is absorbed (it must not leave the app
    // in the middle of the exit animation).
    val callback = remember(stack, layer) { PageBackCallback(stack, layer) }
    SideEffect { callback.isEnabled = top && layer.swipeBack }
    DisposableEffect(dispatcher, owner, callback) {
        dispatcher.addCallback(owner, callback)
        onDispose { callback.remove() }
    }
}

@Composable
private fun StackBackGuard(stack: PageStack) {
    val dispatcher = androidx.activity.compose.LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher ?: return
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    val guard = remember(stack) {
        object : androidx.activity.OnBackPressedCallback(false) {
            override fun handleOnBackPressed() {
                if (GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "guard back top=${stack.top != null} layers=${stack.layers.size}")
                stack.top?.takeIf { it.swipeBack }?.let { stack.commitBack(it, 0f, gesture = false) }
            }
        }
    }
    // Read in composition (not inside the SideEffect), so this composable recomposes when the stack changes.
    val on = stack.layers.any { !it.warm }
    SideEffect {
        if (GestLog.on && on != guard.isEnabled) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "guard enabled=$on")
        guard.isEnabled = on
    }
    DisposableEffect(dispatcher, owner, guard) {
        dispatcher.addCallback(owner, guard)
        onDispose { guard.remove() }
    }
}

private class PageBackCallback(private val stack: PageStack, private val layer: PageLayer) : androidx.activity.OnBackPressedCallback(false) {
    private var target: PageLayer? = null
    private var moved = false
    private fun pick(): PageLayer? = (if (stack.top === layer) layer else stack.top)?.takeIf { it.swipeBack }
    override fun handleOnBackStarted(backEvent: androidx.activity.BackEventCompat) { target = pick(); moved = false }
    override fun handleOnBackProgressed(backEvent: androidx.activity.BackEventCompat) {
        val t = target ?: return
        if (!moved) { t.job?.cancel(); t.tracking = true; moved = true }
        t.progress = 1f - backEvent.progress
    }
    override fun handleOnBackPressed() {
        if (GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "page back layer=${layer.id} top=${stack.top?.id} leaving=${layer.leaving}")
        val t = target ?: pick()
        val gesture = moved
        target = null; moved = false
        if (t == null) return
        t.tracking = false
        stack.commitBack(t, 0f, gesture = gesture)
    }
    override fun handleOnBackCancelled() {
        val t = target
        val was = moved
        target = null; moved = false
        if (t != null && was) { t.tracking = false; stack.settle(t, 1f, gesture = true) }
    }
}

/**
 * Waits for a one-finger drag that is horizontal in direction [dir] (+1 right, -1 left) and not taken by a child. The axis is
 * decided ONCE, past the touch slop, by [AxisRule] (design/AxisLock.kt) from the whole movement since the finger went down,
 * not by whichever scroller crosses its slop first: a vertical list used to claim every swipe with a little downward drift.
 * A pointer already consumed means a child has it (a carousel, slider, row drag, text selection: it wins), EXCEPT when the
 * [gate] consumed it itself to keep a vertical list off it ([AxisGate.preempted]): that gesture is ours. Gives up on a vertical start, the
 * other direction, a second finger, or a long press. Returns the claiming change, consumed.
 */
private suspend fun AwaitPointerEventScope.awaitHorizontalClaim(downId: androidx.compose.ui.input.pointer.PointerId, downTime: Long, dir: Int, gate: AxisGate?): PointerInputChange? {
    val slop = viewConfiguration.touchSlop
    val longPress = viewConfiguration.longPressTimeoutMillis
    val tracker = AxisTracker(slop)
    while (true) {
        val ev = awaitPointerEvent()
        if (ev.changes.count { it.pressed } > 1) return null
        val ch = ev.changes.firstOrNull { it.id == downId } ?: return null
        if (!ch.pressed) return null
        val d = ch.positionChangeIgnoreConsumed()
        if (GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "claim dir=$dir d=${d.x},${d.y} tot=${tracker.dx},${tracker.dy} consumed=${ch.isConsumed} pre=${gate?.preempted} t=${ch.uptimeMillis - downTime}")
        when (tracker.add(d.x, d.y)) {
            DragAxis.Undecided -> { if (ch.uptimeMillis - downTime > longPress) return null; continue }
            DragAxis.Horizontal -> {}
            else -> return null
        }
        if (tracker.dx * dir <= 0) return null
        // A pointer already consumed means a child has it (carousel, slider, row drag, selection): theirs. Unless the gate itself
        // consumed it on the Initial pass to keep a vertical list from claiming it (AxisGate.preempted): then it is ours.
        if (!ch.isConsumed || gate?.preempted == true) { ch.consume(); return ch }
        return null
    }
}

/**
 * The part of a LEAVING page that is still on screen (gestures #159). Every event is consumed on the Initial pass, so the closing
 * page's own content never acts on a stray tap; a one-finger rightward sideways drag is the user's next back swipe and drives
 * the page below ([PageStack.top]) exactly as a swipe on that page would. Positions are read in ROOT coordinates: this node
 * slides with the leaving page, so its local positions move under a finger that stands still.
 */
private suspend fun androidx.compose.ui.input.pointer.PointerInputScope.leavingArea(stack: PageStack, holder: PageLayer, coords: () -> LayoutCoordinates?) {
    val pass = androidx.compose.ui.input.pointer.PointerEventPass.Initial
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false, pass = pass)
        down.consume()
        // Keep this (leaving) layer composed until the finger lifts: its slide may end mid-gesture, and dropping the layer
        // would cancel the gesture it is driving on the page below.
        holder.holds++
        try { leavingGesture(stack, down, pass, coords) } finally { holder.holds-- }
    }
}

private suspend fun AwaitPointerEventScope.leavingGesture(
    stack: PageStack, down: PointerInputChange, pass: androidx.compose.ui.input.pointer.PointerEventPass, coords: () -> LayoutCoordinates?,
) {
    val tracker = AxisTracker(viewConfiguration.touchSlop)
    var last = coords().root(down.position)
    var claim: PointerInputChange? = null
    while (claim == null) {
        val ev = awaitPointerEvent(pass)
        ev.changes.forEach { it.consume() }
        if (ev.changes.count { it.pressed } > 1) return swallowRest(pass)
        val ch = ev.changes.firstOrNull { it.id == down.id } ?: return
        if (!ch.pressed) return
        val at = coords().root(ch.position)
        val axis = tracker.add(at.x - last.x, at.y - last.y)
        last = at
        when (axis) {
            DragAxis.Undecided -> continue
            DragAxis.Horizontal -> if (tracker.dx > 0) claim = ch else return swallowRest(pass)
            else -> return swallowRest(pass)
        }
    }
    val target = stack.top
    if (target == null || !target.swipeBack || target.target < 1f) return swallowRest(pass)
    dragBack(stack, target, down.id, claim!!, pass) { coords().root(it.position).x }
}

/** Keeps consuming until every finger is up (the rest of a gesture that is nobody's). */
private suspend fun AwaitPointerEventScope.swallowRest(pass: androidx.compose.ui.input.pointer.PointerEventPass) {
    while (true) {
        val ev = awaitPointerEvent(pass)
        ev.changes.forEach { it.consume() }
        if (ev.changes.none { it.pressed }) return
    }
}

private class CoordsRef { var c: LayoutCoordinates? = null }

/** Debug trace for the page gestures: `adb shell setprop log.tag.CLGEST DEBUG`, relaunch, `logcat -s CLGEST`. Silent otherwise. */
internal object GestLog { val on: Boolean = chat.cipherline.nativeapp.core.ClLog.isLoggable("CLGEST", chat.cipherline.nativeapp.core.ClLog.DEBUG) }

private fun LayoutCoordinates?.root(p: Offset): Offset = this?.takeIf { it.isAttached }?.localToRoot(p) ?: p

private suspend fun androidx.compose.ui.input.pointer.PointerInputScope.detectSwipeBack(stack: PageStack, layer: PageLayer, gate: AxisGate?, coords: () -> LayoutCoordinates?) {
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false)
        if (!layer.swipeBack || stack.top !== layer || layer.target < 1f) return@awaitEachGesture
        val claim = awaitHorizontalClaim(down.id, down.uptimeMillis, +1, gate) ?: return@awaitEachGesture
        dragBack(stack, layer, down.id, claim, androidx.compose.ui.input.pointer.PointerEventPass.Main) { coords().root(it.position).x }
    }
}

/** Drives [layer]'s swipe-back from [claim] until the finger lifts, then commits or springs back ([SwipeCommit]). [x] = screen x. */
private suspend fun AwaitPointerEventScope.dragBack(
    stack: PageStack, layer: PageLayer, downId: androidx.compose.ui.input.pointer.PointerId, claim: PointerInputChange,
    pass: androidx.compose.ui.input.pointer.PointerEventPass, x: (PointerInputChange) -> Float,
) {
    val w = size.width.toFloat().coerceAtLeast(1f)
    val startX = x(claim)
    val startP = layer.progress
    layer.tracking = true
    layer.job?.cancel()
    val vt = VelocityTracker()
    vt.addPosition(claim.uptimeMillis, Offset(startX, 0f))
    var lifted = false
    try {
        while (true) {
            val ev = awaitPointerEvent(pass)
            val ch = ev.changes.firstOrNull { it.id == downId }
            if (ch == null || !ch.pressed) {
                // The lift's own position counts (a fast fling may have no move events in between).
                ch?.let { val lx = x(it); vt.addPosition(it.uptimeMillis, Offset(lx, 0f)); layer.progress = (startP - (lx - startX) / w).coerceIn(0f, 1f) }
                ev.changes.forEach { it.consume() }
                break
            }
            val cx = x(ch)
            vt.addPosition(ch.uptimeMillis, Offset(cx, 0f))
            layer.progress = (startP - (cx - startX) / w).coerceIn(0f, 1f)
            ev.changes.forEach { it.consume() }
        }
        lifted = true
    } finally {
        // The gesture was torn down under the finger (its node left the composition): never leave a page half-dragged.
        if (!lifted) { layer.tracking = false; stack.settle(layer, 1f, gesture = true) }
    }
    val vx = runCatching { vt.calculateVelocity().x }.getOrDefault(0f)
    layer.tracking = false
    val commit = SwipeCommit.commits(travel = (1f - layer.progress) - (1f - startP), shown = 1f - layer.progress, velocityDps = vx / density, widthDp = w / density)
    if (GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "back release p=${layer.progress} startP=$startP vx=${vx / density}dp/s commit=$commit")
    if (commit) stack.commitBack(layer, -vx / w, gesture = true)
    else stack.settle(layer, 1f, -vx / w, gesture = true)
}

/**
 * A page that opens with a swipe from the right (the chat → its info page): the page follows the
 * finger in from the right edge and commits or springs back like a swipe-back in reverse.
 */
@Stable
class PageOpener internal constructor() {
    internal var active by mutableStateOf(false)
    /** Ask for the page to be pre-composed off-screen (set by the owner once it is idle; clear it to drop the warm page). */
    var warm by mutableStateOf(false)
    internal var layer: PageLayer? = null
    internal var stack: PageStack? = null
    internal var onOpen: () -> Unit = {}
}

@Composable
fun rememberPageOpener(onOpen: () -> Unit): PageOpener {
    val o = remember { PageOpener() }
    val latest = rememberUpdatedState(onOpen)
    SideEffect { o.onOpen = { latest.value() } }
    return o
}

/** Right-to-left anywhere on this element drags [opener]'s page in. */
fun Modifier.swipeToOpen(opener: PageOpener, enabled: Boolean = true): Modifier = if (!enabled) this else composed {
    val ref = remember { CoordsRef() }
    val gate = LocalAxisGate.current
    // Swipe-to-open takes a leftwards sideways drag while its page is not already shown.
    gate?.RegisterTaker { dir -> dir < 0 && opener.layer?.let { !it.shown } == true && opener.stack != null }
    onPlaced { ref.c = it }.pointerInput(opener, gate) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            if (GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "open down layer=${opener.layer != null} stack=${opener.stack != null} shown=${opener.layer?.shown}")
            val layer = opener.layer ?: return@awaitEachGesture
            val stack = opener.stack ?: return@awaitEachGesture
            if (layer.shown) return@awaitEachGesture
            val claim = awaitHorizontalClaim(down.id, down.uptimeMillis, -1, gate) ?: return@awaitEachGesture
            val w = size.width.toFloat().coerceAtLeast(1f)
            val startX = ref.c.root(claim.position).x
            // gestures #159: the page may still be sliding away from a close a moment ago: catch it where it is instead of
            // snapping it off-screen (tracking first, so the close's clean-up cannot drop the layer under the finger).
            val startP = if (stack.layers.any { it === layer } && !layer.warm) layer.progress else 0f
            layer.tracking = true
            layer.job?.cancel()
            layer.fade = false
            layer.warm = false
            layer.progress = startP
            opener.active = true
            val vt = VelocityTracker()
            vt.addPosition(claim.uptimeMillis, Offset(startX, 0f))
            while (true) {
                val ev = awaitPointerEvent()
                val ch = ev.changes.firstOrNull { it.id == down.id }
                if (ch == null || !ch.pressed) {
                    ch?.let { val x = ref.c.root(it.position).x; vt.addPosition(it.uptimeMillis, Offset(x, 0f)); layer.progress = (startP + (startX - x) / w).coerceIn(0f, 1f) }
                    break
                }
                // The thread under the finger moves with the parallax: measure in screen space.
                val x = ref.c.root(ch.position).x
                vt.addPosition(ch.uptimeMillis, Offset(x, 0f))
                layer.progress = (startP + (startX - x) / w).coerceIn(0f, 1f)
                ch.consume()
            }
            val vx = runCatching { vt.calculateVelocity().x }.getOrDefault(0f)
            layer.tracking = false
            val commit = SwipeCommit.commits(travel = layer.progress - startP, shown = layer.progress, velocityDps = -vx / density, widthDp = w / density)
            if (GestLog.on) chat.cipherline.nativeapp.core.ClLog.d("CLGEST", "open release p=${layer.progress} startP=$startP vx=${vx / density}dp/s commit=$commit")
            if (commit) {
                stack.haptic()
                stack.focus?.clearFocus(force = true)
                stack.settle(layer, 1f, -vx / w, gesture = true)
                opener.onOpen()
            } else stack.settle(layer, 0f, -vx / w, gesture = true)
            opener.active = false
        }
    }
}

private class Retained<T>(v: T?) { var value by mutableStateOf(v) }

/**
 * Pushes [content] as a page while [value] is non-null; it keeps showing the last value while it
 * slides away. [onBack] is what Back and a committed swipe-back call (it should clear [value]).
 * Without a [LocalPageStack] (galleries, tests) the page is drawn in place.
 */
@Composable
fun <T : Any> PushPage(
    value: T?,
    onBack: () -> Unit,
    opener: PageOpener? = null,
    swipeBack: Boolean = true,
    placeholder: T? = null,
    content: @Composable (T) -> Unit,
) {
    val stack = LocalPageStack.current
    if (stack == null) { value?.let { content(it) }; return }
    val layer = remember { PageLayer() }
    val retained = remember { Retained(value ?: placeholder) }
    if (value != null && retained.value != value) retained.value = value
    val shown = value != null || opener?.active == true
    val latest = rememberUpdatedState(content)
    val back = rememberUpdatedState(onBack)
    val locals = currentCompositionLocalContext
    SideEffect {
        layer.shown = shown
        if (shown) layer.warm = false
        layer.onBack = { back.value() }
        layer.swipeBack = swipeBack
        if (layer.locals != locals) layer.locals = locals
    }
    if (opener != null) { opener.layer = layer; opener.stack = stack }
    val warming = opener?.warm == true && !shown
    LaunchedEffect(shown, warming) {
        if (!shown && warming) {
            if (stack.layers.none { it === layer }) {
                layer.locals = locals
                layer.content = { retained.value?.let { latest.value(it) } }
                layer.progress = 0f; layer.target = 0f
                layer.warm = true
                stack.layers.add(layer)
            } else {
                // Still sliding away from a close: let it finish, then wait warm again.
                if (!layer.tracking && layer.target != 0f) stack.settle(layer, 0f)
                layer.job?.join()
                androidx.compose.runtime.snapshotFlow { layer.holds }.first { it == 0 }
                if (!layer.shown && !layer.tracking) layer.warm = true
            }
            return@LaunchedEffect
        }
        if (shown) {
            var fresh = false
            if (stack.layers.none { it === layer }) {
                layer.locals = locals
                layer.content = { retained.value?.let { latest.value(it) } }
                if (!layer.tracking) layer.progress = 0f
                stack.layers.add(layer)
                fresh = !layer.tracking
            }
            if (!layer.tracking && layer.target != 1f) stack.settle(layer, 1f, freshPush = fresh)
        } else if (stack.layers.any { it === layer }) {
            if (!layer.tracking && layer.target != 0f) stack.settle(layer, 0f)
            layer.job?.join()
            // A finger that went down on it while it was leaving drives the page below: keep it until that finger lifts.
            androidx.compose.runtime.snapshotFlow { layer.holds }.first { it == 0 }
            // Not while a finger has caught it again (a swipe-to-open during the exit, gestures #159).
            if (!layer.shown && !layer.tracking) stack.layers.remove(layer)
        }
    }
    DisposableEffect(Unit) { onDispose { layer.job?.cancel(); layer.target = 0f; stack.layers.remove(layer) } }
}

/** [PushPage] for a plain open / closed page. */
@Composable
fun PushPage(visible: Boolean, onBack: () -> Unit, opener: PageOpener? = null, swipeBack: Boolean = true, content: @Composable () -> Unit) =
    PushPage(if (visible) Unit else null, onBack, opener, swipeBack, placeholder = Unit) { content() }

/**
 * [PushPage] whose open state is READ here, in this small scope (smooth-android): pass the state as a lambda (`{ showSettings }`).
 * A screen that holds several page flags next to a long list (the server column) recomposed the whole list, every visible row, on
 * the frame a page was pushed and again when it was popped; now only this call does.
 */
@Composable
fun <T : Any> PushPageOf(value: () -> T?, onBack: () -> Unit, swipeBack: () -> Boolean = { true }, content: @Composable (T) -> Unit) =
    PushPage(value(), onBack, swipeBack = swipeBack(), content = content)

/** [PushPageOf] for a plain open / closed flag (with an optional swipe-to-open [opener]). */
@Composable
fun PushPageIf(visible: () -> Boolean, onBack: () -> Unit, opener: PageOpener? = null, swipeBack: () -> Boolean = { true }, content: @Composable () -> Unit) =
    PushPage(visible(), onBack, opener, swipeBack = swipeBack(), content = content)
