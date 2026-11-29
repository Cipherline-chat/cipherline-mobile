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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClHere
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClSelect
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdOption
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

// Desktop ProfilePane's Style and Showcase tabs: theme, avatar decoration + profile effect pickers
// (with each item's own options), a live preview "as Everyone / as a friend", showcase blocks and
// featured achievements, links, favourite games, Steam and interests. Every change saves as it is
// made through PATCH /auth/profile; the server enforces the unlock rules.

private fun hueColor(h: Int): Color = android.graphics.Color.HSVToColor(floatArrayOf(h.toFloat(), 0.55f, 0.95f)).let { Color(it) }

@Composable
private fun Segmented(options: List<String>, selected: Int, onPick: (Int) -> Unit, desc: String) {
    chat.cipherline.nativeapp.design.ClSegmentTrack(options.size, Modifier.fillMaxWidth().background(ClHere.Colors.surface, RoundedCornerShape(12.dp)).padding(3.dp)) { i, cellMod ->
        val o = options[i]
        run {
            Box(cellMod.heightIn(min = 40.dp).clip(RoundedCornerShape(10.dp)).background(if (i == selected) ClHere.Colors.lume.copy(alpha = .16f) else Color.Transparent)
                .clickable { onPick(i) }.semantics { this.selected = i == selected; contentDescription = "$desc: $o" }, contentAlignment = Alignment.Center) {
                ClText(o, Cl.Roles.label, if (i == selected) ClTone.Accent else ClTone.Secondary, maxLines = 1, modifier = Modifier.padding(horizontal = 8.dp))
            }
        }
    }
}

/** Desktop's generic option controls, drawn from the item's schema. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun OptionControls(specs: List<OptSpec>, value: Opts, matchLabel: String = "Match theme", onChange: (Opts) -> Unit) {
    specs.forEach { sp ->
        SubLabel(sp.label)
        when (sp) {
            is OptSpec.Hue -> HueOption(value["h"] as? Int, matchLabel) { h -> onChange(if (h == null) value - "h" else value + ("h" to h)) }
            is OptSpec.Range -> Segmented(sp.words, (value[sp.key] as? Int ?: 2) - 1, { onChange(value + (sp.key to (it + 1))) }, sp.label)
            is OptSpec.Choice -> Segmented(sp.choices, value["p"] as? Int ?: sp.def, { onChange(value + ("p" to it)) }, sp.label)
            is OptSpec.Colour -> FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                val cur = value["c"] as? Int ?: 0
                sp.choices.forEachIndexed { i, (n, hx) -> Box(Modifier.size(40.dp).clip(CircleShape).background(Color(android.graphics.Color.parseColor(hx))).border(if (cur == i) 2.dp else 1.dp, if (cur == i) Color.White else ClHere.Colors.border, CircleShape)
                    .clickable { onChange(value + ("c" to i)) }.semantics { contentDescription = n; selected = cur == i }) }
            }
            is OptSpec.Image -> ImageSourceControl(sp.label, value["m"] as? String) { m -> onChange(if (m == null) value - "m" else value + ("m" to m)) }
        }
    }
}

private fun optsJson(o: Opts): JSONObject = JSONObject().also { j -> o.forEach { (k, v) -> j.put(k, v) } }

/** DISPLAY data for the Level / Achievements card (NOT used to unlock anything: the Style pickers use [CosmeticFacts] + the core). */
private data class CosmeticHolder(val level: Int, val eggCount: Int, val achievements: Set<String>, val claimed: Set<String>, val eggs: Set<String> = emptySet())

/** Everything the Level card shows about the account: level, claimed seasons, unlocked achievements, eggs found. */
private suspend fun loadHolder(me: JSONObject): CosmeticHolder {
    val id = Core.me ?: ""
    val ach = runCatching { apiObj("GET", "/users/$id/achievements").optJSONArray("unlocked") }.getOrNull()
    val ids = (0 until (ach?.length() ?: 0)).mapNotNull { i -> ach?.optJSONObject(i)?.let { o -> o.optString("id", o.optString("achievement_id")) } ?: ach?.optString(i) }.filter { it.isNotBlank() }.toSet()
    val badges = runCatching { readBadges(apiObj("GET", "/auth/users/$id").optJSONArray("badges")) }.getOrDefault(emptyList())
    val claims = me.optJSONArray("cosmetic_claims")
    // What this phone's core knows (unlocks synced from the desktop included) counts at once, before the server round trip.
    val local = runCatching { JSONObject(Core.engine.achSnapshot()) }.getOrNull()
    val localIds = local?.optJSONArray("items")?.let { a -> (0 until a.length()).mapNotNull { a.optJSONObject(it) }.filter { !it.isNull("unlocked_month") }.map { it.optString("id") } }.orEmpty().toSet()
    val localEggs = local?.optJSONObject("eggs")?.optJSONArray("found")?.let { a -> (0 until a.length()).map { a.optString(it) } }.orEmpty().toSet()
    return CosmeticHolder(me.optJSONObject("profile_level")?.optInt("level", 0) ?: 0, maxOf(badges.firstOrNull { it.id == "egg-hunter" }?.count ?: 0, local?.optJSONObject("eggs")?.optInt("count") ?: 0), ids + localIds,
        (0 until (claims?.length() ?: 0)).mapNotNull { claims?.optString(it) }.toSet(), localEggs)
}

/**
 * What the Style pickers need from the SERVER to decide which tiles are open (core `cosmeticItemStates` does the deciding).
 * A lookup that fails stays null = "not unlocked" — never a guess; the level and claimed seasons come from [me] itself.
 */
private class CosmeticFacts(val loaded: Boolean = false, val achievements: List<String>? = null, val eggCount: Int? = null, val foundEggs: List<String>? = null)

private suspend fun loadCosmeticFacts(): CosmeticFacts {
    val id = Core.me ?: ""
    val ach = runCatching { apiObj("GET", "/users/$id/achievements").optJSONArray("unlocked") }.getOrNull()
    val achIds = ach?.let { a -> (0 until a.length()).mapNotNull { i -> a.optJSONObject(i)?.let { o -> o.optString("id", o.optString("achievement_id")) } ?: a.optString(i) }.filter { it.isNotBlank() } }
    // The server's egg count is the public egg-hunter badge; no badge at all = below the first tier = 0 (but only when the lookup worked).
    val eggCount = runCatching { readBadges(apiObj("GET", "/auth/users/$id").optJSONArray("badges")).firstOrNull { it.id == "egg-hunter" }?.count ?: 0 }.getOrNull()
    // Which SINGLE egg was found is known only on this device (the server never lists eggs back), like desktop's local found set.
    val found = runCatching { JSONObject(Core.engine.achSnapshot()).optJSONObject("eggs")?.optJSONArray("found")?.let { a -> (0 until a.length()).map { a.optString(it) } } }.getOrNull()
    return CosmeticFacts(true, achIds, eggCount, found)
}

