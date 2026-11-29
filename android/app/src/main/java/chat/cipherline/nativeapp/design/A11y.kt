package chat.cipherline.nativeapp.design

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.onFocusEvent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.isSpecified
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.A11yPrefsFfi

/**
 * Settings → Accessibility, applied app-wide (desktop staging `components/a11y/A11yRuntime.tsx` +
 * `utils/a11y`; spec `docs/specs/accessibility.md`). The rules are the core's (`cl_sync::a11y`); this
 * file only carries the stored choices to the screen:
 *  - [ProvideA11y] at the root: the interface size (a density multiplier, held to what the screen can lay
 *    out), the OS Bold text adjustment, reduced motion ([LocalReduceMotion], the OS setting
 *    always wins) and celebrations ([LocalCelebrationReduced]);
 *  - [A11y.face] (the chosen Font, applied by `rn()` / message styles — code and per-message fonts are left
 *    alone), [A11y.messageStyle] for conversation text (size × the OS font scale within bounds, line and letter
 *    spacing), [A11y.groupGap] / [A11y.compact] for the message rows;
 *  - [Modifier.clFocusRing], [A11y.noticeDelay], [A11y.uses24h] and the animated-image modes.
 * Colour is not touched here: desktop has no colour-changing accessibility setting (high contrast is a
 * theme, owned by the themes work).
 */
object A11y {
    /** Desktop's defaults (an unreadable or signed-out store reads as these). */
    val Defaults = A11yPrefsFfi(
        msgTextPx = 15u, density = "cozy", font = "default", leading = "normal", tracking = "normal",
        focusAlways = false, underlineLinks = false, timeFormat = "auto", toast = "normal", groupGap = null,
        groupGapEffective = 12u, reduceMotion = "system", animatedImages = null, effects = true,
    )

    var prefs by mutableStateOf(Defaults)
        private set
    /** The phone's mirror of desktop's legacy "Automatically play GIFs" (`appearance.autoplay_gifs`). */
    var legacyAutoplayGifs by mutableStateOf(true)
        private set
    /** The OS "Remove animations" (animator duration scale 0), kept live by [ProvideA11y]. */
    var osReduced by mutableStateOf(false)
        internal set
    /** Interface size as stored on THIS device (desktop: device-level `uiScale`). */
    var uiScaleStored by mutableIntStateOf(100)
        private set
    /** What the screen can hold, and what is applied (set by [ProvideA11y] from the configuration). */
    var uiScaleMax by mutableIntStateOf(100)
        internal set
    var uiScaleEffective by mutableIntStateOf(100)
        internal set
    /** Conversation text multiplier on top of the OS font scale (core `message_text_factor`). */
    var messageFactor by mutableFloatStateOf(1f)
        internal set

    private const val DEVICE_PREFS = "cl_a11y_device"
    private const val UI_SCALE_KEY = "uiScale"

    /** Re-reads the account's choices (after sign-in, sign-out, a restore). Safe from any thread. */
    suspend fun reload() {
        val (p, g) = withContext(Dispatchers.IO) {
            val p = runCatching { if (Core.isOpen) Core.engine.a11yPrefs() else null }.getOrNull() ?: Defaults
            val g = runCatching { if (Core.isOpen) Core.engine.setting("appearance.autoplay_gifs") else null }.getOrNull()?.toBooleanStrictOrNull() ?: true
            p to g
        }
        withContext(Dispatchers.Main) { prefs = p; legacyAutoplayGifs = g }
    }

    fun loadDevice(context: Context) {
        val raw = context.getSharedPreferences(DEVICE_PREFS, Context.MODE_PRIVATE).getString(UI_SCALE_KEY, null)
        uiScaleStored = uniffi.cl_ffi.a11yUiScaleEffective(raw, 200u).toInt()
    }

    fun setUiScale(context: Context, percent: Int) {
        if (percent.toUInt() !in uniffi.cl_ffi.a11yUiScaleSteps()) return
        context.getSharedPreferences(DEVICE_PREFS, Context.MODE_PRIVATE).edit().putString(UI_SCALE_KEY, percent.toString()).apply()
        uiScaleStored = percent
    }

