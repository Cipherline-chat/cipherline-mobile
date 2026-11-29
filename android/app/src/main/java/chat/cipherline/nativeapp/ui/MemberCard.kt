package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.bright
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.ui.layout.layout
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.Push
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClHere
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClChip
import chat.cipherline.nativeapp.design.ClChipTone
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClPresence
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.SrvMemberFfi
import uniffi.cl_ffi.UserProfileFfi

// member-card lane (docs/handoff/member-card.md): the member card shown when you tap someone in a
// server's member panel or in Server Settings → Members. Replaces the tall list-of-buttons sheet
// with a compact, content-sized card: a mini profile (themed like their profile), one row of icon
// actions, the server actions this viewer may use, and everything personal (friend / block / report
// / copy id) in a ⋮ dropdown on the card. Desktop parity table in the hand-off.

private fun cardPresence(status: String) = chat.cipherline.nativeapp.design.clPresenceOf(status)

/** DEV builds only: `adb shell settings put global cl_member_card_variant 1|2|3` shows the layout variants side by side for review. */
private fun devVariant(ctx: android.content.Context): Int =
    if (!chat.cipherline.nativeapp.BuildConfig.DEV_LINK_PASTE) 1
    else runCatching { android.provider.Settings.Global.getString(ctx.contentResolver, "cl_member_card_variant")?.toIntOrNull() }.getOrNull()?.coerceIn(1, 3) ?: 1

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun MemberCardSheet(serverId: String, serverName: String, m: SrvMemberFfi, access: uniffi.cl_ffi.ServerAccessFfi, onDismiss: () -> Unit, tab: Boolean) {
    val scope = rememberCoroutineScope()
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val variant = remember { devVariant(ctx) }
    val roles = remember(serverId, m.userId) { Core.engine.srvRoles(serverId) }
    var mine by remember(m.userId, m.roleIds) { mutableStateOf(m.roleIds.toSet()) }
    var confirm by remember { mutableStateOf<String?>(null) }
    var nick by remember { mutableStateOf<String?>(null) }
    var mute by remember { mutableStateOf(false) }
    var transfer by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var note by remember { mutableStateOf<String?>(null) }
    var reporting by remember { mutableStateOf(false) }
    var blockAsk by remember { mutableStateOf(false) }
    var unfriendAsk by remember { mutableStateOf(false) }
    var rolesOpen by remember { mutableStateOf(false) }
    var inviteOpen by remember { mutableStateOf(false) }
    var menuOpen by remember { mutableStateOf(false) }
    var highFived by remember(m.userId) { mutableStateOf(false) }
    // Their card: seeded from the shared profile cache (also behind the full profile), revalidated underneath.
    var prof by remember(m.userId) { mutableStateOf<UserProfileFfi?>(ProfileCache.peek(m.userId)?.profile) }
    var extra by remember(m.userId) { mutableStateOf<org.json.JSONObject?>(ProfileCache.peek(m.userId)?.extra) }
    var banner by remember(m.userId) { mutableStateOf<ImageBitmap?>(null) }
    val clipboard = LocalClipboardManager.current
    suspend fun loadProf() {
        // ui-4: one request for the profile AND its card (badges); the stored card already painted them.
        val e = ProfileCache.fetch(m.userId) ?: return
        val p = e.profile
        prof = p
        e.extra?.let { x -> extra = x; if (x.optBoolean("high_fived_today", false)) highFived = true }
        p.bannerId?.let { id -> banner = withContext(Dispatchers.Default) { Core.engine.profileImage(id)?.let { b ->
            // Same as the full profile: hand the bytes to AnimatedMedia so an animated banner plays on the card too.
            chat.cipherline.nativeapp.design.AnimatedMedia.offer("pbanner:$id", b)
            (chat.cipherline.nativeapp.core.ImageGuard.decodeBanner(b) ?: chat.cipherline.nativeapp.design.AnimatedMedia.firstFrame(b, 1024))?.asImageBitmap() } } }
    }
    LaunchedEffect(m.userId) { loadProf() }
    val canAct = !m.isMe && !m.isOwner
    val canNick = if (m.isMe) access.canChangeOwnNickname else access.canManageNicknames
    val canRoles = access.canManageRoles && roles.isNotEmpty()
    val canMute = canAct && access.canMute && tab
    val canKick = canAct && access.canKick
    val canBan = canAct && access.canBan
    val canTransfer = tab && access.isOwner && canAct
    fun run(block: suspend () -> Unit, after: () -> Unit = {}) { scope.launch { runCatching { block() }.onSuccess { after() }.onFailure { error = it.srvCopy() } } }

    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    fun openProfile() { onDismiss(); ProfileNav.open(m.userId, serverId) }
    val p = prof
    val friend = p != null && p.isFriend && !p.blocked

    // ── the personal items (desktop's member menu, minus what the icon row already offers) ──
    fun personalItems(): List<ProfileMenuItem> = buildList {
        if (!m.isMe && p != null) {
            if (friend) add(ProfileMenuItem(if (inviteOpen) "Hide servers" else "Invite to Server", ClIcons.Servers) { inviteOpen = !inviteOpen })
            when {
                p.blocked || p.isFriend -> {}
                p.requestSent -> {}
                else -> add(ProfileMenuItem("Add Friend", ClIcons.AddFriend) {
                    scope.launch {
                        val tag = p.username + (p.discriminator?.let { "#" + it.toString().padStart(4, '0') } ?: "")
                        runCatching { Core.engine.sendFriendRequest(tag) }.onSuccess { note = "Friend request sent."; loadProf() }.onFailure { error = it.srvCopy() }
                    }
                })
            }
        }
        add(ProfileMenuItem("Copy User ID", ClIcons.Copy) { clipboard.setText(androidx.compose.ui.text.AnnotatedString(m.userId)); note = "User ID copied." })
        // Variant 2 (review only): the server actions live in the menu too.
        if (variant == 2) {
            if (!tab && canNick) add(ProfileMenuItem("Change Nickname", ClIcons.Edit) { nick = m.nickname ?: "" })
            if (!tab && canRoles) add(ProfileMenuItem("Manage Roles", ClIcons.Shield) { rolesOpen = true })
            if (canTransfer) add(ProfileMenuItem("Transfer ownership", ClIcons.Crown) { transfer = true })
        }
        kotlin.run {
            var first = true
            fun danger(l: String, i: ClIconData, go: () -> Unit) { add(ProfileMenuItem(l, i, danger = true, divider = first, onClick = go)); first = false }
            if (!m.isMe && p != null) {
                if (friend) danger("Remove Friend", ClIcons.RemoveFriend) { unfriendAsk = true }
                if (p.blocked) danger("Unblock", ClIcons.Block) { scope.launch { runCatching { Core.engine.setBlocked(m.userId, false) }.onSuccess { note = "Unblocked."; loadProf() } } }
                else danger("Block", ClIcons.Block) { blockAsk = true }
                danger("Report User", ClIcons.Report) { reporting = true }
            }
            if (variant == 2) {
                if (canKick) danger("Kick ${m.displayName}", ClIcons.RemoveFriend) { confirm = "kick" }
                if (canBan) danger("Ban ${m.displayName}", ClIcons.Ban) { confirm = "ban" }
            }
        }
    }

    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(
            Modifier.fillMaxWidth().imePadding().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            // ── the mini profile (tap = their full profile) ──
            Box {
                MiniProfile(serverId, m, p, extra, banner, roles.filter { it.roleId in mine }, onOpen = ::openProfile)
                Box(Modifier.align(Alignment.TopEnd).padding(6.dp)) {
                    ProfileBarButton(ClIcons.MoreVertical, "More actions for ${m.displayName}", { menuOpen = true })
                    ProfileOverflowMenu(menuOpen, { menuOpen = false }, personalItems())
                }
            }
            // ── one row of primary actions ──
            val primary = buildList<Triple<String, ClIconData, () -> Unit>> {
                if (tab && (canRoles || canNick || canMute)) {
                    // Server Settings → Members: management first.
                    if (canRoles) add(Triple("Roles", ClIcons.Shield) { rolesOpen = true })
                    if (canNick) add(Triple("Nickname", ClIcons.Edit) { nick = m.nickname ?: "" })
                    if (canMute) add(Triple(if (m.isMuted) "End timeout" else "Timeout", ClIcons.BellOff) { if (m.isMuted) run({ Core.engine.srvMute(serverId, m.userId, 0u) }, onDismiss) else mute = true })
                } else {
                    if (!m.isMe && friend) {
                        add(Triple("Message", ClIcons.Chat) {
                            scope.launch { runCatching { Core.engine.openDm(m.userId) }.onSuccess { Push.openRequests.value = it.id; onDismiss() }.onFailure { error = it.srvCopy() } }
                        })
                        add(Triple("Call", ClIcons.PhoneCall) {
                            scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.openDm(m.userId) } }.onSuccess { c -> onDismiss(); chat.cipherline.nativeapp.calls.CallPermission.then(false) { chat.cipherline.nativeapp.calls.CallManager.start(c.id, m.displayName, video = false) } }.onFailure { error = it.srvCopy() } }
                        })
                    }
                    if (!m.isMe && p != null && !p.blocked) add(Triple(if (highFived) "High-fived" else "High five", ClIcons.Hand) {
                        if (highFived) { note = "You already high-fived ${m.displayName} today."; return@Triple }
                        scope.launch {
                            runCatching { apiObj("POST", "/users/${m.userId}/high-five") }.onSuccess { highFived = true; note = "High five sent." }
                                .onFailure { e -> if (e.message?.contains("already", true) == true || e.message?.contains("igh-fived", true) == true) { highFived = true; note = "You already high-fived ${m.displayName} today." } else error = e.srvCopy() }
                        }
                    })
                }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                primary.forEach { (label, icon, go) -> ActionTile(label, icon, go, Modifier.weight(1f)) }
            }
            if (inviteOpen && friend) {
                val servers = remember { (Core.engine.servers() ?: emptyList()).filter { Core.engine.srvAccess(it.serverId).canCreateInvite } }
                if (servers.isEmpty()) ClText("You can't invite people to any server.", Cl.Roles.caption, ClTone.Tertiary)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    servers.forEach { sv -> ClChip(sv.name, ClChipTone.Neutral, onClick = {
                        scope.launch {
                            runCatching { withContext(Dispatchers.IO) { val inv = Core.engine.reusableInvite(sv.serverId) ?: Core.engine.createInviteWith(sv.serverId, 604800L, null); Core.engine.sendInviteToFriend(m.userId, inv.url) } }
                                .onSuccess { note = "Invite to ${sv.name} sent." }.onFailure { error = it.srvCopy() }
                        }
                    }) }
                }
            }
            // Inline nickname edit (no dialog over the sheet: the card does not jump when the keyboard opens).
            nick?.let { cur ->
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClInput(cur, { nick = it.take(32) }, label = "Server nickname", placeholder = m.username, helper = "Shown instead of ${m.username} in this server. Empty clears it.")
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClButton("Cancel", { nick = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                        ClButton("Save", { nick = null; run({ Core.engine.srvSetNickname(serverId, m.userId, cur) }, onDismiss) }, size = ClButtonSize.Sm)
                    }
                }
            }
            // ── the rest of the server actions this viewer may use (not already in the icon row) ──
            val secondary = buildList<Triple<String, ClIconData, () -> Unit>> {
                if (!tab) {
                    if (canNick) add(Triple("Nickname", ClIcons.Edit) { nick = m.nickname ?: "" })
                    if (canRoles) add(Triple("Roles", ClIcons.Shield) { rolesOpen = true })
                }
                if (canTransfer) add(Triple("Transfer ownership", ClIcons.Crown) { transfer = true })
            }
            if (variant == 3) personalItems().filter { !it.danger }.forEach { ListRow(it.label, it.icon, it.onClick) }
            // Two per line (half-width outlined pills) to keep the card short.
            if (variant != 2) secondary.chunked(2).forEach { pair ->
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    pair.forEach { (l, i, go) -> PillAction(l, i, go, Modifier.weight(1f)) }
                }
            }
            if (variant == 3) personalItems().filter { it.danger }.forEach { ListRow(it.label, it.icon, it.onClick, danger = true) }
            // Destructive server actions last, side by side, each behind a confirm.
            if (variant != 2 && (canKick || canBan)) Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (canKick) PillAction("Kick", ClIcons.RemoveFriend, { confirm = "kick" }, Modifier.weight(1f), danger = true)
                if (canBan) PillAction("Ban", ClIcons.Ban, { confirm = "ban" }, Modifier.weight(1f), danger = true)
            }
            note?.let { ClText(it, Cl.Roles.caption, ClTone.Ok) }
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        }
    }
    // ui-3 #2 (owner 2026-11-17: the role chips "kind of suck"): a proper list — search, a checkbox per role.
    if (rolesOpen && canRoles) RoleAssignSheet(m.displayName, roles, mine, onToggle = { r, on ->
        // Desktop's member menu Roles submenu: flip at once (optimistic), PUT / DELETE, revert on failure. The server
        // enforces the hierarchy (a role at or above your own top role is refused) exactly as before.
        val prev = mine; mine = if (on) mine + r.roleId else mine - r.roleId
        scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.srvSetRole(serverId, m.userId, r.roleId, on) } }.onFailure { mine = prev; error = it.srvCopy() } }
    }, error = error, onDismiss = { rolesOpen = false })
    if (blockAsk) SrvDialog("Block ${m.displayName}?", "They won't be able to message you or send you friend requests, and they're removed from your friends.", onDismiss = { blockAsk = false }) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClButton("Cancel", { blockAsk = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            ClButton("Block", { blockAsk = false; scope.launch { runCatching { Core.engine.setBlocked(m.userId, true) }.onSuccess { note = "Blocked."; loadProf() }.onFailure { error = it.srvCopy() } } }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
        }
    }
    if (unfriendAsk) SrvDialog("Remove ${m.displayName} as a friend?", "They stay in your chat history, but you stop being friends.", onDismiss = { unfriendAsk = false }) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ClButton("Cancel", { unfriendAsk = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            ClButton("Remove", { unfriendAsk = false; scope.launch { runCatching { Core.engine.removeFriend(m.userId) }.onSuccess { note = "Removed from your friends."; loadProf() }.onFailure { error = it.srvCopy() } } }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
        }
    }
    if (reporting) ReportSheet(m.userId, m.username, onDone = { reporting = false })
    confirm?.let { kind ->
        val c = remember(kind) { uniffi.cl_ffi.srvMemberActionCopy(kind, m.displayName, serverName) }
        SrvDialog(c.title, c.subtitle, onDismiss = { confirm = null }) {
            c.consequences.forEach { ClText("• $it", Cl.Roles.body, ClTone.Secondary) }
            ClText(c.hint, Cl.Roles.caption, ClTone.Tertiary)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", { confirm = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                ClButton(c.verb, { confirm = null; run({ if (kind == "ban") { withContext(kotlinx.coroutines.NonCancellable) { Core.engine.srvBan(serverId, m.userId); Moments.request("first-ban") } } else Core.engine.srvKick(serverId, m.userId) }, onDismiss) }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
            }
        }
    }
    if (mute) {
        var minutes by remember { mutableStateOf("10") }
        SrvDialog("Mute ${m.displayName}", "They can't send messages or speak until the time is up (1–10080 minutes).", onDismiss = { mute = false }) {
            ClInput(minutes, { minutes = it.filter(Char::isDigit).take(5) }, label = "Minutes", keyboard = androidx.compose.ui.text.input.KeyboardType.Number)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", { mute = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                ClButton("Mute", { mute = false; val n = uniffi.cl_ffi.srvClampMuteMinutes(minutes.toUIntOrNull() ?: 10u); run({ Core.engine.srvMute(serverId, m.userId, n) }, onDismiss) }, size = ClButtonSize.Sm)
            }
        }
    }
    if (transfer) {
        var pw by remember { mutableStateOf("") }
        SrvDialog("Transfer ownership to ${m.username}?", "You become a regular member of $serverName. Only they can transfer it back. Enter your password to confirm.", onDismiss = { transfer = false }) {
            ClInput(pw, { pw = it }, label = "Password", secure = true)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClButton("Cancel", { transfer = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                ClButton("Transfer ownership", { transfer = false; run({ Core.engine.srvTransferOwnership(serverId, m.userId, pw) }, onDismiss) }, size = ClButtonSize.Sm, enabled = pw.isNotBlank())
            }
        }
    }
}

