package chat.cipherline.nativeapp.ui

import kotlinx.coroutines.launch
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.calls.CallManager
import chat.cipherline.nativeapp.calls.CallRoom
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClOption
import chat.cipherline.nativeapp.design.ClSegmented
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.PushPage
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdRow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flowOf
import org.json.JSONObject
import uniffi.cl_ffi.EngineEventFfi

// Achievements, easter eggs and levels (desktop `utils/achievements/*`, `AchievementsPanel`, `AchievementsHost`).
// All progress is counted by the Rust core (docs/handoff/achievements.md): this file draws it, shows the
// earn toast, feeds the call lifecycle into the tracker and mirrors the unlocked ids to the server.

/** The core's view of this account's achievements, refreshed whenever it reports a change. */
internal object AchState {
    val snap = MutableStateFlow<JSONObject?>(null)
    private val io = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.IO)
    fun reload() { io.launch { snap.value = runCatching { JSONObject(Core.engine.achSnapshot()) }.getOrNull() } }
}

/** Easter eggs: any surface that fires one calls this; the first find arms the level-up celebration. */
object Eggs {
    fun found(id: String) {
        if (!Core.isOpen) return
        if (runCatching { Core.engine.achRecordEgg(id) }.getOrDefault(false)) { LevelUp.arm(); AchState.reload() }
    }
}

private val ACH_TIER_LABEL = mapOf("bronze" to "Bronze", "silver" to "Silver", "gold" to "Gold")
private val ACH_TIER_RANK = mapOf("bronze" to 0, "silver" to 1, "gold" to 2)
private fun achTierTint(t: String) = when (t) { "gold" -> Cl.Colors.glow; "silver" -> Color(0xFFC0C8DC); else -> Color(0xFFD08A4E) }

/** Desktop icon keys -> the drawn lucide glyph names (ProfileParts `LUCIDE`). */
private fun achGlyph(icon: String) = when (icon) {
    "message" -> "message-square"; "portrait" -> "user"; "gamepad" -> "gamepad-2"; "ear" -> "headphones"; else -> icon
}

private fun achFmtProgress(cur: Double, target: Double, unit: String): String {
    val c = minOf(cur, target)
    fun n(v: Double) = if (unit == "hours") (if (v < 10) String.format(java.util.Locale.US, "%.1f", v) else v.toLong().toString()) else v.toLong().toString()
    val suffix = when (unit) { "hours" -> " h"; "minutes" -> " min"; "days" -> " days"; "people" -> " people"; else -> "" }
    return "${n(c)} / ${n(target)}$suffix"
}

private fun achMonthLabel(m: String): String {
    val parts = m.split("-"); val names = listOf("Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec")
    return if (parts.size == 2) "${names.getOrElse((parts[1].toIntOrNull() ?: 1) - 1) { m }} ${parts[0]}" else m
}

// ── toast ───────────────────────────────────────────────────────────────────────────────────

private data class UnlockToast(val title: String, val message: String, val tier: String, val seq: Int)

/** Desktop `unlockToastText`: ONE toast for unlocks that land together. */
private fun achToastText(defs: List<JSONObject>): Pair<String, String>? = when (defs.size) {
    0 -> null
    1 -> "Achievement unlocked: ${defs[0].optString("name")}" to defs[0].optString("description")
    else -> "${defs.size} achievements unlocked" to defs.joinToString(" · ") { it.optString("name") }
}

private const val GATHER_MS = 1500L
private const val BOOT_GATHER_MS = 6000L
private const val TOAST_MS = 8000L

/**
 * Mounted once, signed in (next to [LevelUpHost]). Renders the earn toast; also:
 *  1. gives the core the account facts its rules read (creation date, "profile is customised", UTC offset);
 *  2. feeds the call / voice lifecycle into the tracker and ticks it every 30 s while connected;
 *  3. turns the core's unlock queue into one toast per gather window and arms the level-up celebration;
 *  4. mirrors the unlocked ids and found eggs to the server (best effort, debounced).
 */
