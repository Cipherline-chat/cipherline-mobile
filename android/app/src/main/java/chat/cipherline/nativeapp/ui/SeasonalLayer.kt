package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.ui.draw.drawBehind
import chat.cipherline.nativeapp.design.Cl
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.AmbientGate
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.util.Calendar
import kotlin.math.sin

/**
 * SOC-097 — desktop's SeasonalLayer: marine snow (the slow fall of detritus in the deep sea) from 1 Dec to 6 Jan, local time.
 * `utils/seasonal.ts` windows + flake tables ported verbatim. Nothing at all outside the window, under Reduce Motion,
 * with the app in the background, or with the Appearance switch off. Ticks at 10 fps (decorative, battery).
 */
object Seasonal {
    /** Appearance > "Marine snow" (default on, like desktop). */
    var enabled by mutableStateOf(true)
    var inWindow by mutableStateOf(false)
    var running by mutableStateOf(false)
    /** Below the Full tier (core/PerfTier.kt): the flakes are ONE still frame (at [STILL_MS]) instead of falling. */
    var stilled by mutableStateOf(false)
    const val STILL_MS = 40_000L
    var now by mutableLongStateOf(0L)
    const val KEY = "appearance.seasonal_effects"

    /** Desktop `inWindow` for the single marine-snow window 12/01 -> 01/06 (wraps the year end). */
    fun active(month: Int, day: Int): Boolean { val at = month * 100 + day; return at >= 1201 || at <= 106 }
    fun activeNow(): Boolean = Calendar.getInstance().let { active(it.get(Calendar.MONTH) + 1, it.get(Calendar.DAY_OF_MONTH)) }

    fun flakeCount(widthDp: Int) = minOf(maxOf(10, Math.round(widthDp / 96f)), 22)

    val SIZES = intArrayOf(2, 3, 2, 4, 2, 3, 5, 2, 3, 2, 4, 3, 2, 3, 2, 4)
    val DURS = intArrayOf(26, 34, 29, 41, 24, 37, 31, 45, 27, 39, 33, 23, 36, 30, 43, 28)
    val DELAYS = intArrayOf(0, -12, -25, -7, -33, -18, -3, -28, -9, -21, -15, -37, -5, -30, -11, -23)
    val DRIFTS = intArrayOf(18, -14, 26, -22, 12, -28, 20, 30, -16, 24, -25, 15, 28, -12, 22, -20)
    val OPACITY = floatArrayOf(0.5f, 0.32f, 0.62f, 0.28f, 0.45f, 0.55f, 0.3f, 0.48f, 0.38f, 0.6f, 0.34f, 0.52f, 0.42f, 0.29f, 0.58f, 0.36f)
}

/** Starts the 10 fps clock and loads the switch; renders nothing itself (the flakes are drawn by [abyssSnow] behind page content). */
@Composable
internal fun SeasonalLayer() {
    var active by remember { mutableStateOf(Seasonal.activeNow()) }
    LaunchedEffect(Unit) {
        Seasonal.enabled = withContext(Dispatchers.IO) { runCatching { Core.engine.setting(Seasonal.KEY) }.getOrNull() } != "false"
        while (true) { delay(60 * 60 * 1000L); active = Seasonal.activeNow(); Seasonal.inWindow = active }   // date rollover for a long-running session
    }
    LaunchedEffect(Unit) { Seasonal.inWindow = Seasonal.activeNow() }
    val reduce = LocalReduceMotion.current
    val loops = chat.cipherline.nativeapp.core.PerfTierMonitor.tier.decorativeLoops
    LaunchedEffect(active, Seasonal.enabled, reduce, AmbientGate.foreground, chat.cipherline.nativeapp.design.A11y.prefs.effects, loops) {
        val wanted = active && Seasonal.enabled && chat.cipherline.nativeapp.design.A11y.prefs.effects && !reduce && AmbientGate.foreground
        Seasonal.running = wanted && loops
        Seasonal.stilled = wanted && !loops
        if (Seasonal.stilled) Seasonal.now = Seasonal.STILL_MS
        while (Seasonal.running) { Seasonal.now = System.currentTimeMillis(); delay(100) }
    }
}

/**
 * The app background (abyss) with the marine snow drawn right on it, BEHIND everything the page puts on top (desktop's
 * `.season-layer` sits behind cards). Pages that sit on this modifier show flakes between their rows and cards.
 */
fun Modifier.abyssSnow(): Modifier = this.background(Cl.Colors.abyss).drawBehind { drawMarineSnow() }

/** The flakes alone, for a page that paints its own background (Settings' water column, design/SettingsSea.kt). */
fun androidx.compose.ui.graphics.drawscope.DrawScope.drawMarineSnow() {
    if (!Seasonal.running && !Seasonal.stilled) return
    val t = Seasonal.now / 1000f
    val n = Seasonal.flakeCount((size.width / density).toInt())
    for (i in 0 until n) {
        val k = i % 16
        val dur = Seasonal.DURS[k].toFloat()
        val phase = (((t + Seasonal.DELAYS[k]) % dur) + dur) % dur / dur
        val x = size.width * (0.03f + (i.toFloat() / n) * 0.92f + (if (i % 3 == 1) 0.03f else if (i % 3 == 2) -0.03f else 0f)) + sin(phase * 6.2832f) * Seasonal.DRIFTS[k] * density * 0.5f
        val y = -10f + phase * (size.height + 20f)
        val fade = minOf(1f, minOf(phase, 1f - phase) * 8f)
        drawCircle(Color.White.copy(alpha = Seasonal.OPACITY[k] * 0.6f * fade), Seasonal.SIZES[k] * density, Offset(x, y))
    }
}
