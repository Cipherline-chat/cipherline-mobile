package chat.cipherline.nativeapp.design

import androidx.compose.ui.zIndex
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.focus.focusProperties

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.collectAsState
import androidx.compose.ui.draw.clip
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Paint
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** A CSS-style `box-shadow: 0 0 <blur> <color>` glow behind a rounded rect. */
fun Modifier.glow(color: Color, blur: Dp, radius: Dp, alpha: Float = 1f): Modifier = if (alpha <= 0f) this else drawBehind {
    drawIntoCanvas { canvas ->
        val p = Paint().asFrameworkPaint().apply {
            this.color = android.graphics.Color.TRANSPARENT
            setShadowLayer(blur.toPx() / 2f, 0f, 0f, color.copy(alpha = color.alpha * alpha).toArgb())
        }
        canvas.nativeCanvas.drawRoundRect(0f, 0f, size.width, size.height, radius.toPx(), radius.toPx(), p)
    }
}

// ── avatar ──────────────────────────────────────────────────────────────────────────────

/** Desktop's `userColor` hash, byte-identical: `(hash * 31 + charCode) | 0` over UTF-16 units. */
fun avatarColor(id: String): Color {
    var h = 0
    for (ch in id) h = h * 31 + ch.code
    val idx = (kotlin.math.abs(h.toLong()) % Cl.avatarPalette.size).toInt()
    return Cl.avatarPalette[idx]
}

fun initialsFor(name: String): String {
    val words = name.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
    return when (words.size) {
        0 -> ""
        1 -> words[0].take(2).uppercase()
        else -> (words[0].take(1) + words[1].take(1)).uppercase()
    }
}

/**
 * A presence, as desktop's `UserStatus` (utils/userStatusModel.ts). [color] is the THEME's dot colour (`--cl-ok-dot` /
 * `--cl-idle-dot` / `--cl-dnd-dot` / `--cl-offline-dot`: Light uses darker shades so a dot on white clears 3:1). It is a
 * getter, so a theme switch recolours every dot (it was captured once at class init: Light kept Dark's colours).
 * Composables inside a dark island use [hereColor] instead.
 */
enum class ClPresence {
    Online, Away, Dnd, Offline;
    val color: Color get() = when (this) { Online -> Cl.Status.online; Away -> Cl.Status.away; Dnd -> Cl.Status.dnd; Offline -> Cl.Status.offline }
}

/** The dot colour of where this composable sits (the island palette inside a dark island, else the theme). */
@Composable @androidx.compose.runtime.ReadOnlyComposable
fun ClPresence.hereColor(): Color = when (this) {
    ClPresence.Online -> ClHere.Colors.okDot; ClPresence.Away -> ClHere.Colors.idleDot
    ClPresence.Dnd -> ClHere.Colors.dndDot; ClPresence.Offline -> ClHere.Colors.offlineDot
}

/** `ClAvatar` — initials on the palette colour (or an image), the self ring, and a presence dot. */
/** Where ClAvatar gets profile pictures (the app provides the core-backed one). */
class AvatarLoader(
    val cached: (String) -> androidx.compose.ui.graphics.ImageBitmap?,
    val load: suspend (String) -> androidx.compose.ui.graphics.ImageBitmap?,
    val generation: kotlinx.coroutines.flow.StateFlow<Int>,
)
val LocalAvatarLoader = androidx.compose.runtime.staticCompositionLocalOf<AvatarLoader?> { null }

/** Avatar decorations (desktop `AvatarDecoration`): the app supplies the art; `look` is null when this person wears none. */
interface AvatarDecor {
    /** The state version, so a changed look re-composes ClAvatar. */
    val generation: kotlinx.coroutines.flow.StateFlow<Int>
    fun has(id: String): Boolean
    @Composable fun Draw(id: String, size: Dp, back: Boolean)
}
val LocalAvatarDecor = androidx.compose.runtime.staticCompositionLocalOf<AvatarDecor?> { null }

/**
 * sheets-avatars (owner 2026-11-20, "in a chat view I don't want to see the animated gif profile"): false holds an animated
 * profile picture to its still first frame for a subtree (`ClAnimatedPicture(allowed = false)`: no frames are ever decoded).
 * The message list (ThreadScreen's author avatars) provides false; profiles, member / friends / DM lists keep playing.
 * No halo work is needed here: the chat avatar is clipped to its circle, so a decoration never shows in chat on Android.
 */
val LocalAvatarAnimates = androidx.compose.runtime.staticCompositionLocalOf { avatarAnimatesByDefault() }

/**
 * avatar-still (owner policy 2026-11-07, re-reported 2026-11-25 on cde3d7e7: chat picker, group member panel, DM title bar and the top-right
 * self avatar all played a GIF): a profile picture is a STILL first frame everywhere BY DEFAULT. Only the profile views opt in, with
 * `LocalAvatarAnimates provides true` (`DecoratedAvatar` = profile page / DM profile card / member card, the profile editor's own preview).
 * A new call site is therefore safe without knowing the rule. Twin: iOS `ClAvatar(animates:)` default false.
 */
