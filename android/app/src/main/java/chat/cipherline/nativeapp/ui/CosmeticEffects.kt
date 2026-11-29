package chat.cipherline.nativeapp.ui

import android.graphics.Bitmap
import android.graphics.BlurMaskFilter
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
import android.graphics.RadialGradient
import android.graphics.RectF
import android.graphics.Shader
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.round
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.math.tan

// Profile effects — a port of desktop `components/cosmetics/effects/` (engine.ts + noise.ts + programs.ts):
// the same seeded simulations (same PRNG, same simplex noise, same particle counts / speeds / sprites / colours),
// drawn in card dp (= desktop CSS px) on an android.graphics.Canvas. Desktop's single `frame()` (simulate AND
// draw) is split into `step()` (advance the simulation by dt) and `draw()` (pure: may run any number of times
// for one step), so Compose can redraw without advancing time. Light is composited with `screen` by the host
// unless the program is `normal` (keepsake rain, confetti, first snow).

private const val TAU = PI * 2

class FxEnv(val w: Double, val h: Double, var ax: Double, var ay: Double, var ar: Double, var banner: Double, val tint: Hsl, val opts: Opts, val image: Bitmap?, val imageRound: Boolean)

abstract class FxProgram {
    abstract val stock: String
    open val fps: Int = 60
    /** Render scale for soft programs (a small canvas, upscaled). */
    open val lowRes: Double? = null
    open val blur: Double = 0.0
    open val normalBlend: Boolean = false
    open val preroll: Double = 0.0
    abstract fun init(env: FxEnv, rand: () -> Double)
    abstract fun step(t: Double, dt: Double, env: FxEnv)
    abstract fun draw(g: Canvas, t: Double, env: FxEnv)
    open fun after(g: Canvas, t: Double, env: FxEnv) {}
    open val hasAfter = false
}

private fun area(env: FxEnv) = max(.35, min(1.6, (env.w * env.h) / (340.0 * 470.0)))
private fun count(env: FxEnv, base: Double) = max(3, round(base * area(env)).toInt())
private fun wrap(v: Double, lo: Double, hi: Double) = if (v < lo) v + (hi - lo) else if (v > hi) v - (hi - lo) else v
private fun f(v: Double) = v.toFloat()

// ── noise.ts ─────────────────────────────────────────────────────────────────────────────────────
private val G3 = intArrayOf(1, 1, 0, -1, 1, 0, 1, -1, 0, -1, -1, 0, 1, 0, 1, -1, 0, 1, 1, 0, -1, -1, 0, -1, 0, 1, 1, 0, -1, 1, 0, 1, -1, 0, -1, -1)
class Noise3(seed: Int) {
    private val perm = IntArray(512); private val pm12 = IntArray(512)
    init {
        val rand = rng(seed); val p = IntArray(256) { it }
        for (i in 255 downTo 1) { val j = floor(rand() * (i + 1)).toInt(); val t = p[i]; p[i] = p[j]; p[j] = t }
        for (i in 0 until 512) { perm[i] = p[i and 255]; pm12[i] = perm[i] % 12 }
    }
    operator fun invoke(x: Double, y: Double, z: Double): Double {
        val F3 = 1.0 / 3; val G = 1.0 / 6
        val s = (x + y + z) * F3
        val i = floor(x + s).toInt(); val j = floor(y + s).toInt(); val k = floor(z + s).toInt()
        val t = (i + j + k) * G
        val x0 = x - (i - t); val y0 = y - (j - t); val z0 = z - (k - t)
        val i1: Int; val j1: Int; val k1: Int; val i2: Int; val j2: Int; val k2: Int
        if (x0 >= y0) {
            if (y0 >= z0) { i1 = 1; j1 = 0; k1 = 0; i2 = 1; j2 = 1; k2 = 0 }
            else if (x0 >= z0) { i1 = 1; j1 = 0; k1 = 0; i2 = 1; j2 = 0; k2 = 1 }
            else { i1 = 0; j1 = 0; k1 = 1; i2 = 1; j2 = 0; k2 = 1 }
        } else if (y0 < z0) { i1 = 0; j1 = 0; k1 = 1; i2 = 0; j2 = 1; k2 = 1 }
        else if (x0 < z0) { i1 = 0; j1 = 1; k1 = 0; i2 = 0; j2 = 1; k2 = 1 }
        else { i1 = 0; j1 = 1; k1 = 0; i2 = 1; j2 = 1; k2 = 0 }
        val x1 = x0 - i1 + G; val y1 = y0 - j1 + G; val z1 = z0 - k1 + G
        val x2 = x0 - i2 + 2 * G; val y2 = y0 - j2 + 2 * G; val z2 = z0 - k2 + 2 * G
        val x3 = x0 - 1 + 3 * G; val y3 = y0 - 1 + 3 * G; val z3 = z0 - 1 + 3 * G
        val ii = i and 255; val jj = j and 255; val kk = k and 255
        var n = 0.0
        var t0 = .6 - x0 * x0 - y0 * y0 - z0 * z0
        if (t0 > 0) { val g = pm12[ii + perm[jj + perm[kk]]] * 3; t0 *= t0; n += t0 * t0 * (G3[g] * x0 + G3[g + 1] * y0 + G3[g + 2] * z0) }
        var t1 = .6 - x1 * x1 - y1 * y1 - z1 * z1
        if (t1 > 0) { val g = pm12[ii + i1 + perm[jj + j1 + perm[kk + k1]]] * 3; t1 *= t1; n += t1 * t1 * (G3[g] * x1 + G3[g + 1] * y1 + G3[g + 2] * z1) }
        var t2 = .6 - x2 * x2 - y2 * y2 - z2 * z2
        if (t2 > 0) { val g = pm12[ii + i2 + perm[jj + j2 + perm[kk + k2]]] * 3; t2 *= t2; n += t2 * t2 * (G3[g] * x2 + G3[g + 1] * y2 + G3[g + 2] * z2) }
        var t3 = .6 - x3 * x3 - y3 * y3 - z3 * z3
        if (t3 > 0) { val g = pm12[ii + 1 + perm[jj + 1 + perm[kk + 1]]] * 3; t3 *= t3; n += t3 * t3 * (G3[g] * x3 + G3[g + 1] * y3 + G3[g + 2] * z3) }
        return 32 * n
    }
}

// ── sprites (engine.ts) ──────────────────────────────────────────────────────────────────────────
private val spriteCache = object : LinkedHashMap<String, Bitmap>(64, .75f, true) { override fun removeEldestEntry(e: MutableMap.MutableEntry<String, Bitmap>?) = size > 96 }
private fun cached(key: String, build: () -> Bitmap): Bitmap = synchronized(spriteCache) { spriteCache.getOrPut(key, build) }
private fun makeBitmap(w: Double, h: Double) = Bitmap.createBitmap(max(1, ceil(w).toInt()), max(1, ceil(h).toInt()), Bitmap.Config.ARGB_8888)

/** A soft round glow (core + falloff), `size` px across (desktop `glowSprite`). */
fun glowSprite(c: Hsl, size: Int = 32, core: Double = .18, hot: Double = 30.0): Bitmap =
    cached("g|${round(c.h)}|${round(c.s)}|${round(c.l)}|$size|$core|$hot") {
        val b = makeBitmap(size.toDouble(), size.toDouble()); val r = size / 2f
        val sh = RadialGradient(r, r, r, intArrayOf(shadeArgb(c, hot, 1.0, -20.0), shadeArgb(c, 8.0, .85), shadeArgb(c, 0.0, .22), shadeArgb(c, 0.0, 0.0)),
            floatArrayOf(0f, core.toFloat(), min(.95, core * 2.6).toFloat(), 1f), Shader.TileMode.CLAMP)
        Canvas(b).drawRect(0f, 0f, size.toFloat(), size.toFloat(), Paint().apply { shader = sh })
        b
    }
