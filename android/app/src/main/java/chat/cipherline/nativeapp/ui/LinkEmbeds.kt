package chat.cipherline.nativeapp.ui

import android.annotation.SuppressLint
import androidx.annotation.OptIn
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.PlayerView
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.ImageGuard
import chat.cipherline.nativeapp.design.A11y
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTheme
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.bright
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EmbedImageFfi
import uniffi.cl_ffi.LinkEmbedFfi

/*
 * Link embeds (desktop 2026-11-23, monorepo staging-int-2026-11-23-s @ ece717be4: components/embeds/,
 * styles/sender-embeds.css, link-embeds.css, post-embeds.css; docs/plans/embeds.md §10 owner look).
 *
 * Everything a SENDER-built card shows came from the encrypted message and was validated by the core
 * (cl_sync::link_embeds, same rules as desktop sanitizeLinkEmbeds) against the links THIS reader found in the text.
 * Drawing contacts nobody but Cipherline's own storage (the picture: inline, or the encrypted attachment). Text is plain
 * text, never markup. Videos / players reach their provider only after the user presses play, through the core's guarded
 * media stream (video files) or a sandboxed WebView whose URL the core builds from the validated id (players).
 */

/** Settings → Appearance → Link previews → "Compact embeds" (desktop embedPrefs; this device only). */
object EmbedPrefs {
    var compact by mutableStateOf(false)
        private set
    fun reload() { compact = runCatching { Core.engine.compactEmbeds() }.getOrDefault(false) }
    fun choose(on: Boolean) {
        runCatching { Core.engine.setSetting("appearance.compact_embeds", on.toString()) }
        compact = on
    }
}

/** One player at a time per screen (desktop embedPlayback.ts): starting another returns the previous to its card. */
object EmbedPlayback {
    var current by mutableStateOf<String?>(null)
}

private val CardShape = RoundedCornerShape(16.dp)
private val PicShape = RoundedCornerShape(10.dp)
private val MaxCard = 460.dp

/** The decoded preview picture of a sender's embed (inline or our own encrypted attachment), or null; `failed` = draw without. */
private class EmbedPic(val bitmap: ImageBitmap?, val failed: Boolean)

private val picCache = android.util.LruCache<String, ImageBitmap>(48)

@Composable
private fun rememberEmbedPic(img: EmbedImageFfi?, maxSide: Int = 1024): EmbedPic {
    if (img == null) return EmbedPic(null, false)
    var state by remember(img.key) { mutableStateOf(picCache.get(img.key)?.let { EmbedPic(it, false) } ?: EmbedPic(null, false)) }
    LaunchedEffect(img.key) {
        if (state.bitmap != null) return@LaunchedEffect
        val bmp = runCatching {
            withContext(Dispatchers.IO) {
                val bytes = Core.engine.embedImage(img.json)
                ImageGuard.decode(bytes, maxSide)?.asImageBitmap()
            }
        }.getOrNull()
        if (bmp != null) picCache.put(img.key, bmp)
        state = EmbedPic(bmp, bmp == null)
    }
    return state
}

private fun formatClock(totalSeconds: Double): String {
    val s = totalSeconds.toLong().coerceAtLeast(0)
    val h = s / 3600; val m = (s % 3600) / 60; val ss = s % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, ss) else "%d:%02d".format(m, ss)
}

