package chat.cipherline.nativeapp.ui

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClChip
import chat.cipherline.nativeapp.design.ClChipTone
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.avatarColor
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.ConcurrentHashMap

// Server lifecycle UI (docs/handoff/srv-lifecycle.md): server icons, Create Server, Leave, Invite
// people (limits + friends), Server Options (Notifications · Identity · Storage + owner Danger
// zone), rail folders, the storage banner. Core: `cl-sync/src/server_life.rs`.

private fun err(t: Throwable, fallback: String) = t.message?.removePrefix("Failed: ")?.takeIf { it.isNotBlank() } ?: fallback

/** Decoded server icons / banners, keyed by attachment id (a new upload is a new id). */
object ServerImages {
    /** Bounded (perf-1): 40 MiB on a normal phone, 40 % of that on a low-end one; an evicted picture is fetched again. */
    private val cache = chat.cipherline.nativeapp.core.BoundedImages(chat.cipherline.nativeapp.core.DeviceClass.cacheBytes(40 * 1024 * 1024))
    fun clear() { cache.clear(); chat.cipherline.nativeapp.design.AnimatedMedia.clear() }
    fun cached(att: String?): ImageBitmap? = att?.let { cache[it] }
    /** The first frame. An animated picture (GIF / animated WebP / APNG) also keeps its bytes in [AnimatedMedia] under the attachment id, which `ClAnimatedPicture` plays. */
    private fun still(att: String, b: ByteArray, maxPx: Int, banner: Boolean = false): ImageBitmap? {
        chat.cipherline.nativeapp.design.AnimatedMedia.offer(att, b)
        // ui-4: a banner spans the whole screen width (1080+ px on a phone): it was decoded at 512 px (2x sampled, then
        // upscaled ~2x on screen = soft). Banners now decode at full size, mipmapped (ImageGuard.decodeBanner).
        val bmp = (if (banner) chat.cipherline.nativeapp.core.ImageGuard.decodeBanner(b) else chat.cipherline.nativeapp.core.ImageGuard.decode(b, maxPx))
            ?: chat.cipherline.nativeapp.design.AnimatedMedia.firstFrame(b, maxPx)
        return bmp?.asImageBitmap()?.also { cache[att] = it }
    }
    suspend fun load(serverId: String, att: String, banner: Boolean): ImageBitmap? = withContext(Dispatchers.IO) {
        cache[att]?.takeUnless { chat.cipherline.nativeapp.design.AnimatedMedia.needsBytes(att) }
            // speed round (lane C twin): a STILL icon draws from its stored encrypted thumbnail (no fetch, no decrypt of the upload). Banners are drawn
            // across the full screen width, so they keep their full-size decode.
            ?: (if (banner) null else runCatching { Core.engine.serverThumbGet(serverId, false, ICON_THUMB_PX.toUInt()) }.getOrNull()
                ?.let { chat.cipherline.nativeapp.core.ImageGuard.decode(it, ICON_THUMB_PX) }?.asImageBitmap()?.also { cache[att] = it })
            ?: runCatching { Core.engine.serverImage(serverId, banner) }.getOrNull()?.let { bytes ->
                still(att, bytes, 512, banner)?.also { img ->
                    if (!banner && !chat.cipherline.nativeapp.design.AnimatedMedia.isAnimated(bytes))
                        chat.cipherline.nativeapp.core.Thumbs.encode(img.asAndroidBitmap(), ICON_THUMB_PX)?.let { runCatching { Core.engine.serverThumbPut(serverId, false, ICON_THUMB_PX.toUInt(), it) } }
                }
            }
            ?: cache[att]
    }
    private const val ICON_THUMB_PX = 256
    suspend fun loadInline(att: String, key: String, nonce: String): ImageBitmap? = withContext(Dispatchers.IO) {
        cache[att]?.takeUnless { chat.cipherline.nativeapp.design.AnimatedMedia.needsBytes(att) }
            ?: runCatching { Core.engine.inlineImage(att, key, nonce) }.getOrNull()?.let { still(att, it, 4096) }
            ?: cache[att]
    }
}

