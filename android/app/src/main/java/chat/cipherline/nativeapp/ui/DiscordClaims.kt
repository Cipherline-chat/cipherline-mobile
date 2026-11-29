package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonRow
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ClaimAuthorFfi
import uniffi.cl_ffi.ClaimNoticeFfi
import uniffi.cl_ffi.DiscordStatusFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ImportedAuthorFfi
import uniffi.cl_ffi.ReviewChannelFfi
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

/*
 * Discord claims on the phone (docs/specs/discord-claims-mobile.md; desktop ProfileDiscordSection, ClaimSlot, ClaimImportDialog,
 * DiscordClaimNotices, DiscordLinkMovedNotice, ImportedAuthor). A server that moved from Discord to Cipherline can carry its old
 * messages in; the person who wrote them proves their Discord account (on Discord's own page, in the SYSTEM browser: never a web view)
 * and the messages then show as them. Everything that decides ownership happens on the server; this app never sees a Discord id.
 * Text only: no Discord logo (owner rule).
 */

private val longDate: DateTimeFormatter get() = DateTimeFormatter.ofPattern("MMMM d, yyyy", Locale.getDefault())
private fun dateOf(iso: String?): String = iso?.let { runCatching { longDate.format(Instant.parse(it).atZone(ZoneId.systemDefault())) }.getOrNull() } ?: ""

/** "N messages … imported by @admin on <date>": the line the settings list, the claim sheet and the notice share. */
private fun importedBy(a: ClaimAuthorFfi) = "imported by ${a.importer}" + dateOf(a.importedAt).let { if (it.isEmpty()) "" else " on $it" }

/**
 * The shared Discord link state (desktop `useDiscordLink`): one store, so Settings, the "Not on Cipherline yet" card and the notices
 * never disagree. [connect] asks the server for a one-time URL, opens it in the SYSTEM browser, and waits: the status is re-read every
 * 3 s and whenever the app comes back to the front, for at most 10 minutes. The server's callback page ends on "you can close this tab";
 * nothing comes back to the app by URL, so no URL scheme or associated domain is needed.
 */
/**
 * The words for a failed Discord call. The core already maps every outcome to this feature's own wording (a missing route is the quiet
 * "not available" state, never an error), so only a core error's message is shown; anything else (a cancelled coroutine, a JNI
 * failure) is the caller's fallback. Never a raw exception text.
 */
private fun Throwable.discordSay(fallback: String): String =
    if (this is uniffi.cl_ffi.ClException) say(fallback) else fallback

object DiscordLink {
    var status by mutableStateOf<DiscordStatusFfi?>(null)
    var waitingSince by mutableStateOf<Long?>(null)
    var busy by mutableStateOf(false)
    var error by mutableStateOf<String?>(null)
    /** Bumped each time a link lands while we waited (consumers can react once). */
    var linkedTick by mutableIntStateOf(0)

    val waiting get() = waitingSince != null && status?.linked != true

    suspend fun refresh() {
        runCatching { withContext(Dispatchers.IO) { Core.engine.discordStatus() } }
            .onSuccess { s ->
                val landed = waitingSince != null && s.linked
                status = s
                if (landed) { waitingSince = null; linkedTick++ }
            }
            // A network failure keeps whatever we knew; before we knew anything it is the one error line.
            .onFailure { if (status == null) error = it.discordSay("Could not check your Discord link.") }
    }

    suspend fun connect(context: android.content.Context): Boolean {
        if (busy) return false
        busy = true; error = null
        return try {
            val url = withContext(Dispatchers.IO) { Core.engine.discordStartLink() }
            // The core already checked it is OUR start page (https, our host, the exact path, one `state`): open it in the browser.
            openExternalLink(context, url, app = true)
            waitingSince = System.currentTimeMillis()
            true
        } catch (e: Exception) {
            error = e.discordSay("Discord sign-in is unavailable right now. Try again in a minute."); false
        } finally { busy = false }
    }

    fun cancel() { waitingSince = null }

    suspend fun unlink(): Boolean {
        if (busy) return false
        busy = true; error = null
        return try { withContext(Dispatchers.IO) { Core.engine.discordUnlink() }; refresh(); true }
        catch (e: Exception) { error = e.discordSay("Could not unlink Discord. Try again."); false }
        finally { busy = false }
    }

