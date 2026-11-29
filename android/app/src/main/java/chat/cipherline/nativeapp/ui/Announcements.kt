package chat.cipherline.nativeapp.ui

import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.ClickableText
import androidx.compose.runtime.Composable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import org.json.JSONObject
import uniffi.cl_ffi.EngineEventFfi

// Admin-authored announcement banners (desktop AnnouncementBanners / useAnnouncements / bannerStack),
// merged with the billing banners (past-due, trial countdown) into ONE host under the status bar.
// The server resolves every targeting rule; the client only maps presets, drops what this device
// dismissed (per account, bounded to 200 ids, in the encrypted store) and caps the stack at two.

internal data class GateBanner(
    val id: String,
    val priority: Int,
    val tone: String,                    // neutral | info | warning | danger
    val title: String?,
    val body: String,
    val icon: ClIconData,
    val endsIn: String? = null,
    val action: Pair<String, () -> Unit>? = null,
    val dismissLabel: String = "Dismiss",
    val onDismiss: (() -> Unit)? = null,
    /** Admin announcements start collapsed (one line, tap to expand); billing banners are NOT collapsible. */
    val collapsible: Boolean = false,
)

/** Desktop priorities: danger 85 / warning 68 / info 58 / neutral 55; billing past-due 90, trial 64 / 50. */
private fun announcementPriority(tone: String) = when (tone) { "danger" -> 85; "warning" -> 68; "info" -> 58; else -> 55 }

private fun announcementIcon(name: String?, tone: String): ClIconData = when (name) {
    "megaphone", "bell" -> ClIcons.Bell
    "info", "coffee" -> ClIcons.Info
    "alert-triangle" -> ClIcons.Warning
    "alert-octagon", "alert-circle" -> ClIcons.Error
    "calendar-clock", "calendar" -> ClIcons.Calendar
    "shield" -> ClIcons.Shield
    "shield-alert" -> ClIcons.ShieldAlert
    "sparkles", "party-popper", "gift", "star", "heart" -> ClIcons.Star
    "rocket" -> ClIcons.Upload
    "wrench" -> ClIcons.Wrench
    "zap" -> ClIcons.Signal
    "clock" -> ClIcons.Clock
    "tag" -> ClIcons.Hash
    "check-circle-2" -> ClIcons.Success
    "flag" -> ClIcons.Pin
    else -> when (tone) { "danger" -> ClIcons.Error; "warning" -> ClIcons.Warning; "info" -> ClIcons.Info; else -> ClIcons.Bell }
}

internal class BannerHostState(val items: List<GateBanner>) {
    val showing: Boolean get() = items.isNotEmpty()

