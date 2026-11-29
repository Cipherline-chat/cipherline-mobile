package chat.cipherline.nativeapp.design

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.PowerManager
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import chat.cipherline.nativeapp.ui.drawMarineSnow
import kotlinx.coroutines.delay
import kotlin.math.PI
import kotlin.math.min
import kotlin.math.sin
import kotlin.random.Random

// ── Settings ambience: desktop's "Descent" water column (`SeaBackdrop.tsx`, `settings-descent.css`) ─────────
//
// Desktop draws Settings over a tall gradient that pans darker as you go deeper (Surface → Twilight → Midnight →
// The Abyss), a canvas of bioluminescent motes that thin out with depth, and a coral vignette that breathes in
// only at the abyss. This is the phone version of the same three layers, drawn in ONE drawWithCache pass behind
// the page (no extra layers, no blur, no allocation per frame).
//
// Budget: the motes tick at ~30 fps (desktop FRAME_MS = 1000/30) and only while the page is the visible top page,
// the app is foreground, Reduce Motion / the app's "Background motion" switch / battery saver allow it — every
// other time the backdrop is a still gradient and asks for no frames at all. Each tick only invalidates DRAW:
// nothing recomposes or re-measures.

/** Settings > Appearance > "Background motion" (desktop's Home ambience switch; default on). */
object SeaMotion {
    const val KEY = "appearance.ambient_motion"
    var enabled by mutableStateOf(true)
}

/** The four depth zones (desktop DepthGauge ZONES). */
enum class SeaZone(val label: String, val depth: Int) {
    Surface("Surface", 0), Twilight("Twilight", 200), Midnight("Midnight", 1000), Abyss("The Abyss", 4000)
}

/** True while Android's battery saver is on (decorative motion stops). */
@Composable
fun rememberPowerSave(): Boolean {
    val context = LocalContext.current
    val pm = remember(context) { context.getSystemService(PowerManager::class.java) }
    var on by remember { mutableStateOf(pm?.isPowerSaveMode == true) }
    DisposableEffect(context) {
        val r = object : BroadcastReceiver() { override fun onReceive(c: Context?, i: Intent?) { on = pm?.isPowerSaveMode == true } }
        context.registerReceiver(r, IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED))
        onDispose { runCatching { context.unregisterReceiver(r) } }
    }
    return on
}

/** True while the settings ambience may move here. */
@Composable
fun rememberSeaActive(): Boolean = rememberAmbientActive() && SeaMotion.enabled && A11y.prefs.effects && chat.cipherline.nativeapp.core.PerfTierMonitor.tier.decorativeLoops   // (Battery Saver is part of the tier now: core/PerfTier.kt)

private val MOTE_COUNT = intArrayOf(22, 17, 10, 5)      // desktop 26/20/12/6, thinned for a phone-sized column
private val MOTE_SPEED = floatArrayOf(1f, 0.8f, 0.55f, 0.35f)
private const val MAX_MOTES = 22
private val SeaEase = CubicBezierEasing(0.45f, 0.05f, 0.2f, 1f)

/** Ticks of the shared mote clock; how many frames the sea asked for (frame-budget debug readout). */
object SeaStats { @Volatile var ticks = 0L }

