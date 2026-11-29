package chat.cipherline.nativeapp.ui.onboarding

import android.content.Context
import android.graphics.Paint
import android.graphics.RadialGradient
import android.graphics.Shader
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClEase
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.SeaMotion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.random.Random

// ── Motion: calm mode and the phone's tilt ─────────────────────────────────────────────────────────────────

/**
 * Calm = no tilt reaction, no idle life, a short fade instead of the assembly: the OS "remove animations"
 * (Reduce Motion) OR the app's own Settings → Appearance → "Background motion" switch being off.
 */
@Composable
fun rememberCalmMotion(): Boolean {
    val reduce = LocalReduceMotion.current
    var bgOff by remember { mutableStateOf(!SeaMotion.enabled) }
    LaunchedEffect(Unit) {
        bgOff = withContext(Dispatchers.IO) { runCatching { Core.engine.setting(SeaMotion.KEY) }.getOrNull() } == "false"
    }
    return reduce || bgOff
}

/**
 * The raw device rotation since the step appeared, in radians about the screen's axes (see [KeyTilt]).
 * Written by the sensor thread, read once per frame; nothing here recomposes.
 */
class TiltSource {
    @Volatile var rawX = 0f
    @Volatile var rawY = 0f
    /** Which sensor feeds it ("game-rotation" / "gyroscope" / "accelerometer" / "none"), for the debug log. */
    @Volatile var kind = "none"
}

/**
 * Listens to the phone's motion ONLY while [enabled] and the app is resumed: TYPE_GAME_ROTATION_VECTOR
 * (gyro + accelerometer fusion, no compass, no drift), else the raw gyroscope (integrated; the recentre
 * in [KeyTilt] eats its drift), else accelerometer tilt, else nothing (the sculpture simply holds still).
 * None of these needs a permission. Unregistered on pause and when the step leaves.
 */
@Composable
fun rememberTiltSource(enabled: Boolean): TiltSource {
    val source = remember { TiltSource() }
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    DisposableEffect(enabled, owner) {
        if (!enabled) { source.rawX = 0f; source.rawY = 0f; return@DisposableEffect onDispose {} }
        val sm = context.getSystemService(Context.SENSOR_SERVICE) as? SensorManager
        val game = sm?.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR)
        val gyro = sm?.getDefaultSensor(Sensor.TYPE_GYROSCOPE)
        val accel = sm?.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)
        val sensor = game ?: gyro ?: accel
        source.kind = when (sensor) { null -> "none"; game -> "game-rotation"; gyro -> "gyroscope"; else -> "accelerometer" }
        val rot = FloatArray(9); val ref = FloatArray(9); val change = FloatArray(3)
        var haveRef = false; var lastNs = 0L; var refX = 0f; var refY = 0f
        val listener = object : SensorEventListener {
            override fun onAccuracyChanged(s: Sensor?, accuracy: Int) {}
            override fun onSensorChanged(e: SensorEvent) {
                when (e.sensor.type) {
                    Sensor.TYPE_GAME_ROTATION_VECTOR -> {
                        SensorManager.getRotationMatrixFromVector(rot, e.values)
                        if (!haveRef) { rot.copyInto(ref); haveRef = true }
                        // [z, x, y] rotation from the pose when the step appeared to now.
                        SensorManager.getAngleChange(change, rot, ref)
                        source.rawX = change[2]; source.rawY = -change[1]
                    }
                    Sensor.TYPE_GYROSCOPE -> {
                        if (lastNs != 0L) {
                            val dt = ((e.timestamp - lastNs) / 1e9f).coerceIn(0f, 0.1f)
                            source.rawX += e.values[1] * dt; source.rawY -= e.values[0] * dt
                        }
                        lastNs = e.timestamp
                    }
                    else -> {
                        val gx = e.values[0]; val gy = e.values[1]; val gz = e.values[2]
                        val ax = atan2(-gx, sqrt(gy * gy + gz * gz)); val ay = atan2(gy, gz)
                        if (!haveRef) { refX = ax; refY = ay; haveRef = true }
                        source.rawX = -(ax - refX); source.rawY = -(ay - refY)
                    }
                }
            }
        }
        fun register() { if (sensor != null) sm?.registerListener(listener, sensor, SensorManager.SENSOR_DELAY_GAME) }
        fun unregister() { sm?.unregisterListener(listener); lastNs = 0L }
        val obs = LifecycleEventObserver { _, ev ->
            when (ev) { Lifecycle.Event.ON_RESUME -> register(); Lifecycle.Event.ON_PAUSE -> unregister(); else -> {} }
        }
        if (owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) register()
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs); unregister() }
    }
    return source
}

