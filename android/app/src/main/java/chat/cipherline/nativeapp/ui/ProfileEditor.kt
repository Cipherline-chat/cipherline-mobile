package chat.cipherline.nativeapp.ui

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import chat.cipherline.nativeapp.design.rn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClSelect
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdOption
import chat.cipherline.nativeapp.design.SdRow
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import uniffi.cl_ffi.ProfileFfi
import java.time.ZoneId

// Desktop `settings/panes/ProfilePane.tsx`: Basics (banner + avatar changed in place, status,
// username + tag, About me, local time), Style (theme), Showcase (interests) and Privacy
// ("Who can see this"). Pictures are cropped, encrypted on this device and saved as soon as you
// confirm them; the server only ever holds ciphertext.

private val TABS = listOf("Basics", "Style", "Showcase", "Privacy")
private const val IMAGE_MAX = 10 * 1024 * 1024
private val OK_MIME = setOf("image/jpeg", "image/png", "image/webp", "image/gif")

@Composable
internal fun ProfileEditor() {
    var tab by remember { mutableStateOf(0) }
    var me by remember { mutableStateOf<JSONObject?>(null) }
    var loadError by remember { mutableStateOf(false) }
    // Owner 2026-11-29 ("couldn't open my profile on a new account, it had a try again button"): a PATIENT read (cl_sync::own_me) — network
    // blips, 5xx, a short rate limit and a session still being set up are retried with back-off in the core, so "Loading…" stays up through them
    // and "Couldn’t load your profile." + Try again only shows when retrying cannot help.
    suspend fun reload() { loadError = false; runCatching { JSONObject(Core.engine.authMeJson()) }.onSuccess { me = it; loadError = false }.onFailure { loadError = true } }
    LaunchedEffect(Unit) { reload() }
    val scope = rememberCoroutineScope()
    // profile-polish B6/B7: the four tabs fit the width (no sideways scroll at normal size) and the pages
    // swipe, synced with the row. Drags a page's own controls consume (colour square, sliders) stay theirs.
    val pager = androidx.compose.foundation.pager.rememberPagerState { TABS.size }
    val reduce = chat.cipherline.nativeapp.design.LocalReduceMotion.current
    LaunchedEffect(pager) { androidx.compose.runtime.snapshotFlow { pager.currentPage }.collect { tab = it } }
    EditorTabRow(TABS, tab) { i -> tab = i; scope.launch { if (reduce) pager.scrollToPage(i) else pager.animateScrollToPage(i) } }
    val m = me
    if (m == null) { ClText(if (loadError) "Couldn’t load your profile." else "Loading…", Cl.Roles.caption, ClTone.Tertiary); if (loadError) ClButton("Try again", { scope.launch { reload() } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm); return }
    ProfileTabPager(pager, Modifier.fillMaxWidth(), beyond = 0) { i ->
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            when (i) {
                0 -> BasicsTab(m) { reload() }
                // B3 root cause: the editor is a settings pane pushed over Home, and the "page is covered" flag it
                // inherits belongs to Home — so every decoration / effect on the Style page sat frozen. This page IS
                // the top page: its art may move (each loop is still bounded, paused off screen and under Reduce Motion).
                1 -> androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalPageVisible provides remember { mutableStateOf(true) }) { StyleTab(m) { reload() } }
                2 -> ShowcaseTab(m) { reload() }
                else -> PrivacyTab(m) { reload() }
            }
        }
    }
}

/**
 * The editor's tab row (B6): equal cells across the full width when every label fits at the current
 * font size; only when one genuinely can't (very large text) does it scroll, with a fade at the edge
 * that shows there is more.
 */
