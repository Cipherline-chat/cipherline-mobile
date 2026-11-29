package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.ClPresenceBadge
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClPresence
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.rememberAmbientActive

// Hosts for the cosmetics art (CosmeticDecorations.kt / CosmeticEffects.kt): the avatar wrapper, the card's effect
// layer, the per-person look cache, and the motion policy.
//
// MOTION (desktop `profile-motion.css` meets the app's idle rule, design/Ambient.kt). Desktop loops a profile's
// art while its window is in front. Here every clock runs only while its page is the visible top page, the app is
// foreground and Reduce Motion is off (`rememberAmbientActive`), the time is read in the DRAW phase only (no
// recomposition per frame), and every loop is BOUNDED: it rests after [ArtMotion.seconds] of motion and is re-armed
// when the page comes back. Under Reduce Motion the art is desktop's still (each loop's base style).

/** How long art may move before it rests. List avatars rest quickly (a list of moving rings is a battery drain). */
sealed class ArtMotion(val seconds: Double) {
    /**
     * What actually plays on this phone (perf-1, core/DeviceClass.kt): a low-end phone holds a list avatar's decoration still (desktop's own
     * Reduce-Motion still), lets a card's art move for 12 s instead of 60, and runs one effect simulation at a time ([FxBudget]).
     * A normal phone is unchanged.
     */
    val playSeconds: Double get() = when (chat.cipherline.nativeapp.core.PerfTierMonitor.tier) {
        chat.cipherline.nativeapp.core.PerfTier.Full -> seconds
        chat.cipherline.nativeapp.core.PerfTier.Lite -> if (seconds <= 12.0) 0.0 else 12.0
        chat.cipherline.nativeapp.core.PerfTier.Still -> 0.0
    }
    /** Profile card / editor preview / the selected picker tile: desktop plays these continuously; we rest after a minute. */
    object Card : ArtMotion(60.0)
    /** Avatars in lists, rows, calls. */
    object Row : ArtMotion(12.0)
    /** A picker tile that is not the selected one: plays like a row avatar but only while it holds one of the few [FxBudget] tile slots (verify-fixes #5). */
    object Tile : ArtMotion(12.0)
    /** A still frame at t = 0 (picker tiles at rest — desktop plays thumbnails on hover / selection only). */
    object Rest : ArtMotion(0.0)
}

private class ArtClock(val t: State<Double>, val still: Boolean, val track: Modifier)

/**
 * Off-screen pause (desktop `ProfileEffect`: "pausing only when the window is not in front or the card is off screen"): a clock whose host
 * has scrolled out of the window stops asking for frames. The seconds already played still count against the bound, so scrolling away and
 * back never earns more motion than [ArtMotion.seconds] in total.
 */
@Composable
internal fun rememberOnScreen(): Pair<State<Boolean>, Modifier> {
    val on = remember { mutableStateOf(true) }
    val mod = Modifier.onGloballyPositioned { c ->
        val b = c.boundsInWindow(); val root = c.findRootCoordinates().size
        val vis = b.right > 0f && b.bottom > 0f && b.left < root.width && b.top < root.height
        if (on.value != vis) on.value = vis
    }
    return on to mod
}

/**
 * At most this many effect simulations (low-res bitmap programs) run at once; further ones wait for a
 * slot, holding their current frame. Two pools (profile-polish B3): full-size cards (profile, preview)
 * keep the original 2; Style-page picker TILES (88 × 64 dp, a few hundred pixels at low-res) get
 * their own 6, so the tiles on screen animate without starving the preview.
 */