@Composable
internal fun AchievementsHost(onOpen: () -> Unit = {}) {
    val uid = remember { runCatching { Core.me }.getOrNull() } ?: return
    var toast by remember { mutableStateOf<UnlockToast?>(null) }
    var seq by remember { mutableIntStateOf(0) }
    var ctxTick by remember { mutableIntStateOf(0) }
    var adopted by remember { mutableStateOf(false) }
    var gather by remember { mutableStateOf<List<JSONObject>>(emptyList()) }
    var gatherGen by remember { mutableIntStateOf(0) }
    var pushGen by remember { mutableIntStateOf(0) }
    val bootEnd = remember { System.currentTimeMillis() + BOOT_GATHER_MS }

    // 1. account facts
    LaunchedEffect(uid, ctxTick) {
        // Adopt what the server already holds BEFORE the first evaluation: a new phone never announces old unlocks.
        if (!adopted) { adopted = true; runCatching { Core.engine.achAdoptServer() } }
        val me = runCatching { JSONObject(Core.engine.apiJson("GET", "/auth/me", null)) }.getOrNull()
        if (me != null) {
            val created = runCatching { java.time.OffsetDateTime.parse(me.optString("created_at")).toInstant().toEpochMilli() }.getOrNull()
            fun has(k: String) = me.optString(k).let { it.isNotBlank() && it != "null" } || me.optJSONObject(k) != null
            val custom = has("banner_url") || has("profile_theme") || has("avatar_decoration") || has("profile_effect")
            val tz = (java.util.TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 60000)
            kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.achSetContext(created, custom, tz) }
        }
        AchState.reload()
        drainUnlocks { defs -> gather = gather + defs; gatherGen++ }
    }
    // Re-read the account facts when the profile changes (a banner set on the Style tab).
    LaunchedEffect(Unit) { Core.events.collect { e ->
        if (e is EngineEventFfi.OwnDataChanged && e.slot == "achievements") {
            AchState.reload()
            drainUnlocks { defs -> gather = gather + defs; gatherGen++ }
            pushGen++
        } else if (e is EngineEventFfi.Connection) { pushGen++; ctxTick++ }
    } }
    WhileStarted { while (true) { delay(5 * 60_000L); ctxTick++ } }   // battery-3: off screen nothing reads it

    // 3. gather -> one toast
    LaunchedEffect(gatherGen) {
        if (gather.isEmpty()) return@LaunchedEffect
        delay(maxOf(GATHER_MS, bootEnd - System.currentTimeMillis()))
        val defs = gather; gather = emptyList()
        val text = achToastText(defs) ?: return@LaunchedEffect
        val best = defs.maxByOrNull { ACH_TIER_RANK[it.optString("tier")] ?: 0 }?.optString("tier") ?: "bronze"
        toast = UnlockToast(text.first, text.second, best, ++seq)
    }
    LaunchedEffect(toast?.seq) { if (toast != null) { delay(TOAST_MS); toast = null } }

    // 4. server mirror: boot (after the first sync settles), every change, every reconnect
    LaunchedEffect(pushGen) {
        delay(if (pushGen == 0) 10_000 else 3_000)
        runCatching { Core.engine.achPushNow() }
    }

    // 2. call lifecycle
    val st by CallManager.state.collectAsState()
    val inCall = st as? CallManager.State.InCall
    val room: CallRoom? = inCall?.room
    val phase by (room?.phase ?: flowOf(CallRoom.Phase.Ended)).collectAsState(CallRoom.Phase.Ended)
    val tiles by (room?.tiles ?: flowOf(emptyList())).collectAsState(emptyList())
    val connected = inCall != null && phase == CallRoom.Phase.Connected
    val people = tiles.count { !it.isShare }.coerceAtLeast(1)
    val host = inCall != null && inCall.source !is CallManager.Source.Voice && CallManager.wasStartedByMe()
    LaunchedEffect(inCall?.callId, connected, people, host) {
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.achSignalCall(inCall?.callId, connected, people.toUInt(), host) } }
    }
    LaunchedEffect(connected, inCall?.callId) {
        while (connected) { delay(30_000); kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.achTick() } } }
    }

    val reduce = LocalReduceMotion.current
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        AnimatedVisibility(
            visible = toast != null,
            enter = if (reduce) fadeIn() else fadeIn() + slideInVertically { -it / 2 },
            exit = if (reduce) fadeOut() else fadeOut() + slideOutVertically { -it / 2 },
        ) {
            toast?.let { t -> UnlockToastCard(t, onTap = { toast = null; onOpen() }, onDismiss = { toast = null }) }
        }
    }
}