@Composable
private fun EditorTabRow(tabs: List<String>, selected: Int, onTab: (Int) -> Unit) {
    val measurer = androidx.compose.ui.text.rememberTextMeasurer()
    val style = Cl.Roles.label.rn()
    androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(14.dp)).padding(4.dp)) {
        val density = androidx.compose.ui.platform.LocalDensity.current
        val widths = remember(tabs, style, density) { tabs.map { with(density) { measurer.measure(it, style).size.width.toDp() } } }
        val need = widths.max() + 16.dp
        // Fits when every label plus a little padding fits; cells then share the width in proportion to their labels.
        val fits = widths.fold(0.dp) { a, w -> a + w } + 12.dp * tabs.size + 2.dp * (tabs.size - 1) <= maxWidth
        val scroll = rememberScrollState()
        Row(Modifier.fillMaxWidth().let { if (fits) it else it.horizontalScroll(scroll) }, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
            tabs.forEachIndexed { i, t ->
                Box(
                    (if (fits) Modifier.weight(widths[i].value + 12f) else Modifier.widthIn(min = need)).heightIn(min = 44.dp).clip(RoundedCornerShape(11.dp))
                        .background(if (i == selected) Cl.Colors.lume.copy(alpha = 0.14f) else Color.Transparent)
                        .clickable { onTab(i) }.semantics { this.selected = i == selected; contentDescription = "$t tab" },
                    contentAlignment = Alignment.Center,
                ) { ClText(t, Cl.Roles.label, if (i == selected) ClTone.Accent else ClTone.Tertiary, maxLines = 1, modifier = Modifier.padding(horizontal = if (fits) 2.dp else 8.dp)) }
            }
        }
        if (!fits && scroll.canScrollForward) Box(Modifier.align(Alignment.CenterEnd).width(24.dp).heightIn(min = 44.dp)
            .background(Brush.horizontalGradient(listOf(Color.Transparent, Cl.Colors.deep))))
    }
}

// ── Basics ──────────────────────────────────────────────────────────────────────────────────

@Composable
private fun BasicsTab(me: JSONObject, reload: suspend () -> Unit) {
    // The editor is the top page; the cover flag it inherits can belong to a page below it, which would freeze an animated banner / avatar here.
    androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalPageVisible provides remember { androidx.compose.runtime.mutableStateOf(true) }) { BasicsTabBody(me, reload) }
}