/**
 * The card's top: their profile in miniature, painted with their theme exactly as the full profile
 * (core `profile_theme`: tinted gradient, true-colour frame, readable text): a banner strip, the
 * avatar with decoration + presence, name (server nickname in the role colour) and #tag, badges,
 * custom status and their roles on ONE line (+N). The whole card opens the full profile.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MiniProfile(serverId: String, m: SrvMemberFfi, p: UserProfileFfi?, x: org.json.JSONObject?, banner: ImageBitmap?, held: List<uniffi.cl_ffi.SrvRoleFfi>, onOpen: () -> Unit) {
    val look = rememberProfileLook(p?.themePrimary, p?.themeAccent)
    val cosmetic = remember(x) { CosmeticLook.of(x) }
    val shape = RoundedCornerShape(16.dp)
    val bannerH = 40.dp
    // The member card's profile preview is a dark island like desktop's popout (`.ppo`, spec §4): a profile theme's gradient is
    // designed on navy, and the themed text it carried was unreadable on it in Light.
    ProvideProfileLook(look) { androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) {
        Column(
            Modifier.fillMaxWidth().clip(shape)
                .background(look?.let { profileGradient(it.from, it.to) } ?: SolidColor(ClHere.Colors.abyss), shape)
                .border(if (look != null) 2.dp else 1.dp, look?.let { profileGradient(it.primary, it.accent) } ?: SolidColor(ClHere.Colors.border), shape)
                .semantics(mergeDescendants = false) { role = Role.Button; contentDescription = "${m.displayName}. Open profile" }
                .clickable(onClick = onOpen),
        ) {
            Box(Modifier.fillMaxWidth().height(bannerH).background(
                if (look != null) profileGradient(look.primary, look.accent) else profileGradient(ClHere.Colors.raise, ClHere.Colors.deep),
            )) {
                banner?.let { chat.cipherline.nativeapp.design.ClAnimatedPicture(p?.bannerId?.let { id -> "pbanner:$id" }, it, Modifier.fillMaxWidth().height(bannerH), filterQuality = androidx.compose.ui.graphics.FilterQuality.High) }
            }
            Row(Modifier.padding(horizontal = 12.dp).layout { mm, c -> val pl = mm.measure(c); val up = 22.dp.roundToPx(); layout(pl.width, (pl.height - up).coerceAtLeast(0)) { pl.place(0, -up) } },
                verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(Modifier.size(56.dp).background(look?.ring ?: ClHere.Colors.abyss, CircleShape).padding(3.dp)) {
                    DecoratedAvatar(m.userId, m.username, 50.dp, cosmetic, status = cardPresence(m.status), onMobile = m.onMobile, motion = ArtMotion.Row, ring = look?.ring ?: ClHere.Colors.abyss)
                }
            }
            Column(Modifier.padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    ClText(m.displayName, Cl.Roles.title, maxLines = 1, color = parseHexColor(m.color), modifier = Modifier.weight(1f, fill = false))
                    m.discriminator?.let { ClText("#" + it.toString().padStart(4, '0'), Cl.Roles.monoSm, ClTone.Tertiary) }
                    if (m.isOwner) ClIcon(ClIcons.Crown, 14.dp, ClHere.Colors.glow)
                }
                if (m.nickname != null) ClText(m.username, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                if (m.isMuted) ClText("Timed out until ${m.mutedUntil?.let(::srvLocalTime) ?: ""}", Cl.Roles.caption, ClTone.Warm)
                // Badges: the same pills as the profile header, one line.
                val rich = remember(x) { readBadges(x?.optJSONArray("badges")) }
                val lvl = p?.level?.takeIf { it > 0u }
                // ui-3 #1: small badge icons only; a tap says what each one is.
                if (p != null) BadgeMedallionRow(lvl?.toInt(), p.isPro, p.proSince, emptyList(), rich, Modifier.offset(x = (-8).dp), size = 22.dp, hit = 36.dp)
                // ui-4: never-seen person, card still loading: hold the badge row's height so nothing below jumps.
                else androidx.compose.foundation.layout.Spacer(Modifier.height(36.dp))
                if (p != null && (p.customStatusText != null || p.customStatusEmoji != null))
                    StatusLine(p.customStatusEmoji, p.customStatusText, null, 16.dp) { ClText(it, Cl.Roles.bodySm, ClTone.Secondary, maxLines = 1) }
                if (held.isNotEmpty()) RoleLine(serverId, held)
            }
        }
    }    }
}

/** Roles on one line: as many chips as fit, then "+N". */
@Composable
internal fun RoleLine(serverId: String, held: List<uniffi.cl_ffi.SrvRoleFfi>) {
    androidx.compose.ui.layout.SubcomposeLayout(Modifier.fillMaxWidth()) { c ->
        val gap = 6.dp.roundToPx()
        val chips = held.mapIndexed { i, r -> subcompose("r$i") { RoleChip(r.name, parseHexColor(r.color), serverId, r.icon, parseHexColor(r.secondaryColor)) }.first().measure(c.copy(minWidth = 0)) }
        var used = 0; var n = 0
        for (pl in chips) {
            val rest = held.size - n - 1
            val more = if (rest > 0) subcompose("m$n") { RoleChip("+$rest", null) }.first().measure(c.copy(minWidth = 0)).width + gap else 0
            if (used + pl.width + more > c.maxWidth) break
            used += pl.width + gap; n++
        }
        val moreP = if (n < held.size) subcompose("more") { RoleChip("+${held.size - n}", null) }.first().measure(c.copy(minWidth = 0)) else null
        val h = (chips.take(n).maxOfOrNull { it.height } ?: 0).coerceAtLeast(moreP?.height ?: 0)
        layout(c.maxWidth, h) {
            var xx = 0
            chips.take(n).forEach { it.place(xx, 0); xx += it.width + gap }
            moreP?.place(xx, 0)
        }
    }
}