private fun cosmeticHolder(me: JSONObject, f: CosmeticFacts): uniffi.cl_ffi.CosmeticHolderFfi {
    val claims = me.optJSONArray("cosmetic_claims")
    val lvl = me.optJSONObject("profile_level")?.takeIf { it.has("level") }?.optInt("level", -1)?.takeIf { it >= 0 }
    return uniffi.cl_ffi.CosmeticHolderFfi(f.loaded, lvl?.toUInt(), f.eggCount?.toUInt(), f.foundEggs, f.achievements,
        claims?.let { a -> (0 until a.length()).map { a.optString(it) } })
}

// ── Preview card ────────────────────────────────────────────────────────────────────────────

/** Desktop ProfilePreviewCard: how the card looks to Everyone / to a friend, with unsaved picks applied. */
@Composable
private fun PreviewCard(me: JSONObject, look: CosmeticLook, asFriend: Boolean, onAs: (Boolean) -> Unit) {
    val myId = Core.me ?: ""
    val th = me.optJSONObject("profile_theme")
    val c1 = th?.optString("primary")?.let { runCatching { Color(android.graphics.Color.parseColor(it)) }.getOrNull() }
    val c2 = th?.optString("accent")?.let { runCatching { Color(android.graphics.Color.parseColor(it)) }.getOrNull() }
    val vis = resolveVisibility(me.optJSONObject("profile_visibility"))
    fun shown(f: String) = asFriend || vis[f] != "friends"
    val bio = me.optString("bio").takeIf { it.isNotBlank() && it != "null" }
    val games = me.optJSONArray("widget_games")?.let { a -> (0 until a.length()).map { a.optString(it) } } ?: emptyList()
    val links = me.optJSONArray("profile_links")?.let { a -> (0 until a.length()).mapNotNull { i -> a.optJSONObject(i)?.let { it.optString("platform") to it.optString("handle") } } } ?: emptyList()
    SdCard("Preview") {
        Segmented(listOf("Everyone", "A friend"), if (asFriend) 1 else 0, { onAs(it == 1) }, "Preview as")
        Row(Modifier.padding(top = 6.dp)) { ClButton("Open profile", { ProfileNav.open(myId) }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, icon = ClIcons.Eye) }
        StylePreviewBody(me, look, ::shown, games, links, bio, c1, c2, Modifier.padding(top = 10.dp))
    }
}

