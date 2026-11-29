@file:OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package chat.cipherline.nativeapp.ui.onboarding

import android.content.ClipData
import android.content.ClipboardManager
import android.widget.Toast
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import chat.cipherline.nativeapp.ui.WhileStarted
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.PILL_HEIGHT_DP
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.NudgeFfi
import uniffi.cl_ffi.NudgeSnapshotFfi

/**
 * First-week nudges (desktop utils/firstWeekNudges.ts + hooks/useFirstWeekNudges.ts): at most
 * one gentle card a day, only during the account's first 7 days, only while the person is
 * actively here (foreground, touched in the last 45 s), never in a call, in Do Not Disturb or
 * during the setup, and not in the first 2 minutes of a session. "Getting-started tips" in
 * Settings → Notifications turns them off. The core decides (cl-sync onboarding.rs); this shows.
 *
 * Desktop's "friends in voice" and "Message yourself" kinds are not offered on the phone yet
 * (no note-to-self chat here; voice presence lives in the server views).
 */
object Nudges {
    /** Copying / sharing a referral or invite link counts as acting on "invite a friend". */
    fun noteInviteShared() { runCatching { Core.engine.recordNudgeRetired("no_friends") } }
}

@Composable
fun NudgeHost(onOpenChat: (ConversationFfi) -> Unit, onOpenInvite: (String) -> Unit, onFriends: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val reduce = LocalReduceMotion.current
    val onboarding by OnboardingGate.active.collectAsState()
    val sessionStart = remember { System.currentTimeMillis() }
    var shownThisSession by remember { mutableStateOf(false) }
    var createdAt by remember { mutableStateOf<Long?>(null) }
    var current by remember { mutableStateOf<NudgeFfi?>(null) }
    val joined = remember { mutableStateListOf<String>() }

    LaunchedEffect(Unit) {
        // /auth/me can fail while the socket is still coming up: retry a few times.
        repeat(5) { if (createdAt == null) { createdAt = runCatching { Core.engine.onboardingMe().createdAtMs }.getOrNull(); if (createdAt == null) delay(15_000) } }
    }
    LaunchedEffect(Unit) {
        Core.events.collect { e -> if (e is EngineEventFfi.ReferralRedeemed) joined.add(e.username) }
    }
    // Re-evaluate every 20 s (cheap: local state only). battery-3: WhileStarted: nothing can be shown while the app is off screen, so this is
    // three core reads every 20 s for as long as the backgrounded process lived (composition outlives a stopped activity).
    WhileStarted(createdAt) {
        val created = createdAt ?: return@WhileStarted
        while (true) {
            delay(20_000)
            if (current != null) continue
            val (friends, servers) = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.friends() }.getOrNull() to runCatching { Core.engine.servers() }.getOrNull() }
            val call = chat.cipherline.nativeapp.calls.CallManager.state.value
            val snap = NudgeSnapshotFfi(
                nowMs = System.currentTimeMillis(),
                today = java.time.LocalDate.now().toString(),
                accountCreatedAtMs = created,
                sessionStartedAtMs = sessionStart,
                shownThisSession = shownThisSession,
                active = chat.cipherline.nativeapp.core.Push.foreground && chat.cipherline.nativeapp.ui.ScreenLock.inactiveFor() < 45_000,
                typing = false,
                dnd = chat.cipherline.nativeapp.ui.OwnStatus.cached().status == "dnd",
                inCall = call !is chat.cipherline.nativeapp.calls.CallManager.State.Idle,
                uiBusy = onboarding || chat.cipherline.nativeapp.ui.ScreenLock.isLocked(),
                friendsLoaded = friends != null,
                friendCount = (friends?.accepted?.size ?: 0).toUInt(),
                serversLoaded = servers != null,
                serverCount = (servers?.size ?: 0).toUInt(),
                pendingFriendJoined = joined.toList(),
                // No note-to-self chat on the phone: never offer "Message yourself".
                hasOwnMessage = true,
            )
            val n = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.evaluateNudge(snap) }.getOrNull() }
            if (n == null) continue
            kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.recordNudgeShown(n.kind, snap.today) } }
            if (n.kind == "friend_joined") joined.remove(n.username)
            shownThisSession = true
            current = n
        }
    }
    // Untouched, a nudge goes away on its own after 20 s.
    LaunchedEffect(current) { if (current != null) { delay(20_000); current = null } }

    fun act(n: NudgeFfi) {
        runCatching { Core.engine.recordNudgeRetired(n.kind) }
        current = null
        scope.launch {
            when (n.kind) {
                "friend_joined" -> {
                    val p = runCatching { Core.engine.friends()?.accepted?.firstOrNull { it.username == n.username } }.getOrNull()
                    val conv = p?.let { runCatching { Core.engine.openDm(it.userId) }.getOrNull() }
                    if (conv != null) onOpenChat(conv) else onFriends()
                }
                "no_friends" -> {
                    val r = runCatching { Core.engine.myReferral() }.getOrNull()
                    if (r != null) {
                        context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(ClipData.newPlainText("Cipherline link", r.url))
                        Toast.makeText(context, "Invite link copied", Toast.LENGTH_SHORT).show()
                    } else onFriends()
                }
                "no_server" -> onOpenInvite(runCatching { Core.engine.officialServerInvite() }.getOrDefault("zKKaUldlWXo"))
            }
        }
    }

    val navInset = with(LocalDensity.current) { WindowInsets.navigationBars.getBottom(this).toDp() }
    Box(Modifier.fillMaxSize()) {
    AnimatedVisibility(
        current != null && !onboarding,
        modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = maxOf(18.dp, navInset + 8.dp) + PILL_HEIGHT_DP.dp + 12.dp).padding(horizontal = 12.dp),
        enter = if (reduce) fadeIn(tween(120)) else slideInVertically(tween(260)) { it / 2 } + fadeIn(tween(260)),
        exit = if (reduce) fadeOut(tween(120)) else slideOutVertically(tween(180)) { it / 2 } + fadeOut(tween(180)),
    ) {
        val n = current ?: return@AnimatedVisibility
        Row(
            Modifier.fillMaxWidth().background(Cl.Colors.deep, RoundedCornerShape(18.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.3f), RoundedCornerShape(18.dp))
                .padding(start = 14.dp, top = 12.dp, bottom = 12.dp, end = 4.dp).semantics { liveRegion = LiveRegionMode.Polite },
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                ClText(n.title, Cl.Roles.bodyStrong)
                ClText(n.body, Cl.Roles.caption, ClTone.Secondary)
                androidx.compose.foundation.layout.FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(top = 6.dp)) {
                    ClButton(n.action, { act(n) }, size = ClButtonSize.Sm)
                    ClButton("Don’t show these", {
                        runCatching { Core.engine.setSetting("notif.tips", "false") }; current = null
                    }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
                }
            }
            ClIconButton(ClIcons.Close, { runCatching { Core.engine.recordNudgeRetired(n.kind) }; current = null }, "Dismiss")
        }
    }
    }
}
