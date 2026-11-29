package chat.cipherline.nativeapp.design

import androidx.compose.ui.graphics.Color
import java.io.File
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** App themes (docs/specs/app-themes.md §3): the token mapping glue. The colour maths itself is the core's (cargo tests). */
class ClThemeTest {
    private val dark = ClTheme.resolve(DarkThemeFfi)

    private fun fixture(): String {
        var dir: File? = File("").absoluteFile
        while (dir != null && !File(dir, "test-vectors/app-themes-desktop.json").exists()) dir = dir.parentFile
        return File(dir!!, "test-vectors/app-themes-desktop.json").readText()
    }

    /** `"<token>":"#RRGGBB"` inside the first (Dark) built-in of the desktop fixture. */
    private fun desktopDark(token: String): Color {
        val text = fixture()
        val darkBlock = text.substring(text.indexOf("\"builtins\""), text.indexOf("\"id\":\"light\""))
        val m = Regex("\"$token\":\"#([0-9A-Fa-f]{6})\"").find(darkBlock) ?: error("no $token")
        return Color(0xFF000000 or m.groupValues[1].toLong(16))
    }

    @Test
    fun darkDefaultsAreDesktopsDarkTheme() {
        for ((tok, c) in listOf("abyss" to dark.tokens.colorsAbyss, "deep" to dark.tokens.colorsDeep, "surface" to dark.tokens.colorsSurface,
            "lume" to dark.tokens.colorsLume, "text" to dark.tokens.colorsText, "muted" to dark.tokens.colorsMuted, "faint" to dark.tokens.colorsFaint,
            "lume-text" to dark.ext.lumeText, "border-strong" to dark.ext.borderStrong, "offline-dot" to dark.ext.offlineDot)) {
            assertEquals(desktopDark(tok), c, tok)
        }
        assertEquals(false, dark.isLight)
    }

    private fun near(a: Color, b: Color, tol: Float = 0.02f) = abs(a.red - b.red) <= tol && abs(a.green - b.green) <= tol && abs(a.blue - b.blue) <= tol && abs(a.alpha - b.alpha) <= tol

    /** Dark through the theme engine looks like the generated tokens (the phone's pre-themes look), within a hair. */
    @Test
    fun darkThroughTheEngineMatchesTheGeneratedTokens() {
        val g = ClTokenColorsDark
        val t = dark.tokens
        val pairs = listOf(
            g.colorsAbyss to t.colorsAbyss, g.colorsDeep to t.colorsDeep, g.colorsLume to t.colorsLume, g.colorsLumeTint to t.colorsLumeTint,
            g.colorsFlashTint to t.colorsFlashTint, g.glowLumeSoft to t.glowLumeSoft, g.glowLumeHot to t.glowLumeHot, g.glassBar to t.glassBar,
            g.glassNavPill to t.glassNavPill, g.glassNavPillRim to t.glassNavPillRim, g.washesHover to t.washesHover, g.seaGlassLumeLabel to t.seaGlassLumeLabel,
            g.statusOnline to t.statusOnline, g.statusAway to t.statusAway, g.statusDnd to t.statusDnd, g.colorsSpeakingRing to t.colorsSpeakingRing,
        )
        for ((i, p) in pairs.withIndex()) assertTrue(near(p.first, p.second), "pair #$i: ${p.first} vs ${p.second}")
    }

    @Test
    fun readableTextIsIdentityInDarkAndDarkerInLight() {
        assertEquals(dark.tokens.colorsLume, readableText(dark.tokens.colorsLume, dark))
        assertEquals(Color.White, readableText(Color.White, dark))
        val light = ClTheme.resolve(DarkThemeFfi.copy(scheme = "light", id = "light", lumeText = 0xFF0A6B60u, bright = 0xFF1C2240u, flashText = 0xFFB42318u))
        assertEquals(Color(0xFF0A6B60), readableText(light.tokens.colorsLume, light))
        assertEquals(Color(0xFFB42318), readableText(light.tokens.colorsFlash, light))
        assertEquals(Color(0xFF1C2240), readableText(Color.White, light))
        // A colour that is not a token passes through.
        assertEquals(Color(0xFF123456), readableText(Color(0xFF123456), light))
    }

    @Test
    fun highContrastHasNoGlowAndASolidRim() {
        val hc = ClTheme.resolve(DarkThemeFfi.copy(id = "hc-dark", highContrast = true, glowSoft = 0u, glowHot = 0u, borderStrong = 0xFFD2D8E3u))
        assertEquals(0f, hc.tokens.glowLumeSoft.alpha)
        assertEquals(0f, hc.tokens.glowRailActivePill.alpha)
        assertEquals(Color(0xFFD2D8E3), hc.tokens.glassNavPillRim)
    }

    @Test
    fun theOnePaletteStateSwitchesEveryGetter() {
        val before = Cl.Colors.abyss
        val other = ClTheme.resolve(DarkThemeFfi.copy(abyss = 0xFFFFF8EEu, scheme = "light", id = "light"))
        ClTheme.show(other)
        assertEquals(Color(0xFFFFF8EE), Cl.Colors.abyss)
        assertEquals(Color(0xFFFFF8EE), Cl.Semantic.surfacePage)
        assertEquals(Color(0xFF0B0F1E), ClDark.Colors.abyss, "dark islands never follow")
        ClTheme.show(ClTheme.Dark)
        assertEquals(before, Cl.Colors.abyss)
        assertEquals(ClTone.Accent.color, Cl.Colors.lumeText)
    }

    /** call-popups-dark: the dark islands (call stage + its pop-ups) read ClTheme.island — Dark while a normal theme is on, whatever it is. */
    @Test
    fun islandIsDarkUnderLightAndClDarkFollowsIt() {
        val light = ClTheme.resolve(DarkThemeFfi.copy(scheme = "light", id = "light", abyss = 0xFFF6F1E7u, deep = 0xFFFFFBF2u, text = 0xFF1C2240u))
        try {
            ClTheme.show(light)
            assertEquals(Color(0xFFFFFBF2), Cl.Colors.deep)          // the app follows Light
            assertEquals(dark.tokens.colorsDeep, ClTheme.island.tokens.colorsDeep)
            assertEquals(dark.tokens.colorsDeep, ClDark.Colors.deep)  // the island stays Dark
            assertEquals(dark.tokens.colorsText, ClDark.Colors.text)
            assertEquals(dark.tokens.glassSheetScrim, ClDark.Glass.sheetScrim)
        } finally { ClTheme.show(ClTheme.Dark) }
    }
}
