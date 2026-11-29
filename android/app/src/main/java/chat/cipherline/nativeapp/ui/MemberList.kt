package chat.cipherline.nativeapp.ui

import androidx.compose.ui.graphics.compositeOver
import chat.cipherline.nativeapp.design.readableNameColor
import chat.cipherline.nativeapp.design.bright
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import chat.cipherline.nativeapp.core.Push
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClChip
import chat.cipherline.nativeapp.design.ClChipTone
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClPresence
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.SrvMemberFfi

// The real member list (desktop ServerContextPanel): ONLINE members grouped by their highest
// hoisted role, then "Online — N", then a flat "Offline — N"; presence dots, a phone mark, the
// game, an owner crown and role-coloured names. A private channel lists only its viewers
// (`GET channels/:cid/viewers`). Tap a member for the sheet (profile, roles, nickname, kick, ban).

private fun presence(status: String) = chat.cipherline.nativeapp.design.clPresenceOf(status)

/**
 * ui-4 (owner 2026-11-17, phone: "first time swiping right to left to open a server side bar and show the members is
 * laggy. Can we make it so only a few members are loaded and then as you scroll it loads more?").
 *
 * The roster is fetched, grouped (core `srvMemberList`: desktop's order — online by hoisted role, Online, Offline) and
 * FLATTENED into rows on a background thread; the UI only ever receives a window of those rows: the first screenful
 * ([ROSTER_FIRST]) at once, then [ROSTER_PAGE] more each time the list nears its end (a small "Loading more" footer
 * while rows remain). The channel info page used to compose every member (600 in the test server) in a plain Column —
 * ~1.7 s of main-thread composition landing inside the first swipe. Group headers keep the core's full counts
 * ("Offline — 600") whatever is shown; search asks the core over ALL members (never just the loaded rows).
 */
internal const val ROSTER_FIRST = 30
internal const val ROSTER_PAGE = 40

/** One row of the flattened roster: a group header or a member (with its slab position in a hoisted role group). */
internal sealed class RosterRow(val key: String, val type: Int) {
    class Header(val title: String, val first: Boolean, k: String) : RosterRow("g:$k", 0)
    class Member(val m: SrvMemberFfi, val pos: GroupRowPos?) : RosterRow("m:" + m.userId, 1)
}

/** Groups → rows (pure; runs on the IO thread). */
internal fun flattenRoster(groups: List<uniffi.cl_ffi.SrvMemberGroupFfi>): List<RosterRow> {
    val out = ArrayList<RosterRow>(groups.sumOf { it.members.size + 1 })
    groups.forEachIndexed { gi, g ->
        out.add(RosterRow.Header(g.title, gi == 0, g.key))
        val slab = isHoistedGroup(g.key); val n = g.members.size
        g.members.forEachIndexed { i, m -> out.add(RosterRow.Member(m, if (slab) groupRowPosition(i, n) else null)) }
    }
    return out
}

/** The windowed roster: [rows] is the visible window (state), the rest stays off the UI. */
@androidx.compose.runtime.Stable
internal class Roster(val serverId: String) {
    var rows by mutableStateOf<List<RosterRow>>(emptyList()); private set
    var hasMore by mutableStateOf(false); private set
    var access by mutableStateOf<uniffi.cl_ffi.ServerAccessFfi?>(null); private set
    /** null = nothing read yet; else the core's `loading` (a restricted channel's viewer set is not known yet). */
    var loading by mutableStateOf<Boolean?>(null); private set
    var loaded by mutableStateOf(false); private set
    @Volatile private var all: List<RosterRow> = emptyList()
    private var byId: Map<String, SrvMemberFfi> = emptyMap()
    private var shown = ROSTER_FIRST
    fun member(id: String): SrvMemberFfi? = byId[id]
    internal fun publish(next: List<RosterRow>, a: uniffi.cl_ffi.ServerAccessFfi?, isLoading: Boolean, isLoaded: Boolean, resetWindow: Boolean) {
        if (resetWindow) shown = ROSTER_FIRST
        all = next
        byId = next.mapNotNull { (it as? RosterRow.Member)?.m }.associateBy { it.userId }
        access = a; loading = isLoading; loaded = isLoaded
        window()
    }
    fun loadMore() { if (shown < all.size) { shown += ROSTER_PAGE; window() } }
    private fun window() {
        val n = minOf(shown, all.size)
        rows = if (n == all.size) all else all.subList(0, n)
        hasMore = n < all.size
    }
}

