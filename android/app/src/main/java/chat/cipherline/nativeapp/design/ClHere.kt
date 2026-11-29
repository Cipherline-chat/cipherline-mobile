package chat.cipherline.nativeapp.design

import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.graphics.Color

// ── Island-aware colours (light-theme sweep) ─────────────────────────────────────────────────
//
// Some composables are drawn BOTH on themed pages and inside dark islands (profile tabs, badges, the "Right now" row, the
// profile cards' surfaces). `Cl.Colors.*` is always the theme, so inside an island those parts painted a Light surface under
// the island's Dark text (owner: "the right now thing on people's profile is white and has white text"). `ClHere.Colors.*`
// is the palette of WHERE the composable sits ([clHere]): the island palette inside [LocalClIsland], the theme elsewhere. Composition only (it reads
// a CompositionLocal); read it into a local before a draw / remember lambda.

/** The palette of where this composable sits: Dark inside a dark island, the theme elsewhere. */
@Composable @ReadOnlyComposable
fun herePalette(): ClPalette = clHere   // the island palette (Dark / HC dark) inside an island, else the theme (call-popups-dark)

@Composable @ReadOnlyComposable
fun hereTokens(): ClTokenColors = herePalette().tokens

object ClHere {
    object Colors {
        val abyss: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsAbyss
        val deep: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsDeep
        val surface: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsSurface
        val raise: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsRaise
        val border: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsBorder
        val sink: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsSink
        val lume: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsLume
        val lumeHi: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsLumeHi
        val lumePress: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsLumePress
        val lumeDeep: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsLumeDeep
        val lumeTint: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsLumeTint
        val onLume: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsOnLume
        val flash: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsFlash
        val flashPress: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsFlashPress
        val flashDeep: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsFlashDeep
        val flashTint: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsFlashTint
        val onFlash: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsOnFlash
        val glow: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsGlow
        val onGlow: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsOnGlow
        val ok: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsOk
        val danger: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsDanger
        val text: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsText
        val muted: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsMuted
        val faint: Color @Composable @ReadOnlyComposable get() = hereTokens().colorsFaint
        val bright: Color @Composable @ReadOnlyComposable get() = herePalette().ext.bright
        val shade: Color @Composable @ReadOnlyComposable get() = herePalette().ext.shade
        val dotHole: Color @Composable @ReadOnlyComposable get() = herePalette().ext.dotHole
        val borderStrong: Color @Composable @ReadOnlyComposable get() = herePalette().ext.borderStrong
        val lumeText: Color @Composable @ReadOnlyComposable get() = herePalette().ext.lumeText
        val flashText: Color @Composable @ReadOnlyComposable get() = herePalette().ext.flashText
        val glowText: Color @Composable @ReadOnlyComposable get() = herePalette().ext.glowText
        val okText: Color @Composable @ReadOnlyComposable get() = herePalette().ext.okText
        val dangerText: Color @Composable @ReadOnlyComposable get() = herePalette().ext.dangerText
        val infoText: Color @Composable @ReadOnlyComposable get() = herePalette().ext.infoText
        val lumeUi: Color @Composable @ReadOnlyComposable get() = herePalette().ext.lumeUi
        val okDot: Color @Composable @ReadOnlyComposable get() = herePalette().ext.okDot
        val idleDot: Color @Composable @ReadOnlyComposable get() = herePalette().ext.idleDot
        val dndDot: Color @Composable @ReadOnlyComposable get() = herePalette().ext.dndDot
        val offlineDot: Color @Composable @ReadOnlyComposable get() = herePalette().ext.offlineDot
        val overlayHover: Color @Composable @ReadOnlyComposable get() = herePalette().ext.overlayHover
        val overlayPress: Color @Composable @ReadOnlyComposable get() = herePalette().ext.overlayPress
        val scrim: Color @Composable @ReadOnlyComposable get() = herePalette().ext.scrim
    }
}