internal object FxBudget {
    private val MAX get() = if (!chat.cipherline.nativeapp.core.PerfTierMonitor.tier.decorativeLoops) 1 else 2
    private val MAX_TILES get() = if (!chat.cipherline.nativeapp.core.PerfTierMonitor.tier.decorativeLoops) 3 else 6
    private var running = 0
    private var tiles = 0
    @Synchronized fun take(tile: Boolean = false): Boolean {
        if (tile) { if (tiles >= MAX_TILES) return false; tiles++; return true }
        if (running >= MAX) return false; running++; return true
    }
    @Synchronized fun release(tile: Boolean = false) { if (tile) { if (tiles > 0) tiles-- } else if (running > 0) running-- }
}

@Composable
private fun rememberArtClock(motion: ArtMotion): ArtClock {
    val reduce = LocalReduceMotion.current
    val t = remember { mutableDoubleStateOf(0.0) }
    val ran = remember { doubleArrayOf(0.0) }
    val (onScreen, track) = rememberOnScreen()
    val active = rememberAmbientActive() && motion.playSeconds > 0 && onScreen.value
    if (active) LaunchedEffect(Unit) {
        var last = 0L
        val budgeted = motion === ArtMotion.Tile
        // A picker tile waits for one of the few slots (holding its first frame meanwhile) instead of every tile animating at once.
        if (budgeted) while (!FxBudget.take(true)) kotlinx.coroutines.delay(400)
        try {
            while (ran[0] < motion.playSeconds) {
                androidx.compose.runtime.withFrameNanos { now ->
                    val dt = if (last == 0L) 0.0 else ((now - last) / 1e9).coerceAtMost(.05)
                    last = now; ran[0] += dt; t.doubleValue += dt
                }
            }
        } finally { if (budgeted) FxBudget.release(true) }
    }
    return ArtClock(t, reduce, track)
}

/** Desktop passes `compact` for the picker's / lists' small avatars: fine-detailed items draw a bolder version. */
fun compactAt(size: Dp) = size.value <= 48f

/** An avatar wearing its decoration; the art overflows the box (leave margin around it). */
@Composable
fun DecoratedAvatar(id: String, name: String, size: Dp, look: CosmeticLook, status: ClPresence? = null, modifier: Modifier = Modifier, onMobile: Boolean = false, motion: ArtMotion = ArtMotion.Card, ring: androidx.compose.ui.graphics.Color = chat.cipherline.nativeapp.design.Cl.Colors.deep,
    /** True on the profile views (page / card / member card): the picture plays. False for picker thumbnails, which stay still. */
    animate: Boolean = true) {
    Box(modifier.size(size)) {
        val deco = look.decoration?.takeIf { hasDecorationArt(it) }
        if (deco != null) DecorationCanvas(deco, look.decoOpts, look.tint, size, back = true, motion)
        androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalAvatarDecor provides null, chat.cipherline.nativeapp.design.LocalAvatarAnimates provides animate) { ClAvatar(id, name, size) }
        if (deco != null) DecorationCanvas(deco, look.decoOpts, look.tint, size, back = false, motion)
        // ui-4: the dot goes on LAST — the decoration's front layer used to paint over it ("drawn behind other UI").
        // Its ring is the colour around the avatar ([ring]: the card / page behind it), so it reads as cut into the
        // avatar, not as a darker disc sunk under the card's edge.
        // avatar-rings: the profile preview is the one place with rings (ringed dot, offline ring); lists default to NoRings.
        if (status != null) androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalPresenceStyle provides chat.cipherline.nativeapp.design.ClPresenceStyle.Ringed) {
            ClPresenceBadge(size, status, ring, onMobile = onMobile)
        }
    }
}

@Composable
private fun DecorationCanvas(id: String, opts: Opts, tint: Long?, size: Dp, back: Boolean, motion: ArtMotion) {
    if (back && !hasBackLayer(id)) return
    val clock = rememberArtClock(motion)
    val compact = compactAt(size)
    Canvas(Modifier.size(size).then(clock.track)) { drawDecorationLayer(id, opts, tint, this.size.width, back, compact, clock.t.value, clock.still) }
}

// ── Effects ─────────────────────────────────────────────────────────────────────────────────────