private suspend fun drainUnlocks(onDefs: (List<JSONObject>) -> Unit) {
    val ids = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { Core.engine.achTakeUnlocks() }.getOrDefault(emptyList()) }
    if (ids.isEmpty()) return
    LevelUp.arm()
    val items = AchState.snap.value?.optJSONArray("items") ?: return
    val defs = (0 until items.length()).mapNotNull { items.optJSONObject(it) }.filter { it.optString("id") in ids }
    if (defs.isNotEmpty()) onDefs(defs)
}

@Composable
private fun UnlockToastCard(t: UnlockToast, onTap: () -> Unit, onDismiss: () -> Unit) {
    val c = achTierTint(t.tier)
    Row(
        Modifier.statusBarsPadding().padding(horizontal = 14.dp, vertical = 8.dp).fillMaxWidth().swipeAwayNotice(onDismiss, t.seq)
            .clip(RoundedCornerShape(16.dp)).background(Cl.Colors.deep).border(1.dp, c.copy(alpha = .55f), RoundedCornerShape(16.dp))
            .clickable(onClick = onTap).padding(14.dp).semantics { liveRegion = LiveRegionMode.Polite; contentDescription = "${t.title}. ${t.message}" },
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(36.dp).background(c.copy(alpha = .16f), CircleShape).border(1.5.dp, c.copy(alpha = .7f), CircleShape), contentAlignment = Alignment.Center) { LucideIcon("trophy", 18.dp, c) }
        Column(Modifier.weight(1f)) {
            ClText(t.title, Cl.Roles.rowTitle, maxLines = 2)
            ClText(t.message, Cl.Roles.caption, ClTone.Secondary, maxLines = 3)
        }
    }
}

// ── the page ────────────────────────────────────────────────────────────────────────────────

/** A row in Settings → Activity & Style that pushes the full achievements page. */
@Composable
internal fun AchievementsEntry() {
    val snap by AchState.snap.collectAsState()
    var open by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { AchState.reload() }
    SdCard("Achievements", info = "Counted on this phone and synced between your devices. Only the list you unlock is ever shared.") {
        Box(Modifier.clickable { open = true }) {
            SdRow(
                if (snap == null) "Achievements" else "${snap!!.optInt("unlocked_count")} of ${snap!!.optInt("total")} unlocked",
                value = snap?.optJSONObject("eggs")?.let { "${it.optInt("count")} of ${it.optInt("total")} easter eggs found" },
                icon = ClIcons.Star, first = true, control = { ClIcon(ClIcons.ChevronRight, 16.dp, Cl.Colors.faint) },
            )
        }
    }
    PushPage(open, onBack = { open = false }) { AchievementsPage { open = false } }
}

private enum class AchFilter { Unlocked, Locked }