/** WCAG relative luminance of a validated `#rrggbb`. */
private fun luminance(hex: String): Double {
    val c = listOf(1, 3, 5).map { hex.substring(it, it + 2).toInt(16) / 255.0 }.map { if (it <= 0.03928) it / 12.92 else Math.pow((it + 0.055) / 1.055, 2.4) }
    return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

private fun embedHex(hex: String?): Color? = hex?.takeIf { it.length == 7 && it[0] == '#' }?.let { runCatching { Color(android.graphics.Color.parseColor(it)) }.getOrNull() }

/** The card surface (desktop .cl-se): deep panel; dark = a 6 % hairline, light = no outline, a soft warm shadow. */
private fun Modifier.embedSurface(glow: Color?, shape: RoundedCornerShape = CardShape, glowOn: Boolean = true): Modifier {
    val light = ClTheme.palette.isLight
    val base = if (light) this.shadow(6.dp, shape, ambientColor = Color(0x22301A00), spotColor = Color(0x22301A00)) else this
    val g = glow ?: Cl.Colors.lume
    return base.clip(shape).background(Cl.Colors.deep)
        .then(if (light) Modifier else Modifier.border(1.dp, Cl.Colors.bright.copy(alpha = 0.06f), shape))
        .then(if (glowOn) Modifier.drawBehind {
            // The page's colour as a faint corner light (12 %), never a bar.
            drawRect(Brush.radialGradient(listOf(g.copy(alpha = 0.12f), Color.Transparent), center = Offset.Zero, radius = size.maxDimension * 0.75f))
        } else Modifier)
}

/** A letter badge in the page's colour: never a favicon request. */
@Composable
private fun SiteMark(label: String, color: String?, size: Dp = 16.dp, icon: ImageBitmap? = null, letter: String? = null) {
    // The site's icon (sender-fetched, inside the message; never loaded from the site) on a small white plate in both themes
    // (favicons are drawn for a light tab); without one, or when it will not decode, the letter in the page's colour.
    if (icon != null) {
        Box(Modifier.size(size).clip(RoundedCornerShape(if (size > 20.dp) 9.dp else 5.dp)).background(Color.White).padding(if (size > 20.dp) 4.dp else 1.dp)) {
            Image(icon, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
        }
        return
    }
    val ch = letter ?: label.trim().firstOrNull()?.uppercaseChar()?.toString() ?: "•"
    val bg = embedHex(color) ?: Cl.Colors.raise
    val ink = when { color == null -> Cl.Colors.text; luminance(color) > 0.45 -> Color(0xFF10131C); else -> Color.White }
    Box(Modifier.size(size).clip(RoundedCornerShape(if (size > 20.dp) 8.dp else 5.dp)).background(bg), contentAlignment = Alignment.Center) {
        androidx.compose.material3.Text(ch, color = ink, style = TextStyle(fontWeight = FontWeight(900), fontSize = (size.value * 0.62f).sp, lineHeight = (size.value * 0.7f).sp))
    }
}

@Composable
private fun SitePill(label: String, color: String?, glass: Boolean = false, icon: ImageBitmap? = null, letter: String? = null) {
    Row(
        Modifier.clip(RoundedCornerShape(50)).background(if (glass) Color(0x9E080C1A) else Cl.Colors.bright.copy(alpha = 0.06f)).padding(start = 3.dp, end = 10.dp, top = 2.dp, bottom = 2.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        SiteMark(label, color, icon = icon, letter = letter)
        val pillStyle = TextStyle(fontFamily = Cl.Roles.label.fontFamily, fontWeight = FontWeight(800), fontSize = 11.5.sp, lineHeight = 18.sp)
        if (glass) MediaText(label, pillStyle) else ClText(label, pillStyle, color = Cl.Colors.muted, maxLines = 1)
    }
}

/** White text ON A PICTURE / dark chip: always white (ClText maps white to the theme's ink in light themes). */
@Composable
private fun MediaText(text: String, style: TextStyle, modifier: Modifier = Modifier) {
    androidx.compose.material3.Text(text, modifier, color = Color.White, style = style, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
}

private val TitleStyle get() = Cl.Roles.rowTitleDisplay.copy(fontWeight = FontWeight(600), fontSize = 15.sp, lineHeight = 19.sp)
private val DescStyle get() = Cl.Roles.caption.copy(fontSize = 13.sp, lineHeight = 18.5.sp)
private val BylineStyle get() = Cl.Roles.rowMeta.copy(fontSize = 12.sp)

@Composable
private fun TitleLink(text: String, url: String, lines: Int, style: TextStyle = TitleStyle) {
    val ctx = LocalContext.current
    ClText(text, style, ClTone.Body, maxLines = lines, modifier = Modifier.semantics { role = Role.Button; contentDescription = "$text. Opens the link." }.clickable { openExternalLink(ctx, url) })
}

/** Desktop SenderEmbed: one validated sender-built preview, drawn by its display kind. */
@Composable
fun SenderEmbed(e: LinkEmbedFfi, onLongPress: () -> Unit) {
    val compact = EmbedPrefs.compact
    when (e.display) {
        "youtube" -> YouTubeClip(e.url, e.playerId ?: return, e.startS, e.short, compact, sender = e)
        "frame" -> FrameClip(e.url, e.playerProvider ?: return, e.playerId ?: return, compact, e)
        "video" -> VideoClip(e.url, compact, e)
        // 2026-11-24 (desktop embeds-media-everywhere): a GIF-like loop on any site (or its copy), a picture / GIF at its real size, KLIPY's GIF.
        "gif" -> VideoClip(e.url, compact, e, gifLoop = true, autoLoad = e.gifAuto)
        "image" -> SenderImage(e)
        "klipy" -> KlipyGifMessage(uniffi.cl_ffi.KlipyGifFfi("link", uniffi.cl_ffi.KlipyMediaFfi(e.mediaUrl ?: return, e.mediaWidth ?: 240u, e.mediaHeight ?: 180u, "image/gif"), null), onLongPress)
        "post" -> PostEmbedCard(e, compact)
        else -> WebEmbedCard(e, compact)
    }
}

/** Desktop SenderEmbed `image`: the picture / GIF at its real size; the sender's copy when there is one, else the file under the auto-load rule. */
@Composable
private fun SenderImage(e: LinkEmbedFfi) {
    val pic = rememberEmbedPic(e.thumb?.takeIf { !it.designed })
    ImageLinkEmbed(e.url, e.gifAuto, mediaUrl = e.mediaUrl ?: e.url, poster = pic.bitmap, copyFile = e.mediaFile, copyMime = e.mediaMime, gifHint = e.mediaMime == "image/gif" || e.mediaAnimated)
}

// ── web cards (Tile / Island / Ambient) ──────────────────────────────────────────────────────────────────────────────

/** Desktop WebEmbedCard: wide picture → Tile (compact) / Island (expanded); square → Ambient; none / failed → Tile with a letter well. */
@Composable
fun WebEmbedCard(e: LinkEmbedFfi, compact: Boolean) {
    val pic = rememberEmbedPic(e.thumb)
    // A card's author_icon is the SITE's icon (sender-fetched favicon, re-encoded, inside the message); failed = the letter.
    val icon = rememberEmbedPic(if (e.kind == "card") e.authorIcon else null, 128).bitmap
    val t = e.thumb
    val site0 = e.site ?: e.host
    // Always a picture (desktop 2026-11-24, embeds-always-thumb): no picture, or one that is gone / refused, = the DESIGNED
    // card picture drawn here from the embed's own text and the site icon already in the message. No request.
    val noPicture = t == null || pic.failed
    val designed = if (noPicture) rememberDesignedPicture(site0, e.color, play = false, icon = icon) else null
    val picture = if (noPicture) designed else pic.bitmap
    val shape = when { noPicture -> if (designed != null) "wide" else "none"; t!!.width.toFloat() / t.height.toFloat() >= 1.3f -> "wide"; else -> "square" }
    // The picture at its REAL shape where the layout allows (§11): hero / wide tile 1.3..2.4, Ambient's thumbnail 0.75..1.6 at
    // about the same area. A designed picture keeps its 16:9 drawing.
    val realAspect = if (!noPicture && t != null && t.width > 0u && t.height > 0u) t.width.toFloat() / t.height.toFloat() else null
    val wideAspect = realAspect?.coerceIn(1.3f, 2.4f) ?: (16f / 9f)
    val ambAspect = realAspect?.coerceIn(0.75f, 1.6f) ?: 1f
    // Tap a real picture (the page's own, a snapshot) to enlarge it; a designed picture is not a picture of anything.
    var viewing by remember(e.url) { mutableStateOf(false) }
    val openable = !noPicture && t?.designed != true && pic.bitmap != null
    val enlarge = if (openable) Modifier.semantics { role = Role.Button; contentDescription = "Enlarge the picture of ${e.title ?: e.host}" }.clickable { viewing = true } else Modifier
    if (viewing) pic.bitmap?.let { b -> EmbedPictureViewer(b) { viewing = false } }
    // Owner 2026-11-23 (page snapshots: every page card has a picture): expanded = Island for a wide picture; compact = the
    // Ambient card for wide pictures too; the no-picture Tile only for pages the sender could not show.
    val style = when (shape) { "wide" -> if (compact) "ambient" else "island"; "square" -> "ambient"; else -> "tile" }
    val site = site0
    // The MINIMAL card: no title of its own, so the host is the title and the path stands in for a description.
    val title = e.title ?: e.host
    val showPill = !e.minimal || !site.equals(e.host, ignoreCase = true)
    val byline = listOfNotNull(e.author, e.tag).joinToString(" · ")
    val glow = embedHex(e.color)
    val mod = Modifier.widthIn(max = MaxCard).fillMaxWidth().semantics(mergeDescendants = false) {}
    when (style) {
        "island" -> Column(mod.embedSurface(glow)) {
            // The picture at its own shape between 16:9 (a page snapshot, the YouTube player's size) and 1.91:1.
            Box(Modifier.padding(start = 8.dp, end = 8.dp, top = 8.dp).fillMaxWidth().aspectRatio(wideAspect).clip(PicShape).background(Cl.Colors.bright.copy(alpha = 0.06f)).then(enlarge)) {
                picture?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
                Box(Modifier.padding(8.dp)) { SitePill(site, e.color, glass = true, icon = icon, letter = e.siteLetter) }
            }
            Column(Modifier.padding(start = 14.dp, end = 14.dp, top = 11.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                TitleLink(title, e.url, 2, TitleStyle.copy(fontSize = 17.sp, lineHeight = 22.sp))
                e.description?.let { ClText(it, DescStyle, ClTone.Secondary, maxLines = 3) }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ClText(byline, BylineStyle, ClTone.Tertiary, maxLines = 1, modifier = Modifier.weight(1f))
                    ClText(e.host, BylineStyle.copy(fontWeight = FontWeight(600)), ClTone.Tertiary, maxLines = 1, modifier = Modifier.padding(start = 8.dp).widthIn(max = 180.dp))
                }
            }
        }
        "ambient" -> Box(mod.embedSurface(glow, glowOn = false)) {
            // The picture blurred into the card's light, under a 90 % veil (text keeps its contrast whatever the picture).
            picture?.let { Image(it, null, Modifier.matchParentSize().blur(36.dp), contentScale = ContentScale.Crop) }
            Box(Modifier.matchParentSize().background(Cl.Colors.deep.copy(alpha = 0.9f)))
            Row(Modifier.padding(start = 14.dp, end = 12.dp, top = 12.dp, bottom = 12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                    SitePill(site, e.color, icon = icon, letter = e.siteLetter)
                    TitleLink(title, e.url, 2)
                    e.description?.let { ClText(it, DescStyle, ClTone.Secondary, maxLines = 3) }
                    if (byline.isNotEmpty()) ClText(byline, BylineStyle, ClTone.Secondary, maxLines = 1)
                }
                // Any shape from 3:4 to 1.6:1 at about a 72 dp square's area.
                val f = Math.sqrt(ambAspect.toDouble()).toFloat()
                Box(Modifier.padding(top = 2.dp).size((72f * f).dp, (72f / f).dp).shadow(6.dp, PicShape).clip(PicShape).background(Cl.Colors.bright.copy(alpha = 0.06f)).then(enlarge)) {
                    picture?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
                }
            }
        }
        else -> Row(mod.embedSurface(glow).padding(8.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = if (e.minimal) Alignment.CenterVertically else Alignment.Top) {
            if (shape == "none") {
                val g = glow ?: Cl.Colors.lume
                Box(Modifier.size(48.dp).clip(RoundedCornerShape(14.dp)).background(g.copy(alpha = 0.14f).compositeOver(Cl.Colors.surface)), contentAlignment = Alignment.Center) {
                    SiteMark(site, e.color, if (icon != null) 32.dp else 28.dp, icon = icon, letter = e.siteLetter)
                }
            } else {
                // Narrow width (desktop's 118 px picture at ≤ 420 px).
                Box(Modifier.width(118.dp).aspectRatio(if (shape == "wide") wideAspect else 1f).clip(PicShape).background(Cl.Colors.bright.copy(alpha = 0.06f)).then(enlarge)) {
                    picture?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
                }
            }
            Column(Modifier.weight(1f).padding(top = 2.dp, bottom = 2.dp, end = 4.dp), verticalArrangement = Arrangement.spacedBy(if (e.minimal) 3.dp else 5.dp)) {
                if (showPill) SitePill(site, e.color, icon = icon, letter = e.siteLetter)
                TitleLink(title, e.url, 2)
                e.description?.let { ClText(it, DescStyle, ClTone.Secondary, maxLines = 2) }
                if (e.pathLabel.isNotEmpty()) ClText(e.pathLabel, Cl.Roles.mono.copy(fontSize = 12.sp, lineHeight = 16.sp), ClTone.Tertiary, maxLines = 1)
                if (byline.isNotEmpty()) ClText(byline, BylineStyle, ClTone.Tertiary, maxLines = 1)
            }
        }
    }
}

private fun Color.compositeOver(bg: Color): Color {
    val a = alpha
    return Color(red * a + bg.red * (1 - a), green * a + bg.green * (1 - a), blue * a + bg.blue * (1 - a), 1f)
}

// ── the clip card (YouTube, clip pages, video files, Twitch / TikTok) ─────────────────────────────────────────────────

/** Generic site badge for a video card: never the site's real favicon. */
@Composable
private fun VideoSitePill(label: String) {
    Row(Modifier.clip(RoundedCornerShape(50)).background(Cl.Colors.bright.copy(alpha = 0.06f)).padding(start = 3.dp, end = 10.dp, top = 2.dp, bottom = 2.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Box(Modifier.size(16.dp).clip(RoundedCornerShape(4.5.dp)).background(Cl.Colors.raise), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Play, 9.dp, Cl.Colors.text) }
        ClText(label, TextStyle(fontFamily = Cl.Roles.label.fontFamily, fontWeight = FontWeight(800), fontSize = 11.5.sp, lineHeight = 18.sp), color = Cl.Colors.muted, maxLines = 1)
    }
}

@Composable
private fun Tag(text: String) {
    ClText(text, Cl.Roles.rowMeta.copy(fontWeight = FontWeight(800)), ClTone.Secondary, maxLines = 1,
        modifier = Modifier.clip(RoundedCornerShape(50)).background(Cl.Colors.bright.copy(alpha = 0.08f)).padding(horizontal = 8.dp, vertical = 2.dp))
}

@Composable
private fun PlayButton(label: String, busy: Boolean, onPlay: () -> Unit, size: Dp = 48.dp) {
    Box(
        Modifier.size(56.dp).semantics { role = Role.Button; contentDescription = label }.clickable(enabled = !busy, onClick = onPlay),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(size).clip(CircleShape).background(Color(0x99000000)).border(1.5.dp, Color.White.copy(alpha = 0.55f), CircleShape), contentAlignment = Alignment.Center) {
            if (busy) androidx.compose.material3.CircularProgressIndicator(Modifier.size(20.dp), color = Color.White, strokeWidth = 2.dp)
            else androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) { ClIcon(ClIcons.Play, 20.dp, Color.White) }   // on a dark disc: always white
        }
    }
}

@Composable
private fun DurationBadge(text: String, modifier: Modifier) {
    MediaText(text, Cl.Roles.monoSm.copy(fontWeight = FontWeight(700)), modifier = modifier.padding(6.dp).clip(RoundedCornerShape(6.dp)).background(Color(0xB3000000)).padding(horizontal = 6.dp, vertical = 1.dp))
}

/**
 * Desktop ClipCard (2026-11-24, embeds-media-sizing: size follows the media, round-4 direction C "reel").
 *   expanded idle   no surrounding card: the poster IS the embed, at the media's own shape (mediaBox, expanded caps). The site
 *                   pill and the duration sit at the top over the picture; the title and tags / author over a bottom gradient.
 *                   Tapping anywhere but the title plays.
 *   playing         (both layouts) the player at the same width, and a caption strip under it (title, site, tags, author,
 *                   Open on …, Collapse in compact) so nothing of ours lies on the player's own controls.
 *   compact idle    the clip-card row: the thumbnail in the media's own shape (compact-thumb caps; a 9:16 clip is a tall
 *                   84 × 150 thumbnail), the site pill, title (3 lines when portrait) and tags beside it.
 * Always a picture: with no thumbnail (or one that is still decrypting: nothing meanwhile) the designed poster is drawn here.
 * Nothing streams before the press: `player` is composed only while playing.
 */
@Composable
private fun ClipCard(
    key: String, url: String, compact: Boolean, host: String, site: String, title: String, tags: List<String>, byline: List<String>,
    thumb: ImageBitmap?, duration: String?, playLabel: String, aspect: Float, busy: Boolean, error: String?,
    onPlay: () -> Unit, onCollapse: () -> Unit, playing: Boolean,
    color: String? = null, thumbLoading: Boolean = false, aspectKnown: Boolean = true, minWidth: Float = 0f,
    player: @Composable () -> Unit,
) {
    val ctx = LocalContext.current
    val open = !compact || playing
    // A thumbnail that decodes to one flat colour / near-black (Medal's black first frame) is no picture.
    val real = thumb?.takeIf { t -> !remember(t) { looksFlat(t) } }
    // A message with no size at all: the decoded thumbnail's natural shape.
    val shape = if (!aspectKnown && real != null && real.height > 0) (real.width.toFloat() / real.height.toFloat()).coerceIn(0.45f, 2.4f) else aspect
    val box = remember(shape, minWidth) { uniffi.cl_ffi.embedMediaBox(shape.toDouble(), "expanded", minWidth.toDouble()) }
    val thumbBox = remember(shape) { uniffi.cl_ffi.embedMediaBox(shape.toDouble(), "compactThumb", 0.0) }
    val portrait = shape < 0.98f
    val by = byline.filter { it.isNotEmpty() }.joinToString(" · ")
    val designed = if (real == null && !thumbLoading) rememberDesignedPicture(site, color, play = true, icon = null) else null
    val picture = real ?: designed
    @Composable fun Pictures() {
        picture?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop); Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.18f))) }
    }
    @Composable fun ErrorBox() = Column(Modifier.padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        ClText(error ?: "", Cl.Roles.caption, ClTone.Careful)
        ClText("Open in browser", Cl.Roles.rowMeta.copy(fontWeight = FontWeight(800)), ClTone.Accent, modifier = Modifier.clip(RoundedCornerShape(50)).clickable { openExternalLink(ctx, url) }.background(Cl.Colors.bright.copy(alpha = 0.06f)).padding(horizontal = 12.dp, vertical = 8.dp))
    }
    if (!open) {
        // Compact idle: the clip-card row, the thumbnail in the media's own shape.
        Row(Modifier.widthIn(max = MaxCard).fillMaxWidth().embedSurface(embedHex(color), glowOn = color != null).padding(8.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.width(thumbBox[0].toFloat().dp).aspectRatio((thumbBox[0] / thumbBox[1]).toFloat()).clip(PicShape).background(Color.Black)
                .clickable(enabled = !busy && error == null, onClick = onPlay), contentAlignment = Alignment.Center) {
                Pictures()
                if (error == null) PlayButton(playLabel, busy, onPlay, size = if (portrait) 40.dp else 48.dp)
                duration?.let { DurationBadge(it, Modifier.align(Alignment.BottomEnd)) }
            }
            Column(Modifier.weight(1f).padding(top = 2.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                VideoSitePill(site)
                TitleLink(title, url, if (portrait) 3 else 2)
                if (error != null) ErrorBox() else if (tags.isNotEmpty() || by.isNotEmpty()) Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    tags.forEach { Tag(it) }
                    if (by.isNotEmpty()) ClText(by, BylineStyle, ClTone.Tertiary, maxLines = 1)
                }
            }
        }
        return
    }
    // The reel: exactly as wide as the media (the chat column caps it further, keeping the shape).
    Column(Modifier.widthIn(max = box[0].toFloat().dp).fillMaxWidth()) {
        Box(Modifier.fillMaxWidth().aspectRatio((box[0] / box[1]).toFloat()).clip(if (playing) RoundedCornerShape(topStart = 14.dp, topEnd = 14.dp) else RoundedCornerShape(14.dp)).background(Color.Black)
            .then(if (!playing) Modifier.clickable(enabled = !busy && error == null, onClick = onPlay) else Modifier)) {
            if (playing) player() else {
                Pictures()
                if (error == null) Box(Modifier.align(Alignment.Center)) { PlayButton(playLabel, busy, onPlay) }
                // Top: the site pill (glass) and the duration.
                Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Row(Modifier.clip(RoundedCornerShape(50)).background(Color(0x9E080C1A)).padding(start = 3.dp, end = 10.dp, top = 2.dp, bottom = 2.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Box(Modifier.size(16.dp).clip(RoundedCornerShape(4.5.dp)).background(Color.White.copy(alpha = 0.18f)), contentAlignment = Alignment.Center) {
                            androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) { ClIcon(ClIcons.Play, 9.dp, Color.White) }
                        }
                        MediaText(site, TextStyle(fontFamily = Cl.Roles.label.fontFamily, fontWeight = FontWeight(800), fontSize = 11.5.sp, lineHeight = 18.sp))
                    }
                    Spacer(Modifier.weight(1f))
                    duration?.let { MediaText(it, Cl.Roles.monoSm.copy(fontWeight = FontWeight(700)), modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(Color(0xB3000000)).padding(horizontal = 6.dp, vertical = 1.dp)) }
                }
                if (error != null) Box(Modifier.align(Alignment.Center).padding(12.dp).clip(RoundedCornerShape(12.dp)).background(Cl.Colors.deep.copy(alpha = 0.92f)).padding(10.dp)) { ErrorBox() }
                else Column(Modifier.align(Alignment.BottomStart).fillMaxWidth()
                    .background(Brush.verticalGradient(listOf(Color.Transparent, Color(0xD9000000))))
                    .padding(start = 12.dp, end = 12.dp, top = 28.dp, bottom = 10.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    androidx.compose.material3.Text(title, color = Color.White, style = TitleStyle, maxLines = 2, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                        modifier = Modifier.semantics { role = Role.Button; contentDescription = "$title. Opens the link." }.clickable { openExternalLink(ctx, url) })
                    val cap = (tags + listOf(by)).filter { it.isNotEmpty() }.joinToString(" · ")
                    if (cap.isNotEmpty()) MediaText(cap, BylineStyle)
                }
            }
        }
        if (playing) Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(bottomStart = 14.dp, bottomEnd = 14.dp)).background(Cl.Colors.deep).padding(start = 10.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                TitleLink(title, url, 1)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    VideoSitePill(site)
                    tags.forEach { Tag(it) }
                    if (by.isNotEmpty()) ClText(by, BylineStyle, ClTone.Tertiary, maxLines = 1)
                }
            }
            Box(Modifier.size(48.dp).semantics { role = Role.Button; contentDescription = "Open on $host" }.clickable { openExternalLink(ctx, url) }, contentAlignment = Alignment.Center) {
                Box(Modifier.size(34.dp).clip(RoundedCornerShape(10.dp)).background(Cl.Colors.bright.copy(alpha = 0.06f)), contentAlignment = Alignment.Center) { ClIcon(ClIcons.External, 16.dp, Cl.Colors.muted) }
            }
            if (compact) Box(Modifier.size(48.dp).semantics { role = Role.Button; contentDescription = "Collapse player" }.clickable(onClick = onCollapse), contentAlignment = Alignment.Center) {
                Box(Modifier.size(34.dp).clip(RoundedCornerShape(10.dp)).background(Cl.Colors.bright.copy(alpha = 0.06f)), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Minimize, 16.dp, Cl.Colors.muted) }
            }
        }
    }
}

