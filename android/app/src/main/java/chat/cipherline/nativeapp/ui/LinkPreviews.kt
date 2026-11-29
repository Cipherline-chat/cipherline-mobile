package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// Link previews for the message being written (desktop `useComposerEmbeds` + `ComposerEmbedPreviews`; docs/handoff/embeds-send.md).
//
// While "Generate link previews" is on (Settings → Privacy), each previewable link in the draft (the core decides: the readers' own
// embed rules, https only, at most five) starts building a preview once typing pauses. The previews show above the composer with an ×
// each. At send the core waits at most 1.5 s for ones still building (a slow site is sent without its preview) and the preview rides
// inside the end-to-end encrypted message; the people you send it to never contact the site.
//
// All of it is gated by the build (BuildConfig.LINK_PREVIEWS: ON in every build since the owner approved it on 2026-11-27; only
// CL_LINK_PREVIEWS=0 builds it out): while off, `LinkPreviewState.active` is false, nothing is built and the Settings row is hidden.
// The user's own switch is Settings > Privacy "Generate link previews" (default on, as on desktop).

/**
 * One chip: a link of the draft and what has been built for it so far.
 * [failed]: nothing came because of a passing failure (a timeout, a reset, a 5xx, a verify page): "Preview didn't load" with Retry (a link with NO preview
 * has no chip at all). [transient]: a card came but a passing failure spoiled it (no picture): "<site> · didn't fully load" with Retry. Desktop copy.
 */
class LinkChip(val url: String, val loading: Boolean, val title: String?, val site: String?, val picture: ImageBitmap?, val snapshotting: Boolean = false,
               val failed: Boolean = false, val transient: Boolean = false) {
    val canRetry: Boolean get() = LinkChipCopy.canRetry(loading, snapshotting, failed, transient)
}

class LinkPreviewState(val conversationId: String, val appContext: android.content.Context) {
    /** Links whose better preview was still coming when the message was sent (attach it after the send). */
    var lateUrls: List<String> = emptyList()
    fun takeLate(): List<String> { val l = lateUrls; lateUrls = emptyList(); return l }
    /** The chips, in link order (a link whose site gave nothing has no chip). */
    val chips = mutableStateListOf<LinkChip>()
    /** Links whose chip was removed with the × for the message being written. */
    val dismissed = mutableStateListOf<String>()
    /** A send is waiting for the previews; the send button must not fire a second one. */
    var finalizing by mutableStateOf(false)

    fun dismiss(url: String) { if (url !in dismissed) dismissed.add(url); chips.removeAll { it.url == url } }
    /** After a send or a cancel: the next message starts clean. */
    fun reset() { dismissed.clear(); chips.clear() }

    private fun put(c: LinkChip) { val i = chips.indexOfFirst { it.url == c.url }; if (i >= 0) chips[i] = c else if (c.url !in dismissed) chips.add(c) }

    /** Reconcile the chips with the draft's links: new links start building, links that left the text lose their chip. */
    suspend fun sync(links: List<String>) {
        chips.removeAll { it.url !in links || it.url in dismissed }
        // The core learns what the draft still wants: a link that left it loses its snapshot.
        withContext(Dispatchers.IO) { Core.engine.linkPreviewsSetDraft(conversationId, links.filter { it !in dismissed }) }
        for (u in links) if (u !in dismissed && chips.none { it.url == u }) put(LinkChip(u, true, null, null, null))
        kotlinx.coroutines.coroutineScope {
            for (u in links) {
                if (u in dismissed) continue
                // A new link builds; one a passing failure spoiled asks again (the core rebuilds it once 15 s have passed, else answers the same at once).
                val chip = chips.firstOrNull { it.url == u }
                if (chip?.loading != true && chip?.canRetry != true) continue
                launch { settle(u, retry = false) }
            }
        }
    }

    /** The chip's Retry: build this link's preview again now (what a passing failure left; a good preview is never thrown away by it). */
    suspend fun retry(url: String) {
        if (chips.none { it.url == url && it.canRetry }) return
        put(LinkChip(url, true, null, null, null))
        settle(url, retry = true)
    }

    /** Ask the core for the link's chip and show what came: a preview, a failed chip (Retry), or nothing (no chip). */
    private suspend fun settle(u: String, retry: Boolean) {
        val c = withContext(Dispatchers.IO) { if (retry) Core.engine.linkPreviewRetry(u) else Core.engine.linkPreviewChip(u) }
        if (c.status == "failed") { if (u !in dismissed && chips.any { it.url == u }) put(LinkChip(u, false, null, null, null, failed = true)); return }
        if (c.status != "ready") { chips.removeAll { it.url == u }; return }
        val bmp = c.picture?.let { b -> withContext(Dispatchers.Default) { android.graphics.BitmapFactory.decodeByteArray(b, 0, b.size)?.asImageBitmap() } }
        if (u !in dismissed && chips.any { it.url == u }) put(LinkChip(u, false, c.title, c.site, bmp, c.snapshotting, transient = c.transient))
        if (c.snapshotting) {
            // A page with no picture of its own: the hidden WebView takes a snapshot; the chip gets it when it lands.
            PageSnapshotWorker.kick(appContext)
            val f = withContext(Dispatchers.IO) { Core.engine.linkPreviewChipFinal(u) }
            if (f.status == "ready" && u !in dismissed && chips.any { it.url == u }) {
                val fb = f.picture?.let { b -> withContext(Dispatchers.Default) { android.graphics.BitmapFactory.decodeByteArray(b, 0, b.size)?.asImageBitmap() } }
                put(LinkChip(u, false, f.title, f.site, fb, false, transient = f.transient))
            }
        }
    }