fun sprite(key: String, w: Int, h: Int, draw: (Canvas) -> Unit): Bitmap = cached("s|$key") { makeBitmap(w.toDouble(), h.toDouble()).also { draw(Canvas(it)) } }

private val imgPaint = Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG)
private val dst = RectF()
private fun Canvas.image(b: Bitmap, x: Double, y: Double, w: Double, h: Double, alpha: Double) {
    if (alpha <= 0) return
    imgPaint.alpha = (min(1.0, alpha) * 255).toInt(); dst.set(f(x), f(y), f(x + w), f(y + h)); drawBitmap(b, null, dst, imgPaint)
}
private val pen = Paint(Paint.ANTI_ALIAS_FLAG)
private fun strokeP(argb: Int, w: Double, ga: Double = 1.0, cap: Paint.Cap = Paint.Cap.BUTT) = pen.apply {
    reset(); isAntiAlias = true; style = Paint.Style.STROKE; strokeWidth = f(w); strokeCap = cap; strokeJoin = Paint.Join.ROUND
    color = argb; alpha = (alpha * min(1.0, ga)).toInt()
}
private fun fillP(argb: Int, ga: Double = 1.0) = pen.apply { reset(); isAntiAlias = true; style = Paint.Style.FILL; color = argb; alpha = (alpha * min(1.0, ga)).toInt() }
private fun hexArgb(s: String) = android.graphics.Color.parseColor(s)

// ── Bubbles ──────────────────────────────────────────────────────────────────────────────────────
private class Bubbles : FxProgram() {
    override val stock = "#7FE9DA"
    class B(var x: Double, var y: Double, val r: Double, val v: Double, val ph: Double, val wob: Double, val f: Double)
    lateinit var bs: List<B>
    override fun init(env: FxEnv, rand: () -> Double) {
        val n = count(env, env.opts.lvl("n", 8.0, 14.0, 22.0))
        bs = List(n) { val r = 1.6 + rand() * rand() * 6; B(rand() * env.w, rand() * env.h, r, 14 + r * 6, rand() * TAU, 2 + r * .9, 1.2 + rand() * 1.4) }
    }
    override fun step(t: Double, dt: Double, env: FxEnv) { for (b in bs) { b.y -= b.v * dt; if (b.y < -b.r * 2) { b.y = env.h + b.r * 2 + (b.ph % 1) * 30; b.x = (b.x + 97.3) % env.w } } }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val ring = shadeArgb(env.tint, 12.0, .6); val fill = shadeArgb(env.tint, 10.0, .06); val glint = android.graphics.Color.argb(191, 255, 255, 255)
        val oval = RectF()
        for (b in bs) {
            val x = b.x + sin(t * b.f + b.ph) * b.wob; val fade = min(1.0, (b.y + b.r) / 40)
            if (fade <= 0) continue
            g.drawCircle(f(x), f(b.y), f(b.r), fillP(fill, fade))
            g.drawCircle(f(x), f(b.y), f(b.r), strokeP(ring, max(.7, b.r * .16), fade))
            val rr = b.r * .62; oval.set(f(x - rr), f(b.y - rr), f(x + rr), f(b.y + rr))
            g.drawArc(oval, (180 * 1.1).toFloat(), (180 * .35).toFloat(), false, strokeP(glint, max(.6, b.r * .18), fade))
        }
    }
}

// ── Glimmer ──────────────────────────────────────────────────────────────────────────────────────
private class Glimmer : FxProgram() {
    override val stock = "#DCEBFF"
    class G(var x: Double, var y: Double, val period: Double, val off: Double, val size: Double, var cycle: Int)
    lateinit var gs: List<G>; lateinit var rand: () -> Double
    override fun init(env: FxEnv, rand: () -> Double) {
        this.rand = rand; val n = count(env, env.opts.lvl("n", 7.0, 12.0, 20.0))
        gs = List(n) { G(rand() * env.w, rand() * env.h, 2.6 + rand() * 2.4, rand() * 5, 5 + rand() * 7, -1) }
    }
    override fun step(t: Double, dt: Double, env: FxEnv) {
        for (p in gs) { val c = floor((t + p.off) / p.period).toInt(); if (c != p.cycle) { if (p.cycle != -1) { p.x = rand() * env.w; p.y = rand() * env.h }; p.cycle = c } }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val spr = glowSprite(env.tint, 32, .12, 34.0)
        for (p in gs) {
            val u = (t + p.off) / p.period; val c = floor(u)
            val k = sin(PI * (u - c)).pow(3); if (k < .01) continue
            val l = p.size * (.4 + k)
            g.image(spr, p.x - l, p.y - l, l * 2, l * 2, k * .85)
            val pp = strokeP(android.graphics.Color.argb(230, 255, 255, 255), .9, k * .85, Paint.Cap.ROUND)
            g.drawLine(f(p.x - l), f(p.y), f(p.x + l), f(p.y), pp); g.drawLine(f(p.x), f(p.y - l * 1.3), f(p.x), f(p.y + l * 1.3), pp)
        }
    }
}

// ── Plankton ─────────────────────────────────────────────────────────────────────────────────────
private class Plankton : FxProgram() {
    override val stock = "#9FF3E6"
    class M(var x: Double, var y: Double, val z: Double, val ph: Double, val f: Double)
    lateinit var ms: List<M>; val n3 = Noise3(11)
    override fun init(env: FxEnv, rand: () -> Double) { val n = count(env, env.opts.lvl("n", 30.0, 54.0, 90.0)); ms = List(n) { M(rand() * env.w, rand() * env.h, .25 + rand() * .75, rand() * TAU, .6 + rand() * 1.8) } }
    override fun step(t: Double, dt: Double, env: FxEnv) {
        for (m in ms) { val a = n3(m.x * .006, m.y * .006, t * .04) * PI
            m.x = wrap(m.x + cos(a) * 7 * m.z * dt, -6.0, env.w + 6); m.y = wrap(m.y + (sin(a) * 5 - 5 - 7 * m.z) * dt, -6.0, env.h + 6) }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val spr = glowSprite(env.tint, 24, .16, 30.0)
        for (m in ms) { val tw = .45 + .55 * (.5 + .5 * sin(t * m.f + m.ph)); val sz = 2.5 + m.z * 6; g.image(spr, m.x - sz / 2, m.y - sz / 2, sz, sz, tw * (.25 + .75 * m.z)) }
    }
}

// ── Sonar ────────────────────────────────────────────────────────────────────────────────────────
private class Sonar : FxProgram() {
    override val stock = "#25E0C8"
    class C(val x: Double, val y: Double, var flare: Double, var last: Int)
    val cs = ArrayList<C>()
    override fun init(env: FxEnv, rand: () -> Double) {
        for (i in 0 until 7) { val a = rand() * TAU; val d = env.ar + 40 + rand() * max(env.w, env.h) * .55
            val x = env.ax + cos(a) * d; val y = env.ay + sin(a) * d
            if (x > 8 && x < env.w - 8 && y > 8 && y < env.h - 8) cs.add(C(x, y, 0.0, -1)) }
    }
    private fun period(env: FxEnv) = env.opts.lvl("s", 4.2, 3.0, 2.1)
    private fun reach(env: FxEnv) = hypot(max(env.ax, env.w - env.ax), max(env.ay, env.h - env.ay))
    override fun step(t: Double, dt: Double, env: FxEnv) {
        val p = period(env); val life = 2.4 * p; val reach = reach(env)
        var k = floor((t - life) / p).toInt()
        while (k <= floor(t / p).toInt()) {
            val age = t - k * p
            if (age in 0.0..life) { val rad = env.ar + 4 + (age / life).pow(.8) * reach
                for (c in cs) if (c.last != k && abs(hypot(c.x - env.ax, c.y - env.ay) - rad) < 7) { c.flare = 1.0; c.last = k } }
            k++
        }
        for (c in cs) c.flare *= exp(-dt * 1.4)
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val p = period(env); val life = 2.4 * p; val reach = reach(env)
        var k = floor((t - life) / p).toInt()
        while (k <= floor(t / p).toInt()) {
            val age = t - k * p
            if (age in 0.0..life) {
                val u = age / life; val rad = env.ar + 4 + u.pow(.8) * reach; val a = (1 - u).pow(1.7)
                g.drawCircle(f(env.ax), f(env.ay), f(rad - 4), strokeP(shadeArgb(env.tint, 6.0, .16 * a), 9.0))
                g.drawCircle(f(env.ax), f(env.ay), f(rad), strokeP(shadeArgb(env.tint, 14.0, .55 * a), 1.3))
            }
            k++
        }
        val spr = glowSprite(env.tint, 28, .14, 34.0)
        for (c in cs) if (c.flare >= .02) g.image(spr, c.x - 9, c.y - 9, 18.0, 18.0, c.flare)
    }
}

