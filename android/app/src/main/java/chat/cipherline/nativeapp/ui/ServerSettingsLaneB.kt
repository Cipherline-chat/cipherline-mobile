package chat.cipherline.nativeapp.ui

import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClChip
import chat.cipherline.nativeapp.design.ClChipTone
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.SrvAuditFfi
import uniffi.cl_ffi.SrvBanFfi
import uniffi.cl_ffi.SrvEmojiQuotaFfi
import uniffi.cl_ffi.SrvInviteFfi

// Audit lane B's settings tabs (desktop ServerSettingsModal: Members, Invites, Emojis, Bans, Audit
// Log). Lane A's settings shell (ServerSettings) hosts these tabs. Every tab is gated by the
// cached server access — a UX mirror; the server enforces.

internal fun Throwable.srvCopy(): String = message?.removePrefix("Failed: ")?.takeIf { it.isNotBlank() } ?: "Something went wrong."

/** One bordered card row, the shape every tab's rows share. */
@Composable
internal fun SrvCard(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(modifier.fillMaxWidth().background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) { content() }
}

@Composable
internal fun SrvSpinner(text: String = "Loading…") {
    ClText(text, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(20.dp))
}

// ── Members ────────────────────────────────────────────────────────────────────────────

/** Desktop MembersTab: search, then per member Mute / Kick / Ban (+ Transfer for the owner); roles and nickname through the member sheet. */
@Composable
fun ServerMembersTab(serverId: String) {
    var query by remember { mutableStateOf("") }
    var version by remember { mutableStateOf(0) }
    var sheetFor by remember { mutableStateOf<String?>(null) }
    var loading by remember { mutableStateOf(true) }
    val access = rememberIo(serverId, version) { Core.engine.srvAccess(serverId) } 
    val serverName = rememberIo(serverId) { Core.engine.servers()?.firstOrNull { it.serverId == serverId }?.name } ?: "this server"
    LaunchedEffect(serverId) {
        runCatching { withContext(Dispatchers.IO) { Core.engine.srvMembersRefresh(serverId, null); Core.engine.srvAccessRefresh(serverId) } }
        loading = false; version++
        Core.events.collect { if (it is uniffi.cl_ffi.EngineEventFfi.OwnDataChanged && it.slot == "server_members") version++ }
    }
    val members = rememberIo(serverId, query, version) { Core.engine.srvMembersFlat(serverId, query) } ?: emptyList()
    val roles = rememberIo(serverId, version) { Core.engine.srvRoles(serverId) } ?: emptyList()
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        ClInput(query, { query = it }, placeholder = "Search members…")
        if (loading) SrvSpinner()
        members.forEach { m ->
            SrvCard(Modifier.clickable { sheetFor = m.userId }) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    chat.cipherline.nativeapp.design.ClAvatar(m.userId, m.username, 32.dp)
                    Column(Modifier.weight(1f)) {
                        ClText(m.username.ifBlank { "Unknown User" }, Cl.Roles.rowTitle, maxLines = 1)
                        m.nickname?.let { ClText("aka $it", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1) }
                        if (m.isMuted) ClText("Muted until ${m.mutedUntil?.let(::srvLocalTime) ?: ""}", Cl.Roles.caption, ClTone.Warm)
                        // Desktop MemberRoleChipRow: up to 3 role chips (colour dot, the role's own icon, name) + "+N".
                        MemberRoleChips(serverId, roles, m.roleIds)
                    }
                    if (m.isOwner) ClChip("Owner", ClChipTone.Warm, icon = ClIcons.Crown)
                }
            }
        }
        if (!loading && members.isEmpty()) ClText("No members found.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(vertical = 20.dp))
    }
    sheetFor?.let { id ->
        members.firstOrNull { it.userId == id }?.let { m ->
            if (access != null) MemberSheet(serverId, serverName, m, access, onDismiss = { sheetFor = null }, tab = true)
        }
    }
}