/** The filtered pose + a frame tick. Read [frame] inside a draw lambda: each frame then only redraws. */
class TiltPose {
    var state = TiltState.ZERO
    /** Seconds since this pose started ticking (the animation clock). */
    var t = 0f
    val frame: MutableState<Long> = mutableStateOf(0L)
}

/**
 * Drives [TiltPose] once per display frame while [running]: steps [KeyTilt] with the sensor's raw pose
 * and advances the clock. Stops asking for frames when [running] goes false (calm, settled, left).
 */
@Composable
fun rememberTiltPose(source: TiltSource, calm: Boolean, running: Boolean): TiltPose {
    val pose = remember { TiltPose() }
    LaunchedEffect(calm, running) {
        if (!running) return@LaunchedEffect
        var last = 0L
        while (isActive) {
            withFrameNanos { now ->
                val dtMs = if (last == 0L) 16f else (now - last) / 1e6f
                last = now
                pose.t += dtMs.coerceAtMost(100f) / 1000f
                pose.state = KeyTilt.step(pose.state, source.rawX, source.rawY, dtMs, calm)
                pose.frame.value = now
            }
        }
    }
    return pose
}

// ── The dot cloud ──────────────────────────────────────────────────────────────────────────────────────

private const val K_SHELL = 0
private const val K_KEY = 1
private const val K_CORE = 2
private const val K_SAT_A = 3
private const val K_SAT_B = 4
private const val K_TETHER_A = 5
private const val K_TETHER_B = 6
private const val K_SPARK = 7

/** World radius of the lattice shell (the cloud fits in ~1.3). */
private const val SHELL_R = 0.64f
private const val ORBIT_R = 1.10f
/** The key's size inside the shell (desktop's key nearly fills it). */
private const val KEY_SCALE = 1.22f
/** The two friend-visible settings' orbit angles (rad, y up): read receipts upper left, on mobile upper right. */
private const val SAT_A_ANGLE = 2.3f
private const val SAT_B_ANGLE = 0.75f

/**
 * Every dot of the sculpture, built once: its formed position, where it flies in from, when it starts,
 * and a twinkle phase. A gold key of ~260 dots inside a teal lattice sphere, a pearl core, two
 * satellites for the toggles, and a few loose sparks. Deterministic (same picture every time).
 */
internal class KeyCloud(seed: Int = 11) {
    val n: Int
    val kind: IntArray
    val x: FloatArray; val y: FloatArray; val z: FloatArray
    val sx: FloatArray; val sy: FloatArray; val sz: FloatArray
    val delay: FloatArray; val phase: FloatArray; val tone: FloatArray