@Composable
private fun BasicsTabBody(me: JSONObject, reload: suspend () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val myId = Core.me ?: ""
    var profile by remember { mutableStateOf<ProfileFfi?>(null) }
    var username by remember { mutableStateOf("") }
    var bio by remember { mutableStateOf("") }
    var zone by remember { mutableStateOf(me.optString("time_zone").takeIf { it.isNotBlank() && it != "null" }) }
    var saving by remember { mutableStateOf(false) }
    var note by remember { mutableStateOf<String?>(null) }
    var nameError by remember { mutableStateOf<String?>(null) }
    var banner by remember { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    var busy by remember { mutableStateOf<String?>(null) }
    var imageNote by remember { mutableStateOf<Pair<Boolean, String>?>(null) }
    var crop by remember { mutableStateOf<Pair<Boolean, Uri>?>(null) }
    var confirmRemove by remember { mutableStateOf<Boolean?>(null) }
    // profile-polish A2: tapping the banner / picture opens Upload new… / Remove (no separate Remove buttons).
    var mediaMenu by remember { mutableStateOf<Boolean?>(null) }   // true = banner, false = avatar
    val bannerId = me.optString("banner_url").takeIf { it.isNotBlank() && it != "null" }
    val avatarId = me.optString("avatar_url").takeIf { it.isNotBlank() && it != "null" }
    var basicsFailed by remember { mutableStateOf(false) }
    var basicsTry by remember { mutableStateOf(0) }
    // Patient in the core too (cl_sync::own_me via my_profile).
    LaunchedEffect(basicsTry) { basicsFailed = false; runCatching { Core.engine.myProfile() }.onSuccess { profile = it; username = it.username; bio = it.bio ?: "" }.onFailure { basicsFailed = true } }
    LaunchedEffect(bannerId) {
        banner = bannerId?.let { id -> withContext(Dispatchers.Default) { Core.engine.profileImage(id)?.let { b ->
            chat.cipherline.nativeapp.design.AnimatedMedia.offer("pbanner:$id", b)
            (chat.cipherline.nativeapp.core.ImageGuard.decodeBanner(b) ?: chat.cipherline.nativeapp.design.AnimatedMedia.firstFrame(b, 1024))?.asImageBitmap() } } }
    }

    fun upload(isBanner: Boolean, bytes: ByteArray) {
        scope.launch {
            busy = if (isBanner) "banner" else "avatar"; imageNote = null
            runCatching { Core.engine.setProfileImage(isBanner, bytes) }
                .onSuccess { att ->
                    imageNote = false to (if (isBanner) "Banner updated." else "Avatar updated."); reload(); chat.cipherline.nativeapp.core.Avatars.invalidate()
                    // SOC-004: the public copy that the invite link shows (desktop `publishPublicAvatarInBackground`), fail-soft.
                    if (!isBanner) scope.launch { PublicAvatar.publish(att, bytes) }
                }
                .onFailure { imageNote = true to it.say(if (isBanner) "Your banner could not be uploaded. Try again." else "Your avatar could not be uploaded. Try again.") }
            busy = null
        }
    }
    /** A picked file: validate like desktop's `validateImageUpload`, then crop (a GIF / animated WebP is cropped frame by frame and stays animated). */
    fun picked(isBanner: Boolean, uri: Uri) {
        scope.launch {
            val kind = if (isBanner) "banner" else "avatar"
            val mime = context.contentResolver.getType(uri) ?: ""
            val size = withContext(Dispatchers.IO) { runCatching { context.contentResolver.openAssetFileDescriptor(uri, "r")?.use { it.length } }.getOrNull() ?: -1L }
            when {
                mime !in OK_MIME -> imageNote = true to "Unsupported file type “${mime.ifEmpty { "unknown" }}”. Use JPG, PNG, WEBP, or GIF."
                size > IMAGE_MAX -> imageNote = true to "File is ${"%.1f".format(size / 1048576.0)} MB. Maximum is 10 MB."
                else -> { imageNote = null; crop = isBanner to uri }
            }
            if (imageNote?.first == true) imageNote = true to imageNote!!.second.replace("Invalid", "Invalid $kind")
        }
    }
    val pickAvatar = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { it?.let { u -> picked(false, u) } }
    val pickBanner = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { it?.let { u -> picked(true, u) } }
    val image = PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)

    val p = profile
    if (p == null) {
        ClText(if (basicsFailed) "Couldn’t load your profile." else "Loading…", Cl.Roles.caption, ClTone.Tertiary)
        if (basicsFailed) ClButton("Try again", { basicsTry++ }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
        return
    }
    val zoneSaved = me.optString("time_zone").takeIf { it.isNotBlank() && it != "null" }
    ProfileDirty.dirty = username.trim() != p.username || bio != (p.bio ?: "") || zone != zoneSaved
    androidx.compose.runtime.DisposableEffect(Unit) { onDispose { ProfileDirty.dirty = false } }

    SdCard("Basics") {
        // Banner + avatar, changed in place.
        // A4: room between the card's "Basics" title and the banner (they touched).
        Box(Modifier.fillMaxWidth().padding(top = 10.dp, bottom = 40.dp)) {
            Box(
                Modifier.fillMaxWidth().aspectRatio(BANNER_W.toFloat() / BANNER_H).clip(RoundedCornerShape(14.dp))
                    .background(Brush.linearGradient(listOf(Cl.Colors.raise, Cl.Colors.surface))).clickable(enabled = busy == null) { if (bannerId != null) mediaMenu = true else pickBanner.launch(image) }
                    .semantics { contentDescription = if (bannerId != null) "Banner. Change or remove" else "Add a banner" },
            ) {
                banner?.let { chat.cipherline.nativeapp.design.ClAnimatedPicture(bannerId?.let { id -> "pbanner:$id" }, it, Modifier.fillMaxSize(), priority = true, filterQuality = androidx.compose.ui.graphics.FilterQuality.High) }
                if (busy == "banner") ClText("Uploading…", Cl.Roles.label, ClTone.Secondary, modifier = Modifier.align(Alignment.Center))
                else if (bannerId == null) Row(Modifier.align(Alignment.Center), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) { ClIcon(ClIcons.Image, 16.dp, Cl.Colors.faint); ClText("Add a banner", Cl.Roles.label, ClTone.Tertiary) }
                Box(Modifier.align(Alignment.TopEnd).padding(8.dp).size(36.dp).background(Color.Black.copy(alpha = 0.45f), CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Camera, 16.dp, Color.White) }
                MediaMenu(mediaMenu == true, bannerId != null, "banner", { mediaMenu = null }, { pickBanner.launch(image) }, { confirmRemove = true })
            }
            // profile-polish #8: the camera badge sits on the ring, outside the circle's clip (it was cut off).
            AvatarPickerFrame(80.dp, if (avatarId != null) "Profile picture. Change or remove" else "Add a profile picture", { if (avatarId != null) mediaMenu = false else pickAvatar.launch(image) }, Modifier.align(Alignment.BottomStart).offset(x = 12.dp, y = 36.dp), ring = 4.dp, enabled = busy == null) {
                androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalAvatarAnimates provides true) { ClAvatar(myId, p.username, 72.dp) }
                if (busy == "avatar") Box(Modifier.matchParentSize().background(Color.Black.copy(alpha = 0.5f)), contentAlignment = Alignment.Center) { ClText("…", Cl.Roles.label, ClTone.Secondary) }
                MediaMenu(mediaMenu == false, avatarId != null, "picture", { mediaMenu = null }, { pickAvatar.launch(image) }, { confirmRemove = false })
            }
        }
        imageNote?.let { (bad, t) -> ClText(t, Cl.Roles.bodySm, if (bad) ClTone.Careful else ClTone.Ok, modifier = Modifier.padding(top = 6.dp)) }
        Column(Modifier.padding(vertical = 8.dp)) {
            ClText(p.username, Cl.Roles.title)
            // UT-N: "where do I find my tag to give my friend?" The full tag, copyable, with why.
            p.tag?.let { tag ->
                val clip = androidx.compose.ui.platform.LocalClipboardManager.current
                var copied by remember { mutableStateOf(false) }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClText(tag, Cl.Roles.mono, ClTone.Secondary)
                    ClButton(if (copied) "Copied" else "Copy tag", { clip.setText(androidx.compose.ui.text.AnnotatedString(tag)); copied = true },
                        size = ClButtonSize.Sm, variant = ClButtonVariant.Link, icon = if (copied) ClIcons.Check else ClIcons.Copy)
                }
            }
        }
        // Desktop `usernameFieldState` (SOC-005): format 3-32 letters / digits / underscore, and the 24 h change cooldown, shown BEFORE
        // saving; the server's profanity filter / 409 clash / 429 messages show next to the field instead of a generic failure.
        val nowMs = System.currentTimeMillis()
        val cooldownMs = if (me.optBoolean("username_pending", false)) 0L else runCatching { java.time.Instant.parse(me.optString("next_username_change_at")).toEpochMilli() - nowMs }.getOrDefault(0L).coerceAtLeast(0L)
        val nameLocked = cooldownMs > 0
        val nameIssue = when {
            nameLocked -> "You can change your username again in ${cooldownLabel(cooldownMs)}."
            username.trim().let { it.isNotEmpty() && it != p.username && !Regex("^[A-Za-z0-9_]{3,32}$").matches(it) } -> "3–32 characters: letters, digits, underscore."
            else -> null
        }
        // profile-polish A3: the #number sits right beside the username (desktop: one combined field).
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
            ClInput(if (nameLocked) p.username else username, { username = it; note = null; nameError = null }, Modifier.weight(1f), placeholder = "Username", label = "Username", enabled = !nameLocked,
                error = nameError ?: nameIssue.takeIf { !nameLocked }, helper = nameIssue.takeIf { nameLocked })
            TagField(p.tag?.substringAfterLast('#', "")?.toIntOrNull(), pendingRename = username.trim() != p.username) { scope.launch { profile = Core.engine.myProfile(); reload() } }
        }
        // Desktop `ProfilePane`: 160 characters (the API's `@MaxLength(160)`), a live count, a placeholder from an owned pool.
        val bioHint = remember { BIO_PLACEHOLDERS.random() }
        // A4: the counter under About me gets room before the next row (it touched "Show my local time").
        Box(Modifier.padding(top = 10.dp, bottom = 12.dp)) { ClInput(bio, { bio = it.take(BIO_MAX); note = null }, label = "About me", placeholder = bioHint, helper = "${bio.length} / $BIO_MAX") }
        SdRow("Show my local time", info = "People see the time where you are, never your time zone’s name.", icon = ClIcons.Clock, control = {
            ClToggle(zone != null, { on -> zone = if (on) ZoneId.systemDefault().id else null; note = null })
        })
        // profile-polish #9: a searchable zone list on its own page (the typed field sat under the keyboard).
        var pickingZone by remember { mutableStateOf(false) }
        zone?.let { z -> Box(Modifier.padding(top = 4.dp)) { TimeZoneRow(z) { pickingZone = true } } }
        chat.cipherline.nativeapp.design.PushPage(pickingZone, onBack = { pickingZone = false }) {
            TimeZonePickerScreen(zone, onPick = { zone = it; note = null; pickingZone = false }, onBack = { pickingZone = false })
        }
        note?.let { ClText(it, Cl.Roles.bodySm, if (it.startsWith("Saved")) ClTone.Ok else ClTone.Careful, modifier = Modifier.padding(top = 8.dp)) }
        Box(Modifier.padding(top = 12.dp)) {
            ClButton("Save changes", {
                scope.launch {
                    saving = true
                    val z = zone?.trim()
                    if (z != null && runCatching { ZoneId.of(z) }.isFailure) { note = "Pick a zone from the list, like Europe/Paris."; saving = false; return@launch }
                    runCatching {
                        Core.engine.updateProfile(username.trim().takeIf { it != p.username }, bio.takeIf { it != (p.bio ?: "") })
                        apiObj("PATCH", "/auth/profile", JSONObject().put("time_zone", z ?: ""))
                    }.onSuccess { note = "Saved."; nameError = null; profile = Core.engine.myProfile(); reload() }.onFailure { e ->
                        val m = e.say("Couldn’t save.")
                        // A rejection about the username (filter, clash, cooldown) belongs next to that field.
                        if (m.contains("username", true) || m.contains("taken", true) || m.contains("allowed", true)) nameError = m else note = m
                    }
                    saving = false
                }
            }, enabled = username.isNotBlank() && !saving && (nameIssue == null || nameLocked), loading = saving)
        }
    }
    // profile-polish A1: your status is set from the top of Settings (SettingsYouBlock), not here.

    crop?.let { (isBanner, uri) ->
        ImageCropDialog(uri, circle = !isBanner, outW = if (isBanner) BANNER_W else AVATAR_W, outH = if (isBanner) BANNER_H else AVATAR_H, title = if (isBanner) "Position your banner" else "Position your avatar",
            onDone = { bytes -> crop = null; upload(isBanner, bytes) }, onCancel = { crop = null }, allowAnimated = true)
    }
    confirmRemove?.let { isBanner ->
        ConfirmDialog(if (isBanner) "Remove your banner?" else "Remove your avatar?", if (isBanner) "Your profile goes back to its theme colours." else "People will see your initials instead.", "Remove", onConfirm = {
            confirmRemove = null
            scope.launch {
                busy = if (isBanner) "banner" else "avatar"
                runCatching { Core.engine.removeProfileImage(isBanner) }.onSuccess { imageNote = false to (if (isBanner) "Banner removed." else "Avatar removed."); reload(); chat.cipherline.nativeapp.core.Avatars.invalidate() }.onFailure { imageNote = true to it.say("Couldn’t remove it.") }
                busy = null
            }
        }, onDismiss = { confirmRemove = null })
    }
}