internal fun srvLocalTime(iso: String): String = runCatching {
    java.time.OffsetDateTime.parse(iso).atZoneSameInstant(java.time.ZoneId.systemDefault()).format(java.time.format.DateTimeFormatter.ofPattern("h:mm a"))
}.getOrDefault(iso)

internal fun srvLocalDate(iso: String): String = runCatching {
    java.time.OffsetDateTime.parse(iso).atZoneSameInstant(java.time.ZoneId.systemDefault()).format(java.time.format.DateTimeFormatter.ofPattern("MMM d, yyyy"))
}.getOrDefault(iso)

internal fun srvLocalDateTime(iso: String): String = runCatching {
    java.time.OffsetDateTime.parse(iso).atZoneSameInstant(java.time.ZoneId.systemDefault()).format(java.time.format.DateTimeFormatter.ofPattern("MMM d, h:mm a"))
}.getOrDefault(iso)

// ── Bans ───────────────────────────────────────────────────────────────────────────────

@Composable
fun ServerBansTab(serverId: String) {
    val scope = rememberCoroutineScope()
    var bans by remember { mutableStateOf<List<SrvBanFfi>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    suspend fun load() { runCatching { withContext(Dispatchers.IO) { Core.engine.srvBans(serverId) } }.onSuccess { bans = it }.onFailure { error = it.srvCopy(); bans = bans ?: emptyList() } }
    LaunchedEffect(serverId) { load() }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        val l = bans
        when {
            l == null -> SrvSpinner()
            l.isEmpty() -> ClText("No banned members.", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.fillMaxWidth().padding(vertical = 28.dp), align = androidx.compose.ui.text.style.TextAlign.Center)
            else -> l.forEach { b ->
                SrvCard {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Column(Modifier.weight(1f)) {
                            ClText(b.name, Cl.Roles.rowTitle, maxLines = 1)
                            b.reason?.let { ClText("Reason: $it", Cl.Roles.caption, ClTone.Tertiary, maxLines = 2) }
                            ClText(srvLocalDate(b.bannedAt), Cl.Roles.caption, ClTone.Tertiary)
                        }
                        ClButton("Unban", {
                            scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.srvUnban(serverId, b.userId) } }.onSuccess { bans = bans?.filter { x -> x.userId != b.userId } }.onFailure { error = it.srvCopy() } }
                        }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    }
                }
            }
        }
    }
}

// ── Audit log ──────────────────────────────────────────────────────────────────────────

@Composable
fun ServerAuditLogTab(serverId: String) {
    val scope = rememberCoroutineScope()
    val entries = remember { mutableStateListOf<SrvAuditFfi>() }
    var loading by remember { mutableStateOf(true) }
    var more by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    fun load(before: String?) {
        loading = true
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { Core.engine.srvAudit(serverId, before) } }
                .onSuccess { if (before == null) entries.clear(); entries.addAll(it); more = it.size == 50 }
                .onFailure { error = it.srvCopy() }
            loading = false
        }
    }
    LaunchedEffect(serverId) { load(null) }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        entries.forEach { e ->
            val tone = when (e.tone) { "flash" -> ClTone.Careful; "ok" -> ClTone.Ok; "glow" -> ClTone.Warm; "lume" -> ClTone.Accent; else -> ClTone.Secondary }
            SrvCard {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    ClText(e.action, Cl.Roles.rowTitle, tone)
                    ClText(srvLocalDateTime(e.createdAt), Cl.Roles.caption, ClTone.Tertiary)
                }
                ClText("actor: ${e.actor}" + (e.target?.let { " · target: $it" } ?: ""), Cl.Roles.caption, ClTone.Secondary, maxLines = 2)
            }
        }
        if (entries.isEmpty() && !loading) ClText("No audit log entries yet.", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.fillMaxWidth().padding(vertical = 28.dp), align = androidx.compose.ui.text.style.TextAlign.Center)
        if (loading && entries.isEmpty()) SrvSpinner()
        if (more) ClButton("Load more", { entries.lastOrNull()?.let { load(it.createdAt) } }, variant = ClButtonVariant.Ghost, fullWidth = true, loading = loading)
    }
}