    init {
        val r = Random(seed)
        val pts = ArrayList<FloatArray>(900)   // kind, x, y, z, tone
        fun add(k: Int, px: Float, py: Float, pz: Float, t: Float) { pts += floatArrayOf(k.toFloat(), px, py, pz, t) }
        // The lattice: 12 meridians + 5 rings, a sealed shell (desktop scenes.lattice).
        repeat(420) {
            val (px, py, pz) = if (r.nextFloat() < 0.64f) {
                val a = (r.nextInt(12) / 12f) * 2f * PI.toFloat(); val ph = r.nextFloat() * PI.toFloat()
                Triple(sin(ph) * cos(a), cos(ph), sin(ph) * sin(a))
            } else {
                val ph = ((r.nextInt(5) + 1) / 6f) * PI.toFloat(); val a = r.nextFloat() * 2f * PI.toFloat()
                Triple(sin(ph) * cos(a), cos(ph), sin(ph) * sin(a))
            }
            add(K_SHELL, px * SHELL_R, py * SHELL_R, pz * SHELL_R, 0.55f + r.nextFloat() * 0.45f)
        }
        // The key (desktop shapes.keyGlyph): a round bow, the shaft, two teeth. Sampled over its area.
        var kept = 0
        while (kept < 340) {
            val px = -0.40f + r.nextFloat() * 0.80f; val py = -0.20f + r.nextFloat() * 0.36f
            if (inKey(px, py)) { add(K_KEY, px * KEY_SCALE, py * KEY_SCALE, (r.nextFloat() - 0.5f) * 0.07f, r.nextFloat()); kept++ }
        }
        // The pearl core: a dim glow of dots around the key.
        repeat(70) {
            val u = r.nextFloat(); val v = r.nextFloat(); val w = Math.cbrt(r.nextDouble()).toFloat() * 0.40f
            val th = 2f * PI.toFloat() * u; val ph = kotlin.math.acos(2f * v - 1f)
            add(K_CORE, w * sin(ph) * cos(th), w * cos(ph), w * sin(ph) * sin(th), 0.4f + r.nextFloat() * 0.6f)
        }
        // Satellites (a small ball each) and their dashed tethers, placed in unit form; the draw moves them.
        // Each satellite: a little ring of dots round a bright seed (a lit "eye"), not a blob.
        for (k in intArrayOf(K_SAT_A, K_SAT_B)) repeat(34) { i ->
            val a = r.nextFloat() * 2f * PI.toFloat()
            val rr = if (i < 24) 0.085f + (r.nextFloat() - 0.5f) * 0.01f else sqrt(r.nextFloat()) * 0.03f
            add(k, cos(a) * rr, sin(a) * rr, (r.nextFloat() - 0.5f) * 0.03f, if (i < 24) 0.55f + r.nextFloat() * 0.3f else 1f)
        }
        for (k in intArrayOf(K_TETHER_A, K_TETHER_B)) repeat(20) { i ->
            val t = (i / 20f) + r.nextFloat() * 0.02f
            add(k, t, 0f, 0f, 0.6f + r.nextFloat() * 0.4f)
        }
        // Sparks: a few loose motes around it all, for depth.
        repeat(46) {
            val a = r.nextFloat() * 2f * PI.toFloat(); val rr = 0.85f + r.nextFloat() * 0.5f
            add(K_SPARK, cos(a) * rr * 1.25f, sin(a) * rr * 0.85f, (r.nextFloat() - 0.5f) * 1.6f, 0.3f + r.nextFloat() * 0.7f)
        }
        n = pts.size
        kind = IntArray(n); x = FloatArray(n); y = FloatArray(n); z = FloatArray(n)
        sx = FloatArray(n); sy = FloatArray(n); sz = FloatArray(n); delay = FloatArray(n); phase = FloatArray(n); tone = FloatArray(n)
        for (i in 0 until n) {
            val p = pts[i]; val k = p[0].toInt()
            kind[i] = k; x[i] = p[1]; y[i] = p[2]; z[i] = p[3]; tone[i] = p[4]
            phase[i] = r.nextFloat() * 2f * PI.toFloat()
            // Fly-in start: the shell and sparks gather from a wide burst; the key condenses from a
            // loose swirl around the centre (it waits there until the keys really exist).
            val a = r.nextFloat() * 2f * PI.toFloat(); val b = kotlin.math.acos(2f * r.nextFloat() - 1f)
            val far = if (k == K_KEY || k == K_CORE) 0.55f + r.nextFloat() * 0.35f else 1.9f + r.nextFloat() * 0.8f
            sx[i] = far * sin(b) * cos(a); sy[i] = far * cos(b); sz[i] = far * sin(b) * sin(a) * 0.6f
            delay[i] = when (k) {
                K_SHELL -> 0.05f + (atan2(y[i], x[i]) / (2f * PI.toFloat()) + 0.5f) * 0.35f + r.nextFloat() * 0.12f
                K_SPARK -> r.nextFloat() * 0.5f
                K_KEY -> ((x[i] / KEY_SCALE + 0.4f) / 0.8f) * 0.32f + r.nextFloat() * 0.08f   // left to right: bow, shaft, teeth
                K_CORE -> r.nextFloat() * 0.25f
                else -> 0.3f + r.nextFloat() * 0.25f
            }
        }
    }

    companion object {
        /** The key outline (world units, y up): bow ring centred at (-0.21, 0), shaft, two teeth below. */
        fun inKey(px: Float, py: Float): Boolean {
            val dx = px + 0.21f; val d = sqrt(dx * dx + py * py)
            if (d in 0.072f..0.155f) return true
            if (px in -0.07f..0.36f && abs(py) < 0.036f) return true
            if (px in 0.215f..0.255f && py in -0.115f..0f) return true
            if (px in 0.30f..0.34f && py in -0.15f..0f) return true
            return false
        }
    }
}

