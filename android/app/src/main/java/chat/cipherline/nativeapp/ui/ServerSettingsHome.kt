package chat.cipherline.nativeapp.ui

import android.graphics.Bitmap
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.layout.layout
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.DeviceClass
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.SdSegmented
import chat.cipherline.nativeapp.design.SeaMotion
import chat.cipherline.nativeapp.design.StatusBarTone
import chat.cipherline.nativeapp.design.avatarColor
import chat.cipherline.nativeapp.design.clSpring
import chat.cipherline.nativeapp.design.popIn
import chat.cipherline.nativeapp.design.rn
import chat.cipherline.nativeapp.design.rememberAmbientActive
import chat.cipherline.nativeapp.design.rememberPowerSave
import chat.cipherline.nativeapp.design.sdEnter
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ServerFfi
import uniffi.cl_ffi.ServerOverviewFfi
import uniffi.cl_ffi.SettingsAccessFfi
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.min
import kotlin.math.sin

// srv-settings #160 (owner: "the overview tab could be on that main screen with the server name, profile and
// banner … a menu that has the other options in it"). Server Settings now OPENS on the server itself:
//
//   * a hero — the banner full-bleed under the status bar, the icon riding its lower edge, the name under it — each
//     editable in place with exactly the Overview page's rules (Manage Server; same crop / upload / remove; same
//     name filter, 2–50 characters, saved with the same `updateServer` call);
//   * behind the hero, a slow "glow field": three soft lights whose colours come from the banner (else the icon,
//     else the server's own colour) drifting for a few seconds after the page appears, then holding still;
//   * the menu — every other section (Storage, Roles, Channels, Members, Invites, Emojis, Bans, Audit Log) as a grid
//     of tiles, gated exactly as before (`serverSettingsTabVisibility`);
//   * the rest of Overview (description, default notifications, system-messages channel, IDs) under "About";
//     changes collect in a save bar that rises from the bottom while there is something to save.
//
// Motion budget (design/Ambient.kt rules + battery lane): the glow ticks at ~30 fps for GLOW_RUN_MS, only while this
// page is the visible top page, the app is foreground, Reduce Motion / "remove animations" is off, Settings >
// Appearance > Background motion is on, battery saver is off and the phone is not low-end (core/DeviceClass) —
// otherwise the lights are drawn once, still, and the page asks for no frames. Each tick invalidates DRAW only.

private const val GLOW_RUN_MS = 18_000L

/** The three hero lights: from the banner, else the icon, else the server's colour (+ the brand lume and a violet). */
@Stable
internal class GlowPalette(val a: Color, val b: Color, val c: Color)

internal object ServerGlow {
    private val cache = java.util.concurrent.ConcurrentHashMap<String, GlowPalette>()

    fun fallback(serverId: String): GlowPalette {
        val base = avatarColor(serverId)
        return GlowPalette(tune(base), Cl.Colors.lume, Color(0xFF7C6CFF))
    }

    /** Three distinct, lively colours sampled from [img] on a 12×6 grid (off the main thread; cached by [key]). */
    suspend fun fromImage(key: String, img: ImageBitmap, serverId: String): GlowPalette = cache[key] ?: withContext(Dispatchers.Default) {
        runCatching {
            var bmp = img.asAndroidBitmap()
            if (bmp.config == Bitmap.Config.HARDWARE) bmp = bmp.copy(Bitmap.Config.ARGB_8888, false)
            val hsv = FloatArray(3)
            data class S(val hue: Float, val score: Float, val color: Color)
            val samples = ArrayList<S>()
            for (r in 0 until 6) for (c in 0 until 12) {
                val p = bmp.getPixel(((c + 0.5f) / 12 * bmp.width).toInt().coerceIn(0, bmp.width - 1), ((r + 0.5f) / 6 * bmp.height).toInt().coerceIn(0, bmp.height - 1))
                android.graphics.Color.colorToHSV(p, hsv)
                // Lively = saturated AND not black; a grey banner still yields its brightest cells.
                samples += S(hsv[0], hsv[1] * 0.75f + hsv[2] * 0.35f, Color(p or (0xff shl 24)))
            }
            samples.sortByDescending { it.score }
            val picked = ArrayList<S>()
            for (s in samples) {
                if (picked.none { hueDistance(it.hue, s.hue) < 38f }) picked += s
                if (picked.size == 3) break
            }
            val fb = fallback(serverId)
            val cols = picked.map { tune(it.color) }
            GlowPalette(cols.getOrElse(0) { fb.a }, cols.getOrElse(1) { fb.b }, cols.getOrElse(2) { fb.c })
        }.getOrElse { fallback(serverId) }.also { cache[key] = it }
    }

    private fun hueDistance(a: Float, b: Float): Float { val d = kotlin.math.abs(a - b) % 360f; return if (d > 180f) 360f - d else d }