/** Desktop `formatCooldownRemaining`: `5 h`, `45 min`, rounded UP so the hint never promises a change earlier than the server accepts it. */
internal fun cooldownLabel(ms: Long): String { val min = maxOf(1L, Math.ceil(ms / 60_000.0).toLong()); return if (min < 60) "$min min" else "${Math.ceil(ms / 3_600_000.0).toLong()} h" }

/** Desktop `useUnsavedChangesGuard`: Basics keeps an explicit Save, so leaving the pane with edits asks first (SOC-008). */
object ProfileDirty { var dirty by mutableStateOf(false) }

internal const val BIO_MAX = 160
internal val BIO_PLACEHOLDERS = listOf("Tell us a little about yourself…", "160 characters of plausible deniability.", "Keep it cryptic.", "The bio is optional. The mystery is free.")

internal fun statusTitle(s: String) = when (s) { "away" -> "Idle"; "dnd" -> "Do Not Disturb"; "offline" -> "Offline (appearing offline)"; else -> "Online" }

// ── Style ───────────────────────────────────────────────────────────────────────────────────

/** Desktop `THEME_PRESETS` (utils/profileTheme.ts). */
internal val THEMES = listOf(
    Triple("lume", "Lume", "#25e0c8" to "#0e8f7c"), Triple("glow", "Glow", "#ffc94d" to "#ff6b5e"), Triple("flash", "Flash", "#ff6b5e" to "#b23a30"),
    Triple("deep-sea", "Deep sea", "#5e8ee0" to "#25e0c8"), Triple("tide", "Tide", "#4ade80" to "#25e0c8"), Triple("abyss", "Abyss", "#243056" to "#0b0f1e"),
    Triple("coral", "Coral", "#ff8fb1" to "#ff6b5e"), Triple("sunken", "Sunken", "#ffc94d" to "#0e8f7c"),
)