// ── Invites ────────────────────────────────────────────────────────────────────────────

private val EXPIRY_OPTIONS = listOf("30 min" to 1800L, "1 hour" to 3600L, "6 hours" to 21600L, "12 hours" to 43200L, "1 day" to 86400L, "7 days" to 604800L, "30 days" to 2592000L, "Never" to -1L, "Custom…" to -2L)
private val USES_OPTIONS = listOf("1" to 1L, "5" to 5L, "10" to 10L, "25" to 25L, "50" to 50L, "100" to 100L, "∞" to -1L, "Custom…" to -2L)

/**
 * Desktop InvitesTab: "Create Invite" with max uses / expiry (same chips as the Invite People
 * dialog), then every invite ever made — expired and exhausted ones struck through — with a join
 * log, copy and revoke.
 */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
fun ServerInvitesTab(serverId: String) {
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current
    var invites by remember { mutableStateOf<List<SrvInviteFfi>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var expiry by remember { mutableStateOf(604800L) }
    var uses by remember { mutableStateOf(-1L) }
    var customExpiry by remember { mutableStateOf("1") }
    var customUnit by remember { mutableStateOf("days") }
    var customUses by remember { mutableStateOf("10") }
    var creating by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf<String?>(null) }
    var openUses by remember { mutableStateOf<String?>(null) }
    val useLog = remember { mutableStateOf<Map<String, List<uniffi.cl_ffi.SrvInviteUseFfi>>>(emptyMap()) }
    suspend fun load() { runCatching { withContext(Dispatchers.IO) { Core.engine.srvInvites(serverId) } }.onSuccess { invites = it }.onFailure { error = it.srvCopy(); invites = invites ?: emptyList() } }
    LaunchedEffect(serverId) { load() }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        SrvCard {
            ClText("Create Invite", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            InviteLimitPickers(expiry, { expiry = it }, uses, { uses = it }, customExpiry, { customExpiry = it }, customUnit, { customUnit = it }, customUses, { customUses = it })
            ClButton("Generate", {
                creating = true; error = null
                scope.launch {
                    val exp = resolveExpiry(expiry, customExpiry, customUnit); val max = resolveUses(uses, customUses)
                    runCatching { withContext(Dispatchers.IO) { Core.engine.srvInviteCreate(serverId, exp, max) } }.onFailure { error = it.srvCopy() }
                    load(); creating = false
                }
            }, size = ClButtonSize.Sm, loading = creating)
        }
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        val l = invites
        ClText("All Invites" + (l?.takeIf { it.isNotEmpty() }?.let { " (${it.size})" } ?: ""), Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
        when {
            l == null -> SrvSpinner()
            l.isEmpty() -> ClText("No active invites.", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp), align = androidx.compose.ui.text.style.TextAlign.Center)
            else -> l.forEach { inv ->
                val dead = inv.state != "active"
                SrvCard {
                    ClText("cipherline.chat/invite/${inv.code}" + if (dead) "  ·  ${inv.state.replaceFirstChar { it.uppercase() }}" else "", Cl.Roles.rowSub, if (dead) ClTone.Tertiary else ClTone.Accent, maxLines = 1)
                    ClText("Created by ${inv.inviter} · ${inv.uses}${inv.maxUses?.let { "/$it" } ?: ""} uses" + (inv.expiresAt?.let { " · " + if (inv.state == "expired") "Expired" else "Expires ${srvLocalDate(it)}" } ?: "") + " · ${inv.createdAgo}", Cl.Roles.caption, ClTone.Tertiary)
                    // srv-settings #162: a flow row — three buttons did not fit one line on a phone and "Revoke" was crushed into a
                    // narrow red tile with its label broken off; now the last button wraps to the next line instead.
                    androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClButton("Who joined", {
                            openUses = if (openUses == inv.code) null else inv.code
                            if (useLog.value[inv.code] == null) scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.srvInviteUses(serverId, inv.code) } }.onSuccess { useLog.value = useLog.value + (inv.code to it) }.onFailure { useLog.value = useLog.value + (inv.code to emptyList()) } }
                        }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Users)
                        ClButton(if (copied == inv.code) "Copied" else "Copy", { clipboard.setText(AnnotatedString(inv.link)); copied = inv.code }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Copy)
                        ClButton("Revoke", { scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.srvInviteRevoke(serverId, inv.code) } }.onSuccess { invites = invites?.filter { it.code != inv.code } }.onFailure { error = it.srvCopy() } } },
                            variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, icon = ClIcons.Trash)
                    }
                    if (openUses == inv.code) {
                        val log = useLog.value[inv.code]
                        when {
                            log == null -> SrvSpinner()
                            log.isEmpty() -> ClText("No one has joined via this invite yet.", Cl.Roles.caption, ClTone.Tertiary)
                            else -> log.forEach { u -> Row { ClText(u.user, Cl.Roles.bodySm, modifier = Modifier.weight(1f)); ClText(u.ago, Cl.Roles.caption, ClTone.Tertiary) } }
                        }
                    }
                }
            }
        }
    }
}