private fun initials(name: String) = name.split(' ', '-', '_').filter { it.isNotBlank() }.take(2).joinToString("") { it.first().uppercase() }.ifBlank { "?" }

/** Desktop `ServerIcon`: the decrypted icon, else a solid colour from the id with dark initials. */
@Composable
fun ServerIconImage(serverId: String, name: String, attachment: String?, size: Dp, radius: Dp = Cl.Radii.sm.dp, inline: Triple<String, String, String>? = null) {
    var bmp by remember(attachment) { mutableStateOf(ServerImages.cached(attachment)) }
    LaunchedEffect(attachment, inline) {
        if ((bmp == null || chat.cipherline.nativeapp.design.AnimatedMedia.needsBytes(attachment)) && attachment != null) bmp = if (inline != null) ServerImages.loadInline(inline.first, inline.second, inline.third) else ServerImages.load(serverId, attachment, false)
    }
    val shape = RoundedCornerShape(radius)
    val b = bmp
        // Owner 2026-11-19: only the server you are in animates; every other icon is its still first frame (and decodes no frames).
    val animate = chat.cipherline.nativeapp.design.shouldAnimateServerIcon(
        isCurrentServer = serverId == chat.cipherline.nativeapp.design.LocalCurrentServerId.current,
        reducedMotion = chat.cipherline.nativeapp.design.LocalReduceMotion.current,
        autoplayGifs = remember { autoplayGifs() })
    if (b != null) chat.cipherline.nativeapp.design.ClAnimatedPicture(attachment, b, Modifier.size(size).clip(shape), name, allowed = animate)
    else Box(Modifier.size(size).background(avatarColor(serverId), shape), contentAlignment = Alignment.Center) {
        ClText(initials(name), TextStyle(fontFamily = Cl.Fonts.fredoka, fontWeight = FontWeight(600), fontSize = (size.value * 0.28f).sp, lineHeight = (size.value * 0.34f).sp), color = chat.cipherline.nativeapp.design.ClDark.Colors.abyss, maxLines = 1)   // dark ink on the tile colour in every theme (as avatars)
    }
}

@Composable
internal fun DialogCard(onDismiss: () -> Unit, content: @Composable () -> Unit) {
    androidx.compose.ui.window.Dialog(onDismissRequest = onDismiss) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) { content() }
    }
}

/** Desktop CreateServerModal as a bottom sheet (mobile UX): name + Create, then "Import from a Discord template" (a pushed full page). */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun CreateServerDialog(onDismiss: () -> Unit, onCreated: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var importing by remember { mutableStateOf(false) }
    if (importing) { DiscordTemplateImportScreen(onBack = { importing = false }, onCreated = onCreated); return }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss, canDismiss = { !busy })
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }   // usability2 #4
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ClText("Create a Server", Cl.Roles.modalTitle)
            ClText("Invite-only. Share an invite link after you create it.", Cl.Roles.bodySm, ClTone.Secondary)
            ClInput(name, { name = Core.engine.filterServerName(it); error = null }, label = "Server name", placeholder = "My Awesome Server", helper = "Letters, numbers, spaces and . - _ '  ·  ${name.length}/50", error = error)
            ClButton("Create server", {
                scope.launch {
                    busy = true; error = null
                    // Egg (desktop noteServerCreated): your FIRST server, judged against the loaded list (null = not loaded: say nothing).
                    val me = runCatching { Core.me }.getOrNull()
                    val ownedBefore = Core.engine.servers()?.count { it.ownerUserId == me }?.toUInt()
                    runCatching { Core.engine.createServer(name) }.onSuccess { r -> onCreated(r); runCatching { Core.engine.momentServerCreated(ownedBefore) }.getOrNull()?.let { Moments.request(it) } }.onFailure { error = err(it, "Failed to create server") }
                    busy = false
                }
            }, enabled = name.isNotBlank() && !busy, loading = busy, fullWidth = true)
            ClText("or", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.align(Alignment.CenterHorizontally))
            ClButton("Import from a Discord template", { importing = true }, variant = ClButtonVariant.Ghost, icon = ClIcons.Download, enabled = !busy, fullWidth = true)
        }
    }
}