private class Motes {
    val x = FloatArray(MAX_MOTES); val y = FloatArray(MAX_MOTES); val r = FloatArray(MAX_MOTES); val a = FloatArray(MAX_MOTES)
    val p = FloatArray(MAX_MOTES); val v = FloatArray(MAX_MOTES); val warm = BooleanArray(MAX_MOTES)
    var n = 0; var w = 0f; var h = 0f; var density = 1f
    private val rnd = Random(7)
    fun spawn(i: Int, atY: Float?) {
        x[i] = rnd.nextFloat() * w; y[i] = atY ?: (rnd.nextFloat() * h)
        r[i] = (0.8f + rnd.nextFloat() * 1.8f) * density; a[i] = 0.05f + rnd.nextFloat() * 0.22f
        p[i] = rnd.nextFloat() * 2f * PI.toFloat(); v[i] = 0.12f + rnd.nextFloat() * 0.3f; warm[i] = rnd.nextFloat() < 0.04f
    }
    fun ensure(size: Size, dens: Float, target: Int) {
        if (size.width != w || size.height != h) { w = size.width; h = size.height; density = dens; n = 0 }
        while (n < target) { spawn(n, null); n++ }
        if (n > target) n = target
    }
    /** [steps] = elapsed 60 Hz frames (desktop is dt-scaled, capped at 4). */
    fun step(steps: Float, speed: Float) {
        for (i in 0 until n) {
            y[i] -= v[i] * speed * steps * density
            p[i] += 0.012f * steps
            if (y[i] < -10f * density) spawn(i, h + 8f * density)
        }
    }
}

private const val SEA_RUN_MS = 30_000L

/**
 * The settings water column behind a page. [zone] = which depth this page sits at; changing it pans the gradient
 * (1100 ms, desktop's cubic-bezier(.45,.05,.2,1)) and thins the motes. Also draws the seasonal marine snow.
 */
fun Modifier.settingsSea(zone: SeaZone): Modifier = composed {
    val reduce = LocalReduceMotion.current
    val active = rememberSeaActive()
    val pan = animateFloatAsState(zone.ordinal.toFloat(), if (reduce) snap() else tween(1100, easing = SeaEase), label = "seaPan")
    val abyss = animateFloatAsState(if (zone == SeaZone.Abyss) 1f else 0f, if (reduce) snap() else tween(900), label = "seaAbyss")
    val motes = remember { Motes() }
    val tick = remember { mutableLongStateOf(0L) }
    val target = MOTE_COUNT[zone.ordinal]
    val speed = MOTE_SPEED[zone.ordinal]
    // Entrance: motes fade up with the page instead of popping in.
    val fade = remember { Animatable(if (reduce) 1f else 0f) }
    LaunchedEffect(Unit) { if (fade.value < 1f) fade.animateTo(1f, tween(600)) }
    // Bounded like every other ambient loop (design/Ambient.kt, speed-pass): the motes drift for SEA_RUN_MS after the page appears or its
    // depth changes, then hold still (nothing is drawn while nothing changes; it was ~13 frames/s for as long as Settings stayed open).
    LaunchedEffect(active, speed, zone) {
        if (!active) return@LaunchedEffect
        var last = 0L
        val begin = android.os.SystemClock.elapsedRealtime()
        while (android.os.SystemClock.elapsedRealtime() - begin < SEA_RUN_MS) {
            delay(33)                                  // ~30 fps: one frame request per tick, not one per vsync
            withFrameNanos { now ->
                val steps = if (last == 0L) 1f else min(4f, (now - last) / 16_666_667f)
                last = now
                motes.step(steps, speed)
                SeaStats.ticks++
                tick.longValue = now
            }
        }
    }
    // xfer-bg (owner: "the banner that pops up saying it's starting a transfer is invisible while in the settings screen"): the water column
    // is 2.6 page heights tall and pans UP by 0.4 page heights per zone, so in every pane below the Surface (Storage = Midnight: -0.8 h) it
    // was drawn far above the page's own top. Compose does not clip drawing to a layout's bounds, and the app's top banner slot (transfer,
    // offline, device trust: ui/ClientBlock.kt) sits ABOVE the page in the same window and is drawn first, so the sea painted over it.
    // Clip the decoration to the page.
    this.clipToBounds().drawWithCache {
        val colH = size.height * 2.6f
        // App themes: Dark keeps its sea; any other theme descends from its own panels to its ground (read here, so a
        // theme switch rebuilds this cache).
        val theme = ClTheme.palette
        val brush = if (theme.id == "dark" && theme.customId == null) Brush.verticalGradient(
            0f to Color(0xFF101830), 0.22f to Color(0xFF0C1226), 0.45f to Color(0xFF0B0F1E), 0.72f to Color(0xFF080B17), 1f to Color(0xFF05070F),
            startY = 0f, endY = colH,
        ) else Brush.verticalGradient(
            0f to theme.tokens.colorsDeep, 0.45f to theme.tokens.colorsAbyss, 1f to theme.tokens.colorsSink,
            startY = 0f, endY = colH,
        )
        val vignette = Brush.radialGradient(
            0f to Color(0x1AFF6B5E), 0.55f to Color.Transparent,
            center = Offset(size.width / 2f, size.height * 1.1f), radius = size.width * 1.2f,
        )
        onDrawBehind {
            tick.longValue                              // read in DRAW: a tick re-draws, never recomposes
            // Desktop pans the 260vh column 40vh per zone.
            translate(top = -pan.value * size.height * 0.4f) { drawRect(brush, size = Size(size.width, colH)) }
            if (abyss.value > 0f) drawRect(vignette, alpha = abyss.value)
            if (active || motes.n > 0) {
                motes.ensure(size, density, if (active) target else motes.n)
                val f = fade.value
                for (i in 0 until motes.n) {
                    val cx = motes.x[i] + sin(motes.p[i]) * 14f * density
                    val c = if (motes.warm[i]) Color(0xFFFFC94D) else Color(0xFF25E0C8)
                    drawCircle(c.copy(alpha = motes.a[i] * f), motes.r[i], Offset(cx, motes.y[i]))
                }
            }
            drawMarineSnow()
        }
    }
}

