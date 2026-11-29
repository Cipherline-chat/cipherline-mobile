package chat.cipherline.nativeapp.ui

import kotlin.math.ceil

/**
 * The SAFE theme preview's state machine (owner 2026-11-26: "When previewing themes … have the little pop-out that says
 * you're previewing and [a way to] not take the theme — [with a] timer — so in case the theme makes text or buttons
 * unfindable you can still use that").
 *
 * A theme picked on the Theme screen (or Preview on a theme card / import / a custom tile) is only PREVIEWED: it is on
 * screen, nothing is stored, and a countdown runs. The preview ends in exactly one of five ways:
 *   - [keep]    the user presses Keep: the host makes it the device's theme;
 *   - [tick]    the countdown ran out: back to the previous theme;
 *   - [revert]  the user presses Revert: back to the previous theme;
 *   - [leave]   the user left the Theme screen: back to the previous theme;
 *   - [back]    Android back (button or gesture) while previewing: back to the previous theme.
 * Starting another preview while one runs REPLACES it and restarts the countdown from the full [durationMs]; the theme
 * to go back to stays the device's real one (the host never stores a preview, so "previous" is always the real theme).
 *
 * Pure: no Compose, no core, no clock (time is passed in, monotonic ms). Unit-tested in `ThemePreviewSessionTest`;
 * twin of iOS `ThemePreviewSession.swift`.
 */
class ThemePreviewSession<T>(val durationMs: Long = DEFAULT_MS) {
    enum class End { Kept, Timeout, Reverted, Left, Back }

    data class Running<T>(val target: T, val startedMs: Long, val deadlineMs: Long, val seq: Int)

    /** How a preview ended. Only [End.Kept] keeps [target]; every other end goes back to the previous theme. */
    data class Ended<T>(val target: T, val how: End) {
        val keeps: Boolean get() = how == End.Kept
    }

    var running: Running<T>? = null
        private set
    private var seq = 0

    val isRunning: Boolean get() = running != null

    /** Preview [target] (or switch to it while one runs): the countdown (re)starts from the full duration. */
    fun start(target: T, nowMs: Long): Running<T> {
        val r = Running(target, nowMs, nowMs + durationMs, ++seq)
        running = r
        return r
    }

    fun keep(): Ended<T>? = end(End.Kept)
    fun revert(): Ended<T>? = end(End.Reverted)
    fun leave(): Ended<T>? = end(End.Left)
    fun back(): Ended<T>? = end(End.Back)

    /** The clock moved: at or past the deadline the preview ends by itself ([End.Timeout]); before it, nothing. */
    fun tick(nowMs: Long): Ended<T>? {
        val r = running ?: return null
        return if (nowMs >= r.deadlineMs) end(End.Timeout) else null
    }

    /** A real choice made elsewhere (picker Save and use, a restore) ended the preview: forget it, nothing to undo. */
    fun clear() { running = null }

    /** Whole seconds left, rounded UP (15 … 1), 0 when nothing runs or the deadline passed. */
    fun secondsLeft(nowMs: Long): Int {
        val r = running ?: return 0
        val left = r.deadlineMs - nowMs
        if (left <= 0) return 0
        return ceil(left / 1000.0).toInt().coerceAtMost(ceil(durationMs / 1000.0).toInt())
    }

    private fun end(how: End): Ended<T>? {
        val r = running ?: return null
        running = null
        return Ended(r.target, how)
    }

    companion object {
        const val DEFAULT_MS = 15_000L

        /** The bar's visible countdown line. */
        fun countdownText(secondsLeft: Int): String = "Going back in $secondsLeft s"

        /**
         * What a screen reader hears (a polite live region): once when the preview starts, then at 10 and at 5 seconds left —
         * never every second, which would drown everything else out.
         */
        fun announcement(name: String, secondsLeft: Int, durationMs: Long = DEFAULT_MS): String {
            val total = ceil(durationMs / 1000.0).toInt()
            return when {
                secondsLeft > 10 -> "Previewing theme $name. It goes back to your previous theme in $total seconds unless you press Keep."
                secondsLeft > 5 -> "10 seconds left to keep the theme $name."
                secondsLeft > 0 -> "5 seconds left to keep the theme $name."
                else -> ""
            }
        }
    }
}
