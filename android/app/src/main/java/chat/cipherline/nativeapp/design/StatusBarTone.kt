package chat.cipherline.nativeapp.design

import android.graphics.Bitmap
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

// ── Status-bar icon tone (ui-3 #9, owner 2026-11-17) ─────────────────────────────────────────
//
// No scrim under the status bar any more: instead the system's clock / icons take the colour that
// reads on whatever is actually behind them — light icons over dark content, dark icons over light
// content (a white server banner gets a black clock). The app is dark-only, so a plain screen keeps
// light icons (the theme surface, `Cl.Colors.abyss`, is dark); a screen whose TOP is an image asks
// for dark icons while it is visible ([Request]), with the decision made from the luminance of the
// image's own top strip ([topStripLuminance], cached per image). A screen covered by a pushed page
// (LocalPageVisible false) or a neighbour pager page drops its request.

object StatusBarTone {
    private val darkRequests = mutableStateMapOf<Long, Boolean>()
    /** Light-theme sweep: a dark island page (the profile) asks for LIGHT icons over a light theme's default dark ones. */
    private val lightRequests = mutableStateMapOf<Long, Boolean>()
    private var next = 1L

    /** True when the content under the status bar is light enough that dark icons read better. */
    fun wantsDarkIcons(lum: Float): Boolean {
        // Pick the icon colour with the higher WCAG contrast against [lum]: white = 1.05/(L+.05), black = (L+.05)/.05.
        return (lum + 0.05f) / 0.05f > 1.05f / (lum + 0.05f)
    }

    /** The default for plain screens: the theme surface. */
    val surfaceWantsDark: Boolean get() = wantsDarkIcons(Cl.Colors.abyss.luminance())

    /**
     * While this is composed and its page is on screen, ask for [dark] icons. [active] false (the region is
     * not actually under the status bar — a top banner slot or the call bar sits there) asks for nothing.
     */
    @Composable
    fun Request(dark: Boolean, active: Boolean = true) {
        val visible = LocalPageVisible.current?.value ?: true
        val id = remember { next++ }
        DisposableEffect(id, dark && visible && active) {
            if (dark && visible && active) darkRequests[id] = true else darkRequests.remove(id)
            onDispose { darkRequests.remove(id) }
        }
    }

    /** While composed and its page is on screen: LIGHT icons (a dark island page, e.g. the profile, on a light theme). A [Request]
     *  for dark icons (a light banner under the bar) still wins. */
    @Composable
    fun RequestLight(active: Boolean = true) {
        val visible = LocalPageVisible.current?.value ?: true
        val id = remember { next++ }
        DisposableEffect(id, visible && active) {
            if (visible && active) lightRequests[id] = true else lightRequests.remove(id)
            onDispose { lightRequests.remove(id) }
        }
    }

    /** Applies the tone to the activity window. [forceLight]: something dark sits under the status bar (call bar, full-screen call). */
    @Composable
    fun Apply(forceLight: Boolean) {
        val view = LocalView.current
        val dark = !forceLight && (darkRequests.isNotEmpty() || (surfaceWantsDark && lightRequests.isEmpty()))
        // App themes: the gesture / navigation bar sits on the theme's ground too (dark icons on Light).
        val navDark = !forceLight && surfaceWantsDark
        LaunchedEffect(dark, navDark) {
            val window = (view.context as? android.app.Activity)?.window ?: return@LaunchedEffect
            val c = WindowCompat.getInsetsController(window, view)
            c.isAppearanceLightStatusBars = dark
            c.isAppearanceLightNavigationBars = navDark
        }
    }

    private val lumCache = java.util.concurrent.ConcurrentHashMap<String, Float>()

    /**
     * Mean relative luminance of the strip of [img] that lands under the status bar when it is drawn
     * centre-cropped (ContentScale.Crop) into a [boxW]×[boxH] box whose top [stripH] px are under the bar.
     * Sampled on a grid, off the main thread; cached by [key] (the image id) and the geometry.
     */
    suspend fun topStripLuminance(key: String, img: ImageBitmap, boxW: Int, boxH: Int, stripH: Int): Float? {
        if (boxW <= 0 || boxH <= 0 || stripH <= 0) return null
        val k = "$key|${boxW / 8}|${boxH / 8}|${stripH / 4}"
        lumCache[k]?.let { return it }
        return withContext(Dispatchers.Default) {
            runCatching {
                var bmp = img.asAndroidBitmap()
                if (bmp.config == Bitmap.Config.HARDWARE) bmp = bmp.copy(Bitmap.Config.ARGB_8888, false)
                val iw = bmp.width.toFloat(); val ih = bmp.height.toFloat()
                val scale = maxOf(boxW / iw, boxH / ih)
                val visW = boxW / scale; val visH = stripH / scale
                val x0 = (iw - visW) / 2f; val y0 = (ih - boxH / scale) / 2f
                var sum = 0.0; var n = 0
                val cols = 32; val rows = 6
                for (r in 0 until rows) for (c in 0 until cols) {
                    val x = (x0 + (c + 0.5f) / cols * visW).toInt().coerceIn(0, bmp.width - 1)
                    val y = (y0 + (r + 0.5f) / rows * visH).toInt().coerceIn(0, bmp.height - 1)
                    val p = bmp.getPixel(x, y)
                    val a = (p ushr 24 and 0xff) / 255f
                    // A transparent pixel shows the dark surface behind the image.
                    val l = Color(p or (0xff shl 24)).luminance() * a + Cl.Colors.abyss.luminance() * (1f - a)
                    sum += l; n++
                }
                (sum / n).toFloat().also { lumCache[k] = it }
            }.getOrNull()
        }
    }
}
