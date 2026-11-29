package chat.cipherline.nativeapp.near

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.background
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.BuildConfig
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import com.google.zxing.qrcode.encoder.Encoder
import kotlinx.coroutines.delay

/** Module matrix of a QR symbol at error-correction level Q (the owner's styled QR needs Q: the centre mark covers modules). */
class QrModules(val n: Int, private val dark: BooleanArray, val fn: BooleanArray, val clear: Int) {
    fun dark(x: Int, y: Int) = dark[y * n + x]
    fun isFn(x: Int, y: Int) = fn[y * n + x]
    val clearStart get() = (n - clear) / 2
    fun inClear(x: Int, y: Int) = x >= clearStart && x < clearStart + clear && y >= clearStart && y < clearStart + clear
    companion object {
        fun encode(text: String): QrModules {
            val qr = Encoder.encode(text, ErrorCorrectionLevel.Q, null)
            val m = qr.matrix; val n = m.width
            val dark = BooleanArray(n * n) { m.get(it % n, it / n).toInt() == 1 }
            val fn = BooleanArray(n * n)
            fun mark(x0: Int, y0: Int, x1: Int, y1: Int) { for (y in y0..y1) for (x in x0..x1) if (x in 0 until n && y in 0 until n) fn[y * n + x] = true }
            mark(0, 0, 8, 8); mark(n - 8, 0, n - 1, 8); mark(0, n - 8, 8, n - 1)            // finders, separators, format info
            for (i in 0 until n) { fn[6 * n + i] = true; fn[i * n + 6] = true }                // timing
            val v = qr.version
            val c = v.alignmentPatternCenters
            for (cy in c) for (cx in c) {
                if ((cx <= 8 && cy <= 8) || (cx >= n - 9 && cy <= 8) || (cx <= 8 && cy >= n - 9)) continue
                mark(cx - 2, cy - 2, cx + 2, cy + 2)
            }
            if (v.versionNumber >= 7) { mark(n - 11, 0, n - 9, 5); mark(0, n - 11, 5, n - 9) }
            val k = if (n <= 45) 9 else if (n <= 53) 13 else ((n * 0.22).toInt() or 1)
            return QrModules(n, dark, fn, k)
        }
    }
}

private val Tile = Color(0xFFF4F7FF); private val Ink = Color(0xFF0B0F1E); private val Accent = Color(0xFF06251F); private val Lume = Color(0xFF25E0C8)
private const val SPREAD = 420f; private const val FADE = 240f; private const val GAP = 260f
const val RIPPLE_MS = (SPREAD + FADE + GAP + SPREAD + FADE).toInt()

/** The styled QR's own geometry in module units, from code-look/styled-qr.html: dots r .43, rounded finders, redrawn alignment, centre mark. */
private fun DrawScope.drawSymbol(m: QrModules, old: QrModules?, t: Float, u: Float, q: Float, fade: Float) {
    val n = m.n
    val c = (n - 1) / 2f
    val maxD = Math.hypot(c.toDouble(), c.toDouble()).toFloat()
    fun dot(x: Int, y: Int, a: Float) { if (a > 0.01f) drawCircle(Ink.copy(alpha = a), 0.43f * u, Offset((q + x + 0.5f) * u, (q + y + 0.5f) * u)) }
    // fixed modules (timing, format, version): always drawn from the current symbol
    for (y in 0 until n) for (x in 0 until n) {
        if (!m.isFn(x, y)) continue
        val inFinderBlock = (x < 8 && y < 8) || (x >= n - 8 && y < 8) || (x < 8 && y >= n - 8)
        if (inFinderBlock) continue
        if (isAlignModule(m, x, y)) continue
        if (m.dark(x, y)) dot(x, y, 1f)
    }
    // data modules: ripple from the old symbol to this one
    for (y in 0 until n) for (x in 0 until n) {
        if (m.isFn(x, y) || m.inClear(x, y)) continue
        val d = (Math.hypot((x - c).toDouble(), (y - c).toDouble()).toFloat() / maxD)
        if (old != null && old.dark(x, y)) dot(x, y, (1f - (t - d * SPREAD) / FADE).coerceIn(0f, 1f))
        val t2 = t - (SPREAD + FADE + GAP) * 0.62f
        if (m.dark(x, y)) dot(x, y, if (old == null) fade else ((t2 - d * SPREAD) / FADE).coerceIn(0f, 1f) * fade)
    }
    // finders: ring + inner square, rounded
    for ((fx, fy) in listOf(0 to 0, n - 7 to 0, 0 to n - 7)) {
        drawRoundRect(Accent, Offset((q + fx + .5f) * u, (q + fy + .5f) * u), Size(6 * u, 6 * u), CornerRadius(1.9f * u), style = Stroke(u))
        drawRoundRect(Ink, Offset((q + fx + 2f) * u, (q + fy + 2f) * u), Size(3 * u, 3 * u), CornerRadius(1.05f * u))
    }
}
private fun isAlignModule(m: QrModules, x: Int, y: Int): Boolean {
    val n = m.n
    if (n < 25) return false
    // alignment patterns of v6 (one at n-7) and v9 (grid) — any 5x5 block that is a function block away from finders / timing
    for (cy in alignCenters(n)) for (cx in alignCenters(n)) {
        if ((cx <= 8 && cy <= 8) || (cx >= n - 9 && cy <= 8) || (cx <= 8 && cy >= n - 9)) continue
        if (x in cx - 2..cx + 2 && y in cy - 2..cy + 2) return true
    }
    return false
}
/** Alignment-pattern centres by symbol size (version 2..14 cover every code this feature draws). */
internal fun alignCenters(n: Int): List<Int> {
    val v = (n - 17) / 4
    val table = mapOf(2 to listOf(6, 18), 3 to listOf(6, 22), 4 to listOf(6, 26), 5 to listOf(6, 30), 6 to listOf(6, 34), 7 to listOf(6, 22, 38), 8 to listOf(6, 24, 42), 9 to listOf(6, 26, 46), 10 to listOf(6, 28, 50),
        11 to listOf(6, 30, 54), 12 to listOf(6, 32, 58), 13 to listOf(6, 34, 62), 14 to listOf(6, 26, 46, 66))
    return table[v] ?: emptyList()
}

