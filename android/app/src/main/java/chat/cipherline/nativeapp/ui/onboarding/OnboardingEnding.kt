package chat.cipherline.nativeapp.ui.onboarding

import android.widget.Toast
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClEase
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.glow
import chat.cipherline.nativeapp.ui.Smartphone
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.cl_ffi.TrialBeatFfi

/**
 * The ending (desktop ending/OnboardingEnding.tsx): three true statements, each over its icon,
 * then the honest trial beat under a gold crown, then a dissolve into the app. Tap moves to the
 * next beat; Skip goes straight to the end. Reduce Motion: one still, self-paced page.
 *
 * Statement 3 differs from desktop on purpose: desktop's "Back it up to your own Drive or
 * folder" is not true of the phone yet (no backups here), so the phone says what is.
 */
private const val PI_F = Math.PI.toFloat()

private class Beat(val icon: ClIconData, val title: String, val sub: String, val hold: Long, val gold: Boolean = false, val chips: Boolean = false)

private val STATEMENTS = listOf(
    Beat(ClIcons.Lock, "Every message is end‑to‑end encrypted.", "DMs, group chats and servers. Not even we can read them.", 2420),
    Beat(Smartphone, "Your history lives on your device.", "And you decide how long it stays.", 2200),
    Beat(ClIcons.Key, "Your keys never leave this phone.", "Our servers only pass along sealed messages they can’t open.", 2640),
)

private fun trialBeat(tb: TrialBeatFfi) = Beat(ClIcons.Crown, tb.title, tb.sub, 3000, gold = true, chips = tb.kind == "started")

@Composable
fun OnboardingEnding(deps: OnboardingDeps, state: OnboardingState, onDone: () -> Unit) {
    val reduce = LocalReduceMotion.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var trial by remember { mutableStateOf<TrialBeatFfi?>(null) }
    var trialReady by remember { mutableStateOf(false) }
    var finished by remember { mutableStateOf(false) }
    // The finale (EndingFx.FinaleBurst): ripples + a dot burst + one haptic as the page hands over.
    val finale = remember { Animatable(0f) }
    var finaleJob by remember { mutableStateOf<kotlinx.coroutines.Job?>(null) }
    var origin by remember { mutableStateOf<androidx.compose.ui.geometry.Offset?>(null) }
    // The same tilt as the key sculpture (none under Reduce Motion / Background motion off).
    val calm = rememberCalmMotion()
    val pose = rememberTiltPose(rememberTiltSource(enabled = !calm && !reduce), calm, running = !reduce)

    // The facts for the trial beat: finalize's (the marker), else the live subscription.
    LaunchedEffect(Unit) {
        val m = deps.marker
        val live = runCatching { chat.cipherline.nativeapp.ui.apiObj("GET", "/billing/status") }.getOrNull()
        val status = live?.optString("subscription_status")?.takeIf { it.isNotBlank() && it != "null" }
        val ends = live?.optString("trial_ends_at")?.takeIf { it.isNotBlank() && it != "null" }?.let { runCatching { java.time.Instant.parse(it).toEpochMilli() }.getOrNull() }
        trial = uniffi.cl_ffi.decideTrialBeat(m?.trialGranted, m?.referralApplied, m?.bonusDays, deps.referrer?.username, status, ends, System.currentTimeMillis())
        trialReady = true
    }
    // "Also join the official Cipherline server": joined as the ending starts (best effort).
    LaunchedEffect(Unit) {
        if (!state.joinOfficial) return@LaunchedEffect
        runCatching { Core.engine.joinServer(Core.engine.officialServerInvite()) }
    }

    fun finish(skip: Boolean) {
        // A tap while the finale runs: straight in.
        if (finished) { finaleJob?.cancel(); return }
        finished = true
        scope.launch {
            // Same length as the old fade (700 ms; Skip 260 → 420 ms, so the burst still reads).
            if (!reduce) { val j = launch { finale.animateTo(1f, tween(if (skip) 420 else 720, easing = androidx.compose.animation.core.LinearEasing)) }; finaleJob = j; j.join() }
            state.friendRequestSentTo?.let { Toast.makeText(context, "Friend request sent to $it", Toast.LENGTH_SHORT).show() }
            onDone()
        }
    }

    Box(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize().graphicsLayer {
            val f = finale.value
            alpha = 1f - ClEase.standard.transform((f * 1.3f).coerceAtMost(1f))
            // A tiny anticipation dip, then the page swells away under the burst.
            val s = 1f - 0.035f * kotlin.math.sin(PI_F * (f / 0.16f).coerceIn(0f, 1f)) + 0.08f * ClEase.decelerate.transform(((f - 0.12f) / 0.88f).coerceIn(0f, 1f)); scaleX = s; scaleY = s
        }) {
            if (reduce) StaticEnding(trial, trialReady) { finish(false) }
            else AnimatedEnding(trial, trialReady, pose, calm, onOrigin = { origin = it }, onEnd = { finish(false) })
            if (!reduce) ClButton(
                "Skip", { finish(true) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm,
                modifier = Modifier.align(Alignment.TopEnd).statusBarsPadding().padding(12.dp),
            )
        }
        if (!reduce) FinaleBurst(finale.value, origin)
        // During the finale a tap anywhere goes straight in.
        if (finished && !reduce) Box(Modifier.fillMaxSize().clickable(remember { MutableInteractionSource() }, null) { finish(true) })
    }
}