    /** A light, not a paint chip: saturation ≥ 0.45, value 0.92 — the field is drawn at low alpha over the abyss. */
    private fun tune(c: Color): Color {
        val hsv = FloatArray(3)
        android.graphics.Color.colorToHSV(android.graphics.Color.argb(255, (c.red * 255).toInt(), (c.green * 255).toInt(), (c.blue * 255).toInt()), hsv)
        hsv[1] = hsv[1].coerceAtLeast(0.45f); hsv[2] = 0.92f
        return Color(android.graphics.Color.HSVToColor(hsv))
    }
}

/** True while the hero's lights may drift (see the file header). */
@Composable
private fun rememberGlowActive(): Boolean = rememberAmbientActive() && SeaMotion.enabled && chat.cipherline.nativeapp.design.A11y.prefs.effects && chat.cipherline.nativeapp.core.PerfTierMonitor.tier.decorativeLoops

/**
 * The glow field: three radial lights in [palette] over the abyss. Positions drift on slow Lissajous paths while
 * [rememberGlowActive]; the brushes are built once per size and translated (no allocation per frame).
 */
private fun Modifier.glowField(palette: GlowPalette, clock: () -> Float): Modifier = drawWithCache {
    val w = size.width; val h = size.height
    val r = maxOf(w, h) * 0.62f
    fun light(c: Color, alpha: Float) = Brush.radialGradient(0f to c.copy(alpha = alpha), 0.45f to c.copy(alpha = alpha * 0.42f), 1f to Color.Transparent, center = Offset.Zero, radius = r)
    val foot = Brush.verticalGradient(0f to Color.Transparent, 0.62f to Color.Transparent, 1f to Cl.Colors.abyss)
    val la = light(palette.a, 0.38f); val lb = light(palette.b, 0.30f); val lc = light(palette.c, 0.25f)
    onDrawBehind {
        // Clipped to the hero: unclipped, the lights carried on below its faded foot and drew a seam there.
        clipRect {
        val t = clock()
        val k = (2f * PI.toFloat()) / 1000f
        // Periods 8 s / 10 s / 13 s: never quite repeats inside the run, so it reads as water, not a loop.
        translate(w * (0.20f + 0.16f * sin(t * k / 8f)), h * (0.30f + 0.12f * cos(t * k / 10f))) { drawCircle(la, r, Offset.Zero) }
        translate(w * (0.82f + 0.13f * cos(t * k / 10f)), h * (0.24f + 0.13f * sin(t * k / 13f))) { drawCircle(lb, r * 0.85f, Offset.Zero) }
        translate(w * (0.50f + 0.20f * sin(t * k / 13f)), h * (0.76f + 0.08f * sin(t * k / 8f))) { drawCircle(lc, r * 0.9f, Offset.Zero) }
        // …and melt into the page at the hero's foot (drawn behind the content, so it only dims the lights).
        drawRect(foot)
        }
    }
}

/** The editable Overview values, with the loaded overview as the baseline (rebased after a successful save). */
@Stable
internal class OverviewDraft(base: ServerOverviewFfi?, fallbackName: String) {
    var baseName by mutableStateOf(base?.name ?: fallbackName); private set
    var baseDescription by mutableStateOf(base?.description ?: ""); private set
    var baseLevel by mutableStateOf(base?.defaultNotificationLevel ?: "all"); private set
    var baseSystem by mutableStateOf(base?.systemChannelId); private set
    var name by mutableStateOf(baseName)
    var description by mutableStateOf(baseDescription)
    var level by mutableStateOf(baseLevel)
    var systemChannel by mutableStateOf(baseSystem)
    val dirty: Boolean get() = name.trim() != baseName || description.trim() != baseDescription || level != baseLevel || systemChannel != baseSystem
    val valid: Boolean get() = name.trim().length >= 2
    fun reset() { name = baseName; description = baseDescription; level = baseLevel; systemChannel = baseSystem }
    fun rebase() { baseName = name.trim(); baseDescription = description.trim(); baseLevel = level; baseSystem = systemChannel; name = baseName; description = baseDescription }
}

/** A menu entry: a settings section reached from the landing screen. */
internal data class SettingsTab(val id: String, val title: String, val icon: ClIconData, val visible: Boolean, val tint: Color)