fun avatarAnimatesByDefault(): Boolean = false

@Composable
fun ClAvatar(id: String, name: String, size: Dp = Cl.AvatarSizes.md.dp, modifier: Modifier = Modifier, status: ClPresence? = null, isSelf: Boolean = false, surface: Color = clHere.tokens.colorsDeep, onMobile: Boolean = false, playing: Boolean = false) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    val d = size.value
    val decor = LocalAvatarDecor.current
    decor?.generation?.collectAsState()?.value
    // avatar-rings: a decoration only where the subtree is ringed (profile previews); every list / row / title bar is ring-free.
    val decorated = decor != null && d >= 28f && LocalPresenceStyle.current.decorations && decor.has(id)
    Box(modifier.size(size)) {
        if (decorated) decor!!.Draw(id, size, true)
        if (isSelf) Box(Modifier.size(size + 6.dp).offset((-3).dp, (-3).dp).border(2.dp, clK.tokens.colorsLume, CircleShape))
        // Their profile picture when they have one (LocalAvatarLoader; off in the gallery), else
        // initials on their palette colour — desktop's Avatar.
        val loader = LocalAvatarLoader.current
        val picture by androidx.compose.runtime.produceState(loader?.cached?.invoke(id), id, loader, loader?.generation?.collectAsState()?.value) {
            if (loader != null) value = loader.load(id)
        }
        Box(Modifier.size(size).background(avatarColor(id), CircleShape), contentAlignment = Alignment.Center) {
            val img = picture
            if (img != null) {
                // A profile picture that is animated (GIF / animated WebP) plays; see design/AnimatedPicture.kt.
                ClAnimatedPicture("avatar:$id", img, Modifier.size(size).clip(CircleShape), allowed = LocalAvatarAnimates.current)
            } else {
                // Sized to the CIRCLE, not the font scale: at a large OS font the initials overflowed the disc (a11y audit).
                // They are decorative — the person's name is what TalkBack reads.
                val fs = kotlin.math.round(d * 0.35f) / androidx.compose.ui.platform.LocalDensity.current.fontScale
                ClText(
                    initialsFor(name),
                    androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = androidx.compose.ui.text.font.FontWeight(800), fontSize = androidx.compose.ui.unit.TextUnit(fs, androidx.compose.ui.unit.TextUnitType.Sp), lineHeight = androidx.compose.ui.unit.TextUnit(fs + 2, androidx.compose.ui.unit.TextUnitType.Sp)),
                    // Dark ink on the avatar colour in EVERY theme (desktop draws its glyph black always); the theme's page colour went
                    // cream in Light: cream initials on a light green disc, and white-on-colour inside profile cards.
                    color = ClDark.Colors.abyss,
                )
            }
        }
        if (decorated) decor!!.Draw(id, size, false)
        if (status != null) ClPresenceBadge(size, status, surface, onMobile, playing)
    }
}

/**
 * The rings around an avatar in a subtree: ONE switch for every avatar ring. Owner 2026-11-24 ("I still see the avatar rings
 * on the server member list, the DM chat picker, the DM title bar and in the group chat members list"; rings belong ONLY in
 * the profile preview): the DEFAULT is [ClPresenceStyle.NoRings], so every list, row, picker and title bar (and any new one)
 * is ring-free: no avatar decoration (lume ring, neon ring, …; [AvatarDecor]), no backing ring around the presence dot (it
 * keeps its place on the avatar's corner) and no hollow offline ring (an offline person shows no indicator there).
 * The profile preview surfaces opt back in with [ClPresenceStyle.Ringed]: ui/CosmeticArt `DecoratedAvatar` (profile page,
 * DM profile card, member card, style editor) does it itself.
 */
data class ClPresenceStyle(val halo: Boolean = true, val showOffline: Boolean = true, val decorations: Boolean = true) {
    companion object {
        val Ringed = ClPresenceStyle()
        val NoRings = ClPresenceStyle(halo = false, showOffline = false, decorations = false)
        /** What a subtree gets when nobody provides a style: ring-free (lists). */
        val Default = NoRings
    }
}
val LocalPresenceStyle = androidx.compose.runtime.compositionLocalOf { ClPresenceStyle.Default }

/**
 * The presence dot (or phone / controller glyph) on an avatar of [avatar] size, in its bottom-end corner, ringed in
 * [surface]. ui-4 (owner 2026-11-17: "the status dot is drawn BEHIND other UI"): split out of [ClAvatar] so a caller
 * that layers art OVER the avatar (an avatar decoration's front layer, ui/CosmeticArt `DecoratedAvatar`) draws the
 * dot LAST, on top of everything; `zIndex` keeps it above any later sibling in the same box.
 * On mobile it is desktop's `MobileStatusGlyph` ([ClMobileGlyph]) and the ring becomes a pill around it (desktop's
 * `rounded-full` ring around a glyph taller than wide), exactly like desktop.
 */