/** Desktop isFlatPicture over a 32 × 18 sample: one flat colour (luma σ < 6), near-black (mean < 14) or near-white (> 245). */
internal fun looksFlat(img: ImageBitmap): Boolean = runCatching {
    val small = android.graphics.Bitmap.createScaledBitmap(img.asAndroidBitmap().copy(android.graphics.Bitmap.Config.ARGB_8888, false), 32, 18, true)
    val px = IntArray(32 * 18); small.getPixels(px, 0, 32, 0, 0, 32, 18)
    var sum = 0.0; var sq = 0.0
    for (c in px) { val y = 0.2126 * ((c shr 16) and 255) + 0.7152 * ((c shr 8) and 255) + 0.0722 * (c and 255); sum += y; sq += y * y }
    val mean = sum / px.size; val std = Math.sqrt(maxOf(0.0, sq / px.size - mean * mean))
    std < 6 || mean < 14 || mean > 245
}.getOrDefault(false)

// ── the designed picture (desktop designedThumb.ts: "always a thumbnail") ──────────────────────────────────────────────

private val designedCache = android.util.LruCache<String, ImageBitmap>(32)

/**
 * The designed card picture, drawn HERE from the embed's own text (and, on a card, the site icon already decrypted from the
 * message): the accent sunk into a deep neutral, a faint big letter, the icon on a white plate (or the letter on the accent),
 * the site's name. 640 × 360, the same geometry as desktop. `play` = a video poster (tile and name at the lower left).
 * No request of any kind.
 */