@Composable
internal fun ServerSettingsHome(server: ServerFfi, access: SettingsAccessFfi, tabs: List<SettingsTab>, onOpen: (String) -> Unit, onDismiss: () -> Unit, onDirty: (Boolean) -> Unit = {}) {
    val scope = rememberCoroutineScope()
    var live by remember(server.serverId) { mutableStateOf(server) }
    LaunchedEffect(server.serverId) {
        Core.events.collect { if (it is EngineEventFfi.ServersChanged) withContext(Dispatchers.IO) { Core.engine.servers()?.firstOrNull { s -> s.serverId == server.serverId } }?.let { s -> live = s } }
    }
    val canEdit = access.overview
    // perf (small-ui): the overview is read on IO; the form exists once it is here (it seeds the fields).
    val loaded = if (canEdit) rememberIo(server.serverId) { Pair(true, Core.engine.serverOverview(server.serverId)) } else null
    val draft = remember(loaded) { loaded?.let { OverviewDraft(it.second, server.name) } }
    val layout = if (canEdit) rememberIo(server.serverId) { Core.engine.serverLayout(server.serverId) } else null
    var saving by remember { mutableStateOf(false) }
    var saveError by remember { mutableStateOf<String?>(null) }
    var uploading by remember { mutableStateOf<String?>(null) }
    var imageError by remember { mutableStateOf<String?>(null) }

    fun reloadLive() { Core.engine.servers()?.firstOrNull { it.serverId == server.serverId }?.let { live = it } }
    val media = rememberServerMediaEditor(live,
        onUploaded = { kind, bytes ->
            scope.launch {
                uploading = kind; imageError = null
                runCatching { withContext(Dispatchers.IO) { Core.engine.setServerImage(server.serverId, kind, bytes, imageMimeOf(bytes)) } }
                    .onSuccess { reloadLive(); FlowSnack.show(if (kind == "icon") "Server icon updated." else "Banner updated.") }.onFailure { imageError = it.adminMessage("Upload failed") }
                uploading = null
            }
        },
        onRemove = { kind ->
            scope.launch {
                uploading = kind; imageError = null
                runCatching { Core.engine.clearServerImage(server.serverId, kind) }
                    .onSuccess { reloadLive(); FlowSnack.show(if (kind == "icon") "Server icon removed." else "Banner removed.") }.onFailure { imageError = it.adminMessage("Couldn't remove it") }
                uploading = null
            }
        },
        onError = { imageError = it },
    )
    fun save() {
        val d = draft ?: return
        scope.launch {
            saving = true; saveError = null
            runCatching {
                Core.engine.updateServer(
                    server.serverId,
                    name = d.name.trim().takeIf { it != d.baseName },
                    description = d.description.trim().takeIf { it != d.baseDescription },
                    defaultNotificationLevel = d.level.takeIf { it != d.baseLevel },
                    systemChannelId = if (d.systemChannel != d.baseSystem) (d.systemChannel ?: "") else null,
                )
            }.onSuccess { d.rebase(); FlowSnack.show("Saved!") }.onFailure { saveError = it.adminMessage("Failed to save") }
            saving = false
        }
    }
    val dirty = draft?.dirty == true
    var leaveAsk by remember { mutableStateOf(false) }
    androidx.activity.compose.BackHandler(enabled = dirty) { leaveAsk = true }
    // Swipe-back guard (srv-settings leftovers #1). HOOK: while there are unsaved edits the opener turns this page's swipe-back
    // OFF (`PushPage(…, swipeBack = !dirty)` in ServersScreen — `PageLayer.swipeBack`, which both the current stack and the
    // gestures lane's rework read before driving a swipe or the predictive back), and the page itself turns a rightward
    // sideways drag into the same "Discard changes?" as Back ([discardOnSwipe] below). Nothing in PageStack.kt changes.
    LaunchedEffect(dirty) { onDirty(dirty) }
    androidx.compose.runtime.DisposableEffect(Unit) { onDispose { onDirty(false) } }
    val leave = { if (dirty) leaveAsk = true else onDismiss() }

    val scroll = rememberScrollState()
    val density = LocalDensity.current
    var heroPx by remember { mutableStateOf(100_000) }   // "not measured yet": the collapsed bar stays hidden until the hero is laid out
    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss).discardOnSwipe(dirty) { leaveAsk = true }) {
        Column(Modifier.fillMaxSize().verticalScroll(scroll)) {
            Hero(live, access, draft, scroll, uploading, imageError, onHeight = { heroPx = it }, onEditIcon = { media.request("icon") }, onEditBanner = { media.request("banner") })
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                if (tabs.isNotEmpty()) {
                    SectionLabel("Manage", Modifier.sdEnter(2))
                    MenuGrid(tabs, onOpen)
                }
                if (canEdit && draft != null) {
                    SectionLabel("About", Modifier.sdEnter(4).padding(top = 6.dp))
                    AboutCard(draft, layout)
                    DetailsCard(server.serverId, loaded?.second?.ownerUserId)
                }
                if (tabs.isEmpty() && !canEdit) ClText("You don't have access to this server's settings.", Cl.Roles.bodySm, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(vertical = 20.dp))
            }
            // Room for the save bar / gesture bar so the last card can scroll clear of them.
            Spacer(Modifier.windowInsetsPadding(WindowInsets.navigationBars.only(WindowInsetsSides.Bottom)).height(if (dirty) 104.dp else 28.dp))
        }
        TopChrome(live.name, scroll, heroPx, onBack = leave)
        SaveBar(dirty, draft?.valid != false, saving, uploading != null, saveError, onReset = { draft?.reset(); saveError = null }, onSave = ::save, modifier = Modifier.align(Alignment.BottomCenter))
    }
    if (leaveAsk) FlowConfirmSheet("Discard changes?", "You have unsaved changes. They will be lost if you leave.", "Discard", onConfirm = { draft?.reset(); onDismiss() }) { leaveAsk = false }
}