/**
 * The roster and the caller's access, read on a background thread (daily-fixes #5: `srvMemberList` used to run in
 * composition). Cached data first (no network wait), then the server's fresh roster. A presence / role update re-reads
 * it and keeps the window where it is; a new search query starts again at the first page.
 */
@Composable
internal fun rememberRoster(serverId: String, channelId: String?, query: String): Roster {
    val r = remember(serverId, channelId) { Roster(serverId) }
    var version by remember(serverId, channelId) { mutableStateOf(0) }
    LaunchedEffect(serverId, channelId) {
        launch {
            Core.events.collect {
                if (it is EngineEventFfi.FriendsChanged || it is EngineEventFfi.ServersChanged || (it is EngineEventFfi.OwnDataChanged && it.slot == "server_members")) version++
            }
        }
        runCatching { withContext(Dispatchers.IO) { Core.engine.srvMembersRefresh(serverId, channelId); Core.engine.srvAccessRefresh(serverId) } }
        version++
    }
    var lastQuery by remember(serverId, channelId) { mutableStateOf<String?>(null) }
    LaunchedEffect(serverId, channelId, query, version) {
        val (rows, list, access) = withContext(Dispatchers.IO) {
            val l = Core.engine.srvMemberList(serverId, channelId, query)
            Triple(flattenRoster(l.groups), l, Core.engine.srvAccess(serverId))
        }
        r.publish(rows, access, list.loading, version > 0, resetWindow = lastQuery != query)
        lastQuery = query
    }
    return r
}

/** Grows the roster window as the list nears its end (a few rows ahead, so the footer rarely shows). */
@Composable
internal fun RosterPager(state: androidx.compose.foundation.lazy.LazyListState, r: Roster) {
    chat.cipherline.nativeapp.core.RecompProbe("RosterPager")
    LaunchedEffect(state, r) {
        androidx.compose.runtime.snapshotFlow {
            val info = state.layoutInfo
            Triple(info.visibleItemsInfo.lastOrNull()?.index ?: 0, info.totalItemsCount, r.hasMore)
        }.collect { (last, total, more) -> if (more && total > 0 && last >= total - 12) r.loadMore() }
    }
}

/**
 * The windowed roster as lazy items (stable keys + content types: a presence change recomposes only the rows whose
 * member changed). For the parent's LazyColumn (channel info, the Members page).
 */
internal fun androidx.compose.foundation.lazy.LazyListScope.rosterItems(r: Roster, onOpen: (String) -> Unit) {
    val rows = r.rows
    when {
        r.loading == null || r.loading == true -> item(key = "roster-loading", contentType = "roster-note") { ClText("Loading…", Cl.Roles.caption, ClTone.Tertiary) }
        rows.isEmpty() -> item(key = "roster-none", contentType = "roster-note") { ClText(if (!r.loaded) "Loading…" else "No members found", Cl.Roles.caption, ClTone.Tertiary) }
    }
    items(rows, key = { it.key }, contentType = { it.type }) { row ->
        when (row) {
            is RosterRow.Header -> MemberGroupHeader(row.title, row.first)
            is RosterRow.Member -> { val id = row.m.userId; MemberRow(r.serverId, row.m, row.pos) { onOpen(id) } }
        }
    }
    if (r.hasMore) item(key = "roster-more", contentType = "roster-more") {
        Row(Modifier.fillMaxWidth().padding(vertical = 10.dp), horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
            androidx.compose.material3.CircularProgressIndicator(Modifier.size(16.dp), color = Cl.Colors.faint, strokeWidth = 2.dp)
            ClText("Loading more", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 8.dp))
        }
    }
}