    /** One readability value (desktop key, e.g. `cipherline_a11y_font`); applied at once, stored validated. */
    fun set(key: String, value: String?) {
        val ok = runCatching { Core.engine.setA11ySetting(key, value) }.getOrDefault(false)
        if (ok) prefs = runCatching { Core.engine.a11yPrefs() }.getOrDefault(prefs)
    }

    /** A Motion & effects field (`reduce` | `images` | `effects`). Animated images also mirror the legacy GIF switch (desktop `setImageMode`). */
    fun setMotion(field: String, value: String) {
        val ok = runCatching { Core.engine.setA11yMotion(field, value) }.getOrDefault(false)
        if (!ok) return
        if (field == "images") {
            runCatching { Core.engine.setSetting("appearance.autoplay_gifs", (value == "always").toString()) }
            legacyAutoplayGifs = value == "always"
        }
        prefs = runCatching { Core.engine.a11yPrefs() }.getOrDefault(prefs)
    }

    val reduced: Boolean get() = uniffi.cl_ffi.a11yEffectiveReducedMotion(prefs.reduceMotion, osReduced)
    val celebrationReduced: Boolean get() = reduced || !prefs.effects
    val compact: Boolean get() = prefs.density == "compact"
    val groupGap: Dp get() = prefs.groupGapEffective.toInt().dp

    /** `always` | `hover` | `never` for `gif` | `emoji` | `avatar` (desktop `useImageMode`). */
    fun imageMode(category: String): String = A11yRules.imageMode(prefs.animatedImages, category, legacyAutoplayGifs, reduced)

    /** Profile pictures, banners and server icons only stop for "Never" (they keep their own rules otherwise). */
    val avatarsMayAnimate: Boolean get() = imageMode("avatar") != "never"

    /** Conversation text: size, line spacing and letter spacing (desktop `--cl-msg-text-*`, readability.css). */
    fun messageStyle(base: TextStyle): TextStyle = face(A11yRules.messageStyle(base, messageFactor, prefs.leading == "relaxed", prefs.tracking == "wide"))

    /** A conversation piece with its own base size (reply quote, system row): size only. */
    fun messageSized(base: TextStyle): TextStyle = face(A11yRules.messageStyle(base, messageFactor, false, false))

    fun uses24h(context: Context): Boolean =
        uniffi.cl_ffi.a11yUses24Hour(prefs.timeFormat, android.text.format.DateFormat.is24HourFormat(context))

    /** The clock pattern ("h:mm a" / "HH:mm", the locale's best form) for every time of day the app writes. */
    fun clockPattern(context: Context, locale: java.util.Locale = java.util.Locale.getDefault()): String =
        android.text.format.DateFormat.getBestDateTimePattern(locale, if (uses24h(context)) "Hm" else "hma")

    /** The phone's own 12 / 24-hour setting (refreshed by [ProvideA11y]), for callers without a Context. */
    var system24h by mutableStateOf(false)
        internal set

    /** A time of day in the user's format ("9:41 PM" / "21:41"): profile local time, status "clears at", time zone lists. */
    fun clockText(t: java.time.temporal.TemporalAccessor, locale: java.util.Locale = java.util.Locale.getDefault()): String {
        val h24 = uniffi.cl_ffi.a11yUses24Hour(prefs.timeFormat, system24h)
        return java.time.format.DateTimeFormatter.ofPattern(android.text.format.DateFormat.getBestDateTimePattern(locale, if (h24) "Hm" else "hma"), locale).format(t)
    }

    /**
     * Waits as long as an in-app notice should stay (desktop "Pop-up duration"): Normal = [baseMs], Long = twice,
     * "Until I close them" = forever (the notice's own close / swipe ends it). Never shorter than the phone's own
     * "Time to take action" setting (Android's recommended timeout).
     */
    suspend fun noticeDelay(context: Context, baseMs: Long) {
        val ms = uniffi.cl_ffi.a11yToastDurationMs(baseMs.toULong(), prefs.toast).toLong()
        if (ms == 0L) awaitCancellation()
        delay(A11yRules.atLeastOs(ms, osRecommendedTimeout(context, ms)))
    }

    private fun osRecommendedTimeout(context: Context, ms: Long): Long {
        if (android.os.Build.VERSION.SDK_INT < 29) return ms
        val am = context.getSystemService(Context.ACCESSIBILITY_SERVICE) as? android.view.accessibility.AccessibilityManager ?: return ms
        return runCatching {
            am.getRecommendedTimeoutMillis(ms.toInt(), android.view.accessibility.AccessibilityManager.FLAG_CONTENT_TEXT or android.view.accessibility.AccessibilityManager.FLAG_CONTENT_CONTROLS).toLong()
        }.getOrDefault(ms)
    }

