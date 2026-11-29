package chat.cipherline.nativeapp.design

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp as colorLerp
import uniffi.cl_ffi.ThemePaletteFfi

// ── App themes (docs/specs/app-themes.md) ───────────────────────────────────────────────────
//
// The whole app paints from `Cl.Colors` / `Cl.Semantic` / `Cl.Washes` / `Cl.Glow` / `Cl.Glass` / `Cl.Status` /
// `Cl.SeaGlass` (design/ClTokens.kt, generated). Those are GETTERS on [ClTheme.palette], one snapshot-state value:
// a theme switch writes it once and every composable / draw block that read a colour recomposes or redraws. Nothing
// else changes per screen, and nothing runs per frame.
//
// Dark islands (spec §4: call stage, profile cards, celebrations) import `ClDark as Cl` (static Dark tokens) and wrap
// their content in [ClIsland], which the design components ([ClText] / [ClTone]) honour.

/** Desktop tokens the mobile token set lacks (accent-as-text, presence dots, code, overlays). */
@Immutable
class ClExtColors(
    val bright: Color, val shade: Color, val dotHole: Color, val borderStrong: Color,
    val lumeText: Color, val flashText: Color, val glowText: Color, val okText: Color, val dangerText: Color, val infoText: Color,
    val lumeUi: Color, val okDot: Color, val idleDot: Color, val dndDot: Color, val offlineDot: Color,
    val codeText: Color, val codeKw: Color, val codeStr: Color, val codeNum: Color, val codeLit: Color, val codeType: Color, val codeAdd: Color, val codeDel: Color,
    val overlayHover: Color, val overlayPress: Color, val scrim: Color,
)

/** One resolved theme, as the app paints it. */
@Immutable
class ClPalette(
    val tokens: ClTokenColors,
    val ext: ClExtColors,
    /** Built-in id, or a custom theme's base id. */
    val id: String,
    /** A custom theme's library id ("preview" while previewing an unsaved one). */
    val customId: String?,
    val name: String,
    val isLight: Boolean,
    val highContrast: Boolean,
    /** Light's soft drop shadows instead of glows. */
    val elevated: Boolean,
    val nameMinContrast: Float,
    /** The first-paint backdrop (window background = its last stop). */
    val bootGradient: List<Color>,
)

private fun argb(v: UInt): Color = Color(v.toInt())
private fun Color.a(alpha: Float): Color = copy(alpha = alpha.coerceIn(0f, 1f))