/** Ease-out with a slight overshoot (the dots land a touch past their spot and settle back). */
internal fun easeOutBack(t: Float, s: Float = 1.25f): Float {
    val p = t.coerceIn(0f, 1f) - 1f
    return 1f + p * p * ((s + 1f) * p + s)
}

internal fun smooth01(t: Float): Float { val c = t.coerceIn(0f, 1f); return c * c * (3f - 2f * c) }

/**
 * Draws a [KeyCloud]: projects every dot (idle spin, the tilt's scene turn, perspective), buckets the dots
 * by depth / brightness so one drawPoints call draws each bucket, and lays on the bloom. No allocation per
 * frame — every buffer lives here.
 */
internal class KeyRenderer(private val cloud: KeyCloud) {
    private val buckets = 6
    private val groups = 8
    private val buf = Array(groups * buckets) { FloatArray(cloud.n * 2) }
    private val cnt = IntArray(groups * buckets)
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { strokeCap = Paint.Cap.ROUND; style = Paint.Style.STROKE }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private var haloR = -1f
    private var haloShader: Shader? = null
    private var goldShader: Shader? = null

    class Frame {
        var assemble = 1f        // 0..1 timeline of the fly-in (seconds are applied by the caller)
        var tSec = 0f            // seconds since the step appeared
        var keyStart = 0f        // seconds at which the key may condense (= when the keys exist)
        var keyReady = false
        var sealAge = -1f        // seconds since the seal beat (or <0 before it)
        var calm = false
        var fade = 1f            // calm-mode fade-in, 0..1
        var satA = 1f; var satB = 1f
        var pose = TiltState.ZERO
        var keyOnly = false      // the ending's small key: just the key and its core
    }