    // ── fonts (desktop readability.css: OFL faces bundled, nothing downloaded) ──
    val atkinson = FontFamily(Font(R.font.msg_atkinson_hyperlegible_400_normal, FontWeight(400)), Font(R.font.msg_atkinson_hyperlegible_700_normal, FontWeight(700)),
        Font(R.font.msg_atkinson_hyperlegible_400_italic, FontWeight(400), FontStyle.Italic), Font(R.font.msg_atkinson_hyperlegible_700_italic, FontWeight(700), FontStyle.Italic))
    val lexend = FontFamily(Font(R.font.a11y_lexend_400_normal, FontWeight(400)), Font(R.font.a11y_lexend_700_normal, FontWeight(700)))
    val openDyslexic = FontFamily(Font(R.font.a11y_opendyslexic_400_normal, FontWeight(400)), Font(R.font.a11y_opendyslexic_700_normal, FontWeight(700)))

    /** The OS Bold text weight adjustment (300 when on), set by [ProvideA11y]. */
    var boldAdjust by mutableIntStateOf(0)
        internal set

    /**
     * The chosen Font (desktop `data-a11y-font`) and the OS Bold text applied to a style: the app's own faces
     * (Nunito body, Fredoka display) become the chosen face; code (mono) and per-message fonts keep theirs.
     * Applied where text is drawn: [rn] (every `ClText`), [messageStyle] (messages), the composer.
     */
    fun face(s: TextStyle): TextStyle {
        val to = familyFor(prefs.font)
        val f = s.fontFamily
        val swap = to != null && (f == null || f == Cl.Fonts.nunito || f == Cl.Fonts.fredoka)
        val adj = boldAdjust
        if (!swap && adj == 0) return s
        // OpenDyslexic is drawn very large and wide for its size: desktop gives it `size-adjust: 88%` (readability.css).
        val size = if (swap && to === openDyslexic && s.fontSize.isSpecified) s.fontSize * 0.88f else s.fontSize
        return s.copy(fontFamily = if (swap) to else f, fontSize = size, fontWeight = if (adj != 0) A11yRules.adjustWeight(s.fontWeight ?: FontWeight.Normal, adj) else s.fontWeight)
    }

    fun familyFor(font: String): FontFamily? = when (font) { "atkinson" -> atkinson; "lexend" -> lexend; "opendyslexic" -> openDyslexic; else -> null }
}

/** Celebrations and effects: drawn as their still end state (reduced motion OR the effects switch off). */
val LocalCelebrationReduced = staticCompositionLocalOf { false }


/**
 * The root of every screen: everything Accessibility changes app-wide. Re-reads the account's choices when
 * [accountKey] changes (sign-in / sign-out / account switch).
 */
@Composable
fun ProvideA11y(accountKey: Any?, content: @Composable () -> Unit) {
    val context = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(Unit) { A11y.loadDevice(context) }
    LaunchedEffect(accountKey) { A11y.reload() }
    A11y.osReduced = rememberSystemReducesMotion(context)
    A11y.system24h = android.text.format.DateFormat.is24HourFormat(context)
    val conf = LocalConfiguration.current
    val base = LocalDensity.current
    val max = remember(conf.screenWidthDp, conf.screenHeightDp) { uniffi.cl_ffi.a11yUiScaleMax(conf.screenWidthDp.toFloat(), conf.screenHeightDp.toFloat()).toInt() }
    val eff = minOf(A11y.uiScaleStored, max)
    A11y.uiScaleMax = max
    A11y.uiScaleEffective = eff
    val p = A11y.prefs
    A11y.messageFactor = remember(p.msgTextPx, base.fontScale) { uniffi.cl_ffi.a11yMessageTextFactor(p.msgTextPx, base.fontScale) }
    val density = remember(base, eff) { if (eff == 100) base else Density(base.density * eff / 100f, base.fontScale) }
    // OS Bold text (Android 12+): Compose does not apply `fontWeightAdjustment` by itself; [A11y.face] does.
    A11y.boldAdjust = if (android.os.Build.VERSION.SDK_INT >= 31) conf.fontWeightAdjustment.takeIf { it != android.content.res.Configuration.FONT_WEIGHT_ADJUSTMENT_UNDEFINED } ?: 0 else 0
    val reduced = A11y.reduced
    CompositionLocalProvider(
        LocalDensity provides density,
        LocalReduceMotion provides reduced,
        LocalCelebrationReduced provides (reduced || !p.effects),
    ) { content() }
}

