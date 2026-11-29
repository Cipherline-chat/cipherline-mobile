package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.calls.CallManager
import chat.cipherline.nativeapp.calls.CallPermission
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClEmptyState
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ActivityEntryFfi
import uniffi.cl_ffi.AnniversaryFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.FriendActivityFfi
import uniffi.cl_ffi.FriendCallFfi
import uniffi.cl_ffi.SoloCardFfi

/**
 * The Friends page's Activity tab — desktop `FriendsActivityPanel` (the right-hand panel while the
 * Friends page is open) as a tab of the phone's Friends screen: what friends are doing NOW (calls
 * you can see + Join, games, music / video) and a short RECENT timeline this phone saw while the
 * app was running, plus today's friendship anniversaries.
 *
 * Every rule (privacy filters, ordering, grouping, bounds, the words) is in the core
 * (`cl_sync::friend_activity`); this draws `friendActivity()` and re-reads it on friend /
 * presence / activity / call events and every 30 s (relative times stay honest). Tap-throughs
 * match desktop: a card or a row opens that profile; a call card's faces open their profiles and
 * Join joins the call (voice channel or Calls-channel call) like the server list does.
 */
private const val RECENT_COLLAPSED = 10

private val CardName = androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 14.sp, lineHeight = 18.sp)
private val CardSmall = androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 11.5.sp, lineHeight = 15.sp)
private val CardTitle = androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 13.5.sp, lineHeight = 18.sp)
private val CardDetail = androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 12.sp, lineHeight = 16.sp)
private val Head = androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(800), fontSize = 11.sp, lineHeight = 14.sp, letterSpacing = 0.88.sp)

/** The view, re-read live. */
@Composable
fun rememberFriendActivity(): FriendActivityFfi? {
    var view by remember { mutableStateOf<FriendActivityFfi?>(null) }
    val ver by FriendActivity.version.collectAsState()
    var tick by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) {
        Core.events.collect { e ->
            if (e is EngineEventFfi.FriendsChanged || e is EngineEventFfi.VoiceStateChanged || e is EngineEventFfi.ServersChanged ||
                (e is EngineEventFfi.Live && e.name == "friend_activity:changed")) tick++
        }
    }
    LaunchedEffect(Unit) { while (true) { delay(30_000); tick++ } }
    LaunchedEffect(ver, tick) {
        val offset = java.util.TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 60_000
        view = withContext(Dispatchers.IO) { runCatching { Core.engine.friendActivity(offset) }.getOrNull() }
    }
    return view
}

@Composable
fun FriendsActivityList(bottom: Dp, friendsLoaded: Boolean, onAdd: () -> Unit) {
    val v = rememberFriendActivity()
    var expanded by rememberSaveable { mutableStateOf(false) }
    LazyColumn(contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = bottom), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        when {
            v == null || (!v.loaded && !friendsLoaded) -> {
                item { SectionHead("Active now", null, null) }
                items(3) { SkeletonRow() }
            }
            v.friendCount == 0u -> item {
                ClEmptyState("No friends to follow yet", "Add a few friends and you’ll see their games, music and calls here.",
                    action = { ClButton("Add a Friend", onAdd, size = ClButtonSize.Sm, icon = ClIcons.AddFriend) })
            }
            v.activeCount == 0u && v.recent.isEmpty() && v.today.isEmpty() -> item {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    ClEmptyState("All quiet in the deep", "When friends start a game, put on some music or hop into a call, it’ll surface here.")
                    ClText("Seen only on this device. Nothing here is stored on a server.", Cl.Roles.caption, ClTone.Tertiary, align = androidx.compose.ui.text.style.TextAlign.Center, modifier = Modifier.padding(horizontal = 24.dp))
                }
            }
            else -> content(v, expanded) { expanded = !expanded }
        }
    }
}