private fun DrawScope.drawAlign(m: QrModules, u: Float, q: Float) {
    val n = m.n
    for (cy in alignCenters(n)) for (cx in alignCenters(n)) {
        if ((cx <= 8 && cy <= 8) || (cx >= n - 9 && cy <= 8) || (cx <= 8 && cy >= n - 9)) continue
        drawRoundRect(Ink, Offset((q + cx - 1.5f) * u, (q + cy - 1.5f) * u), Size(4 * u, 4 * u), CornerRadius(1.25f * u), style = Stroke(u))
        drawCircle(Ink, 0.55f * u, Offset((q + cx + .5f) * u, (q + cy + .5f) * u))
    }
}

/** The brand mark (jellyfish) in the 110x90 box of the prototype, drawn at scale [sc] with its origin at [ox],[oy]. */
private fun DrawScope.drawMark(ox: Float, oy: Float, sc: Float) {
    fun rr(x: Float, y: Float, w: Float, h: Float, r: Float) = drawRoundRect(Lume, Offset(ox + x * sc, oy + y * sc), Size(w * sc, h * sc), CornerRadius(r * sc))
    rr(22.5f, 44f, 13f, 34f, 6.5f); rr(39.8f, 44f, 13f, 34f, 6.5f); rr(57.1f, 44f, 13f, 34f, 6.5f); rr(74.4f, 44f, 13f, 34f, 6.5f)
    val dome = Path().apply { arcTo(Rect(ox + 21 * sc, oy + 14 * sc, ox + 89 * sc, oy + 82 * sc), 180f, 180f, true); lineTo(ox + 89 * sc, oy + 53 * sc); lineTo(ox + 21 * sc, oy + 53 * sc); close() }
    drawPath(dome, Lume)
    val eye = Path().apply {
        for (x0 in listOf(33.5f, 61.5f)) { moveTo(ox + x0 * sc, oy + 40 * sc); var x = x0; var up = true; repeat(4) { x += 3.75f; lineTo(ox + x * sc, oy + (if (up) 35 else 40) * sc); up = !up } }
    }
    drawPath(eye, Ink, style = Stroke(3.5f * sc, cap = StrokeCap.Round))
}

/**
 * The rotating styled QR (UX spec component 1). [text] is the core's payload (changes every 30 s); when it changes the old modules sink out in a ripple from the
 * centre and the new ones surface (1.2 s); reduced motion = a 200 ms cross-fade, and six dots replace the tide line. Dark symbol on a light tile always.
 */