/** The member's sheet over a roster (looked up in the full roster, not just the shown window). */
@Composable
internal fun RosterMemberSheet(serverId: String, serverName: String, r: Roster, id: String?, onDismiss: () -> Unit) {
    val m = id?.let { r.member(it) } ?: return
    val access = r.access ?: return
    MemberSheet(serverId, serverName, m, access, onDismiss = onDismiss, tab = false)
}

// ── Role groups (rail-banner lane #4, owner 2026-11-16: "I would like separated roles to have
// this little darker backdrop behind them like on the desktop") ──
// Desktop ServerContextPanel + utils/hoistedGroupRow.ts: a hoisted role's members ("Display members
// separately") sit on ONE darker slab — every row the same bg-black/[0.12] wash, rows flush, only
// the slab's outer corners rounded (rounded-lg = 8 px); "Online — N" and "Offline — N" stay flat.
// Headers: 10 px mono semibold, uppercase, tracking-widest, faint, px-1, mb-1.5; groups 12 px apart
// (space-y-3); rows px-2 py-1.5, a 32 px avatar, gap 2.5 (10 px); offline = the name at
// white/30 and the avatar at 35 % opacity, whatever the role colour.

/** Desktop `GroupRowPosition`. */
internal enum class GroupRowPos { Single, First, Middle, Last }

/** Desktop `getGroupRowPosition`. */
internal fun groupRowPosition(index: Int, total: Int): GroupRowPos = when {
    total <= 1 -> GroupRowPos.Single
    index <= 0 -> GroupRowPos.First
    index >= total - 1 -> GroupRowPos.Last
    else -> GroupRowPos.Middle
}

/** Core groups are `role:<id>` (a hoisted role), `online`, `offline`: only role groups get the slab. */
internal fun isHoistedGroup(key: String) = key.startsWith("role:")

/**
 * Desktop's wash is `bg-black/[0.12]` over its panel. On the phone the list sits on the darkest page
 * colour (abyss #0B0F1E), where 12 % black is 11,15,30 → 10,13,26: measured on the emulator it was
 * invisible. 30 % (8,11,21) is the smallest step that reads as a darker slab on the device while
 * staying the same quiet grouping cue (not a card, no border, no elevation).
 */
/** A hoisted role's slab: a darker wash in dark themes. Item 4 (owner: "this dark border around them, too dark, make it just the
 * cream color"): in light themes the black wash read as a dark smear, so the cream panel colour (HC light: its raise). */
private val GroupWash: androidx.compose.ui.graphics.Color get() = if (chat.cipherline.nativeapp.design.ClTheme.palette.isLight) (if (chat.cipherline.nativeapp.design.ClTheme.palette.highContrast) Cl.Colors.raise else Cl.Colors.surface) else androidx.compose.ui.graphics.Color.Black.copy(alpha = 0.30f)
private const val GROUP_RADIUS = 8

/** Desktop `getGroupRowRoundingClass`. */
private fun groupRowShape(pos: GroupRowPos): RoundedCornerShape {
    val r = GROUP_RADIUS.dp
    return when (pos) {
        GroupRowPos.Single -> RoundedCornerShape(r)
        GroupRowPos.First -> RoundedCornerShape(topStart = r, topEnd = r)
        GroupRowPos.Last -> RoundedCornerShape(bottomStart = r, bottomEnd = r)
        GroupRowPos.Middle -> RoundedCornerShape(0.dp)
    }
}

/** Desktop's group header: `text-[10px] font-mono font-semibold uppercase tracking-widest text-cl-faint px-1 mb-1.5`. */
private val GroupHeaderStyle = Cl.Roles.monoSm.copy(fontWeight = androidx.compose.ui.text.font.FontWeight(600), letterSpacing = 1.05.sp)

@Composable
private fun MemberGroupHeader(title: String, first: Boolean) {
    ClText(
        title, GroupHeaderStyle, ClTone.Tertiary, uppercase = true, maxLines = 2,
        modifier = Modifier.fillMaxWidth().padding(start = 4.dp, end = 4.dp, top = if (first) 0.dp else 12.dp, bottom = 6.dp).semantics { heading() },
    )
}