private fun LazyListScope.content(v: FriendActivityFfi, expanded: Boolean, onToggle: () -> Unit) {
    item(key = "h-now") { SectionHead("Active now", v.activeCount.toInt().takeIf { it > 0 }, null) }
    if (v.activeCount == 0u) item(key = "now-quiet") { ClText("Nobody’s in a game, a call or a song right now.", Cl.Roles.bodySm, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 4.dp)) }
    items(v.calls, key = { "call-${it.kind}:${it.id}" }) { CallCard(it) }
    items(v.solo, key = { "solo-${it.userId}" }) { SoloCard(it) }
    item(key = "h-recent") { SectionHead("Recent", null, "last 24h · this device") }
    items(v.today, key = { "anniv-${it.userId}" }) { AnniversaryRow(it) }
    if (v.recent.isEmpty()) item(key = "recent-quiet") { ClText("What friends get up to while you’re here will show up here.", Cl.Roles.bodySm, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 4.dp)) }
    val shown = if (expanded) v.recent else v.recent.take(RECENT_COLLAPSED)
    items(shown, key = { "r-${it.id}" }) { RecentRow(it) }
    if (v.recent.size > RECENT_COLLAPSED) item(key = "more") {
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
            ClButton(if (expanded) "Show less" else "Show ${v.recent.size - RECENT_COLLAPSED} more", onToggle, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        }
    }
    item(key = "privacy") {
        ClText("Seen only on this device while Cipherline was open. Nothing here is stored on a server.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 4.dp, vertical = 6.dp))
    }
}

@Composable
private fun SectionHead(title: String, count: Int?, hint: String?) {
    Row(Modifier.padding(start = 4.dp, end = 4.dp, top = 14.dp, bottom = 2.dp).semantics(mergeDescendants = true) { heading() }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        ClText(title, Head, ClTone.Tertiary, uppercase = true)
        count?.let {
            Box(Modifier.background(Cl.Colors.lume.copy(alpha = 0.15f), RoundedCornerShape(8.dp)).padding(horizontal = 6.dp, vertical = 1.dp).semantics { contentDescription = "$it friends" }) {
                ClText("$it", Cl.Roles.badge, ClTone.Accent)
            }
        }
        hint?.let { ClText("· $it", CardSmall, ClTone.Tertiary, maxLines = 1) }
    }
}

@Composable
private fun SkeletonRow() {
    Row(Modifier.fillMaxWidth().padding(4.dp).clearAndSetSemantics { }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.size(44.dp).background(Cl.Colors.surface, RoundedCornerShape(12.dp)))
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(Modifier.width(140.dp).height(10.dp).background(Cl.Colors.surface, RoundedCornerShape(5.dp)))
            Box(Modifier.width(90.dp).height(8.dp).background(Cl.Colors.surface, RoundedCornerShape(4.dp)))
        }
    }
}

private val cardShape = RoundedCornerShape(16.dp)
private fun Modifier.card() = this.fillMaxWidth().clip(cardShape).background(Cl.Colors.deep).border(1.dp, Cl.Colors.border, cardShape)