// ── Current ──────────────────────────────────────────────────────────────────────────────────────
private class Current : FxProgram() {
    override val stock = "#7FB8FF"; override val preroll = 3.0
    val TRAIL = 44
    inner class Th(var x: Double, var y: Double, val z: Double) { val hx = DoubleArray(TRAIL) { x }; val hy = DoubleArray(TRAIL) { y }; var head = 0; var len = 0 }
    lateinit var ts: List<Th>; val n3 = Noise3(23); var acc = 0.0; lateinit var rand: () -> Double
    override fun init(env: FxEnv, rand: () -> Double) { this.rand = rand; val n = count(env, env.opts.lvl("n", 18.0, 28.0, 42.0)); ts = List(n) { val x = rand() * env.w; val y = rand() * env.h; Th(x, y, .35 + rand() * .65) } }
    override fun step(t: Double, dt: Double, env: FxEnv) {
        val spd = env.opts.lvl("s", 13.0, 19.0, 29.0)
        acc += dt; val sample = acc >= 1.0 / 30; if (sample) acc = 0.0
        for (p in ts) {
            val a = n3(p.x * .0032, p.y * .0042, t * .03) * 1.7 + .25 * sin(p.y * .02 + t * .2)
            p.x += (cos(a) * .75 + .35) * spd * (.5 + p.z) * dt; p.y += sin(a) * spd * .8 * (.5 + p.z) * dt
            if (p.x > env.w + 20 || p.y < -20 || p.y > env.h + 20) { p.x = -10.0; p.y = rand() * env.h; p.hx.fill(p.x); p.hy.fill(p.y); p.len = 0 }
            if (sample) { p.head = (p.head + 1) % TRAIL; p.hx[p.head] = p.x; p.hy[p.head] = p.y; p.len = min(TRAIL, p.len + 1) }
        }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val spr = glowSprite(env.tint, 20, .16, 30.0)
        for (p in ts) if (p.len >= 3) g.image(spr, p.x - 2.5, p.y - 2.5, 5.0, 5.0, .4 * p.z)
        val SEG = 4; val path = Path()
        for (seg in 0 until SEG) {
            path.reset()
            for (p in ts) {
                if (p.len < 3) continue
                val from = (p.len - 1) * seg / SEG; val to = (p.len - 1) * (seg + 1) / SEG
                for (i in from..to) { val idx = (p.head - (p.len - 1) + i + TRAIL * 2) % TRAIL; if (i == from) path.moveTo(f(p.hx[idx]), f(p.hy[idx])) else path.lineTo(f(p.hx[idx]), f(p.hy[idx])) }
            }
            g.drawPath(path, strokeP(shadeArgb(env.tint, 14.0, .05 + seg * .1), .7 + seg * .3))
        }
    }
}

// ── God rays ─────────────────────────────────────────────────────────────────────────────────────
private class GodRays : FxProgram() {
    override val stock = "#CDEBFF"; override val lowRes = .33; override val blur = 3.0; override val fps = 30; override val hasAfter = true
    class Ray(val x0: Double, val w0: Double, val k: Double, var x: Double)
    class Dust(var x: Double, var y: Double, val z: Double)
    lateinit var rays: List<Ray>; lateinit var dust: List<Dust>; val n3 = Noise3(5); var ang = .3; val I = DoubleArray(9)
    override fun init(env: FxEnv, rand: () -> Double) {
        val n = 9
        rays = List(n) { i -> val x0 = -env.w * .3 + (i + .5 + (rand() - .5) * .7) * (env.w * 1.2 / n); Ray(x0, 6 + rand().pow(1.5) * 34, i * 13.7, x0) }
        dust = List(count(env, 70.0)) { Dust(rand() * env.w, rand() * env.h, .3 + rand() * .7) }
    }
    override fun step(t: Double, dt: Double, env: FxEnv) {
        val drift = env.opts.lvl("s", .5, 1.0, 1.7)
        ang = .3 + .045 * sin(t * .055 * drift) + .02 * n3(0.0, 0.0, t * .05 * drift)
        rays.forEachIndexed { i, r -> I[i] = max(0.0, .3 + .7 * n3(r.k, .5, t * .08 * drift)); r.x = r.x0 + 9 * sin(t * .045 * drift + r.k) }
        for (d in dust) {
            d.x = wrap(d.x + (n3(d.x * .01, d.y * .01, t * .1) * 6 + 2) * d.z * dt, -4.0, env.w + 4)
            d.y = wrap(d.y + (n3(d.y * .01, d.x * .01, 9 + t * .1) * 5 + 3) * d.z * dt, -4.0, env.h + 4)
        }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val gain = env.opts.lvl("i", .65, 1.0, 1.4); val tn = tan(ang); val l = env.h * 1.1
        val add = Paint(Paint.ANTI_ALIAS_FLAG).apply { xfermode = PorterDuffXfermode(PorterDuff.Mode.ADD) }
        add.shader = RadialGradient(f(env.w * .12), -20f, f(env.w * .75), intArrayOf(shadeArgb(env.tint, 26.0, .34 * gain), shadeArgb(env.tint, 10.0, .08 * gain), shadeArgb(env.tint, 0.0, 0.0)), floatArrayOf(0f, .4f, 1f), Shader.TileMode.CLAMP)
        g.drawRect(0f, 0f, f(env.w), f(env.h * .7), add)
        val path = Path()
        rays.forEachIndexed { i, r ->
            val ii = I[i]
            add.shader = LinearGradient(0f, 0f, 0f, f(l), intArrayOf(shadeArgb(env.tint, 24.0, .7 * ii * gain), shadeArgb(env.tint, 14.0, .36 * ii * gain), shadeArgb(env.tint, 4.0, .1 * ii * gain), shadeArgb(env.tint, 0.0, 0.0)), floatArrayOf(0f, .25f, .6f, 1f), Shader.TileMode.CLAMP)
            val wt = r.w0; val wb = r.w0 * 2.4
            path.reset(); path.moveTo(f(r.x - wt / 2), -10f); path.lineTo(f(r.x + wt / 2), -10f); path.lineTo(f(r.x + tn * l + wb / 2), f(l)); path.lineTo(f(r.x + tn * l - wb / 2), f(l)); path.close()
            g.drawPath(path, add)
        }
    }
    override fun after(g: Canvas, t: Double, env: FxEnv) {
        val tn = tan(ang); val spr = glowSprite(env.tint, 16, .2, 34.0)
        for (d in dust) {
            var lit = 0.0
            rays.forEachIndexed { i, r -> val cx = r.x + tn * (d.y + 10); val half = (r.w0 + r.w0 * 1.4 * (d.y / env.h)) / 2 + 3; val q = 1 - abs(d.x - cx) / half; if (q > 0) lit += q * I[i] }
            val a = min(1.0, lit * 1.4) * (1 - (d.y / env.h) * .6) * d.z
            if (a < .03) continue
            val sz = 2 + d.z * 3.5; g.image(spr, d.x - sz / 2, d.y - sz / 2, sz, sz, a)
        }
    }
}