/**
 * "Always show focus outline" (desktop `data-a11y-focus="on"`): a strong 2 dp lume ring, drawn 2 dp outside
 * whatever has keyboard / switch-access focus. Off leaves the control's own focus indication alone.
 */
fun Modifier.clFocusRing(radius: Dp = 12.dp): Modifier = composed {
    var focused by remember { mutableStateOf(false) }
    val on = A11y.prefs.focusAlways
    this.onFocusEvent { focused = it.isFocused }.then(
        if (on && focused) Modifier.drawWithContent {
            drawContent()
            val o = 2.dp.toPx() + 1.dp.toPx()
            val r = radius.toPx() + o
            drawRoundRect(Cl.Colors.lume, Offset(-o, -o), Size(size.width + 2 * o, size.height + 2 * o), CornerRadius(r, r), style = Stroke(2.dp.toPx()))
        } else Modifier,
    )
}

/** Pure glue between the core's answers and Compose (unit-tested in `A11yRulesTest`). */
object A11yRules {
    /** Mirrors core `effective_image_mode` (tested against the same table). */
    fun imageMode(stored: String?, category: String, legacyAutoplayGifs: Boolean, reduced: Boolean): String {
        val base = when {
            stored == "always" || stored == "hover" || stored == "never" -> stored
            category == "gif" && !legacyAutoplayGifs -> "hover"
            else -> "always"
        }
        return if (reduced && base == "always") "hover" else base
    }

    /** Desktop: `font-size: var(--cl-msg-text-px)`; relaxed leading = 1.25x line height; wide = .06em tracking. */
    fun messageStyle(base: TextStyle, factor: Float, relaxed: Boolean, wide: Boolean): TextStyle {
        if (factor == 1f && !relaxed && !wide) return base
        val size = if (base.fontSize.isSpecified) base.fontSize * factor else base.fontSize
        var line: TextUnit = base.lineHeight
        if (line.isSpecified) line = line * factor * (if (relaxed) 1.25f else 1f)
        val tracking = if (wide) 0.06.em else base.letterSpacing
        return base.copy(fontSize = size, lineHeight = line, letterSpacing = tracking)
    }

    /**
     * OS Bold text: the platform adds `adjust` (300 when on) to every weight. The result ends in 1 (701, not 700 —
     * the same face is picked) so a style that passes through twice (a message style drawn with `rn()`) is not
     * made bolder again.
     */
    fun adjustWeight(w: FontWeight, adjust: Int): FontWeight =
        if (adjust == 0 || w.weight % 10 == 1) w else FontWeight(((w.weight + adjust) / 10 * 10 + 1).coerceIn(1, 991))

    /** Never shorter than the OS timeout. */
    fun atLeastOs(ms: Long, os: Long): Long = maxOf(ms, os)

    /** A slider index ↔ a step (desktop `uiScaleAt` / `uiScaleIndex`). */
    fun stepAt(steps: List<Int>, index: Float): Int = steps[index.toInt().coerceIn(0, steps.size - 1)]
    fun indexOf(steps: List<Int>, value: Int, default: Int): Int = steps.indexOf(value).takeIf { it >= 0 } ?: steps.indexOf(default).coerceAtLeast(0)
}

/** Lucide-style "accessibility" glyph (a person, arms out) for the Settings row; drawn on the 24-unit grid. */
val A11yIcon = ClIconData(listOf(
    ClIconPath("M13.8 4.5C13.8 5.494 12.994 6.3 12 6.3C11.006 6.3 10.2 5.494 10.2 4.5C10.2 3.506 11.006 2.7 12 2.7C12.994 2.7 13.8 3.506 13.8 4.5Z", false, true),
    ClIconPath("M5 9L12 10L19 9", false, true),
    ClIconPath("M12 10L12 14.5L8.5 21", false, true),
    ClIconPath("M12 14.5L15.5 21", false, true),
))