/** The preview card itself (also pinned above the colour picker while you edit colours — B2). */
/** The preview is a miniature of the profile card, a dark island (spec §4) in every theme, like the card it shows. */
@Composable
private fun StylePreviewBody(me: JSONObject, look: CosmeticLook, shown: (String) -> Boolean, games: List<String>, links: List<Pair<String, String>>, bio: String?, c1: Color?, c2: Color?, modifier: Modifier = Modifier, compact: Boolean = false) =
    androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) {
        StylePreviewIsland(me, look, shown, games, links, bio, c1, c2, modifier, compact)
    }

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StylePreviewIsland(me: JSONObject, look: CosmeticLook, shown: (String) -> Boolean, games: List<String>, links: List<Pair<String, String>>, bio: String?, c1: Color?, c2: Color?, modifier: Modifier = Modifier, compact: Boolean = false) {
    // profile-preview lane: a miniature of the REAL profile page (Profile.kt) built from the same pieces —
    // the core's theme surface + gradient line (profileGradient: first colour on top, 165°), the banner
    // picture fading into the page colour, the avatar in the page-coloured ring with decoration + presence,
    // name + #tag, the same BadgePills, the custom status and the tab row — so it can't drift from it.
    val myId = Core.me ?: ""
    val th = me.optJSONObject("profile_theme")
    val themeLook = rememberProfileLook(th?.optString("primary"), th?.optString("accent"))
    val bannerId = me.optString("banner_url").takeIf { it.isNotBlank() && it != "null" && shown("banner") }
    var banner by remember(bannerId) { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    LaunchedEffect(bannerId) {
        banner = bannerId?.let { id -> kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) { Core.engine.profileImage(id)?.let { b ->
            chat.cipherline.nativeapp.design.AnimatedMedia.offer("pbanner:$id", b)
            (chat.cipherline.nativeapp.core.ImageGuard.decodeBanner(b) ?: chat.cipherline.nativeapp.design.AnimatedMedia.firstFrame(b, 1024))?.asImageBitmap() } } }
    }
    // Badges and status as others see them (the same profile read the real page uses).
    var prof by remember(myId) { mutableStateOf(ProfileCache.peek(myId)?.profile) }
    var extra by remember(myId) { mutableStateOf(ProfileCache.peek(myId)?.extra) }
    LaunchedEffect(myId) {
        runCatching { Core.engine.profile(myId) }.getOrNull()?.let { prof = it }
        runCatching { apiObj("GET", "/auth/users/$myId") }.getOrNull()?.let { extra = it }
    }
    val shape = RoundedCornerShape(16.dp)
    val bannerH = if (compact) 40.dp else 64.dp
    val avatar = if (compact) 48.dp else 60.dp
    ProvideProfileLook(themeLook) {
    Box(modifier.fillMaxWidth().clip(shape)
        .background(themeLook?.cardFill() ?: androidx.compose.ui.graphics.SolidColor(ClHere.Colors.abyss), shape)
        .border(if (themeLook != null) 2.dp else 1.dp, themeLook?.cardFrame() ?: androidx.compose.ui.graphics.SolidColor(ClHere.Colors.border), shape)) {
            Box(Modifier.fillMaxWidth().height(bannerH).background(if (c1 != null && c2 != null) profileGradient(c1, c2) else profileGradient(ClHere.Colors.raise, ClHere.Colors.deep))) {
                banner?.let { chat.cipherline.nativeapp.design.ClAnimatedPicture(bannerId?.let { id -> "pbanner:$id" }, it, Modifier.matchParentSize(), filterQuality = androidx.compose.ui.graphics.FilterQuality.High) }
                if (themeLook != null) Box(Modifier.matchParentSize().background(Brush.verticalGradient(0.55f to Color.Transparent, 1f to themeLook.from.copy(alpha = 0.85f))))
                if (!shown("banner") && me.optString("banner_url").let { it.isNotBlank() && it != "null" }) ClText("Banner hidden", Cl.Roles.caption, ClTone.Secondary, modifier = Modifier.align(Alignment.Center))
            }
            ProfileEffectLayer(look.effect, look.effectOpts, look.tint, Modifier.matchParentSize(), anchor = FxAnchor(16f + avatar.value / 2 + 4f, bannerH.value + 4f, avatar.value / 2, bannerH.value), keepsake = rememberKeepsakeImage(look.effect, look.effectOpts, me.optString("avatar_url").takeIf { it.isNotBlank() && it != "null" }))
            Column(Modifier.padding(top = bannerH - avatar / 2 - 4.dp)) {
                Box(Modifier.padding(start = 14.dp).size(avatar + 8.dp).background(themeLook?.ring ?: ClHere.Colors.abyss, CircleShape).padding(4.dp)) {
                    DecoratedAvatar(myId, me.optString("username"), avatar, look, status = prof?.status?.let { presenceOfStatus(it) })
                }
                Column(Modifier.padding(horizontal = 16.dp).padding(top = 6.dp, bottom = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        ClText(me.optString("username"), if (compact) Cl.Roles.title else Cl.Roles.display, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                        me.optInt("discriminator", -1).takeIf { it >= 0 }?.let { ClText("#" + it.toString().padStart(4, '0'), Cl.Roles.monoSm, ClTone.Tertiary) }
                    }
                    val p = prof
                    val rich = remember(extra) { readBadges(extra?.optJSONArray("badges")) }
                    val lvl = p?.level?.takeIf { it > 0u }
                    // ui-3 #1: the same small medallions as the real profile.
                    if (p != null) BadgeMedallionRow(lvl?.toInt(), p.isPro, p.proSince, emptyList(), if (compact) emptyList() else rich, Modifier.offset(x = (-7).dp))
                    if (!compact && p != null && (p.customStatusText != null || p.customStatusEmoji != null))
                        Row(Modifier.fillMaxWidth().background(profileCard(), RoundedCornerShape(10.dp)).padding(8.dp)) { StatusLine(p.customStatusEmoji, p.customStatusText, null, 16.dp) { ClText(it, Cl.Roles.bodySm) } }
                    if (!compact && shown("bio") && bio != null) ClText(bio, Cl.Roles.bodySm, ClTone.Secondary, maxLines = 2)
                }
                if (!compact) {
                    // The real page's tab row, in miniature (Overview selected).
                    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        listOf("Overview", "Achievements", "Integrations").forEachIndexed { i, t ->
                            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                                ClText(t, Cl.Roles.caption, if (i == 0) ClTone.Accent else ClTone.Secondary, maxLines = 1, modifier = Modifier.padding(vertical = 6.dp))
                                Box(Modifier.height(2.dp).width(28.dp).background(if (i == 0) ClHere.Colors.lume else Color.Transparent))
                            }
                        }
                    }
                    Box(Modifier.fillMaxWidth().height(1.dp).background(profileBorder()))
                    Column(Modifier.padding(horizontal = 16.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        if (shown("widgets") && games.isNotEmpty()) ClText("Games: " + games.joinToString(", "), Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                        if (shown("links") && links.isNotEmpty()) ClText(links.joinToString(" · ") { displayHandle(it.first, it.second) }, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
                        if (!(shown("widgets") && games.isNotEmpty()) && !(shown("links") && links.isNotEmpty())) ClText("Overview", Cl.Roles.caption, ClTone.Tertiary)
                    }
                }
            }
        }
    }
}
private fun Modifier.matchParentSizeCompat(): Modifier = this.then(Modifier.fillMaxWidth().heightIn(min = 84.dp))

// ── Style ───────────────────────────────────────────────────────────────────────────────────

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun StyleTab(me: JSONObject, reload: suspend () -> Unit) {
    val scope = rememberCoroutineScope()
    val cur = me.optJSONObject("profile_theme")?.let { it.optString("primary").lowercase() to it.optString("accent").lowercase() }
    var busy by remember { mutableStateOf(false) }
    var note by remember { mutableStateOf<String?>(null) }
    var facts by remember { mutableStateOf(CosmeticFacts()) }
    LaunchedEffect(Unit) { facts = loadCosmeticFacts() }
    // The core decides what is open (never optimistic: until the lookups finish every non-free tile is locked / "Checking…").
    val holder = remember(me, facts) { cosmeticHolder(me, facts) }
    val today = todayIso()
    val decoState = remember(holder, today) { uniffi.cl_ffi.cosmeticItemStates("decoration", holder, today).associateBy { it.id } }
    val fxState = remember(holder, today) { uniffi.cl_ffi.cosmeticItemStates("effect", holder, today).associateBy { it.id } }
    val saved = remember(me) { CosmeticLook.of(me) }
    var deco by remember(me) { mutableStateOf(saved.decoration) }
    var decoOpts by remember(me) { mutableStateOf(saved.decoOpts) }
    var fx by remember(me) { mutableStateOf(saved.effect) }
    var fxOpts by remember(me) { mutableStateOf(saved.effectOpts) }
    var asFriend by remember { mutableStateOf(false) }
    var hint by remember { mutableStateOf<String?>(null) }

    fun patch(body: JSONObject, revert: () -> Unit = {}) {
        scope.launch {
            busy = true; note = null
            runCatching { apiObj("PATCH", "/auth/profile", body) }.onSuccess { reload(); note = "Saved."; AvatarDecorStore.refreshOwn(); KeepsakeShare.refresh() }.onFailure { revert(); note = it.say("Couldn’t save.") }
            busy = false
        }
    }
    fun setTheme(t: Pair<String, String>?) = patch(JSONObject().put("profile_theme", t?.let { JSONObject().put("primary", it.first).put("accent", it.second) } ?: JSONObject.NULL))

    // A theme being tried (a "match my banner" proposal, a colour mid-edit) shows on the preview card before it is saved.
    var tryTheme by remember { mutableStateOf<Pair<String, String>?>(null) }
    val previewMe = remember(me, tryTheme) { tryTheme?.let { t -> JSONObject(me.toString()).put("profile_theme", JSONObject().put("primary", t.first).put("accent", t.second)) } ?: me }
    PreviewCard(previewMe, CosmeticLook(deco, decoOpts, fx, fxOpts, tryTheme?.let { matchTint(it.first, it.second) } ?: saved.tint), asFriend) { asFriend = it }
    var customOpen by remember { mutableStateOf(false) }
    SdCard("Profile theme") {
        val colors = { h: String -> runCatching { Color(android.graphics.Color.parseColor(h)) }.getOrDefault(Color.Gray) }
        if (!customOpen) {
            // B2/B4: the palette fills the width; its last swatch is "Custom", which swaps the palette for the picker in place.
            FillGrid(THEMES.size + 2, minCell = 64.dp, modifier = Modifier.padding(top = 4.dp)) { i, cell ->
                when (i) {
                    0 -> ThemeSwatch("None", cur == null, cell, !busy, { setTheme(null) }) { Box(Modifier.fillMaxSize().background(ClHere.Colors.surface), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Close, 16.dp, ClHere.Colors.faint) } }
                    THEMES.size + 1 -> {
                        val custom = cur != null && THEMES.none { it.third == cur }
                        ThemeSwatch("Custom", custom, cell, !busy, { customOpen = true }) {
                            Box(Modifier.fillMaxSize().background(Brush.sweepGradient(listOf(Color(0xFFFF6B5E), Color(0xFFFFC94D), Color(0xFF4ADE80), Color(0xFF25E0C8), Color(0xFF5E8EE0), Color(0xFFC084FC), Color(0xFFFF6B5E)))), contentAlignment = Alignment.Center) {
                                if (custom) Box(Modifier.size(26.dp).clip(CircleShape).background(profileGradient(colors(cur!!.first), colors(cur.second))).border(2.dp, Color.White, CircleShape))
                                else ClIcon(ClIcons.Edit, 16.dp, Color.White)
                            }
                        }
                    }
                    else -> { val (_, label, c) = THEMES[i - 1]
                        ThemeSwatch(label, cur == c, cell, !busy, { setTheme(c) }) { Box(Modifier.fillMaxSize().background(profileGradient(colors(c.first), colors(c.second)))) } }
                }
            }
        } else {
            // B2: the live preview rides along right above the picker, so every drag shows on the card.
            val pt = previewMe.optJSONObject("profile_theme")
            fun hx(k: String) = pt?.optString(k)?.let { runCatching { Color(android.graphics.Color.parseColor(it)) }.getOrNull() }
            Row(verticalAlignment = Alignment.CenterVertically) {
                ClText("Custom colours", Cl.Roles.rowTitle, modifier = Modifier.weight(1f))
                ClButton("Presets", { customOpen = false; tryTheme = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.ChevronLeft)
            }
            StylePreviewBody(previewMe, CosmeticLook(deco, decoOpts, fx, fxOpts, tryTheme?.let { matchTint(it.first, it.second) } ?: saved.tint), { true }, emptyList(), emptyList(), null,
                hx("primary"), hx("accent"), Modifier.padding(top = 6.dp), compact = true)
        }
        ThemeStudio(me, cur, busy, { tryTheme = it }, ::setTheme, customOpen = customOpen)
    }
    // Decorations
    SdCard("Avatar decoration") {
        TileGrid {
            ItemTile("None", deco == null, true, "", { deco = null; decoOpts = emptyMap(); hint = null; patch(JSONObject().put("avatar_decoration", JSONObject.NULL).put("cosmetic_options", JSONObject().put("d", JSONObject.NULL)), { deco = saved.decoration; decoOpts = saved.decoOpts }) }) {
                ClIcon(ClIcons.Close, 16.dp, ClHere.Colors.faint)
            }
            DECORATIONS.forEach { it ->
                val acc = cosmeticAccess(decoState[it.id], deco == it.id)
                ItemTile(it.label, deco == it.id, acc.selectable, acc.lock, {
                    if (!acc.selectable) { hint = it.label + ": " + acc.reason; return@ItemTile }
                    hint = null; deco = it.id; decoOpts = emptyMap()
                    patch(JSONObject().put("avatar_decoration", it.id).put("cosmetic_options", JSONObject().put("d", JSONObject.NULL)), { deco = saved.decoration; decoOpts = saved.decoOpts })
                }) { DecoratedAvatar(Core.me ?: "", me.optString("username"), 34.dp, CosmeticLook(it.id, if (deco == it.id) decoOpts else emptyMap(), null, emptyMap(), saved.tint), modifier = Modifier.padding(8.dp), motion = if (deco == it.id) ArtMotion.Card else ArtMotion.Tile, animate = false) }
            }
        }
        hint?.let { ClText(it, Cl.Roles.bodySm, ClTone.Warm, modifier = Modifier.padding(top = 8.dp)) }
        note?.takeIf { !it.startsWith("Saved") }?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(top = 8.dp)) }
        deco?.let { id ->
            DECORATIONS.firstOrNull { it.id == id }?.let { ClText(it.blurb, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 8.dp)) }
            OptionControls(optionSpecs(true, id), decoOpts) { n -> decoOpts = n; patch(JSONObject().put("cosmetic_options", JSONObject().put("d", optsJson(n)))) }
        }
    }
    // Effects
    SdCard("Profile effect") {
        TileGrid {
            ItemTile("None", fx == null, true, "", { fx = null; fxOpts = emptyMap(); hint = null; patch(JSONObject().put("profile_effect", JSONObject.NULL).put("cosmetic_options", JSONObject().put("e", JSONObject.NULL)), { fx = saved.effect; fxOpts = saved.effectOpts }) }) {
                ClIcon(ClIcons.Close, 16.dp, ClHere.Colors.faint)
            }
            EFFECTS.forEach { it ->
                val acc = cosmeticAccess(fxState[it.id], fx == it.id)
                ItemTile(it.label, fx == it.id, acc.selectable, acc.lock, {
                    if (!acc.selectable) { hint = it.label + ": " + acc.reason; return@ItemTile }
                    hint = null; fx = it.id; fxOpts = emptyMap()
                    patch(JSONObject().put("profile_effect", it.id).put("cosmetic_options", JSONObject().put("e", JSONObject.NULL)), { fx = saved.effect; fxOpts = saved.effectOpts })
                }) { ProfileEffectLayer(it.id, if (fx == it.id) fxOpts else emptyMap(), saved.tint, Modifier.fillMaxSize(), keepsake = rememberKeepsakeImage(it.id, if (fx == it.id) fxOpts else emptyMap(), me.optString("avatar_url").takeIf { a -> a.isNotBlank() && a != "null" }), motion = ArtMotion.Card, tile = fx != it.id) }
            }
        }
        fx?.let { id ->
            EFFECTS.firstOrNull { it.id == id }?.let { ClText(it.blurb, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 8.dp)) }
            OptionControls(optionSpecs(false, id), fxOpts) { n -> fxOpts = n; patch(JSONObject().put("cosmetic_options", JSONObject().put("e", optsJson(n)))) }
        }
        note?.let { ClText(it, Cl.Roles.bodySm, if (it.startsWith("Saved")) ClTone.Ok else ClTone.Careful, modifier = Modifier.padding(top = 8.dp)) }
    }
}