/**
 * While [armed]: a one-finger drag that goes clearly RIGHT (≥ 56 dp, twice as far sideways as down) asks [onSwipe] once.
 * Observes on the Main pass and consumes nothing, so the page's vertical scroll is untouched.
 */
private fun Modifier.discardOnSwipe(armed: Boolean, onSwipe: () -> Unit): Modifier = if (!armed) this else this.pointerInput(Unit) {
    val need = 56.dp.toPx()
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false)
        var dx = 0f; var dy = 0f
        while (true) {
            val ev = awaitPointerEvent()
            val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
            if (!ch.pressed || ev.changes.size > 1) break
            val d = ch.position - ch.previousPosition; dx += d.x; dy += d.y
            if (dx >= need && dx >= 2 * kotlin.math.abs(dy)) { onSwipe(); break }
            if (kotlin.math.abs(dy) > need) break
        }
    }
}

@Composable
private fun SectionLabel(text: String, modifier: Modifier = Modifier) {
    ClText(text, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = modifier.padding(start = 4.dp).semantics { heading() })
}

// ── Hero ────────────────────────────────────────────────────────────────────────────────

@Composable
private fun Hero(
    server: ServerFfi, access: SettingsAccessFfi, draft: OverviewDraft?, scroll: ScrollState, uploading: String?, imageError: String?,
    onHeight: (Int) -> Unit, onEditIcon: () -> Unit, onEditBanner: () -> Unit,
) {
    val reduce = LocalReduceMotion.current
    val canEdit = access.overview && draft != null
    // Banner / icon bitmaps (cached by ServerImages; animated ones play through ClAnimatedPicture).
    val bannerAtt = server.bannerAttachment
    var banner by remember(bannerAtt) { mutableStateOf(ServerImages.cached(bannerAtt)) }
    LaunchedEffect(bannerAtt) { if ((banner == null || chat.cipherline.nativeapp.design.AnimatedMedia.needsBytes(bannerAtt)) && bannerAtt != null) banner = ServerImages.load(server.serverId, bannerAtt, true) }
    val iconAtt = server.iconAttachment
    var palette by remember(server.serverId) { mutableStateOf(ServerGlow.fallback(server.serverId)) }
    LaunchedEffect(bannerAtt, banner, iconAtt) {
        val b = banner
        palette = when {
            b != null && bannerAtt != null -> ServerGlow.fromImage(bannerAtt, b, server.serverId)
            iconAtt != null -> (ServerImages.cached(iconAtt) ?: ServerImages.load(server.serverId, iconAtt, false))?.let { ServerGlow.fromImage(iconAtt, it, server.serverId) } ?: ServerGlow.fallback(server.serverId)
            else -> ServerGlow.fallback(server.serverId)
        }
    }
    // The glow clock: bounded, draw-only.
    val active = rememberGlowActive()
    val clock = remember { mutableLongStateOf(4_000L) }
    LaunchedEffect(active) {
        if (!active) return@LaunchedEffect
        val begin = android.os.SystemClock.elapsedRealtime()
        val from = clock.longValue
        while (android.os.SystemClock.elapsedRealtime() - begin < GLOW_RUN_MS) {
            delay(33)                                           // ~30 fps: one frame request per tick, not one per vsync
            withFrameNanos { clock.longValue = from + (android.os.SystemClock.elapsedRealtime() - begin) }
        }
    }
    // Entrance: the banner settles from a slight zoom while it fades up (none under Reduce Motion / low-end).
    val enter = remember { Animatable(if (reduce || DeviceClass.lowEnd) 1f else 0f) }
    LaunchedEffect(Unit) { if (enter.value < 1f) enter.animateTo(1f, tween(700, easing = chat.cipherline.nativeapp.design.ClEase.decelerate)) }

    // Status-bar icons read on the banner's own top strip (design/StatusBarTone.kt), like the server masthead.
    var bannerBox by remember { mutableStateOf(androidx.compose.ui.unit.IntSize.Zero) }
    var strip by remember { mutableStateOf(0) }
    var lum by remember(bannerAtt) { mutableStateOf<Float?>(null) }
    LaunchedEffect(bannerAtt, banner, bannerBox, strip) { val b = banner ?: return@LaunchedEffect; lum = StatusBarTone.topStripLuminance(bannerAtt ?: server.serverId, b, bannerBox.width, bannerBox.height, strip) }
    val underBar by remember { derivedStateOf { scroll.value < strip } }
    StatusBarTone.Request(dark = lum?.let { StatusBarTone.wantsDarkIcons(it) } == true, active = strip > 0 && underBar)

    Box(Modifier.fillMaxWidth().onSizeChanged { onHeight(it.height) }.glowField(palette) { clock.longValue.toFloat() }) {
        Column(Modifier.fillMaxWidth()) {
            // ── banner ──
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val h = (maxWidth / 2.5f).coerceAtLeast(150.dp) + 24.dp
                Box(
                    Modifier.fillMaxWidth().height(h).onSizeChanged { bannerBox = it }
                        .graphicsLayer {
                            // Parallax: the banner drifts up at half the scroll speed (draw-only; the scroll value is read here, not in composition).
                            translationY = scroll.value * 0.5f
                            val e = enter.value; alpha = e; val s = 1.06f - 0.06f * e; scaleX = s; scaleY = s
                            // The banner itself fades out (a mask, not a dark overlay), so the glow field shows through below it.
                            compositingStrategy = androidx.compose.ui.graphics.CompositingStrategy.Offscreen
                            clip = true
                        }
                        // The mask runs 2 px past the box: on a fractional height the picture's last pixel row escaped it as a bright 1 px line.
                        .drawWithContent { drawContent(); drawRect(Brush.verticalGradient(*fadeStops(0.32f), startY = 0f, endY = size.height), size = androidx.compose.ui.geometry.Size(size.width, size.height + 2f), blendMode = androidx.compose.ui.graphics.BlendMode.DstIn) },
                ) {
                    val b = banner
                    // The picture stops 2 dp short of the box: its last pixel row otherwise showed as a bright 1 px line at the foot.
                    if (b != null) chat.cipherline.nativeapp.design.ClAnimatedPicture(bannerAtt, b, Modifier.fillMaxSize().padding(bottom = 2.dp), priority = true, filterQuality = androidx.compose.ui.graphics.FilterQuality.High)
                    Spacer(Modifier.fillMaxWidth().windowInsetsTopHeight(WindowInsets.statusBars).onSizeChanged { strip = it.height })
                    // The page's own colour as the wash (Dark: near-black, Light: cream), so the words read in every theme.
                    if (uploading == "banner") Box(Modifier.fillMaxSize().background(Cl.Colors.abyss.copy(alpha = 0.72f)), contentAlignment = Alignment.Center) { ClText("Uploading banner…", Cl.Roles.label, ClTone.Body) }
                }
                // light-server-settings: the server header's chip family (ServerHeaderAction) with its word, not a black glass pill.
                // Opaque themed surface + ring, so it reads on any banner picture and on the plain glow, in every theme.
                // Aligned with the Back chip (same 56 dp row under the status bar); never wider than the space right of Back.
                if (canEdit) Box(Modifier.align(Alignment.TopEnd).statusBarsPadding().heightIn(min = 56.dp).padding(start = 64.dp, end = 8.dp), contentAlignment = Alignment.CenterEnd) {
                    ServerHeaderAction(
                        if (bannerAtt != null) ClIcons.Camera else ClIcons.Image,
                        if (bannerAtt != null) "Change or remove the server banner" else "Upload a server banner",
                        text = if (bannerAtt != null) "Banner" else "Add banner", enabled = uploading == null, onClick = onEditBanner,
                    )
                }
            }
            // ── icon · name ──
            Column(Modifier.fillMaxWidth().pullUp(56.dp).padding(start = 20.dp, end = 20.dp, bottom = 22.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                HeroIcon(server, palette, canEdit, uploading == "icon", onEditIcon)
                Spacer(Modifier.height(12.dp))
                NameBlock(server, access, draft, Modifier.sdEnter(1))
                imageError?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, align = TextAlign.Center, modifier = Modifier.padding(top = 8.dp)) }
            }
        }
    }
}

