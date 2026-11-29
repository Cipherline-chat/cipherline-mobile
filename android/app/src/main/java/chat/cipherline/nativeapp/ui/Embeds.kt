package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.bright
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.launch
import uniffi.cl_ffi.EmbedFfi
import uniffi.cl_ffi.InvitePreviewFfi

/** The link embeds under a text message (desktop MessageEmbed): invite, YouTube, KLIPY, image, link. */
@Composable
fun MessageEmbeds(embeds: List<EmbedFfi>, onLongPress: () -> Unit) {
    if (embeds.isEmpty()) return
    Column(Modifier.padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        for (e in embeds) when (e) {
            is EmbedFfi.Invite -> InviteCard(e.code)
            is EmbedFfi.YouTube -> YouTubeClip(e.url, e.id, e.start, e.short, EmbedPrefs.compact)
            // Sender-built previews and in-place media (LinkEmbeds.kt; desktop SenderEmbed / VideoLinkEmbed / FramePlayerEmbed).
            is EmbedFfi.Sender -> SenderEmbed(e.embed, onLongPress)
            is EmbedFfi.Video -> VideoClip(e.url, EmbedPrefs.compact, null, localSite = e.site, localHost = e.host, gifLoop = e.gifLoop, autoLoad = e.autoLoad)
            is EmbedFfi.Frame -> FrameClip(e.url, e.provider, e.id, EmbedPrefs.compact, null)
            is EmbedFfi.Klipy -> KlipyGifMessage(uniffi.cl_ffi.KlipyGifFfi("link", uniffi.cl_ffi.KlipyMediaFfi(e.url, 300u, 225u, "image/webp"), null), onLongPress)
            is EmbedFfi.Image -> ImageLinkEmbed(e.url, e.autoLoad)
            // App themes: a theme link renders from its own fragment on this device (never fetched, never a link card).
            is EmbedFfi.Link -> if (uniffi.cl_ffi.themeIsLink(e.url)) ThemeLinkCard(e.url) else LinkCard(e.url, e.domain, e.path)
        }
    }
}

private val cardShape = RoundedCornerShape(12.dp)