@Composable
private fun MemberRow(serverId: String, m: SrvMemberFfi, pos: GroupRowPos?, onClick: () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("MemberRow")
    val offline = m.status == "offline"
    val shape = pos?.let(::groupRowShape) ?: RoundedCornerShape(GROUP_RADIUS.dp)
    Row(
        Modifier.fillMaxWidth()
            // Flat groups: desktop space-y-0.5 between rows; a slab's rows butt flush.
            .padding(bottom = if (pos == null) 2.dp else 0.dp)
            .clip(shape).then(if (pos != null) Modifier.background(GroupWash) else Modifier)
            .clickable(onClick = onClick).padding(horizontal = 8.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(Modifier.alpha(if (offline) 0.35f else 1f)) {
            // The ring and the dot's backing disc are the row's own colour (desktop ServerContextPanel `--status-backing`).
            ClAvatar(m.userId, m.username, 32.dp, status = presence(m.status), isSelf = false, onMobile = m.onMobile,
                surface = if (pos != null) GroupWash.compositeOver(Cl.Colors.abyss) else Cl.Colors.abyss)
        }
        Column(Modifier.weight(1f)) {
            Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
                // Gradient role colours on the NAME only (desktop: offline rows stay the dimmed solid).
                RoleNameText(m.displayName, Cl.Roles.rowTitle, color = if (offline) OfflineName else (readableNameColor(parseHexColor(m.color)) ?: Cl.Colors.text),
                    primary = if (offline) null else parseHexColor(m.color), secondary = if (offline) null else parseHexColor(m.secondaryColor), modifier = Modifier.weight(1f, fill = false))
                // Desktop member row: the icon of their highest role that has one, right after the name (dimmed with the row when offline).
                m.icon?.let { RoleIconBadge(serverId, it, if (m.game != null) 14.dp else 16.dp, modifier = Modifier.alpha(if (offline) 0.4f else 1f)) }
                if (m.isOwner) ClIcon(ClIcons.Crown, 12.dp, Cl.Colors.glow, modifier = Modifier.semantics { contentDescription = "Server Owner" })
                if (m.isMe) ClText("(you)", Cl.Roles.caption, ClTone.Tertiary)
            }
            // Desktop StatusLine: "Playing X" (controller), else what they listen to / watch (platform logo).
            val heard = FriendActivity.observe(m.userId)?.takeIf { m.game == null && !offline }
            if (m.game != null || heard != null) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                if (m.game != null) ControllerGlyph(12.dp, Cl.Colors.faint) else ActivitySourceIcon(heard!!.kind, heard.source, 11.dp, Cl.Colors.faint)
                ClText(m.game?.let { "Playing $it" } ?: heard!!.line, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
            }
            if (m.isMuted) ClText("Timed out", Cl.Roles.caption, ClTone.Warm)
        }
    }
}

/** Desktop: an offline member's name is `rgba(255,255,255,0.30)`, role colour or not. */
/** Desktop white/30; in light themes the ink at 45 % (white was invisible on the cream page). */
private val OfflineName: androidx.compose.ui.graphics.Color get() = Cl.Colors.bright.copy(alpha = if (chat.cipherline.nativeapp.design.ClTheme.palette.isLight) 0.45f else 0.30f)

/** Full-screen member list (server menu → Members): a LAZY list with stable keys, so only the rows on screen exist. */
@Composable
fun ServerMembersScreen(serverId: String, serverName: String, onBack: () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("ServerMembersScreen")
    BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onBack)
    var query by remember { mutableStateOf("") }
    var sheetFor by remember { mutableStateOf<String?>(null) }
    // ui-4: windowed like the channel info page; the search field still asks the core over every member.
    val r = rememberRoster(serverId, null, query)
    val listState = androidx.compose.foundation.lazy.rememberLazyListState()
    RosterPager(listState, r)
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding()) {
        ClTopBar("Members", serverName, onBack = onBack)
        androidx.compose.foundation.lazy.LazyColumn(Modifier.weight(1f).navigationBarsPadding(), state = listState, contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp)) {
            item(key = "search", contentType = "search") { Box(Modifier.padding(bottom = 10.dp)) { ClInput(query, { query = it }, placeholder = "Search members") } }
            rosterItems(r) { sheetFor = it }
        }
    }
    RosterMemberSheet(serverId, serverName, r, sheetFor) { sheetFor = null }
}

