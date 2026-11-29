package chat.cipherline.nativeapp.ui.onboarding

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.rotate
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlin.math.cos
import kotlin.math.sin

/**
 * The kit's `.cl-conf` burst (desktop authConfetti): 22 particles out from a point, 850 ms, in
 * lume / flash / glow / ok. Each new `trigger` value fires once; nothing under Reduce Motion.
 * `originY` is a fraction of the height (desktop fires from roughly where the button sits).
 */
@Composable
fun ConfettiBurst(trigger: Int, originY: Float = 0.6f) {
    if (trigger <= 0 || chat.cipherline.nativeapp.design.LocalCelebrationReduced.current) return
    val t = remember(trigger) { Animatable(0f) }
    val parts = remember(trigger) {
        List(22) { i ->
            val ang = (Math.PI * 2 * i / 22 + Math.random() * 0.4).toFloat()
            val dist = (60 + Math.random() * 95).toFloat()
            Triple(ang, dist, (Math.random() * 600 - 300).toFloat())
        }
    }
    LaunchedEffect(trigger) { t.animateTo(1f, tween(850, easing = LinearEasing)) }
    if (t.value >= 1f) return
    val colors = listOf(Cl.Colors.lume, Cl.Colors.flash, Cl.Colors.glow, Cl.Colors.ok)
    Canvas(Modifier.fillMaxSize()) {
        val o = Offset(size.width / 2, size.height * originY)
        val p = t.value
        val ease = 1f - (1f - p) * (1f - p) * (1f - p)
        parts.forEachIndexed { i, (ang, dist, rot) ->
            val dx = cos(ang) * dist * density * ease
            val dy = (sin(ang) * dist - 30f) * density * ease + 60f * density * p * p
            val c = o + Offset(dx, dy)
            rotate(rot * p, c) {
                drawRect(colors[i % colors.size].copy(alpha = 1f - p * p), c - Offset(3f * density, 4f * density), Size(6f * density, 8f * density))
            }
        }
    }
}