    /** Before a send / an edit: the core waits (at most 1.5 s) for previews still building, attaches pictures and stages the list. */
    suspend fun finalize(text: String, editMessageId: String?): Int =
        withContext(Dispatchers.IO) {
            val r = Core.engine.linkPreviewsFinalize(conversationId, text, dismissed.toList(), editMessageId)
            lateUrls = r.lateUrls
            // The snapshots of the late ones go on after the send: keep the worker running.
            if (r.lateUrls.isNotEmpty()) withContext(Dispatchers.Main) { PageSnapshotWorker.kick(appContext) }
            r.count.toInt()
        }

    /** After the send: attach the better previews that were not ready (an embeds-only edit that readers do not mark "(edited)"). */
    suspend fun attachLate(messageId: String, text: String, late: List<String>) {
        if (late.isEmpty()) return
        withContext(Dispatchers.IO) { runCatching { Core.engine.linkPreviewsAttachLate(conversationId, messageId, text, late) } }
    }

    companion object {
        /** Release gating: false in a build whose privacy policy does not yet disclose previews. */
        val available: Boolean get() = chat.cipherline.nativeapp.BuildConfig.LINK_PREVIEWS
    }
}

/**
 * The chips for [draft] (desktop: 450 ms after typing pauses, nothing while a message is being edited into no links). `active` =
 * the build allows it, the setting is on and links may be sent here.
 */
@Composable
fun rememberLinkPreviews(draft: String, conversationId: String, canEmbed: Boolean): LinkPreviewState {
    val appContext = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val state = remember(conversationId) { LinkPreviewState(conversationId, appContext) }
    var enabled by remember { mutableStateOf(false) }
    LaunchedEffect(conversationId, canEmbed) { enabled = LinkPreviewState.available && canEmbed && withContext(Dispatchers.IO) { Core.engine.linkPreviewsEnabled() } }
    LaunchedEffect(draft, enabled) {
        if (!enabled) { state.chips.clear(); return@LaunchedEffect }
        val has = draft.contains("http", ignoreCase = true)
        if (!has) { state.chips.clear(); return@LaunchedEffect }
        delay(450) // a half-typed link is not fetched
        val links = withContext(Dispatchers.Default) { Core.engine.previewableLinks(draft) }
        state.sync(links)
    }
    return state
}

/** The chips above the composer: a small picture, the title and site, and an × to leave that preview out of this message. */
@Composable
fun LinkPreviewChips(state: LinkPreviewState) {
    if (state.chips.isEmpty()) return
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    Column(Modifier.fillMaxWidth().padding(bottom = 6.dp).semantics { contentDescription = "Link previews for this message" }, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        for (c in state.chips.toList()) androidx.compose.runtime.key(c.url) { LinkPreviewChip(c, onRemove = { state.dismiss(c.url) }, onRetry = { scope.launch { state.retry(c.url) } }) }
    }
}

@Composable
private fun LinkPreviewChip(c: LinkChip, onRemove: () -> Unit, onRetry: () -> Unit) {
    val shape = RoundedCornerShape(14.dp)
    val host = remember(c.url) { runCatching { android.net.Uri.parse(c.url).host?.removePrefix("www.") }.getOrNull() ?: c.url }
    Row(
        Modifier.fillMaxWidth().clip(shape).background(Cl.Colors.deep).border(1.dp, Cl.Colors.border, shape).padding(start = 8.dp, top = 6.dp, bottom = 6.dp, end = 2.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(Modifier.size(40.dp).clip(RoundedCornerShape(10.dp)).background(Cl.Colors.abyss), contentAlignment = Alignment.Center) {
            when {
                c.loading -> androidx.compose.material3.CircularProgressIndicator(color = Cl.Colors.lume, strokeWidth = 2.dp, modifier = Modifier.size(18.dp))
                c.picture != null -> Image(c.picture, null, Modifier.size(40.dp), contentScale = ContentScale.Crop)
                else -> ClIcon(ClIcons.Link, 16.dp, Cl.Colors.faint)
            }
        }
        Column(Modifier.weight(1f)) {
            ClText(LinkChipCopy.title(c.loading, c.failed, c.title, host), Cl.Roles.label, maxLines = 1)
            ClText(LinkChipCopy.subtitle(c.loading, c.snapshotting, c.transient, c.site, host), Cl.Roles.caption, ClTone.Secondary, maxLines = 1)
        }
        if (c.canRetry) {
            Box(Modifier.size(48.dp).semantics { contentDescription = LinkChipCopy.retryDescription(host) }.clickable(onClick = onRetry), contentAlignment = Alignment.Center) {
                ClIcon(ClIcons.Refresh, 16.dp, Cl.Colors.faint, strokeWidth = 2.4f)
            }
        }
        Box(Modifier.size(48.dp).semantics { contentDescription = "Don’t include a preview of $host" }.clickable(onClick = onRemove), contentAlignment = Alignment.Center) {
            ClIcon(ClIcons.Close, 16.dp, Cl.Colors.faint, strokeWidth = 2.4f)
        }
    }
}
