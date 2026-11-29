package chat.cipherline.nativeapp.design

import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

// ── motion ──

/**
 * Reduced motion: true when the OS says "remove animations" (animator duration scale 0). Compose
 * already shortens its own animations to the system scale; components consult this for what the
 * scale does not cover — infinite loops (typing dots, presence ping), the press bloom, the wake
 * pop — and cut instead of animating, keeping the end state visible.
 */
val LocalReduceMotion = androidx.compose.runtime.staticCompositionLocalOf { false }

fun systemReducesMotion(context: android.content.Context): Boolean =
    android.provider.Settings.Global.getFloat(context.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f

/** Reanimated `withSpring({ stiffness, damping, mass })` → Compose (damping ratio = c / 2√(km)). */
fun <T> clSpring(stiffness: Float = Cl.Springs.Cl.stiffness, damping: Float = Cl.Springs.Cl.damping, mass: Float = Cl.Springs.Cl.mass): FiniteAnimationSpec<T> =
    spring(dampingRatio = damping / (2f * kotlin.math.sqrt(stiffness * mass)), stiffness = stiffness / mass)

fun easing(curve: FloatArray) = CubicBezierEasing(curve[0], curve[1], curve[2], curve[3])

object ClEase {
    val standard = easing(Cl.Easings.standard)
    val decelerate = easing(Cl.Easings.decelerate)
    val easeOut = easing(Cl.Easings.easeOut)
    val segmentOvershoot = easing(Cl.Easings.segmentOvershoot)
    val glide = easing(Cl.Easings.glide)
    /** Reanimated `Easing.inOut(Easing.ease)`. */
    val sine = CubicBezierEasing(0.42f, 0f, 0.58f, 1f)
}

fun <T> clTween(ms: Float, curve: CubicBezierEasing = ClEase.standard): AnimationSpec<T> = tween(ms.toInt(), easing = curve)

fun lerp(a: Color, b: Color, t: Float): Color = androidx.compose.ui.graphics.lerp(a, b, t.coerceIn(0f, 1f))

val Float.pt: Dp get() = this.dp

// ── text ────────────────────────────────────────────────────────────────────────────────

/**
 * A text tone. App themes: [color] follows the active theme (accent / status tones are their readable `-text`
 * shades, equal to the fills in Dark); [darkColor] is the static Dark value used inside a dark island.
 */
enum class ClTone(private val pick: () -> Color, private val dark: () -> Color) {
    Body({ Cl.Colors.text }, { ClDark.Colors.text }), Secondary({ Cl.Colors.muted }, { ClDark.Colors.muted }),
    Tertiary({ Cl.Colors.faint }, { ClDark.Colors.faint }), Accent({ Cl.Colors.lumeText }, { ClDark.Colors.lume }),
    Careful({ Cl.Colors.flashText }, { ClDark.Colors.flash }), Warm({ Cl.Colors.glowText }, { ClDark.Colors.glow }),
    Ok({ Cl.Colors.okText }, { ClDark.Colors.ok }), OnAccent({ Cl.Colors.onLume }, { ClDark.Colors.onLume }),
    OnCareful({ Cl.Colors.onFlash }, { ClDark.Colors.onFlash });

    val color: Color get() = pick()
    val darkColor: Color get() = dark()
}

/** RN line boxes: centred, untrimmed, no font padding — so a role's lineHeight is the row height. */
fun TextStyle.rn(): TextStyle = A11y.face(merge(
    TextStyle(
        platformStyle = PlatformTextStyle(includeFontPadding = false),
        lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
    ),
))   // + Settings → Accessibility → Font and the OS Bold text (A11y.face)

/** `ClText`: a typographic ROLE plus a TONE. */
@Composable
fun ClText(
    text: String,
    role: TextStyle = Cl.Roles.body,
    tone: ClTone = ClTone.Body,
    modifier: Modifier = Modifier,
    color: Color? = null,
    align: TextAlign? = null,
    maxLines: Int = Int.MAX_VALUE,
    uppercase: Boolean = false,
) {
    Text(
        text = if (uppercase) text.uppercase() else text,
        modifier = modifier,
        style = role.rn(),
        // App themes: an accent / status colour used as text reads as its `-text` shade; a dark island paints Dark.
        color = if (LocalClIsland.current) (color ?: tone.darkColor) else readableText(color ?: tone.color),
        textAlign = align,
        maxLines = maxLines,
        overflow = if (maxLines == Int.MAX_VALUE) TextOverflow.Clip else TextOverflow.Ellipsis,
    )
}

// ── icons ───────────────────────────────────────────────────────────────────────────────

data class ClIconPath(val d: String, val fill: Boolean, val stroke: Boolean)
class ClIconData(val paths: List<ClIconPath>) {
    /** Parsed once: the generator emits only absolute M/L/C/Q/Z. */
    val parsed: List<Triple<Path, Boolean, Boolean>> by lazy { paths.map { Triple(parsePath(it.d), it.fill, it.stroke) } }
}

internal fun parsePath(d: String): Path {
    val path = Path()
    val nums = ArrayList<Float>(8)
    var cmd = ' '
    fun flush() {
        when (cmd) {
            'M' -> path.moveTo(nums[0], nums[1])
            'L' -> path.lineTo(nums[0], nums[1])
            'C' -> path.cubicTo(nums[0], nums[1], nums[2], nums[3], nums[4], nums[5])
            'Q' -> path.quadraticTo(nums[0], nums[1], nums[2], nums[3])
            'Z' -> path.close()
        }
        nums.clear()
    }
    var i = 0
    while (i < d.length) {
        val c = d[i]
        when {
            c.isLetter() -> { if (cmd != ' ') flush(); cmd = c; i++ }
            c == ' ' || c == ',' -> i++
            else -> {
                var j = i + 1
                while (j < d.length && (d[j].isDigit() || d[j] == '.' || d[j] == 'e')) j++
                nums.add(d.substring(i, j).toFloat())
                i = j
            }
        }
    }
    if (cmd != ' ') flush()
    return path
}

/** An icon from the generated set, drawn on its 24-unit grid with round caps and joins. */
@Composable
fun ClIcon(icon: ClIconData, size: Dp = 20.dp, color: Color = Cl.Colors.text, strokeWidth: Float = 2.2f, modifier: Modifier = Modifier) {
    val parsed = remember(icon) { icon.parsed }
    // App themes: an accent / status icon keeps 3:1 on the theme's grounds (identity in Dark and inside dark islands).
    @Suppress("NAME_SHADOWING") val color = if (LocalClIsland.current) color else readableIcon(color)
    Canvas(modifier.size(size)) {
        val s = this.size.width / 24f
        scale(s, s, pivot = androidx.compose.ui.geometry.Offset.Zero) {
            for ((p, fill, stroke) in parsed) {
                if (fill) drawPath(p, color, style = Fill)
                if (stroke) drawPath(p, color, style = Stroke(width = strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round))
            }
        }
    }
}

/**
 * [systemReducesMotion], kept live: the user can flip "Remove animations" (or the developer
 * animator scale) while the app runs, and the activity is not recreated for it — read once at
 * start, the app kept animating pages / pops after Reduce Motion was turned on (usability U9).
 */
@Composable
fun rememberSystemReducesMotion(context: android.content.Context): Boolean {
    val state = remember { androidx.compose.runtime.mutableStateOf(systemReducesMotion(context)) }
    androidx.compose.runtime.DisposableEffect(context) {
        val uri = android.provider.Settings.Global.getUriFor(android.provider.Settings.Global.ANIMATOR_DURATION_SCALE)
        val observer = object : android.database.ContentObserver(android.os.Handler(android.os.Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) { state.value = systemReducesMotion(context) }
        }
        context.contentResolver.registerContentObserver(uri, false, observer)
        onDispose { context.contentResolver.unregisterContentObserver(observer) }
    }
    return state.value
}