// ── Keepsake rain ────────────────────────────────────────────────────────────────────────────────
private class KeepsakeRain : FxProgram() {
    override val stock = "#25E0C8"; override val normalBlend = true
    class D(var x: Double, var y: Double, val z: Double, var rot: Double, val vr: Double, val ph: Double)
    lateinit var ds: List<D>; var spr: Bitmap? = null
    override fun init(env: FxEnv, rand: () -> Double) {
        val n = count(env, env.opts.lvl("n", 6.0, 10.0, 16.0))
        env.image?.let { im ->
            val s = 64; val b = makeBitmap(64.0, 64.0); val c = Canvas(b)
            if (env.imageRound) c.clipPath(Path().apply { addCircle(s / 2f, s / 2f, s / 2f - 1, Path.Direction.CW) })
            val sc = if (env.imageRound) max(s.toDouble() / im.width, s.toDouble() / im.height) else min(s.toDouble() / im.width, s.toDouble() / im.height)
            c.drawBitmap(im, null, RectF(f((s - im.width * sc) / 2), f((s - im.height * sc) / 2), f((s + im.width * sc) / 2), f((s + im.height * sc) / 2)), imgPaint.apply { alpha = 255 })
            if (env.imageRound) c.drawCircle(s / 2f, s / 2f, s / 2f - 1, strokeP(android.graphics.Color.argb(140, 255, 255, 255), 2.0))
            spr = b
        }
        ds = List(n) { D(rand() * env.w, rand() * env.h, .45 + rand() * .55, (rand() - .5) * .8, (rand() - .5) * .6, rand() * TAU) }
    }
    private fun size(d: D) = (if (spr != null) 14 else 8) + d.z * (if (spr != null) 14 else 8)
    override fun step(t: Double, dt: Double, env: FxEnv) {
        val v = env.opts.lvl("s", 12.0, 20.0, 32.0)
        for (d in ds) { d.y += v * (.55 + d.z * .7) * dt; d.rot += d.vr * dt; val size = size(d); if (d.y > env.h + size) { d.y = -size; d.x = (d.x + 131.7) % env.w } }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val glow = glowSprite(env.tint, 48, .1, 20.0)
        for (d in ds) {
            val size = size(d); val x = d.x + sin(t * .7 + d.ph) * 10 * d.z
            val below = d.y - (env.ay + env.ar); val quiet = if (below <= 0) 1.0 else max(.32, 1 - below / 70)
            val edge = min(1.0, min((env.h + size - d.y) / 40, (d.y + size) / 30)) * quiet
            g.image(glow, x - size, d.y - size, size * 2, size * 2, .35 * edge * d.z)
            val a = (.55 + .4 * d.z) * edge
            val s = spr
            if (s != null) { g.save(); g.translate(f(x), f(d.y)); g.rotate(f((d.rot + sin(t * .9 + d.ph) * .2) * 180 / PI)); g.image(s, -size / 2, -size / 2, size, size, a); g.restore() }
            else g.image(glowSprite(env.tint, 24, .22, 36.0), x - size / 2, d.y - size / 2, size, size, a)
        }
    }
}

// ── Confetti ─────────────────────────────────────────────────────────────────────────────────────
private val CONFETTI = listOf("#25E0C8", "#5E8EE0", "#FFC94D", "#4ADE80", "#FF8FB1", "#FF6B5E", "#B7A4FF")
private class Confetti : FxProgram() {
    override val stock = "#25E0C8"; override val normalBlend = true
    class P(var x: Double, var y: Double, val w: Double, val h: Double, val c: Int, val v: Double, val ph: Double, val f: Double, var rot: Double, val spin: Double)
    lateinit var ps: List<P>
    override fun init(env: FxEnv, rand: () -> Double) {
        val n = count(env, env.opts.lvl("n", 16.0, 28.0, 44.0))
        ps = List(n) { i -> P(rand() * env.w, rand() * env.h, 4 + rand() * 3, 7 + rand() * 4, i % CONFETTI.size, 22 + rand() * 18, rand() * TAU, 2 + rand() * 3, rand() * TAU, (rand() - .5) * 3) }
    }
    override fun step(t: Double, dt: Double, env: FxEnv) { for (p in ps) { p.y += p.v * dt; p.x += sin(t * 1.3 + p.ph) * 18 * dt; p.rot += p.spin * dt; if (p.y > env.h + 12) { p.y = -12.0; p.x = (p.x + 89.1) % env.w } } }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        for (p in ps) {
            val flip = cos(t * p.f + p.ph)
            g.save(); g.translate(f(p.x), f(p.y)); g.rotate(f(p.rot * 180 / PI)); g.scale(1f, f(max(.08, abs(flip))))
            val col = if (flip > 0) hexArgb(CONFETTI[p.c]) else shadeArgb(hexToHsl(CONFETTI[p.c]), 18.0, 1.0, -25.0)
            g.drawRect(f(-p.w / 2), f(-p.h / 2), f(p.w / 2), f(p.h / 2), fillP(col, .85)); g.restore()
        }
    }
}

// ── Bioluminescence ──────────────────────────────────────────────────────────────────────────────
private class Bioluminescence : FxProgram() {
    override val stock = "#5EF2FF"
    class L(var x: Double, var y: Double, val s: Double, var e: Double, var wave: Int)
    lateinit var ls: List<L>; val n3 = Noise3(77)
    override fun init(env: FxEnv, rand: () -> Double) { val n = count(env, env.opts.lvl("n", 22.0, 38.0, 60.0)); ls = List(n) { L(rand() * env.w, rand() * env.h, .6 + rand() * .8, .1, -1) } }
    override fun step(t: Double, dt: Double, env: FxEnv) {
        val W = 4.6; val k = floor(t / W).toInt(); val age = t - k * W
        val a = (sin(k * 12.9898) * 43758.5453) % 1; val ang = abs(a) * TAU
        val ox = env.w / 2 + cos(ang) * env.w * .75; val oy = env.h / 2 + sin(ang) * env.h * .6; val front = age * 150
        for (l in ls) {
            l.x = wrap(l.x + n3(l.x * .01, l.y * .01, t * .05) * 4 * dt, 0.0, env.w)
            l.y = wrap(l.y + n3(l.y * .01, 50 + l.x * .01, t * .05) * 4 * dt, 0.0, env.h)
            if (l.wave != k && abs(hypot(l.x - ox, l.y - oy) - front) < 10) { l.e = 1.0; l.wave = k }
            l.e = max(.14 + .06 * sin(t * 2 + l.x), l.e * exp(-dt * .75))
        }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val spr = glowSprite(env.tint, 32, .12, 34.0)
        for (l in ls) { val sz = (7 + 16 * l.e) * l.s; g.image(spr, l.x - sz / 2, l.y - sz / 2, sz, sz, min(1.0, l.e * 1.1)) }
    }
}