/** The art box: the kind's mark (desktop's panel never fetches a cover: covers are for profiles). */
@Composable
private fun ArtBox(content: @Composable () -> Unit) {
    Box(Modifier.size(44.dp).background(Cl.Colors.surface, RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) { content() }
}

/** Someone playing / listening / watching: the art with their avatar tucked on its corner, name · kind, title, detail. */
@Composable
private fun SoloCard(c: SoloCardFfi) {
    Row(
        Modifier.card().clickable(onClickLabel = "Open profile") { ProfileNav.open(c.userId) }
            .semantics(mergeDescendants = true) { contentDescription = c.spoken }.heightIn(min = 64.dp).padding(12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(50.dp)) {
            ArtBox {
                val m = c.media
                if (c.kind == "game") {
                    val glyph = remember(c.title) { runCatching { Core.engine.gameRow(c.title).glyph }.getOrNull() }
                    if (glyph == "block") BlockGlyph(24.dp, Cl.Colors.lume) else ControllerGlyph(26.dp, Cl.Colors.lume)
                } else ActivitySourceIcon(c.kind, m?.source, 22.dp)
            }
            Box(Modifier.align(Alignment.BottomEnd).offset(4.dp, 4.dp).background(Cl.Colors.deep, CircleShape).padding(2.dp)) { ClAvatar(c.userId, c.username, 22.dp) }
        }
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClText(c.username, CardName, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                if (c.kind != "game") EqBars(Cl.Colors.ok)
                ClText(c.kindLabel, CardSmall, ClTone.Tertiary, maxLines = 1)
            }
            ClText(c.title, CardTitle, maxLines = 1)
            c.detail?.let { ClText(it, CardDetail, ClTone.Tertiary, maxLines = 1) }
            c.also?.let { a ->
                Row(Modifier.padding(top = 2.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                    ActivitySourceIcon(c.media?.kind ?: "listening", c.media?.source, 11.dp)
                    ClText(a, CardDetail, ClTone.Secondary, maxLines = 1)
                }
            }
        }
    }
}

/** One call (voice channel or Calls-channel call) with every friend in it: faces, who else, Join. */
@Composable
private fun CallCard(c: FriendCallFfi) {
    fun join() {
        if (c.mine) { CallManager.minimized.value = false; return }
        CallPermission.then(false) {
            if (c.kind == "huddle") CallManager.joinHuddle(c.serverId, c.channelId, c.id, c.channelName)
            else CallManager.joinVoice(c.serverId, c.channelId, c.channelName)
        }
    }
    Column(Modifier.card().border(1.dp, Cl.Colors.ok.copy(alpha = 0.25f), cardShape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(Modifier.semantics(mergeDescendants = true) { contentDescription = "${c.channelName}, in a call, ${c.serverName}" }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Box(Modifier.size(44.dp).background(Cl.Colors.ok.copy(alpha = 0.12f), RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) {
                ClIcon(ClIcons.Volume, 20.dp, Cl.Colors.ok)
                Box(Modifier.align(Alignment.TopEnd).offset((-5).dp, 5.dp).size(8.dp).background(Cl.Colors.ok, CircleShape))
            }
            Column(Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    ClText(c.channelName, CardName, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                    ClText("In a call", CardSmall, ClTone.Tertiary, maxLines = 1)
                }
                ClText(c.serverName, CardDetail, ClTone.Tertiary, maxLines = 1)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(0.dp)) {
                val names = c.who
                c.friendIds.take(4).forEach { id ->
                    val name = remember(id) { runCatching { Core.engine.userName(id) }.getOrNull() ?: "Friend" }
                    Box(
                        Modifier.size(40.dp).clip(CircleShape).clickable(onClickLabel = "Open profile") { ProfileNav.open(id) }
                            .semantics { contentDescription = "$name, in ${c.channelName}. Open profile" },
                        contentAlignment = Alignment.Center,
                    ) { ClAvatar(id, name, 28.dp) }
                }
                if (names.isEmpty()) Spacer(Modifier.width(0.dp))
            }
            Text2(c.who, c.others, Modifier.weight(1f))
            if (c.mine) {
                Box(Modifier.clip(RoundedCornerShape(10.dp)).background(Cl.Colors.ok.copy(alpha = 0.14f)).clickable(onClickLabel = "Open your call") { join() }.padding(horizontal = 10.dp, vertical = 10.dp)) {
                    ClText("You’re here", CardSmall, ClTone.Ok)
                }
            } else {
                ClButton("Join", ::join, size = ClButtonSize.Sm, contentDescription = "Join ${c.channelName} in ${c.serverName}")
            }
        }
    }
}

@Composable
private fun Text2(who: String, others: String, modifier: Modifier) {
    androidx.compose.material3.Text(
        buildAnnotatedString {
            withStyle(SpanStyle(color = Cl.Colors.text)) { append(who) }
            if (others.isNotEmpty()) withStyle(SpanStyle(color = Cl.Colors.faint)) { append(others) }
        },
        modifier = modifier, style = CardDetail, maxLines = 2, overflow = TextOverflow.Ellipsis,
    )
}

/** Lucide strokes for the Recent rows' kind badges (power, pen-line, image, hand). */
private val KIND_PATHS = mapOf(
    "online" to listOf("M12 2v10", "M18.4 6.6a9 9 0 1 1-12.77.04"),
    "status" to listOf("M13 21h8", "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"),
    "renamed" to listOf("M13 21h8", "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"),
    "avatar" to listOf("M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z", "M7 9a2 2 0 1 0 4 0a2 2 0 1 0 -4 0", "m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"),
    "high_five" to listOf("M18 11V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2", "M14 10V4a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2", "M10 10.5V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2v8", "M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"),
)

@Composable
private fun StrokeGlyph(paths: List<String>, size: Dp, color: Color) {
    val ps = remember(paths) { paths.map { svgPath(it) } }
    Canvas(Modifier.size(size).clearAndSetSemantics { }) {
        scale(this.size.width / 24f, pivot = Offset.Zero) { ps.forEach { drawPath(it, color, style = Stroke(2.8f, cap = StrokeCap.Round, join = StrokeJoin.Round)) } }
    }
}

private fun kindColor(kind: String): Color = when (kind) {
    "online" -> Cl.Colors.ok; "playing" -> Cl.Colors.lume; "listening", "watching" -> Cl.Colors.ok
    "high_five", "anniversary" -> Cl.Colors.glow; "new_friend" -> Cl.Colors.lume; else -> Cl.Colors.muted
}

@Composable
private fun KindBadge(kind: String) {
    val tint = kindColor(kind)
    Box(Modifier.size(18.dp).background(Cl.Colors.abyss, CircleShape).padding(2.dp).background(tint.copy(alpha = 0.22f), CircleShape), contentAlignment = Alignment.Center) {
        when (kind) {
            "playing" -> ControllerGlyph(11.dp, tint)
            "listening" -> MusicNoteGlyph(10.dp, tint)
            "watching" -> WatchingGlyph(10.dp, tint)
            "new_friend" -> ClIcon(ClIcons.AddFriend, 10.dp, tint, strokeWidth = 2.8f)
            "anniversary" -> LucideIcon("cake", 10.dp, tint, stroke = 2.6f)
            else -> KIND_PATHS[kind]?.let { StrokeGlyph(it, 10.dp, tint) }
        }
    }
}

@Composable
private fun RowShell(userId: String, username: String, kind: String, spoken: String, trailing: (@Composable () -> Unit)?, body: @Composable () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(onClickLabel = "Open profile") { ProfileNav.open(userId) }
            .semantics(mergeDescendants = true) { contentDescription = spoken }.heightIn(min = 52.dp).padding(horizontal = 6.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(36.dp)) {
            ClAvatar(userId, username, 34.dp)
            Box(Modifier.align(Alignment.BottomEnd).offset(3.dp, 3.dp)) { KindBadge(kind) }
        }
        Column(Modifier.weight(1f)) { body() }
        trailing?.invoke()
    }
}

@Composable
private fun RecentRow(e: ActivityEntryFfi) {
    val bold = SpanStyle(fontWeight = FontWeight(800), color = Cl.Colors.text)
    RowShell(e.userId, e.username, e.kind, e.spoken, trailing = { ClText(e.ago, Cl.Roles.timestamp, ClTone.Tertiary) }) {
        androidx.compose.material3.Text(
            buildAnnotatedString {
                if (e.kind == "new_friend") { append("You and "); withStyle(bold) { append(e.username) }; append(" are now friends") }
                else {
                    withStyle(bold) { append(e.username) }; append(" "); append(e.verb)
                    e.what?.let { append(" "); withStyle(SpanStyle(fontWeight = FontWeight(800), color = Cl.Colors.lume)) { append(it) } }
                }
            },
            style = CardDetail.copy(fontSize = 13.sp, lineHeight = 17.sp), color = Cl.Colors.muted, maxLines = 2, overflow = TextOverflow.Ellipsis,
        )
        val sub = listOfNotNull(e.emoji?.takeIf { !it.startsWith("cl:") }, e.sub).joinToString(" ").ifBlank { null }
        sub?.let { ClText(it, CardDetail, ClTone.Tertiary, maxLines = 1) }
    }
}

@Composable
private fun AnniversaryRow(a: AnniversaryFfi) {
    RowShell(a.userId, a.username, "anniversary", "${a.label} of friendship with ${a.username} today. Open profile", trailing = null) {
        androidx.compose.material3.Text(
            buildAnnotatedString {
                withStyle(SpanStyle(fontWeight = FontWeight(800), color = Cl.Colors.glow)) { append(a.label) }
                append(" of friendship with "); withStyle(SpanStyle(fontWeight = FontWeight(800), color = Cl.Colors.text)) { append(a.username) }
            },
            style = CardDetail.copy(fontSize = 13.sp, lineHeight = 17.sp), color = Cl.Colors.muted, maxLines = 2, overflow = TextOverflow.Ellipsis,
        )
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            ClText("Today", CardDetail, ClTone.Tertiary)
            LucideIcon("sparkles", 11.dp, Cl.Colors.glow)
        }
    }
}