/** Where the avatar sits in the effect's area (dp, from its top-left), and where the banner ends. */
data class FxAnchor(val x: Float, val y: Float, val r: Float, val banner: Float)

/** One running simulation (desktop EffectCanvas): seeded, preroll, fixed program; advanced by the frame clock. */
class FxRun(val id: String, val program: FxProgram, val env: FxEnv) {
    var t = 0.0; private var low: android.graphics.Bitmap? = null
    init {
        program.init(env, rng(effectSeed(id)))
        var s = 0.0; while (s < program.preroll) { t += 1.0 / 30; program.step(t, 1.0 / 30, env); s += 1.0 / 30 }
        program.step(t, 0.0, env)
    }
    fun advance(dt: Double) { t += dt; program.step(t, dt, env) }
    /** Draw the current frame onto `c` (already scaled so 1 unit = 1 dp). Idempotent. */
    fun draw(c: android.graphics.Canvas) {
        val lr = program.lowRes
        if (lr == null) { program.draw(c, t, env); return }
        val w = kotlin.math.ceil(env.w * lr).toInt().coerceAtLeast(1); val h = kotlin.math.ceil(env.h * lr).toInt().coerceAtLeast(1)
        val b = low?.takeIf { it.width == w && it.height == h } ?: android.graphics.Bitmap.createBitmap(w, h, android.graphics.Bitmap.Config.ARGB_8888).also { low = it }
        b.eraseColor(0)
        val lc = android.graphics.Canvas(b); lc.scale(lr.toFloat(), lr.toFloat())
        program.draw(lc, t, env)
        if (program.blur > 0) boxBlur(b, program.blur)
        c.drawBitmap(b, null, android.graphics.RectF(0f, 0f, (w / lr).toFloat(), (h / lr).toFloat()), android.graphics.Paint(android.graphics.Paint.FILTER_BITMAP_FLAG))
        if (program.hasAfter) program.after(c, t, env)
    }
}

fun fxEnv(effect: String, o: Opts, tint: Long?, wDp: Double, hDp: Double, anchor: FxAnchor?, image: android.graphics.Bitmap?, stock: String): FxEnv {
    // Desktop measureAvatar fallback when the host has no card around it (a picker tile): centre on the host.
    val a = anchor ?: if (hDp < 200) FxAnchor((wDp / 2).toFloat(), (hDp / 2).toFloat(), (minOf(wDp, hDp) * .3).toFloat(), (hDp * .4).toFloat()) else FxAnchor((wDp / 2).toFloat(), 110f, 46f, 112f)
    val imageRound = (o["m"] as? String)?.startsWith("p_") != true
    return FxEnv(wDp, hDp, a.x.toDouble(), a.y.toDouble(), a.r.toDouble(), a.banner.toDouble(), itemTint(o, tint, stock), o, image, imageRound)
}

/**
 * keepsake-rain's picture (desktop `useRainImage`): `m` = `avatar` (default) is the avatar this card shows; `m` = `p_<id>` is one of the
 * owner's My Emojis, resolved ON THIS DEVICE ONLY (own library, or the received cache a friend's client delivered it into). Not held = null,
 * and the effect falls back to plain droplets. Never a fetch of anything but the avatar image the card already shows.
 */
@Composable
fun rememberKeepsakeImage(effect: String?, o: Opts, avatarId: String?): ImageBitmap? {
    if (effect != "keepsake-rain") return null
    val m = o["m"] as? String
    val emojiId = m?.takeIf { it.startsWith("p_") }
    PersonalEmojis.ensureWired()
    val v = if (emojiId != null) PersonalEmojis.version.intValue else 0
    return androidx.compose.runtime.produceState<ImageBitmap?>(null, emojiId, avatarId, v) {
        value = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) {
            val b = if (emojiId != null) PersonalEmojis.image(emojiId) else avatarId?.let { runCatching { chat.cipherline.nativeapp.core.Core.engine.profileImage(it) }.getOrNull() }
            b?.let { chat.cipherline.nativeapp.core.ImageGuard.decode(it, 2048)?.asImageBitmap() }
        }
    }.value
}

