package chat.cipherline.nativeapp.ui.onboarding

import android.content.Intent
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.R
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.popIn
import kotlinx.coroutines.launch
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.MyReferralFfi

/**
 * Step 4: Bring one friend (desktop steps/InviteStep.tsx). Three variants: the person came with
 * a referral ("<name> brought you in." + a one-tap friend request, never automatic); otherwise
 * their own link (Copy, and the phone's share sheet); and live, a friend who just signed up with
 * that link. A server invite carried through signup and "Also join the official Cipherline
 * server" sit underneath. "Open Cipherline" goes to the ending.
 */
private enum class Req { Idle, Sending, Sent, Failed }

@Composable
fun InviteStep(deps: OnboardingDeps, state: OnboardingState, onNext: () -> Unit, onBack: (() -> Unit)?) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val referrer = deps.referrer
    val referrerTag = referrer?.let { formatTag(it.username, it.discriminator?.toInt()) }
    var refReq by remember { mutableStateOf(if (referrerTag != null && state.friendRequestSentTo == referrerTag) Req.Sent else Req.Idle) }
    var referral by remember { mutableStateOf<MyReferralFfi?>(null) }
    var referralLoaded by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf(false) }
    var friend by remember { mutableStateOf<Pair<String, Int?>?>(null) }
    var joins by remember { mutableIntStateOf(0) }
    var friendReq by remember { mutableStateOf(Req.Idle) }
    var confetti by remember { mutableIntStateOf(0) }

    LaunchedEffect(referrer) {
        if (referrer != null) return@LaunchedEffect
        referral = runCatching { Core.engine.myReferral() }.getOrNull()
        referralLoaded = true
    }
    // Live: a friend finished signup with this link (`referral:redeemed`).
    LaunchedEffect(referrer) {
        if (referrer != null) return@LaunchedEffect
        Core.events.collect { e ->
            if (e is EngineEventFfi.ReferralRedeemed) {
                friend = e.username to e.discriminator?.toInt(); joins++; friendReq = Req.Idle; confetti++
            }
        }
    }

    fun send(tag: String, set: (Req) -> Unit, isReferrer: Boolean) {
        set(Req.Sending)
        scope.launch {
            val res = try { Core.engine.sendFriendRequest(tag); Req.Sent } catch (e: Exception) {
                if (e.message?.contains("already", true) == true) Req.Sent else Req.Failed
            }
            set(res)
            if (res == Req.Sent) state.friendRequestSentTo = tag
            if (isReferrer) runCatching { Core.engine.clearReferrer() }
        }
    }
    fun share(url: String) {
        val i = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, url)
        runCatching { context.startActivity(Intent.createChooser(i, "Share your link")) }
        Nudges.noteInviteShared()
    }

    val (eyebrow, title, lede) = when {
        referrer != null -> Triple("You were referred", "${referrer.username} brought you in.", "You signed up with $referrerTag’s link. Add them so they’re in your friends list when you arrive.")
        friend != null -> Triple("Bring your people", "${friend!!.first} joined with your link!", "${formatTag(friend!!.first, friend!!.second)} just signed up with your link." + uniffi.cl_ffi.joinTally(referral?.let { it.count + joins.toUInt() }))
        else -> Triple("Bring your people", "Bring one friend.", "Cipherline is better with the people you actually talk to. When a friend signs up with your link, you both get 7 days of Pro. Up to 5 friends.")
    }

    Box {
        StepPage(eyebrow, title, lede, onBack, onNext, nextLabel = "Open Cipherline") {
            when {
                referrer != null -> {
                    val code = deps.marker?.referralCode
                    val bonus = deps.marker?.bonusDays?.toInt()
                    RefChip(code ?: referrerTag!!, if (bonus != null && bonus > 0) "+$bonus days of Pro for you both" else null)
                    if (bonus == 0) ClText("No bonus days came with this code.", Cl.Roles.caption, ClTone.Tertiary)
                    FriendBox(referrer.username, referrerTag!!, refReq) { send(referrerTag, { refReq = it }, true) }
                }
                friend != null -> {
                    val n = referral?.let { it.count + joins.toUInt() }
                    referral?.let { RefChip(it.code, if (uniffi.cl_ffi.joinEarnedBonus(n)) "+7 days of Pro for you both" else null, usedBy = friend!!.first) }
                    val tag = formatTag(friend!!.first, friend!!.second)
                    FriendBox(friend!!.first, tag, friendReq, canSend = friend!!.second != null) { send(tag, { friendReq = it }, false) }
                }
                else -> LinkBox(referral, referralLoaded, copied, onCopy = {
                    referral?.let {
                        val cm = context.getSystemService(android.content.ClipboardManager::class.java)
                        cm?.setPrimaryClip(android.content.ClipData.newPlainText("Cipherline link", it.url)); copied = true
                        Nudges.noteInviteShared()
                    }
                }, onShare = { referral?.let { share(it.url) } })
            }
            deps.pendingInvite?.let { InviteRow(it) }
            // "Also join the official Cipherline server" (joined when the ending starts).
            Row(
                Modifier.fillMaxWidth().background(Cl.Colors.deep.copy(alpha = 0.92f), RoundedCornerShape(16.dp)).padding(horizontal = 14.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Box(Modifier.size(38.dp).clip(RoundedCornerShape(12.dp)).background(Cl.Colors.sink), contentAlignment = Alignment.Center) {
                    Image(painterResource(R.drawable.ic_launcher_foreground), null, Modifier.size(72.dp))
                }
                Column(Modifier.weight(1f)) {
                    ClText("Also join the official Cipherline server", Cl.Roles.rowTitle)
                    ClText("News, help and other people trying Cipherline.", Cl.Roles.caption, ClTone.Tertiary)
                }
                ClToggle(state.joinOfficial, { state.joinOfficial = it })
            }
        }
        ConfettiBurst(confetti)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RefChip(code: String, bonus: String?, usedBy: String? = null) {
    FlowRow(
        Modifier.popIn(0.8f).background(Cl.Colors.lume.copy(alpha = 0.08f), RoundedCornerShape(14.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.3f), RoundedCornerShape(14.dp)).padding(horizontal = 12.dp, vertical = 9.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        ClText(code, Cl.Roles.monoStrong, ClTone.Accent)
        if (usedBy != null) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) { ClIcon(ClIcons.Check, 13.dp, Cl.Colors.ok, strokeWidth = 3f); ClText("used by $usedBy", Cl.Roles.labelSm, ClTone.Ok) }
        else Box(Modifier.background(Cl.Colors.lume, RoundedCornerShape(6.dp)).padding(horizontal = 7.dp, vertical = 2.dp)) { ClText("APPLIED", Cl.Roles.chip, ClTone.OnAccent) }
        if (bonus != null) ClText(bonus, Cl.Roles.labelSm, ClTone.Warm)
    }
}

@Composable
private fun FriendBox(name: String, tag: String, state: Req, canSend: Boolean = true, onSend: () -> Unit) {
    Column(
        Modifier.fillMaxWidth().background(Cl.Colors.deep.copy(alpha = 0.92f), RoundedCornerShape(16.dp)).padding(14.dp).semantics { liveRegion = LiveRegionMode.Polite },
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        when (state) {
            Req.Sent -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) { ClIcon(ClIcons.Check, 16.dp, Cl.Colors.ok, strokeWidth = 3f); ClText("Friend request sent to $tag", Cl.Roles.bodyStrong, ClTone.Ok) }
            Req.Failed -> { ClText("Couldn’t send that one", Cl.Roles.bodyStrong); ClText("You can still add $tag from Friends.", Cl.Roles.caption, ClTone.Tertiary) }
            else -> {
                ClText("Add $name as a friend?", Cl.Roles.bodyStrong)
                ClText(if (canSend) "Nothing is sent until you tap." else "You can add them from Friends when you arrive.", Cl.Roles.caption, ClTone.Tertiary)
                if (canSend) ClButton("Send friend request", onSend, variant = ClButtonVariant.Ghost, icon = ClIcons.AddFriend, loading = state == Req.Sending, fullWidth = true)
            }
        }
    }
}

@Composable
private fun LinkBox(referral: MyReferralFfi?, loaded: Boolean, copied: Boolean, onCopy: () -> Unit, onShare: () -> Unit) {
    Column(
        Modifier.fillMaxWidth().background(Cl.Colors.deep.copy(alpha = 0.92f), RoundedCornerShape(16.dp)).padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        ClText("Your link", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
        if (loaded && referral == null) {
            ClText("We couldn’t load your link just now. It stays in Finish setting up and in Settings.", Cl.Roles.bodySm, ClTone.Secondary)
            return@Column
        }
        Row(
            Modifier.fillMaxWidth().background(Cl.Colors.sink, RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(12.dp)).padding(horizontal = 12.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (referral == null) {
                ClText("cipherline.chat/ref/", Cl.Roles.mono, ClTone.Secondary)
                Box(Modifier.width(72.dp).height(12.dp).background(Cl.Colors.raise, RoundedCornerShape(4.dp)))
            } else {
                val (prefix, code) = uniffi.cl_ffi.splitReferralLink(referral.url).let { it[0] to it[1] }
                ClText(prefix, Cl.Roles.mono, ClTone.Secondary, maxLines = 1)
                ClText(code, Cl.Roles.monoStrong, ClTone.Accent, maxLines = 1)
            }
        }
        chat.cipherline.nativeapp.design.ClButtonRow {   // usability2 #3: side by side when both labels fit, else stacked
            ClButton(if (copied) "Copied" else "Copy", onCopy, icon = if (copied) ClIcons.Check else ClIcons.Copy, enabled = referral != null, variant = if (copied) ClButtonVariant.Ok else ClButtonVariant.Primary)
            ClButton("Share", onShare, icon = ClIcons.Share, enabled = referral != null, variant = ClButtonVariant.Ghost)
        }
        ClText("You can just continue: the link stays in Finish setting up and in Settings.", Cl.Roles.caption, ClTone.Tertiary)
    }
}

/** "You're invited to <server>." — the real name from the invite preview. */
@Composable
private fun InviteRow(code: String) {
    var name by remember { mutableStateOf<String?>(null) }
    var done by remember { mutableStateOf(false) }
    LaunchedEffect(code) { name = runCatching { Core.engine.invitePreview(code).name }.getOrNull(); done = true }
    Row(
        Modifier.fillMaxWidth().background(Cl.Colors.deep.copy(alpha = 0.92f), RoundedCornerShape(16.dp)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.18f), RoundedCornerShape(16.dp)).padding(14.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(42.dp).background(Cl.Colors.lume.copy(alpha = 0.12f), CircleShape), contentAlignment = Alignment.Center) {
            if (name != null) ClText(name!!.take(1).uppercase(), Cl.Roles.title, ClTone.Accent) else ClIcon(ClIcons.Link, 20.dp, Cl.Colors.lume)
        }
        Column(Modifier.weight(1f)) {
            if (!done) Box(Modifier.width(150.dp).height(14.dp).background(Cl.Colors.raise, RoundedCornerShape(4.dp)))
            else ClText("You’re invited to ${name ?: "a server"}", Cl.Roles.bodyStrong)
            ClText("We’ll ask if you want to join as soon as the app opens.", Cl.Roles.caption, ClTone.Tertiary)
        }
    }
}
