package chat.cipherline.nativeapp.design

import kotlin.math.abs

/**
 * Pure, Android-free rules for the app's one-finger gestures (gestures-perf lane): which axis a drag
 * belongs to, and how many haptic ticks a page move earns. Kept free of Compose so JVM unit tests can
 * drive them with plain numbers (`AxisLockTest`).
 */
enum class DragAxis {
    /** Still inside the touch slop: nothing decided. */
    Undecided,
    /** Pages / swipe-to-open / swipe-back: no list may scroll for the rest of this gesture. */
    Horizontal,
    /** A list scroll: paging gives up for the rest of this gesture. */
    Vertical,
    /** A second finger came down (pinch / zoom): none of the page gestures applies. */
    Ignored,
}

object AxisRule {
    /**
     * A drag is horizontal while |dy| <= H_TAN * |dx|, i.e. within ~50 degrees of the horizontal. It used to be decided by
     * whichever scroller got its slop first, and a list is the CHILD, so it always won a diagonal: any swipe with a
     * little downward drift scrolled the list ("it thinks I'm scrolling down"). 1.2 is deliberately generous to
     * sideways swipes; a thumb's vertical flick stays within ~25 degrees of the vertical, far from this line.
     */
    const val H_TAN = 1.2f

    /** [dx]/[dy]: the total movement since the finger went down, in px; [slop]: the touch slop in px. */
    fun decide(dx: Float, dy: Float, slop: Float): DragAxis {
        val ax = abs(dx)
        val ay = abs(dy)
        if (ax < slop && ay < slop) return DragAxis.Undecided
        return if (ay <= H_TAN * ax) DragAxis.Horizontal else DragAxis.Vertical
    }
}

/** One gesture's axis lock: decides once, past the slop, then never changes its mind (no diagonal jitter). */
class AxisTracker(private val slop: Float) {
    var axis = DragAxis.Undecided
        private set
    var dx = 0f
        private set
    var dy = 0f
        private set

    fun add(ddx: Float, ddy: Float): DragAxis {
        dx += ddx; dy += ddy
        if (axis == DragAxis.Undecided) axis = AxisRule.decide(dx, dy, slop)
        return axis
    }

    fun ignore() { axis = DragAxis.Ignored }
}

/**
 * Haptic ticks for page changes: one tick per page boundary actually crossed, however fast. [onPosition] takes the
 * pager's fractional position (it may jump several pages between two frames in a fling, or between two collected
 * snapshots) and returns how many ticks that move earns. The page only changes once the position is [HYSTERESIS] past
 * the rounding line, so a finger wobbling on the boundary does not buzz on every wobble. A move while [muted] (the
 * pill's own tap already buzzed) earns none but is still remembered, so the next move counts from where the pager really is.
 */
class PageTicker(start: Int) {
    private var last = start
    fun onPosition(pos: Float, muted: Boolean = false): Int {
        val page = Math.round(pos)
        if (page == last || abs(pos - last) < SWITCH) return 0
        val n = abs(page - last)
        last = page
        return if (muted) 0 else n
    }

    companion object {
        /** Distance from the current page at which the next one counts (0.5 is the rounding line; 0.1 past it is the hysteresis). */
        const val SWITCH = 0.6f
    }
}

/**
 * When a released page swipe commits (swipe-back closes the page, swipe-to-open opens it), gestures #158. One rule for every
 * page and panel, in the units the platform's own pagers and drawers use:
 *  - a fling of at least [FLING_DPS] dp/s in the committing direction commits, once the finger has moved [FLING_MIN_DP] dp since
 *    the swipe was claimed (ViewPager's own "min distance for fling" idea: a twitch is not a fling);
 *  - a fling of [FLING_DPS] the OTHER way cancels, however far the page is;
 *  - otherwise (a slow drag) it commits once the page is [FRACTION] of the way.
 * It was 0.35 of the width and 650 dp/s: a short, slow, clearly sideways drag sprang back, the owner "had to swipe harder than I
 * want". Android's DrawerLayout / ViewPager / Compose pager fling threshold is 400 dp/s.
 */
object SwipeCommit {
    const val FRACTION = 0.22f
    const val FLING_DPS = 400f
    const val FLING_MIN_DP = 16f

    /**
     * [travel]: how far THIS gesture moved the page toward the committed state, as a fraction of the width; [shown]: how far the
     * page is toward the committed state now (0..1); [velocityDps]: release velocity in dp/s, positive = toward committing.
     */
    fun commits(travel: Float, shown: Float, velocityDps: Float, widthDp: Float): Boolean {
        if (velocityDps >= FLING_DPS && travel * widthDp >= FLING_MIN_DP) return true
        if (velocityDps <= -FLING_DPS) return false
        return shown >= FRACTION
    }
}

object TickPace {
    /** Gap between ticks that belong to one multi-page move: distinct buzzes, never one smeared long one. */
    const val GAP_MS = 45L
    /** At most this many ticks per move: a 10-page jump should not buzz for a second. */
    const val MAX = 4
    fun count(crossed: Int) = crossed.coerceIn(0, MAX)
}
