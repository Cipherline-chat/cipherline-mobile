package chat.cipherline.nativeapp.ui.onboarding

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClEase
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.flow.MutableStateFlow
import uniffi.cl_ffi.OnboardingMarkerFfi
import uniffi.cl_ffi.OnboardingMeFfi

/**
 * The round-6 first-run setup (desktop components/onboarding/OnboardingFlow.tsx):
 * storage → privacy → profile → bring a friend → the ending. Runs AFTER sign-in, over the app,
 * so every choice saves through the app's real settings; a quit mid-way resumes at the same step
 * (the core's marker), and a server-side `username_pending` reopens it on another device.
 */
val ONBOARDING_STEPS = listOf("storage", "privacy", "profile", "invite")

/** State that crosses steps (desktop OnboardingFlowState). */
class OnboardingState {
    var avatarBytes by mutableStateOf<ByteArray?>(null)
    var bannerBytes by mutableStateOf<ByteArray?>(null)
    var username by mutableStateOf<String?>(null)
    var discriminator by mutableStateOf<Int?>(null)
    var bio by mutableStateOf("")
    var friendRequestSentTo by mutableStateOf<String?>(null)
    var joinOfficial by mutableStateOf(true) // on by default (owner 2026-11-24); the toggle can switch it off
}

/** What the host knows: the finalize facts (marker), /auth/me, the referrer, a carried invite. */
class OnboardingDeps(
    val marker: OnboardingMarkerFfi?,
    val me: OnboardingMeFfi?,
    val referrer: uniffi.cl_ffi.ReferrerFfi?,
    val pendingInvite: String?,
)

/** Is the setup up right now (nudges and prompts stay away while it is). */
object OnboardingGate {
    val active = MutableStateFlow(false)
    /** The host has answered "is the setup needed?" (yes → [active] is up, no / finished → down). The standalone
     *  storage prompt waits for this: a new account has no marker yet, so before it resolves it looks like a device that never chose. */
    val resolved = MutableStateFlow(false)
}

/**
 * The gate (desktop useOnboardingGate): latched open once up, until the ending finishes — the
 * profile step clearing `username_pending` must not close it mid-flow.
 */
@Composable
fun OnboardingHost(onDone: () -> Unit) {
    var start by remember { mutableStateOf<String?>(null) }
    var me by remember { mutableStateOf<OnboardingMeFfi?>(null) }
    var checked by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        // Off the UI thread: these wait for the store lock a first sync holds (daily-fixes: 261 ms on Main right after sign-in).
        start = withContext(Dispatchers.IO) { runCatching { Core.engine.onboardingMarker()?.step }.getOrNull() }
        me = runCatching { Core.engine.onboardingMe() }.getOrNull()
        if (start == null) start = withContext(Dispatchers.IO) { runCatching { Core.engine.onboardingStartStep(me?.usernamePending) }.getOrNull() }
        checked = true
    }
    val s = start
    if (s == null) {
        if (checked) LaunchedEffect(Unit) { OnboardingGate.active.value = false; OnboardingGate.resolved.value = true; onDone() }
        return
    }
    // active BEFORE resolved, in one effect: the storage prompt must never see "resolved && !active" while the setup is up.
    LaunchedEffect(Unit) { OnboardingGate.active.value = true; OnboardingGate.resolved.value = true }
    val deps = remember(me) {
        OnboardingDeps(
            marker = runCatching { Core.engine.onboardingMarker() }.getOrNull(),
            me = me,
            referrer = runCatching { Core.engine.referrer() }.getOrNull()?.takeIf { it.discriminator != null },
            pendingInvite = Attribution.pendingInvite(),
        )
    }
    OnboardingFlow(deps, s) {
        runCatching { Core.engine.finishOnboarding() }
        OnboardingGate.active.value = false
        onDone()
    }
}

@Composable
fun OnboardingFlow(deps: OnboardingDeps, initialStep: String, onDone: () -> Unit) {
    val reduce = LocalReduceMotion.current
    val state = remember { OnboardingState() }
    var step by remember { mutableStateOf(if (initialStep == "ending") "invite" else initialStep) }
    var ending by remember { mutableStateOf(initialStep == "ending") }
    var dir by remember { mutableStateOf(1) }
    val idx = ONBOARDING_STEPS.indexOf(step).coerceAtLeast(0)
    val activity = LocalContext.current as? android.app.Activity

    fun goTo(next: String, d: Int) {
        runCatching { Core.engine.setOnboardingStep(next) }
        // Leaving step 4 forward: the referrer friend-request offer has had its one moment.
        if (next == "ending") { runCatching { Core.engine.clearReferrer() }; ending = true; return }
        dir = d; step = next
    }
    val onNext = { goTo(ONBOARDING_STEPS.getOrNull(idx + 1) ?: "ending", 1) }
    val onBack: (() -> Unit)? = if (idx > 0) ({ goTo(ONBOARDING_STEPS[idx - 1], -1) }) else null

    // System back: the previous step; on the first step the app goes to the background (the
    // setup is the way in, there is nothing behind it).
    BackHandler(enabled = !ending) { if (onBack != null) onBack() else activity?.moveTaskToBack(true) }

    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        DeepField()
        if (ending) {
            OnboardingEnding(deps, state, onDone)
        } else {
            Column(Modifier.fillMaxSize().statusBarsPadding()) {
                // Lockup + step progress.
                Row(Modifier.fillMaxWidth().padding(start = 18.dp, end = 18.dp, top = 10.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Lockup()
                    Spacer(Modifier.weight(1f))
                    StepDots(idx, ONBOARDING_STEPS.size)
                }
                AnimatedContent(
                    targetState = step,
                    transitionSpec = {
                        if (reduce) ContentTransform(fadeIn(tween(0)), fadeOut(tween(0)))
                        else (slideInHorizontally(tween(Cl.Timings.viewEnter.toInt() + 60, easing = ClEase.decelerate)) { w -> dir * w / 5 } + fadeIn(tween(Cl.Timings.viewEnter.toInt()))) togetherWith
                            (slideOutHorizontally(tween(Cl.Timings.modalExit.toInt())) { w -> -dir * w / 6 } + fadeOut(tween(Cl.Timings.plainExit.toInt())))
                    },
                    modifier = Modifier.weight(1f),
                    label = "ob-step",
                ) { s ->
                    when (s) {
                        "storage" -> StorageStep(onNext, onBack)
                        "privacy" -> PrivacyStep(onNext, onBack)
                        "profile" -> ProfileStep(deps, state, onNext, onBack)
                        else -> InviteStep(deps, state, onNext, onBack)
                    }
                }
            }
        }
    }
}