// ── Abyss snow ───────────────────────────────────────────────────────────────────────────────────
private class AbyssSnow : FxProgram() {
    override val stock = "#DCE8FF"
    class F(var x: Double, var y: Double, val z: Double, val ph: Double)
    lateinit var fs: List<F>; val n3 = Noise3(31)
    override fun init(env: FxEnv, rand: () -> Double) { val n = count(env, env.opts.lvl("n", 30.0, 50.0, 80.0)); fs = List(n) { F(rand() * env.w, rand() * env.h, .2 + rand() * .8, rand() * TAU) } }
    override fun step(t: Double, dt: Double, env: FxEnv) {
        val v = env.opts.lvl("s", .6, 1.0, 1.5)
        for (fl in fs) { fl.y += (5 + 15 * fl.z) * v * dt; fl.x += n3(fl.x * .01, fl.y * .01, t * .06) * 6 * fl.z * dt; if (fl.y > env.h + 8) { fl.y = -8.0; fl.x = (fl.x + 71.3) % env.w } }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val spr = sprite("fleck", 16, 16) { c ->
            val p = Paint(Paint.ANTI_ALIAS_FLAG).apply { shader = RadialGradient(8f, 8f, 8f, intArrayOf(android.graphics.Color.argb(242, 232, 240, 255), android.graphics.Color.argb(128, 220, 232, 255), android.graphics.Color.argb(0, 220, 232, 255)), floatArrayOf(0f, .4f, 1f), Shader.TileMode.CLAMP) }
            c.save(); c.rotate(f(.6 * 180 / PI), 8f, 8f); c.drawOval(0f, 2.5f, 16f, 13.5f, p); c.restore()
        }
        for (fl in fs) {
            val sz = 2 + fl.z * 5
            g.save(); g.translate(f(fl.x), f(fl.y)); g.rotate(f((t * .6 * (fl.z - .5) + fl.ph) * 180 / PI)); g.image(spr, -sz / 2, -sz / 2, sz, sz, .18 + .55 * fl.z); g.restore()
        }
    }
}

// ── Shooting stars ───────────────────────────────────────────────────────────────────────────────
private class ShootingStars : FxProgram() {
    override val stock = "#CFE3FF"
    class S(val x: Double, val y: Double, val m: Double, val ph: Double, val f: Double)
    lateinit var ss: List<S>
    override fun init(env: FxEnv, rand: () -> Double) { val n = count(env, env.opts.lvl("n", 24.0, 40.0, 64.0)); ss = List(n) { S(rand() * env.w, rand().pow(1.6) * (env.banner + 70), rand(), rand() * TAU, .8 + rand() * 2) } }
    override fun step(t: Double, dt: Double, env: FxEnv) {}
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val spr = glowSprite(hexToHsl("#E8F0FF"), 12, .25, 30.0)
        for (st in ss) {
            val fade = if (st.y < env.banner) 1.0 else max(0.0, 1 - (st.y - env.banner) / 70)
            val tw = .45 + .55 * (.5 + .5 * sin(t * st.f + st.ph)); val sz = 2 + st.m * 3.5
            g.image(spr, st.x - sz / 2, st.y - sz / 2, sz, sz, tw * fade * (.35 + .65 * st.m))
        }
        val P = 3.1; val life = .95
        var k = floor((t - life) / P).toInt()
        while (k <= floor(t / P).toInt()) {
            val age = t - k * P - ((abs(sin(k * 7.13)) * 1.4) % 1.4)
            if (age in 0.0..life) {
                val r1 = abs(sin(k * 3.7) * 1000) % 1; val r2 = abs(sin(k * 9.1) * 1000) % 1
                val ang = PI * (.8 + r2 * .12); val x0 = env.w * (.45 + r1 * .6); val y0 = env.banner * (.05 + r2 * .4)
                val u = age / life; val dist = 420 * age
                val hx = x0 + cos(ang) * dist; val hy = y0 + sin(ang) * dist
                val len = 80 * sin(PI * min(1.0, u * 1.2)); val tx = hx - cos(ang) * len; val ty = hy - sin(ang) * len
                val a = sin(PI * u)
                val p = strokeP(0, 1.6, 1.0, Paint.Cap.ROUND).apply { shader = LinearGradient(f(tx), f(ty), f(hx), f(hy), shadeArgb(env.tint, 10.0, 0.0), shadeArgb(env.tint, 26.0, .95 * a), Shader.TileMode.CLAMP) }
                g.drawLine(f(tx), f(ty), f(hx), f(hy), p)
                g.image(glowSprite(env.tint, 24, .16, 36.0), hx - 7, hy - 7, 14.0, 14.0, a)
            }
            k++
        }
    }
}

// ── Aurora ───────────────────────────────────────────────────────────────────────────────────────
private class Aurora : FxProgram() {
    override val stock = "#5CFF9D"; override val lowRes = .36; override val fps = 30
    val LUT = 64; val n3 = Noise3(99); lateinit var lut: List<DoubleArray>; lateinit var base: Hsl
    var acc: DoubleArray? = null; var px: IntArray? = null; var buf: Bitmap? = null
    private fun auroraLut(b: Hsl, layer: Int): DoubleArray {
        val stops = listOf(
            Triple(0.0, b, 0.0), Triple(.06, b.copy(l = min(100.0, b.l + 18)), .95), Triple(.28, b.copy(l = min(100.0, b.l + 4)), .55),
            Triple(.65, b.copy(h = b.h + (if (layer == 0) 60 else -40)), .22), Triple(1.0, b.copy(h = b.h + (if (layer == 0) 110 else if (layer == 1) -50 else 70), l = b.l + 4), 0.0),
        )
        val out = DoubleArray(LUT * 3)
        for (i in 0 until LUT) {
            val u = i.toDouble() / (LUT - 1); var k = 0
            while (k < stops.size - 2 && u > stops[k + 1].first) k++
            val (u0, c0, a0) = stops[k]; val (u1, c1, a1) = stops[k + 1]
            val fr = min(1.0, max(0.0, (u - u0) / (u1 - u0))); val r0 = hslToRgb(c0); val r1 = hslToRgb(c1); val a = a0 + (a1 - a0) * fr
            for (ch in 0 until 3) out[i * 3 + ch] = (r0[ch] + (r1[ch] - r0[ch]) * fr) * a
        }
        return out
    }
    override fun init(env: FxEnv, rand: () -> Double) { base = hexToHsl(AURORA_FX[max(0, min(3, env.opts.int("c", 0)))].second); lut = (0..2).map { auroraLut(base, it) } }
    override fun step(t: Double, dt: Double, env: FxEnv) {}
    /** Draws into the low-res canvas `g` (already scaled by lowRes); `cw`/`ch` are its pixel size. */
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val spd = env.opts.lvl("s", .55, 1.0, 1.6); val gain = env.opts.lvl("i", .7, 1.0, 1.35)
        val cw = ceil(env.w * lowRes).toInt(); val sc = cw / env.w
        val rows = min(ceil(env.h * lowRes).toInt(), ceil((env.banner + 40) * sc).toInt())
        if (acc?.size != cw * rows * 3) { acc = DoubleArray(cw * rows * 3); px = IntArray(cw * rows); buf = Bitmap.createBitmap(cw, max(1, rows), Bitmap.Config.ARGB_8888) }
        val acc = acc!!; acc.fill(0.0)
        for (layer in 0 until 3) {
            val lt = lut[layer]
            for (p in 0 until cw) {
                val x = p / sc
                val fold = n3(x * .005, layer * 7.1, t * .04 * spd)
                val yb = env.banner * (.62 + .14 * layer) + 22 * fold + 6 * sin(x * .03 + t * .4 * spd + layer)
                val hh = (46 + 60 * (.5 + .5 * n3(x * .008, layer * 3.3 + 1, t * .06 * spd))) * (1 - layer * .18)
                val ray = .5 + .5 * n3(x * .035 - t * .35 * spd, layer * 11.7, t * .12 * spd)
                val b = ray * ray * (1 - layer * .2) * gain
                if (b < .02) continue
                val top = max(0, floor((yb - hh) * sc).toInt()); val bot = min(rows - 1, ceil((yb + 2) * sc).toInt())
                val inv = (LUT - 1) / (hh * sc); val ybs = yb * sc
                for (py in top..bot) {
                    val li = round((ybs - py) * inv).toInt(); if (li < 0 || li >= LUT) continue
                    val o = (py * cw + p) * 3; val l3 = li * 3
                    acc[o] += lt[l3] * b; acc[o + 1] += lt[l3 + 1] * b; acc[o + 2] += lt[l3 + 2] * b
                }
            }
        }
        val out = px!!
        for (i in out.indices) {
            val o = i * 3; val r = acc[o]; val gg = acc[o + 1]; val bb = acc[o + 2]
            val m = max(r, max(gg, bb)); if (m < 1) { out[i] = 0; continue }
            val k = 255 / m; val a = if (m > 255) 255 else m.toInt()
            out[i] = (a shl 24) or (((r * k).toInt() and 255) shl 16) or (((gg * k).toInt() and 255) shl 8) or ((bb * k).toInt() and 255)
        }
        buf!!.setPixels(out, 0, cw, 0, 0, cw, rows)
        // The canvas is scaled by lowRes: draw the pixel buffer back in card units.
        g.drawBitmap(buf!!, null, RectF(0f, 0f, f(cw / sc), f(rows / sc)), null)
        val add = Paint().apply { xfermode = PorterDuffXfermode(PorterDuff.Mode.ADD); shader = LinearGradient(0f, f(env.banner * .6), 0f, f(env.banner + 120), shadeArgb(base, 0.0, .16 * gain), shadeArgb(base, 0.0, 0.0), Shader.TileMode.CLAMP) }
        g.drawRect(0f, f(env.banner * .6), f(env.w), f(env.banner + 120), add)
    }
}