@Composable
fun androidx.compose.foundation.layout.BoxScope.ClPresenceBadge(avatar: Dp, status: ClPresence, surface: Color = Cl.Colors.deep, onMobile: Boolean = false, playing: Boolean = false) {
    val style = LocalPresenceStyle.current
    if (status == ClPresence.Offline && !style.showOffline) return
    val d = avatar.value
    val dot = if (d < 30) 8f else if (d >= 56) 16f else Cl.Geometry.PresenceDot.size
    val ring = if (!style.halo) 0f else if (d < 30) 2f else Cl.Geometry.PresenceDot.ring
    val inset = if (d < 30) (-1).dp else (-2).dp
    val mobile = onMobile && !playing && status != ClPresence.Offline
    val g = if (mobile) ClMobileGlyphGeometry.of(dot) else null
    val hostW = ((g?.w ?: dot) + ring * 2).dp
    val hostH = ((g?.h ?: dot) + ring * 2).dp
    // Without the halo the dot keeps its place: the ring's width moves into the inset.
    val shift = if (style.halo) inset else inset + (if (d < 30) 2f else Cl.Geometry.PresenceDot.ring).dp
    Box(
        Modifier.align(Alignment.BottomEnd).zIndex(1f).offset(-shift, -shift).size(hostW, hostH)
            .then(if (style.halo) Modifier.background(surface, RoundedCornerShape(50)) else Modifier),
        contentAlignment = Alignment.Center,
    ) {
        if (status == ClPresence.Online && !LocalReduceMotion.current && !mobile && style.halo) PresencePing(hostW)
        // Desktop `GameControllerIcon` (SOC-068): a controller while they are playing something (never for offline).
        if (playing && status != ClPresence.Offline) ClIcon(ClIcons.Gamepad, (dot + 3).dp, status.hereColor())
        // Desktop `MobileStatusGlyph`: a phone instead of the dot when they are on mobile (never for offline).
        else if (mobile) ClMobileGlyph(status, dot.dp)
        // The ring around the dot and the solid disc under its cut-outs are the same colour (desktop `--status-backing`).
        else ClStatusDot(status, dot.dp, backing = surface)
    }
}

/**
 * Desktop `MobileStatusGlyph` (components/MobileStatusGlyph.tsx) for a dot of [size]: a small phone filled with the status
 * colour (`statusDotColor`, the theme's dot colour) with a dark screen, a little narrower and taller than the dot it replaces.
 */
@Composable
fun ClMobileGlyph(status: ClPresence, size: Dp, modifier: Modifier = Modifier) {
    val g = ClMobileGlyphGeometry.of(size.value)
    val color = status.hereColor()
    androidx.compose.foundation.Canvas(modifier.size(g.w.dp, g.h.dp)) {
        val px = this.size.width / g.w
        drawRoundRect(color, cornerRadius = androidx.compose.ui.geometry.CornerRadius(g.radius * px))
        drawRoundRect(
            ClMobileGlyphGeometry.SCREEN,
            topLeft = androidx.compose.ui.geometry.Offset(g.inset * px, g.inset * px),
            size = androidx.compose.ui.geometry.Size((g.w - 2 * g.inset) * px, (g.h - 2 * g.inset - g.chin) * px),
            cornerRadius = androidx.compose.ui.geometry.CornerRadius(g.screenRadius * px),
        )
    }
}

/** Desktop `MobileStatusGlyph` geometry for a dot of `size` px (dp here), with desktop's integer rounding. */
data class ClMobileGlyphGeometry(val w: Float, val h: Float, val radius: Float, val inset: Float, val chin: Float, val screenRadius: Float) {
    companion object {
        /** The screen: `rgba(10, 15, 28, 0.78)` in every theme. */
        val SCREEN = Color(10, 15, 28, (0.78f * 255).toInt())
        private fun r(v: Float) = kotlin.math.floor(v + 0.5f)   // JS Math.round
        fun of(size: Float): ClMobileGlyphGeometry {
            val radius = maxOf(2f, r(size * 0.22f))
            val inset = maxOf(1f, r(size * 0.14f))
            return ClMobileGlyphGeometry(
                w = maxOf(6f, r(size * 0.8f)), h = maxOf(9f, r(size * 1.3f)), radius = radius, inset = inset,
                chin = maxOf(1f, r(size * 0.16f)), screenRadius = maxOf(1f, radius - inset),
            )
        }
    }
}

/**
 * The bare status dot, desktop `StatusDot` / `statusDotFill` (utils/userStatusModel.ts, 2f858c195 + 38dad3378) at any size.
 * Every status has its own SHAPE, so presence never relies on colour alone (desktop shows them to everyone, not a setting):
 *
 *   online   filled dot
 *   idle     crescent: the dot with a disc bitten out of its top right
 *   dnd      dot with a minus bar in the theme's `dot-hole` colour (black on Dark, white on Light)
 *   offline  ring (hollow dot)
 *
 * The crescent's bite and the ring's hole are NOT transparent: they show a solid [backing] disc, the colour of the surface
 * the avatar sits on (desktop `--status-backing`, `--cl-deep` when a context sets nothing), never the avatar picture under
 * the dot. Callers on another surface (a row, a card, a sheet, the top bar) pass that surface, the same colour as the ring
 * [ClPresenceBadge] paints around the dot. Use this everywhere a status dot is drawn so the shapes cannot drift apart again.
 */