/** Desktop leave confirm: `Leave "X"?` — "You'll need a new invite to rejoin. Your messages will remain visible to other members." */
@Composable
fun LeaveServerDialog(server: uniffi.cl_ffi.ServerFfi, onDismiss: () -> Unit, onLeft: () -> Unit) {
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    DialogCard(onDismiss) {
        ClText("Leave “${server.name}”?", Cl.Roles.modalTitle)
        ClText("You'll need a new invite to rejoin. Your messages will remain visible to other members.", Cl.Roles.bodySm, ClTone.Secondary)
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            ClButton("Leave Server", {
                scope.launch {
                    busy = true; error = null
                    runCatching { Core.engine.leaveServer(server.serverId) }.onSuccess { EggTrack.serverLeft(server.serverId); onLeft() }.onFailure { error = err(it, "Couldn’t leave the server.") }
                    busy = false
                }
            }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, enabled = !busy, loading = busy)
        }
    }
}

// ── Invite people (desktop ServerInviteModal) ──────────────────────────────────────────

private val EXPIRY = listOf("30 minutes" to 1800L, "1 hour" to 3600L, "6 hours" to 21600L, "12 hours" to 43200L, "1 day" to 86400L, "7 days" to 604800L, "30 days" to 2592000L, "Never" to null)
private val USES = listOf("1" to 1L, "5" to 5L, "10" to 10L, "25" to 25L, "50" to 50L, "100" to 100L, "No limit" to null)

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun InvitePeopleSheet(server: uniffi.cl_ffi.ServerFfi, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    val clipboard = androidx.compose.ui.platform.LocalClipboardManager.current
    var link by remember { mutableStateOf<uniffi.cl_ffi.InviteLinkFfi?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    // Desktop's chip rows + "Custom…" fields (same widgets as the Invites tab). A chip makes ONE invite at
    // once; a custom value waits for "Create with these limits".
    var expiryPick by remember { mutableStateOf(604800L) }
    var usesPick by remember { mutableStateOf(-1L) }
    var customExpiry by remember { mutableStateOf("2") }
    var customUnit by remember { mutableStateOf("hours") }
    var customUses by remember { mutableStateOf("3") }
    var made by remember { mutableStateOf<String?>(null) } // a link THIS sheet made and nobody has seen yet
    var shared by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var sent by remember { mutableStateOf(setOf<String>()) }
    val friends = remember { Core.engine.friends()?.accepted.orEmpty().sortedBy { it.username.lowercase() } }
    // Open on the newest usable invite; otherwise make one with the defaults (7 days, unlimited).
    LaunchedEffect(server.serverId) {
        busy = true
        runCatching { withContext(Dispatchers.IO) { Core.engine.reusableInvite(server.serverId) ?: Core.engine.createInviteWith(server.serverId, 604800L, null).also { made = it.code } } }
            .onSuccess { link = it }.onFailure { error = err(it, "Couldn’t create an invite.") }
        busy = false
    }
    fun remake(e: Long?, u: Long?) {
        scope.launch {
            busy = true; error = null; copied = false
            val old = made.takeIf { !shared }
            runCatching { withContext(Dispatchers.IO) { Core.engine.createInviteWith(server.serverId, e, u) } }
                .onSuccess { link = it; made = it.code; shared = false; sent = emptySet(); old?.let { c -> scope.launch(Dispatchers.IO) { runCatching { Core.engine.revokeInviteCode(server.serverId, c) } } } }
                .onFailure { error = err(it, "Couldn’t create an invite.") }
            busy = false
        }
    }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    // ui-3 #5 (owner 2026-11-17: "comes up way too high"): a partial sheet — its content up to ~62 % of the
    // screen, the rest (limits, friends) scrolls inside it.
    val inviteMaxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.62f).dp
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().heightIn(max = inviteMaxH).navigationBarsPadding().imePadding().padding(horizontal = 16.dp).padding(bottom = 16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Invite people to ${server.name}", Cl.Roles.modalTitle)
            val l = link
            Row(Modifier.fillMaxWidth().background(Cl.Colors.sink, RoundedCornerShape(Cl.Radii.md.dp)).padding(12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText(l?.url ?: if (busy) "Making a link…" else "—", Cl.Roles.bodySm, ClTone.Body, maxLines = 1, modifier = Modifier.weight(1f))
                ClButton(if (copied) "Copied" else "Copy", { l?.let { clipboard.setText(androidx.compose.ui.text.AnnotatedString(it.url)); copied = true; shared = true } }, size = ClButtonSize.Sm, enabled = l != null && !busy, icon = ClIcons.Copy)
            }
            // UT-N: on a phone people share links through their other apps; Copy alone was a detour.
            val shareCtx = androidx.compose.ui.platform.LocalContext.current
            ClButton("Share link…", {
                l?.let {
                    val send = android.content.Intent(android.content.Intent.ACTION_SEND).setType("text/plain")
                        .putExtra(android.content.Intent.EXTRA_TEXT, it.url)
                    shareCtx.startActivity(android.content.Intent.createChooser(send, "Invite to ${server.name}"))
                    shared = true
                }
            }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = l != null && !busy, icon = ClIcons.Share, fullWidth = true)
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            InviteLimitPickers(
                expiryPick, { expiryPick = it; if (it != -2L && usesPick != -2L) remake(resolveExpiry(it, customExpiry, customUnit), resolveUses(usesPick, customUses)) },
                usesPick, { usesPick = it; if (it != -2L && expiryPick != -2L) remake(resolveExpiry(expiryPick, customExpiry, customUnit), resolveUses(it, customUses)) },
                customExpiry, { customExpiry = it }, customUnit, { customUnit = it }, customUses, { customUses = it },
            )
            if (expiryPick == -2L || usesPick == -2L) ClButton("Create with these limits", { remake(resolveExpiry(expiryPick, customExpiry, customUnit), resolveUses(usesPick, customUses)) }, size = ClButtonSize.Sm, loading = busy, enabled = !busy)
            ClText("Send to a friend", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(top = 6.dp))
            ClInput(query, { query = it }, placeholder = "Search friends")
            val shown = friends.filter { query.isBlank() || it.username.contains(query.trim(), ignoreCase = true) }.take(if (query.isBlank()) 8 else 30)
            if (friends.isEmpty()) ClText("Add friends to send them invites directly.", Cl.Roles.caption, ClTone.Tertiary)
            shown.forEach { f ->
                Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    chat.cipherline.nativeapp.design.ClAvatar(f.userId, f.username, 34.dp)
                    ClText(f.username, Cl.Roles.rowTitle, maxLines = 1, modifier = Modifier.weight(1f))
                    val done = f.userId in sent
                    ClButton(if (done) "Sent" else "Invite", {
                        val url = link?.url ?: return@ClButton
                        scope.launch {
                            runCatching { withContext(Dispatchers.IO) { Core.engine.sendInviteToFriend(f.userId, url) } }
                                .onSuccess { sent = sent + f.userId; shared = true }.onFailure { error = err(it, "Couldn’t send.") }
                        }
                    }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost, enabled = !done && link != null && !busy)
                }
            }
        }
    }
}

