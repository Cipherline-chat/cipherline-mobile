package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.MyIntegrationsFfi

/**
 * Settings → Activity & Style → Activity (desktop `ActivityStylePane`'s first group:
 * `ConnectionsPane` + `MostPlayedSetting`): what friends can see you up to, all OFF until you turn
 * it on.
 *  - Listening status: NOT here (removed 2026-11-20, owner): desktop shares what its computer's media
 *    controls play; a phone cannot read other apps' players (SOC-070), so the row did nothing.
 *  - Spotify showcase: up to three public playlists / albums (public links, no Spotify account,
 *    no OAuth) — the full editor: per-link check, the server's own refusal, Save / Cancel, and what
 *    your profile shows. Drawn only when the server offers it (desktop: dormant = not drawn).
 *  - Most played: the account-wide opt-in (rides the encrypted achievements slot; a tie resolves to
 *    off). Off also deletes what was published. Play time itself is counted on a computer.
 * Steam lives under Profile → Showcase (desktop moved it there), with its stats toggle.
 */
@Composable
fun ActivityGroup() {
    var mine by remember { mutableStateOf<MyIntegrationsFfi?>(null) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        runCatching { withContext(Dispatchers.IO) { Core.engine.myIntegrations() } }.onSuccess { mine = it }.onFailure { failed = true }
    }
    // ios-profile item 8 (owner 2026-11-20): the "Listening status" card is gone — it was an info-only row (a phone cannot read
    // other apps' players; sharing is set per device on desktop). Friends' listening status is still SHOWN unchanged.
    mine?.let { m -> if (m.spotifyShowcase) SpotifyShowcaseCard(m) { mine = it } }
    if (failed) ClText("Could not load your connections. Close Settings and open it again to retry.", Cl.Roles.caption, ClTone.Careful)
    MostPlayedCard()
}

private const val SPOTIFY_MAX = 3

@Composable
private fun SpotifyShowcaseCard(m: MyIntegrationsFfi, onSaved: (MyIntegrationsFfi) -> Unit) {
    val scope = rememberCoroutineScope()
    val ctx = LocalContext.current
    val saved = m.spotifyLinks
    var drafts by remember(saved) { mutableStateOf(List(SPOTIFY_MAX) { saved.getOrNull(it) ?: "" }) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var done by remember { mutableStateOf<String?>(null) }
    val filled = drafts.map { it.trim() }.filter { it.isNotEmpty() }
    val bad = drafts.map { it.isNotBlank() && !Core.engine.isSpotifyLink(it) }
    val invalid = bad.any { it }
    val dirty = filled != saved
    fun save() {
        if (busy || invalid || !dirty) return
        busy = true; error = null; done = null
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { Core.engine.saveSpotifyShowcase(filled) } }
                .onSuccess { titles ->
                    done = if (titles.isNotEmpty()) "Spotify showcase saved. It shows on your profile now." else "Spotify showcase removed from your profile."
                    runCatching { withContext(Dispatchers.IO) { Core.engine.myIntegrations() } }.onSuccess(onSaved)
                }
                .onFailure { error = it.message?.removePrefix("Failed: ")?.ifBlank { null } ?: "Could not save. Check the links and try again." }
            busy = false
        }
    }
    SdCard("Spotify showcase", info = "Up to three public playlists or albums (Spotify: Share → Copy link). People open them from your profile; no Spotify account is connected.") {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            drafts.forEachIndexed { i, d ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    val state = if (d.isBlank()) "empty" else if (bad[i]) "bad" else "ok"
                    Box(Modifier.size(20.dp).semantics { contentDescription = when (state) { "bad" -> "Not a playlist or album link"; "ok" -> "Looks right"; else -> "" } }, contentAlignment = Alignment.Center) {
                        when (state) {
                            "empty" -> MusicNoteGlyph(15.dp, Cl.Colors.faint)
                            "bad" -> ClIcon(ClIcons.Close, 15.dp, Cl.Colors.flash)
                            else -> ClIcon(ClIcons.Check, 15.dp, Cl.Colors.ok)
                        }
                    }
                    ClInput(d, { v -> drafts = drafts.mapIndexed { j, x -> if (j == i) v.take(300) else x }; error = null; done = null }, Modifier.weight(1f),
                        placeholder = if (i == 0) "https://open.spotify.com/playlist/…" else "Spotify link ${i + 1}", enabled = !busy,
                        keyboard = androidx.compose.ui.text.input.KeyboardType.Uri,
                        imeAction = androidx.compose.ui.text.input.ImeAction.Done, onImeAction = ::save)
                }
            }
            if (invalid) ClText("Use a link to a Spotify playlist or album, like open.spotify.com/playlist/…", Cl.Roles.caption, ClTone.Careful)
            error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
            done?.let { ClText(it, Cl.Roles.caption, ClTone.Ok) }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                ClButton(if (busy) "Checking links" else "Save showcase", ::save, size = ClButtonSize.Sm, enabled = dirty && !invalid && !busy, loading = busy)
                if (dirty && !busy) ClButton("Cancel", { drafts = List(SPOTIFY_MAX) { saved.getOrNull(it) ?: "" }; error = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
            if (m.spotifyLinks.isNotEmpty() && !dirty) {
                ClText("On your profile:", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 4.dp))
                m.spotifyTitles.zip(m.spotifyLinks).forEach { (title, url) ->
                    Row(Modifier.fillMaxWidth().padding(vertical = 2.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        PlatformLogoMark(PLATFORM_LOGOS.getValue("spotify"), 16.dp)
                        ClText(title, Cl.Roles.bodySm, maxLines = 1, modifier = Modifier.weight(1f))
                        ClButton("Open", { openExternalLink(ctx, url) }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, contentDescription = "Open $title in Spotify")
                    }
                }
            }
        }
    }
}