/**
 * The member's sheet (desktop member menu + the Members tab's row actions): View Profile, role
 * toggles (MANAGE_ROLES), Change Nickname (own: CHANGE_NICKNAME, other: MANAGE_NICKNAMES), and —
 * never on yourself or the owner — Timeout, Kick, Ban. Kick / ban confirm with desktop's copy.
 * `tab` adds the Members tab's Mute and (owner only) Transfer ownership.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun MemberSheet(serverId: String, serverName: String, m: SrvMemberFfi, access: uniffi.cl_ffi.ServerAccessFfi, onDismiss: () -> Unit, tab: Boolean) =
    // member-card lane: the compact member card (MemberCard.kt).
    MemberCardSheet(serverId, serverName, m, access, onDismiss, tab)

@Composable
internal fun SrvDialog(title: String, subtitle: String?, onDismiss: () -> Unit, content: @Composable () -> Unit) {
    androidx.compose.ui.window.Dialog(onDismissRequest = onDismiss) {
        val shape = RoundedCornerShape(Cl.Radii.xl.dp)
        Column(Modifier.background(Cl.Colors.deep, shape).border(1.dp, Cl.Colors.border, shape).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(title, Cl.Roles.modalTitle)
            subtitle?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary) }
            content()
        }
    }
}

// ── Invite People ──────────────────────────────────────────────────────────────────────

/**
 * Desktop ServerInviteModal: a working link is already there (the newest still-usable invite, or
 * a new 7-day one), Copy it, "Edit link settings" (Expire after / Max uses — the link remakes
 * itself after a short pause and the superseded one is revoked unless it was shared), and recent
 * friends (or a search) with an Invite button that DMs the link.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun InvitePeopleSheet(serverId: String, serverName: String, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current
    var invite by remember { mutableStateOf<uniffi.cl_ffi.SrvInviteFfi?>(null) }
    var ownCode by remember { mutableStateOf<String?>(null) }
    var shared by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var working by remember { mutableStateOf(true) }
    var copied by remember { mutableStateOf(false) }
    var showOptions by remember { mutableStateOf(false) }
    var expiry by remember { mutableStateOf(604800L) }
    var uses by remember { mutableStateOf(-1L) }
    var customExpiry by remember { mutableStateOf("1") }
    var customUnit by remember { mutableStateOf("days") }
    var customUses by remember { mutableStateOf("10") }
    var appliedKey by remember { mutableStateOf<String?>(null) }
    var query by remember { mutableStateOf("") }
    val sent = remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    var sendingTo by remember { mutableStateOf<String?>(null) }
    val exp = resolveExpiry(expiry, customExpiry, customUnit); val max = resolveUses(uses, customUses)
    val key = "${exp ?: "never"}|${max ?: "unlimited"}"
    val friends = remember(serverId, query, invite?.code) { Core.engine.srvInviteFriends(serverId, query) }
    val access = remember(serverId) { Core.engine.srvAccess(serverId) }

    LaunchedEffect(serverId) {
        runCatching { withContext(Dispatchers.IO) { Core.engine.srvMembersRefresh(serverId, null) } }
        runCatching { withContext(Dispatchers.IO) { Core.engine.srvInviteOpen(serverId) } }.onSuccess { invite = it; appliedKey = key }.onFailure { error = it.srvCopy() }
        working = false
    }
    // Settings changed: after a quiet moment make the matching link and retire the one it replaces.
    LaunchedEffect(key, working) {
        if (working || appliedKey == null || key == appliedKey) return@LaunchedEffect
        kotlinx.coroutines.delay(700)
        working = true; error = null
        runCatching { withContext(Dispatchers.IO) { Core.engine.srvInviteCreate(serverId, exp, max) } }.onSuccess { made ->
            val prev = ownCode; val prevShared = shared
            ownCode = made.code; shared = false; invite = made; copied = false; appliedKey = key
            if (prev != null && !prevShared && prev != made.code) scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.srvInviteRevoke(serverId, prev) } } }
        }.onFailure { error = it.srvCopy() }
        working = false
    }
    val ready = invite != null && !working && appliedKey == key
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    // ui-3 #5: a partial sheet (content up to ~62 % of the screen; the rest scrolls inside it).
    val inviteMaxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.62f).dp
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().heightIn(max = inviteMaxH).navigationBarsPadding().imePadding().padding(horizontal = 16.dp).padding(bottom = 16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("Invite People", Cl.Roles.modalTitle)
            ClText("to $serverName", Cl.Roles.caption, ClTone.Tertiary)
            SrvCard {
                ClText("Invite link", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
                ClText(if (working) (if (invite == null) "Creating a link…" else "Updating link…") else if (!ready) "Link out of date" else invite?.link ?: "No link available", Cl.Roles.body, if (ready) ClTone.Accent else ClTone.Tertiary)
                if (ready) invite?.takeIf { it.summary.isNotEmpty() }?.let { ClText(it.summary, Cl.Roles.caption, ClTone.Tertiary) }
            }
            ClButton(if (showOptions) "Hide link settings" else "Edit link settings", { showOptions = !showOptions }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
            if (showOptions) {
                InviteLimitPickers(expiry, { expiry = it }, uses, { uses = it }, customExpiry, { customExpiry = it }, customUnit, { customUnit = it }, customUses, { customUses = it })
                ClText("Changes update the link automatically.", Cl.Roles.caption, ClTone.Tertiary)
            }
            ClButton(if (copied) "Copied!" else "Copy link", { invite?.let { clipboard.setText(AnnotatedString(it.link)); copied = true; shared = true } }, enabled = ready, icon = if (copied) ClIcons.Check else ClIcons.Copy, fullWidth = true, variant = if (copied) ClButtonVariant.Ok else ClButtonVariant.Primary)
            ClText("Friends", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(top = 8.dp))
            ClInput(query, { query = it }, placeholder = "Search friends by name")
            if (friends.isEmpty()) ClText(if (query.isBlank()) "Friends you chat with or add show up here." else "No friends match “${query.trim()}”.", Cl.Roles.caption, ClTone.Tertiary)
            friends.forEach { f ->
                val done = ready && sent.value[f.userId] == invite?.code
                Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClAvatar(f.userId, f.name, 32.dp)
                    Column(Modifier.weight(1f)) {
                        ClText(f.name + f.tag.let { if (it.isNotEmpty()) " $it" else "" }, Cl.Roles.rowTitle, maxLines = 1)
                        if (f.inServer) ClText("Already in this server", Cl.Roles.caption, ClTone.Tertiary) else if (f.sub.isNotEmpty()) ClText(f.sub, Cl.Roles.caption, ClTone.Tertiary)
                    }
                    when {
                        f.inServer -> {}
                        done -> ClText("Sent ✓", Cl.Roles.caption, ClTone.Ok)
                        else -> ClButton("Invite", {
                            val code = invite?.code ?: return@ClButton
                            if (ownCode == code) shared = true
                            sendingTo = f.userId
                            scope.launch {
                                runCatching { withContext(Dispatchers.IO) { Core.engine.srvInviteSend(f.userId, code) } }.onSuccess { sent.value = sent.value + (f.userId to code) }.onFailure { error = it.srvCopy() }
                                sendingTo = null
                            }
                        }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Send, enabled = ready && sendingTo == null, loading = sendingTo == f.userId)
                    }
                }
            }
            ClText(if (access.tabInvites) "Past and active invites live in Manage → Invites." else "", Cl.Roles.caption, ClTone.Tertiary)
            error?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful) }
        }
    }
}