/**
 * A profile effect filling its parent (the card), over the banner and the text and composited with `screen`
 * (desktop `.pc-fx`). `anchor` = where the card's avatar is; without it the effect centres on its own box.
 * `keepsake` = keepsake-rain's picture (the owner's avatar as this card shows it).
 */
@Composable
fun ProfileEffectLayer(effect: String?, o: Opts, tint: Long?, modifier: Modifier = Modifier, anchor: FxAnchor? = null, keepsake: ImageBitmap? = null, motion: ArtMotion = ArtMotion.Card, tile: Boolean = false) {
    val factory = effect?.let { EFFECT_PROGRAMS[it] } ?: return
    var size by remember { mutableStateOf(IntSize.Zero) }
    val density = LocalDensity.current.density
    val run = remember(effect, o, tint, size, anchor, keepsake) {
        if (size.width < 2 || size.height < 2) null else {
            val p = factory()
            FxRun(effect, p, fxEnv(effect, o, tint, size.width / density.toDouble(), size.height / density.toDouble(), anchor, keepsake?.asAndroidBitmap(), p.stock))
        }
    }
    val tick = remember { mutableIntStateOf(0) }
    val (onScreen, track) = rememberOnScreen()
    val played = remember(run) { doubleArrayOf(0.0) }
    val active = rememberAmbientActive() && motion.playSeconds > 0 && onScreen.value
    if (run != null && active) LaunchedEffect(run) {
        // Bounded gentleness: only a couple of effect simulations animate at once (the preview card + one tile, not every tile), and one that
        // scrolled out of the window rests (above). A simulation that does not get a slot simply holds its current frame.
        // No slot yet: wait for one (a tile scrolled away or finished frees it) instead of freezing for good.
        while (!FxBudget.take(tile)) kotlinx.coroutines.delay(400)
        try {
            var last = 0L; var acc = 0.0
            val frameMin = 1.0 / run.program.fps - .002
            while (played[0] < motion.playSeconds) {
                androidx.compose.runtime.withFrameNanos { now ->
                    val dt = if (last == 0L) 1.0 / 60 else ((now - last) / 1e9).coerceAtMost(.05)
                    last = now; acc += dt
                    if (acc >= frameMin) { val s = acc.coerceAtMost(.05); acc = 0.0; played[0] += s; run.advance(s); tick.intValue++ }
                }
            }
        } finally { FxBudget.release(tile) }
    }
    val normal = run?.program?.normalBlend ?: false
    // Light composites onto the card with `screen` (a layer blended over what the card has drawn so far).
    Canvas(modifier.clipToBounds().onSizeChanged { size = it }.then(track)) {
        tick.intValue
        val r = run ?: return@Canvas
        drawIntoCanvas { c ->
            if (!normal) c.saveLayer(androidx.compose.ui.geometry.Rect(0f, 0f, this.size.width, this.size.height), androidx.compose.ui.graphics.Paint().apply { blendMode = BlendMode.Screen })
            val nc = c.nativeCanvas; nc.save(); nc.scale(density, density); r.draw(nc); nc.restore()
            if (!normal) c.restore()
        }
    }
}

/** The app's [chat.cipherline.nativeapp.design.AvatarDecor]: a per-person look cache (friends rows, own profile, any profile opened) drawn by the same art as the profile card. */
object AvatarDecorStore : chat.cipherline.nativeapp.design.AvatarDecor {
    private val looks = java.util.concurrent.ConcurrentHashMap<String, CosmeticLook>()
    override val generation = kotlinx.coroutines.flow.MutableStateFlow(0)
    override fun has(id: String) = hasDecorationArt(looks[id]?.decoration)
    fun put(id: String, look: CosmeticLook) { if (id.isBlank()) return; val old = looks.put(id, look); if (old != look) generation.value++ }
    fun clear(id: String) { if (looks.remove(id) != null) generation.value++ }
    fun look(id: String): CosmeticLook? = looks[id]