@Composable
private fun ChipRow(labels: List<String>, selected: Int, onPick: (Int) -> Unit) {
    androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        labels.forEachIndexed { i, l -> ClChip(l, if (i == selected) ClChipTone.Accent else ClChipTone.Neutral, selected = i == selected, onClick = { onPick(i) }) }
    }
}

// ── Server Options (desktop ServerMemberOptionsModal) + the owner's Danger zone ─────────

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun ServerOptionsSheet(server: uniffi.cl_ffi.ServerFfi, onDismiss: () -> Unit, onGone: () -> Unit, startTab: Int = 0) {
    var tab by remember { mutableStateOf(startTab) }
    val owner = remember(server.serverId) { Core.engine.isServerOwner(server.serverId) }
    var danger by remember { mutableStateOf<String?>(null) }
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                ServerIconImage(server.serverId, server.name, server.iconAttachment, 40.dp, 12.dp)
                Column {
                    ClText(server.name, Cl.Roles.modalTitle, maxLines = 1)
                    ClText("Your settings — only you see these", Cl.Roles.caption, ClTone.Tertiary)
                }
            }
            val tabs = listOf("Notifications", "Identity", "Storage") + if (owner) listOf("Owner") else emptyList()
            ChipRow(tabs, tab) { tab = it }
            when (tab) {
                0 -> NotificationsTab(server)
                1 -> IdentityTab(server)
                2 -> StorageTab(server)
                else -> OwnerTab(server) { danger = it }
            }
        }
    }
    when (danger) {
        "delete" -> DeleteServerDialog(server, { danger = null }) { danger = null; onGone() }
        "transfer" -> TransferServerDialog(server, { danger = null }) { danger = null }
    }
}

