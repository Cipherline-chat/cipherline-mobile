package chat.cipherline.nativeapp.ui

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.LocalReduceMotion

/**
 * The marks beside "Listening to / Watching / Playing" (desktop `components/integrations/
 * PlatformLogo.tsx` + `platformLogoData.tsx`, `MusicNoteIcon`, `WatchingIcon`, `GameControllerIcon`,
 * the profile row's `BlockGlyph`, and the panel's equaliser bars).
 *
 * Marks: Simple Icons 16.36.0 (CC0-1.0 SVG data; the trademarks stay their owners'), each in its
 * brand colour; TIDAL (black brand colour) is drawn in the text colour; YouTube / YouTube Music /
 * Apple Music get a white underlay so their knock-outs show white. Prime Video, Disney+, Hulu and
 * Amazon Music are NOT drawn (removed from Simple Icons at the owners' request), nor browsers /
 * unknown players: those get the music note / the TV. Plex: a chevron in Plex's yellow.
 */
class PlatformLogo(val name: String, val color: Long?, val d: String, val under: String?)

val PLATFORM_LOGOS: Map<String, PlatformLogo> = mapOf(
    "spotify" to PlatformLogo("Spotify", 0xFF1ED760L, "M12 0C5.4 0 0 5.4 0 12s5.4 12 12 12 12-5.4 12-12S18.66 0 12 0zm5.521 17.34c-.24.359-.66.48-1.021.24-2.82-1.74-6.36-2.101-10.561-1.141-.418.122-.779-.179-.899-.539-.12-.421.18-.78.54-.9 4.56-1.021 8.52-.6 11.64 1.32.42.18.479.659.301 1.02zm1.44-3.3c-.301.42-.841.6-1.262.3-3.239-1.98-8.159-2.58-11.939-1.38-.479.12-1.02-.12-1.14-.6-.12-.48.12-1.021.6-1.141C9.6 9.9 15 10.561 18.72 12.84c.361.181.54.78.241 1.2zm.12-3.36C15.24 8.4 8.82 8.16 5.16 9.301c-.6.179-1.2-.181-1.38-.721-.18-.601.18-1.2.72-1.381 4.26-1.26 11.28-1.02 15.721 1.621.539.3.719 1.02.419 1.56-.299.421-1.02.599-1.559.3z", null),
    "apple_music" to PlatformLogo("Apple Music", 0xFFFA243CL, "M23.994 6.124a9.23 9.23 0 00-.24-2.19c-.317-1.31-1.062-2.31-2.18-3.043a5.022 5.022 0 00-1.877-.726 10.496 10.496 0 00-1.564-.15c-.04-.003-.083-.01-.124-.013H5.986c-.152.01-.303.017-.455.026-.747.043-1.49.123-2.193.4-1.336.53-2.3 1.452-2.865 2.78-.192.448-.292.925-.363 1.408-.056.392-.088.785-.1 1.18 0 .032-.007.062-.01.093v12.223c.01.14.017.283.027.424.05.815.154 1.624.497 2.373.65 1.42 1.738 2.353 3.234 2.801.42.127.856.187 1.293.228.555.053 1.11.06 1.667.06h11.03a12.5 12.5 0 001.57-.1c.822-.106 1.596-.35 2.295-.81a5.046 5.046 0 001.88-2.207c.186-.42.293-.87.37-1.324.113-.675.138-1.358.137-2.04-.002-3.8 0-7.595-.003-11.393zm-6.423 3.99v5.712c0 .417-.058.827-.244 1.206-.29.59-.76.962-1.388 1.14-.35.1-.706.157-1.07.173-.95.045-1.773-.6-1.943-1.536a1.88 1.88 0 011.038-2.022c.323-.16.67-.25 1.018-.324.378-.082.758-.153 1.134-.24.274-.063.457-.23.51-.516a.904.904 0 00.02-.193c0-1.815 0-3.63-.002-5.443a.725.725 0 00-.026-.185c-.04-.15-.15-.243-.304-.234-.16.01-.318.035-.475.066-.76.15-1.52.303-2.28.456l-2.325.47-1.374.278c-.016.003-.032.01-.048.013-.277.077-.377.203-.39.49-.002.042 0 .086 0 .13-.002 2.602 0 5.204-.003 7.805 0 .42-.047.836-.215 1.227-.278.64-.77 1.04-1.434 1.233-.35.1-.71.16-1.075.172-.96.036-1.755-.6-1.92-1.544-.14-.812.23-1.685 1.154-2.075.357-.15.73-.232 1.108-.31.287-.06.575-.116.86-.177.383-.083.583-.323.6-.714v-.15c0-2.96 0-5.922.002-8.882 0-.123.013-.25.042-.37.07-.285.273-.448.546-.518.255-.066.515-.112.774-.165.733-.15 1.466-.296 2.2-.444l2.27-.46c.67-.134 1.34-.27 2.01-.403.22-.043.442-.088.663-.106.31-.025.523.17.554.482.008.073.012.148.012.223.002 1.91.002 3.822 0 5.732z", "M4 3.5h16v17H4z"),
    "youtube_music" to PlatformLogo("YouTube Music", 0xFFFF0000L, "M12 0C5.376 0 0 5.376 0 12s5.376 12 12 12 12-5.376 12-12S18.624 0 12 0zm0 19.104c-3.924 0-7.104-3.18-7.104-7.104S8.076 4.896 12 4.896s7.104 3.18 7.104 7.104-3.18 7.104-7.104 7.104zm0-13.332c-3.432 0-6.228 2.796-6.228 6.228S8.568 18.228 12 18.228s6.228-2.796 6.228-6.228S15.432 5.772 12 5.772zM9.684 15.54V8.46L15.816 12l-6.132 3.54z", "M0.5 12a11.5 11.5 0 1 0 23 0a11.5 11.5 0 1 0 -23 0"),
    "tidal" to PlatformLogo("TIDAL", null, "M12.012 3.992L8.008 7.996 4.004 3.992 0 7.996 4.004 12l4.004-4.004L12.012 12l-4.004 4.004 4.004 4.004 4.004-4.004L12.012 12l4.004-4.004-4.004-4.004zM16.042 7.996l3.979-3.979L24 7.996l-3.979 3.979z", null),
    "deezer" to PlatformLogo("Deezer", 0xFFA238FFL, "M.693 10.024c.381 0 .693-1.256.693-2.807 0-1.55-.312-2.807-.693-2.807C.312 4.41 0 5.666 0 7.217s.312 2.808.693 2.808ZM21.038 1.56c-.364 0-.684.805-.91 2.096C19.765 1.446 19.184 0 18.526 0c-.78 0-1.464 2.036-1.784 5-.312-2.158-.788-3.536-1.325-3.536-.745 0-1.386 2.704-1.62 6.472-.442-1.932-1.083-3.145-1.793-3.145s-1.35 1.213-1.793 3.145c-.242-3.76-.874-6.463-1.628-6.463-.537 0-1.013 1.378-1.325 3.535C6.938 2.036 6.262 0 5.474 0c-.658 0-1.247 1.447-1.602 3.665-.217-1.291-.546-2.105-.91-2.105-.675 0-1.221 2.807-1.221 6.272 0 3.466.546 6.273 1.221 6.273.277 0 .537-.476.736-1.273.32 2.928.996 4.938 1.776 4.938.606 0 1.143-1.204 1.507-3.11.251 3.622.875 6.195 1.602 6.195.46 0 .875-1.023 1.187-2.677C10.142 21.6 11 24 12.004 24c1.005 0 1.863-2.4 2.235-5.822.312 1.654.727 2.677 1.186 2.677.728 0 1.352-2.573 1.603-6.195.364 1.906.9 3.11 1.507 3.11.78 0 1.455-2.01 1.775-4.938.208.797.46 1.273.737 1.273.675 0 1.22-2.807 1.22-6.273-.008-3.457-.553-6.272-1.23-6.272ZM23.307 10.024c.381 0 .693-1.256.693-2.807 0-1.55-.312-2.807-.693-2.807-.381 0-.693 1.256-.693 2.807s.312 2.808.693 2.808Z", null),
    "soundcloud" to PlatformLogo("SoundCloud", 0xFFFF5500L, "M23.999 14.165c-.052 1.796-1.612 3.169-3.4 3.169h-8.18a.68.68 0 0 1-.675-.683V7.862a.747.747 0 0 1 .452-.724s.75-.513 2.333-.513a5.364 5.364 0 0 1 2.763.755 5.433 5.433 0 0 1 2.57 3.54c.282-.08.574-.121.868-.12.884 0 1.73.358 2.347.992s.948 1.49.922 2.373ZM10.721 8.421c.247 2.98.427 5.697 0 8.672a.264.264 0 0 1-.53 0c-.395-2.946-.22-5.718 0-8.672a.264.264 0 0 1 .53 0ZM9.072 9.448c.285 2.659.37 4.986-.006 7.655a.277.277 0 0 1-.55 0c-.331-2.63-.256-5.02 0-7.655a.277.277 0 0 1 .556 0Zm-1.663-.257c.27 2.726.39 5.171 0 7.904a.266.266 0 0 1-.532 0c-.38-2.69-.257-5.21 0-7.904a.266.266 0 0 1 .532 0Zm-1.647.77a26.108 26.108 0 0 1-.008 7.147.272.272 0 0 1-.542 0 27.955 27.955 0 0 1 0-7.147.275.275 0 0 1 .55 0Zm-1.67 1.769c.421 1.865.228 3.5-.029 5.388a.257.257 0 0 1-.514 0c-.21-1.858-.398-3.549 0-5.389a.272.272 0 0 1 .543 0Zm-1.655-.273c.388 1.897.26 3.508-.01 5.412-.026.28-.514.283-.54 0-.244-1.878-.347-3.54-.01-5.412a.283.283 0 0 1 .56 0Zm-1.668.911c.4 1.268.257 2.292-.026 3.572a.257.257 0 0 1-.514 0c-.241-1.262-.354-2.312-.023-3.572a.283.283 0 0 1 .563 0Z", null),
    "youtube" to PlatformLogo("YouTube", 0xFFFF0000L, "M23.498 6.186a3.016 3.016 0 0 0-2.122-2.136C19.505 3.545 12 3.545 12 3.545s-7.505 0-9.377.505A3.017 3.017 0 0 0 .502 6.186C0 8.07 0 12 0 12s0 3.93.502 5.814a3.016 3.016 0 0 0 2.122 2.136c1.871.505 9.376.505 9.376.505s7.505 0 9.377-.505a3.015 3.015 0 0 0 2.122-2.136C24 15.93 24 12 24 12s0-3.93-.502-5.814zM9.545 15.568V8.432L15.818 12l-6.273 3.568z", "M8.8 7.4h7.6v9.2H8.8z"),
    "netflix" to PlatformLogo("Netflix", 0xFFE50914L, "m5.398 0 8.348 23.602c2.346.059 4.856.398 4.856.398L10.113 0H5.398zm8.489 0v9.172l4.715 13.33V0h-4.715zM5.398 1.5V24c1.873-.225 2.81-.312 4.715-.398V14.83L5.398 1.5z", null),
    "twitch" to PlatformLogo("Twitch", 0xFF9146FFL, "M11.571 4.714h1.715v5.143H11.57zm4.715 0H18v5.143h-1.714zM6 0L1.714 4.286v15.428h5.143V24l4.286-4.286h3.428L22.286 12V0zm14.571 11.143l-3.428 3.428h-3.429l-3 3v-3H6.857V1.714h13.714Z", null),
    "crunchyroll" to PlatformLogo("Crunchyroll", 0xFFFF5E00L, "M2.909 13.436C2.914 7.61 7.642 2.893 13.468 2.898c5.576.005 10.137 4.339 10.51 9.819q.021-.351.022-.706C24.007 5.385 18.64.006 12.012 0S.007 5.36 0 11.988 5.36 23.994 11.988 24q.412 0 .815-.027c-5.526-.338-9.9-4.928-9.894-10.538Zm16.284.155a4.1 4.1 0 0 1-4.095-4.103 4.1 4.1 0 0 1 2.712-3.855 8.95 8.95 0 0 0-4.187-1.037 9.007 9.007 0 1 0 8.997 9.016q-.001-.847-.15-1.651a4.1 4.1 0 0 1-3.278 1.63Z", null),
    "jellyfin" to PlatformLogo("Jellyfin", 0xFF00A4DCL, "M12 .002C8.826.002-1.398 18.537.16 21.666c1.56 3.129 22.14 3.094 23.682 0C25.384 18.573 15.177 0 12 0zm7.76 18.949c-1.008 2.028-14.493 2.05-15.514 0C3.224 16.9 9.92 4.755 12.003 4.755c2.081 0 8.77 12.166 7.759 14.196zM12 9.198c-1.054 0-4.446 6.15-3.93 7.189.518 1.04 7.348 1.027 7.86 0 .511-1.027-2.874-7.19-3.93-7.19z", null),
    "plex" to PlatformLogo("Plex", 0xFFEBAF00L, "M4.5 1.5h6.2L18.5 12l-7.8 10.5H4.5L12.3 12z", null),
)