@Composable
fun ClStatusDot(status: ClPresence, size: Dp, modifier: Modifier = Modifier, backing: Color = ClHere.Colors.deep) {
    val color = status.hereColor()
    val hole = ClHere.Colors.dotHole
    androidx.compose.foundation.Canvas(modifier.size(size)) {
        val r = this.size.minDimension / 2f
        val c = center
        val g = ClStatusDotGeometry
        when (clStatusShape(status)) {
            ClStatusShape.Dot -> drawCircle(color, r)
            ClStatusShape.Crescent -> {
                // The solid backing first, then the crescent as ONE path (dot minus bite): painting the bite over a full dot
                // left the dot's anti-aliased rim showing as a hairline around the bite.
                drawCircle(backing, r)
                val dotPath = androidx.compose.ui.graphics.Path().apply { addOval(androidx.compose.ui.geometry.Rect(c, r)) }
                val bite = androidx.compose.ui.graphics.Path().apply { addOval(androidx.compose.ui.geometry.Rect(androidx.compose.ui.geometry.Offset(c.x + r * g.BITE_DX, c.y + r * g.BITE_DY), r * g.BITE_R)) }
                drawPath(androidx.compose.ui.graphics.Path.combine(androidx.compose.ui.graphics.PathOperation.Difference, dotPath, bite), color)
            }
            ClStatusShape.Minus -> {
                drawCircle(color, r)
                val w = 2 * r * g.MINUS_W; val h = 2 * r * g.MINUS_H
                drawRect(hole, androidx.compose.ui.geometry.Offset(c.x - w / 2, c.y - h / 2), androidx.compose.ui.geometry.Size(w, h))
            }
            ClStatusShape.Ring -> {
                drawCircle(color, r)
                drawCircle(backing, r * g.RING_HOLE)
            }
        }
    }
}

/** Desktop `STATUS_CONFIG` labels (utils/userStatusModel.ts): what every status line and spoken status says. */
fun clPresenceLabel(status: ClPresence): String = when (status) {
    ClPresence.Online -> "Online"; ClPresence.Away -> "Idle"; ClPresence.Dnd -> "Do Not Disturb"; ClPresence.Offline -> "Offline"
}

/**
 * The profile card's presence line (desktop `ProfilePresence`): a 7 dp shaped status dot on [backing] (desktop
 * `.pcd-status-dot`, `--status-backing: var(--pcd-ring)`), the label in bold in the status colour, and "· on mobile";
 * [lastSeen] ("Last seen 3h ago") replaces all of it when they are offline and it is known.
 */
@Composable
fun ClPresenceLine(status: ClPresence, onMobile: Boolean, lastSeen: String?, backing: Color, modifier: Modifier = Modifier) {
    if (lastSeen != null) { ClText(lastSeen, Cl.Roles.caption, ClTone.Secondary, modifier = modifier); return }
    Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        ClStatusDot(status, 7.dp, backing = backing)   // profile surfaces only: they keep their rings
        ClText(clPresenceLabel(status), Cl.Roles.caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight(800)), color = status.hereColor())
        if (onMobile && status != ClPresence.Offline) ClText("· on mobile", Cl.Roles.caption, ClTone.Secondary)
    }
}

/** Desktop `StatusShape` (utils/userStatusModel.ts). */
enum class ClStatusShape { Dot, Crescent, Minus, Ring }

/** Desktop `statusShape`: idle = crescent, dnd = minus, offline = ring, online (and anything else) = the plain dot. */
fun clStatusShape(status: ClPresence): ClStatusShape = when (status) {
    ClPresence.Online -> ClStatusShape.Dot; ClPresence.Away -> ClStatusShape.Crescent
    ClPresence.Dnd -> ClStatusShape.Minus; ClPresence.Offline -> ClStatusShape.Ring
}

/**
 * THE one mapping from a presence string (`online` / `away` / `dnd` / `offline`, as the core and the server send it) to the
 * dot. Every presence dot in the app goes through this and [ClStatusDot] / [ClPresenceBadge]; anything unknown (an
 * "invisible", a missing value) is offline, as desktop's `normalizeStatus` does.
 */
fun clPresenceOf(status: String?): ClPresence = when (status) {
    "online" -> ClPresence.Online; "away" -> ClPresence.Away; "dnd" -> ClPresence.Dnd; else -> ClPresence.Offline
}