/** One step's page: scrolling copy, and the action row pinned above the keyboard / gesture bar. */
@Composable
fun StepPage(
    eyebrow: String,
    title: String,
    lede: String?,
    onBack: (() -> Unit)?,
    onNext: () -> Unit,
    nextLabel: String = "Continue",
    nextEnabled: Boolean = true,
    loading: Boolean = false,
    error: String? = null,
    header: (@Composable ColumnScope.() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(Modifier.fillMaxSize().imePadding()) {
        Column(
            Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 22.dp).padding(top = 14.dp, bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            header?.invoke(this)
            ClText(eyebrow, Cl.Roles.sectionLabel, ClTone.Accent, uppercase = true)
            ClText(title, Cl.Roles.spaceTitle, modifier = Modifier.semantics { heading() })
            if (lede != null) ClText(lede, Cl.Roles.body, ClTone.Secondary)
            content()
        }
        // Action bar: thumb-reachable, never under the keyboard or the gesture bar.
        Column(
            Modifier.fillMaxWidth().background(Brush.verticalGradient(listOf(Color.Transparent, Cl.Colors.abyss.copy(alpha = 0.92f), Cl.Colors.abyss)))
                .navigationBarsPadding().padding(horizontal = 18.dp).padding(top = 8.dp, bottom = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (error != null) ClText(error, Cl.Roles.fieldNote, ClTone.Careful, modifier = Modifier.semantics { stateDescription = "Error" })
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                if (onBack != null) ClButton("Back", onBack, variant = ClButtonVariant.Ghost, icon = ClIcons.ChevronLeft, enabled = !loading)
                ClButton(nextLabel, onNext, modifier = Modifier.weight(1f), enabled = nextEnabled, loading = loading, fullWidth = true)
            }
        }
    }
}

/** The Keys mark + wordmark. */
@Composable
fun Lockup() {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        Box(Modifier.size(34.dp).clip(CircleShape), contentAlignment = Alignment.Center) {
            Image(painterResource(R.drawable.ic_launcher_foreground), null, Modifier.size(64.dp))
        }
        ClText("Cipherline", Cl.Roles.topBarTitle)
    }
}

@Composable
fun StepDots(index: Int, count: Int) {
    Row(
        horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.semantics { contentDescription = "Step ${index + 1} of $count" },
    ) {
        repeat(count) { i ->
            val w by animateFloatAsState(if (i == index) 22f else 7f, tween(260, easing = ClEase.standard), label = "dot")
            Box(Modifier.height(7.dp).width(w.dp).clip(CircleShape).background(if (i <= index) Cl.Colors.lume else Cl.Colors.raise))
        }
    }
}

/** The deep-field backdrop: abyss, a teal aurora, slow rising bubbles (none under Reduce Motion). */
@Composable
fun DeepField() {
    val reduce = LocalReduceMotion.current
    val t = if (reduce) null else rememberInfiniteTransition(label = "field").animateFloat(0f, 1f, infiniteRepeatable(tween(18_000, easing = LinearEasing), RepeatMode.Restart), label = "drift")
    val bubbles = remember { List(14) { i -> Triple((i * 37 % 100) / 100f, 3f + (i * 13 % 7), (i * 53 % 100) / 100f) } }
    Canvas(Modifier.fillMaxSize()) {
        drawRect(Brush.radialGradient(listOf(Cl.Colors.lume.copy(alpha = 0.10f), Color.Transparent), center = Offset(size.width * 0.85f, size.height * 0.05f), radius = size.width * 0.9f))
        drawRect(Brush.radialGradient(listOf(Color(0xFF5E8EE0).copy(alpha = 0.08f), Color.Transparent), center = Offset(size.width * 0.05f, size.height * 0.75f), radius = size.width))
        val p = t?.value ?: 0.35f
        for ((x, r, off) in bubbles) {
            val y = 1f - ((p + off) % 1f)
            drawCircle(Cl.Colors.lume.copy(alpha = 0.05f + 0.06f * (1f - y)), radius = r * density, center = Offset(size.width * x + kotlin.math.sin((p + off) * 6.28f) * 12f * density, size.height * y))
        }
    }
}

/** A white card on the deep field (desktop `.card`). */
@Composable
fun ObCard(label: String?, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxWidth().background(Cl.Colors.deep.copy(alpha = 0.92f), androidx.compose.foundation.shape.RoundedCornerShape(16.dp))
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (label != null) ClText(label, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(bottom = 4.dp))
        content()
    }
}

/** The small "i" footnote (desktop `.foot`). */
@Composable
fun Foot(text: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        chat.cipherline.nativeapp.design.ClIcon(ClIcons.Info, 13.dp, Cl.Colors.faint, modifier = Modifier.padding(top = 3.dp))
        ClText(text, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.weight(1f))
    }
}