    suspend fun setAutoClaim(on: Boolean): Boolean {
        val before = status ?: return false
        if (busy) return false
        busy = true; error = null; status = before.copy(autoClaim = on)
        return try { withContext(Dispatchers.IO) { Core.engine.discordSetAutoClaim(on) }; true }
        catch (e: Exception) { status = before; error = e.discordSay("Could not save. Try again."); false }
        finally { busy = false }
    }

    suspend fun ackMoved(): Boolean {
        val before = status ?: return false
        if (before.movedAwayAt == null) return false
        // Optimistic: the notice closes at once; it comes back only if the server refused.
        status = before.copy(movedAwayAt = null)
        return try { withContext(Dispatchers.IO) { Core.engine.discordAckMoved() }; true }
        catch (e: Exception) { status = before; error = e.discordSay("Could not dismiss that notice. Try again."); false }
    }
}

/** While a sign-in is open in the browser: poll, and re-read when the app returns to the front. Put it wherever the waiting state shows. */
@Composable
private fun DiscordWaitEffects() {
    val since = DiscordLink.waitingSince
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    if (since != null) {
        LaunchedEffect(since) {
            while (System.currentTimeMillis() - since < 10 * 60 * 1000L && DiscordLink.waitingSince == since) { delay(3000); DiscordLink.refresh() }
            if (DiscordLink.waitingSince == since) DiscordLink.cancel()
        }
        DisposableEffect(owner) {
            val obs = androidx.lifecycle.LifecycleEventObserver { _, e -> if (e == androidx.lifecycle.Lifecycle.Event.ON_RESUME) scope.launch { DiscordLink.refresh() } }
            owner.lifecycle.addObserver(obs); onDispose { owner.lifecycle.removeObserver(obs) }
        }
    }
}

// ── Settings → Profile → Showcase → Discord ─────────────────────────────────────────────────────────────────

