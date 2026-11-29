package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClHere

/**
 * How a profile theme paints the WHOLE profile (profile-polish #5) — desktop `themeCardStyle`:
 * the page is a 165° gradient of the two tinted stops ([from] → [to]), the avatar sits in a [ring]
 * of the page colour, cards and chips are a faint white wash over it (desktop `pfp-panel-card`:
 * rgba(255,255,255,.045)) and the pair's true colours show undimmed only on the banner / frame.
 * The tint strength is computed in the core (`profile_theme_surface`): every text tone keeps
 * ≥ 4.5:1 on both stops, so light / neon themes become a dimmer wash and text never has to flip.
 * Null = no theme: the default deep page.
 */
class ProfileLook(val from: Color, val to: Color, val primary: Color, val accent: Color, val ring: Color, val minContrast: Double)

private fun hexColor(h: String): Color = Color(android.graphics.Color.parseColor(h))

fun profileLookOf(primary: String?, accent: String?): ProfileLook? {
    if (primary == null || accent == null) return null
    val s = runCatching { uniffi.cl_ffi.profileThemeSurface(primary, accent) }.getOrNull() ?: return null
    return runCatching { ProfileLook(hexColor(s.from), hexColor(s.to), hexColor(s.primary), hexColor(s.accent), hexColor(s.ring), s.minContrast) }.getOrNull()
}

@Composable
fun rememberProfileLook(primary: String?, accent: String?): ProfileLook? = remember(primary, accent) { profileLookOf(primary, accent) }

val LocalProfileLook = staticCompositionLocalOf<ProfileLook?> { null }

@Composable
fun ProvideProfileLook(look: ProfileLook?, content: @Composable () -> Unit) = CompositionLocalProvider(LocalProfileLook provides look, content = content)

/** A card / panel background on a profile: the theme's white wash, else the plain surface. */
@Composable
fun profileCard(): Color = if (LocalProfileLook.current != null) Color.White.copy(alpha = 0.06f) else ClHere.Colors.surface

/** A raised element (status box, chips) on a profile. */
@Composable
fun profileRaise(): Color = if (LocalProfileLook.current != null) Color.White.copy(alpha = 0.08f) else ClHere.Colors.raise

/** A hairline on a profile. */
@Composable
fun profileBorder(): Color = if (LocalProfileLook.current != null) Color.White.copy(alpha = 0.12f) else ClHere.Colors.border

/** The page colour on a profile (behind the avatar, opaque bars): the top stop, else the abyss. */
@Composable
fun profilePage(): Color = LocalProfileLook.current?.from ?: ClHere.Colors.abyss

/** The page gradient as a brush over a [width] x [height] px slice that sits [offsetY] px down the page. */
fun ProfileLook.brush(width: Float, height: Float, offsetY: Float = 0f): Brush = profileGradientBrush(from, to, width, height, offsetY)

/**
 * profile-preview lane: THE gradient every themed profile surface uses — the page, the banner without a
 * picture, the DM info card, the member card, the Style preview and the palette swatches. The line comes
 * from the core (`profile_gradient_line` = desktop CSS `linear-gradient(165deg, top, bottom)`), so
 * Android, iOS and desktop cannot drift apart again: [top] on top, [bottom] at the bottom.
 */
fun profileGradientBrush(top: Color, bottom: Color, width: Float, height: Float, offsetY: Float = 0f): Brush {
    val l = uniffi.cl_ffi.profileGradientLine(width.toDouble(), height.toDouble(), offsetY.toDouble())
    return Brush.linearGradient(listOf(top, bottom), start = androidx.compose.ui.geometry.Offset(l[0].toFloat(), l[1].toFloat()), end = androidx.compose.ui.geometry.Offset(l[2].toFloat(), l[3].toFloat()))
}

/** The same gradient as a size-aware brush for any box (backgrounds, borders, swatches). */
fun profileGradient(top: Color, bottom: Color): Brush = object : androidx.compose.ui.graphics.ShaderBrush() {
    override fun createShader(size: androidx.compose.ui.geometry.Size): androidx.compose.ui.graphics.Shader {
        val l = uniffi.cl_ffi.profileGradientLine(size.width.toDouble(), size.height.toDouble(), 0.0)
        return androidx.compose.ui.graphics.LinearGradientShader(androidx.compose.ui.geometry.Offset(l[0].toFloat(), l[1].toFloat()), androidx.compose.ui.geometry.Offset(l[2].toFloat(), l[3].toFloat()), listOf(top, bottom))
    }
}

/** A themed card's fill + frame (desktop themeCardStyle: tinted stops inside, the pair's true colours on the frame). */
fun ProfileLook.cardFill(): Brush = profileGradient(from, to)
fun ProfileLook.cardFrame(): Brush = profileGradient(primary, accent)
/** The banner with no picture: the pair's true colours, same direction. */
fun ProfileLook.bannerFill(): Brush = profileGradient(primary, accent)

/**
 * Paints the profile page backdrop fixed to the SCREEN: an element anywhere on the page (the root,
 * the pinned tab row, the collapsed name bar) draws the slice of the same gradient that lies behind
 * it, so opaque bars have no seam against the page. No theme: the plain [fallback].
 */
fun Modifier.profileBackdrop(look: ProfileLook?, fallback: Color? = null): Modifier = composed {
    // The page colour of where the profile sits: Dark inside its island (it was the THEME's page: a cream profile in Light).
    val ground = fallback ?: ClHere.Colors.abyss
    if (look == null) return@composed this.drawBehind { drawRect(ground) }
    val screenH = with(LocalDensity.current) { LocalConfiguration.current.screenHeightDp * density }
    var y by remember { mutableFloatStateOf(0f) }
    this.onGloballyPositioned { y = it.positionInRoot().y }
        .drawBehind { drawRect(look.brush(size.width, screenH, y)) }
}

/** A full-size backdrop box (used where a modifier chain is awkward). */
@Composable
fun ProfileBackdrop(look: ProfileLook?) {
    BoxWithConstraints(Modifier.fillMaxSize().profileBackdrop(look)) {}
}

/** A recessed well on a profile (progress tracks, art placeholders): a dark wash over the theme, else deep. */
@Composable
fun profileWell(): Color = if (LocalProfileLook.current != null) Color.Black.copy(alpha = 0.24f) else ClHere.Colors.deep