@Composable
private fun NotificationsTab(server: uniffi.cl_ffi.ServerFfi) {
    var mode by remember { mutableStateOf(server.notifMode) }
    // Timed mute of the whole server (desktop "Mute Server"), above the levels.
    MuteRowsCore(server.serverId, "Server") { icon, label, enabled, click ->
        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(Cl.Radii.md.dp)).then(if (enabled) Modifier.clickable(onClick = click) else Modifier).padding(8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ClIcon(icon, 20.dp, if (enabled) Cl.Colors.muted else Cl.Colors.faint)
            ClText(label, Cl.Roles.rowTitle, if (enabled) ClTone.Body else ClTone.Tertiary, modifier = Modifier.weight(1f))
        }
    }
    for ((id, label, sub) in listOf(
        Triple("all", "All Notifications", null),
        Triple("mentions", "Mentions Only", null),
        Triple("none", "Muted", "@mention badges still show"),
    )) {
        Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(Cl.Radii.md.dp)).clickable { mode = id; runCatching { Core.engine.setServerNotifMode(server.serverId, id) } }.padding(8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.weight(1f)) { ClText(label, Cl.Roles.rowTitle); sub?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) } }
            if (mode == id) ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume)
        }
    }
}

@Composable
private fun IdentityTab(server: uniffi.cl_ffi.ServerFfi) {
    val scope = rememberCoroutineScope()
    var nick by remember { mutableStateOf(server.nickname ?: "") }
    var loading by remember { mutableStateOf(true) }
    var saving by remember { mutableStateOf(false) }
    var saved by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(server.serverId) {
        runCatching { withContext(Dispatchers.IO) { Core.engine.myNickname(server.serverId) } }.onSuccess { nick = it ?: "" }
        loading = false
    }
    fun save(v: String?) {
        scope.launch {
            saving = true; error = null; saved = false
            runCatching { withContext(Dispatchers.IO) { Core.engine.setMyNickname(server.serverId, v) } }.onSuccess { saved = true; if (v == null) nick = "" }.onFailure { error = err(it, "Failed to save nickname") }
            saving = false
        }
    }
    ClInput(nick, { nick = it.take(32); saved = false; error = null }, label = "Nickname", placeholder = if (loading) "Loading…" else "Your username", enabled = !loading,
        helper = "${nick.length}/32 · Leave empty to go back to your username. Only applies to this server.", error = error)
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        ClButton(if (saved) "Saved" else "Save", { save(nick.trim().ifEmpty { null }) }, size = ClButtonSize.Sm, enabled = !saving && !loading, loading = saving)
        if (nick.isNotEmpty()) ClButton("Reset", { save(null) }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost, enabled = !saving && !loading)
    }
}