// ── Shoal ────────────────────────────────────────────────────────────────────────────────────────
private class Shoal : FxProgram() {
    override val stock = "#BFE9FF"; override val preroll = 3.0
    class Fi(var x: Double, var y: Double, var vx: Double, var vy: Double, val ph: Double)
    lateinit var fs: List<Fi>; val n3 = Noise3(42)
    private fun target(env: FxEnv, t: Double): DoubleArray {
        val a = t * .26 + .5 * sin(t * .07); val k = 1 + .12 * sin(t * .13)
        val rx = min(max(env.ar + 40, env.w * .36), env.w * .42) * k
        val ry = min(max(env.ar + 40, min(env.h * .28, 130.0)), env.h * .4) * k
        return doubleArrayOf(env.ax + rx * cos(a), env.ay + min(30.0, env.h * .1) + ry * sin(a))
    }
    override fun init(env: FxEnv, rand: () -> Double) {
        val n = count(env, env.opts.lvl("n", 26.0, 42.0, 64.0)); val (tx, ty) = target(env, 0.0)
        fs = List(n) { val a = rand() * TAU; val d = rand() * 34; Fi(tx + cos(a) * d, ty + sin(a) * d * .6, 60.0, 0.0, rand() * TAU) }
    }
    override fun step(t: Double, dt: Double, env: FxEnv) {
        val (tx, ty) = target(env, t)
        for (fi in fs) {
            var cx = 0.0; var cy = 0.0; var avx = 0.0; var avy = 0.0; var sx = 0.0; var sy = 0.0; var nb = 0
            for (o in fs) { if (o === fi) continue
                val dx = o.x - fi.x; val dy = o.y - fi.y; val d2 = dx * dx + dy * dy
                if (d2 < 2500) { cx += o.x; cy += o.y; avx += o.vx; avy += o.vy; nb++; if (d2 < 196) { sx -= dx / (d2 + 1); sy -= dy / (d2 + 1) } } }
            var fx = 0.0; var fy = 0.0
            if (nb > 0) { fx += (cx / nb - fi.x) * .9 + (avx / nb - fi.vx) * 1.4; fy += (cy / nb - fi.y) * .9 + (avy / nb - fi.vy) * 1.4 }
            fx += sx * 1300; fy += sy * 1300
            val dx = tx - fi.x; val dy = ty - fi.y; val d = hypot(dx, dy).takeIf { it != 0.0 } ?: 1.0
            val want = min(80.0, 18 + d * 1.6)
            fx += ((dx / d) * want - fi.vx) * 2.2; fy += ((dy / d) * want - fi.vy) * 2.2
            val ax = fi.x - env.ax; val ay = fi.y - env.ay; val da = hypot(ax, ay).takeIf { it != 0.0 } ?: 1.0
            if (env.h >= 200 && da < env.ar + 16) { fx += (ax / da) * 260; fy += (ay / da) * 260 }
            val w = n3(fi.x * .012, fi.y * .012, t * .25) * 30
            fx += cos(fi.ph) * w; fy += sin(fi.ph) * w
            fi.vx += fx * dt; fi.vy += fy * dt
            val sp = hypot(fi.vx, fi.vy).takeIf { it != 0.0 } ?: 1.0; val cl = max(26.0, min(80.0, sp))
            fi.vx = (fi.vx / sp) * cl; fi.vy = (fi.vy / sp) * cl
            fi.x += fi.vx * dt; fi.y += fi.vy * dt
        }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val body = sprite("fish|${round(env.tint.h)}", 18, 8) { c ->
            val p = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = shadeArgb(env.tint, 14.0) }
            val path = Path().apply { moveTo(17f, 4f); quadTo(12f, .6f, 5f, 2.6f); lineTo(.5f, .5f); lineTo(2.4f, 4f); lineTo(.5f, 7.5f); lineTo(5f, 5.4f); quadTo(12f, 7.4f, 17f, 4f) }
            c.drawPath(path, p); c.drawRect(8f, 3.4f, 15f, 4.4f, Paint().apply { color = android.graphics.Color.argb(179, 255, 255, 255) })
        }
        for (fi in fs) {
            val a = atan2(fi.vy, fi.vx); val flash = abs(cos(a - t * .15 - .6)).pow(8)
            g.save(); g.translate(f(fi.x), f(fi.y)); g.rotate(f(a * 180 / PI)); g.image(body, -10.0, -3.6, 15.0, 6.6, .46 + .54 * flash); g.restore()
        }
    }
}

// ── Harmonograph ─────────────────────────────────────────────────────────────────────────────────
private class Harmonograph : FxProgram() {
    override val stock = "#B9A6FF"; override val fps = 30
    val N = 540; val pts = FloatArray((N + 1) * 2); lateinit var ph: DoubleArray
    override fun init(env: FxEnv, rand: () -> Double) { ph = DoubleArray(4) { rand() * TAU } }
    override fun step(t: Double, dt: Double, env: FxEnv) {}
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val iv = listOf(3 to 2, 4 to 3, 2 to 1)[max(0, min(2, env.opts.int("p", 0)))]; val a = iv.first.toDouble(); val b = iv.second.toDouble()
        val drift = env.opts.lvl("s", .55, 1.0, 1.7); val tiny = env.h < 200
        val cx = if (tiny) env.w / 2 else env.w * .56; val cy = if (tiny) env.h / 2 else env.banner * .52
        val ax = if (tiny) env.w * .42 else min(150.0, env.w * .36); val ay = if (tiny) env.h * .4 else min(70.0, env.banner * .42)
        val grad = LinearGradient(0f, f(cy - ay), 0f, f(cy + ay * 1.6), intArrayOf(shadeArgb(env.tint, 12.0, 1.0, 6.0), shadeArgb(env.tint, 4.0, .8, 6.0), shadeArgb(env.tint, 0.0, .18)), floatArrayOf(0f, .55f, 1f), Shader.TileMode.CLAMP)
        val path = Path()
        fun trace(tt: Double) {
            for (i in 0..N) { val s = (i.toDouble() / N) * TAU
                pts[i * 2] = f(cx + ax * (.72 * sin(a * s + ph[0] + tt * .11) + .28 * sin(b * s + ph[1] - tt * .053)))
                pts[i * 2 + 1] = f(cy + ay * (.72 * sin(b * s + ph[2] + tt * .071) + .28 * sin(a * s + ph[3] + tt * .037))) }
            path.reset(); path.moveTo(pts[0], pts[1]); for (i in 1..N) path.lineTo(pts[i * 2], pts[i * 2 + 1])
        }
        fun stroke(alpha: Double, w: Double) = strokeP(android.graphics.Color.WHITE, w, alpha, Paint.Cap.ROUND).apply { shader = grad }
        for ((lag, alpha) in listOf(3.2 to .16, 1.6 to .3)) { trace(t * drift - lag * drift); g.drawPath(path, stroke(alpha, .8)) }
        trace(t * drift)
        g.drawPath(path, stroke(.14, 4.0)); g.drawPath(path, stroke(.62, 1.0))
        val head = ((t * .07) % 1) * N; val TR = 48; val RUNS = 8; val per = TR / RUNS
        val pc = shadeArgb(env.tint, 30.0, 1.0, -30.0)
        for (r in 0 until RUNS) {
            path.reset()
            for (k in 0..per) { val i = floor(head - TR + r * per + k).toInt(); val j = ((i % N) + N) % N; if (k == 0) path.moveTo(pts[j * 2], pts[j * 2 + 1]) else path.lineTo(pts[j * 2], pts[j * 2 + 1]) }
            g.drawPath(path, strokeP(pc, .6 + ((r + 1.0) / RUNS) * 1.6, ((r + 1.0) / RUNS) * .9, Paint.Cap.ROUND))
        }
        val j = ((floor(head).toInt() % N) + N) % N
        g.image(glowSprite(env.tint, 32, .12, 36.0), pts[j * 2] - 9.0, pts[j * 2 + 1] - 9.0, 18.0, 18.0, .95)
    }
}