@Composable
fun DiscordCard(previewClaims: List<ClaimAuthorFfi>? = null) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val link = DiscordLink
    val s = link.status
    val linked = s?.linked == true
    var claims by remember { mutableStateOf<List<ClaimAuthorFfi>?>(null) }
    var claimsError by remember { mutableStateOf<String?>(null) }
    var rowBusy by remember { mutableStateOf<String?>(null) }
    var confirmUnlink by remember { mutableStateOf(false) }
    var claiming by remember { mutableStateOf<ClaimAuthorFfi?>(null) }
    var deleting by remember { mutableStateOf<ClaimAuthorFfi?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    DiscordWaitEffects()
    LaunchedEffect(Unit) { if (link.status == null) link.refresh() }

    suspend fun loadClaims() {
        if (!linked) { claims = null; return }
        // (the dev-only gallery shows canned claims: the dev API has no Discord routes)
        if (previewClaims != null) { claims = previewClaims; return }
        runCatching { withContext(Dispatchers.IO) { Core.engine.discordClaims() } }
            .onSuccess { claims = it.authors; claimsError = null }
            .onFailure { claimsError = it.discordSay("Could not load your imported messages.") }
    }
    LaunchedEffect(linked, link.linkedTick) { loadClaims() }
    // An import finished / the link moved: re-read (desktop: discord:claims_changed, discord:link_changed).
    LaunchedEffect(Unit) {
        Core.events.collect { if (it is EngineEventFfi.Live && (it.name == "discord:claims_changed" || it.name == "discord:link_changed")) { link.refresh(); loadClaims() } }
    }

    val summary = when { s == null -> "Checking…"; !s.available -> "Not available yet"; linked -> "Linked"; else -> "Not linked" }
    SdCard("Discord", info = "When a server moves from Discord to Cipherline, your old messages can come with it. Link your Discord account to show them as you. Cipherline keeps only a scrambled form of your Discord account number, never your Discord name, email, servers or password.") {
        ClText(summary, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(bottom = 6.dp).semantics { heading() })
        when {
            s == null -> Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (link.error == null) androidx.compose.material3.CircularProgressIndicator(Modifier.size(18.dp), color = Cl.Colors.lume, strokeWidth = 2.dp)
                ClText(link.error ?: "Checking your Discord link…", Cl.Roles.bodySm, ClTone.Secondary)
                if (link.error != null) ClButton("Retry", { scope.launch { link.error = null; link.refresh() } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
            !s.available -> ClText("Linking Discord isn’t available on this Cipherline server yet.", Cl.Roles.bodySm, ClTone.Secondary)
            linked -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClIcon(ClIcons.Link, 20.dp, Cl.Colors.lume)
                    Column(Modifier.weight(1f)) {
                        ClText("Discord account linked", Cl.Roles.rowTitle)
                        ClText("Verified by signing in on Discord", Cl.Roles.caption, ClTone.Tertiary)
                    }
                }
                ClButton("Unlink", { confirmUnlink = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !link.busy)
            }
            link.waiting -> Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                androidx.compose.material3.CircularProgressIndicator(Modifier.size(18.dp), color = Cl.Colors.lume, strokeWidth = 2.dp)
                Column(Modifier.weight(1f).semantics { contentDescription = "Finish in your browser. Approve on Discord’s page, then come back." }) {
                    ClText("Finish in your browser", Cl.Roles.rowTitle)
                    ClText("Approve on Discord’s page (and answer there if it asks to move the link here), then come back. This updates by itself.", Cl.Roles.caption, ClTone.Tertiary)
                }
                ClButton("Cancel", { link.cancel() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
            else -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClText("Link your Discord account", Cl.Roles.rowTitle)
                ClText("You sign in on Discord’s own page. Only your account number is checked.", Cl.Roles.caption, ClTone.Tertiary)
                ClButton("Link Discord", { scope.launch { link.connect(ctx) } }, size = ClButtonSize.Sm, loading = link.busy, enabled = !link.busy)
            }
        }
        if (!linked && s?.available == true && s.movedAwayAt != null) {
            val on = dateOf(s.movedAwayAt)
            ClText("Your Discord account was moved to another Cipherline account${if (on.isNotEmpty()) " on $on" else ""}. Imported messages it claimed no longer show as you. To move it back, link Discord again (a Discord account can move once a day).",
                Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 8.dp))
        }
        link.error?.takeIf { s != null }?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(top = 8.dp).semantics { contentDescription = "Error: $it" }) }
        message?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.padding(top = 8.dp)) }

        if (linked && s != null) {
            SdRow("Show my imported Discord messages as me automatically", first = true,
                info = "When a server imports messages you wrote, they show with your name and picture right away, and you get a notice. Off: you are asked first.",
                control = { ClToggle(s.autoClaim, { v -> scope.launch { link.setAutoClaim(v) } }, enabled = !link.busy) })
            ClText("Your imported messages${claims?.let { " · ${it.size}" } ?: ""}", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 10.dp, bottom = 4.dp).semantics { heading() })
            val list = claims
            when {
                claimsError != null -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClText(claimsError ?: "", Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.weight(1f))
                    ClButton("Retry", { scope.launch { claimsError = null; loadClaims() } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
                list == null -> ClText("Loading…", Cl.Roles.bodySm, ClTone.Tertiary)
                list.isEmpty() -> ClText("None yet. When a server you are in imports messages you wrote on Discord, they show up here.", Cl.Roles.bodySm, ClTone.Tertiary)
                else -> Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    list.forEach { a ->
                        val state = if (a.claimed) (if (a.claimSource == "auto") "Shows as you (automatic)" else "Shows as you") else "Ready to claim"
                        Column(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            ClText(a.serverName, Cl.Roles.rowTitle)
                            ClText("${a.countLabel} · ${importedBy(a)} · $state", Cl.Roles.caption, ClTone.Tertiary)
                            ClButtonRow {
                                if (a.claimed) {
                                    ClButton("Unclaim", {
                                        scope.launch {
                                            rowBusy = a.authorId; message = null
                                            runCatching { withContext(Dispatchers.IO) { Core.engine.discordUnclaim(a.serverId, a.authorId) } }
                                                .onFailure { message = it.discordSay("That did not work. Try again.") }
                                            loadClaims(); rowBusy = null
                                        }
                                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, loading = rowBusy == a.authorId && deleting == null, enabled = rowBusy == null)
                                    if (a.messageCount > 0u) ClButton("Delete messages", { deleting = a }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, enabled = rowBusy == null)
                                } else ClButton("Review and claim", { claiming = a }, size = ClButtonSize.Sm, enabled = rowBusy == null)
                            }
                        }
                    }
                }
            }
        }
    }
    if (confirmUnlink) ConfirmDialog("Unlink Discord?", "Every imported message you claimed goes back to showing the name it had on Discord. You can link again later.", "Unlink", onConfirm = {
        confirmUnlink = false
        scope.launch { if (link.unlink()) claims = null }
    }, onDismiss = { confirmUnlink = false })
    deleting?.let { a ->
        val (title, body) = uniffi.cl_ffi.discordDeleteConfirmText(a.countLabel, a.serverName).let { it[0] to it[1] }
        ConfirmDialog(title, body, "Delete", onConfirm = {
            deleting = null
            scope.launch {
                rowBusy = a.authorId; message = null
                runCatching { withContext(Dispatchers.IO) { Core.engine.discordDeleteMine(a.serverId, a.authorId) } }
                    .onSuccess { n -> message = "${if (n == 1u) "1 message" else "$n messages"} deleted from ${a.serverName}." }
                    .onFailure { message = it.discordSay("Not deleted. Try again.") }
                loadClaims(); rowBusy = null
            }
        }, onDismiss = { deleting = null })
    }
    claiming?.let { a -> DiscordClaimSheet(a, "claim", onDone = { claiming = null }, onChanged = { scope.launch { loadClaims() } }) }
}