internal fun Modifier.width72() = this.then(Modifier.size(width = 72.dp, height = 84.dp))

// ── Showcase ────────────────────────────────────────────────────────────────────────────────

internal const val INTERESTS_MAX = 8
internal val INTEREST_GROUPS = listOf(
    "Games" to listOf("fps" to "Shooters", "rpg" to "RPGs", "mmo" to "MMOs", "strategy" to "Strategy", "moba" to "MOBAs", "survival" to "Survival", "sandbox" to "Sandbox", "roguelike" to "Roguelikes", "racing" to "Racing", "fighting-games" to "Fighting games", "puzzle-games" to "Puzzle games", "indie-games" to "Indie games", "horror-games" to "Horror games", "simulation" to "Simulation", "sports-games" to "Sports games", "retro-gaming" to "Retro gaming", "tabletop-rpg" to "Tabletop RPGs"),
    "Music" to listOf("indie-music" to "Indie", "hip-hop" to "Hip-hop", "electronic" to "Electronic", "rock" to "Rock", "metal" to "Metal", "jazz" to "Jazz", "classical" to "Classical", "lofi" to "Lo-fi", "pop" to "Pop", "k-pop" to "K-pop", "synthwave" to "Synthwave", "live-music" to "Live music", "guitar" to "Guitar", "making-music" to "Making music"),
    "Hobbies" to listOf("anime" to "Anime", "movies" to "Movies", "reading" to "Reading", "writing" to "Writing", "drawing" to "Drawing", "photography" to "Photography", "cooking" to "Cooking", "baking" to "Baking", "hiking" to "Hiking", "travel" to "Travel", "fitness" to "Fitness", "running" to "Running", "cycling" to "Cycling", "board-games" to "Board games", "chess" to "Chess", "coffee" to "Coffee", "pets" to "Pets", "cars" to "Cars", "skateboarding" to "Skateboarding"),
    "Tech" to listOf("programming" to "Programming", "open-source" to "Open source", "linux" to "Linux", "privacy" to "Privacy", "pc-building" to "PC building", "hardware" to "Hardware", "3d-printing" to "3D printing", "ai" to "AI", "cybersecurity" to "Cybersecurity", "game-dev" to "Game dev", "robotics" to "Robotics", "space" to "Space"),
)