/** A platform's mark (decorative: the text beside it names the platform). */
@Composable
fun PlatformLogoMark(logo: PlatformLogo, size: Dp, modifier: Modifier = Modifier) {
    val path = remember(logo.d) { svgPath(logo.d) }
    val under = remember(logo.under) { logo.under?.let { svgPath(it) } }
    val tint = logo.color?.let { Color(it) } ?: Cl.Colors.text
    Canvas(modifier.size(size).clearAndSetSemantics { }) {
        scale(this.size.width / 24f, pivot = Offset.Zero) {
            under?.let { drawPath(it, Color.White) }
            drawPath(path, tint)
        }
    }
}

/** The platform's logo when there is one, else the note (listening) or the TV (watching). */
@Composable
fun ActivitySourceIcon(kind: String, source: String?, size: Dp, tint: Color = Cl.Colors.ok, modifier: Modifier = Modifier) {
    val logo = source?.let { PLATFORM_LOGOS[it] }
    when {
        logo != null -> PlatformLogoMark(logo, size, modifier)
        kind == "watching" -> WatchingGlyph(size, tint, modifier)
        kind == "game" || kind == "playing" -> ControllerGlyph(size, tint, modifier)
        else -> MusicNoteGlyph(size, tint, modifier)
    }
}

private val NOTE_BEAM = "M9 5.6 20 3v3.4L9 9z"