// ── The claim sheet (desktop ClaimImportDialog): "Show these messages as you?" and the auto-claim notice ─────────────

/** Open a channel at a message ("Review them" → Show): the channel opens, then scrolls to and highlights the message. */
private fun showMessage(channelId: String, messageId: String) {
    chat.cipherline.nativeapp.core.Push.openRequests.value = channelId
    chat.cipherline.nativeapp.core.Push.jumpRequest.value = channelId to messageId
}

@Composable
fun DiscordClaimSheet(author: ClaimAuthorFfi, mode: String, onDone: () -> Unit, onChanged: (() -> Unit)? = null, canShow: Boolean = author.member) {
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var reviewOpen by remember { mutableStateOf(false) }
    var review by remember { mutableStateOf<List<ReviewChannelFfi>?>(null) }
    var reviewError by remember { mutableStateOf<String?>(null) }
    var reported by remember { mutableStateOf(false) }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDone)
    LaunchedEffect(reviewOpen) {
        if (!reviewOpen || review != null) return@LaunchedEffect
        reviewError = null
        runCatching { withContext(Dispatchers.IO) { Core.engine.discordReview(author.serverId, author.authorId) } }
            .onSuccess { review = it }.onFailure { reviewError = it.discordSay("Could not load the list. Try again.") }
    }
    fun run(kind: String) {
        if (busy != null) return
        busy = kind; error = null
        scope.launch {
            try {
                withContext(Dispatchers.IO) {
                    when (kind) {
                        "claim" -> Core.engine.discordClaim(author.serverId, author.authorId)
                        "unclaim" -> Core.engine.discordUnclaim(author.serverId, author.authorId)
                        else -> { reported = true; if (!Core.engine.discordReport(author.serverId, author.authorId)) error = "Unclaimed. The person who imported these has left Cipherline, so there is no one to report." }
                    }
                }
                onChanged?.invoke()
                if (kind != "report") sheet.close()
            } catch (e: Exception) {
                if (kind == "report") reported = false
                error = e.discordSay(if (kind == "claim") "Could not claim these messages. Try again." else "That did not work. Try again.")
            } finally { busy = null }
        }
    }
    val title = if (mode == "auto") "Your Discord messages now show as you" else "Show these messages as you?"
    ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(title, Cl.Roles.modalTitle, modifier = Modifier.semantics { heading() })
            ClText(author.serverName, Cl.Roles.caption, ClTone.Tertiary)
            ClText(
                if (mode == "auto") "${author.countLabel} you wrote on Discord, ${importedBy(author)}, now show with your name, picture and profile, because your linked Discord account matches."
                else "${author.countLabel} in ${author.serverName}, ${importedBy(author)}, will show as you: your name, picture and profile, to everyone in that server.",
                Cl.Roles.body, ClTone.Secondary)
            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { reviewOpen = !reviewOpen }
                .semantics(mergeDescendants = true) { contentDescription = if (reviewOpen) "Review them, expanded" else "Review them, collapsed" },
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClIcon(if (reviewOpen) ClIcons.ChevronDown else ClIcons.ChevronRight, 14.dp, Cl.Colors.lume)
                ClText("Review them", Cl.Roles.actionItem, ClTone.Accent)
            }
            if (reviewOpen) Column(Modifier.semantics { contentDescription = "Where these messages are" }, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                val r = review
                when {
                    reviewError != null -> ClText(reviewError ?: "", Cl.Roles.bodySm, ClTone.Careful)
                    r == null -> ClText("Loading…", Cl.Roles.bodySm, ClTone.Tertiary)
                    r.isEmpty() -> ClText("None of them are in channels you can see.", Cl.Roles.bodySm, ClTone.Tertiary)
                    else -> r.forEach { c ->
                        val name = remember(c.channelId) { runCatching { Core.engine.serverLayout(author.serverId)?.channels?.firstOrNull { it.channelId == c.channelId }?.name }.getOrNull()?.let { "#$it" } }
                        val span = listOfNotNull(dateOf(c.firstAt).ifEmpty { null }, dateOf(c.lastAt).ifEmpty { null }).distinct().let { if (it.size == 2) "${it[0]} to ${it[1]}" else it.firstOrNull() ?: "" }
                        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            ClIcon(ClIcons.Hash, 14.dp, Cl.Colors.faint)
                            Column(Modifier.weight(1f)) {
                                ClText(name ?: "A channel", Cl.Roles.rowTitle, maxLines = 1)
                                ClText(c.countLabel + if (span.isNotEmpty()) " · copied from messages sent $span" else "", Cl.Roles.caption, ClTone.Tertiary)
                            }
                            if (canShow && c.messageIds.isNotEmpty()) ClButton("Show", { showMessage(c.channelId, c.messageIds[0]); sheet.close() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                        }
                    }
                }
            }
            ClText(
                if (mode == "auto") "Not yours? Report unclaims them and tells our team. You can turn automatic claiming off in Settings, Profile, Showcase, Discord."
                else "You can undo this any time in Settings, Profile, Showcase, Discord, and you can delete these messages there too.",
                Cl.Roles.caption, ClTone.Tertiary)
            if (reported && error == null) ClText("Unclaimed and reported. Our team will look at this import.", Cl.Roles.bodySm, ClTone.Accent, modifier = Modifier.semantics { contentDescription = "Unclaimed and reported" })
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.semantics { contentDescription = "Error: $it" }) }
            if (mode == "auto") ClButtonRow {
                if (!reported) {
                    ClButton("Report", { run("report") }, variant = ClButtonVariant.Ghost, icon = ClIcons.Report, loading = busy == "report", enabled = busy == null)
                    ClButton("Unclaim", { run("unclaim") }, variant = ClButtonVariant.Ghost, loading = busy == "unclaim", enabled = busy == null)
                }
                ClButton("OK", { sheet.close() }, enabled = busy == null)
            } else ClButtonRow {
                ClButton("Cancel", { sheet.close() }, variant = ClButtonVariant.Ghost, enabled = busy == null)
                ClButton("Claim ${author.countLabel}", { run("claim") }, loading = busy == "claim", enabled = busy == null)
            }
        }
    }
}