internal fun resolveExpiry(choice: Long, customValue: String, unit: String): Long? = when (choice) {
    -1L -> null
    -2L -> uniffi.cl_ffi.srvExpirySeconds(customValue.toDoubleOrNull() ?: 0.0, unit)
    else -> uniffi.cl_ffi.srvExpirySeconds(choice / 60.0, "minutes")
}

internal fun resolveUses(choice: Long, custom: String): Long? = when (choice) {
    -1L -> null
    -2L -> uniffi.cl_ffi.srvClampUses(custom.toLongOrNull() ?: 1L)
    else -> choice
}

/** Desktop's two chip rows (Expire after / Max uses) with their custom fields. */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun InviteLimitPickers(
    expiry: Long, onExpiry: (Long) -> Unit, uses: Long, onUses: (Long) -> Unit,
    customExpiry: String, onCustomExpiry: (String) -> Unit, customUnit: String, onCustomUnit: (String) -> Unit, customUses: String, onCustomUses: (String) -> Unit,
) {
    ClText("Expire after", Cl.Roles.caption, ClTone.Secondary)
    androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        EXPIRY_OPTIONS.forEach { (label, v) -> ClChip(label, ClChipTone.Neutral, selected = expiry == v, onClick = { onExpiry(v) }) }
    }
    if (expiry == -2L) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f)) { ClInput(customExpiry, onCustomExpiry, label = "Custom expiry", helper = "Between 1 minute and 30 days.", keyboard = androidx.compose.ui.text.input.KeyboardType.Number) }
            listOf("minutes", "hours", "days").forEach { u -> ClChip(u, ClChipTone.Neutral, selected = customUnit == u, onClick = { onCustomUnit(u) }) }
        }
    }
    ClText("Max uses", Cl.Roles.caption, ClTone.Secondary)
    androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        USES_OPTIONS.forEach { (label, v) -> ClChip(label, ClChipTone.Neutral, selected = uses == v, onClick = { onUses(v) }) }
    }
    if (uses == -2L) ClInput(customUses, onCustomUses, label = "Custom uses", helper = "Between 1 and 1000 uses.", keyboard = androidx.compose.ui.text.input.KeyboardType.Number)
}

// ── Emojis ─────────────────────────────────────────────────────────────────────────────

/**
 * Desktop EmojisTab: Add an emoji (JPG/PNG/WEBP/GIF up to 5 MB — the server crops to a 128 px
 * square, so nothing is resized here), the storage line, then every server emoji with inline
 * rename and delete.
 */