// ── Privacy ─────────────────────────────────────────────────────────────────────────────────

private val VIS_FIELDS = listOf("bio" to "About me", "banner" to "Banner", "local_time" to "Local time", "widgets" to "Games and interests", "links" to "Links")
private val PRESETS = listOf(
    Triple("public", "Public", "Everyone sees your whole profile."),
    Triple("friends_more", "Friends see more", "Local time, favorite games and links are for friends only."),
    Triple("private", "Private", "Bio, banner, local time, favorite games and links are for friends only."),
)
private fun presetFields(p: String): Map<String, String> = when (p) {
    "friends_more" -> mapOf("bio" to "everyone", "banner" to "everyone", "local_time" to "friends", "widgets" to "friends", "links" to "friends")
    "private" -> VIS_FIELDS.associate { it.first to "friends" }
    else -> VIS_FIELDS.associate { it.first to "everyone" }
}
/** Desktop `resolveVisibility`: a preset plus per-field overrides; garbage can narrow, never widen. */
internal fun resolveVisibility(v: JSONObject?): Map<String, String> {
    val preset = v?.optString("preset")?.takeIf { it in setOf("public", "friends_more", "private") } ?: "public"
    val out = presetFields(preset).toMutableMap()
    val fields = v?.optJSONObject("fields")
    VIS_FIELDS.forEach { (f, _) -> if (fields?.has(f) == true) out[f] = fields.optString(f).let { if (it == "everyone" || it == "friends") it else "friends" } }
    return out
}