// ── Web of trust ─────────────────────────────────────────────────────────────────────────────────
private class WebOfTrust : FxProgram() {
    override val stock = "#25E0C8"
    class Nd(val hx: Double, val hy: Double, var x: Double, var y: Double, var flare: Double)
    class Pu(val a: Int, val b: Int, var u: Double)
    val ns = ArrayList<Nd>(); var ps = ArrayList<Pu>(); val n3 = Noise3(3); var next = .4; lateinit var rand: () -> Double
    val edges = ArrayList<DoubleArray>()
    override fun init(env: FxEnv, rand: () -> Double) {
        this.rand = rand; val n = count(env, env.opts.lvl("n", 13.0, 20.0, 30.0)); var i = 0
        while (i < n * 4 && ns.size < n) { i++
            val x = 10 + rand() * (env.w - 20); val y = 10 + rand() * (env.h - 20)
            if (hypot(x - env.ax, y - env.ay) < env.ar + 18) continue
            if (ns.any { hypot(it.hx - x, it.hy - y) < 34 }) continue
            ns.add(Nd(x, y, x, y, 0.0)) }
        moveNodes(0.0, 0.0)
    }
    private fun moveNodes(t: Double, dt: Double) { ns.forEachIndexed { i, nd -> nd.x = nd.hx + 9 * n3(i * 3.1, 0.0, t * .08); nd.y = nd.hy + 9 * n3(i * 3.1, 5.0, t * .08); nd.flare *= exp(-dt * 2) } }
    private fun computeEdges(env: FxEnv) {
        edges.clear()
        for (i in ns.indices) { val a = ns[i]; val da = hypot(a.x - env.ax, a.y - env.ay)
            if (da < env.ar + 80) edges.add(doubleArrayOf(-1.0, i.toDouble(), 1 - (da - env.ar) / 80))
            for (j in i + 1 until ns.size) { val b = ns[j]; val d = hypot(a.x - b.x, a.y - b.y); if (d > 104) continue; edges.add(doubleArrayOf(i.toDouble(), j.toDouble(), (1 - d / 104).pow(1.4))) } }
    }
    private fun pos(i: Int, toward: Nd, env: FxEnv): DoubleArray {
        if (i >= 0) return doubleArrayOf(ns[i].x, ns[i].y)
        val d = hypot(toward.x - env.ax, toward.y - env.ay).takeIf { it != 0.0 } ?: 1.0
        return doubleArrayOf(env.ax + ((toward.x - env.ax) / d) * (env.ar + 6), env.ay + ((toward.y - env.ay) / d) * (env.ar + 6))
    }
    private fun ends(p: Pu, env: FxEnv): Pair<DoubleArray, DoubleArray> {
        val bN = ns[if (p.b < 0) p.a else p.b]
        return pos(p.a, bN, env) to pos(p.b, ns[if (p.a < 0) p.b else p.a], env)
    }
    override fun step(t: Double, dt: Double, env: FxEnv) {
        moveNodes(t, dt); computeEdges(env)
        next -= dt
        if (next <= 0 && edges.isNotEmpty()) {
            val own = edges.filter { it[0] == -1.0 }
            val pool = if (own.isNotEmpty() && rand() < .55) own else edges
            val e = pool[floor(rand() * pool.size).toInt()]
            ps.add(if (rand() < .5 || e[0] == -1.0) Pu(e[0].toInt(), e[1].toInt(), 0.0) else Pu(e[1].toInt(), e[0].toInt(), 0.0))
            next = .35 + rand() * .6
        }
        ps = ArrayList(ps.filter { p ->
            val (p1, p2) = ends(p, env); val len = hypot(p2[0] - p1[0], p2[1] - p1[1]).takeIf { it != 0.0 } ?: 1.0
            p.u += (110 / len) * dt
            if (p.u >= 1) { if (p.b >= 0) ns[p.b].flare = 1.0; false } else true
        })
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        for (e in edges) {
            val a = e[0].toInt(); val b = e[1].toInt(); val q = e[2]
            if (a == -1) { val nd = ns[b]; val da = hypot(nd.x - env.ax, nd.y - env.ay); val ex = env.ax + ((nd.x - env.ax) / da) * (env.ar + 6); val ey = env.ay + ((nd.y - env.ay) / da) * (env.ar + 6)
                g.drawLine(f(ex), f(ey), f(nd.x), f(nd.y), strokeP(shadeArgb(env.tint, 10.0, .6 * q), .8)) }
            else g.drawLine(f(ns[a].x), f(ns[a].y), f(ns[b].x), f(ns[b].y), strokeP(shadeArgb(env.tint, 6.0, .52 * q), .8))
        }
        val glow = glowSprite(env.tint, 32, .14, 36.0)
        for (p in ps) { val (p1, p2) = ends(p, env); g.image(glow, p1[0] + (p2[0] - p1[0]) * p.u - 6, p1[1] + (p2[1] - p1[1]) * p.u - 6, 12.0, 12.0, .9) }
        for (nd in ns) { val sz = 9 + 12 * nd.flare; g.image(glow, nd.x - sz / 2, nd.y - sz / 2, sz, sz, .55 + .45 * nd.flare) }
    }
}

