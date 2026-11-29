package chat.cipherline.nativeapp.ui.auth

import chat.cipherline.nativeapp.design.bright
import android.content.ClipboardManager
import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.rn
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import uniffi.cl_ffi.ClException

/** The server's (or the core's) own words for a failure; a generic line otherwise. */
fun authMessage(e: Throwable): String {
    val m = (e as? ClException)?.message?.takeIf { it.isNotBlank() } ?: return "Something went wrong. Try again."
    // class-validator words ("email must be an email") read like a crash; say it like a person.
    if (m.startsWith("email must be")) return "Enter a valid email address, like name@example.com."
    return m.replaceFirstChar { it.uppercaseChar() }
}

/** Desktop AuthScreen MASCOT_QUIPS — poke Keys. */
private val MASCOT_QUIPS = listOf(
    "shhh — your messages are encrypted.",
    "i can't read your messages. nobody can.",
    "your keys never leave this device.",
    "no, i won't tell. i literally can't.",
    "boop. still encrypted.",
    "i'm a vault, not a snitch.",
)

/**
 * Desktop AuthBrand: Keys floats over the wordmark; a tap wiggles him and he says something
 * (2.6 s), else the tagline. No float / wiggle under Reduce Motion.
 */
@Composable
fun AuthBrand(compact: Boolean = false) {
    val reduce = LocalReduceMotion.current
    val scope = rememberCoroutineScope()
    var quip by remember { mutableStateOf<String?>(null) }
    var n by remember { mutableIntStateOf(0) }
    val wiggle = remember { Animatable(0f) }
    val bob = if (reduce) null else rememberInfiniteTransition(label = "float").animateFloat(0f, 1f, infiniteRepeatable(tween(3200), RepeatMode.Reverse), label = "bob")
    LaunchedEffect(quip) { if (quip != null) { delay(2600); quip = null } }
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        val size = if (compact) 64.dp else 84.dp
        Box(
            Modifier.size(size).graphicsLayer {
                translationY = -(bob?.value ?: 0f) * 5f * density
                rotationZ = wiggle.value
            }.clickable(remember { MutableInteractionSource() }, null) {
                quip = MASCOT_QUIPS[n % MASCOT_QUIPS.size]; n++
                if (!reduce) scope.launch {
                    for (r in listOf(-9f, 7f, -3f, 0f)) wiggle.animateTo(r, spring(Spring.DampingRatioMediumBouncy, Spring.StiffnessHigh))
                }
            }.semantics { contentDescription = "cipherline" },
            contentAlignment = Alignment.Center,
        ) { Image(painterResource(R.drawable.ic_launcher_foreground), null, Modifier.size(size * 2.3f)) }
        ClText("cipherline", Cl.Roles.display.merge(TextStyle(fontSize = if (compact) 26.sp else 32.sp, lineHeight = if (compact) 30.sp else 36.sp)))
        Box(Modifier.height(22.dp).padding(top = 4.dp).semantics { liveRegion = LiveRegionMode.Polite }, contentAlignment = Alignment.Center) {
            if (quip != null) ClText(quip!!, Cl.Roles.labelSm, ClTone.Accent)
            else ClText("encrypted chat for your community", Cl.Roles.bodySm, ClTone.Tertiary)
        }
    }
}

/**
 * One full-screen auth page in desktop's look: the living deep field, Keys + wordmark, and a
 * glassy card (rises in on arrival, grows/shrinks smoothly, shakes on a new error — desktop
 * `auth-shake`; nothing moves under Reduce Motion). Optional back arrow (system back too) and
 * step dots. `bottom` is the action area, pinned above the keyboard and the gesture bar.
 */