    fun draw(scope: DrawScope, f: Frame) = with(scope) {
        val w = size.width; val h = size.height
        val cx = w / 2f; val cy = h / 2f
        val scale = minOf(w, h * 1.05f) / 2f / (if (f.keyOnly) 0.58f * KEY_SCALE else 1.2f)
        val dens = density
        java.util.Arrays.fill(cnt, 0)

        val spin = if (f.calm) 0.35f else f.tSec * 0.16f          // the shell turns slowly once formed
        val sway = if (f.calm) 0f else sin(f.tSec * 0.7f) * 0.10f  // the key breathes side to side
        val yaw = KeyTilt.sceneYaw(f.pose); val pitch = KeyTilt.scenePitch(f.pose) + 0.18f
        val cyw = cos(yaw); val syw = sin(yaw); val cp = cos(pitch); val sp = sin(pitch)
        val cs = cos(spin); val ss = sin(spin); val ck = cos(sway + yaw * 0.6f); val sk = sin(sway + yaw * 0.6f)
        // The light: a highlight sliding across the key with the tilt (and slowly on its own).
        val lx = KeyTilt.lightX(f.pose) + (if (f.calm) -0.1f else sin(f.tSec * 0.45f) * 0.16f)
        val ly = KeyTilt.lightY(f.pose) + 0.06f
        val seal = if (f.sealAge >= 0f) exp(-f.sealAge * 2.6f) else 0f
        val shellBreath = 1f + seal * 0.06f

        val satAx = cos(SAT_A_ANGLE); val satAy = sin(SAT_A_ANGLE); val satBx = cos(SAT_B_ANGLE); val satBy = sin(SAT_B_ANGLE)
        for (i in 0 until cloud.n) {
            val k = cloud.kind[i]
            if (f.keyOnly && k != K_KEY && k != K_CORE) continue
            var px = cloud.x[i]; var py = cloud.y[i]; var pz = cloud.z[i]
            var alpha = 1f
            when (k) {
                K_SHELL -> { val rx = px * cs + pz * ss; val rz = -px * ss + pz * cs; px = rx * shellBreath; pz = rz * shellBreath; py *= shellBreath }
                K_KEY, K_CORE -> { val rx = px * ck + pz * sk; val rz = -px * sk + pz * ck; px = rx; pz = rz }
                K_SAT_A, K_SAT_B -> {
                    val t = if (k == K_SAT_A) f.satA else f.satB
                    val ax = if (k == K_SAT_A) satAx else satBx; val ay = if (k == K_SAT_A) satAy else satBy
                    val out = 0.34f + (ORBIT_R - 0.34f) * t
                    val bob = if (f.calm) 0f else sin(f.tSec * 1.3f + ax * 3f) * 0.025f
                    px = ax * out + px * (0.55f + 0.45f * t); py = ay * out * 0.92f + py * (0.55f + 0.45f * t) + bob; pz += 0.12f
                    alpha = 0.35f + 0.65f * t
                }
                K_TETHER_A, K_TETHER_B -> {
                    val t = if (k == K_TETHER_A) f.satA else f.satB
                    if (t < 0.02f) continue
                    val ax = if (k == K_TETHER_A) satAx else satBx; val ay = if (k == K_TETHER_A) satAy else satBy
                    val r0 = SHELL_R + 0.06f; val r1 = ORBIT_R - 0.12f
                    val rr = r0 + (r1 - r0) * cloud.x[i] * t
                    px = ax * rr; py = ay * rr * 0.92f; pz = 0.08f
                    alpha = t * 0.7f
                }
                K_SPARK -> { val a = f.tSec * 0.05f; val rx = px * cos(a) - pz * sin(a); pz = px * sin(a) + pz * cos(a); px = rx; py += if (f.calm) 0f else sin(f.tSec * 0.5f + cloud.phase[i]) * 0.03f }
            }
            // The fly-in: from the burst / swirl to the formed spot, staggered, with a light overshoot and an arc.
            var p: Float
            if (f.calm) p = 1f
            else if (k == K_KEY || k == K_CORE) {
                if (!f.keyReady) {
                    // Keys not there yet: the key's dots circle loosely in the middle, never forming.
                    val a = f.tSec * 1.6f + cloud.phase[i]
                    val r0 = 0.25f + 0.25f * cloud.tone[i]
                    px = cos(a) * r0; py = sin(a * 1.3f) * r0 * 0.6f; pz = sin(a) * r0 * 0.5f
                    p = 2f
                } else p = ((f.tSec - f.keyStart - cloud.delay[i]) / 0.75f).coerceIn(0f, 1f)
            } else p = ((f.tSec - cloud.delay[i]) / 1.05f).coerceIn(0f, 1f)
            if (p < 1f) {
                val e = easeOutBack(p)
                var bx = cloud.sx[i]; var by = cloud.sy[i]; var bz = cloud.sz[i]
                if (k == K_KEY || k == K_CORE) {   // condense from the swirl the waiting dots were in
                    val a = f.keyStart * 1.6f + cloud.phase[i]; val r0 = 0.25f + 0.25f * cloud.tone[i]
                    bx = cos(a) * r0; by = sin(a * 1.3f) * r0 * 0.6f; bz = sin(a) * r0 * 0.5f
                }
                val arc = sin(p * PI.toFloat()) * 0.35f
                px = bx + (px - bx) * e - by * arc * 0.5f
                py = by + (py - by) * e + bx * arc * 0.5f
                pz = bz + (pz - bz) * e
                alpha *= smooth01(p * 2.5f)
            }
            if (p > 1.5f) alpha *= 0.55f
            if (f.calm && !f.keyReady && (k == K_KEY || k == K_CORE)) alpha *= 0.4f
            // The scene turn from the tilt (yaw about y, then pitch about x): nearer dots move further.
            val x1 = px * cyw + pz * syw; val z1 = -px * syw + pz * cyw
            val y2 = py * cp - z1 * sp; val z2 = py * sp + z1 * cp
            val persp = 3.4f / (3.4f - z2)
            val sxp = cx + x1 * scale * persp; val syp = cy - y2 * scale * persp
            // Depth 0 (back) .. 1 (front).
            val depth = ((z2 / 1.3f) + 1f) / 2f
            var level: Int
            var g = k
            if (k == K_KEY) {
                val dx = px - lx; val dy = py - ly
                val spec = exp(-(dx * dx * 14f + dy * dy * 26f))
                val bright = (0.32f + 0.38f * cloud.tone[i] + spec * 0.62f + seal * 0.6f) * alpha
                level = (bright * buckets / 1.3f).toInt().coerceIn(0, buckets - 1)
            } else {
                if (k == K_TETHER_B) g = K_TETHER_A
                if (k == K_SAT_B) g = K_SAT_A
                val twinkle = if (f.calm || k != K_SHELL && k != K_SPARK) 1f else 0.75f + 0.25f * sin(f.tSec * 2.1f + cloud.phase[i] * 3f)
                val v = depth * 0.8f + 0.2f * alpha * twinkle * cloud.tone[i]
                level = (v * alpha * twinkle * buckets).toInt().coerceIn(0, buckets - 1)
                if (alpha < 0.05f) continue
            }
            val bi = g * buckets + level
            val c = cnt[bi]; buf[bi][c] = sxp; buf[bi][c + 1] = syp; cnt[bi] = c + 2
        }

        drawIntoCanvas { canvas ->
            val nc = canvas.nativeCanvas
            val fade = f.fade
            // Halo behind the sphere, gold bloom behind the key (it follows the light).
            if (haloR != scale) {
                haloR = scale
                haloShader = RadialGradient(0f, 0f, scale * 1.05f, intArrayOf(Cl.Colors.lume.copy(alpha = 0.13f).toArgb(), Cl.Colors.lume.copy(alpha = 0.04f).toArgb(), 0), floatArrayOf(0f, 0.6f, 1f), Shader.TileMode.CLAMP)
                goldShader = RadialGradient(0f, 0f, scale * 0.55f, intArrayOf(Cl.Colors.glow.copy(alpha = 0.30f).toArgb(), Cl.Colors.glow.copy(alpha = 0.07f).toArgb(), 0), floatArrayOf(0f, 0.5f, 1f), Shader.TileMode.CLAMP)
            }
            val formed = if (f.calm) 1f else smooth01((f.tSec - 0.2f) / 1.2f)
            if (!f.keyOnly) {
                fill.shader = haloShader; fill.alpha = (255 * fade * formed).toInt()
                nc.drawCircle(cx, cy, scale * 1.05f, fill)
            }
            val keyFormed = if (f.calm) (if (f.keyReady) 1f else 0.4f) else if (!f.keyReady) 0.25f else smooth01((f.tSec - f.keyStart - 0.2f) / 0.8f)
            fill.shader = goldShader; fill.alpha = (255 * fade * (0.35f + 0.65f * keyFormed) * (1f + seal * 0.8f)).coerceAtMost(255f).toInt()
            val gx = cx + lx * scale * 0.5f; val gy = cy - ly * scale * 0.5f
            nc.save(); nc.translate(gx, gy); nc.drawCircle(0f, 0f, scale * 0.55f, fill); nc.restore()
            fill.shader = null

            fun pass(group: Int, color: Color, from: Int, to: Int, minDp: Float, maxDp: Float, minA: Float, maxA: Float, bloom: Boolean = false) {
                for (lv in from..to) {
                    val bi = group * buckets + lv; val c = cnt[bi]; if (c == 0) continue
                    val q = lv / (buckets - 1f)
                    val a = (minA + (maxA - minA) * q) * fade
                    val r = (minDp + (maxDp - minDp) * q) * dens
                    if (bloom) { paint.color = color.copy(alpha = (a * 0.08f).coerceIn(0f, 1f)).toArgb(); paint.strokeWidth = r * 4.2f; nc.drawPoints(buf[bi], 0, c, paint) }
                    paint.color = color.copy(alpha = a.coerceIn(0f, 1f)).toArgb(); paint.strokeWidth = r * 2f
                    nc.drawPoints(buf[bi], 0, c, paint)
                }
            }
            val half = buckets / 2
            if (!f.keyOnly) {
                pass(K_SPARK, Cl.Colors.lume, 0, buckets - 1, 0.7f, 1.4f, 0.10f, 0.45f)
                pass(K_SHELL, Cl.Colors.lume, 0, half - 1, 0.75f, 1.1f, 0.16f, 0.42f)   // the back of the shell
            }
            pass(K_CORE, Color(0xFFFFEDCC), 0, buckets - 1, 0.7f, 1.2f, 0.10f, 0.35f)
            pass(K_KEY, Cl.Colors.glow, 0, buckets - 2, 0.95f, 1.35f, 0.45f, 0.95f, bloom = true)
            pass(K_KEY, Color(0xFFFFF4D6), buckets - 1, buckets - 1, 1.35f, 1.35f, 1f, 1f, bloom = true)   // the glint
            if (!f.keyOnly) {
                pass(K_SHELL, Cl.Colors.lumeHi, half, buckets - 1, 1.1f, 1.7f, 0.45f, 0.95f)             // the front of the shell
                pass(K_TETHER_A, Cl.Colors.lume, 0, buckets - 1, 0.8f, 1.1f, 0.25f, 0.7f)
                pass(K_SAT_A, Cl.Colors.lumeHi, 0, buckets - 1, 1.1f, 1.8f, 0.4f, 1f, bloom = true)
            }
            // The seal: one lume ring rolling out from the key the moment it is whole.
            if (!f.calm && f.sealAge in 0f..0.9f) {
                val q = f.sealAge / 0.9f
                val rr = scale * (0.25f + 1.0f * ClEase.decelerate.transform(q))
                paint.color = Cl.Colors.lumeHi.copy(alpha = (1f - q) * 0.55f * fade).toArgb(); paint.strokeWidth = (2.2f - 1.4f * q) * dens
                nc.drawCircle(cx, cy, rr, paint)
            }
        }
    }
}