@Composable
private fun StorageTab(server: uniffi.cl_ffi.ServerFfi) {
    var ret by remember { mutableStateOf(Core.engine.serverRetention(server.serverId)) }
    var purge by remember { mutableStateOf<Triple<String, String, Int>?>(null) } // message, attachment, removed-now
    val usage = remember(server.serverId) { Core.engine.serverLocalUsageFull(server.serverId) }
    Row(verticalAlignment = Alignment.CenterVertically) {
        ClText("Retention", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
        chat.cipherline.nativeapp.design.SdInfoButton("Retention", "How long this server is cached on this device. Server-saved messages are unaffected; it doesn’t sync.")
    }
    val r = ret
    if (r == null) { ClText("Open the server once to load its channels.", Cl.Roles.caption, ClTone.Tertiary); return }
    fun propose(m: String, a: String) {
        val order = uniffi.cl_ffi.retentionChoices(false)
        val n = Core.engine.serverRetentionPreview(server.serverId, m, a).toInt()
        val shorter = order.indexOf(m) > order.indexOf(r.message) || uniffi.cl_ffi.retentionChoices(true).let { it.indexOf(a) > it.indexOf(r.attachment) }
        if (shorter && n > 0) purge = Triple(m, a, n) else { runCatching { Core.engine.setServerRetention(server.serverId, m, a) }; ret = Core.engine.serverRetention(server.serverId) }
    }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        ClText("Messages", Cl.Roles.caption, ClTone.Tertiary)
        ChipRow(uniffi.cl_ffi.retentionChoices(false).map { uniffi.cl_ffi.retentionLabel(it) }, uniffi.cl_ffi.retentionChoices(false).indexOf(r.message)) { propose(uniffi.cl_ffi.retentionChoices(false)[it], r.attachment) }
        ClText("Attachments", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 6.dp))
        ChipRow(uniffi.cl_ffi.retentionChoices(true).map { uniffi.cl_ffi.retentionLabel(it) }, uniffi.cl_ffi.retentionChoices(true).indexOf(r.attachment)) { propose(r.message, uniffi.cl_ffi.retentionChoices(true)[it]) }
    }
    if (r.custom) ClButton("Use the defaults for servers", { runCatching { Core.engine.setServerRetention(server.serverId, null, null) }; ret = Core.engine.serverRetention(server.serverId) }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
    purge?.let { (m, a, n) ->
        Column(Modifier.fillMaxWidth().background(Cl.Colors.lumeTint, RoundedCornerShape(Cl.Radii.md.dp)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("Shortening removes $n message${if (n == 1) "" else "s"} from this server's local cache.", Cl.Roles.bodySm)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClButton("Going forward", { runCatching { Core.engine.setServerRetention(server.serverId, m, a) }; ret = Core.engine.serverRetention(server.serverId); purge = null }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
                ClButton("Purge now", { runCatching { Core.engine.setServerRetention(server.serverId, m, a); Core.engine.sweepServer(server.serverId) }; ret = Core.engine.serverRetention(server.serverId); purge = null }, size = ClButtonSize.Sm, variant = ClButtonVariant.Danger)
            }
        }
    }
    ClText("Usage", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(top = 8.dp))
    val combined = usage.messageBytes + usage.attachmentBytes
    if (combined == 0uL) ClText("Nothing cached from this server yet.", Cl.Roles.bodySm, ClTone.Secondary)
    else Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(Cl.Radii.md.dp)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) { ClText(Core.engine.formatBytes(combined), Cl.Roles.bodyStrong); ClText("on this device", Cl.Roles.caption, ClTone.Tertiary) }
        Row(Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(50)).background(Cl.Colors.border)) {
            val share = (usage.messageBytes.toFloat() / combined.toFloat()).coerceIn(0f, 1f)
            if (share > 0f) Box(Modifier.weight(share).fillMaxHeight().background(Cl.Colors.lume))
            if (share < 1f) Box(Modifier.weight(1f - share).fillMaxHeight().background(Cl.Colors.muted))
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) { ClText("Messages", Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.weight(1f)); ClText("${usage.messages} cached", Cl.Roles.caption, ClTone.Tertiary); ClText(Core.engine.formatBytes(usage.messageBytes), Cl.Roles.bodySm, ClTone.Secondary) }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) { ClText("Attachments", Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.weight(1f)); ClText("${usage.attachments} file${if (usage.attachments == 1u) "" else "s"}", Cl.Roles.caption, ClTone.Tertiary); ClText(Core.engine.formatBytes(usage.attachmentBytes), Cl.Roles.bodySm, ClTone.Secondary) }
    }
}