/** One picker tile; [LocalTileWidth] (set by [TileGrid]) stretches it to its grid cell. */
@Composable
private fun ItemTile(label: String, on: Boolean, unlocked: Boolean, lock: String, onClick: () -> Unit, art: @Composable () -> Unit) {
    val shape = RoundedCornerShape(14.dp)
    val w = LocalTileWidth.current
    Column(Modifier.width(w).clip(shape).clickable(onClick = onClick).semantics { contentDescription = label + if (!unlocked) ", locked" else ""; selected = on }, horizontalAlignment = Alignment.CenterHorizontally) {
        // verify-fixes #5 (ANR on this tab): 20 decorations + 17 effects were ALL composed at once (each a canvas, many an effect simulation
        // with its own bitmap), animated or not. Now a tile's art exists only while the tile is within a screenful of the window; a
        // tile that scrolls away drops it (and frees its animation slot), one that scrolls near builds it.
        var near by remember { mutableStateOf(false) }
        Box(Modifier.fillMaxWidth().height(64.dp).clip(shape).background(ClHere.Colors.surface).border(if (on) 2.dp else 1.dp, if (on) ClHere.Colors.lume else ClHere.Colors.border, shape)
            .onGloballyPositioned { c ->
                val b = c.boundsInWindow(); val root = c.findRootCoordinates().size; val m = 160f
                val v = b.right > 0f && b.bottom > -m && b.left < root.width && b.top < root.height + m
                if (near != v) near = v
            }, contentAlignment = Alignment.Center) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { if (near) art() }
            if (!unlocked) Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = .45f)), contentAlignment = Alignment.BottomCenter) { ClText(lock, Cl.Roles.caption, ClTone.Secondary, maxLines = 1, modifier = Modifier.padding(bottom = 2.dp)) }
        }
        ClText(label, Cl.Roles.caption, if (on) ClTone.Accent else ClTone.Tertiary, maxLines = 1, modifier = Modifier.padding(top = 2.dp, bottom = 2.dp))
    }
}