    @Composable
    fun Host() {
        if (items.isEmpty()) return
        var expanded by remember { mutableStateOf(false) }
        val shown = if (expanded) items else items.take(2)
        Column(Modifier.fillMaxWidth().padding(horizontal = 10.dp).padding(top = 6.dp, bottom = 4.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            shown.forEach { androidx.compose.runtime.key(it.id) { BannerCard(it) } }
            if (items.size > 2) {
                ClText(if (expanded) "Show fewer" else "+${items.size - 2} more", Cl.Roles.chip, ClTone.Accent, Modifier.align(Alignment.End).clickable { expanded = !expanded }.padding(horizontal = 8.dp, vertical = 6.dp))
            }
        }
    }
}

@Composable
private fun BannerCard(b: GateBanner) {
    val (accent, bg) = when (b.tone) {
        "danger" -> Cl.Colors.flash to Cl.Colors.flash.copy(alpha = 0.10f)
        "warning" -> Cl.Colors.glow to Cl.Colors.glow.copy(alpha = 0.10f)
        "info" -> Cl.Colors.lume to Cl.Colors.lume.copy(alpha = 0.10f)
        else -> Cl.Colors.muted to Cl.Colors.surface
    }
    val shape = RoundedCornerShape(14.dp)
    // Per-view only: remembered per banner (the host keys by id), never persisted.
    var open by remember { mutableStateOf(false) }
    val collapsed = b.collapsible && !open
    // clickable(role = Button) supplies the button role + click action; this adds the expanded/collapsed state for TalkBack.
    val toggleSemantics = Modifier.semantics { stateDescription = if (open) "Expanded" else "Collapsed" }
    Row(
        Modifier.fillMaxWidth().background(Cl.Colors.deep, shape).background(bg, shape).border(1.dp, accent.copy(alpha = 0.28f), shape).padding(start = 12.dp, top = 8.dp, bottom = 8.dp, end = 4.dp),
        verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(Modifier.padding(top = 2.dp)) { ClIcon(b.icon, 17.dp, accent) }
        if (collapsed) {
            // One compact line: title (or the body when untitled), truncated, with the expand chevron.
            Row(
                Modifier.weight(1f).heightIn(min = 44.dp).clickable(role = Role.Button, onClickLabel = "Expand announcement") { open = true }.then(toggleSemantics).padding(vertical = 2.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (b.title != null) ClText(b.title, Cl.Roles.rowTitle, color = accent, modifier = Modifier.weight(1f), maxLines = 1)
                else ClText(b.body, Cl.Roles.bodySm, ClTone.Body, Modifier.weight(1f), maxLines = 1)
                ClIcon(ClIcons.ChevronDown, 16.dp, Cl.Colors.muted)
            }
        } else
        Column(Modifier.weight(1f).padding(vertical = 2.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (b.collapsible) {
                // Header row doubles as the collapse control; the body below keeps its tappable links.
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(role = Role.Button, onClickLabel = "Collapse announcement") { open = false }.then(toggleSemantics),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (b.title != null) ClText(b.title, Cl.Roles.rowTitle, color = accent, modifier = Modifier.weight(1f)) else Box(Modifier.weight(1f))
                    ClIcon(ClIcons.ChevronUp, 16.dp, Cl.Colors.muted)
                }
            } else b.title?.let { ClText(it, Cl.Roles.rowTitle, color = accent) }
            LinkedText(b.body + (b.endsIn?.let { " · $it" } ?: ""))
            b.action?.let { (label, run) ->
                ClButton(label, run, Modifier.padding(top = 6.dp), variant = if (b.tone == "danger") ClButtonVariant.Danger else ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            }
        }
        b.onDismiss?.let { ClIconButton(ClIcons.Close, it, b.dismissLabel, Modifier.size(44.dp)) }
    }
}

/** Banner text with https links made tappable (links open the browser; nothing else is interpreted). */
@Composable
private fun LinkedText(text: String) {
    val context = LocalContext.current
    val re = remember { Regex("https://[^\\s<>\"]+") }
    val annotated = remember(text) {
        buildAnnotatedString {
            var last = 0
            for (m in re.findAll(text)) {
                append(text.substring(last, m.range.first))
                val url = m.value.trimEnd('.', ',', ')', ';', '!', '?')
                pushStringAnnotation("url", url)
                withStyle(SpanStyle(color = Cl.Colors.lume, textDecoration = TextDecoration.Underline)) { append(url) }
                pop()
                last = m.range.first + url.length
            }
            append(text.substring(last))
        }
    }
    ClickableText(annotated, style = Cl.Roles.bodySm.copy(color = Cl.Colors.text)) { off ->
        annotated.getStringAnnotations("url", off, off).firstOrNull()?.let {
            // L-13: the same opener as chat links (http/https only, look-alike confirm), after the announcement allow-list.
            LinkGuard.announcementLink(it.item)?.let { safe -> openExternalLink(context, safe) }
        }
    }
}

/** Fetch announcements + billing, derive the merged, ordered banner stack. */
@Composable
internal fun rememberBannerHost(signedIn: Boolean, @Suppress("UNUSED_PARAMETER") model: GateModel): BannerHostState {
    val context = LocalContext.current
    val uid = remember(signedIn) { if (signedIn) runCatching { Core.me }.getOrNull() else null }
    var response by remember(uid) { mutableStateOf<String?>(null) }
    var dismissedJson by remember(uid) { mutableStateOf<String?>(null) }
    LaunchedEffect(uid) { dismissedJson = uid?.let { withContext(Dispatchers.IO) { Core.engine.setting("announcement_dismissed_$it") } } }
    var tick by remember { mutableIntStateOf(0) }       // bump to re-read per-account counters after a dismissal
    val kick = remember { Channel<Unit>(Channel.CONFLATED) }

    // ACC-060 (desktop notificationSounds friend_request / friend_accepted): a new incoming request / a new friend plays its cue.
    val appContext = LocalContext.current.applicationContext
    LaunchedEffect(signedIn) {
        if (!signedIn) return@LaunchedEffect
        chat.cipherline.nativeapp.calls.CallSounds.init(appContext)
        fun counts() = runCatching { Core.engine.friends() }.getOrNull()?.let { Triple(it.incoming.size, it.accepted.size, it.outgoing.size) }
        var prev = withContext(Dispatchers.IO) { counts() }
        fun groupIds() = runCatching { Core.engine.groupConversationIds() }.getOrNull().orEmpty().toSet()   // perf-1: one statement, not the whole conversation list per event
        var groups = withContext(Dispatchers.IO) { groupIds() }
        Core.events.collect { e ->
            if (e is EngineEventFfi.ConversationsChanged) {
                val now = withContext(Dispatchers.IO) { groupIds() }
                if (now.any { it !in groups } && System.currentTimeMillis() - GroupJoinCue.mineAt > 8_000) chat.cipherline.nativeapp.calls.CallSounds.play(chat.cipherline.nativeapp.calls.CallSounds.Cue.Invite)
                groups = now
            }
            if (e is EngineEventFfi.FriendsChanged) {
                val now = withContext(Dispatchers.IO) { counts() }
                val p = prev
                if (now != null && p != null) {
                    if (now.first > p.first) chat.cipherline.nativeapp.calls.CallSounds.play(chat.cipherline.nativeapp.calls.CallSounds.Cue.FriendRequest)
                    // They accepted MY request (my outgoing list shrank, my friends grew); accepting one myself stays silent.
                    else if (now.second > p.second && now.third < p.third) chat.cipherline.nativeapp.calls.CallSounds.play(chat.cipherline.nativeapp.calls.CallSounds.Cue.FriendAccepted)
                }
                if (now != null) prev = now
            }
        }
    }
    LaunchedEffect(signedIn) {
        if (!signedIn) return@LaunchedEffect
        Core.events.collect { if (it is EngineEventFfi.Connection || (it is EngineEventFfi.Live && it.name == "announcements:changed")) kick.trySend(Unit) }
    }
    // Desktop SubscriptionContext: a checkout finishes in the browser, so coming back to the app is how
    // "they just paid" is noticed. Re-read the billing status (and banners) on resume, at most once per 10 s,
    // instead of leaving the free-tier banners / locks up for the rest of the 5 minute loop.
    val lifecycle = androidx.compose.ui.platform.LocalLifecycleOwner.current.lifecycle
    // battery-3: the loop below runs only while the app is on screen (WhileStarted) and starts with a fetch, so coming back is covered by
    // it; this observer only adds the "checkout finished in the browser" refresh and skips one the loop just did.
    val lastFetch = remember { longArrayOf(0L) }
    androidx.compose.runtime.DisposableEffect(lifecycle, uid) {
        var last = 0L
        val obs = androidx.lifecycle.LifecycleEventObserver { _, e ->
            if (e == androidx.lifecycle.Lifecycle.Event.ON_RESUME && uid != null) {
                val now = System.currentTimeMillis()
                if (now - last >= 10_000 && now - lastFetch[0] >= 10_000) { last = now; kick.trySend(Unit) }
            }
        }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs) }
    }
    // battery-3: WhileStarted, not LaunchedEffect: composition outlives a stopped activity, so a plain loop here made two HTTP requests
    // (announcements + billing) every 5 minutes, and one more pair per socket event, for as long as the process lived in the background.
    WhileStarted(uid) {
        if (uid == null) return@WhileStarted
        while (true) {
            lastFetch[0] = System.currentTimeMillis()
            runCatching { Core.engine.fetchAnnouncements() }.getOrNull()?.let { response = it }
            runCatching { Billing.refresh() }
            withTimeoutOrNull(5 * 60_000L) { kick.receive() }
        }
    }
    if (uid == null) return BannerHostState(emptyList())

    // The per-account banner counters, read on a background thread and re-read after each dismissal (`tick`).
    var counters by remember(uid) { mutableStateOf(0L to (null as String?)) }
    LaunchedEffect(uid, tick) {
        counters = withContext(Dispatchers.IO) { (Core.engine.setting("pastdue_banner_shows_$uid")?.toLongOrNull() ?: 0L) to Core.engine.setting("trial_banner_dismissed_$uid") }
    }
    val items = ArrayList<GateBanner>()
    val today = java.time.LocalDate.now().toString()
    // Billing first (desktop TrialBanner): payment failed outranks everything; trial = last 3 days.
    Billing.statusJson?.let { st ->
        val rev = tick   // re-read the per-account counters after a dismissal
        if (rev < 0) return BannerHostState(emptyList())
        val (pastShows, trialDay) = counters
        uniffi.cl_ffi.billingBanner(st, today, trialDay, pastShows, StorePolicy.json)?.let { raw ->
            val b = JSONObject(raw)
            val pastDue = b.optString("kind") == "past_due"
            val tone = b.optString("tone")
            items += GateBanner(
                id = "billing-${b.optString("kind")}", priority = if (pastDue) 90 else if (tone == "warning") 64 else 50, tone = tone,
                title = b.optString("title"),
                body = b.optString("body") + (b.optString("price").takeIf { it.isNotBlank() && it != "null" }?.let { "  $it" } ?: ""),
                icon = if (pastDue) ClIcons.Warning else ClIcons.Clock,
                action = b.optString("action").takeIf { it.isNotBlank() && it != "null" }?.let { it to { Billing.openWeb(context) } },
                dismissLabel = if (pastDue) "Dismiss" else "Dismiss until tomorrow",
                onDismiss = {
                    if (pastDue) runCatching { Core.engine.setSetting("pastdue_banner_shows_$uid", (pastShows + 1).toString()) }
                    else runCatching { Core.engine.setSetting("trial_banner_dismissed_$uid", today) }
                    tick++
                },
            )
        }
    }
    response?.let { resp ->
        val ends = JSONObject()
        runCatching {
            val arr = JSONObject(resp).optJSONArray("banners") ?: JSONArray()
            for (i in 0 until arr.length()) arr.optJSONObject(i)?.let { b -> parseIsoMs(b.optString("ends_at").takeIf { it.isNotBlank() && it != "null" })?.let { ends.put(b.optString("id"), it) } }
        }
        val vis = JSONObject(uniffi.cl_ffi.announcementsVisible(resp, dismissedJson, System.currentTimeMillis(), ends.toString()))
        // Both lists (visible + overflow): the host does its own two-and-"+N more" folding across billing too.
        for (list in listOf("visible", "overflow")) {
            val arr = vis.optJSONArray(list) ?: continue
            for (i in 0 until arr.length()) {
                val a = arr.getJSONObject(i)
                val tone = a.optString("tone", "neutral")
                items += GateBanner(
                    id = "announcement-${a.optString("id")}", priority = announcementPriority(tone), tone = tone,
                    title = a.optString("title").takeIf { it.isNotBlank() && it != "null" }, body = a.optString("body"),
                    icon = announcementIcon(a.optString("icon").takeIf { it.isNotBlank() && it != "null" }, tone),
                    endsIn = a.optString("ends_in").takeIf { it.isNotBlank() && it != "null" },
                    collapsible = true,
                    onDismiss = if (a.optBoolean("dismissible")) ({
                        val next = uniffi.cl_ffi.announcementsDismiss(dismissedJson, a.optString("id"))
                        runCatching { Core.engine.setSetting("announcement_dismissed_$uid", next) }; dismissedJson = next
                    }) else null,
                )
            }
        }
    }
    return BannerHostState(items.sortedByDescending { it.priority })
}