/**
 * Desktop `statusDotFill` geometry, in fractions of the dot's RADIUS r (MINUS_* of its diameter), taken at the midpoint of
 * each anti-aliased gradient stop:
 * - crescent `radial-gradient(ellipse 46% 46% at 72% 28%, transparent 0 94%, c 100%)`: the bite's centre is (72 %, 28 %) of
 *   the box = (+0.44 r, −0.44 r) from the dot's centre (top right, not mirrored in RTL, as desktop); its edge is 97 % of
 *   46 % of the diameter = 0.8924 r.
 * - ring `radial-gradient(circle closest-side, transparent 0 46%, c 52%)`: hole radius 0.49 r.
 * - minus `linear-gradient(hole, hole) 50% 50% / 64% 24% no-repeat`: a centred square-ended bar 64 % × 24 % of the box.
 */
object ClStatusDotGeometry {
    const val BITE_DX = 0.44f
    const val BITE_DY = -0.44f
    const val BITE_R = 0.8924f
    const val RING_HOLE = 0.49f
    const val MINUS_W = 0.64f
    const val MINUS_H = 0.24f

    /** What a point shows, for the tests: (dx, dy) from the dot's centre in units of r (y down). */
    enum class Layer { Outside, Colour, Backing, Hole }
    fun layerAt(shape: ClStatusShape, dx: Float, dy: Float): Layer {
        if (dx * dx + dy * dy > 1f) return Layer.Outside
        return when (shape) {
            ClStatusShape.Dot -> Layer.Colour
            ClStatusShape.Crescent -> { val bx = dx - BITE_DX; val by = dy - BITE_DY; if (bx * bx + by * by < BITE_R * BITE_R) Layer.Backing else Layer.Colour }
            ClStatusShape.Ring -> if (dx * dx + dy * dy < RING_HOLE * RING_HOLE) Layer.Backing else Layer.Colour
            ClStatusShape.Minus -> if (kotlin.math.abs(dx) <= MINUS_W && kotlin.math.abs(dy) <= MINUS_H) Layer.Hole else Layer.Colour
        }
    }
}

/**
 * The online dot's expanding ring (cl-ping). Bounded to three pings each time the avatar appears or its
 * page is uncovered (design/Ambient.kt), then still — an endless ping on every online avatar in a list
 * kept the window drawing at 60 fps. Progress is read in the draw phase only: no recomposition per frame.
 */
@Composable
private fun PresencePing(host: Dp) {
    val ping = rememberAmbientLoop(Cl.Timings.ping.toInt(), LinearEasing, cycles = 3)
    val full = Cl.Geometry.PresenceDot.size + Cl.Geometry.PresenceDot.ring * 2
    Box(Modifier.size(host).graphicsLayer {
        val t = ping.value / 0.7f
        if (ping.value <= 0f || t >= 1f) { alpha = 0f; return@graphicsLayer }
        val e = 1 - (1 - t) * (1 - t)
        val s = 1 + (e * 7f * 2) / full
        scaleX = s; scaleY = s; alpha = 1f - e
    }.background(Color(0x734ADE80), CircleShape))
}

// ── badges, chips, labels ───────────────────────────────────────────────────────────────

enum class ClBadgeTone(val fill: Color, val label: Color) {
    Mention(Cl.Colors.flash, Cl.Colors.onFlash), Unread(Cl.Colors.flash, Cl.Colors.onFlash), Warm(Cl.Colors.glow, Cl.Colors.onGlow), Accent(Cl.Colors.lume, Cl.Colors.onLume),
}

@Composable
fun ClBadge(count: Int, tone: ClBadgeTone = ClBadgeTone.Unread, max: Int = 99, dot: Boolean = false) {
    if (count <= 0 && !dot) return
    if (dot) {
        Box(Modifier.size(8.dp).background(tone.fill, CircleShape)); return
    }
    // The number rolls up / down when it changes.
    Box(
        Modifier.heightIn(min = Cl.Controls.Badge.height.dp).widthIn(min = Cl.Controls.Badge.minWidth.dp)
            .background(tone.fill, CircleShape).padding(horizontal = Cl.Controls.Badge.paddingH.dp),
        contentAlignment = Alignment.Center,
    ) { ClRolling(count.coerceAtMost(max + 1)) { n -> ClText(if (n > max) "$max+" else "$n", Cl.Roles.badge, color = tone.label) } }
}

enum class ClChipTone { Neutral, Accent, Careful, Warm, Ok }