@Composable
fun AchievementsPage(onBack: () -> Unit) {
    val snap by AchState.snap.collectAsState()
    LaunchedEffect(Unit) { AchState.reload() }
    var level by remember { mutableStateOf<JSONObject?>(null) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(snap?.optInt("unlocked_count"), snap?.optJSONObject("eggs")?.optInt("count")) {
        runCatching { JSONObject(Core.engine.apiJson("GET", "/auth/me", null)).optJSONObject("profile_level") }.onSuccess { level = it; failed = false }.onFailure { failed = true }
    }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        chat.cipherline.nativeapp.design.ClTopBar("Achievements", null, onBack = onBack)
        val s = snap
        if (s == null) { ClText("Loading achievements…", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.padding(20.dp)); return@Column }
        val items = remember(s) { (0 until s.getJSONArray("items").length()).map { s.getJSONArray("items").getJSONObject(it) } }
        val unlockedCount = s.optInt("unlocked_count")
        var filter by remember { mutableStateOf(if (unlockedCount > 0) AchFilter.Unlocked else AchFilter.Locked) }
        var open by remember { mutableStateOf<String?>(null) }
        // Desktop `achievementsFor`: best tier first, newest first within a tier.
        val unlocked = items.filter { !it.isNull("unlocked_month") }.sortedWith(Comparator { a, b ->
            val t = (ACH_TIER_RANK[b.optString("tier")] ?: 0) - (ACH_TIER_RANK[a.optString("tier")] ?: 0)
            if (t != 0) t else b.optString("unlocked_month").compareTo(a.optString("unlocked_month"))
        })
        fun frac(o: JSONObject) = if (o.optDouble("target") > 0) minOf(1.0, o.optDouble("current") / o.optDouble("target")) else 0.0
        val locked = items.filter { it.isNull("unlocked_month") }.sortedWith(Comparator { a, b ->
            val sec = a.optBoolean("secret").compareTo(b.optBoolean("secret"))
            if (sec != 0) sec else {
                val st = b.optBoolean("starter").compareTo(a.optBoolean("starter"))
                if (st != 0) st else if (a.optBoolean("secret")) 0 else frac(b).compareTo(frac(a))
            }
        })
        val list = if (filter == AchFilter.Unlocked) unlocked else locked
        androidx.compose.foundation.lazy.LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(start = 14.dp, end = 14.dp, top = 8.dp, bottom = 28.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            item {
                LevelHeader(s, level, failed)
            }
            item { EggsCard(s.getJSONObject("eggs")) }
            item {
                ClSegmented(filter, { filter = it; open = null }, listOf(ClOption(AchFilter.Unlocked, "Unlocked", count = unlockedCount), ClOption(AchFilter.Locked, "Locked", count = items.size - unlockedCount)), Modifier.padding(top = 6.dp))
            }
            if (list.isEmpty()) item {
                ClText(if (filter == AchFilter.Unlocked) "Nothing unlocked yet. Check Locked to see what to aim for." else "Every achievement is unlocked.", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.padding(vertical = 14.dp))
            }
            items(list.size, key = { list[it].optString("id") }) { i ->
                val a = list[i]
                AchievementRow(a, expanded = open == a.optString("id")) { open = if (open == a.optString("id")) null else a.optString("id") }
            }
        }
    }
}

@Composable
private fun LevelHeader(s: JSONObject, server: JSONObject?, failed: Boolean) {
    // The level is the SERVER's (it counts the public unlocked list + eggs); the local estimate fills in until it answers.
    val estLevel = s.optInt("level"); val estPoints = s.optInt("points")
    val level = server?.optInt("level", estLevel) ?: estLevel
    val points = if (server != null && server.has("points") && !server.isNull("points")) server.optInt("points") else if (uniffi.cl_ffi.achLevelForPoints(estPoints.toULong()).toInt() == level) estPoints else null
    val p = remember(level, points) { JSONObject(uniffi.cl_ffi.levelProgressView(level.toLong(), points?.toLong())) }
    SdCard("Level ${p.optLong("level")}") {
        val frac = p.optDouble("fraction", 0.0).toFloat().coerceIn(0f, 1f)
        Box(Modifier.fillMaxWidth().height(6.dp).background(Cl.Colors.sink, RoundedCornerShape(3.dp))) { Box(Modifier.fillMaxWidth(frac).height(6.dp).background(Cl.Colors.lume, RoundedCornerShape(3.dp))) }
        ClText(p.optString("line"), Cl.Roles.caption, ClTone.Secondary, Modifier.padding(top = 8.dp))
        if (failed && server == null) ClText("Couldn’t reach the server for your level; showing what this phone knows.", Cl.Roles.caption, ClTone.Tertiary, Modifier.padding(top = 4.dp))
    }
}