@Composable
internal fun rememberDesignedPicture(label: String, color: String?, play: Boolean, icon: ImageBitmap?): ImageBitmap? {
    val k = "$label|${color ?: ""}|$play|${icon?.hashCode() ?: 0}"
    return remember(k) { designedCache.get(k) ?: runCatching { drawDesigned(label, color, play, icon) }.getOrNull()?.also { designedCache.put(k, it) } }
}

private fun drawDesigned(label: String, color: String?, play: Boolean, icon: ImageBitmap?): ImageBitmap {
    val w = 640f; val h = 360f
    val c = uniffi.cl_ffi.embedDesignedColours(label, color)
    val (accent, bg, ink, letter) = listOf(c[0], c[1], c[2], c[3])
    val bmp = android.graphics.Bitmap.createBitmap(w.toInt(), h.toInt(), android.graphics.Bitmap.Config.ARGB_8888)
    val cv = android.graphics.Canvas(bmp)
    val p = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
    val bold = android.graphics.Typeface.create(android.graphics.Typeface.DEFAULT, android.graphics.Typeface.BOLD)
    p.color = android.graphics.Color.parseColor(bg); cv.drawRect(0f, 0f, w, h, p)
    // A large faint letter for texture (right, bleeding off the edge).
    p.color = android.graphics.Color.parseColor(accent); p.alpha = (0.1f * 255).toInt(); p.typeface = bold; p.textSize = Math.round(h * 1.15f).toFloat(); p.textAlign = android.graphics.Paint.Align.RIGHT
    cv.drawText(letter, w + h * 0.08f, h * 1.02f, p)
    p.alpha = 255
    val tile = Math.round(h * (if (play) 0.2f else 0.3f)).toFloat()
    val fontPx = Math.round(h * (if (play) 0.07f else 0.075f)).toFloat()
    val tx = if (play) Math.round(h * 0.09f).toFloat() else Math.round((w - tile) / 2).toFloat()
    val ty = if (play) Math.round(h - h * 0.09f - tile).toFloat() else Math.round(h * 0.38f - tile / 2).toFloat()
    val r = Math.round(tile * 0.24f).toFloat()
    p.color = if (icon != null) android.graphics.Color.WHITE else android.graphics.Color.parseColor(accent)
    cv.drawRoundRect(tx, ty, tx + tile, ty + tile, r, r, p)
    if (icon != null) {
        val inner = Math.round(tile * 0.62f).toFloat()
        val l = tx + (tile - inner) / 2; val t = ty + (tile - inner) / 2
        cv.drawBitmap(icon.asAndroidBitmap(), null, android.graphics.RectF(l, t, l + inner, t + inner), android.graphics.Paint(android.graphics.Paint.FILTER_BITMAP_FLAG))
    } else {
        p.color = android.graphics.Color.parseColor(ink); p.textSize = Math.round(tile * 0.56f).toFloat(); p.textAlign = android.graphics.Paint.Align.CENTER
        val fm = p.fontMetrics
        cv.drawText(letter, tx + tile / 2, ty + tile / 2 + tile * 0.03f - (fm.ascent + fm.descent) / 2, p)
    }
    // The site's name.
    p.color = android.graphics.Color.argb((0.88f * 255).toInt(), 255, 255, 255); p.textSize = fontPx
    val name0 = label.trim().removePrefix("www.").removePrefix("WWW.").ifEmpty { letter }
    fun fit(text: String, max: Float): String {
        if (p.measureText(text) <= max) return text
        var s = text
        while (s.length > 1 && p.measureText("$s…") > max) s = s.dropLast(1)
        return "$s…"
    }
    val fm = p.fontMetrics
    if (play) {
        p.textAlign = android.graphics.Paint.Align.LEFT
        val x = tx + tile + Math.round(h * 0.045f)
        cv.drawText(fit(name0, w - x - h * 0.09f), x, ty + tile / 2 - (fm.ascent + fm.descent) / 2, p)
    } else {
        p.textAlign = android.graphics.Paint.Align.CENTER
        cv.drawText(fit(name0, w * 0.8f), w / 2, ty + tile + h * 0.13f - (fm.ascent + fm.descent) / 2, p)
    }
    return bmp.asImageBitmap()
}