/** Draws the content [by] higher and gives that height back to the layout (a negative top margin). */
private fun Modifier.pullUp(by: androidx.compose.ui.unit.Dp): Modifier = this.then(androidx.compose.ui.Modifier.layout { m, c ->
    val p = m.measure(c); val dy = by.roundToPx()
    layout(p.width, (p.height - dy).coerceAtLeast(0)) { p.place(0, -dy) }
})

/** A DstIn mask: opaque down to [start], then a smootherstep fade to clear at the bottom (ui-4: no visible start line). */
private fun fadeStops(start: Float): Array<Pair<Float, Color>> {
    val n = 9
    return arrayOf(0f to Color.Black) + Array(n + 1) { i ->
        val f = i / n.toFloat()
        val t = f * f * f * (f * (f * 6f - 15f) + 10f)
        (start + (1f - start) * f) to Color.Black.copy(alpha = 1f - t)
    }
}

@Composable
private fun HeroIcon(server: ServerFfi, palette: GlowPalette, canEdit: Boolean, busy: Boolean, onEdit: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val pressed by src.collectIsPressedAsState()
    val reduce = LocalReduceMotion.current
    val k by animateFloatAsState(if (pressed) 1f else 0f, if (reduce) snap() else clSpring(), label = "iconPress")
    val shape = RoundedCornerShape(30.dp)
    Box(Modifier.size(112.dp).popIn(0.7f), contentAlignment = Alignment.Center) {
        // A soft halo in the banner's first colour, so the icon sits IN the light rather than on it.
        Box(Modifier.size(112.dp).drawBehind {
            drawCircle(Brush.radialGradient(0f to palette.a.copy(alpha = 0.45f), 1f to Color.Transparent, radius = size.minDimension * 0.62f), radius = size.minDimension * 0.62f)
        })
        Box(
            Modifier.size(100.dp)
                .graphicsLayer { val s = 1f - 0.05f * k; scaleX = s; scaleY = s }
                .background(Cl.Colors.abyss, shape).padding(5.dp).clip(RoundedCornerShape(26.dp))
                .then(if (canEdit) Modifier.clickable(src, null, enabled = !busy, role = Role.Button, onClick = onEdit) else Modifier)
                .semantics { contentDescription = if (!canEdit) "${server.name} icon" else if (server.iconAttachment != null) "Server icon. Change or remove" else "Upload server icon" },
        ) {
            ServerIconImage(server.serverId, server.name, server.iconAttachment, 90.dp, 26.dp)
            if (busy) Box(Modifier.fillMaxSize().background(Cl.Colors.abyss.copy(alpha = 0.72f)), contentAlignment = Alignment.Center) { ClText("Uploading…", Cl.Roles.caption, ClTone.Body) }
        }
        if (canEdit && !busy) Box(
            Modifier.align(Alignment.BottomEnd).offset(x = (-2).dp, y = (-2).dp).size(30.dp).background(Cl.Colors.lume, CircleShape).border(2.5.dp, Cl.Colors.abyss, CircleShape),
            contentAlignment = Alignment.Center,
        ) { ClIcon(ClIcons.Camera, 15.dp, Cl.Colors.onLume) }
    }
}