@Composable
private fun RoleChip(name: String, color: Color?, serverId: String? = null, icon: uniffi.cl_ffi.RoleIconFfi? = null, secondary: Color? = null) {
    val shape = RoundedCornerShape(999.dp)
    Row(Modifier.background(profileRaise(), shape).padding(horizontal = 8.dp, vertical = 3.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
        if (color != null) Box(Modifier.size(8.dp).background(roleSwatchBrush(color, secondary), CircleShape))
        // Desktop profile role pill: every held role shows its OWN icon (13 px), before the name (decorative: the name is right there).
        if (icon != null && serverId != null) RoleIconBadge(serverId, icon, 13.dp, decorative = true)
        ClText(name, Cl.Roles.caption, ClTone.Secondary, maxLines = 1)
    }
}

/** A primary action: icon over a short label, 56 dp tall, equal widths in the row. */
@Composable
private fun ActionTile(label: String, icon: ClIconData, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(14.dp)
    Column(
        modifier.heightIn(min = 52.dp).clip(shape).background(Cl.Colors.bright.copy(alpha = 0.03f), shape).border(1.dp, Cl.Colors.border, shape)
            .semantics(mergeDescendants = true) { role = Role.Button }.clickable(onClick = onClick).padding(vertical = 8.dp, horizontal = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
    ) {
        ClIcon(icon, 18.dp, Cl.Colors.lume)
        ClText(label, Cl.Roles.caption, ClTone.Secondary, maxLines = 1)
    }
}

/** A 44 dp list row for the remaining server actions (variant 3 also lists the personal ones here). */
@Composable
private fun ListRow(label: String, icon: ClIconData, onClick: () -> Unit, danger: Boolean = false) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).semantics { role = Role.Button }.clickable(onClick = onClick).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ClIcon(icon, 18.dp, if (danger) Cl.Colors.flash else Cl.Colors.muted)
        ClText(label, Cl.Roles.body, if (danger) ClTone.Careful else ClTone.Body, maxLines = 1)
    }
}