// ── YouTube ──────────────────────────────────────────────────────────────────────────────────────────────────────────

/**
 * Desktop YouTubeEmbed: the clip card; the youtube-nocookie player mounts only on play, at the link's `?t=`, a Short is 9:16.
 * With the sender's preview nothing is fetched for the card. Without it (a link from an older client) the poster
 * (img.youtube.com) and title (YouTube oEmbed) come through the core's guarded fetch, and not at all under "Never".
 */
@Composable
fun YouTubeClip(url: String, id: String, start: UInt, short: Boolean, compact: Boolean, sender: LinkEmbedFfi? = null) {
    val key = "yt:$url"
    val playing = EmbedPlayback.current == key
    val senderPic = rememberEmbedPic(sender?.thumb)
    var remote by remember(id) { mutableStateOf<ImageBitmap?>(null) }
    var meta by remember(id) { mutableStateOf<List<String>?>(null) }
    LaunchedEffect(id, sender == null) {
        if (sender != null) return@LaunchedEffect
        val allow = runCatching { Core.engine.imageAutoLoad() != "never" }.getOrDefault(false)
        if (!allow) return@LaunchedEffect
        remote = runCatching { withContext(Dispatchers.IO) { ImageGuard.decode(Core.engine.youtubeThumbnail(id), 1280)?.asImageBitmap() } }.getOrNull()
        meta = runCatching { Core.engine.youtubeMeta(id) }.getOrNull()
    }
    val title = sender?.title ?: meta?.getOrNull(0)
    val author = sender?.author ?: meta?.getOrNull(1) ?: ""
    ClipCard(
        key, url, compact, "youtube.com", "YouTube", title ?: "YouTube video", if (short) listOf("Short") else emptyList(),
        listOf(author, if (start > 0u) "Starts at ${formatClock(start.toDouble())}" else ""),
        if (sender != null) senderPic.bitmap else remote, null, if (title != null) "Play YouTube video: $title" else "Play YouTube video",
        if (short) 9f / 16f else 16f / 9f, false, null, onPlay = { EmbedPlayback.current = key }, onCollapse = { if (playing) EmbedPlayback.current = null }, playing = playing,
        color = sender?.color, thumbLoading = sender?.thumb != null && senderPic.bitmap == null && !senderPic.failed,
    ) {
        val src = remember(id, start) { runCatching { Core.engine.embedPlayerUrl("youtube", id, start, "cipherline.chat") }.getOrNull() }
        if (src != null) EmbedWebPlayer(src, referer = "https://cipherline.chat/", allow = LinkGuard::youtubeNavigationAllowed)
    }
}

// ── Twitch / TikTok ──────────────────────────────────────────────────────────────────────────────────────────────────

/** Desktop FramePlayerEmbed: the clip card; the provider's own player (URL built by the core from the validated id) on play. */
@Composable
fun FrameClip(url: String, provider: String, id: String, compact: Boolean, sender: LinkEmbedFfi?) {
    val key = "fr:$url"
    val playing = EmbedPlayback.current == key
    val thumb = rememberEmbedPic(sender?.thumb)
    val icon = rememberEmbedPic(if (sender?.thumb == null) sender?.authorIcon else null)
    val (site, host, noun0) = if (provider == "twitch") Triple("Twitch", "twitch.tv", "Twitch video") else Triple("TikTok", "tiktok.com", "TikTok video")
    val channel = provider == "twitch" && id.startsWith("channel:")
    val noun = when { provider == "twitch" && id.startsWith("clip:") -> "Twitch clip"; channel -> "Twitch channel"; else -> noun0 }
    val title = sender?.title ?: noun
    val handle = sender?.authorHandle?.takeIf { it != "@${sender.author}" } ?: ""
    val src = remember(provider, id) { runCatching { Core.engine.embedPlayerUrl(provider, id, 0u, "cipherline.chat") }.getOrNull() }
    // The box's shape (desktop §11): a TikTok or a Twitch clip has the video's own shape (media size, else its non-designed
    // thumbnail's; TikTok usually 9:16). A Twitch video / channel is Twitch's 16:9 player whatever the picture.
    val providerAspect = if (provider == "tiktok") 9.0 / 16.0 else 16.0 / 9.0
    val shape = remember(sender, provider, id) {
        if (provider == "tiktok" || id.startsWith("clip:")) uniffi.cl_ffi.embedPickAspect(
            sender?.mediaWidth?.toDouble() ?: 0.0, sender?.mediaHeight?.toDouble() ?: 0.0,
            sender?.thumb?.width?.toDouble() ?: 0.0, sender?.thumb?.height?.toDouble() ?: 0.0, sender?.thumb?.designed == true, 0.0, providerAspect)
        else uniffi.cl_ffi.embedPickAspect(0.0, 0.0, 0.0, 0.0, false, providerAspect, 0.0)
    }
    ClipCard(
        key, url, compact, host, site, title, listOfNotNull(sender?.tag), listOf(sender?.author ?: "", handle), thumb.bitmap ?: icon.bitmap, null,
        if (channel) "Watch ${sender?.author ?: "this channel"} on Twitch" else "Play $noun: $title",
        shape[0].toFloat(), false, if (playing && src == null) "This $site player can't open here." else null,
        onPlay = { EmbedPlayback.current = key }, onCollapse = { if (playing) EmbedPlayback.current = null }, playing = playing && src != null,
        color = sender?.color, aspectKnown = shape[1] > 0.5,
        thumbLoading = (sender?.thumb != null && thumb.bitmap == null && !thumb.failed) || (sender?.thumb == null && sender?.authorIcon != null && icon.bitmap == null && !icon.failed),
        // TikTok's own player needs 252 dp for its control bar (desktop mediaSize.ts).
        minWidth = if (provider == "tiktok") 252f else 0f,
    ) {
        // The provider's player page itself (URL built by the core from the validated id), with the same scheme+host Referer as
        // YouTube's (an iframe inside a local page rendered black in the Android WebView: seen live 2026-11-23).
        EmbedWebPlayer(src, referer = "https://cipherline.chat/", allow = { u -> frameHostAllowed(provider, u) })
    }
}

private fun frameHostAllowed(provider: String, url: String): Boolean {
    val u = runCatching { android.net.Uri.parse(url) }.getOrNull() ?: return false
    if (u.scheme != "https") return false
    val h = u.host?.lowercase() ?: return false
    return if (provider == "twitch") h == "twitch.tv" || h.endsWith(".twitch.tv") || h.endsWith(".ttvnw.net") || h.endsWith(".jtvnw.net")
    else h == "tiktok.com" || h.endsWith(".tiktok.com") || h.endsWith(".tiktokcdn.com") || h.endsWith(".tiktokv.com")
}