@Composable
private fun OwnerTab(server: uniffi.cl_ffi.ServerFfi, onAction: (String) -> Unit) {
    ClText("You own this server. Transferring is permanent; deleting removes it for every member.", Cl.Roles.caption, ClTone.Tertiary)
    ClButton("Transfer ownership…", { onAction("transfer") }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Owner)
    ClButton("Delete server…", { onAction("delete") }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, icon = ClIcons.Delete)
}

@Composable
private fun DeleteServerDialog(server: uniffi.cl_ffi.ServerFfi, onDismiss: () -> Unit, onDeleted: () -> Unit) {
    val scope = rememberCoroutineScope()
    var pw by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    DialogCard(onDismiss) {
        ClText("Delete “${server.name}”?", Cl.Roles.modalTitle)
        ClText("This permanently deletes the server, its channels and roles for every member. It can’t be undone. Enter your password to confirm.", Cl.Roles.bodySm, ClTone.Secondary)
        ClInput(pw, { pw = it; error = null }, label = "Password", secure = true, error = error)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            ClButton("Delete server", {
                scope.launch {
                    busy = true; error = null
                    runCatching { Core.engine.deleteServerOwned(server.serverId, pw) }.onSuccess { onDeleted() }.onFailure { error = err(it, "Couldn’t delete the server.") }
                    busy = false
                }
            }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, enabled = pw.isNotEmpty() && !busy, loading = busy)
        }
    }
}

@Composable
internal fun TransferServerDialog(server: uniffi.cl_ffi.ServerFfi, onDismiss: () -> Unit, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    var members by remember { mutableStateOf(Core.engine.transferCandidates(server.serverId)) }
    var pick by remember { mutableStateOf<String?>(null) }
    var pw by remember { mutableStateOf("") }
    var query by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // SRV-052 (desktop ServerSettingsModal:118-180): members the storage status marks as Pro get a chip, and a filter.
    var pro by remember { mutableStateOf<Set<String>>(emptySet()) }
    var proOnly by remember { mutableStateOf(false) }
    LaunchedEffect(server.serverId) {
        pro = withContext(Dispatchers.IO) { Core.engine.proMemberIds(server.serverId).toSet() }
        runCatching { Core.engine.refreshRoster(server.serverId) }
        members = withContext(Dispatchers.IO) { Core.engine.transferCandidates(server.serverId) }
    }
    DialogCard(onDismiss) {
        ClText("Transfer ownership", Cl.Roles.modalTitle)
        ClText("The new owner gets full control and you lose owner access. This can’t be undone.", Cl.Roles.bodySm, ClTone.Secondary)
        ClInput(query, { query = it }, placeholder = "Search members")
        if (pro.isNotEmpty()) Row(verticalAlignment = Alignment.CenterVertically) {
            ClToggle(proOnly, { proOnly = it }, label = "Show Pro members only", modifier = Modifier.weight(1f))
            chat.cipherline.nativeapp.design.SdInfoButton("Pro members", "Handing the server to a Pro member ends the storage grace period.")
        }
        Column(Modifier.heightIn(max = 220.dp).verticalScroll(rememberScrollState())) {
            members.filter { (query.isBlank() || it.label.contains(query.trim(), ignoreCase = true)) && (!proOnly || it.userId in pro) }.take(60).forEach { m ->
                Row(Modifier.fillMaxWidth().clickable { pick = m.userId }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClText(m.label, Cl.Roles.rowTitle, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                    if (m.userId in pro) chat.cipherline.nativeapp.design.SdChip("Pro", chat.cipherline.nativeapp.design.SdTone.Lume)
                    Box(Modifier.weight(1f))
                    if (pick == m.userId) ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume)
                }
            }
            if (members.isEmpty()) ClText("No other members yet.", Cl.Roles.caption, ClTone.Tertiary)
        }
        ClInput(pw, { pw = it; error = null }, label = "Your password", secure = true, error = error)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            ClButton("Transfer", {
                val who = pick ?: return@ClButton
                scope.launch {
                    busy = true; error = null
                    runCatching { Core.engine.transferServerOwner(server.serverId, who, pw) }.onSuccess { onDone() }.onFailure { error = err(it, "Couldn’t transfer the server.") }
                    busy = false
                }
            }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, enabled = pick != null && pw.isNotEmpty() && !busy, loading = busy)
        }
    }
}