// ── "Not on Cipherline yet" (desktop UnclaimedAuthorCard + ClaimSlot) ────────────────────────────────────────

/** The original author's picture: an encrypted attachment of the channel; the initial on a stable hue when it is gone. */
@Composable
fun ImportedAvatar(v: ImportedAuthorFfi, size: Dp, modifier: Modifier = Modifier) {
    val bytes by produceState<ByteArray?>(null, v.avatar?.attachmentId) {
        value = v.avatar?.let { a -> runCatching { withContext(Dispatchers.IO) { Core.engine.importedAvatar(a.attachmentId, a.fileKeyB64, a.fileNonceB64) } }.getOrNull() }
    }
    // Decoded off the main thread, bounded (a full-size upload was decoded to its native resolution inside composition for a 20-40 dp circle).
    val px = with(androidx.compose.ui.platform.LocalDensity.current) { (size.toPx() * 2).toInt().coerceIn(64, 512) }
    val bmp by produceState<androidx.compose.ui.graphics.ImageBitmap?>(null, bytes, px) {
        value = bytes?.let { b -> withContext(Dispatchers.Default) { chat.cipherline.nativeapp.core.ImageGuard.decode(b, px)?.asImageBitmap() } }
    }
    Box(modifier.size(size).clip(CircleShape), contentAlignment = Alignment.Center) {
        val shown = bmp
        if (shown != null) Image(shown, null, Modifier.size(size), contentScale = ContentScale.Crop)
        else {
            // A theme token tinted per author (hue from the opaque ref): no colour literals.
            val hsv = FloatArray(3).also { android.graphics.Color.colorToHSV(Cl.Colors.lume.toArgb(), it) }
            val tint = Color.hsv((hsv[0] + v.hue.toFloat()) % 360f, hsv[1].coerceAtLeast(0.35f), hsv[2].coerceAtLeast(0.7f))
            Box(Modifier.size(size).background(tint), contentAlignment = Alignment.Center) {
                ClText(v.initial, androidx.compose.ui.text.TextStyle(fontSize = (size.value * 0.42f).sp, fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold), color = Cl.Colors.abyss)
            }
        }
    }
}