// ── The privacy step's sculpture ───────────────────────────────────────────────────────────────────────

/**
 * The phone's take on desktop's dot sculpture (PrivacyStep.tsx + dots/scenes.privacy): a gold key of
 * dots sealed inside a slowly turning teal lattice sphere, the two friend-visible settings in orbit.
 *
 * - On arrival the shell's dots gather from a wide burst (staggered, a slight overshoot); the key's dots
 *   circle loosely in the middle until this phone's keys are confirmed to exist (its registered device,
 *   read off the UI thread), then condense bow → shaft → teeth, and one lume ring rolls out: the seal.
 *   The keys were made before this step (at sign-up), so on a real account the seal lands ~1.3 s in;
 *   nothing on the page waits for it — Continue works at once, as before.
 * - Tilting the phone turns the whole scene a little (the near dots move further than the far ones:
 *   parallax) and slides a highlight across the key; see [KeyTilt].
 * - Once formed: the shell turns slowly, its dots twinkle, the key sways, sparks drift.
 * - Calm (Reduce Motion / Background motion off): the finished sculpture fades in over 250 ms and holds
 *   still; no sensor is listened to.
 * - The satellites still answer ONLY the toggles (off folds one into the sphere as a dim bead).
 */
@Composable
internal fun KeySculpture(receipts: Boolean, mobile: Boolean, modifier: Modifier = Modifier) {
    val calm = rememberCalmMotion()
    val spec = tween<Float>(if (calm) 0 else 900, easing = ClEase.decelerate)
    val satA by animateFloatAsState(if (receipts) 1f else 0f, spec, label = "rc")
    val satB by animateFloatAsState(if (mobile) 1f else 0f, spec, label = "mb")
    val cloud = remember { KeyCloud() }
    val renderer = remember(cloud) { KeyRenderer(cloud) }
    val frame = remember { KeyRenderer.Frame() }
    var keyReadyAt by remember { mutableStateOf(-1f) }
    val source = rememberTiltSource(enabled = !calm)
    // Calm: tick only for the short fade (and the key's arrival), then stop asking for frames.
    var settled by remember { mutableStateOf(false) }
    val pose = rememberTiltPose(source, calm, running = !settled)
    LaunchedEffect(Unit) {
        // The keys exist once this device is registered (sign-up made and uploaded them). Off the UI thread.
        while (true) {
            val ok = withContext(Dispatchers.IO) { runCatching { Core.engine.deviceId() }.getOrNull() } != null
            if (ok) { keyReadyAt = maxOf(pose.t, 0.25f); break }
            delay(250)
        }
    }
    LaunchedEffect(calm, keyReadyAt) {
        if (calm && keyReadyAt >= 0f) { delay(400); settled = true } else settled = false
    }
    Canvas(modifier.fillMaxWidth().height(200.dp)) {
        pose.frame.value   // redraw (only) each frame
        frame.tSec = pose.t
        frame.calm = calm
        frame.fade = if (calm) smooth01(pose.t / 0.25f) else 1f
        frame.keyReady = keyReadyAt >= 0f
        frame.keyStart = maxOf(keyReadyAt, 0.35f)
        frame.sealAge = if (keyReadyAt >= 0f) pose.t - (frame.keyStart + 1.15f) else -1f
        frame.satA = satA; frame.satB = satB
        frame.pose = pose.state
        renderer.draw(this, frame)
    }
}