@Composable
private fun AnimatedEnding(trial: TrialBeatFfi?, trialReady: Boolean, pose: TiltPose, calm: Boolean, onOrigin: (androidx.compose.ui.geometry.Offset) -> Unit, onEnd: () -> Unit) {
    var index by remember { mutableIntStateOf(0) }
    var wake by remember { mutableStateOf<CompletableDeferred<Unit>?>(null) }
    val beats = remember(trial, trialReady) { STATEMENTS + listOfNotNull(trial?.let(::trialBeat)) }
    LaunchedEffect(trialReady) {
        if (!trialReady) return@LaunchedEffect
        for (i in beats.indices) {
            index = i
            val w = CompletableDeferred<Unit>(); wake = w
            withTimeoutOrNull(420 + beats[i].hold) { w.await() }
            wake = null
        }
        delay(200)
        onEnd()
    }
    Box(
        Modifier.fillMaxSize().clickable(remember { MutableInteractionSource() }, null) { wake?.complete(Unit) },
        contentAlignment = Alignment.Center,
    ) {
        if (!trialReady) return@Box
        AnimatedContent(
            index,
            transitionSpec = { (fadeIn(tween(420)) + scaleIn(tween(420, easing = ClEase.decelerate), initialScale = 0.96f)) togetherWith fadeOut(tween(280)) },
            label = "beat",
        ) { i ->
            val b = beats.getOrNull(i) ?: return@AnimatedContent
            BeatView(b, if (i < STATEMENTS.size) i else -1, STATEMENTS.size, hint = true) {
                BeatEmblem(b.icon, if (b.gold) Cl.Colors.glow else Cl.Colors.lume, isKey = b.icon == ClIcons.Key, pose = pose, calm = calm, centre = onOrigin)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun BeatView(b: Beat, i: Int, n: Int, hint: Boolean, emblem: @Composable () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 28.dp).semantics { liveRegion = LiveRegionMode.Polite }, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
        emblem()
        ClText(b.title, Cl.Roles.spaceTitle, align = TextAlign.Center, modifier = Modifier.semantics { heading() })
        ClText(b.sub, Cl.Roles.body, ClTone.Secondary, align = TextAlign.Center)
        if (b.chips) Chips()
        if (i >= 0) Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            repeat(n) { k -> Box(Modifier.size(if (k == i) 18.dp else 6.dp, 6.dp).clip(CircleShape).background(if (k == i) Cl.Colors.lume else Cl.Colors.raise)) }
        }
        if (hint) ClText("Tap for the next one", Cl.Roles.caption, ClTone.Tertiary)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Chips() {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Chip("Video & screen share", null)
        Chip("2 GB uploads", "free: 100 MB")
        Chip("Server storage up to 10 GB", "free: 25 MB")
    }
}

@Composable
private fun Chip(t: String, small: String?) {
    Row(Modifier.background(Cl.Colors.glow.copy(alpha = 0.10f), RoundedCornerShape(10.dp)).border(1.dp, Cl.Colors.glow.copy(alpha = 0.3f), RoundedCornerShape(10.dp)).padding(horizontal = 10.dp, vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        ClText(t, Cl.Roles.labelSm, ClTone.Warm)
        if (small != null) ClText(small, Cl.Roles.caption, ClTone.Tertiary)
    }
}

@Composable
private fun StaticEnding(trial: TrialBeatFfi?, trialReady: Boolean, onOpen: () -> Unit) {
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 22.dp, vertical = 24.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            ClText("Welcome to Cipherline", Cl.Roles.sectionLabel, ClTone.Accent, uppercase = true)
            STATEMENTS.forEach { b ->
                Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    Box(Modifier.size(40.dp).background(Cl.Colors.lume.copy(alpha = 0.10f), RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) { ClIcon(b.icon, 20.dp, Cl.Colors.lume) }
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        ClText(b.title, Cl.Roles.bodyStrong)
                        ClText(b.sub, Cl.Roles.bodySm, ClTone.Secondary)
                    }
                }
            }
            if (trialReady && trial != null) {
                Column(Modifier.fillMaxWidth().background(Cl.Colors.glow.copy(alpha = 0.06f), RoundedCornerShape(16.dp)).border(1.dp, Cl.Colors.glow.copy(alpha = 0.25f), RoundedCornerShape(16.dp)).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        ClIcon(ClIcons.Crown, 20.dp, Cl.Colors.glow)
                        ClText(trial.title, Cl.Roles.bodyStrong, modifier = Modifier.weight(1f))
                    }
                    ClText(trial.sub, Cl.Roles.bodySm, ClTone.Secondary)
                    if (trial.kind == "started") Chips()
                }
            }
            Box(Modifier.height(8.dp).width(1.dp))
        }
        Box(Modifier.fillMaxWidth().padding(horizontal = 18.dp, vertical = 12.dp)) {
            ClButton("Open Cipherline", onOpen, fullWidth = true, icon = ClIcons.ChevronRight)
        }
    }
}