/** A half-width outlined action (server actions; danger = the kick / ban pair: red text on the dark surface, never a bright slab). */
@Composable
private fun PillAction(label: String, icon: ClIconData, onClick: () -> Unit, modifier: Modifier = Modifier, danger: Boolean = false) {
    val shape = RoundedCornerShape(12.dp)
    val tint = if (danger) Cl.Colors.flash else Cl.Colors.text
    Row(
        modifier.heightIn(min = 44.dp).clip(shape).border(1.dp, if (danger) Cl.Colors.flash.copy(alpha = 0.45f) else Cl.Colors.border, shape)
            .semantics(mergeDescendants = true) { role = Role.Button }.clickable(onClick = onClick).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
    ) {
        ClIcon(icon, 16.dp, if (danger) Cl.Colors.flash else Cl.Colors.muted)
        ClText(label, Cl.Roles.label, color = tint, maxLines = 1)
    }
}

/**
 * Assign / remove a member's roles (ui-3 #2): every role except @everyone (desktop's member-menu Roles
 * submenu), highest first, each a colour dot + name + checkbox, with a search field once there are
 * enough to need one. Each tap applies at once like desktop; [error] shows a refusal (role hierarchy).
 */
@Composable
private fun RoleAssignSheet(
    who: String, roles: List<uniffi.cl_ffi.SrvRoleFfi>, held: Set<String>,
    onToggle: (uniffi.cl_ffi.SrvRoleFfi, Boolean) -> Unit, error: String?, onDismiss: () -> Unit,
) {
    var query by remember { mutableStateOf("") }
    val sorted = remember(roles) { roles.sortedByDescending { it.position } }
    // Role search: one rule app-wide (RoleSearch.kt / desktop ROLE_SEARCH_THRESHOLD); assigned roles stay listed while filtering.
    val searchable = showRoleSearch(roles.size)
    val shown = filterRoles(sorted, query, { it.name }, keep = { it.roleId in held })
    val maxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.8f).dp
    chat.cipherline.nativeapp.design.ClSheet(onDismiss) { closer ->
        // With a search field the sheet keeps one height, so filtering does not make it jump.
        Column(Modifier.fillMaxWidth().then(if (searchable) Modifier.height(maxH) else Modifier.heightIn(max = maxH)).imePadding().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    ClText("Roles", Cl.Roles.modalTitle)
                    ClText("${held.count { id -> roles.any { it.roleId == id } }} of ${roles.size} · $who", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                }
                ClButton("Done", { closer.close() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
            if (searchable) RoleSearchField(roles.size, query, { query = it })
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
            if (shown.isEmpty()) NoRolesMatch(query, Modifier.padding(vertical = 6.dp))
            androidx.compose.foundation.lazy.LazyColumn(Modifier.fillMaxWidth().weight(1f, fill = false)) {
                items(shown.size, key = { shown[it].roleId }) { i ->
                    val r = shown[i]
                    val on = r.roleId in held
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(10.dp))
                            .semantics(mergeDescendants = true) { role = Role.Checkbox; contentDescription = r.name + if (on) ", assigned" else "" }
                            .clickable { onToggle(r, !on) }.padding(horizontal = 8.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Box(Modifier.size(12.dp).background(parseHexColor(r.color) ?: Cl.Colors.muted, CircleShape))
                        ClText(r.name, Cl.Roles.rowTitle, maxLines = 1, color = parseHexColor(r.color), modifier = Modifier.weight(1f))
                        chat.cipherline.nativeapp.design.ClCheckbox(on, { onToggle(r, it) })
                    }
                }
            }
        }
    }
}