@Composable
fun AuthPage(
    title: String,
    subtitle: String? = null,
    onBack: (() -> Unit)? = null,
    shake: String? = null,
    step: Pair<Int, Int>? = null,
    icon: ClIconData? = null,
    bottom: (@Composable ColumnScope.() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    if (onBack != null) BackHandler(onBack = onBack)
    val reduce = LocalReduceMotion.current
    val dx = remember { Animatable(0f) }
    LaunchedEffect(shake) {
        if (shake.isNullOrBlank() || reduce) return@LaunchedEffect
        for (x in listOf(-9f, 8f, -6f, 5f, -3f, 0f)) dx.animateTo(x, tween(55))
    }
    val rise = remember { Animatable(if (reduce) 1f else 0f) }
    LaunchedEffect(Unit) { if (rise.value < 1f) rise.animateTo(1f, tween(360, easing = chat.cipherline.nativeapp.design.ClEase.decelerate)) }
    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        chat.cipherline.nativeapp.ui.onboarding.DeepField()
        Column(Modifier.fillMaxSize().statusBarsPadding().imePadding().navigationBarsPadding()) {
            Row(Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                if (onBack != null) ClIconButton(ClIcons.Back, onBack, "Back") else Box(Modifier.height(48.dp))
                Box(Modifier.weight(1f))
                if (step != null) Box(Modifier.padding(end = 14.dp)) { chat.cipherline.nativeapp.ui.onboarding.StepDots(step.first - 1, step.second) }
            }
            Column(
                Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 18.dp).padding(bottom = 20.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                AuthBrand(compact = icon != null)
                Column(
                    Modifier.fillMaxWidth()
                        .graphicsLayer { translationX = dx.value * density; translationY = (1f - rise.value) * 18f * density; alpha = 0.3f + 0.7f * rise.value }
                        .background(Cl.Colors.deep.copy(alpha = 0.72f), RoundedCornerShape(20.dp))
                        .border(1.dp, Cl.Colors.bright.copy(alpha = 0.10f), RoundedCornerShape(20.dp))
                        .animateContentSize(if (reduce) tween(0) else spring(stiffness = Spring.StiffnessMediumLow))
                        .padding(horizontal = 20.dp, vertical = 22.dp),
                    verticalArrangement = Arrangement.spacedBy(Cl.Spacing.lg.dp),
                ) {
                    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (icon != null) Box(
                            Modifier.padding(bottom = 6.dp).size(56.dp).background(Cl.Colors.lume.copy(alpha = 0.10f), RoundedCornerShape(16.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.2f), RoundedCornerShape(16.dp)),
                            contentAlignment = Alignment.Center,
                        ) { ClIcon(icon, 28.dp, Cl.Colors.lume) }
                        ClText(title, Cl.Roles.title, align = TextAlign.Center, modifier = Modifier.semantics { heading() })
                        if (subtitle != null) ClText(subtitle, Cl.Roles.bodySm, ClTone.Tertiary, align = TextAlign.Center)
                    }
                    content()
                }
            }
            if (bottom != null) Column(Modifier.fillMaxWidth().padding(horizontal = 18.dp).padding(top = 8.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) { bottom() }
        }
    }
}

/**
 * Watches the clipboard for a code, like desktop SlottedCodeInput: whenever this window gains
 * focus (the code screen appears, or the person comes back from their mail / authenticator app),
 * read it once; if [parse] finds a code that was not already tried here, hand it over. Never the
 * same value twice (so a wrong code on the clipboard does not loop), at most 20 fills per screen,
 * 1.5 s apart. Android 12+ shows its own "pasted from clipboard" notice.
 */
/** Codes already taken from the clipboard in this app session (any screen). */
private val usedClipboardCodes = java.util.Collections.synchronizedSet(mutableSetOf<String>())