/** Desktop MusicNoteIcon (filled). */
@Composable
fun MusicNoteGlyph(size: Dp, color: Color, modifier: Modifier = Modifier) {
    val beam = remember { svgPath(NOTE_BEAM) }
    Canvas(modifier.size(size).clearAndSetSemantics { }) {
        scale(this.size.width / 24f, pivot = Offset.Zero) {
            drawPath(beam, color)
            drawRoundRect(color, Offset(8f, 6f), Size(2f, 11.4f), CornerRadius(1f))
            drawRoundRect(color, Offset(19f, 3.4f), Size(2f, 11.2f), CornerRadius(1f))
            rotate(-18f, Offset(6.4f, 17.6f)) { drawOval(color, Offset(3f, 14.9f), Size(6.8f, 5.4f)) }
            rotate(-18f, Offset(17.4f, 14.8f)) { drawOval(color, Offset(14f, 12.1f), Size(6.8f, 5.4f)) }
        }
    }
}

private const val TV_SCREEN = "M4.5 6h15A2.5 2.5 0 0 1 22 8.5v9a2.5 2.5 0 0 1-2.5 2.5h-15A2.5 2.5 0 0 1 2 17.5v-9A2.5 2.5 0 0 1 4.5 6zm5.5 4.2v5.6a.6.6 0 0 0 .9.5l4.6-2.8a.6.6 0 0 0 0-1l-4.6-2.8a.6.6 0 0 0-.9.5z"