/**
 * The provider's player in a sandboxed WebView, created only after the press (desktop: an iframe on click). No file /
 * content access, no popups opened by script; a navigation off the provider goes nowhere (links out use the browser).
 * Fullscreen is the whole screen (desktop round 3), through the player's own fullscreen button.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
private fun EmbedWebPlayer(src: String?, html: String? = null, referer: String? = null, allow: (String) -> Boolean) {
    var full by remember { mutableStateOf<android.view.View?>(null) }
    var fullCb by remember { mutableStateOf<android.webkit.WebChromeClient.CustomViewCallback?>(null) }
    // No page-snapshot proxy override may be in force while this WebView exists (security audit N-04; PageSnapshot.kt).
    if (!rememberWebViewClear()) { Box(Modifier.fillMaxSize().background(Color.Black)); return }
    AndroidView(
        modifier = Modifier.fillMaxSize(),
        factory = { c ->
            android.webkit.WebView(c).apply {
                // Security review PRIV-09: non-persistent, like iOS's `WKWebsiteDataStore.nonPersistent()`: this player gets a profile of its own
                // (cookies, storage, cache) that is deleted when it closes, so a provider cookie never outlives the play or crosses accounts.
                // Without multi-profile support the shared jar is emptied when the player closes instead (see onRelease).
                if (androidx.webkit.WebViewFeature.isFeatureSupported(androidx.webkit.WebViewFeature.MULTI_PROFILE)) {
                    val name = "cl-embed-" + java.util.UUID.randomUUID()
                    if (runCatching { androidx.webkit.WebViewCompat.setProfile(this, name) }.isSuccess) tag = name
                }
                setBackgroundColor(android.graphics.Color.BLACK)
                settings.javaScriptEnabled = true
                settings.mediaPlaybackRequiresUserGesture = false
                settings.domStorageEnabled = true
                settings.allowFileAccess = false
                settings.allowContentAccess = false
                settings.javaScriptCanOpenWindowsAutomatically = false
                settings.setSupportMultipleWindows(false)
                android.webkit.CookieManager.getInstance().setAcceptThirdPartyCookies(this, false)
                webChromeClient = object : android.webkit.WebChromeClient() {
                    override fun onShowCustomView(view: android.view.View, callback: CustomViewCallback) { full = view; fullCb = callback }
                    override fun onHideCustomView() { full = null; fullCb = null }
                }
                webViewClient = object : android.webkit.WebViewClient() {
                    override fun shouldOverrideUrlLoading(v: android.webkit.WebView, r: android.webkit.WebResourceRequest): Boolean = !(r.isForMainFrame && allow(r.url.toString()) || !r.isForMainFrame)
                }
                if (html != null) loadDataWithBaseURL("https://cipherline.chat/", html, "text/html", "utf-8", null)
                else if (src != null) loadUrl(src, referer?.let { mapOf("Referer" to it) } ?: emptyMap())
            }
        },
        onRelease = {
            val profile = it.tag as? String
            it.stopLoading(); it.loadUrl("about:blank"); it.destroy()
            // The profile can only be deleted once no WebView uses it (destroy() above); the fallback empties the shared jar.
            if (profile != null) runCatching { androidx.webkit.ProfileStore.getInstance().deleteProfile(profile) } else EmbedWebData.clearShared()
        },
    )
    full?.let { v ->
        Dialog(onDismissRequest = { fullCb?.onCustomViewHidden(); full = null }, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
            FullscreenWindow()
            AndroidView({ (v.parent as? android.view.ViewGroup)?.removeView(v); v }, Modifier.fillMaxSize().background(Color.Black))
        }
    }
}

/** The dialog's window goes edge to edge with the system bars hidden: real fullscreen. */
@Composable
private fun FullscreenWindow() {
    val view = androidx.compose.ui.platform.LocalView.current
    DisposableEffect(view) {
        val w = (view.parent as? androidx.compose.ui.window.DialogWindowProvider)?.window
        w?.setLayout(android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.MATCH_PARENT)
        w?.let { androidx.core.view.WindowCompat.getInsetsController(it, it.decorView).apply { hide(androidx.core.view.WindowInsetsCompat.Type.systemBars()); systemBarsBehavior = androidx.core.view.WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE } }
        onDispose {}
    }
}

// ── video files and clip pages ───────────────────────────────────────────────────────────────────────────────────────

/** Desktop VideoLinkEmbed (+ GifLoopEmbed): a clip page / video file. Played only on the press, pulled through the core. */
@Composable
fun VideoClip(url: String, compact: Boolean, sender: LinkEmbedFfi?, localSite: String? = null, localHost: String? = null, gifLoop: Boolean = false, autoLoad: Boolean = false) {
    val loop = gifLoop || sender?.gifLoop == true
    if (loop) { GifLoop(url, compact, sender, autoLoad || sender?.gifAuto == true); return }
    val key = "v:$url"
    val playing = EmbedPlayback.current == key
    val scope = rememberCoroutineScope()
    val pic = rememberEmbedPic(sender?.thumb)
    var src by remember(url) { mutableStateOf<String?>(null) }
    var busy by remember(url) { mutableStateOf(false) }
    var error by remember(url) { mutableStateOf<String?>(null) }
    var triedFresh by remember(url) { mutableStateOf(false) }
    val host = sender?.host ?: localHost ?: ""
    val site = sender?.clipProvider ?: localSite?.takeIf { it.isNotEmpty() } ?: host
    val fileName = remember(url) { runCatching { android.net.Uri.parse(url).lastPathSegment }.getOrNull()?.take(80) }
    val title = sender?.title ?: if (sender?.clipProvider == null && localSite.isNullOrEmpty()) fileName ?: "Video" else "$site clip"
    fun start(fresh: Boolean) {
        busy = true; error = null
        scope.launch {
            // The sender's COPY (an expiring link): decrypted from Cipherline's storage, played from memory; no linked host is contacted.
            val copy = sender?.mediaFile
            val r = runCatching { if (copy != null) Core.engine.playEmbedCopy(copy, sender?.mediaMime ?: "video/mp4") else Core.engine.playEmbedMedia(url, sender?.mediaUrl, fresh) }
            busy = false
            r.onSuccess { src = it; EmbedPlayback.current = key }.onFailure { error = "This video can't be played here."; if (EmbedPlayback.current == key) EmbedPlayback.current = null }
        }
    }
    LaunchedEffect(playing) { if (!playing) src = null }
    // The video's own shape: the sender's media size, else its (non-designed) thumbnail's, else the decoded thumbnail's natural
    // size (ClipCard), else 16:9; the file's real size replaces it once known (play).
    val initial = remember(sender) { uniffi.cl_ffi.embedPickAspect(
        sender?.mediaWidth?.toDouble() ?: 0.0, sender?.mediaHeight?.toDouble() ?: 0.0,
        sender?.thumb?.width?.toDouble() ?: 0.0, sender?.thumb?.height?.toDouble() ?: 0.0, sender?.thumb?.designed == true, 0.0, 0.0) }
    var learned by remember(url) { mutableStateOf<Float?>(null) }
    val aspect = learned ?: initial[0].toFloat()
    ClipCard(
        key, url, compact, host, site, title, listOfNotNull(sender?.tag), listOf(sender?.author ?: ""), pic.bitmap, sender?.durationS?.let { formatClock(it) },
        "Play video: $title", aspect, busy, error,
        onPlay = { start(false) }, onCollapse = { if (playing) EmbedPlayback.current = null }, playing = playing && src != null,
        color = sender?.color, aspectKnown = learned != null || initial[1] > 0.5,
        thumbLoading = sender?.thumb != null && pic.bitmap == null && !pic.failed,
    ) {
        EmbedVideoPlayer(src!!, muted = sender?.mediaNoAudio == true, loop = false, controls = true,
            onSize = { w, h -> if (w > 0 && h > 0) learned = (w.toFloat() / h.toFloat()).coerceIn(0.45f, 2.4f) }) {
            // A sender's signed file URL that expired (Medal: ~6.5 h): read the clip page now, once.
            if (!triedFresh && sender?.mediaFile == null && sender?.mediaUrl != null && sender.clipProvider != null) { triedFresh = true; src = null; start(true) }
            else { error = "This video can't be played here."; EmbedPlayback.current = null }
        }
    }
}