// ── Storage banner (desktop ServerStorageBanner) ───────────────────────────────────────

@Composable
fun ServerStorageBanner(serverId: String, tick: Int) {
    var banner by remember(serverId, tick) { mutableStateOf(Core.engine.storageBanner(serverId)) }
    var info by remember { mutableStateOf(false) }
    var transfer by remember { mutableStateOf(false) }
    val ctx = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(serverId) {
        runCatching { Core.engine.refreshStorageStatus(serverId) }; banner = Core.engine.storageBanner(serverId)
        Core.events.collect { if (it is uniffi.cl_ffi.EngineEventFfi.ServersChanged) banner = withContext(Dispatchers.IO) { Core.engine.storageBanner(serverId) } }
    }
    val b = banner ?: return
    val tone = when (b.tone) { "red" -> Cl.Colors.flash; "amber" -> Cl.Colors.glow; "ok" -> Cl.Colors.ok; else -> Cl.Colors.lume }
    Column(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp).background(Cl.Colors.surface, RoundedCornerShape(Cl.Radii.md.dp)).border(1.dp, tone.copy(alpha = 0.5f), RoundedCornerShape(Cl.Radii.md.dp)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClIcon(ClIcons.Storage, 16.dp, tone)
            Column(Modifier.weight(1f)) {
                if (b.lead.isNotBlank()) ClText(b.lead, Cl.Roles.bodyStrong)
                ClText(b.text, Cl.Roles.caption, ClTone.Secondary)
            }
            if (b.dismissible) Box(Modifier.size(28.dp).clickable { Core.engine.dismissStorageNotice(b.noticeId); banner = null }.semantics { contentDescription = "Dismiss" }, contentAlignment = Alignment.Center) { ClIcon(ClIcons.Close, 14.dp, Cl.Colors.faint) }
        }
        @OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
        androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            b.actions.filter { StorePolicy.allowsAction(it) }.forEach { a ->
                when {
                    a == "transfer" && b.noProMembers -> ClText("No members have Pro yet", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 6.dp))
                    else -> ClButton(when (a) { "keep_pro" -> "Keep Pro"; "resubscribe" -> "Subscribe again"; "transfer" -> "Transfer ownership"; else -> "Learn more" }, {
                        when (a) {
                            "transfer" -> transfer = true
                            "learn_more" -> info = !info
                            else -> openExternalLink(ctx, "https://cipherline.chat/account")
                        }
                    }, size = ClButtonSize.Sm, variant = if (a == b.actions.first() && a != "learn_more") ClButtonVariant.Primary else ClButtonVariant.Ghost)
                }
            }
        }
        if (info) ClText("A server's saved storage is capped by its owner's plan: 25 MB for a free owner. Over that, the server has 60 days to move to a Pro owner, have its owner resubscribe, or free space — nothing is removed or added during that time. At the deadline the oldest custom emojis go first, then the oldest saved messages, until it is back to 25 MB. Ordinary messages aren't affected.", Cl.Roles.caption, ClTone.Tertiary)
    }
    if (transfer) Core.engine.servers()?.firstOrNull { it.serverId == serverId }?.let { s -> TransferServerDialog(s, { transfer = false }) { transfer = false } }
}