@Composable
private fun PrivacyTab(me: JSONObject, reload: suspend () -> Unit) {
    val scope = rememberCoroutineScope()
    var saved by remember(me) { mutableStateOf(me.optJSONObject("profile_visibility")) }
    var busy by remember { mutableStateOf(false) }
    var err by remember { mutableStateOf<String?>(null) }
    val resolved = resolveVisibility(saved)
    val current = listOf("public", "friends_more", "private").firstOrNull { presetFields(it) == resolved } ?: "custom"
    fun save(patch: JSONObject) {
        scope.launch {
            busy = true; err = null
            runCatching { apiObj("PATCH", "/auth/profile", JSONObject().put("profile_visibility", patch)) }.onSuccess { reload() }.onFailure { err = "Could not update who can see your profile. Please try again." }
            busy = false
        }
    }
    SdCard("Who can see this", info = "Your username, #tag, avatar, badges, theme, decoration, effect and pinned eggs are always public.") {
        val opts = PRESETS.map { SdOption(it.first, it.second) } + if (current == "custom") listOf(SdOption("custom", "Custom")) else emptyList()
        SdRow("Profile visibility", info = if (current == "custom") "Custom: you set individual fields below. Pick a preset to reset them." else PRESETS.first { it.first == current }.third, first = true, stacked = true, control = {
            ClSelect(current, { v -> if (v != "custom") save(JSONObject().put("preset", v)) }, opts, "Profile visibility", Modifier.fillMaxWidth(), enabled = !busy)
        })
        err?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(top = 6.dp)) }
    }
    SdCard("Friends only, per field") {
        VIS_FIELDS.forEachIndexed { i, (f, label) ->
            SdRow(label, value = if (resolved[f] == "friends") "Friends" else "Everyone", first = i == 0, control = {
                ClToggle(resolved[f] == "friends", { on -> save(JSONObject().put("fields", JSONObject().put(f, if (on) "friends" else "everyone"))) }, enabled = !busy)
            })
        }
    }
}

internal fun interestLabel(id: String): String = INTEREST_GROUPS.flatMap { it.second }.firstOrNull { it.first == id }?.second ?: id

/** profile-polish A2: the menu a tap on the banner / picture opens — exactly Upload new… and (when one is set) Remove. */
@Composable
private fun MediaMenu(open: Boolean, has: Boolean, what: String, onDismiss: () -> Unit, onUpload: () -> Unit, onRemove: () -> Unit) {
    ProfileOverflowMenu(open, onDismiss, buildList {
        add(ProfileMenuItem(if (has) "Upload new…" else "Upload…", ClIcons.Upload) { onUpload() })
        if (has) add(ProfileMenuItem("Remove $what", ClIcons.Trash, danger = true, divider = true) { onRemove() })
    })
}

/**
 * profile-polish A3 — your #number (desktop: the "#0000" segment of the username field). Pro members
 * change it (`POST /auth/discriminator`, 1..9999, unique per username, 10 an hour); free and trial
 * see it locked, and a tap opens the Pro explainer — never a dead control. The rules shown here are
 * a mirror (`cl_sync::tag_field`); the server enforces all of them. A server without the endpoint
 * (404) says so once and the field stays read-only.
 */
