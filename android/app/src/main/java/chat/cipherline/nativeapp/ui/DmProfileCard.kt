package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.ui.layout.layout
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.AnimatedMedia
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClAnimatedPicture
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClPresence
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.UserProfileFfi

// CHAT-129: the DM info card (desktop DmProfileCard.tsx in the right-hand panel) — the profile card
// in its small form: banner (their picture, else their theme), avatar with decoration + presence,
// name and tag, presence line, badges, custom status, the "right now" activity row, bio and local
// time. No showcase / Steam / mutuals / high five: the avatar and the name open the full profile,
// which has all of it. Visibility is the server's — the profile response already withholds what
// this viewer may not see.

private fun parseCardHex(h: String?): Color? = h?.let { runCatching { Color(android.graphics.Color.parseColor(it)) }.getOrNull() }

private fun cardPresence(s: String): ClPresence = chat.cipherline.nativeapp.design.clPresenceOf(s)

/** Desktop formatLastSeen, short form. */
private fun cardLastSeen(iso: String): String {
    val t = runCatching { java.time.Instant.parse(iso) }.getOrNull() ?: return "Offline"
    val mins = java.time.Duration.between(t, java.time.Instant.now()).toMinutes()
    return when {
        mins < 1 -> "Last seen just now"
        mins < 60 -> "Last seen ${mins}m ago"
        mins < 24 * 60 -> "Last seen ${mins / 60}h ago"
        mins < 7 * 24 * 60 -> "Last seen ${mins / (24 * 60)}d ago"
        else -> "Last seen " + java.time.format.DateTimeFormatter.ofPattern("MMM d").format(t.atZone(java.time.ZoneId.systemDefault()))
    }
}

private fun cardMonth(ym: String): String = runCatching {
    java.time.YearMonth.parse(ym).format(java.time.format.DateTimeFormatter.ofPattern("MMM yyyy"))
}.getOrDefault(ym)