/**
 * ui-3 #12: a person pressed-and-held anywhere in a server (a message author's avatar or name, a call
 * member) opens the SAME member card as the member list — and the message sheet's "Roles" opens the same
 * role list ([RoleAssignSheet]) directly. Gated exactly like the card: MANAGE_ROLES and at least one
 * assignable role; the server enforces the hierarchy. Hosted once per screen with [Host].
 */
object MemberCardNav {
    data class Req(val serverId: String, val userId: String, val rolesOnly: Boolean)
    val req = kotlinx.coroutines.flow.MutableStateFlow<Req?>(null)
    fun card(serverId: String, userId: String) { req.value = Req(serverId, userId, false) }
    fun roles(serverId: String, userId: String) { req.value = Req(serverId, userId, true) }
    /** Whether [roles] has anything to offer here (the viewer may manage roles and there are roles). */
    fun canManageRoles(serverId: String): Boolean = runCatching { Core.engine.srvAccess(serverId).canManageRoles && Core.engine.srvRoles(serverId).isNotEmpty() }.getOrDefault(false)

    @Composable
    fun Host() {
        val r by req.collectAsState()
        r?.let { q -> androidx.compose.runtime.key(q) { MemberFor(q) { if (req.value == q) req.value = null } } }
    }
}

@Composable
private fun MemberFor(q: MemberCardNav.Req, onDismiss: () -> Unit) {
    fun find(): SrvMemberFfi? = Core.engine.srvMemberList(q.serverId, null, "").groups.flatMap { it.members }.firstOrNull { it.userId == q.userId }
    var m by remember { mutableStateOf(runCatching { find() }.getOrNull()) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(q) {
        if (m == null) {
            runCatching { withContext(Dispatchers.IO) { Core.engine.srvMembersRefresh(q.serverId, null) } }
            m = runCatching { find() }.getOrNull()
            if (m == null) onDismiss()   // not a member any more
        }
    }
    val member = m ?: return
    val access = remember(q.serverId) { Core.engine.srvAccess(q.serverId) }
    if (!q.rolesOnly) {
        val name = remember(q.serverId) { Core.engine.servers()?.firstOrNull { it.serverId == q.serverId }?.name ?: "" }
        MemberCardSheet(q.serverId, name, member, access, onDismiss, tab = false)
        return
    }
    val roles = remember(q.serverId) { Core.engine.srvRoles(q.serverId) }
    if (!access.canManageRoles || roles.isEmpty()) { LaunchedEffect(Unit) { onDismiss() }; return }
    var mine by remember(member.userId) { mutableStateOf(member.roleIds.toSet()) }
    var error by remember { mutableStateOf<String?>(null) }
    RoleAssignSheet(member.displayName, roles, mine, onToggle = { r, on ->
        val prev = mine; mine = if (on) mine + r.roleId else mine - r.roleId
        scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.srvSetRole(q.serverId, member.userId, r.roleId, on) } }.onFailure { mine = prev; error = it.srvCopy() } }
    }, error = error, onDismiss = onDismiss)
}