private val LocalTileWidth = androidx.compose.runtime.staticCompositionLocalOf { 88.dp }

/**
 * B4: picker tiles fill the card's width — as many ≥ [min] columns as fit, every tile stretched to
 * an equal share, even gaps; at a large font the min grows so labels keep room.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TileGrid(min: androidx.compose.ui.unit.Dp = 84.dp, gap: androidx.compose.ui.unit.Dp = 10.dp, content: @Composable () -> Unit) {
    androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxWidth()) {
        val fs = androidx.compose.ui.platform.LocalDensity.current.fontScale.coerceAtLeast(1f)
        val m = min * fs
        val cols = ((maxWidth + gap) / (m + gap)).toInt().coerceAtLeast(2)
        val w = (maxWidth - gap * (cols - 1)) / cols
        androidx.compose.runtime.CompositionLocalProvider(LocalTileWidth provides w) {
            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(gap), verticalArrangement = Arrangement.spacedBy(gap), maxItemsInEachRow = cols) { content() }
        }
    }
}

/** An equal-columns grid of [count] cells across the full width (the theme palette). */
@Composable
internal fun FillGrid(count: Int, minCell: androidx.compose.ui.unit.Dp, modifier: Modifier = Modifier, gap: androidx.compose.ui.unit.Dp = 10.dp, cell: @Composable (Int, androidx.compose.ui.unit.Dp) -> Unit) {
    androidx.compose.foundation.layout.BoxWithConstraints(modifier.fillMaxWidth()) {
        val cols = ((maxWidth + gap) / (minCell + gap)).toInt().coerceAtLeast(2)
        val w = (maxWidth - gap * (cols - 1)) / cols
        Column(verticalArrangement = Arrangement.spacedBy(gap)) {
            (0 until count).chunked(cols).forEach { row ->
                Row(horizontalArrangement = Arrangement.spacedBy(gap)) { row.forEach { cell(it, w) } }
            }
        }
    }
}

/** A theme swatch in the palette: [art] fills a rounded square that is the cell's width. */
@Composable
private fun ThemeSwatch(label: String, on: Boolean, width: androidx.compose.ui.unit.Dp, enabled: Boolean, onClick: () -> Unit, art: @Composable () -> Unit) {
    val shape = RoundedCornerShape(14.dp)
    Column(Modifier.width(width).clip(shape).clickable(enabled = enabled, onClick = onClick).semantics { contentDescription = "$label theme"; selected = on }, horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.fillMaxWidth().height(52.dp).clip(shape).border(if (on) 2.dp else 1.dp, if (on) ClHere.Colors.lume else ClHere.Colors.border, shape)) { art() }
        ClText(label, Cl.Roles.caption, if (on) ClTone.Accent else ClTone.Tertiary, maxLines = 1, modifier = Modifier.padding(top = 2.dp, bottom = 2.dp))
    }
}