/** Desktop WatchingIcon: antenna + a screen with a play mark knocked out. */
@Composable
fun WatchingGlyph(size: Dp, color: Color, modifier: Modifier = Modifier) {
    val screen = remember { Path().apply { addPath(svgPath(TV_SCREEN)); fillType = PathFillType.EvenOdd } }
    Canvas(modifier.size(size).clearAndSetSemantics { }) {
        scale(this.size.width / 24f, pivot = Offset.Zero) {
            rotate(-40f, Offset(10.5f, 3.75f)) { drawRoundRect(color, Offset(9.6f, 1.45f), Size(1.8f, 4.6f), CornerRadius(0.9f)) }
            rotate(40f, Offset(13.5f, 3.75f)) { drawRoundRect(color, Offset(12.6f, 1.45f), Size(1.8f, 4.6f), CornerRadius(0.9f)) }
            drawPath(screen, color)
        }
    }
}

private const val PAD_BODY = "M8.5 3.2 C3.8 3.2 1.5 7.2 1.1 13 C0.9 17.5 3 20.8 6 20.8 C8.3 20.8 9.5 18.8 10.4 17 L21.6 17 C22.5 18.8 23.7 20.8 26 20.8 C29 20.8 31.1 17.5 30.9 13 C30.5 7.2 28.2 3.2 23.5 3.2 Z"