private fun rgba(r: Int, g: Int, b: Int, a: Float) = Color(r, g, b, (a * 255).toInt())
private fun chipPaint(t: ClChipTone, selected: Boolean?): Triple<Color, Color, Color> {
    val base = when (t) {
        ClChipTone.Neutral -> Triple(rgba(255, 255, 255, .04f), Cl.Colors.border, Cl.Colors.muted)
        ClChipTone.Accent -> Triple(Cl.Colors.lumeTint, rgba(37, 224, 200, .30f), Cl.Colors.lume)
        ClChipTone.Careful -> Triple(Cl.Colors.flashTint, rgba(255, 107, 94, .30f), Cl.Colors.flash)
        ClChipTone.Warm -> Triple(rgba(255, 201, 77, .12f), rgba(255, 201, 77, .30f), Cl.Colors.glow)
        ClChipTone.Ok -> Triple(rgba(74, 222, 128, .12f), rgba(74, 222, 128, .30f), Cl.Colors.ok)
    }
    return when (selected) {
        null -> base
        true -> when (t) {
            ClChipTone.Neutral, ClChipTone.Accent -> Triple(rgba(37, 224, 200, .16f), rgba(37, 224, 200, .62f), Cl.Colors.lume)
            ClChipTone.Careful -> Triple(rgba(255, 107, 94, .16f), rgba(255, 107, 94, .62f), Cl.Colors.flash)
            ClChipTone.Warm -> Triple(rgba(255, 201, 77, .16f), rgba(255, 201, 77, .62f), Cl.Colors.glow)
            ClChipTone.Ok -> Triple(rgba(74, 222, 128, .16f), rgba(74, 222, 128, .62f), Cl.Colors.ok)
        }
        false -> Triple(
            rgba(255, 255, 255, .04f),
            when (t) {
                ClChipTone.Neutral -> Cl.Colors.border
                ClChipTone.Accent -> rgba(37, 224, 200, .18f)
                ClChipTone.Careful -> rgba(255, 107, 94, .20f)
                ClChipTone.Warm -> rgba(255, 201, 77, .18f)
                ClChipTone.Ok -> rgba(74, 222, 128, .18f)
            },
            Cl.Colors.muted,
        )
    }
}

@Composable
fun ClChip(label: String, tone: ClChipTone = ClChipTone.Neutral, selected: Boolean? = null, icon: ClIconData? = null, onClick: (() -> Unit)? = null, leading: (@Composable () -> Unit)? = null) {
    val (fill, border, fg) = chipPaint(tone, selected)
    Row(
        Modifier.background(fill, CircleShape).border(Cl.Borders.hairlineWidth.dp, border, CircleShape)
            .then(if (onClick != null) Modifier.clickable(remember { MutableInteractionSource() }, null, role = Role.Button, onClick = onClick) else Modifier)
            .padding(horizontal = 13.dp, vertical = 5.dp),
        horizontalArrangement = Arrangement.spacedBy((Cl.Spacing.xs + 2).dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) ClIcon(icon, 13.dp, fg)
        leading?.invoke()
        ClText(label, Cl.Roles.chip, color = fg, uppercase = true)
    }
}

/** `ClSectionLabel` — uppercase, letter-spaced, accent or tertiary. */
@Composable
fun ClSectionLabel(text: String, tone: ClTone = ClTone.Tertiary, padded: Boolean = true) {
    ClText(
        text, Cl.Roles.sectionLabel, tone, uppercase = true,
        modifier = Modifier.semantics { heading() }.then(if (padded) Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 4.dp) else Modifier),
    )
}

@Composable
fun ClDivider(label: String? = null) {
    if (label == null) {
        Box(Modifier.fillMaxWidth().height(Cl.Borders.hairlineWidth.dp).background(Cl.Colors.border)); return
    }
    Row(Modifier.padding(vertical = Cl.Spacing.sm.dp), horizontalArrangement = Arrangement.spacedBy(Cl.Spacing.md.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).height(Cl.Borders.hairlineWidth.dp).background(Cl.Colors.border))
        ClText(label, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
        Box(Modifier.weight(1f).height(Cl.Borders.hairlineWidth.dp).background(Cl.Colors.border))
    }
}

// ── rows, empty states, bars ────────────────────────────────────────────────────────────

/** `ClListRow` — 60 pt row: leading (avatar/icon), title + sub, trailing meta/badge. */
@Composable
fun ClListRow(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    meta: String? = null,
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    displayTitle: Boolean = false,
    active: Boolean = false,
    selected: Boolean = false,
    compact: Boolean = false,
    badge: Int = 0,
    dim: Boolean = false,
    destructive: Boolean = false,
    chevron: Boolean? = null,
    onClick: (() -> Unit)? = null,
) {
    val titleTone = if (destructive) ClTone.Careful else if (selected) ClTone.Accent else if (dim) ClTone.Secondary else ClTone.Body
    val g = Cl.Geometry.Row
    Box(modifier) {
        Row(
            Modifier.fillMaxWidth()
                .background(if (active) Cl.Colors.surface else if (selected) rgba(37, 224, 200, 0.10f) else Color.Transparent, RoundedCornerShape(Cl.Radii.row.dp))
                .then(if (onClick != null) Modifier.clickable(remember { MutableInteractionSource() }, null, onClick = onClick) else Modifier)
                .heightIn(min = (if (compact) g.minHeightCompact else g.minHeight).dp)
                .padding(horizontal = g.paddingH.dp, vertical = (if (compact) g.paddingVCompact else g.paddingV).dp),
            horizontalArrangement = Arrangement.spacedBy(g.gap.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            leading?.invoke()
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                ClText(title, if (displayTitle) Cl.Roles.rowTitleDisplay else Cl.Roles.rowTitle, titleTone, maxLines = 1)
                if (subtitle != null) ClText(subtitle, Cl.Roles.rowSub, ClTone.Tertiary, maxLines = 1)
            }
            if (meta != null || trailing != null || badge > 0) {
                Column(horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    if (meta != null) ClText(meta, Cl.Roles.rowMeta, ClTone.Tertiary)
                    if (badge > 0) ClBadge(badge)
                    trailing?.invoke()
                }
            }
            if (chevron ?: (onClick != null)) ClIcon(ClIcons.ChevronRight, 18.dp, Cl.Colors.faint)
        }
        if (active) {
            Box(Modifier.align(Alignment.CenterStart).offset(x = Cl.Geometry.Row.ActiveBar.left.dp).size(Cl.Geometry.Row.ActiveBar.width.dp, Cl.Geometry.Row.ActiveBar.height.dp).background(Cl.Colors.lume, CircleShape))
        }
    }
}