// ── Ghost lights ─────────────────────────────────────────────────────────────────────────────────
private class GhostLights : FxProgram() {
    override val stock = "#9DFFCF"; override val preroll = 1.5
    val WT = 22
    inner class W(val k: Int, w: Double, h: Double) { val hx = DoubleArray(WT) { w / 2 }; val hy = DoubleArray(WT) { h / 2 }; var head = 0 }
    lateinit var ws: List<W>; val n3 = Noise3(13); var acc = 0.0; lateinit var col: Hsl
    override fun init(env: FxEnv, rand: () -> Double) {
        val n = env.opts.lvl("n", 4.0, 6.0, 9.0).toInt(); col = hexToHsl(GHOST[max(0, min(2, env.opts.int("c", 0)))].second)
        ws = List(n) { W(it, env.w, env.h) }
    }
    private fun at(w: W, t: Double, env: FxEnv) = doubleArrayOf(env.w * (.5 + .46 * n3(w.k * 13.3, 0.0, t * .055)), env.h * (.55 + .42 * n3(w.k * 7.7, 100.0, t * .045)))
    override fun step(t: Double, dt: Double, env: FxEnv) {
        acc += dt; val sample = acc >= 1.0 / 30; if (sample) acc = 0.0
        if (sample) for (w in ws) { val (x, y) = at(w, t, env); w.head = (w.head + 1) % WT; w.hx[w.head] = x; w.hy[w.head] = y }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        val mist = sprite("mist|${col.h}", 256, 64) { c ->
            for (i in 0 until 8) {
                val x = (i / 8.0) * 256 + 9; val y = 42 + sin(i * 2.3) * 6; val r = 18.0 + (i % 3) * 3
                for (dx in listOf(-256, 0, 256)) {
                    c.save(); c.translate(f(x + dx), f(y)); c.scale(2.6f, 1f)
                    c.drawCircle(0f, 0f, f(r), Paint(Paint.ANTI_ALIAS_FLAG).apply { shader = RadialGradient(0f, 0f, f(r), shadeArgb(col, 10.0, .13), shadeArgb(col, 0.0, 0.0), Shader.TileMode.CLAMP) })
                    c.restore()
                }
            }
        }
        val off = (t * 9) % env.w
        g.image(mist, -off, env.h - 70, env.w, 80.0, .9); g.image(mist, env.w - off, env.h - 70, env.w, 80.0, .9)
        val spr = glowSprite(col, 48, .12, 34.0)
        for (w in ws) {
            val (x, y) = at(w, t, env); val flick = .65 + .35 * n3(w.k.toDouble(), 9.0, t * 2.2)
            var i = WT - 1
            while (i >= 1) { val idx = (w.head - i + WT) % WT; val q = 1 - i.toDouble() / WT; val sz = 6 + 10 * q; g.image(spr, w.hx[idx] - sz / 2, w.hy[idx] - sz / 2, sz, sz, .18 * q * flick); i -= 2 }
            g.image(spr, x - 15, y - 15, 30.0, 30.0, flick)
        }
    }
}

// ── First snow ───────────────────────────────────────────────────────────────────────────────────
private fun flakeSprite(kind: Int, blur: Boolean): Bitmap = sprite("flake|$kind|${if (blur) 1 else 0}", 48, 48) { c ->
    c.translate(24f, 24f)
    val p = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; color = android.graphics.Color.argb(242, 240, 248, 255); strokeCap = Paint.Cap.ROUND; if (blur) maskFilter = BlurMaskFilter(1.2f * 2, BlurMaskFilter.Blur.NORMAL) }
    val r = 19f
    for (i in 0 until 6) {
        c.save(); c.rotate(i * 60f)
        p.strokeWidth = 1.8f; c.drawLine(0f, 0f, 0f, -r, p)
        p.strokeWidth = 1.3f
        val bs = when (kind) { 0 -> listOf(.4f, .7f); 1 -> listOf(.55f); 2 -> listOf(.3f, .55f, .8f); else -> listOf(.62f) }
        for (b in bs) { val l = r * (if (kind == 3) .38f else (1 - b) * .55f); c.drawLine(0f, -r * b, -l, -r * b - l * .8f, p); c.drawLine(0f, -r * b, l, -r * b - l * .8f, p) }
        if (kind == 1) c.drawCircle(0f, -r * .25f, 2.2f, p)
        c.restore()
    }
    c.drawCircle(0f, 0f, 2.4f, Paint(Paint.ANTI_ALIAS_FLAG).apply { color = android.graphics.Color.argb(230, 240, 248, 255); if (blur) maskFilter = BlurMaskFilter(2.4f, BlurMaskFilter.Blur.NORMAL) })
}
private class FirstSnow : FxProgram() {
    override val stock = "#E8F4FF"; override val normalBlend = true
    class Fl(var x: Double, var y: Double, val z: Double, var rot: Double, val vr: Double, val v: Double, val kind: Int, val ph: Double)
    lateinit var fs: List<Fl>
    override fun init(env: FxEnv, rand: () -> Double) {
        val n = count(env, env.opts.lvl("n", 12.0, 20.0, 32.0))
        fs = List(n) { val z = .25 + rand() * .75; Fl(rand() * env.w, rand() * env.h, z, rand() * TAU, (rand() - .5) * .8, 8 + 20 * z, floor(rand() * 4).toInt(), rand() * TAU) }
    }
    override fun step(t: Double, dt: Double, env: FxEnv) {
        val sp = env.opts.lvl("s", .6, 1.0, 1.5)
        for (fl in fs) { fl.y += fl.v * sp * dt; fl.rot += fl.vr * dt; val size = 7 + fl.z * 15; if (fl.y > env.h + size) { fl.y = -size; fl.x = (fl.x + 113.3) % env.w } }
    }
    override fun draw(g: Canvas, t: Double, env: FxEnv) {
        for (fl in fs) {
            val size = 7 + fl.z * 15; val x = fl.x + sin(t * .6 + fl.ph) * 12 * fl.z
            g.save(); g.translate(f(x), f(fl.y)); g.rotate(f(fl.rot * 180 / PI)); g.image(flakeSprite(fl.kind, fl.z > .82), -size / 2, -size / 2, size, size, .3 + .55 * fl.z); g.restore()
        }
    }
}

val EFFECT_PROGRAMS: Map<String, () -> FxProgram> = mapOf(
    "bubbles" to ::Bubbles, "glimmer" to ::Glimmer, "plankton" to ::Plankton, "sonar" to ::Sonar, "current" to ::Current,
    "god-rays" to ::GodRays, "keepsake-rain" to ::KeepsakeRain, "confetti" to ::Confetti, "bioluminescence" to ::Bioluminescence,
    "abyss-snow" to ::AbyssSnow, "shooting-stars" to ::ShootingStars, "aurora" to ::Aurora, "shoal" to ::Shoal,
    "harmonograph" to ::Harmonograph, "web-of-trust" to ::WebOfTrust, "ghost-lights" to ::GhostLights, "first-snow" to ::FirstSnow,
)
fun effectStock(id: String): String? = EFFECT_PROGRAMS[id]?.invoke()?.stock

/** Desktop `seedOf` (FNV-1a over the id's UTF-16 units). */
fun effectSeed(id: String): Int { var h = -2128831035; for (ch in id) h = (h xor ch.code) * 16777619; return h }

/** Separable box blur ×3 (≈ Gaussian `blur(px)`) on a small ARGB bitmap, premultiplied. */
fun boxBlur(b: Bitmap, sigma: Double) {
    val w = b.width; val h = b.height; val px = IntArray(w * h); b.getPixels(px, 0, w, 0, 0, w, h)
    val ch = Array(4) { FloatArray(w * h) }
    for (i in px.indices) { val c = px[i]; val a = (c ushr 24) / 255f; ch[0][i] = a; ch[1][i] = ((c shr 16) and 255) * a; ch[2][i] = ((c shr 8) and 255) * a; ch[3][i] = (c and 255) * a }
    val r = max(1, round(sqrt(12 * sigma * sigma / 3 + 1) / 2).toInt())
    val tmp = FloatArray(w * h)
    for (c in ch) repeat(3) {
        for (y in 0 until h) { var s = 0f; for (x in -r..r) s += c[y * w + min(w - 1, max(0, x))]; for (x in 0 until w) { tmp[y * w + x] = s / (2 * r + 1); s += c[y * w + min(w - 1, x + r + 1)] - c[y * w + max(0, x - r)] } }
        for (x in 0 until w) { var s = 0f; for (y in -r..r) s += tmp[min(h - 1, max(0, y)) * w + x]; for (y in 0 until h) { c[y * w + x] = s / (2 * r + 1); s += tmp[min(h - 1, y + r + 1) * w + x] - tmp[max(0, y - r) * w + x] } }
    }
    for (i in px.indices) { val a = ch[0][i]; if (a <= .002f) { px[i] = 0; continue }
        px[i] = ((min(1f, a) * 255).toInt() shl 24) or ((min(255f, ch[1][i] / a).toInt()) shl 16) or ((min(255f, ch[2][i] / a).toInt()) shl 8) or min(255f, ch[3][i] / a).toInt() }
    b.setPixels(px, 0, w, 0, 0, w, h)
}