    /** Everyone the friends list carries (the row payload has decoration + theme + options). */
    suspend fun refreshFriends() = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
        val raw = runCatching { chat.cipherline.nativeapp.core.Core.engine.apiJson("GET", "/friends", null) }.getOrNull() ?: return@withContext
        val j = runCatching { org.json.JSONObject(raw) }.getOrNull() ?: return@withContext
        for (k in listOf("accepted", "friends")) {
            val a = j.optJSONArray(k) ?: continue
            for (i in 0 until a.length()) { val o = a.optJSONObject(i) ?: continue; put(o.optString("user_id"), CosmeticLook.of(o)) }
        }
    }
    suspend fun refreshOwn() = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
        val raw = runCatching { chat.cipherline.nativeapp.core.Core.engine.apiJson("GET", "/auth/me", null) }.getOrNull() ?: return@withContext
        val o = runCatching { org.json.JSONObject(raw) }.getOrNull() ?: return@withContext
        val id = chat.cipherline.nativeapp.core.Core.me ?: return@withContext
        put(id, CosmeticLook.of(o))
    }

    @Composable
    override fun Draw(id: String, size: Dp, back: Boolean) {
        val look = look(id) ?: return
        val deco = look.decoration ?: return
        DecorationCanvas(deco, look.decoOpts, look.tint, size, back, ArtMotion.Row)
    }
}

// ── Dev export: the same frames the desktop harness renders, written as PNGs for side-by-side sheets ─────────