@Composable
fun ClipboardCodeWatch(enabled: Boolean, parse: (String) -> String?, onCode: (String) -> Unit) {
    val context = LocalContext.current
    val windowInfo = LocalWindowInfo.current
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    val last = remember { mutableStateOf("") }
    val count = remember { mutableIntStateOf(0) }
    val at = remember { mutableStateOf(0L) }
    // Bumped on every return to the foreground (and once on arrival).
    var resumes by remember { mutableIntStateOf(0) }
    androidx.compose.runtime.DisposableEffect(lifecycle) {
        val obs = androidx.lifecycle.LifecycleEventObserver { _, e -> if (e == androidx.lifecycle.Lifecycle.Event.ON_RESUME) resumes++ }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs) }
    }
    val cb by rememberUpdatedState(onCode)
    val p by rememberUpdatedState(parse)
    LaunchedEffect(resumes, enabled) {
        if (!enabled || count.intValue >= 20) return@LaunchedEffect
        // Android only lets the app holding input focus read the clipboard: wait for the window.
        androidx.compose.runtime.snapshotFlow { windowInfo.isWindowFocused }.first { it }
        delay(300)
        val now = System.currentTimeMillis()
        if (now - at.value < 1_500) return@LaunchedEffect
        val text = runCatching { context.getSystemService(ClipboardManager::class.java)?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString() }
            .onFailure { chat.cipherline.nativeapp.core.ClLog.d("ClCode", "clipboard read failed: $it") }.getOrNull()
        chat.cipherline.nativeapp.core.ClLog.d("ClCode", "clipboard check: ${if (text == null) "nothing readable" else "${text.length} chars"}")
        val code = text?.let(p) ?: return@LaunchedEffect
        // Never the same clipboard value twice — on this screen, or on the NEXT one (a reset code
        // left on the clipboard must not be fed to the authenticator step after it).
        if (code == last.value || code in usedClipboardCodes) return@LaunchedEffect
        last.value = code; usedClipboardCodes += code; count.intValue++; at.value = now
        cb(code)
    }
}

/**
 * The one code in the clipboard: a standalone run of [length] digits (a single space or dash in
 * the middle is fine — "123 456", "Your code: 123-456"). Stricter than desktop's "all the digits
 * in the text": that turned a copied referral link (`…/ref/770F39D6`) into the "code" 770396.
 * More than one candidate → nothing.
 */
fun digitsCode(text: String, length: Int = 6): String? {
    if (text.length > 400) return null
    val half = length / 2
    val re = Regex("(?<![A-Za-z0-9])(\\d{$length}|\\d{$half}[ -]\\d{${length - half}})(?![A-Za-z0-9])")
    val hits = re.findAll(text).map { it.value.filter(Char::isDigit) }.distinct().toList()
    return hits.singleOrNull()
}

/** A backup code (`abcd-efgh-ijkl-mnop`, case and dashes/spaces tolerated). */
fun backupCode(text: String): String? = text.trim().lowercase().takeIf { Regex("^[a-z0-9]{4}([- ]?[a-z0-9]{4}){3}$").matches(it) }

/**
 * Desktop SlottedCodeInput: six digit slots over one hidden field. Typing or pasting fills the
 * slots (a paste spreads across them); the last digit submits. A code found on the clipboard
 * (see [ClipboardCodeWatch]) is typed in one slot at a time (55 ms each; at once under Reduce
 * Motion), then submitted, with a "Pasted from clipboard" note. `error` flashes the slots red.
 * Android one-time-code autofill (SMS OTP content type) and the keyboard suggestion strip apply.
 */