/** Desktop GameControllerIcon (filled, 32x24 box, centred in a square). */
@Composable
fun ControllerGlyph(size: Dp, color: Color, modifier: Modifier = Modifier) {
    val body = remember { svgPath(PAD_BODY) }
    Canvas(modifier.size(size).clearAndSetSemantics { }) {
        val k = this.size.width / 32f
        val dy = (this.size.height - 24f * k) / 2f
        translate(0f, dy) { scale(k, pivot = Offset.Zero) {
            drawPath(body, color)
            val hole = Color(0xFF0A0F18).copy(alpha = 0.55f)
            drawRoundRect(hole, Offset(6.2f, 10.5f), Size(6f, 2f), CornerRadius(0.5f))
            drawRoundRect(hole, Offset(8.2f, 8.5f), Size(2f, 6f), CornerRadius(0.5f))
            listOf(24f to 8.5f, 27f to 11.5f, 21f to 11.5f, 24f to 14.5f).forEach { (x, y) -> drawCircle(hole, 1.25f, Offset(x, y)) }
        }
        }
    }
}


/** Desktop profile row's BlockGlyph: a plain cube (Minecraft's stand-in), original geometry. */
@Composable
fun BlockGlyph(size: Dp, color: Color, modifier: Modifier = Modifier) {
    val faces = remember { listOf(svgPath("M12 2.5 20.5 7 12 11.5 3.5 7z") to .95f, svgPath("M3.5 8.2 11.2 12.3v9L3.5 17z") to .6f, svgPath("M20.5 8.2 12.8 12.3v9l7.7-4.3z") to .35f) }
    Canvas(modifier.size(size).clearAndSetSemantics { }) {
        scale(this.size.width / 24f, pivot = Offset.Zero) { faces.forEach { (p, a) -> drawPath(p, color.copy(alpha = a)) } }
    }
}

/** Equaliser bars: live information (something is playing). Still under Reduce Motion. */
@Composable
fun EqBars(color: Color, modifier: Modifier = Modifier) {
    val still = LocalReduceMotion.current
    val t = if (still) null else rememberInfiniteTransition(label = "eq").animateFloat(0f, 1f, infiniteRepeatable(tween(900, easing = LinearEasing), RepeatMode.Restart), label = "eqt")
    Canvas(modifier.width(10.dp).height(9.dp).clearAndSetSemantics { }) {
        val w = size.width / 5f
        for (i in 0..2) {
            val phase = ((t?.value ?: 0.35f) + i * 0.33f) % 1f
            val h = if (still) size.height * (0.5f + 0.2f * i) else size.height * (0.35f + 0.65f * kotlin.math.abs(kotlin.math.sin(phase * Math.PI.toFloat())))
            drawRoundRect(color, Offset(i * 2 * w, size.height - h), Size(w, h), CornerRadius(w / 2))
        }
    }
}