/** Renders every decoration / effect variant exactly like `cn-scratch/art/harness` (same cells, same times) into `dir`. */
object CosmeticExport {
    private fun deco(cell: Int, avatar: Int, scale: Float, draw: DrawScope.() -> Unit): android.graphics.Bitmap {
        val px = (cell * scale).toInt()
        val bmp = androidx.compose.ui.graphics.ImageBitmap(px, px)
        val canvas = androidx.compose.ui.graphics.Canvas(bmp)
        androidx.compose.ui.graphics.drawscope.CanvasDrawScope().draw(androidx.compose.ui.unit.Density(scale), androidx.compose.ui.unit.LayoutDirection.Ltr, canvas, androidx.compose.ui.geometry.Size(px.toFloat(), px.toFloat()), draw)
        return bmp.asAndroidBitmap()
    }
    private fun save(b: android.graphics.Bitmap, f: java.io.File) { f.outputStream().use { b.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) } }

    fun decoration(id: String, variant: String, o: Opts, t: Double, still: Boolean, cell: Int, avatar: Int, out: java.io.File) {
        val s = 2f; val ap = avatar * s; val off = (cell * s - ap) / 2
        val b = deco(cell, avatar, s) {
            drawRect(androidx.compose.ui.graphics.Color(0xFF0B1226))
            val layer: DrawScope.(Boolean) -> Unit = { back -> translate(off, off) { drawDecorationLayer(id, o, null, ap, back, avatar <= 48, t, still) } }
            layer(true)
            drawCircle(androidx.compose.ui.graphics.Color(0xFF3A4A7A), ap / 2, androidx.compose.ui.geometry.Offset(off + ap / 2, off + ap / 2))
            val dot = Math.round(20f * avatar / 92f) * s
            val dc = androidx.compose.ui.geometry.Offset(off + ap - 3 * s - dot / 2, off + ap - 3 * s - dot / 2)
            drawCircle(androidx.compose.ui.graphics.Color(0xFF0B1226), dot / 2 + 4 * s, dc)
            layer(false)
            drawCircle(androidx.compose.ui.graphics.Color(0xFF4ADE80), dot / 2, dc)
        }
        save(b, java.io.File(out, if (variant == "compact") "${id}__compact.png" else "${id}__${variant}__${if (still) "still" else "t${(t * 1000).toInt()}"}.png"))
    }

    fun effect(id: String, variant: String, o: Opts, times: List<Int>, out: java.io.File) {
        val w = 340.0; val h = 470.0; val s = 2f
        val p = EFFECT_PROGRAMS[id]!!()
        val run = FxRun(id, p, fxEnv(id, o, null, w, h, FxAnchor(170f, 110f, 46f, 112f), null, p.stock))
        var steps = 0
        for (sec in times) {
            while (steps < sec * 60) { run.advance(1.0 / 60); steps++ }
            val card = android.graphics.Bitmap.createBitmap((w * s).toInt(), (h * s).toInt(), android.graphics.Bitmap.Config.ARGB_8888)
            val c = android.graphics.Canvas(card); c.scale(s, s)
            c.drawColor(0xFF0B1226.toInt()); c.drawRect(0f, 0f, w.toFloat(), 112f, android.graphics.Paint().apply { color = 0xFF1B2A55.toInt() })
            val fx = android.graphics.Bitmap.createBitmap(card.width, card.height, android.graphics.Bitmap.Config.ARGB_8888)
            val fc = android.graphics.Canvas(fx); fc.scale(s, s); run.draw(fc)
            c.save(); c.scale(1 / s, 1 / s)
            c.drawBitmap(fx, 0f, 0f, android.graphics.Paint().apply { if (!p.normalBlend) xfermode = android.graphics.PorterDuffXfermode(android.graphics.PorterDuff.Mode.SCREEN) })
            c.restore()
            c.drawCircle(170f, 110f, 46f, android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply { color = 0xFF3A4A7A.toInt() })
            save(card, java.io.File(out, "${id}__${variant}__t$sec.png"))
        }
    }

    /** Variants like the harness: default, then each option value with the others default (hue = 300). */
    fun variants(specs: List<OptSpec>): List<Pair<String, Opts>> {
        val out = mutableListOf<Pair<String, Opts>>("default" to emptyMap())
        for (s in specs) when (s) {
            is OptSpec.Hue -> out += "h300" to mapOf("h" to 300)
            is OptSpec.Range -> { out += "${s.key}1" to mapOf(s.key to 1); out += "${s.key}3" to mapOf(s.key to 3) }
            is OptSpec.Choice -> s.choices.indices.forEach { out += "p$it" to mapOf("p" to it) }
            is OptSpec.Colour -> s.choices.indices.forEach { out += "c$it" to mapOf("c" to it) }
            is OptSpec.Image -> {}
        }
        return out
    }

    fun all(dir: java.io.File, only: Set<String>? = null) {
        val d = java.io.File(dir, "deco").apply { mkdirs() }; val e = java.io.File(dir, "fx").apply { mkdirs() }
        for (it in DECORATIONS) {
            if (only != null && it.id !in only) continue
            for ((v, o) in variants(optionSpecs(true, it.id))) for (ms in listOf(0, 1500, 3000, 4500)) decoration(it.id, v, o, ms / 1000.0, false, 220, 92, d)
            decoration(it.id, "default", emptyMap(), 0.0, true, 220, 92, d)
            decoration(it.id, "compact", emptyMap(), 0.0, false, 90, 40, d)
        }
        for (it in EFFECTS) {
            if (only != null && it.id !in only) continue
            for ((v, o) in variants(optionSpecs(false, it.id))) runCatching { effect(it.id, v, o, listOf(2, 5), e) }.onFailure { x -> chat.cipherline.nativeapp.core.ClLog.e("CosmeticExport", "${it.id} $v", x) }
        }
        chat.cipherline.nativeapp.core.ClLog.i("CosmeticExport", "done -> $dir")
    }
}