/** Desktop `.sd-cardin` / `.sd-listin`: content rises 22 dp and fades in once, staggered by [index]. */
fun Modifier.sdEnter(index: Int, stepMs: Int = 60, rise: Float = 22f): Modifier = composed {
    val reduce = LocalReduceMotion.current
    val t = remember { Animatable(if (reduce) 1f else 0f) }
    LaunchedEffect(Unit) {
        if (t.value < 1f) { delay(min(index, 6) * stepMs.toLong()); t.animateTo(1f, clSpring(Cl.Springs.Bouncy.stiffness, Cl.Springs.Bouncy.damping, Cl.Springs.Bouncy.mass)) }
    }
    graphicsLayer { val v = t.value; alpha = v.coerceIn(0f, 1f); translationY = (1f - v) * rise * density }
}

// ── Settings chrome over the water column ─────────────────────────────────────────────────────────────────

/** Loads the "Background motion" switch off the UI thread (once per Settings open). */
@Composable
fun LoadSeaMotion() {
    LaunchedEffect(Unit) {
        SeaMotion.enabled = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
            runCatching { chat.cipherline.nativeapp.core.Core.engine.setting(SeaMotion.KEY) }.getOrNull()
        } != "false"
    }
}

/**
 * The settings header: transparent (the water column shows through, no seam), back · title, and under a pane's
 * title the zone's depth readout (desktop `.sd-depth`: mono 11.5, lume — coral at the abyss — counting up to the
 * pane's depth in 620 ms ease-out cubic; instant under Reduce Motion).
 */