object ClTheme {
    /**
     * THE single place the final palette is produced from a core theme. A custom theme's colours arrive exactly as
     * picked (no readability guard since 2026-11-26, desktop 7a3af7486) and nothing here corrects them; a
     * colour-affecting accessibility transform (accessibility lane) goes on this function's result, in one hunk.
     */
    fun resolve(t: ThemePaletteFfi): ClPalette {
        val light = t.scheme == "light"
        val hc = t.highContrast
        val abyss = argb(t.abyss); val deep = argb(t.deep); val surface = argb(t.surface); val raise = argb(t.raise)
        val border = argb(t.border); val sink = argb(t.sink)
        val lume = argb(t.lume); val flash = argb(t.flash); val glow = argb(t.glow); val ok = argb(t.ok)
        val text = argb(t.text); val muted = argb(t.muted); val faint = argb(t.faint)
        val onLume = argb(t.onLume); val onFlash = argb(t.onFlash)
        val scrim = argb(t.scrim)
        val borderStrong = argb(t.borderStrong)
        val glowSoft = argb(t.glowSoft); val glowHot = argb(t.glowHot)
        // Glow strength relative to Dark's (`glow-lume` .22): Midnight whispers, HC has none.
        val k = (glowSoft.alpha / 0.22f).coerceIn(0f, 1f)
        val backdrop = if (light) scrim else scrim.a(0.62f)
        val okGreen = Color(0xFF22C55E)
        val tokens = ClTokenColors(
            colorsAbyss = abyss, colorsDeep = deep, colorsSurface = surface, colorsRaise = raise, colorsBorder = border, colorsSink = sink,
            colorsLume = lume, colorsLumeHi = argb(t.lumeHi), colorsLumePress = argb(t.lumePress), colorsLumeDeep = argb(t.lumeDeep),
            colorsLumeTint = argb(t.lumeTint), colorsOnLume = onLume,
            colorsFlash = flash, colorsFlashPress = argb(t.flashPress), colorsFlashDeep = argb(t.flashDeep), colorsFlashTint = argb(t.flashTint), colorsOnFlash = onFlash,
            colorsGlow = glow, colorsOnGlow = argb(t.onGlow), colorsOk = ok, colorsDanger = argb(t.danger),
            colorsSpeakingRing = okGreen,
            colorsText = text, colorsMuted = muted, colorsFaint = faint,
            semanticSurfacePage = abyss, semanticSurfacePanel = deep, semanticSurfaceCard = deep, semanticSurfaceInput = surface,
            semanticSurfaceHover = raise, semanticBorderHairline = border, semanticTextBody = text, semanticTextSecondary = muted,
            semanticTextTertiary = faint, semanticAccent = lume, semanticAccentOn = onLume, semanticCareful = flash, semanticCarefulOn = onFlash,
            semanticWarm = glow, semanticOnline = ok,
            washesHover = argb(t.overlayHover), washesLumeHover = lume.a(0.10f), washesFlashHover = flash.a(0.13f), washesGlowHover = glow.a(0.12f),
            washesModalBackdrop = backdrop, washesDeepShadow = argb(t.shade).a(0.5f),
            glowLumeSoft = glowSoft, glowLumeHot = glowHot,
            glowRailActivePill = lume.a(0.45f * k), glowRailActiveHalo = lume.a(0.18f * k), glowFocusPunchPeak = lume.a(0.3f * k),
            glowLiveOnLow = lume.a(0.20f), glowLiveOnHigh = lume.a(0.48f), glowLiveOffLow = flash.a(0.22f), glowLiveOffHigh = flash.a(0.55f),
            glowIncomingCallRing = lume, glowMascotDropShadow = lume.a(0.45f * k),
            glassNavPill = if (light) deep.a(0.82f) else colorLerp(abyss, deep, 0.5f).a(0.42f),
            glassNavPillRim = when { hc -> borderStrong; light -> borderStrong.a(0.45f); else -> lume.a(0.22f) },
            glassBar = deep.a(if (light) 0.88f else 0.72f),
            glassSheetScrim = backdrop, glassModalScrim = backdrop,
            statusOnline = argb(t.okDot), statusAway = argb(t.idleDot), statusDnd = argb(t.dndDot), statusOffline = argb(t.offlineDot),
            seaGlassLumeCap = lume.a(0.08f), seaGlassLumeRing = lume.a(0.22f), seaGlassLumeLabel = if (light) argb(t.lumeText).a(0.72f) else lume.a(0.45f), seaGlassLumeL1 = lume.a(0.06f), seaGlassLumeL2 = lume.a(0.04f),
            seaGlassFlashCap = flash.a(0.08f), seaGlassFlashRing = flash.a(0.22f), seaGlassFlashLabel = if (light) argb(t.flashText).a(0.72f) else flash.a(0.45f), seaGlassFlashL1 = flash.a(0.06f), seaGlassFlashL2 = flash.a(0.04f),
            seaGlassOkCap = okGreen.a(0.08f), seaGlassOkRing = okGreen.a(0.22f), seaGlassOkLabel = okGreen.a(0.45f), seaGlassOkL1 = okGreen.a(0.06f), seaGlassOkL2 = okGreen.a(0.04f),
        )
        val ext = ClExtColors(
            bright = argb(t.bright), shade = argb(t.shade), dotHole = argb(t.dotHole), borderStrong = borderStrong,
            lumeText = argb(t.lumeText), flashText = argb(t.flashText), glowText = argb(t.glowText), okText = argb(t.okText),
            dangerText = argb(t.dangerText), infoText = argb(t.infoText), lumeUi = argb(t.lumeUi),
            okDot = argb(t.okDot), idleDot = argb(t.idleDot), dndDot = argb(t.dndDot), offlineDot = argb(t.offlineDot),
            codeText = argb(t.codeText), codeKw = argb(t.codeKw), codeStr = argb(t.codeStr), codeNum = argb(t.codeNum), codeLit = argb(t.codeLit),
            codeType = argb(t.codeType), codeAdd = argb(t.codeAdd), codeDel = argb(t.codeDel),
            overlayHover = argb(t.overlayHover), overlayPress = argb(t.overlayPress), scrim = scrim,
        )
        return ClPalette(
            tokens = tokens, ext = ext, id = t.id, customId = t.customId, name = t.name, isLight = light, highContrast = hc,
            elevated = t.elevated, nameMinContrast = t.nameMinContrast.toFloat(), bootGradient = t.bootGradient.map { argb(it) },
        )
    }

    /** Dark, before the core has answered (and the dark islands' palette). */
    val Dark: ClPalette by lazy { resolve(DarkThemeFfi) }

    private val state = mutableStateOf<ClPalette?>(null)

    /** The palette on screen (snapshot state: reading it in composition / draw subscribes). */
    val palette: ClPalette get() = state.value ?: Dark
    val tokens: ClTokenColors get() = palette.tokens
    val ext: ClExtColors get() = palette.ext

    /** Put a theme on screen (one state write; no-op when it is the same theme object). */
    fun show(p: ClPalette) { if (state.value !== p) state.value = p }