@Composable
fun ImportedAuthorSheet(v: ImportedAuthorFfi, serverId: String?, onClose: () -> Unit) {
    val card = remember(v.kind) { uniffi.cl_ffi.importedCardText(v.kind) }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onClose)
    var claimDialog by remember { mutableStateOf<ClaimAuthorFfi?>(null) }
    ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.semantics(mergeDescendants = true) {}) {
                ImportedAvatar(v, 48.dp)
                Column(Modifier.weight(1f)) {
                    ClText(v.name, Cl.Roles.modalTitle, maxLines = 2)
                    v.username?.let { ClText("@$it", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1) }
                }
            }
            ClText(card[0], Cl.Roles.rowTitle, modifier = Modifier.semantics { heading() })
            ClText(card[1], Cl.Roles.bodySm, ClTone.Secondary)
            if (v.kind == "user" && serverId != null) ClaimSlot(serverId, v.authorRef) { claimDialog = it }
            ClButton("Close", { sheet.close() }, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
    // The dialog outlives the card (it closes on any outside tap).
    claimDialog?.let { a -> DiscordClaimSheet(a, "claim", onDone = { claimDialog = null; onClose() }) }
}

/** "Is this you? Claim with Discord": link (system browser) or, when linked, whether THIS author is yours. */
@Composable
private fun ClaimSlot(serverId: String, authorRef: String, onClaim: (ClaimAuthorFfi) -> Unit) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val link = DiscordLink
    val s = link.status
    val linked = s?.linked == true
    // undefined (still checking) | null (no match) | author
    var checked by remember { mutableStateOf(false) }
    var match by remember { mutableStateOf<ClaimAuthorFfi?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    DiscordWaitEffects()
    LaunchedEffect(Unit) { if (link.status == null) link.refresh() }
    LaunchedEffect(linked, serverId, authorRef, link.linkedTick) {
        checked = false; error = null; match = null
        if (!linked) return@LaunchedEffect
        runCatching { withContext(Dispatchers.IO) { Core.engine.discordClaimable(serverId) } }
            .onSuccess { r -> match = r.authors.firstOrNull { it.authorId == authorRef } }
            .onFailure { error = it.discordSay("Could not check right now. Try again.") }
        checked = true
    }
    Column(Modifier.fillMaxWidth().padding(top = 4.dp).heightIn(min = 48.dp).semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        when {
            s == null -> ClText("Checking…", Cl.Roles.bodySm, ClTone.Tertiary)
            !s.available -> ClText("Claiming imported messages isn’t available on this Cipherline server yet.", Cl.Roles.bodySm, ClTone.Tertiary)
            !linked -> if (link.waiting) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                androidx.compose.material3.CircularProgressIndicator(Modifier.size(16.dp), color = Cl.Colors.lume, strokeWidth = 2.dp)
                Column(Modifier.weight(1f)) {
                    ClText("Finish in your browser", Cl.Roles.rowTitle)
                    ClText("Approve on Discord’s page, then come back. This updates by itself.", Cl.Roles.caption, ClTone.Tertiary)
                }
                ClButton("Cancel", { link.cancel() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            } else {
                ClText("Is this you?", Cl.Roles.rowTitle)
                ClText("Sign in with Discord to prove it. These messages then show with your Cipherline name and picture.", Cl.Roles.caption, ClTone.Tertiary)
                link.error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
                ClButton("Claim with Discord", { scope.launch { link.connect(ctx) } }, size = ClButtonSize.Sm, loading = link.busy, enabled = !link.busy)
            }
            !checked -> ClText("Checking your Discord account…", Cl.Roles.bodySm, ClTone.Tertiary)
            error != null -> ClText(error ?: "", Cl.Roles.bodySm, ClTone.Careful)
            match == null -> ClText("Your linked Discord account didn’t write these messages.", Cl.Roles.bodySm, ClTone.Secondary)
            match?.claimed == true -> ClText("You already claimed these messages.", Cl.Roles.bodySm, ClTone.Secondary)
            else -> {
                ClText("These are yours", Cl.Roles.rowTitle)
                ClText("Your linked Discord account wrote these messages.", Cl.Roles.caption, ClTone.Tertiary)
                ClButton("Claim these messages", { match?.let(onClaim) }, size = ClButtonSize.Sm)
            }
        }
    }
}

// ── Notices (desktop DiscordClaimNotices + DiscordLinkMovedNotice), mounted once for a signed-in account ───────────

@Composable
fun DiscordNoticeHost() {
    var tick by remember { mutableIntStateOf(0) }
    val link = DiscordLink
    LaunchedEffect(Unit) {
        Core.events.collect {
            if (it is EngineEventFfi.Live && (it.name == "discord:claims_changed" || it.name == "discord:link_changed")) tick++
        }
    }
    LaunchedEffect(tick) { link.refresh() }
    val s = link.status
    // Owner 2026-11-24: "remove the pop up that says your messages show up as you on the phone. I only care about this on PC".
    // The claim notices ("Your Discord messages now show as you" / "Show these messages as you?") are desktop-only: the phone neither
    // shows nor acknowledges them (so the PC still does). Claiming by hand stays (Settings > Discord card, imported-author sheet).
    // The security notice "Your Discord link was moved" still shows here.
    if (s != null && !s.linked && s.movedAwayAt != null) { DiscordMovedNotice(s); return }
}

@Composable
internal fun DiscordMovedNotice(s: DiscordStatusFfi) {
    val scope = rememberCoroutineScope()
    val on = dateOf(s.movedAwayAt)
    var busy by remember { mutableStateOf(false) }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet({ scope.launch { DiscordLink.ackMoved() } })
    ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Your Discord link was moved", Cl.Roles.modalTitle, modifier = Modifier.semantics { heading() })
            if (on.isNotEmpty()) ClText("On $on", Cl.Roles.caption, ClTone.Tertiary)
            ClText("The Discord account that was linked here is now linked to another Cipherline account. Someone signed in to that Discord account there and chose to move it.", Cl.Roles.body, ClTone.Secondary)
            ClText("Imported Discord messages it claimed no longer show as you.", Cl.Roles.body, ClTone.Secondary)
            ClText("Not you? Change your Discord password, then link Discord again from Settings, Profile, Showcase, Discord to move it back. A Discord account can move once a day.", Cl.Roles.caption, ClTone.Tertiary)
            DiscordLink.error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            ClButton("OK", { busy = true; scope.launch { DiscordLink.ackMoved(); busy = false } }, loading = busy, fullWidth = true)
        }
    }
}

/** Dev gallery only (src/devstack): the moved-away notice from a canned status. */
@Composable
internal fun DiscordMovedNoticePreview() = DiscordMovedNotice(DiscordStatusFfi(available = true, linked = false, autoClaim = true, verifiedAt = null, movedAwayAt = "2026-11-21T10:00:00Z"))