@Composable
fun ServerEmojisTab(serverId: String) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var version by remember { mutableStateOf(0) }
    var accessLoaded by remember { mutableStateOf<uniffi.cl_ffi.ServerAccessFfi?>(null) }
    LaunchedEffect(serverId) { accessLoaded = withContext(Dispatchers.IO) { runCatching { Core.engine.srvAccess(serverId) }.getOrNull() } }
    var quota by remember { mutableStateOf<SrvEmojiQuotaFfi?>(null) }
    var pending by remember { mutableStateOf<Triple<ByteArray, String, Uri>?>(null) }
    var name by remember { mutableStateOf("") }
    var uploading by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<String?>(null) }
    var renameValue by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    val list = rememberIo(serverId, version) { Core.engine.serverEmojis(serverId) } ?: emptyList()
    fun loadQuota() { scope.launch { quota = withContext(Dispatchers.IO) { runCatching { Core.engine.srvEmojiQuota(serverId) }.getOrNull() } } }
    LaunchedEffect(serverId) {
        runCatching { withContext(Dispatchers.IO) { Core.engine.refreshServerEmojis(serverId); accessLoaded = Core.engine.srvAccessRefresh(serverId) } }; version++; loadQuota()
        Core.events.collect { if (it is uniffi.cl_ffi.EngineEventFfi.OwnDataChanged && it.slot == "server_emojis") version++ }
    }
    var bulk by remember { mutableStateOf<List<Uri>?>(null) }
    val slotsLeft = (1000 - (list?.size ?: 0)).coerceAtLeast(0)
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia()) { uris ->
        if (uris.isEmpty()) return@rememberLauncherForActivityResult
        if (uris.size > 1) {
            // Bulk: first as many as there is room for (1,000 per server), with a plain-words notice for the rest.
            val plan = uniffi.cl_ffi.bulkEmojiPlan(uris.size.toUInt(), slotsLeft.toUInt(), true)
            error = plan.message
            if (plan.accept > 0u) bulk = uris.take(plan.accept.toInt())
            return@rememberLauncherForActivityResult
        }
        val uri = uris[0]
        val bytes = runCatching { context.contentResolver.openInputStream(uri)?.use { it.readBytes() }?.let { uniffi.cl_ffi.cleanImageBytes(it) } }.getOrNull()   // photo-orient: no EXIF / GPS in an upload
        val file = uri.lastPathSegment?.substringAfterLast('/') ?: "emoji"
        val nm = uniffi.cl_ffi.srvEmojiNameFromFile(file).let { if (it.length < 2) "emoji" else it }
        val problem = if (bytes == null) "Couldn't read that file." else uniffi.cl_ffi.srvEmojiCheck(bytes, "emoji", emptyList())
        if (problem != null) { error = problem; return@rememberLauncherForActivityResult }
        error = null; pending = Triple(bytes!!, file, uri); name = nm
    }
    bulk?.let { picked ->
        BulkEmojiDialog(
            uris = picked, existingNames = list.map { it.name }, sanitize = { uniffi.cl_ffi.srvSanitizeEmojiName(it) },
            prepare = { u -> withContext(Dispatchers.IO) { runCatching {
                val b = context.contentResolver.openInputStream(u)?.use { it.readBytes() }?.let { uniffi.cl_ffi.cleanImageBytes(it) } ?: error("Couldn't read that file.")
                uniffi.cl_ffi.srvEmojiCheck(b, "emoji", emptyList())?.let { error(it) }
                b
            } } },
            commit = { n, b -> Core.engine.srvEmojiUpload(serverId, n, b) },
            errorText = { it.srvCopy() },
            onClose = { bulk = null; version++; loadQuota() },
        )
    }
    val canManage = accessLoaded?.tabEmojis ?: false
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (canManage) SrvCard {
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText("Add an emoji", Cl.Roles.rowTitle)
                chat.cipherline.nativeapp.design.SdInfoButton("adding an emoji", "JPG, PNG, WEBP or GIF (animated too, up to 100 frames), up to 5 MB. Cropped to a square and shrunk to 128 px, so most take only a few KB of server storage. Pick several pictures at once to add them in one go.")
            }
            val q = quota
            val atLimit = (list?.size ?: 0) >= 1000
            ClButton("Upload", { picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Upload, enabled = !(q?.full ?: false) && !atLimit && !uploading)
            q?.let { ClText(it.line, Cl.Roles.caption, ClTone.Secondary); if (it.full) ClText(it.fullMessage, Cl.Roles.caption, ClTone.Careful) }
            if (atLimit) ClText("This server has reached its maximum of 1,000 custom emojis. Remove one you no longer use to add another.", Cl.Roles.caption, ClTone.Careful)
            else if ((list?.size ?: 0) >= 950) ClText("This server has ${list?.size} custom emojis — close to the maximum of 1,000.", Cl.Roles.caption, ClTone.Tertiary)
            pending?.let { p ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    coil_free_preview(p.first)
                    Box(Modifier.weight(1f)) { ClInput(name, { name = uniffi.cl_ffi.srvSanitizeEmojiName(it) }, placeholder = "emoji_name") }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton(if (uploading) "Uploading…" else "Add", {
                        uploading = true; error = null
                        scope.launch {
                            runCatching { withContext(Dispatchers.IO) { Core.engine.srvEmojiUpload(serverId, name, p.first) } }.onSuccess { pending = null }.onFailure { error = it.srvCopy() }
                            uploading = false; version++; loadQuota()
                        }
                    }, size = ClButtonSize.Sm, enabled = !uploading, loading = uploading)
                    ClButton("Cancel", { pending = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !uploading)
                }
            }
        }
        error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        when {
            list == null -> SrvSpinner()
            list.isEmpty() -> ClText("No custom emojis yet.", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.fillMaxWidth().padding(vertical = 24.dp), align = androidx.compose.ui.text.style.TextAlign.Center)
            else -> list.forEach { e ->
                SrvCard {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        ServerEmojiImage(serverId, e.emojiId, e.name, 32.dp)
                        if (renaming == e.emojiId) {
                            Box(Modifier.weight(1f)) { ClInput(renameValue, { renameValue = uniffi.cl_ffi.srvSanitizeEmojiName(it) }) }
                            ClButton("Save", {
                                scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.srvEmojiRename(serverId, e.emojiId, renameValue) } }.onSuccess { renaming = null; version++ }.onFailure { error = it.srvCopy() } }
                            }, size = ClButtonSize.Sm)
                            ClButton("Cancel", { renaming = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                        } else {
                            ClText(":${e.name}:", Cl.Roles.rowTitle, maxLines = 1, modifier = Modifier.weight(1f))
                            if (canManage) {
                                ClButton("Rename", { renaming = e.emojiId; renameValue = e.name }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Edit)
                                ClButton(null, {
                                    scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.srvEmojiDelete(serverId, e.emojiId) } }.onSuccess { version++; loadQuota() }.onFailure { error = it.srvCopy() } }
                                }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Trash, iconOnly = true, contentDescription = "Delete :${e.name}:")
                            }
                        }
                    }
                }
            }
        }
    }
}

/** The picked picture, drawn as a 32 dp square (centre-cropped like the server will). */
@Composable
private fun coil_free_preview(bytes: ByteArray) {
    val bmp = remember(bytes) { runCatching { chat.cipherline.nativeapp.core.ImageGuard.decode(bytes, 2048)?.asImageBitmap() }.getOrNull() }
    Box(Modifier.size(32.dp).background(Cl.Colors.surface, RoundedCornerShape(6.dp)), contentAlignment = Alignment.Center) {
        if (bmp != null) androidx.compose.foundation.Image(bmp, null, Modifier.size(32.dp), contentScale = androidx.compose.ui.layout.ContentScale.Crop)
        else ClIcon(ClIcons.Smile, 18.dp, Cl.Colors.faint)
    }
}