@Composable
fun SettingsTopBar(title: String, zone: SeaZone?, onBack: () -> Unit) {
    val reduce = LocalReduceMotion.current
    Row(
        Modifier.statusBarsPadding().fillMaxWidth().heightIn(min = Cl.Geometry.TopBar.minHeight.dp).padding(start = 6.dp, end = 8.dp, top = 4.dp, bottom = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        ClIconButton(ClIcons.Back, onBack, "Back")
        Column(Modifier.weight(1f)) {
            ClText(title, Cl.Roles.topBarTitle, ClTone.Body, maxLines = 1, modifier = Modifier.semantics { heading() })
            if (zone != null) {
                val depth = remember(zone) { Animatable(if (reduce) zone.depth.toFloat() else 0f) }
                LaunchedEffect(zone) { if (!reduce) depth.animateTo(zone.depth.toFloat(), tween(620, easing = { t -> 1f - (1f - t) * (1f - t) * (1f - t) })) }
                val d = depth.value.toInt()
                ClText(
                    "${zone.label.uppercase()} · ${if (d == 0) "0" else "−%,d".format(d)} m",
                    DepthStyle, color = if (zone == SeaZone.Abyss) Cl.Colors.flash else Cl.Colors.lume, maxLines = 1,
                    modifier = Modifier.clearAndSetSemantics { contentDescription = "${zone.label}, ${zone.depth} metres" },
                )
            }
        }
    }
}

private val DepthStyle = TextStyle(fontFamily = Cl.Fonts.mono, fontWeight = FontWeight(400), fontSize = 11.sp, lineHeight = 14.sp, letterSpacing = 0.6.sp)

/** A zone heading on the Settings list: name (caps) · depth (mono), like desktop's gauge labels. */
@Composable
fun ZoneLabel(zone: SeaZone, modifier: Modifier = Modifier) {
    Row(modifier.fillMaxWidth().semantics(mergeDescendants = true) { heading() }, verticalAlignment = Alignment.CenterVertically) {
        ClText(zone.label, Cl.Roles.sectionLabel, if (zone == SeaZone.Abyss) ClTone.Careful else ClTone.Secondary, uppercase = true, modifier = Modifier.weight(1f))
        ClText(if (zone.depth == 0) "0 m" else "−%,d m".format(zone.depth), DepthStyle, color = (if (zone == SeaZone.Abyss) Cl.Colors.flashText else Cl.Colors.lumeText).copy(alpha = if (ClTheme.palette.isLight) 1f else 0.8f))
    }
}

/** A card of navigation rows (the Settings list). */
@Composable
fun SettingsGroup(modifier: Modifier = Modifier, abyss: Boolean = false, content: @Composable () -> Unit) {
    val shape = RoundedCornerShape(20.dp)
    Column(modifier.fillMaxWidth().clip(shape).background(Cl.Colors.deep, shape).border(1.dp, if (abyss) Cl.Colors.flash.copy(alpha = 0.25f) else Cl.Colors.border, shape)) { content() }
}

/**
 * A row that opens a page: tile · title · chevron, 56 dp. Press feedback = desktop's nav hover tint (lume 6 %)
 * plus a small squeeze, springing back (none under Reduce Motion).
 */
@Composable
fun SettingsNavRow(title: String, icon: ClIconData, tone: SdTone, first: Boolean, careful: Boolean = false, chevron: Boolean = true, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val pressed by src.collectIsPressedAsState()
    val reduce = LocalReduceMotion.current
    val k by animateFloatAsState(if (pressed) 1f else 0f, if (reduce) snap() else clSpring(), label = "navPress")
    Column {
        if (!first) Box(Modifier.padding(start = 64.dp).fillMaxWidth().height(1.dp).background(Cl.Colors.border.copy(alpha = 0.5f)))
        Row(
            Modifier.fillMaxWidth().heightIn(min = 56.dp)
                .drawBehind { if (k > 0f) drawRect(Cl.Colors.lume.copy(alpha = 0.08f * k)) }
                .clFocusRing(0.dp).clickable(src, null, role = Role.Button, onClick = onClick)
                .graphicsLayer { if (!reduce) { val sc = 1f - 0.015f * k; scaleX = sc; scaleY = sc } }
                .padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            SdTile(icon, tone)
            ClText(title, Cl.Roles.rowTitle, if (careful) ClTone.Careful else ClTone.Body, modifier = Modifier.weight(1f))
            if (chevron) ClIcon(ClIcons.ChevronRight, 16.dp, Cl.Colors.faint)
        }
    }
}