/** App themes: the DM profile card is a dark island (desktop `.pcd`). */
@Composable
fun DmProfileCard(userId: String, fallbackName: String, modifier: Modifier = Modifier) =
    androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) { DmProfileCardBody(userId, fallbackName, modifier) }

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DmProfileCardBody(userId: String, fallbackName: String, modifier: Modifier) {
    // Seeded from the shared profile cache (ProfileCache, also behind the full profile page), revalidated underneath.
    var profile by remember(userId) { mutableStateOf<UserProfileFfi?>(ProfileCache.peek(userId)?.profile) }
    var extra by remember(userId) { mutableStateOf<org.json.JSONObject?>(ProfileCache.peek(userId)?.extra) }
    var banner by remember(userId) { mutableStateOf<ImageBitmap?>(null) }
    var failed by remember(userId) { mutableStateOf(false) }
    var attempt by remember(userId) { mutableStateOf(0) }
    LaunchedEffect(userId, attempt) {
        failed = false
        val cached = ProfileCache.peek(userId)
        if (attempt == 0 && ProfileCache.fresh(cached)) { profile = cached!!.profile; extra = cached.extra }
        else {
            // ui-4: profile + raw card (badge icons / colours, cosmetics) in one request.
            val e = ProfileCache.fetch(userId)
            if (e == null) { if (profile == null) failed = true; return@LaunchedEffect }
            profile = e.profile
            e.extra?.let { extra = it }
        }
        profile?.bannerId?.let { id ->
            banner = withContext(Dispatchers.Default) {
                Core.engine.profileImage(id)?.let { b ->
                    AnimatedMedia.offer("pbanner:$id", b)
                    (chat.cipherline.nativeapp.core.ImageGuard.decodeBanner(b) ?: AnimatedMedia.firstFrame(b, 1024))?.asImageBitmap()
                }
            }
        }
    }
    // A new picture, name or status for this person re-reads the card (at most every 8 s).
    LaunchedEffect(userId) {
        var last = 0L
        Core.events.collect { e ->
            if ((e is EngineEventFfi.FriendsChanged || e is EngineEventFfi.ConversationsChanged) && profile != null && System.currentTimeMillis() - last > 8_000) {
                last = System.currentTimeMillis(); kotlinx.coroutines.delay(1_500); attempt++
            }
        }
    }
    val p = profile
    val look = remember(extra) { CosmeticLook.of(extra) }
    val shape = RoundedCornerShape(16.dp)
    // profile-polish #5: desktop themeCardStyle — the tinted gradient fills the card, the pair's true
    // colours draw its 2 dp frame; text contrast is held by the core's tint cap.
    val themeLook = rememberProfileLook(p?.themePrimary, p?.themeAccent)
    ProvideProfileLook(themeLook) {
    Column(modifier.fillMaxWidth().clip(shape)
        .background(themeLook?.let { profileGradient(it.from, it.to) } ?: androidx.compose.ui.graphics.SolidColor(Cl.Colors.surface), shape)
        .border(if (themeLook != null) 2.dp else 1.dp, themeLook?.let { profileGradient(it.primary, it.accent) } ?: androidx.compose.ui.graphics.SolidColor(Cl.Colors.border), shape)
        // Owner 2026-11-20: the whole card opens the profile, not just the picture.
        .clickable(onClickLabel = "Open profile") { ProfileNav.open(userId) }) {
        // Banner: their picture, else their theme, else the deep surface.
        val primary = parseCardHex(p?.themePrimary); val accent = parseCardHex(p?.themeAccent)
        Box(Modifier.fillMaxWidth().height(84.dp).background(
            if (primary != null && accent != null) profileGradient(primary, accent) else profileGradient(Cl.Colors.raise, Cl.Colors.deep),
        )) {
            banner?.let { ClAnimatedPicture(p?.bannerId?.let { id -> "pbanner:$id" }, it, Modifier.matchParentSize(), filterQuality = androidx.compose.ui.graphics.FilterQuality.High) }
            ProfileEffectLayer(look.effect, look.effectOpts, look.tint, Modifier.matchParentSize(), keepsake = rememberKeepsakeImage(look.effect, look.effectOpts, p?.avatarId))
        }
        // The identity block overlaps the banner by 34 dp (laid out, so no gap is left under it).
        Column(Modifier.padding(horizontal = 14.dp).layout { m, c ->
            val pl = m.measure(c); val up = 34.dp.roundToPx()
            layout(pl.width, (pl.height - up).coerceAtLeast(0)) { pl.place(0, -up) }
        }, verticalArrangement = Arrangement.spacedBy(6.dp)) {
            // ui-4: no circular clip on the ring box (it cut the status dot off at the corner); the tap target stays round.
            val ringColor = themeLook?.ring ?: Cl.Colors.surface
            Box(Modifier.size(76.dp).background(ringColor, CircleShape).padding(3.dp)) {
                DecoratedAvatar(userId, p?.username ?: fallbackName, 70.dp, look, status = p?.status?.let(::cardPresence), ring = ringColor, onMobile = p?.onMobile == true)
                Box(Modifier.size(70.dp).clip(CircleShape).clickable { ProfileNav.open(userId) }.semantics { contentDescription = "Open ${p?.username ?: fallbackName}'s profile" })
            }
            when {
                failed -> Row(verticalAlignment = Alignment.CenterVertically) {
                    ClText("Couldn’t load the profile. ", Cl.Roles.caption, ClTone.Secondary)
                    ClButton("Try again", { attempt++ }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
                }
                p == null -> {
                    ClText(fallbackName, Cl.Roles.title, maxLines = 1)
                    ClText("Loading profile…", Cl.Roles.caption, ClTone.Tertiary)
                }
                else -> DmCardBody(p, extra, ringColor)
            }
        }
        Spacer(Modifier.height(10.dp))
    }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DmCardBody(p: UserProfileFfi, x: org.json.JSONObject?, backing: Color) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.clickable { ProfileNav.open(p.userId) }) {
        ClText(p.username, Cl.Roles.title, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
        p.discriminator?.let { ClText("#" + it.toString().padStart(4, '0'), Cl.Roles.monoStrong, ClTone.Tertiary) }
    }
    // Desktop ProfilePresence: shaped dot + bold coloured label, or "Last seen …" when offline.
    if (p.status.isNotEmpty()) chat.cipherline.nativeapp.design.ClPresenceLine(cardPresence(p.status), p.onMobile,
        if (p.status in setOf("online", "away", "dnd")) null else p.lastSeenAt?.let { cardLastSeen(it) }, backing)
    val rich = remember(x) { readBadges(x?.optJSONArray("badges")) }
    val lvl = p.level?.takeIf { it > 0u }
    val plain = if (rich.isEmpty()) p.badges else emptyList()
    // profile-polish #3: one pill for every badge (same height as the admin badges beside it).
    // ui-3 #1: small badge icons only; a tap says what each one is.
    BadgeMedallionRow(lvl?.toInt(), p.isPro, p.proSince, plain, rich, Modifier.offset(x = (-8).dp), size = 22.dp, hit = 36.dp)
    if (p.customStatusText != null || p.customStatusEmoji != null) {
        Row(Modifier.fillMaxWidth().background(profileRaise(), RoundedCornerShape(12.dp)).padding(10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            p.customStatusEmoji?.takeIf { !it.startsWith("cl:") }?.let { ClText(it, Cl.Roles.body) }
            p.customStatusText?.let { ClText(it, Cl.Roles.body, maxLines = 2) }
        }
    }
    FriendActivity.observe(p.userId)?.let { a ->
        Row(Modifier.fillMaxWidth().background(profileRaise(), RoundedCornerShape(12.dp)).padding(10.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            LucideIcon(if (a.kind == "watching") "tv" else "music", 17.dp, Cl.Colors.ok)
            Column { ClText(a.line, Cl.Roles.body, maxLines = 1); ClText(a.detail, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1) }
        }
    }
    p.bio?.takeIf { it.isNotBlank() }?.let { bio ->
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText("About me", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            ClText(bio, Cl.Roles.body, maxLines = 6)
        }
    }
    p.timeZone?.let { tz ->
        runCatching { java.time.ZonedDateTime.now(java.time.ZoneId.of(tz)) }.getOrNull()?.let {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClIcon(ClIcons.Clock, 14.dp, Cl.Colors.muted)
                ClText("${chat.cipherline.nativeapp.design.A11y.clockText(it)} local time", Cl.Roles.caption, ClTone.Secondary)
            }
        }
    }
}