/** A GIF published as a muted loop (Tenor / GIPHY / Imgur .gifv, X GIF): frameless, sized like the app's GIFs, plays under the GIF rules. */
@Composable
private fun GifLoop(url: String, compact: Boolean, sender: LinkEmbedFfi?, autoLoad: Boolean) {
    // Desktop GifLoopEmbed (2026-11-23 fixes): a GIF host's link is a GIF — muted loop, no player chrome, frameless, at its REAL
    // shape (the sender's media width / height, else the file's once it loads), inside the GIF box; the GIF rules apply.
    val scope = rememberCoroutineScope()
    var src by remember(url) { mutableStateOf<String?>(null) }
    var failed by remember(url) { mutableStateOf(false) }
    val pic = rememberEmbedPic(sender?.thumb)
    val box = if (compact) 240.dp to 180.dp else 400.dp to 300.dp
    val known = sender?.let { s -> s.mediaWidth?.let { w -> s.mediaHeight?.let { h -> w.toFloat() / h.toFloat() } } }
    var measured by remember(url) { mutableStateOf<Float?>(null) }
    val aspect = (measured ?: known ?: sender?.thumb?.let { it.width.toFloat() / it.height.toFloat() } ?: (4f / 3f)).coerceIn(0.3f, 4f)
    val w = minOf(box.first, box.second * aspect)
    val playing = A11y.legacyAutoplayGifs && !A11y.reduced
    var triedPage by remember(url) { mutableStateOf(false) }
    // The sender's file first (no page read); only if it is refused / expired, the page once (desktop GifLoopEmbed).
    val copy = sender?.mediaFile
    fun load(fresh: Boolean = false) { scope.launch { runCatching { if (copy != null) Core.engine.playEmbedCopy(copy, sender?.mediaMime ?: "video/mp4") else Core.engine.playEmbedMedia(url, sender?.mediaUrl, fresh) }.onSuccess { src = it; failed = false }.onFailure { failed = true } } }
    fun fail() { if (!triedPage && copy == null && sender?.mediaUrl != null && sender.clipProvider != null) { triedPage = true; src = null; load(true) } else failed = true }
    LaunchedEffect(url, autoLoad) { if (autoLoad && src == null) load() }
    // gif-freeze: one ExoPlayer (a hardware decoder + a thread) per loop, unbounded, was a thread of Tenor links = a hung or killed app. At most
    // AnimationGuard.MAX_PLAYING loops / GIFs move at once across the chat (a tap always plays); the rest keep the poster + the "GIF" tag.
    // Nothing moves while the app is in the background or the page is covered (rememberAmbientActive).
    val ambient = chat.cipherline.nativeapp.design.rememberAmbientActive()
    var manual by remember(url) { mutableStateOf(false) }
    Box(Modifier.width(w).aspectRatio(aspect).clip(PicShape).background(Cl.Colors.bright.copy(alpha = 0.05f)), contentAlignment = Alignment.Center) {
        val s = src
        // A poster on screen or the loop playing is a rendered picture (desktop GifLoopEmbed marks itself rendered).
        if ((s != null && !failed) || pic.bitmap != null) { val row = EmbedRendered.LocalRow.current; LaunchedEffect(Unit) { EmbedRendered.mark("$row|$url") } }
        val granted = rememberPlayingSlot(s != null && !failed, manual)
        if (s != null && !failed && granted) {
            EmbedVideoPlayer(s, muted = true, loop = true, controls = false, play = playing && ambient, onSize = { vw, vh -> if (known == null && vw > 0 && vh > 0) measured = vw.toFloat() / vh.toFloat() }) { fail() }
        } else if (s != null && !failed) {
            pic.bitmap?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
            Box(Modifier.fillMaxSize().clickable { manual = true })
        } else {
            pic.bitmap?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
            Column(Modifier.clip(RoundedCornerShape(10.dp)).clickable { failed = false; load() }.padding(12.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                ClIcon(ClIcons.Image, 18.dp, Cl.Colors.muted)
                ClText(if (failed) "Couldn't load this GIF. Tap to retry." else "Load GIF", Cl.Roles.caption, ClTone.Secondary)
            }
        }
        // The "GIF" tag only while it is not moving (frozen by the animated-images setting / Reduce Motion, or not loaded).
        if (s == null || failed || !playing || !granted) MediaText("GIF", Cl.Roles.badge, modifier = Modifier.align(Alignment.BottomStart).padding(6.dp).clip(RoundedCornerShape(5.dp)).background(Color(0x99000000)).padding(horizontal = 5.dp, vertical = 2.dp))
    }
}

/** ExoPlayer on a core `clmedia://` handle; released when it leaves the screen. */
@OptIn(UnstableApi::class)
@Composable
private fun EmbedVideoPlayer(src: String, muted: Boolean, loop: Boolean, controls: Boolean, play: Boolean = true, onSize: (Int, Int) -> Unit = { _, _ -> }, onError: () -> Unit) {
    val ctx = LocalContext.current
    val player = remember(src) {
        // Every byte through the core (EmbedMediaSource: clmedia:// only), never a socket the player opens itself.
        ExoPlayer.Builder(ctx).setMediaSourceFactory(androidx.media3.exoplayer.source.DefaultMediaSourceFactory(EmbedMediaSource.Factory())).build().apply {
            setMediaItem(MediaItem.fromUri(src))
            repeatMode = if (loop) Player.REPEAT_MODE_ONE else Player.REPEAT_MODE_OFF
            volume = if (muted) 0f else 1f
            prepare()
        }
    }
    LaunchedEffect(player, play) { player.playWhenReady = play }
    var full by remember { mutableStateOf(false) }
    DisposableEffect(player) {
        val l = object : Player.Listener {
            override fun onPlayerError(error: PlaybackException) { onError() }
            override fun onVideoSizeChanged(videoSize: androidx.media3.common.VideoSize) { onSize(videoSize.width, videoSize.height) }
        }
        player.addListener(l)
        onDispose { player.removeListener(l); player.release() }
    }
    if (!full) AndroidView(
        factory = { c -> PlayerView(c).apply { useController = controls; this.player = player; setShowNextButton(false); setShowPreviousButton(false); if (controls) setFullscreenButtonClickListener { full = true } else resizeMode = androidx.media3.ui.AspectRatioFrameLayout.RESIZE_MODE_ZOOM; setShutterBackgroundColor(android.graphics.Color.TRANSPARENT) } },
        update = { it.player = player },
        modifier = Modifier.fillMaxSize().background(Color.Black),
    ) else Box(Modifier.fillMaxSize().background(Color.Black))
    if (full) Dialog(onDismissRequest = { full = false }, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        FullscreenWindow()
        AndroidView(
            factory = { c -> PlayerView(c).apply { useController = true; this.player = player; setFullscreenButtonState(true); setFullscreenButtonClickListener { full = false } } },
            modifier = Modifier.fillMaxSize().background(Color.Black),
        )
    }
}

// ── X / Reddit posts ─────────────────────────────────────────────────────────────────────────────────────────────────

private fun compactCount(n: Long): String = when {
    kotlin.math.abs(n) >= 1_000_000 -> "%.1fM".format(n / 1_000_000.0).replace(".0M", "M")
    kotlin.math.abs(n) >= 10_000 -> "${n / 1000}K"
    kotlin.math.abs(n) >= 1_000 -> "%.1fK".format(n / 1000.0).replace(".0K", "K")
    else -> n.toString()
}

private fun postDate(iso: String): String? = runCatching {
    java.time.format.DateTimeFormatter.ofPattern("MMM d, yyyy, h:mm a").format(java.time.Instant.parse(iso).atZone(java.time.ZoneId.systemDefault()))
}.getOrNull()

/** Desktop PostEmbedCard: an X tweet / Reddit post from the sender's preview; media blurred for NSFW / spoiler until tapped. */
@Composable
fun PostEmbedCard(e: LinkEmbedFfi, compact: Boolean) {
    val ctx = LocalContext.current
    val site = if (e.postProvider == "reddit") "Reddit" else "X"
    val name = e.author ?: site
    var revealed by remember(e.url) { mutableStateOf(false) }
    val veiled = (e.nsfw || e.spoiler) && !revealed
    var lightbox by remember { mutableStateOf<ImageBitmap?>(null) }
    // The card hugs its one medium (§11), never under 280: the video's / single picture's media box, a GIF's GIF box.
    val hug: Float? = run {
        val pick = { uniffi.cl_ffi.embedPickAspect(e.mediaWidth?.toDouble() ?: 0.0, e.mediaHeight?.toDouble() ?: 0.0,
            e.thumb?.width?.toDouble() ?: 0.0, e.thumb?.height?.toDouble() ?: 0.0, e.thumb?.designed == true, 0.0, 0.0)[0] }
        when {
            e.mediaUrl != null && e.mediaLoop -> { val a = pick(); val (mw, mh) = if (compact) 240.0 to 180.0 else 400.0 to 300.0; Math.round(minOf(mw, mh * a)).toFloat() }
            e.mediaUrl != null -> uniffi.cl_ffi.embedMediaBox(pick(), if (EmbedPlayback.current == "pv:${e.url}" || !compact) "expanded" else "compactPicture", 0.0)[0].toFloat()
            e.images.size == 1 -> uniffi.cl_ffi.embedMediaBox(e.images[0].width.toDouble() / e.images[0].height.toDouble().coerceAtLeast(1.0), if (compact) "compactPicture" else "expanded", 0.0)[0].toFloat()
            else -> null
        }
    }
    // + the card's 12 dp padding each side.
    val cardMax = hug?.let { maxOf(280f, it + 24f).dp } ?: MaxCard
    Column(Modifier.widthIn(max = minOf(cardMax, MaxCard)).fillMaxWidth().embedSurface(null, glowOn = false).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            val av = rememberEmbedPic(e.authorIcon, 256)
            Box(Modifier.size(36.dp).clip(CircleShape).background(Cl.Colors.raise), contentAlignment = Alignment.Center) {
                av.bitmap?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
                    ?: ClText(name.removePrefix("r/").removePrefix("u/").trim().take(1).uppercase(), Cl.Roles.label, ClTone.Body)
            }
            Column(Modifier.weight(1f)) {
                ClText(name, Cl.Roles.rowTitle, ClTone.Body, maxLines = 1)
                ClText(listOfNotNull(e.authorHandle, site).joinToString(" · "), Cl.Roles.rowSub, ClTone.Tertiary, maxLines = 1)
            }
        }
        e.title?.let { TitleLink(it, e.url, 3) }
        e.description?.let { ClText(it, Cl.Roles.bodySm, ClTone.Body) }
        val hasMedia = e.mediaUrl != null || e.images.isNotEmpty()
        if (hasMedia) Box(Modifier.fillMaxWidth().clip(PicShape)) {
            Box(if (veiled) Modifier.blur(28.dp) else Modifier) {
                if (e.mediaUrl != null) PostVideo(e, compact) else PostImages(e.images) { lightbox = it }
            }
            if (veiled) Box(Modifier.matchParentSize().background(Color.Black.copy(alpha = 0.35f)).semantics { role = Role.Button; contentDescription = if (e.nsfw) "Adult content: show the media" else "Spoiler: show the media" }.clickable { revealed = true }, contentAlignment = Alignment.Center) {
                MediaText("${if (e.nsfw) "NSFW" else "Spoiler"} · Tap to show", Cl.Roles.label, modifier = Modifier.clip(RoundedCornerShape(50)).background(Color(0xB3000000)).padding(horizontal = 14.dp, vertical = 8.dp))
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            // The "Open on …" button is measured first (not weighted): the stats share what is left and never squeeze it away.
            Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                e.publishedAt?.let { postDate(it) }?.let { ClText(it, BylineStyle, ClTone.Tertiary, maxLines = 1, modifier = Modifier.weight(1f, fill = false)) }
                e.score?.let { ClText("▲ ${compactCount(it)}", BylineStyle, ClTone.Tertiary, maxLines = 1, modifier = Modifier.semantics { contentDescription = "Score $it" }) }
                e.comments?.let { ClText("${compactCount(it)} comment${if (it == 1L) "" else "s"}", BylineStyle, ClTone.Tertiary, maxLines = 1) }
            }
            Row(Modifier.heightIn(min = 40.dp).clip(RoundedCornerShape(8.dp)).clickable { openExternalLink(ctx, e.url) }.padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                ClText("Open on $site", BylineStyle.copy(fontWeight = FontWeight(800)), ClTone.Secondary)
                ClIcon(ClIcons.External, 13.dp, Cl.Colors.muted)
            }
        }
    }
    lightbox?.let { b -> EmbedPictureViewer(b) { lightbox = null } }
}