@Composable
private fun LinkCard(url: String, domain: String, path: String) {
    val context = LocalContext.current
    Row(
        Modifier.widthIn(max = 360.dp).fillMaxWidth().clip(cardShape).background(Cl.Colors.bright.copy(alpha = 0.02f))
            .border(1.dp, Cl.Colors.bright.copy(alpha = 0.06f), cardShape)
            .semantics { contentDescription = "Link to $domain" }
            .clickable { openExternalLink(context, url) },
    ) {
        Box(Modifier.size(3.dp, 64.dp).background(Cl.Colors.lume))
        Row(Modifier.padding(horizontal = 12.dp, vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ClIcon(ClIcons.Link, 16.dp, Cl.Colors.lume.copy(alpha = 0.7f))
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                ClText(domain, Cl.Roles.caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight(600)), ClTone.Accent, maxLines = 1)
                if (path.isNotEmpty()) ClText(path, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                ClText(if (url.length > 55) url.take(55) + "…" else url, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
            }
        }
    }
}

/**
 * Which bare media links really rendered a picture (desktop `[data-embed-rendered="media"]`, 2026-11-24 "never an invisible message"): a
 * message that is nothing but such a link hides its text only while its picture is on screen (ThreadScreen / `MessageFfi.bareMedia`).
 */
object EmbedRendered {
    /** Which message row the embeds below belong to (a rendered picture counts for ITS message only, never another with the same link). */
    val LocalRow = androidx.compose.runtime.staticCompositionLocalOf { "" }
    private val set = androidx.compose.runtime.mutableStateMapOf<String, Unit>()
    fun mark(url: String) { if (!set.containsKey(url)) set[url] = Unit }
    fun has(url: String): Boolean = set.containsKey(url)
}

/**
 * An image link (desktop ImageLinkEmbed): loads when the auto-load rule allows, else desktop's "Load image" placeholder. For a SENDER's
 * `image` embed (2026-11-24): `mediaUrl` is the file the sender found (the link itself, on its own site or a known CDN), `poster` the sender's
 * picture shown until the file loads and if it can't, `copyFile` the sender's encrypted COPY (then nothing loads from any linked host).
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun ImageLinkEmbed(url: String, autoLoad: Boolean, mediaUrl: String = url, poster: androidx.compose.ui.graphics.ImageBitmap? = null, copyFile: String? = null, copyMime: String? = null, gifHint: Boolean = false) {
    var load by remember(url) { mutableStateOf(autoLoad || copyFile != null) }
    var bytes by remember(url) { mutableStateOf<ByteArray?>(null) }
    var failed by remember(url) { mutableStateOf(false) }
    var dims by remember(url) { mutableStateOf<Pair<Int, Int>?>(null) }
    LaunchedEffect(url, load) {
        if (!load) return@LaunchedEffect
        // scroll-perf: the fetch (whose result the generated binding copies into a ByteArray) and the bounds read run on IO, not on the main thread.
        runCatching {
            kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                val b = if (copyFile != null) Core.engine.embedMediaCopy(copyFile, copyMime ?: "image/gif") else Core.engine.remoteImage(mediaUrl)
                val o = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
                android.graphics.BitmapFactory.decodeByteArray(b, 0, b.size, o)
                Triple(b, o.outWidth, o.outHeight)
            }
        }.onSuccess { (b, ow, oh) ->
            bytes = b
            if (ow > 0 && chat.cipherline.nativeapp.core.ImageGuard.acceptable(ow, oh)) dims = ow to oh else failed = true
        }.onFailure { failed = true }
    }
    if ((!load || failed) && poster != null) {
        // The sender's picture until the file loads and if it can't (desktop: never an empty box).
        val pw = poster.width.coerceAtLeast(1); val ph = poster.height.coerceAtLeast(1)
        // A GIF sits in the GIF box (240 × 180 compact / 400 × 300 expanded); any other picture in the media box (desktop ImageLinkEmbed).
        val pc = if (gifHint) { val g = if (EmbedPrefs.compact) 240.0 to 180.0 else 400.0 to 300.0; val k = minOf(g.first / pw, g.second / ph); listOf(pw * k, ph * k) }
            else uniffi.cl_ffi.embedMediaBox(pw.toDouble() / ph.toDouble(), if (EmbedPrefs.compact) "compactPicture" else "expanded", 0.0)
        Box(Modifier.size(pc[0].toFloat().dp, pc[1].toFloat().dp).clip(cardShape).clickable { failed = false; load = true }, contentAlignment = Alignment.BottomStart) {
            androidx.compose.foundation.Image(poster, "Linked image", Modifier.fillMaxSize(), contentScale = androidx.compose.ui.layout.ContentScale.Crop)
            run { val row = EmbedRendered.LocalRow.current; LaunchedEffect(Unit) { EmbedRendered.mark("$row|$url") } }
            if (!load || failed) ClText(if (failed) "Couldn't load. Tap to retry" else if (gifHint) "GIF" else "Load", Cl.Roles.badge, ClTone.Body,
                modifier = Modifier.padding(8.dp).clip(RoundedCornerShape(6.dp)).background(Color(0x99000000)).padding(horizontal = 7.dp, vertical = 3.dp))
        }
        return
    }
    if (!load && !failed) {
        // Desktop's click-to-load placeholder (200 × 120): no request until the person opts in.
        val host = remember(url) { runCatching { android.net.Uri.parse(mediaUrl).host }.getOrNull()?.removePrefix("www.") }
        Column(
            Modifier.size(200.dp, 120.dp).clip(cardShape).background(Cl.Colors.bright.copy(alpha = 0.05f)).border(1.dp, Cl.Colors.bright.copy(alpha = 0.08f), cardShape)
                .clickable { load = true }.semantics { contentDescription = "Load image" + (host?.let { " from $it" } ?: "") },
            verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically), horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            ClIcon(ClIcons.Image, 20.dp, Cl.Colors.muted)
            ClText(if (gifHint(mediaUrl)) "Load GIF" else "Load image", Cl.Roles.caption, ClTone.Secondary)
            host?.let { ClText(it, Cl.Roles.badge, ClTone.Tertiary, maxLines = 1) }
        }
        return
    }
    if (!load || failed) {
        Row(
            Modifier.clip(cardShape).background(Cl.Colors.surface).border(1.dp, Cl.Colors.border, cardShape)
                .clickable { failed = false; load = true }.padding(horizontal = 14.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ClIcon(ClIcons.Image, 16.dp, Cl.Colors.muted)
            val host = remember(url) { runCatching { android.net.Uri.parse(url).host }.getOrNull()?.removePrefix("www.") }
            ClText(if (failed) "Couldn't load this image. Tap to retry." else "Load image" + (host?.let { " from $it" } ?: ""), Cl.Roles.caption, ClTone.Secondary)
        }
        return
    }
    val b = bytes
    val (w, h) = dims ?: (300 to 200)
    var viewer by remember(url) { mutableStateOf(false) }
    val isGif = b != null && b.size > 6 && b[0] == 'G'.code.toByte() && b[1] == 'I'.code.toByte() && b[2] == 'F'.code.toByte()
    // Desktop §11: a GIF sits in the GIF box (240 × 180 compact / 400 × 300 expanded); any other picture at its own shape inside
    // the media box (expanded 400 wide .. 448 tall; compact 320 × 240), never upscaled.
    val compact = EmbedPrefs.compact
    val cap = if (isGif) (if (compact) 240.0 to 180.0 else 400.0 to 300.0)
        else uniffi.cl_ffi.embedMediaBox(w.toDouble() / h.toDouble(), if (compact) "compactPicture" else "expanded", 0.0).let { it[0] to it[1] }
    val s = minOf(1.0, cap.first / w, cap.second / h).toFloat()
    // Desktop's bookmark: favouriting a linked GIF saves the file to your GIF library.
    var savedId by remember(url) { mutableStateOf<String?>(null) }
    fun toggleFav() {
        val cur = savedId
        if (cur != null) { runCatching { Core.engine.removeSavedGif(cur) }; savedId = null }
        else if (b != null) savedId = runCatching { Core.engine.addSavedGifFile(b, null).id }.getOrNull()
    }
    // CHAT-054 (desktop ChatPane `embedImageUrlOf`): long-press a linked image to copy it (or its link).
    var menu by remember(url) { mutableStateOf(false) }
    val ctx = LocalContext.current
    Box(Modifier.size((w * s).dp, (h * s).dp).clip(cardShape).background(Cl.Colors.bright.copy(alpha = 0.04f))
        .combinedClickable(onClick = { viewer = true }, onLongClick = { menu = true })) {
        if (b != null) {
            AnimatedBytes(b, "Linked image", Modifier.fillMaxSize(), play = !LocalReduceMotion.current, respectAutoplay = true, badge = false, limitPlaying = true)
            run { val row = EmbedRendered.LocalRow.current; LaunchedEffect(Unit) { EmbedRendered.mark("$row|$url") } }
        }
        if (isGif) StarButton(savedId != null, ::toggleFav, Modifier.align(Alignment.TopEnd))
    }
    chat.cipherline.nativeapp.design.ClSheetIf(menu, onDismiss = { menu = false }) { closer ->
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            @Composable fun item(icon: chat.cipherline.nativeapp.design.ClIconData, label: String, onClick: () -> Unit) = Row(
                Modifier.fillMaxWidth().heightIn(min = Cl.Geometry.ActionItem.minHeight.dp).clickable(onClick = closer.click(onClick)).padding(horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) { ClIcon(icon, 20.dp, Cl.Colors.muted); ClText(label, Cl.Roles.actionItem, ClTone.Body, modifier = Modifier.weight(1f)) }
            if (b != null) item(ClIcons.Image, "Copy image") {
                runCatching {
                    val ext = if (isGif) "gif" else "png"
                    val uri = shareUri(ctx, "linked-image.$ext", b)
                    ctx.getSystemService(android.content.ClipboardManager::class.java).setPrimaryClip(android.content.ClipData.newUri(ctx.contentResolver, "Image", uri))
                    android.widget.Toast.makeText(ctx, "Image copied", android.widget.Toast.LENGTH_SHORT).show()
                }.onFailure { android.widget.Toast.makeText(ctx, "Couldn’t copy the image.", android.widget.Toast.LENGTH_SHORT).show() }
            }
            item(ClIcons.Link, "Copy link") {
                ctx.getSystemService(android.content.ClipboardManager::class.java).setPrimaryClip(android.content.ClipData.newPlainText("Link", url))
                android.widget.Toast.makeText(ctx, "Link copied", android.widget.Toast.LENGTH_SHORT).show()
            }
        }
    }
    if (viewer && b != null) MediaLightbox(onClose = { viewer = false }, favourite = if (isGif) savedId != null else null, onFavourite = ::toggleFav) {
        AnimatedBytes(b, "Linked image", Modifier.fillMaxWidth(0.95f).aspectRatio(w.toFloat() / h.toFloat()).clip(cardShape), play = !LocalReduceMotion.current, respectAutoplay = true, badge = false)
    }
}

private fun gifHint(u: String) = runCatching { android.net.Uri.parse(u).path?.lowercase()?.endsWith(".gif") == true }.getOrDefault(false)

/** Desktop ServerInviteEmbed: who it is, members, expiry and uses, Join Server. */
@Composable
fun InviteCard(code: String) {
    val scope = rememberCoroutineScope()
    var preview by remember(code) { mutableStateOf<InvitePreviewFfi?>(null) }
    var error by remember(code) { mutableStateOf<String?>(null) }
    var joining by remember { mutableStateOf(false) }
    var joinError by remember { mutableStateOf<String?>(null) }
    // SRV-004 (desktop useInvitePreview + invitePreviewRetry): a transient failure (network, throttle, 5xx) retries on a
    // 2 s / 5 s / 12 s backoff and then offers "Try again"; only a dead invite (expired / invalid / unknown) is final.
    var attempt by remember(code) { mutableStateOf(0) }
    var manual by remember(code) { mutableStateOf(0) }
    var permanent by remember(code) { mutableStateOf(false) }
    LaunchedEffect(code, manual) {
        attempt = 0
        while (true) {
            var done = false
            runCatching { Core.engine.invitePreview(code) }.onSuccess { preview = it; error = null; done = true }.onFailure {
                val m = it.message?.removePrefix("Failed: ") ?: "Invite unavailable"
                error = m
                permanent = Regex("expired|invalid|not found|no longer|revoked|404|400", RegexOption.IGNORE_CASE).containsMatchIn(m)
                done = permanent
            }
            if (done || attempt >= 3) break
            kotlinx.coroutines.delay(longArrayOf(2_000, 5_000, 12_000)[attempt]); attempt++
        }
    }
    Column(
        Modifier.widthIn(max = 360.dp).fillMaxWidth().clip(cardShape).background(Cl.Colors.surface).border(1.dp, Cl.Colors.border, cardShape).padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        val p = preview
        when {
            error != null -> Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                ClIcon(ClIcons.Servers, 18.dp, Cl.Colors.faint)
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    if (permanent) {
                        ClText(if (error == "Invite expired") error!! else "This invite has expired", Cl.Roles.bodyStrong, ClTone.Secondary)
                        ClText("This invite link is no longer valid.", Cl.Roles.caption, ClTone.Tertiary)
                    } else {
                        ClText("Invite unavailable", Cl.Roles.bodyStrong, ClTone.Secondary)
                        ClText(if (attempt < 3) "Couldn’t reach the server. Trying again…" else "Couldn’t reach the server.", Cl.Roles.caption, ClTone.Tertiary)
                        if (attempt >= 3) ClButton("Try again", { error = null; manual++ }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
                    }
                }
            }
            p == null -> ClText("Loading invite…", Cl.Roles.caption, ClTone.Tertiary)
            else -> {
                ClText(if (p.joined) "You’re already in this server" else "You’ve been invited to join", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    ServerIconImage(p.serverId, p.name, p.iconAttachment, 44.dp, 12.dp, inline = if (p.iconAttachment != null && p.iconKeyB64 != null && p.iconNonceB64 != null) Triple(p.iconAttachment!!, p.iconKeyB64!!, p.iconNonceB64!!) else null)
                    Column(Modifier.weight(1f)) {
                        ClText(p.name, Cl.Roles.rowTitle, maxLines = 1)
                        p.description?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary, maxLines = 2) }
                        ClText(listOfNotNull("%,d member%s".format(p.memberCount.toLong(), if (p.memberCount == 1uL) "" else "s"), p.expiryLabel, p.usesLabel).joinToString(" · "), Cl.Roles.caption, ClTone.Tertiary)
                    }
                }
                joinError?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
                if (p.joined) ClButton("Go to Server", { ChatNav.openServer.value = p.serverId }, size = ClButtonSize.Sm, icon = ClIcons.Check, modifier = Modifier.fillMaxWidth())
                else ClButton("Join Server", {
                    scope.launch {
                        joining = true
                        runCatching { Core.engine.joinServer(code) }
                            // Desktop calls onJoin(server) after joining: you land in the server
                            // (UT-N: the card only flipped to "already in this server").
                            .onSuccess { preview = p.copy(joined = true); ChatNav.openServer.value = p.serverId }
                            .onFailure { joinError = it.message?.removePrefix("Failed: ") ?: "Couldn't join." }
                        joining = false
                    }
                }, size = ClButtonSize.Sm, loading = joining, modifier = Modifier.fillMaxWidth())
            }
        }
    }
}