    /** High contrast dark (call-popups-dark): the island palette while a high-contrast theme is active. */
    private val hcDark: ClPalette? by lazy { runCatching { resolve(uniffi.cl_ffi.themeBuiltin("hc-dark")) }.getOrNull() }

    /**
     * The palette of the dark islands (call stage and everything that opens from it, profile cards, celebrations): Dark, or
     * High contrast dark while a high-contrast theme (HC light, HC dark, Sync with system + more contrast) is on. `ClDark.*`
     * reads this; snapshot state, so an island follows a switch between a normal and a high-contrast theme.
     */
    val island: ClPalette get() = if (palette.highContrast) (hcDark ?: Dark) else Dark
}

/** True inside a dark island (call stage, profile cards, celebrations): design components paint Dark. */
val LocalClIsland = compositionLocalOf { false }

/**
 * The palette design components paint with at this point of the tree (call-popups-dark): [ClTheme.island] inside a dark island
 * (a sheet / dialog opened from the call inherits the island through composition), else the theme. Design components read
 * colours through this instead of `Cl.Colors` so the same toggle / slider / sheet is right on a call and on a themed page.
 */
val clHere: ClPalette
    @androidx.compose.runtime.Composable @androidx.compose.runtime.ReadOnlyComposable
    get() = if (LocalClIsland.current) ClTheme.island else ClTheme.palette

// ── Desktop tokens the generated set lacks, on the same `Cl.Colors` namespace ────────────────
val Cl.Colors.bright: Color get() = ClTheme.ext.bright
val Cl.Colors.shade: Color get() = ClTheme.ext.shade
val Cl.Colors.dotHole: Color get() = ClTheme.ext.dotHole
val Cl.Colors.borderStrong: Color get() = ClTheme.ext.borderStrong
val Cl.Colors.lumeText: Color get() = ClTheme.ext.lumeText
val Cl.Colors.flashText: Color get() = ClTheme.ext.flashText
val Cl.Colors.glowText: Color get() = ClTheme.ext.glowText
val Cl.Colors.okText: Color get() = ClTheme.ext.okText
val Cl.Colors.dangerText: Color get() = ClTheme.ext.dangerText
val Cl.Colors.infoText: Color get() = ClTheme.ext.infoText
val Cl.Colors.lumeUi: Color get() = ClTheme.ext.lumeUi
val Cl.Colors.overlayHover: Color get() = ClTheme.ext.overlayHover
val Cl.Colors.overlayPress: Color get() = ClTheme.ext.overlayPress
val Cl.Colors.scrim: Color get() = ClTheme.ext.scrim
val Cl.Colors.codeText: Color get() = ClTheme.ext.codeText
val Cl.Colors.codeKw: Color get() = ClTheme.ext.codeKw
val Cl.Colors.codeStr: Color get() = ClTheme.ext.codeStr

/**
 * A colour used AS TEXT: accent / status fills become their readable `-text` tokens (desktop `text-cl-lume-text` …)
 * and Color.White (the strongest text in Dark) becomes `bright`. Identity in Dark; in Light the darker shades read.
 */
fun readableText(c: Color, p: ClPalette = ClTheme.palette): Color {
    if (!p.isLight && !p.highContrast && p.customId == null) return c
    val t = p.tokens
    // A label ON a fill (on-accent / on-careful / on-warm) is already the right colour, even when it is white.
    if (c == t.colorsOnLume || c == t.colorsOnFlash || c == t.colorsOnGlow) return c
    return when (c) {
        t.colorsLume, t.colorsLumeHi -> p.ext.lumeText
        t.colorsFlash -> p.ext.flashText
        t.colorsGlow -> p.ext.glowText
        t.colorsOk, t.colorsSpeakingRing -> p.ext.okText
        t.colorsDanger -> p.ext.dangerText
        Color.White -> if (p.isLight) p.ext.bright else c
        else -> c
    }
}

/** A colour used as an ICON / indicator: accent → `lume-ui` (3:1), status fills → their text shades, White → `bright`. Identity in Dark. */
fun readableIcon(c: Color, p: ClPalette = ClTheme.palette): Color {
    if (!p.isLight && !p.highContrast && p.customId == null) return c
    val t = p.tokens
    if (c == t.colorsOnLume || c == t.colorsOnFlash || c == t.colorsOnGlow) return c
    return when (c) {
        t.colorsLume, t.colorsLumeHi -> p.ext.lumeUi
        t.colorsFlash -> p.ext.flashText
        t.colorsGlow -> p.ext.glowText
        t.colorsOk -> p.ext.okText
        t.colorsDanger -> p.ext.dangerText
        Color.White -> if (p.isLight) p.ext.bright else c
        else -> c
    }
}