/** Desktop EmbedPictureViewer: an embed's real picture (decrypted from the message) in the app's viewer, pinch / double-tap zoom. */
@Composable
internal fun EmbedPictureViewer(b: ImageBitmap, onClose: () -> Unit) {
    val aspect = b.width.toFloat() / b.height.coerceAtLeast(1)
    ImmersiveViewer(onClose = onClose, title = null, aspect = aspect, actions = {}) { t ->
        Image(b, "Picture", Modifier.fillMaxWidth().aspectRatio(aspect).graphicsLayer { scaleX = t.scale; scaleY = t.scale; translationX = t.pan.x; translationY = t.pan.y }, contentScale = ContentScale.Fit)
    }
}

@Composable
private fun PostImages(images: List<EmbedImageFfi>, onOpen: (ImageBitmap) -> Unit) {
    val list = images.take(4)
    @Composable fun Cell(img: EmbedImageFfi, mod: Modifier, i: Int) {
        val p = rememberEmbedPic(img)
        Box(mod.clip(RoundedCornerShape(6.dp)).background(Cl.Colors.bright.copy(alpha = 0.06f)).semantics { role = Role.Button; contentDescription = "Picture ${i + 1} of ${list.size}" }.clickable { p.bitmap?.let(onOpen) }) {
            p.bitmap?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
        }
    }
    when (list.size) {
        // A single picture at its own shape (§11): the expanded media box, or the compact picture box.
        1 -> { val a = list[0].width.toFloat() / list[0].height.toFloat().coerceAtLeast(1f)
            val b = uniffi.cl_ffi.embedMediaBox(a.toDouble(), if (EmbedPrefs.compact) "compactPicture" else "expanded", 0.0)
            Cell(list[0], Modifier.widthIn(max = b[0].toFloat().dp).fillMaxWidth().aspectRatio((b[0] / b[1]).toFloat()), 0) }
        2 -> Row(Modifier.fillMaxWidth().aspectRatio(16f / 9f), horizontalArrangement = Arrangement.spacedBy(3.dp)) { list.forEachIndexed { i, it -> Cell(it, Modifier.weight(1f).fillMaxSize(), i) } }
        3 -> Row(Modifier.fillMaxWidth().aspectRatio(16f / 9f), horizontalArrangement = Arrangement.spacedBy(3.dp)) {
            Cell(list[0], Modifier.weight(1f).fillMaxSize(), 0)
            Column(Modifier.weight(1f).fillMaxSize(), verticalArrangement = Arrangement.spacedBy(3.dp)) { Cell(list[1], Modifier.weight(1f).fillMaxWidth(), 1); Cell(list[2], Modifier.weight(1f).fillMaxWidth(), 2) }
        }
        else -> Column(Modifier.fillMaxWidth().aspectRatio(16f / 9f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            for (r in 0..1) Row(Modifier.weight(1f).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(3.dp)) { for (c in 0..1) Cell(list[r * 2 + c], Modifier.weight(1f).fillMaxSize(), r * 2 + c) }
        }
    }
}

/** A post's video (X video / Reddit v.redd.it, played muted with a note when it has no sound) or an X GIF loop. */
@Composable
private fun PostVideo(e: LinkEmbedFfi, compact: Boolean) {
    val ctx = LocalContext.current
    if (e.mediaLoop) { GifLoop(e.url, compact, e, autoLoad = runCatching { Core.engine.imageAutoLoad() == "always" }.getOrDefault(false)); return }
    val key = "pv:${e.url}"
    val playing = EmbedPlayback.current == key
    val scope = rememberCoroutineScope()
    var src by remember(e.url) { mutableStateOf<String?>(null) }
    var busy by remember(e.url) { mutableStateOf(false) }
    var error by remember(e.url) { mutableStateOf(false) }
    val poster = rememberEmbedPic(e.thumb)
    val site = if (e.postProvider == "reddit") "Reddit" else "X"
    // Size follows the media (§11): the video's own size, else the poster's (not a designed one), else 16:9; playing / expanded =
    // the media box, a compact poster = the compact picture box.
    val aspect = remember(e.url) { uniffi.cl_ffi.embedPickAspect(e.mediaWidth?.toDouble() ?: 0.0, e.mediaHeight?.toDouble() ?: 0.0,
        e.thumb?.width?.toDouble() ?: 0.0, e.thumb?.height?.toDouble() ?: 0.0, e.thumb?.designed == true, 0.0, 0.0)[0] }
    LaunchedEffect(playing) { if (!playing) src = null }
    val box = uniffi.cl_ffi.embedMediaBox(aspect, if (playing || !compact) "expanded" else "compactPicture", 0.0)
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Box(Modifier.widthIn(max = box[0].toFloat().dp).fillMaxWidth().aspectRatio((box[0] / box[1]).toFloat()).background(Color.Black), contentAlignment = Alignment.Center) {
            val s = src
            if (playing && s != null) EmbedVideoPlayer(s, muted = e.mediaNoAudio, loop = false, controls = true) { error = true; EmbedPlayback.current = null }
            else {
                // Always a picture: no poster (or a flat / black one) = the designed poster, drawn here.
                val real = poster.bitmap?.takeIf { b -> !remember(b) { looksFlat(b) } }
                val designed = if (real == null && (e.thumb == null || poster.failed || poster.bitmap != null)) rememberDesignedPicture(site, e.color, play = true, icon = null) else null
                (real ?: designed)?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
                if (!error) PlayButton("Play $site video", busy, {
                    busy = true
                    scope.launch {
                        runCatching { Core.engine.playEmbedMedia(e.url, e.mediaUrl, false) }.onSuccess { src = it; EmbedPlayback.current = key }.onFailure { error = true }
                        busy = false
                    }
                })
                e.durationS?.let { DurationBadge(formatClock(it), Modifier.align(Alignment.BottomStart)) }
            }
        }
        if (error || (playing && e.mediaNoAudio)) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText(if (error) "This video can't be played here." else "Playing without sound.", Cl.Roles.caption, ClTone.Secondary, modifier = Modifier.weight(1f, fill = false))
            ClText(if (error) "Open on $site" else "Open on $site for sound", Cl.Roles.caption.copy(fontWeight = FontWeight(800)), ClTone.Accent, modifier = Modifier.clickable { openExternalLink(ctx, e.url) }.padding(vertical = 8.dp))
        }
    }
}