@Composable
private fun MostPlayedCard() {
    val scope = rememberCoroutineScope()
    var on by remember { mutableStateOf<Boolean?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        on = withContext(Dispatchers.IO) { runCatching { org.json.JSONObject(Core.engine.achSnapshot()).optBoolean("most_played", false) }.getOrDefault(false) }
    }
    SdCard("Most played", info = "Friends see your top three games of the last 7 days. Play time is counted by the desktop app; turning this off deletes what was shared.") {
        val v = on ?: false
        SdRow("Show my most played games to friends",
            icon = ClIcons.Gamepad, tone = if (v) SdTone.Lume else SdTone.Dim, first = true, enabled = on != null,
            control = {
                ClToggle(v, { next ->
                    on = next; error = null
                    scope.launch {
                        runCatching { withContext(Dispatchers.IO) { Core.engine.setMostPlayed(next) } }
                            .onFailure { if (!next) error = "Turned off. Deleting what was shared failed; your computer deletes it next time it starts." }
                    }
                }, enabled = on != null)
            })
        error?.let { ClText(it, Cl.Roles.caption, ClTone.Warm, modifier = Modifier.padding(top = 6.dp)) }
    }
}

/**
 * Profile → Showcase → Steam: "Show Steam stats on my profile" (`PUT /steam/stats`) — only when the
 * server can read Steam stats; otherwise desktop's line saying so.
 */
@Composable
fun SteamStatsToggle(myUserId: String) {
    val scope = rememberCoroutineScope()
    var avail by remember { mutableStateOf<Boolean?>(null) }
    var shown by remember { mutableStateOf<Boolean?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(myUserId) {
        avail = runCatching { withContext(Dispatchers.IO) { Core.engine.myIntegrations().steamData } }.getOrNull()
        if (avail == true) shown = runCatching { withContext(Dispatchers.IO) { Core.engine.steamCard(myUserId, true)?.statsHidden?.not() } }.getOrNull() ?: true
    }
    when (avail) {
        null -> {}
        false -> ClText("Steam stats (level, games, hours) are not switched on for this Cipherline server yet. Your verified Steam account still shows.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 8.dp))
        true -> Column(Modifier.padding(top = 8.dp)) {
            SdRow("Show Steam stats on my profile", info = "Your Steam level, games, hours and recent achievements, shown to whoever can see your links.", first = true, enabled = shown != null,
                control = {
                    ClToggle(shown ?: true, { v ->
                        if (busy) return@ClToggle
                        busy = true; shown = v; error = null
                        scope.launch {
                            runCatching { withContext(Dispatchers.IO) { Core.engine.setSteamStatsShown(v) } }
                                .onFailure { shown = !v; error = it.message?.removePrefix("Failed: ")?.ifBlank { null } ?: "Could not save. Try again in a moment." }
                            busy = false
                        }
                    }, enabled = shown != null && !busy)
                })
            if (shown == false) ClText("Hidden. Only you can see your Steam stats preview, under Profile → Integrations.", Cl.Roles.caption, ClTone.Tertiary)
            error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
        }
    }
}