@Composable
private fun EggsCard(e: JSONObject) {
    val count = e.optInt("count"); val total = e.optInt("total")
    SdCard("Easter eggs") {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(Modifier.size(36.dp).background(Cl.Colors.lume.copy(alpha = .14f), CircleShape).border(1.5.dp, Cl.Colors.lume.copy(alpha = .55f), CircleShape), contentAlignment = Alignment.Center) { LucideIcon("egg", 18.dp, Cl.Colors.lume) }
            Column(Modifier.weight(1f)) {
                ClText("$count of $total found", Cl.Roles.rowTitle)
                val tier = e.optString("tier_name").takeIf { it.isNotBlank() && it != "null" }
                val next = e.optJSONObject("next_tier")
                ClText(listOfNotNull(tier?.let { "Egg hunter: $it" }, next?.let { "${it.optInt("min") - count} more for ${it.optString("name")}" }).joinToString(" · ").ifBlank { "Nothing found yet." }, Cl.Roles.caption, ClTone.Tertiary)
            }
        }
        val frac = if (total > 0) (count.toFloat() / total).coerceIn(0f, 1f) else 0f
        Box(Modifier.padding(top = 10.dp).fillMaxWidth().height(6.dp).background(Cl.Colors.sink, RoundedCornerShape(3.dp))) { Box(Modifier.fillMaxWidth(frac).height(6.dp).background(Cl.Colors.lume, RoundedCornerShape(3.dp))) }
    }
}

@Composable
private fun AchievementRow(a: JSONObject, expanded: Boolean, onClick: () -> Unit) {
    val month = a.optString("unlocked_month").takeIf { !a.isNull("unlocked_month") && it.isNotBlank() }
    val on = month != null
    val secret = a.optBoolean("secret") && !on
    val tier = a.optString("tier")
    val c = if (on) achTierTint(tier) else Cl.Colors.faint
    val cur = a.optDouble("current"); val tgt = a.optDouble("target")
    val frac = if (tgt > 0) (cur / tgt).toFloat().coerceIn(0f, 1f) else 0f
    val desktopOnly = a.optString("desktop_only").takeIf { !a.isNull("desktop_only") && it.isNotBlank() }
    val name = if (secret) "Secret achievement" else a.optString("name")
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(Cl.Colors.surface).border(1.dp, if (on) c.copy(alpha = .35f) else Cl.Colors.border, RoundedCornerShape(14.dp))
            .clickable(onClick = onClick).padding(12.dp)
            .semantics { contentDescription = "$name, ${ACH_TIER_LABEL[tier]}, ${if (on) "unlocked" else "locked"}" },
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(Modifier.heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Box(Modifier.size(44.dp).background(c.copy(alpha = if (on) .16f else .08f), CircleShape).border(1.5.dp, c.copy(alpha = if (on) .7f else .3f), CircleShape), contentAlignment = Alignment.Center) {
                LucideIcon(if (secret) "lock" else achGlyph(a.optString("icon")), 20.dp, c)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                ClText(if (secret) "???" else a.optString("name"), Cl.Roles.rowTitle, if (on) ClTone.Body else ClTone.Secondary, maxLines = 1)
                ClText(
                    when {
                        on -> "${ACH_TIER_LABEL[tier]} · Unlocked ${achMonthLabel(month!!)}"
                        secret -> "${ACH_TIER_LABEL[tier]} · Keep exploring"
                        desktopOnly != null -> "${ACH_TIER_LABEL[tier]} · Earn on desktop"
                        else -> "${ACH_TIER_LABEL[tier]} · ${achFmtProgress(cur, tgt, a.optString("unit"))}"
                    }, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1,
                )
            }
        }
        if (!on && !secret && desktopOnly == null) {
            Box(Modifier.fillMaxWidth().height(5.dp).background(Cl.Colors.sink, RoundedCornerShape(3.dp))) { Box(Modifier.fillMaxWidth(frac).height(5.dp).background(Cl.Colors.lume, RoundedCornerShape(3.dp))) }
        }
        if (expanded) {
            ClText(if (secret) "It shows here once it is unlocked." else a.optString("description"), Cl.Roles.body, ClTone.Secondary)
            if (desktopOnly != null && !on) {
                ClText(desktopOnly, Cl.Roles.caption, ClTone.Tertiary)
                if (cur > 0) ClText("Synced progress: ${achFmtProgress(cur, tgt, a.optString("unit"))}", Cl.Roles.caption, ClTone.Accent)
            }
        } else if (!secret) {
            ClText(a.optString("description"), Cl.Roles.caption, ClTone.Tertiary, maxLines = 2)
        }
    }
}
