package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClHere
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ListeningFfi

/**
 * "Right now" on the profile — desktop `ProfileActivityRow` (full variant) fed by
 * `useProfileActivity` / `useIntegrationActivity`, in desktop's order:
 *  1. Playing: the game their presence reports (art = the catalogue's Steam store picture through
 *     our art proxy, "on Steam" only for single-store titles, the Steam / website link), else —
 *     only then — what their verified Steam says they are in ("on Steam", store art + link);
 *  2. Listening to / Watching (friends only): the cover the SERVER picked for the track (through our
 *     API), else the platform's logo; detail "by Artist on Spotify"; a live progress bar; the row
 *     opens the song / video (exact item or a platform search) when there is a link.
 * Nothing for someone offline. Streaming: desktop names the kind but no source produces it, so
 * nothing produces it here either. A friend's own end-to-end encrypted Spotify cover (desktop
 * friendCover.ts, with "Report this cover") is not fetched: the server-picked cover stands in.
 */
private data class RowData(
    val kind: String, val label: String, val title: String, val detail: String?, val source: String?,
    val artRefs: List<String>, val listenArt: Pair<String, String>?, val glyph: String?,
    val startedAt: Long?, val durationMs: Long?, val url: String?, val linkLabel: String?,
)

private object ListeningArtCache { val map = mutableStateMapOf<String, ImageBitmap?>() }

@Composable
fun RightNowRows(userId: String, offline: Boolean, steamNow: uniffi.cl_ffi.SteamGameFfi?, section: @Composable (@Composable () -> Unit) -> Unit) {
    val heard = FriendActivity.observe(userId)?.ffi
    val ver by androidx.compose.runtime.produceState(0, userId) { Core.events.collect { if (it is uniffi.cl_ffi.EngineEventFfi.FriendsChanged) value++ } }
    val game = remember(userId, ver) { runCatching { Core.engine.liveGame(userId) }.getOrNull() }
    if (offline) return
    val rows = buildList {
        if (game != null) {
            val g = remember(game) { Core.engine.gameRow(game) }
            add(RowData("playing", "Playing", game, g.detail, "game", g.artRefs, null, g.glyph, null, null, g.url, g.linkLabel))
        } else if (steamNow != null) {
            add(RowData("playing", "Playing", steamNow.name, "on Steam", "steam", steamNow.artRefs, null, null, null, null, steamNow.storeUrl, "Open ${steamNow.name} on Steam"))
        }
        heard?.let { h -> add(listenRow(h)) }
    }
    if (rows.isEmpty()) return
    section { Column(verticalArrangement = Arrangement.spacedBy(8.dp)) { rows.forEach { ActivityRowFull(it) } } }
}

private fun listenRow(h: ListeningFfi) = RowData(
    h.kind, h.label, h.track, h.profileDetail, h.source, emptyList(), h.artRef?.let { h.userId to it }, null,
    h.startedAtMs, h.durationMs, h.linkUrl, h.linkLabel,
)

@Composable
private fun ActivityRowFull(r: RowData) {
    val ctx = LocalContext.current
    val text = "${r.label} ${r.title}" + (r.detail?.let { " · $it" } ?: "")
    val spoken = if (r.url != null) (r.linkLabel?.let { "$it. $text" } ?: "$text. Opens in your browser.") else text
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(profileCard())
            .let { m -> r.url?.let { u -> m.clickable { openExternalLink(ctx, u) } } ?: m }
            .semantics(mergeDescendants = true) { contentDescription = spoken }
            .heightIn(min = 72.dp).padding(10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(56.dp).clip(RoundedCornerShape(10.dp)).background(profileWell()).clearAndSetSemantics { }, contentAlignment = Alignment.Center) {
            when {
                r.kind == "playing" && r.artRefs.isNotEmpty() -> IntegrationArt.Image(r.artRefs, 56.dp, 10.dp) { GameMark(r) }
                r.kind == "playing" -> GameMark(r)
                r.listenArt != null -> ListenArt(r.listenArt) { ActivitySourceIcon(r.kind, r.source, 26.dp) }
                else -> ActivitySourceIcon(r.kind, r.source, 26.dp)
            }
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            ClText(r.label, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
            ClText(r.title, Cl.Roles.bodyStrong, maxLines = 1)
            r.detail?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary, maxLines = 1) }
            if (r.startedAt != null && r.durationMs != null && r.durationMs > 0) Progress(r.startedAt, r.durationMs)
        }
        if (r.url != null) ClIcon(ClIcons.External, 15.dp, ClHere.Colors.faint)
    }
}

@Composable
private fun GameMark(r: RowData) {
    if (r.glyph == "block") BlockGlyph(28.dp, ClHere.Colors.lume) else ControllerGlyph(30.dp, ClHere.Colors.lume)
}

/** A friend's cover, through our API (once per ref per session); the logo until / unless it lands. perf-1: it is drawn in a 56 dp box, so it is decoded at <= 512 px (was 2048 px = up to 16 MB each, 60 kept). */
@Composable
private fun ListenArt(ref: Pair<String, String>, fallback: @Composable () -> Unit) {
    val (userId, art) = ref
    LaunchedEffect(art) {
        if (ListeningArtCache.map.containsKey(art)) return@LaunchedEffect
        val bmp = withContext(Dispatchers.Default) {
            runCatching { Core.engine.listeningArt(userId, art) }.getOrNull()?.let { b -> chat.cipherline.nativeapp.core.ImageGuard.decode(b, 512)?.asImageBitmap() }
        }
        ListeningArtCache.map[art] = bmp
        while (ListeningArtCache.map.size > chat.cipherline.nativeapp.core.DeviceClass.pick(32, 12)) ListeningArtCache.map.remove(ListeningArtCache.map.keys.first())
    }
    val bmp = ListeningArtCache.map[art]
    if (bmp != null) Image(bmp, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) else fallback()
}

private fun fmt(ms: Long): String { val s = maxOf(0L, ms / 1000); return "${s / 60}:${(s % 60).toString().padStart(2, '0')}" }

/** A live position, ticking once a second only while on screen (desktop `Progress`). */
@Composable
private fun Progress(startedAt: Long, durationMs: Long) {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    WhileStarted(startedAt) { while (true) { now = System.currentTimeMillis(); delay(1000) } }
    val at = (now - startedAt).coerceIn(0L, durationMs)
    val f = at.toFloat() / durationMs
    Column(Modifier.padding(top = 4.dp).semantics { contentDescription = "${fmt(at)} of ${fmt(durationMs)}" }) {
        Box(Modifier.fillMaxWidth().height(4.dp).clip(RoundedCornerShape(2.dp)).background(ClHere.Colors.border)) {
            Box(Modifier.fillMaxWidth(f).fillMaxHeight().background(ClHere.Colors.ok, RoundedCornerShape(2.dp)))
        }
        Row(Modifier.fillMaxWidth().padding(top = 2.dp).clearAndSetSemantics { }, horizontalArrangement = Arrangement.SpaceBetween) {
            ClText(fmt(at), Cl.Roles.monoSm, ClTone.Tertiary)
            ClText(fmt(durationMs), Cl.Roles.monoSm, ClTone.Tertiary)
        }
    }
}