/** `ClEmptyState` — a mark, a title, a line of copy, an optional action. */
@Composable
fun ClEmptyState(title: String, body: String? = null, mark: (@Composable () -> Unit)? = null, action: (@Composable () -> Unit)? = null) {
    Column(Modifier.fillMaxWidth().padding(horizontal = Cl.Spacing.xxl.dp, vertical = 40.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        if (mark != null) { mark(); Spacer(Modifier.height(14.dp)) }
        ClText(title, Cl.Roles.emptyTitle, ClTone.Body, align = TextAlign.Center, modifier = Modifier.semantics { heading() })
        if (body != null) ClText(body, Cl.Roles.caption, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.padding(top = 6.dp).widthIn(max = 320.dp))
        if (action != null) { Spacer(Modifier.height(Cl.Spacing.lg.dp)); action() }
    }
}

/** `ClTopBar` — back button, title + subtitle, right slot; hairline underneath. */
@Composable
fun ClTopBar(title: String, subtitle: String? = null, onBack: (() -> Unit)? = null, right: (@Composable () -> Unit)? = null, onTitleClick: (() -> Unit)? = null, titleTrailing: (@Composable () -> Unit)? = null, titleLeading: (@Composable () -> Unit)? = null) {
    Column(Modifier.background(Cl.Colors.abyss)) {
        Row(
            // profile-polish #7: 4 dp above / 6 dp below (was 10 / 10) — the bar sits right under the status bar.
            Modifier.statusBarsPadding().fillMaxWidth().heightIn(min = Cl.Geometry.TopBar.minHeight.dp).padding(start = 6.dp, end = 8.dp, top = 4.dp, bottom = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (onBack != null) ClIconButton(ClIcons.Back, onBack, "Back")
            // dm-status: the leading picture (a DM's avatar with its presence dot) sits INSIDE the title's tap target, so
            // avatar + name + chevron are one control (desktop's DM header: the avatar/name block opens the profile).
            Row(
                Modifier.weight(1f).then(if (onTitleClick != null) Modifier.clip(RoundedCornerShape(8.dp)).clickable(onClick = onTitleClick) else Modifier).padding(start = if (onBack == null) 8.dp else 0.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                titleLeading?.invoke()
                Column(Modifier.weight(1f)) {
                    if (titleTrailing != null) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        ClText(title, Cl.Roles.topBarTitle, ClTone.Body, maxLines = 1, modifier = Modifier.weight(1f, fill = false).semantics { heading() })
                        titleTrailing()
                    } else ClText(title, Cl.Roles.topBarTitle, ClTone.Body, maxLines = 1, modifier = Modifier.semantics { heading() })
                    if (subtitle != null) ClText(subtitle, Cl.Roles.spaceSub, ClTone.Tertiary, maxLines = if (titleTrailing != null) 1 else 3)
                }
            }
            right?.invoke()
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
    }
}

// ── fields ──────────────────────────────────────────────────────────────────────────────

/**
 * `ClInput` — label, 13-radius field, helper/error/note line. Focus turns the border and label
 * lume and inhales a soft lume glow (450 ms); an error turns them flash.
 */
@Composable
fun ClInput(
    value: String,
    onChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    label: String? = null,
    placeholder: String? = null,
    helper: String? = null,
    error: String? = null,
    note: String? = null,
    secure: Boolean = false,
    enabled: Boolean = true,
    keyboard: KeyboardType = KeyboardType.Text,
    /** The keyboard's action key (Next / Done / Go) and what it does. */
    imeAction: androidx.compose.ui.text.input.ImeAction = androidx.compose.ui.text.input.ImeAction.Default,
    onImeAction: (() -> Unit)? = null,
    /** Autofill hint (email, password, new password, one-time code…). */
    autofill: androidx.compose.ui.autofill.ContentType? = null,
    capitalization: androidx.compose.ui.text.input.KeyboardCapitalization = androidx.compose.ui.text.input.KeyboardCapitalization.None,
    autoCorrect: Boolean = !secure && keyboard == KeyboardType.Text,
) {
    val clK = clHere   // call-popups-dark: island palette inside a dark island, else the theme
    var focused by remember { mutableStateOf(false) }
    var revealed by remember { mutableStateOf(false) }
    val settle by animateFloatAsState(if (focused) 1f else 0f, tween(Cl.Timings.focusIn.toInt(), easing = ClEase.decelerate), label = "focus")
    val shape = RoundedCornerShape(Cl.Controls.Input.radius.dp)
    val labelTone = if (error != null) ClTone.Careful else if (focused) ClTone.Accent else ClTone.Secondary
    Column(modifier.alpha(if (enabled) 1f else 0.6f).keepVisibleWhenFocused(focused), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (label != null) ClText(label, Cl.Roles.fieldLabel, labelTone)
        Row(
            Modifier.fillMaxWidth()
                .glow(clK.tokens.glowLumeSoft, 14.dp, Cl.Controls.Input.radius.dp, settle)
                .background(clK.tokens.colorsSurface, shape)
                .border(Cl.Borders.hairlineWidth.dp, if (error != null) clK.tokens.colorsFlash else if (focused) clK.tokens.colorsLume else clK.tokens.colorsBorder, shape)
                .heightIn(min = Cl.Controls.minTouchTargetCompact.dp)
                .padding(start = Cl.Controls.Input.paddingH.dp, end = Cl.Spacing.xs.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.weight(1f).padding(vertical = Cl.Controls.Input.paddingV.dp)) {
                if (value.isEmpty() && placeholder != null) ClText(placeholder, Cl.Roles.fieldInput, ClTone.Tertiary, maxLines = 1)
                BasicTextField(
                    value, onChange,
                    enabled = enabled,
                    singleLine = true,
                    textStyle = Cl.Roles.fieldInput.rn().copy(color = clK.tokens.colorsText),
                    cursorBrush = SolidColor(clK.tokens.colorsLume),
                    visualTransformation = if (secure && !revealed) PasswordVisualTransformation() else VisualTransformation.None,
                    keyboardOptions = KeyboardOptions(keyboardType = if (secure) KeyboardType.Password else keyboard, imeAction = imeAction, capitalization = capitalization, autoCorrectEnabled = autoCorrect),
                    keyboardActions = androidx.compose.foundation.text.KeyboardActions(onAny = { onImeAction?.invoke() ?: defaultKeyboardAction(imeAction) }),
                    modifier = Modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused }
                        // a11y baseline: TalkBack names the field by its label (it heard a bare "Edit box") and hears the error.
                        .semantics { (label ?: placeholder)?.let { contentDescription = it }; error?.let { msg -> this.error(msg) } }
                        .then(if (autofill != null) Modifier.semantics { contentType = autofill } else Modifier),
                )
            }
            // Not a focus stop: the keyboard's Next must go to the next FIELD, not to this eye.
            if (secure) ClIconButton(if (revealed) ClIcons.Hide else ClIcons.Reveal, { revealed = !revealed }, if (revealed) "Hide" else "Show", Modifier.size(36.dp).focusProperties { canFocus = false })
        }
        val message = error ?: note ?: helper
        if (message != null) ClText(message, Cl.Roles.fieldNote, if (error != null) ClTone.Careful else if (note != null) ClTone.Accent else ClTone.Tertiary)
    }
}

/** `ClSearchField` — 44 pt, search glyph inset 13, lume border + glow on focus. */
@Composable
fun ClSearchField(value: String, onChange: (String) -> Unit, placeholder: String, modifier: Modifier = Modifier, onClick: (() -> Unit)? = null, clearable: Boolean = false) {
    var focused by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(Cl.Radii.search.dp)
    val g = Cl.Geometry.Search
    Box(
        modifier.fillMaxWidth()
            .glow(Cl.Glow.lumeSoft, 14.dp, Cl.Radii.search.dp, if (focused) 1f else 0f)
            .background(Cl.Colors.surface, shape)
            .border(1.5.dp, if (focused) Cl.Colors.lume else Cl.Colors.border, shape)
            .then(if (onClick != null) Modifier.clickable(remember { MutableInteractionSource() }, null, onClick = onClick) else Modifier)
            .heightIn(min = g.minHeight.dp),
        contentAlignment = Alignment.CenterStart,
    ) {
        ClIcon(ClIcons.Search, 16.dp, Cl.Colors.faint, modifier = Modifier.offset(x = (g.iconInset - 1.5f).dp))
        val showClear = clearable && onClick == null && value.isNotEmpty()
        Box(Modifier.padding(start = (g.paddingLeft - 1.5f).dp, end = if (showClear) 44.dp else 14.dp)) {
            if (value.isEmpty()) ClText(placeholder, Cl.Roles.search, ClTone.Tertiary, maxLines = 1)
            if (onClick == null) BasicTextField(
                value, onChange, singleLine = true,
                textStyle = Cl.Roles.search.rn().copy(color = Cl.Colors.text),
                cursorBrush = SolidColor(Cl.Colors.lume),
                modifier = Modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused }.semantics { contentDescription = placeholder },
            )
        }
        // dm-status (friend pickers): an "×" clears the query (desktop ClSearch's clear). Opt-in so other search fields are unchanged.
        if (showClear) ClIconButton(ClIcons.Close, { onChange("") }, "Clear search", modifier = Modifier.align(Alignment.CenterEnd))
    }
}