@Composable
fun CodeTile(text: String, size: Dp, invite: Boolean = false, periodMs: Long = 30_000) {
    val reduce = LocalReduceMotion.current
    if (BuildConfig.DEV_LINK_PASTE) LaunchedEffect(text) { chat.cipherline.nativeapp.core.ClLog.d("CL_NEAR_QR", text) }
    val modules = remember(text) { QrModules.encode(text) }
    var prev by remember { mutableStateOf<QrModules?>(null) }
    var cur by remember { mutableStateOf(modules) }
    var born by remember { mutableLongStateOf(System.currentTimeMillis()) }
    val progress = remember { Animatable(RIPPLE_MS.toFloat()) }
    val fade = remember { Animatable(1f) }
    LaunchedEffect(text) {
        if (cur === modules) return@LaunchedEffect
        prev = cur; cur = modules; born = System.currentTimeMillis()
        if (reduce) { fade.snapTo(0f); progress.snapTo(RIPPLE_MS.toFloat()); fade.animateTo(1f, tween(200, easing = LinearEasing)); prev = null }
        else { progress.snapTo(0f); progress.animateTo(RIPPLE_MS.toFloat(), tween(RIPPLE_MS, easing = LinearEasing)); prev = null }
    }
    var left by remember { mutableStateOf(1f) }
    LaunchedEffect(text) { while (true) { left = (1f - (System.currentTimeMillis() - born).toFloat() / periodMs).coerceIn(0f, 1f); delay(if (reduce) 1000 else 100) } }
    val n = cur.n
    val pad = 3.2f; val qz = 3f
    val total = n + 2 * qz + 2 * pad
    val density = LocalDensity.current
    Column(Modifier.semantics { role = Role.Image; contentDescription = if (invite) S.inviteA11y else S.codeA11y }, horizontalAlignment = Alignment.CenterHorizontally) {
        Canvas(Modifier.size(size)) {
            val u = this.size.width / total
            val s = n + 2 * qz
            val r = s * 0.09f * u
            // halo (static glow) and the tile
            for ((grow, a) in listOf(1.9f to 0.07f, 1.3f to 0.10f, 0.7f to 0.14f)) drawRoundRect(Lume.copy(alpha = a), Offset((pad - grow) * u, (pad - grow) * u), Size((s + 2 * grow) * u, (s + 2 * grow) * u), CornerRadius(r + grow * u))
            drawRoundRect(Tile, Offset(pad * u, pad * u), Size(s * u, s * u), CornerRadius(r))
            translate(pad * u, pad * u) {
                val t = progress.value
                drawSymbol(cur, prev, t, u, qz, if (prev == null) 1f else fade.value)
                drawAlign(cur, u, qz)
                // centre mark on a cleared square
                val k = cur.clear; val a = cur.clearStart
                drawRoundRect(Tile, Offset((qz + a + .15f) * u, (qz + a + .15f) * u), Size((k - .3f) * u, (k - .3f) * u), CornerRadius(1.6f * u))
                val sc = (k - 1.5f) / 68f * u
                drawMark((qz + a + k / 2f) * u - 55 * sc, (qz + a + k / 2f) * u - 46 * sc, sc)
            }
            // tide line: the membrane as a stroke whose length is the time left on this code (none with reduced motion: the dots say it)
            if (!reduce) {
                val o = 1.25f
                val path = Path().apply { addRoundRect(RoundRect(Rect((pad - o) * u, (pad - o) * u, (pad + s + o) * u, (pad + s + o) * u), CornerRadius(r + o * u))) }
                drawPath(path, Lume.copy(alpha = 0.16f), style = Stroke(0.32f * u))
                val pm = PathMeasure().apply { setPath(path, false) }
                val seg = Path(); pm.getSegment(0f, pm.length * left, seg, true)
                drawPath(seg, Lume, style = Stroke(0.42f * u, cap = StrokeCap.Round))
            }
        }
        Row(Modifier.width(size), horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
            if (reduce) {
                val on = Math.ceil(left * 6.0).toInt()
                Row(horizontalArrangement = Arrangement.spacedBy(5.dp)) { repeat(6) { i -> androidx.compose.foundation.layout.Box(Modifier.size(6.dp).background(if (i < on) Cl.Colors.lume else Cl.Colors.faint.copy(alpha = .45f), CircleShape)) } }
            } else androidx.compose.foundation.layout.Box(Modifier.size(7.dp).background(Cl.Colors.lume, CircleShape))
            androidx.compose.foundation.layout.Spacer(Modifier.width(10.dp))
            ClText(S.newCode, Cl.Roles.caption, ClTone.Tertiary)
        }
    }
}