/** The name: big, centred; with Manage Server a pencil turns it into a field in place (desktop rules: plain text, 2–50). */
@Composable
private fun NameBlock(server: ServerFfi, access: SettingsAccessFfi, draft: OverviewDraft?, modifier: Modifier) {
    var editing by remember { mutableStateOf(false) }
    val name = draft?.name ?: server.name
    Column(modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        if (editing && draft != null) {
            NameField(draft, onDone = { if (draft.valid) editing = false })
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.End) {
                ClButton("Done", { editing = false }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost, icon = ClIcons.Check, enabled = draft.valid)
            }
        } else {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.Center) {
                // Balance the pencil so the name stays optically centred.
                if (draft != null) Spacer(Modifier.width(40.dp))
                ClText(name.trim().ifEmpty { server.name }, Cl.Roles.spaceTitle, ClTone.Body, align = TextAlign.Center, maxLines = 2,
                    modifier = Modifier.weight(1f, fill = false).semantics { heading() })
                if (draft != null) ClIconButton(ClIcons.Edit, { editing = true }, "Rename server", Modifier.padding(start = 2.dp).size(40.dp), tone = Cl.Colors.muted)
            }
            val sub = when {
                access.isOwner -> "You own this server"
                access.overview -> "You can manage this server"
                else -> null
            }
            Row(Modifier.padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (access.isOwner) ClIcon(ClIcons.Crown, 14.dp, Cl.Colors.glow)
                ClText(sub ?: "Your roles let you manage parts of it", Cl.Roles.caption, ClTone.Secondary, align = TextAlign.Center)
                if (draft?.dirty == true && draft.name.trim() != draft.baseName) ClText("· renamed", Cl.Roles.caption, ClTone.Warm)
            }
        }
    }
}

/**
 * The rename field: the house field look (ClInput), but it opens with the WHOLE name selected and the keyboard up — typing
 * replaces it, a tap puts the cursor where you want it (ClInput is String-based and opened with the cursor at the start).
 */