/**
 * B5 — a decoration's / effect's colour (desktop: Match theme, hue dots, a hue slider). "Custom"
 * swaps the dots for a hue slider IN PLACE with a live swatch; stored exactly as desktop: `h` 0-359.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HueOption(cur: Int?, matchLabel: String, onChange: (Int?) -> Unit) {
    var custom by remember { mutableStateOf(cur != null && cur !in HUE_PRESETS) }
    if (!custom) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.size(40.dp).clip(CircleShape).background(ClHere.Colors.surface).border(if (cur == null) 2.dp else 1.dp, if (cur == null) ClHere.Colors.lume else ClHere.Colors.border, CircleShape)
            .clickable { onChange(null) }.semantics { contentDescription = matchLabel; selected = cur == null }, contentAlignment = Alignment.Center) { ClIcon(ClIcons.Close, 14.dp, ClHere.Colors.faint) }
        HUE_PRESETS.forEach { h -> Box(Modifier.size(40.dp).clip(CircleShape).background(hueColor(h)).border(if (cur == h) 2.dp else 1.dp, if (cur == h) Color.White else ClHere.Colors.border, CircleShape)
            .clickable { onChange(h) }.semantics { contentDescription = "Colour, $h degrees"; selected = cur == h }) }
        Box(Modifier.size(40.dp).clip(CircleShape).background(Brush.sweepGradient(listOf(hueColor(0), hueColor(60), hueColor(120), hueColor(180), hueColor(240), hueColor(300), hueColor(359))))
            .border(1.dp, ClHere.Colors.border, CircleShape).clickable { custom = true; if (cur == null) onChange(HUE_PRESETS.first()) }.semantics { contentDescription = "Custom colour" }, contentAlignment = Alignment.Center) { ClIcon(ClIcons.Edit, 14.dp, Color.White) }
    } else Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        var h by remember { mutableStateOf((cur ?: HUE_PRESETS.first()).toFloat()) }
        // Saves after a short pause (one PATCH per settle, not one per drag frame).
        LaunchedEffect(h) { kotlinx.coroutines.delay(450); if (h.toInt() != cur) onChange(h.toInt()) }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.size(32.dp).clip(CircleShape).background(hueColor(h.toInt())).border(1.dp, Color.White.copy(alpha = .4f), CircleShape))
            ClText("${h.toInt()}°", Cl.Roles.monoSm, ClTone.Secondary)
            androidx.compose.foundation.layout.Spacer(Modifier.weight(1f))
            ClButton("Presets", { custom = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.ChevronLeft)
        }
        Box(Modifier.fillMaxWidth().height(10.dp).clip(RoundedCornerShape(5.dp)).background(Brush.horizontalGradient((0..6).map { hueColor(it * 59) })))
        chat.cipherline.nativeapp.design.ClSlider(h, { h = it }, min = 0f, max = 359f, step = 1f, label = "Colour hue")
    }
}

private fun Modifier.matchParentSizeCompat2(): Modifier = this.then(Modifier.size(88.dp, 64.dp))

// ── Showcase ────────────────────────────────────────────────────────────────────────────────

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ShowcaseTab(me: JSONObject, reload: suspend () -> Unit) {
    val scope = rememberCoroutineScope()
    val ctx = LocalContext.current
    val known = INTEREST_GROUPS.flatMap { it.second }.map { it.first }.toSet()
    var picked by remember(me) { mutableStateOf((0 until (me.optJSONArray("interests")?.length() ?: 0)).mapNotNull { me.optJSONArray("interests")?.optString(it) }.filter { it in known }.distinct().take(INTERESTS_MAX)) }
    var note by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val lvl = me.optJSONObject("profile_level")
    val level = lvl?.optInt("level", 0) ?: 0
    var holder by remember { mutableStateOf(CosmeticHolder(0, 0, emptySet(), emptySet())) }
    LaunchedEffect(Unit) { holder = loadHolder(me) }
    fun patch(body: JSONObject, ok: String = "Saved.", after: () -> Unit = {}) {
        scope.launch {
            busy = true; note = null
            runCatching { apiObj("PATCH", "/auth/profile", body) }.onSuccess { note = ok; reload(); after() }.onFailure { note = it.say("Couldn’t save.") }
            busy = false
        }
    }
    val sc = me.optJSONObject("profile_showcase")
    var blocks by remember(me) { mutableStateOf((0 until (sc?.optJSONArray("blocks")?.length() ?: 0)).mapNotNull { sc?.optJSONArray("blocks")?.optString(it) }.filter { it in SHOWCASE_BLOCKS }) }
    var top by remember(me) { mutableStateOf((0 until (sc?.optJSONArray("top_achievements")?.length() ?: 0)).mapNotNull { sc?.optJSONArray("top_achievements")?.optString(it) }) }
    val slots = lvl?.optInt("showcase_slots", showcaseSlots(level)) ?: showcaseSlots(level)

    SdCard("Your level", info = "Achievements and easter eggs earn points. Levels add showcase slots and unlock decorations and effects.") {
        LevelBar(level, lvl?.optInt("points", 0) ?: 0)
        if (holder.eggCount > 0) ClText("${holder.eggCount} easter egg${if (holder.eggCount == 1) "" else "s"} found", Cl.Roles.caption, ClTone.Accent, modifier = Modifier.padding(top = 4.dp))
    }
    SdCard("Showcase") {
        ClText("${blocks.size}/$slots chosen", Cl.Roles.monoSm, ClTone.Tertiary, modifier = Modifier.padding(bottom = 6.dp))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            SHOWCASE_BLOCKS.forEach { b ->
                val on = b in blocks; val full = blocks.size >= slots && !on
                Box(Modifier.heightIn(min = 40.dp).clip(CircleShape).background(if (on) ClHere.Colors.lume.copy(alpha = .16f) else ClHere.Colors.surface).border(1.dp, if (on) ClHere.Colors.lume.copy(alpha = .5f) else ClHere.Colors.border, CircleShape)
                    .clickable(enabled = !full && !busy) { blocks = if (on) blocks - b else blocks + b }.padding(horizontal = 14.dp).semantics { selected = on }, contentAlignment = Alignment.Center) {
                    ClText(BLOCK_LABELS[b] ?: b, Cl.Roles.label, if (on) ClTone.Accent else if (full) ClTone.Tertiary else ClTone.Secondary, maxLines = 1)
                }
            }
        }
        blocks.forEachIndexed { i, b ->
            Row(Modifier.fillMaxWidth().heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                ClText("${i + 1}. ${BLOCK_LABELS[b] ?: b}", Cl.Roles.body, modifier = Modifier.weight(1f))
                ClButton("Up", { blocks = blocks.toMutableList().also { l -> l.removeAt(i); l.add(i - 1, b) } }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, enabled = i > 0)
                ClButton("Down", { blocks = blocks.toMutableList().also { l -> l.removeAt(i); l.add(i + 1, b) } }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, enabled = i < blocks.size - 1)
            }
        }
    }
    SdCard("Top achievements", info = "Up to 3 unlocked achievements. Needs the “Top achievements” block above.") {
        val unlockedList = ACHIEVEMENTS.filter { it.id in holder.achievements }
        if (unlockedList.isEmpty()) ClText("No achievements unlocked yet. Send messages, join calls, verify a friend’s safety number — see Settings, Activity & Style, Achievements.", Cl.Roles.caption, ClTone.Tertiary)
        unlockedList.forEach { a ->
            val on = a.id in top; val full = top.size >= 3 && !on
            Box(Modifier.alpha(if (full) .5f else 1f).clickable(enabled = !full && !busy) { top = if (on) top - a.id else top + a.id }.semantics { selected = on }) {
                Row(verticalAlignment = Alignment.CenterVertically) { Box(Modifier.weight(1f)) { AchievementMedal(a, true) }; ClText(if (on) "Featured" else "", Cl.Roles.caption, ClTone.Accent) }
            }
        }
        Box(Modifier.padding(top = 10.dp)) {
            ClButton("Save showcase", {
                val b = if (top.isNotEmpty() && "achievements" !in blocks) blocks + "achievements" else blocks
                patch(JSONObject().put("profile_showcase", JSONObject().put("blocks", JSONArray(b)).put("top_achievements", JSONArray(top))))
            }, loading = busy, enabled = !busy)
        }
        val locked = ACHIEVEMENTS.filter { it.id !in holder.achievements }
        if (locked.isNotEmpty()) {
            var allLocked by remember { mutableStateOf(false) }
            SubLabel("Still to earn · ${locked.size}")
            (if (allLocked) locked else locked.take(4)).forEach { AchievementMedal(it, false) }
            ClButton(if (allLocked) "Show fewer" else "Show all ${locked.size}", { allLocked = !allLocked }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
        }
    }
    LinksEditor(me, busy) { body -> patch(body) }
    GamesEditor(me, busy) { body -> patch(body) }
    SteamCard(me, scope, reload)
    DiscordCard()
    SdCard("Interests") {
        ClText("${picked.size}/$INTERESTS_MAX chosen", Cl.Roles.monoSm, ClTone.Tertiary, modifier = Modifier.padding(bottom = 4.dp))
        INTEREST_GROUPS.forEach { (group, items) ->
            SubLabel(group)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(top = 4.dp)) {
                items.forEach { (id, label) ->
                    val on = id in picked
                    val full = picked.size >= INTERESTS_MAX && !on
                    Box(
                        Modifier.heightIn(min = 40.dp).clip(CircleShape).background(if (on) ClHere.Colors.lume.copy(alpha = 0.16f) else ClHere.Colors.surface).border(1.dp, if (on) ClHere.Colors.lume.copy(alpha = 0.5f) else ClHere.Colors.border, CircleShape)
                            .clickable(enabled = !full && !busy) { picked = if (on) picked - id else picked + id; note = null }.padding(horizontal = 14.dp).semantics { selected = on },
                        contentAlignment = Alignment.Center,
                    ) { ClText(label, Cl.Roles.label, if (on) ClTone.Accent else if (full) ClTone.Tertiary else ClTone.Secondary, maxLines = 1) }
                }
            }
        }
        Box(Modifier.padding(top = 12.dp)) { ClButton("Save interests", { patch(JSONObject().put("interests", JSONArray(picked))) }, loading = busy, enabled = !busy) }
    }
    note?.let { ClText(it, Cl.Roles.bodySm, if (it.startsWith("Saved") || it.startsWith("Link") || it.startsWith("Games")) ClTone.Ok else ClTone.Careful, modifier = Modifier.padding(top = 4.dp)) }
}

@Composable
private fun LinksEditor(me: JSONObject, busy: Boolean, save: (JSONObject) -> Unit) {
    var links by remember(me) { mutableStateOf<List<Pair<String, String>>>(me.optJSONArray("profile_links")?.let { a -> (0 until a.length()).mapNotNull { i -> a.optJSONObject(i)?.let { it.optString("platform") to it.optString("handle") } } } ?: emptyList()) }
    var platform by remember { mutableStateOf("github") }
    var input by remember { mutableStateOf("") }
    val rule = LINK_RULES[platform]!!
    val parsed = if (input.isBlank()) null else parseLinkInput(platform, input)
    val err = if (input.isNotBlank() && parsed == null) (if (input.contains("://")) "Paste a ${rule.label} profile link${rule.hosts.firstOrNull()?.let { " ($it)" } ?: ""} or just the handle. Other websites are not allowed." else "${rule.label}: use ${rule.hint}.") else null
    SdCard("Links", info = "Up to $LINKS_MAX. Handles only: we build the link, so it can only point at the platform. Others see “Unverified”.") {
        links.forEachIndexed { idx, (p, h) ->
            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                LucideIcon(linkGlyph(p), 16.dp, ClHere.Colors.lume); ClText("${LINK_RULES[p]?.label ?: p} · ${displayHandle(p, h)}", Cl.Roles.body, modifier = Modifier.weight(1f), maxLines = 1)
                ReorderArrows(idx, links.size, "${LINK_RULES[p]?.label ?: p}") { to -> links = links.toMutableList().also { l -> l.add(to, l.removeAt(idx)) } }
                ClButton("Remove", { links = links - (p to h) }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
            }
        }
        if (links.size < LINKS_MAX) {
            SubLabel("Add a link")
            ClSelect(platform, { platform = it; input = "" }, LINK_PLATFORMS.map { SdOption(it, LINK_RULES[it]!!.label) }, "Platform", Modifier.fillMaxWidth())
            Box(Modifier.padding(top = 8.dp)) { ClInput(input, { input = it }, placeholder = rule.placeholder, helper = err ?: rule.hint) }
            Box(Modifier.padding(top = 8.dp)) { ClButton("Add link", { parsed?.let { h -> if (links.none { it.first == platform && it.second == h }) links = links + (platform to h); input = "" } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = parsed != null) }
        }
        Box(Modifier.padding(top = 10.dp)) {
            ClButton("Save links", { save(JSONObject().put("links", JSONArray(links.map { JSONObject().put("platform", it.first).put("handle", it.second) }))) }, enabled = !busy)
        }
    }
}

@Composable
private fun GamesEditor(me: JSONObject, busy: Boolean, save: (JSONObject) -> Unit) {
    var games by remember(me) { mutableStateOf<List<String>>(me.optJSONArray("widget_games")?.let { a -> (0 until a.length()).map { a.optString(it) } } ?: emptyList()) }
    var input by remember { mutableStateOf("") }
    val clean = input.trim().takeIf { it.isNotEmpty() && it.length <= 40 && it.none { c -> c.isISOControl() } }
    SdCard("Favorite games") {
        games.forEachIndexed { idx, g ->
            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                LucideIcon("gamepad-2", 16.dp, ClHere.Colors.lume); ClText(g, Cl.Roles.body, modifier = Modifier.weight(1f), maxLines = 1)
                ReorderArrows(idx, games.size, g) { to -> games = games.toMutableList().also { l -> l.add(to, l.removeAt(idx)) } }
                ClButton("Remove", { games = games - g }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm)
            }
        }
        if (games.size < 5) {
            ClInput(input, { input = it.take(40) }, placeholder = "A game you love", helper = "${input.trim().length}/40")
            Box(Modifier.padding(top = 8.dp)) { ClButton("Add game", { clean?.let { c -> if (c !in games) games = games + c; input = "" } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = clean != null) }
        }
        Box(Modifier.padding(top = 10.dp)) { ClButton("Save games", { save(JSONObject().put("widgets", JSONObject().put("games", JSONArray(games)))) }, enabled = !busy) }
    }
}

@Composable
private fun SteamCard(me: JSONObject, scope: kotlinx.coroutines.CoroutineScope, reload: suspend () -> Unit) {
    val ctx = LocalContext.current
    val steam = me.optJSONObject("steam")?.optString("steam_id")?.takeIf { it.isNotBlank() && it != "null" }
    var msg by remember { mutableStateOf<String?>(null) }
    // SOC-027 (desktop `useSteamConnect`): after the browser round trip the profile is re-read every 3 s and whenever the app comes
    // back to the front, for at most 10 minutes; the wait ends by itself when the server says linked.
    var waitingSince by remember { mutableStateOf<Long?>(null) }
    var busy by remember { mutableStateOf(false) }
    var confirmUnlink by remember { mutableStateOf(false) }
    val waiting = waitingSince != null && steam == null
    LaunchedEffect(steam) { if (steam != null && waitingSince != null) { waitingSince = null; msg = "Steam linked. Your Steam account now shows as verified." } }
    if (waiting) {
        val since = waitingSince ?: 0L
        val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
        LaunchedEffect(since) {
            while (System.currentTimeMillis() - since < 10 * 60 * 1000L) {
                kotlinx.coroutines.delay(3000)
                runCatching { reload() }
            }
            waitingSince = null
        }
        androidx.compose.runtime.DisposableEffect(owner) {
            val obs = androidx.lifecycle.LifecycleEventObserver { _, e -> if (e == androidx.lifecycle.Lifecycle.Event.ON_RESUME) scope.launch { runCatching { reload() } } }
            owner.lifecycle.addObserver(obs); onDispose { owner.lifecycle.removeObserver(obs) }
        }
    }
    SdCard("Steam", info = "Verification happens on Steam’s own page; we never see your password.") {
        if (steam != null) {
            ClText("Linked: steamcommunity.com/profiles/$steam", Cl.Roles.mono, ClTone.Accent)
            Box(Modifier.padding(top = 8.dp)) { ClButton("Unlink Steam", { confirmUnlink = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !busy) }
            // SOC-028: "Show Steam stats on my profile" (desktop ProfileSteamSection).
            Core.me?.let { SteamStatsToggle(it) }
        } else if (waiting) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                androidx.compose.material3.CircularProgressIndicator(Modifier.size(18.dp), color = ClHere.Colors.lume, strokeWidth = 2.dp)
                Column(Modifier.weight(1f)) {
                    ClText("Finish in your browser", Cl.Roles.rowTitle)
                    ClText("Sign in on Steam’s page, then come back. This updates by itself.", Cl.Roles.caption, ClTone.Tertiary)
                }
                ClButton("Cancel", { waitingSince = null; msg = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
        } else {
            ClButton("Connect Steam", {
                scope.launch {
                    busy = true; msg = null
                    runCatching { apiObj("POST", "/steam/link") }.onSuccess { r ->
                        val url = r.optString("url")
                        if (url.startsWith("https://")) { waitingSince = System.currentTimeMillis(); openExternalLink(ctx, url, app = true) } else msg = "Couldn’t start Steam linking."
                    }.onFailure { msg = it.say("Steam linking is unavailable right now. Try again in a minute.") }
                    busy = false
                }
            }, size = ClButtonSize.Sm, enabled = !busy)
        }
        msg?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.padding(top = 6.dp)) }
    }
    if (confirmUnlink) ConfirmDialog("Unlink Steam?", "Your verified Steam badge and Steam showcase come off your profile. You can link again any time.", "Unlink", onConfirm = {
        confirmUnlink = false
        scope.launch {
            busy = true
            runCatching { apiObj("DELETE", "/steam/link") }.onSuccess { msg = "Steam unlinked."; reload() }.onFailure { msg = it.say("Could not unlink Steam. Try again.") }
            busy = false
        }
    }, onDismiss = { confirmUnlink = false })
}


/**
 * keepsake-rain's picture (desktop `ImageSourceControl`): your avatar, or one of YOUR My Emojis (PNG / WebP / GIF — the types a friend's
 * client accepts). Never an upload: the server stores only the id.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ImageSourceControl(label: String, value: String?, onPick: (String?) -> Unit) {
    val usable = remember { runCatching { Core.engine.myEmojis() }.getOrDefault(emptyList()).filter { it.mime in setOf("image/webp", "image/png", "image/gif") }.take(24) }
    val cur = value ?: "avatar"
    val myId = Core.me ?: ""
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        @Composable fun cell(on: Boolean, desc: String, pick: () -> Unit, art: @Composable () -> Unit) {
            Box(Modifier.size(48.dp).clip(RoundedCornerShape(12.dp)).background(ClHere.Colors.surface).border(if (on) 2.dp else 1.dp, if (on) ClHere.Colors.lume else ClHere.Colors.border, RoundedCornerShape(12.dp))
                .clickable(onClick = pick).semantics { contentDescription = "$label: $desc"; selected = on }, contentAlignment = Alignment.Center) { art() }
        }
        cell(cur == "avatar", "Your avatar", { onPick(null) }) { chat.cipherline.nativeapp.design.ClAvatar(myId, runCatching { Core.engine.userName(myId) }.getOrNull() ?: "me", 34.dp) }
        usable.forEach { e -> cell(cur == e.id, e.name, { onPick(e.id) }) { PersonalEmojiImage(e.id, e.name, 32.dp) } }
    }
    ClText(if (usable.isNotEmpty()) "Friends see your emoji once their app has it; everyone else sees soft droplets." else "Add a PNG, WebP or GIF to My Emojis to rain it instead of your avatar.", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 6.dp))
}


/** Desktop `ReorderChips` (SOC-025/026) as two arrows: the order here is the order on the card. Edits stay local until Save. */
@Composable
private fun ReorderArrows(index: Int, size: Int, what: String, move: (Int) -> Unit) {
    if (size < 2) return
    Row {
        for ((up, icon) in listOf(true to ClIcons.ChevronUp, false to ClIcons.ChevronDown)) {
            val to = if (up) index - 1 else index + 1
            val ok = to in 0 until size
            Box(Modifier.size(40.dp).clickable(enabled = ok) { move(to) }.semantics { contentDescription = "Move $what ${if (up) "up" else "down"}" }, contentAlignment = Alignment.Center) {
                ClIcon(icon, 18.dp, if (ok) ClHere.Colors.text else ClHere.Colors.faint.copy(alpha = 0.4f))
            }
        }
    }
}
