package chat.cipherline.nativeapp.ui.onboarding

import android.os.Build
import android.view.HapticFeedbackConstants
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClEase
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.glow
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.sin
import kotlin.random.Random
import kotlinx.coroutines.launch

/**
 * The ending's emblem (one per beat): the icon in its lume disc, now with a ring of dots that gathers
 * around it as the beat arrives (staggered, a little overshoot), the icon popping in on a bouncy spring,
 * and the same tilt as the key sculpture ([KeyTilt]): the disc and its ring part in parallax and the
 * disc leans a few degrees. The keys beat shows the dot key itself instead of a line icon.
 * [centre] receives the emblem's centre in root coordinates (the finale bursts from there).
 */
@Composable
internal fun BeatEmblem(icon: ClIconData, color: Color, isKey: Boolean, pose: TiltPose, calm: Boolean, centre: (Offset) -> Unit) {
    val pop = remember { Animatable(if (calm) 1f else 0.45f) }
    val ring = remember { Animatable(if (calm) 1f else 0f) }
    LaunchedEffect(Unit) {
        if (calm) return@LaunchedEffect
        kotlinx.coroutines.coroutineScope {
            launch { pop.animateTo(1f, spring(dampingRatio = 0.42f, stiffness = 320f)) }
            launch { ring.animateTo(1f, androidx.compose.animation.core.tween(900, easing = androidx.compose.animation.core.LinearEasing)) }
        }
    }
    val dots = remember { RingDots() }
    val keyCloud = remember(isKey) { if (isKey) KeyCloud(seed = 23) else null }
    val keyRenderer = remember(keyCloud) { keyCloud?.let { KeyRenderer(it) } }
    val keyFrame = remember { KeyRenderer.Frame().apply { keyOnly = true; keyReady = true; keyStart = 0f; sealAge = -1f } }
    val start = remember { pose.t }
    Box(
        Modifier.size(172.dp).onGloballyPositioned { centre(it.boundsInRoot().center) },
        contentAlignment = Alignment.Center,
    ) {
        // The dot ring (deeper layer: it moves further than the disc).
        Canvas(Modifier.fillMaxSize().graphicsLayer {
            pose.frame.value
            translationX = KeyTilt.layerShiftX(pose.state, 1f, 14.dp.toPx()); translationY = KeyTilt.layerShiftY(pose.state, 1f, 14.dp.toPx())
        }) {
            pose.frame.value
            dots.draw(this, (pose.t - start), ring.value, color, calm)
        }
        // The disc + icon (nearer layer: a smaller shift, and it leans with the phone).
        Box(
            Modifier.size(132.dp).graphicsLayer {
                pose.frame.value
                translationX = KeyTilt.layerShiftX(pose.state, 0.45f, 14.dp.toPx()); translationY = KeyTilt.layerShiftY(pose.state, 0.45f, 14.dp.toPx())
                rotationY = pose.state.x * 9f; rotationX = pose.state.y * 9f
                cameraDistance = 14f * density
                scaleX = pop.value; scaleY = pop.value; alpha = ((pop.value - 0.45f) / 0.3f).coerceIn(0f, 1f)
            }.glow(color.copy(alpha = 0.35f), 40.dp, 66.dp).background(color.copy(alpha = 0.08f), CircleShape).border(1.dp, color.copy(alpha = 0.35f), CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            if (keyRenderer != null) Canvas(Modifier.size(104.dp)) {
                pose.frame.value
                keyFrame.tSec = pose.t - start + 2f   // the key arrives whole (the privacy step built it)
                keyFrame.calm = calm; keyFrame.pose = pose.state; keyFrame.fade = 1f
                keyRenderer.draw(this, keyFrame)
            } else ClIcon(icon, 58.dp, color, strokeWidth = 1.7f)
        }
    }
}

/** 40 dots on a ring that fly in from scattered spots, then drift round and twinkle. */
private class RingDots {
    private val n = 40
    private val ang = FloatArray(n); private val sr = FloatArray(n); private val sa = FloatArray(n); private val d = FloatArray(n); private val ph = FloatArray(n)
    init {
        val r = Random(5)
        for (i in 0 until n) { ang[i] = i * 2f * PI.toFloat() / n + r.nextFloat() * 0.06f; sr[i] = 1.6f + r.nextFloat() * 0.9f; sa[i] = r.nextFloat() * 2f * PI.toFloat(); d[i] = r.nextFloat() * 0.35f; ph[i] = r.nextFloat() * 6.28f }
    }
    fun draw(s: androidx.compose.ui.graphics.drawscope.DrawScope, t: Float, ring: Float, color: Color, calm: Boolean) = with(s) {
        val c = Offset(size.width / 2, size.height / 2); val R = size.minDimension * 0.46f
        val spin = if (calm) 0f else t * 0.25f
        for (i in 0 until n) {
            val p = ((ring - d[i]) / 0.6f).coerceIn(0f, 1f)
            val e = easeOutBack(p, 1.6f)
            val a = ang[i] + spin
            val tx = cos(a) * R; val ty = sin(a) * R
            val fx = cos(sa[i]) * R * sr[i]; val fy = sin(sa[i]) * R * sr[i]
            val x = fx + (tx - fx) * e; val y = fy + (ty - fy) * e
            val tw = if (calm) 1f else 0.6f + 0.4f * sin(t * 2.4f + ph[i])
            drawCircle(color.copy(alpha = (0.75f * tw * smooth01(p * 3f)).coerceIn(0f, 1f)), (if (i % 5 == 0) 2.4f else 1.6f) * density, c + Offset(x, y))
        }
    }
}

/**
 * The finale: the moment the ending hands over to the app. Two lume ripples roll out from the last
 * emblem, ~70 dots burst outward on playful curves and fade, and one light haptic lands at the peak.
 * [p] is 0..1 over the finale; the caller fades/zooms the page under it.
 */
@Composable
internal fun FinaleBurst(p: Float, origin: Offset?) {
    val view = LocalView.current
    val burst = remember { Burst() }
    LaunchedEffect(p >= 0.16f) {
        if (p >= 0.16f && !burst.buzzed) {
            burst.buzzed = true
            view.performHapticFeedback(if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.VIRTUAL_KEY)
        }
    }
    if (p <= 0f) return
    Canvas(Modifier.fillMaxSize()) {
        val o = origin ?: Offset(size.width / 2, size.height * 0.42f)
        val far = size.maxDimension
        // The flash: a soft lume bloom at the emblem in the first beat of the burst.
        val fl = (1f - p / 0.3f).coerceIn(0f, 1f) * smooth01(p / 0.06f)
        if (fl > 0f) drawCircle(androidx.compose.ui.graphics.Brush.radialGradient(listOf(Cl.Colors.lumeHi.copy(alpha = 0.45f * fl), Color.Transparent), o, 140f * density), 140f * density, o)
        for (k in 0..1) {
            val q = ((p - k * 0.14f) / 0.86f).coerceIn(0f, 1f)
            if (q <= 0f || q >= 1f) continue
            val r = far * 0.9f * ClEase.decelerate.transform(q)
            drawCircle(Cl.Colors.lumeHi.copy(alpha = (1f - q) * (if (k == 0) 0.55f else 0.3f)), r, o, style = Stroke((3f - 2f * q) * density))
            drawCircle(Cl.Colors.lume.copy(alpha = (1f - q) * 0.07f), r, o)
        }
        for (i in 0 until burst.n) {
            val q = ((p - burst.d[i]) / (1f - burst.d[i])).coerceIn(0f, 1f)
            if (q <= 0f) continue
            val e = 1f - exp(-q * 4f)
            val dist = far * 0.55f * burst.v[i] * e
            val a = burst.a[i] + burst.curl[i] * q
            val pos = o + Offset(cos(a) * dist, sin(a) * dist + q * q * 40f * density)
            val col = if (burst.gold[i]) Cl.Colors.glow else Cl.Colors.lumeHi
            drawCircle(col.copy(alpha = (1f - q * q).coerceIn(0f, 1f)), burst.r[i] * density * (1f - 0.45f * q), pos)
        }
    }
}

private class Burst {
    val n = 96
    val a = FloatArray(n); val v = FloatArray(n); val d = FloatArray(n); val r = FloatArray(n); val curl = FloatArray(n); val gold = BooleanArray(n)
    var buzzed = false
    init {
        val rnd = Random(9)
        for (i in 0 until n) {
            a[i] = rnd.nextFloat() * 2f * PI.toFloat(); v[i] = 0.35f + rnd.nextFloat() * 0.75f; d[i] = rnd.nextFloat() * 0.12f
            r[i] = 2.2f + rnd.nextFloat() * 3.4f; curl[i] = (rnd.nextFloat() - 0.5f) * 1.4f; gold[i] = rnd.nextFloat() < 0.2f
        }
    }
}