@Composable
private fun NameField(draft: OverviewDraft, onDone: () -> Unit) {
    var tfv by remember { mutableStateOf(androidx.compose.ui.text.input.TextFieldValue(draft.name, androidx.compose.ui.text.TextRange(0, draft.name.length))) }
    val focus = remember { androidx.compose.ui.focus.FocusRequester() }
    val keyboard = androidx.compose.ui.platform.LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) { delay(60); runCatching { focus.requestFocus() }; keyboard?.show() }
    val error = !draft.valid
    val shape = RoundedCornerShape(Cl.Controls.Input.radius.dp)
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        ClText("Server name", Cl.Roles.fieldLabel, if (error) ClTone.Careful else ClTone.Accent)
        androidx.compose.foundation.text.BasicTextField(
            tfv, { v -> val clean = uniffi.cl_ffi.plainName(v.text).take(50); tfv = if (clean == v.text) v else v.copy(text = clean, selection = androidx.compose.ui.text.TextRange(clean.length)); draft.name = clean },
            singleLine = true,
            textStyle = Cl.Roles.fieldInput.rn().copy(color = Cl.Colors.text),
            cursorBrush = androidx.compose.ui.graphics.SolidColor(Cl.Colors.lume),
            keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(imeAction = androidx.compose.ui.text.input.ImeAction.Done, capitalization = androidx.compose.ui.text.input.KeyboardCapitalization.Words),
            keyboardActions = androidx.compose.foundation.text.KeyboardActions(onDone = { onDone() }),
            modifier = Modifier.fillMaxWidth().focusRequester(focus).semantics { contentDescription = "Server name" },
            decorationBox = { inner ->
                Box(Modifier.fillMaxWidth().heightIn(min = Cl.Controls.minTouchTargetCompact.dp).background(Cl.Colors.surface, shape)
                    .border(1.dp, if (error) Cl.Colors.flash else Cl.Colors.lume, shape).padding(horizontal = Cl.Controls.Input.paddingH.dp, vertical = Cl.Controls.Input.paddingV.dp),
                    contentAlignment = Alignment.CenterStart) { inner() }
            },
        )
        ClText(if (error) "Server names need at least 2 characters" else "${draft.name.length}/50", Cl.Roles.fieldNote, if (error) ClTone.Careful else ClTone.Tertiary)
    }
}

/**
 * The page's top: the Back chip (the server header's ServerHeaderAction family: opaque themed surface + ring, so it reads
 * on any banner and in every theme; light-server-settings replaced a black disc + white arrow that was a grey blot in
 * Light); once the hero has scrolled away, a solid bar with the server's name fades in behind it. Alpha is read in the
 * draw phase only.
 */
@Composable
private fun TopChrome(name: String, scroll: ScrollState, heroPx: Int, onBack: () -> Unit) {
    val threshold = with(LocalDensity.current) { 140.dp.toPx() }
    Box(Modifier.fillMaxWidth()) {
        Column(Modifier.fillMaxWidth().graphicsLayer { alpha = ((scroll.value - (heroPx - threshold * 1.6f)) / threshold).coerceIn(0f, 1f) }.background(Cl.Colors.abyss)) {
            Spacer(Modifier.fillMaxWidth().windowInsetsTopHeight(WindowInsets.statusBars))
            Spacer(Modifier.fillMaxWidth().height(56.dp))
            Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
        }
        Row(Modifier.statusBarsPadding().fillMaxWidth().heightIn(min = 56.dp).padding(start = 8.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            ServerHeaderAction(ClIcons.Back, "Back", onClick = onBack)
            ClText(name, Cl.Roles.topBarTitle, ClTone.Body, maxLines = 1, modifier = Modifier.weight(1f).padding(start = 8.dp)
                .graphicsLayer { alpha = ((scroll.value - (heroPx - threshold)) / (threshold * 0.6f)).coerceIn(0f, 1f) })
        }
    }
}

// ── Menu ────────────────────────────────────────────────────────────────────────────────

@Composable
private fun MenuGrid(tabs: List<SettingsTab>, onOpen: (String) -> Unit) {
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        // Two columns while a tile can hold its title at this font size; one column on a narrow phone at a big font.
        val fs = LocalDensity.current.fontScale
        // 150 dp leaves the title ~85 dp beside its icon: "Channels" / "Audit Log" broke mid-word ("Channel s") at 133 dp on a small phone.
        val cols = if ((maxWidth - 10.dp) / 2 / fs < 150.dp) 1 else 2
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            tabs.chunked(cols).forEachIndexed { r, row ->
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    row.forEachIndexed { c, t -> MenuTile(t, r * cols + c, Modifier.weight(1f)) { onOpen(t.id) } }
                    // A lone last tile spans the row (balanced) — only when the grid has two columns.
                }
            }
        }
    }
}