@Composable
private fun TagField(current: Int?, pendingRename: Boolean, onSaved: () -> Unit) {
    val scope = rememberCoroutineScope()
    val st = Billing.statusJson?.let { runCatching { JSONObject(it) }.getOrNull() }
    LaunchedEffect(Unit) { if (Billing.statusJson == null) Billing.refresh() }
    val can = uniffi.cl_ffi.tagCanChange(st?.optString("effective_status")?.takeIf { it.isNotBlank() }, st?.optString("subscription_status")?.takeIf { it.isNotBlank() })
    val trial = st?.optString("subscription_status") == "trial"
    var draft by remember(current) { mutableStateOf(current?.toString()?.padStart(4, '0') ?: "") }
    var error by remember { mutableStateOf<String?>(null) }
    var saved by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var missing by remember { mutableStateOf(false) }
    val state = uniffi.cl_ffi.tagFieldState(draft, current?.toUInt(), can && !missing, trial)
    val locked = state.kind == "locked" || missing
    fun save() {
        if (state.kind != "ok" || saving || pendingRename) return
        saving = true; error = null
        scope.launch {
            runCatching { apiObj("POST", "/auth/discriminator", JSONObject().put("discriminator", state.value.toString().padStart(4, '0'))) }
                .onSuccess { saved = true; onSaved() }
                .onFailure { e ->
                    val m = e.message ?: ""
                    // The core passes the server's words but not its status: recognise each refusal by them.
                    val code: UShort = (Regex("HTTP (\\d{3})").find(m)?.groupValues?.get(1)?.toIntOrNull() ?: when {
                        m.contains("Cannot POST", true) || m.contains("Not Found", true) -> 404
                        m.contains("Pro feature", true) || m.contains("paid Pro", true) -> 403
                        m.contains("is taken", true) -> 409
                        m.contains("Too Many", true) || m.contains("throttl", true) -> 429
                        m.contains("0000", true) || m.contains("digits", true) -> 400
                        else -> 0
                    }).toUShort()
                    if (code == 404.toUShort()) missing = true
                    error = uniffi.cl_ffi.tagSaveError(code, m.removePrefix("Failed: ").substringBefore(" (HTTP").takeIf { it.isNotBlank() })
                }
            saving = false
        }
    }
    Column(Modifier.width(108.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Box {
            ClInput(draft, { draft = uniffi.cl_ffi.tagCleanDraft(it); error = null; saved = false }, label = "#number", placeholder = "0000",
                enabled = !locked && !pendingRename, keyboard = androidx.compose.ui.text.input.KeyboardType.Number,
                imeAction = androidx.compose.ui.text.input.ImeAction.Done, onImeAction = ::save)
            // Locked: the whole field is a button that explains (Pro explainer; a missing endpoint says so).
            if (locked) Box(Modifier.matchParentSize().clip(RoundedCornerShape(10.dp)).semantics { contentDescription = "#number locked. ${state.message}" }
                .clickable { if (missing) error = uniffi.cl_ffi.tagSaveError(404u, null) else Billing.promptUpgrade("tag") }, contentAlignment = Alignment.BottomEnd) {
                ClIcon(ClIcons.Lock, 14.dp, Cl.Colors.faint, modifier = Modifier.padding(end = 12.dp, bottom = 15.dp))
            }
        }
        when {
            locked -> ClText(if (missing) "Coming soon" else "Pro", Cl.Roles.fieldNote, ClTone.Tertiary)
            pendingRename -> ClText("Save the new name first", Cl.Roles.fieldNote, ClTone.Tertiary)
            state.kind == "invalid" -> ClText(state.message, Cl.Roles.fieldNote, ClTone.Careful)
            state.kind == "ok" -> ClButton(if (saving) "Saving…" else "Use #${draft.padStart(4, '0')}", ::save, size = ClButtonSize.Sm, loading = saving)
            saved -> ClText("Saved", Cl.Roles.fieldNote, ClTone.Ok)
        }
        error?.let { ClText(it, Cl.Roles.fieldNote, ClTone.Careful) }
    }
}