@Composable
fun CodeSlots(
    value: String,
    onChange: (String) -> Unit,
    onComplete: (String) -> Unit,
    enabled: Boolean = true,
    error: Boolean = false,
    length: Int = 6,
    autoPaste: Boolean = true,
) {
    val reduce = LocalReduceMotion.current
    val scope = rememberCoroutineScope()
    val focus = remember { FocusRequester() }
    var focused by remember { mutableStateOf(false) }
    var pasted by remember { mutableStateOf(false) }
    var animating by remember { mutableStateOf(false) }
    val current by rememberUpdatedState(value)
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    LaunchedEffect(pasted) { if (pasted) { delay(2600); pasted = false } }
    ClipboardCodeWatch(enabled && autoPaste && !animating, { digitsCode(it, length) }) { code ->
        if (current == code) return@ClipboardCodeWatch
        animating = true; pasted = true
        scope.launch {
            if (reduce) onChange(code) else { onChange(""); for (i in 1..length) { delay(55); onChange(code.take(i)) } }
            animating = false
            onComplete(code)
        }
    }
    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
        Box(contentAlignment = Alignment.Center, modifier = Modifier.fillMaxWidth().clickable(remember { MutableInteractionSource() }, null) { runCatching { focus.requestFocus() } }) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally)) {
                for (i in 0 until length) {
                    val d = value.getOrNull(i)
                    val cursor = focused && enabled && i == value.length
                    val border by animateColorAsState(
                        when { error -> Cl.Colors.flash; d != null -> Cl.Colors.lume.copy(alpha = 0.55f); cursor -> Cl.Colors.lume; else -> Cl.Colors.border },
                        tween(160), label = "slot$i",
                    )
                    Box(
                        Modifier.weight(1f, fill = false).widthIn(max = 46.dp).fillMaxWidth().height(54.dp)
                            .background(if (error) Cl.Colors.flash.copy(alpha = 0.08f) else if (d != null) Cl.Colors.lume.copy(alpha = 0.07f) else Cl.Colors.surface, RoundedCornerShape(12.dp))
                            .border(if (cursor || error) 2.dp else 1.dp, border, RoundedCornerShape(12.dp)),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (d != null) ClText(d.toString(), Cl.Roles.title, if (error) ClTone.Careful else ClTone.Body)
                        else if (cursor) Box(Modifier.width(2.dp).height(22.dp).background(Cl.Colors.lume))
                    }
                }
            }
            // The real field: invisible, on top, so taps, paste and the IME land on it.
            BasicTextField(
                value, { v ->
                    if (animating) return@BasicTextField
                    val digits = v.filter(Char::isDigit).take(length)
                    onChange(digits)
                    if (digits.length == length && digits != value) onComplete(digits)
                },
                enabled = enabled,
                singleLine = true,
                textStyle = Cl.Roles.fieldInput.rn().copy(color = Color.Transparent),
                cursorBrush = SolidColor(Color.Transparent),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { if (value.length == length) onComplete(value) }),
                modifier = Modifier.matchParentSize().focusRequester(focus).onFocusChanged { focused = it.isFocused }
                    .semantics { contentType = ContentType.SmsOtpCode; contentDescription = "$length-digit code" },
            )
        }
        Box(Modifier.height(18.dp).semantics { liveRegion = LiveRegionMode.Polite }) {
            if (pasted) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                ClIcon(ClIcons.Copy, 12.dp, Cl.Colors.lume); ClText("Pasted from clipboard", Cl.Roles.fieldNote, ClTone.Accent)
            }
        }
    }
}

/** A calm info line (green) or error line (coral) under a form. */
@Composable
fun AuthNote(text: String?, error: Boolean = false, warn: Boolean = false) {
    if (text.isNullOrBlank()) return
    ClText(text, Cl.Roles.fieldNote, if (error) ClTone.Careful else if (warn) ClTone.Warm else ClTone.Ok, modifier = Modifier.semantics { if (error) heading() })
}

/** Four segments filled to the zxcvbn score (0–4), desktop's `StrengthBar`. */
@Composable
fun StrengthBar(score: Int, empty: Boolean) {
    val label = if (empty) "" else listOf("Too weak", "Weak", "Okay", "Good", "Strong").getOrElse(score) { "" }
    val tone = if (empty) Cl.Colors.border else when {
        score <= 1 -> Cl.Colors.flash
        score == 2 -> Cl.Colors.glow
        else -> Cl.Colors.ok
    }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for (i in 0 until 4) {
                val on = !empty && i < maxOf(score, 1)
                val c by animateColorAsState(if (on) tone else Cl.Colors.border, label = "seg$i")
                Box(Modifier.weight(1f).height(5.dp).background(c, RoundedCornerShape(3.dp)))
            }
        }
        if (label.isNotEmpty()) ClText(label, Cl.Roles.fieldNote, if (score >= 3) ClTone.Ok else if (score == 2) ClTone.Warm else ClTone.Careful)
    }
}

/** Seconds left on a resend cooldown; `restart(60)` starts it. */
class Countdown(val seconds: Int, val restart: (Int) -> Unit)

@Composable
fun rememberCountdown(initial: Int = 0): Countdown {
    var left by remember { mutableIntStateOf(initial) }
    var gen by remember { mutableIntStateOf(0) }
    LaunchedEffect(gen) {
        while (left > 0) { delay(1000); left-- }
    }
    return Countdown(left) { left = it; gen++ }
}