@Composable
private fun MenuTile(t: SettingsTab, index: Int, modifier: Modifier, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val pressed by src.collectIsPressedAsState()
    val reduce = LocalReduceMotion.current
    val k by animateFloatAsState(if (pressed) 1f else 0f, if (reduce) snap() else clSpring(), label = "tilePress")
    val shape = RoundedCornerShape(18.dp)
    Row(
        modifier.sdEnter(3 + index, stepMs = 45).heightIn(min = 64.dp)
            .graphicsLayer { if (!reduce) { val s = 1f - 0.04f * k; scaleX = s; scaleY = s } }
            .clip(shape)
            .drawBehind {
                drawRect(Cl.Colors.deep)
                // Press = the tile lights up in its own colour from the icon outwards.
                drawCircle(Brush.radialGradient(0f to t.tint.copy(alpha = 0.10f + 0.16f * k), 1f to Color.Transparent, center = Offset(size.height * 0.62f, size.height / 2), radius = size.width * 0.9f),
                    radius = size.width * 0.9f, center = Offset(size.height * 0.62f, size.height / 2))
            }
            .border(1.dp, lerp(Cl.Colors.border, t.tint.copy(alpha = 0.55f), k), shape)
            .clickable(src, null, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = t.title }
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        val tileShape = RoundedCornerShape(11.dp)
        Box(Modifier.size(38.dp).background(t.tint.copy(alpha = 0.13f), tileShape).border(1.dp, t.tint.copy(alpha = 0.28f), tileShape), contentAlignment = Alignment.Center) {
            ClIcon(t.icon, 18.dp, t.tint)
        }
        ClText(t.title, Cl.Roles.rowTitle, ClTone.Body, maxLines = 1, modifier = Modifier.weight(1f))
    }
}

// ── About (the rest of Overview) ────────────────────────────────────────────────────────

@Composable
private fun AboutCard(d: OverviewDraft, layout: uniffi.cl_ffi.ServerLayoutFfi?) {
    AdminCard(modifier = Modifier.sdEnter(5)) {
        SubHead("Description")
        ClInput(d.description, { d.description = it.take(1000) }, placeholder = "Tell people what this server is about. Shown in the invite preview and server panel.", helper = "${d.description.length}/1000")
        Spacer(Modifier.height(6.dp))
        SubHead("Default notifications", "What new members get when they join. Each member can change it for themselves.")
        SdSegmented(listOf("All Messages", "@Mentions Only"), if (d.level == "mentions") 1 else 0, { d.level = if (it == 1) "mentions" else "all" }, "Default notifications")
        Spacer(Modifier.height(6.dp))
        SubHead("System messages channel", "Joins, leaves, kicks and bans are posted here. None turns them off.")
        ChannelPickerField("System messages channel", layout, d.systemChannel, "None — system messages disabled", filter = { it.kind == "text" }, onPick = { d.systemChannel = it }, modifier = Modifier.fillMaxWidth())
    }
}

@Composable
private fun SubHead(title: String, info: String? = null) {
    Row(Modifier.fillMaxWidth().heightIn(min = 24.dp), verticalAlignment = Alignment.CenterVertically) {
        ClText(title, Cl.Roles.fieldLabel, ClTone.Secondary)
        if (info != null) chat.cipherline.nativeapp.design.SdInfoButton(title, info)
    }
}

@Composable
private fun DetailsCard(serverId: String, owner: String?) {
    AdminCard(modifier = Modifier.sdEnter(6)) {
        SubHead("Server ID")
        ClText(serverId, Cl.Roles.monoSm, ClTone.Tertiary)
        if (owner != null) {
            Spacer(Modifier.height(4.dp))
            SubHead("Owner")
            ClText(owner, Cl.Roles.monoSm, ClTone.Tertiary)
        }
        ClText("The icon and banner are encrypted.", Cl.Roles.caption, ClTone.Secondary, modifier = Modifier.padding(top = 6.dp))
    }
}

// ── Save bar ────────────────────────────────────────────────────────────────────────────

@Composable
private fun SaveBar(dirty: Boolean, valid: Boolean, saving: Boolean, uploading: Boolean, error: String?, onReset: () -> Unit, onSave: () -> Unit, modifier: Modifier) {
    val reduce = LocalReduceMotion.current
    AnimatedVisibility(
        dirty, modifier.windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars).only(WindowInsetsSides.Bottom)),
        enter = if (reduce) fadeIn() else slideInVertically(clSpring()) { it } + fadeIn(),
        exit = if (reduce) fadeOut() else slideOutVertically(tween(180)) { it } + fadeOut(tween(180)),
        label = "saveBar",
    ) {
        val shape = RoundedCornerShape(20.dp)
        Column(
            Modifier.padding(horizontal = 12.dp, vertical = 10.dp).fillMaxWidth()
                .background(Cl.Colors.raise, shape).border(1.dp, Cl.Colors.lume.copy(alpha = 0.35f), shape)
                .padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClText(if (!valid) "Server names need at least 2 characters" else "Unsaved changes", Cl.Roles.label, if (valid) ClTone.Warm else ClTone.Careful, maxLines = 2, modifier = Modifier.weight(1f))
                ClButton("Reset", onReset, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !saving)
                ClButton(if (saving) "Saving…" else "Save", onSave, size = ClButtonSize.Sm, enabled = valid && !saving && !uploading, loading = saving)
            }
            error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful, modifier = Modifier.padding(top = 4.dp, end = 8.dp)) }
        }
    }
}
