package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.animation.core.Animatable
import androidx.compose.runtime.withFrameNanos
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.clickable
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import chat.cipherline.nativeapp.design.LocalReduceMotion
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.coroutineScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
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
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIconPath
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdChip
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import uniffi.cl_ffi.EngineEventFfi

/**
 * Gift Pro, receive side (desktop `GiftCardEmbed`). The `pro_gift` message carries the gift id only; the card's
 * whole state is the server's buyer/recipient-only read, mapped to words by the core (`gift_card_view`), so a
 * forged card can show nothing the viewer may not see and an unknown state is the neutral "isn't available" card.
 * Accept = `POST /billing/gifts/:id/redeem`; the server decides the result. There is no buying on the phone.
 * Everything that varies per store lives in [StorePolicy] (`GIFT_REDEEM`).
 */
internal val GiftIcon = ClIconData(listOf(
    ClIconPath("M4 11.5L20 11.5L20 20L4 20Z", false, true), ClIconPath("M3 7.5L21 7.5L21 11.5L3 11.5Z", false, true), ClIconPath("M12 7.5L12 20", false, true),
    ClIconPath("M12 7.5C12 7.5 10.8 4 8.8 4.4C7 4.8 8 7.5 12 7.5Z", false, true), ClIconPath("M12 7.5C12 7.5 13.2 4 15.2 4.4C17 4.8 16 7.5 12 7.5Z", false, true),
))

private val giftShape = RoundedCornerShape(16.dp)
private val GLOW_BORDER = Color(0x61FFC94D)
private val LUME_BORDER = Color(0x6125E0C8)

/** What a gift route answered (`ClEngine.gift_call`). */
internal data class GiftHttp(val http: Int, val body: String?, val message: String?)

internal suspend fun giftCall(op: String, id: String?): GiftHttp = withContext(Dispatchers.IO) {
    if (chat.cipherline.nativeapp.BuildConfig.IS_DEV && id != null && GiftFx.handles(id) && runCatching { Core.engine.setting("dev.gift_fixture") }.getOrNull() == "1") return@withContext GiftFx.call(op, id)
    val j = runCatching { JSONObject(Core.engine.giftCall(op, id)) }.getOrNull() ?: return@withContext GiftHttp(0, null, null)
    GiftHttp(j.optInt("http", 0), j.opt("body")?.takeIf { it != JSONObject.NULL }?.toString(), j.optString("message").takeIf { it.isNotBlank() && it != "null" })
}

/** Cards that already played their one-shot "I'm a present" wiggle this process (a re-scroll must not replay it). */
private val wiggled = java.util.Collections.synchronizedSet(HashSet<String>())

@Composable
fun GiftCard(giftId: String, isMine: Boolean, senderName: String) {
    var http by remember(giftId) { mutableIntStateOf(-1) }
    var body by remember(giftId) { mutableStateOf<String?>(null) }
    var reload by remember(giftId) { mutableIntStateOf(0) }
    LaunchedEffect(giftId, reload) {
        val r = giftCall("get", giftId)
        // A refetch that fails keeps showing the last good state (desktop).
        if (r.http == 200 || r.http == 404 || body == null) { http = r.http; body = r.body }
    }
    // Paid / accepted / refunded on any device: re-read.
    LaunchedEffect(giftId) {
        Core.events.collect { if (it is EngineEventFfi.Live && it.name == "gift:updated" && runCatching { JSONObject(it.dataJson).optString("gift_id") }.getOrNull() == giftId) reload++ }
    }
    GiftCardBody(giftId, http, body, isMine, senderName, onViewChanged = { h, b -> http = h; body = b }, onRetry = { reload++ })
}

/**
 * The card (desktop `GiftCardEmbed` + `.gft-card`): a 128 dp night-sky stage with the box, then eyebrow / title / detail / Accept.
 *
 * Accepting plays in HERE, in the chat, exactly in desktop's order: Accept -> `POST /redeem` -> only when the SERVER confirms, the
 * ~1.3 s unwrap (squash, bow + ribbon fall, lid pops off, crown rises on the glow, sparks) with a haptic at the lid pop and the crown
 * beat -> the words land (title, detail rise 60 ms apart, border warms to Lume) -> the plan is refreshed, so the app-wide Pro welcome
 * (ProCelebrationHost) follows the box. The animation is purely cosmetic and a pure function of time: the real state is already in
 * [body] when it starts, so an interruption (leaving the screen, rotation, backgrounding) lands on the correct "Accepted" card and a
 * failed redeem never plays it. A gift another device already accepted (`already`), Reduce Motion / "remove animations" and low-end
 * devices skip it and go straight to the opened card.
 */
@Composable
internal fun GiftCardBody(
    giftId: String, http: Int, body: String?, isMine: Boolean, senderName: String, onViewChanged: (Int, String?) -> Unit, onRetry: () -> Unit,
    redeem: suspend () -> GiftHttp = { giftCall("redeem", giftId) },
) {
    val scope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    // DEV builds only (`dev.gift_motion=1`): play the full sequence on an emulator that DeviceClass calls low-end (Reduce Motion still wins).
    val forceMotion by androidx.compose.runtime.produceState(false) { if (chat.cipherline.nativeapp.BuildConfig.IS_DEV) value = withContext(Dispatchers.IO) { runCatching { Core.engine.setting("dev.gift_motion") }.getOrNull() == "1" } }
    val still = chat.cipherline.nativeapp.design.LocalCelebrationReduced.current || (chat.cipherline.nativeapp.core.DeviceClass.lowEnd && !forceMotion)
    var redeeming by remember(giftId) { mutableStateOf(false) }
    var error by remember(giftId) { mutableStateOf<String?>(null) }
    /** The body to SHOW while the unwrap plays (the pre-accept gift), so words and art agree until the box has opened. */
    var held by remember(giftId) { mutableStateOf<String?>(null) }
    var unwrapping by remember(giftId) { mutableStateOf(false) }
    val clock = remember(giftId) { androidx.compose.runtime.mutableFloatStateOf(0f) }
    var wiggleMs by remember(giftId) { mutableStateOf<Float?>(null) }
    val reveal = remember(giftId) { Animatable(1f) }
    val shown = held ?: body
    val shownHttp = if (held != null) 200 else http
    val otherId = remember(shown) { runCatching { JSONObject(shown ?: "{}").optString("other_user_id").takeIf { it.isNotBlank() && it != "null" } }.getOrNull() }
    val otherName = otherId?.let { runCatching { Core.engine.userName(it) }.getOrNull() }
    val c = remember(shownHttp, shown, isMine, senderName, otherName) {
        JSONObject(uniffi.cl_ffi.giftCardView(shownHttp.toLong(), shown, isMine, senderName, otherName, StorePolicy.json))
    }
    val kind = c.optString("kind")
    val muted = c.optBoolean("muted")
    // One small wiggle when an unopened card first shows (desktop wiggles every 6 s; nothing here is left running).
    LaunchedEffect(giftId, kind) {
        if (kind == "unopened" && !still && !unwrapping && wiggled.add(giftId)) {
            val a = Animatable(0f)
            a.animateTo(WIGGLE_MS.toFloat(), tween(WIGGLE_MS, delayMillis = 250, easing = LinearEasing)) { wiggleMs = value }
            wiggleMs = null
        }
    }
    val art: GiftArtMode = when {
        kind == "opened" || kind == "sent_accepted" -> GiftArtMode.Open
        kind == "unopened" -> wiggleMs?.let { GiftArtMode.Wiggle(it) } ?: GiftArtMode.Wrapped
        kind == "sent_waiting" -> GiftArtMode.Wrapped
        else -> GiftArtMode.Muted
    }
    val border by animateColorAsState(when (kind) { "unopened" -> GLOW_BORDER; "opened", "sent_accepted" -> LUME_BORDER; else -> Cl.Colors.border }, tween(if (still) 0 else 500), label = "giftBorder")

    fun accept() {
        if (redeeming) return
        redeeming = true; error = null
        scope.launch {
            try {
                val r = redeem()
                val parsed = r.body?.let { uniffi.cl_ffi.giftRedeemResult(it) }?.let { JSONObject(it) }
                when {
                    r.http == 200 && parsed != null -> {
                        val newGift = parsed.getJSONObject("gift").toString()
                        val already = parsed.optBoolean("already")
                        if (already || still) {
                            onViewChanged(200, newGift)
                            if (!already) haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        } else {
                            // The server has confirmed: the real state is in place FIRST; the unwrap only dresses the change.
                            held = body
                            onViewChanged(200, newGift)
                            redeeming = false
                            // Own clock, one step per frame, each step capped at 50 ms: a stalled frame (the list re-laying out under the
                            // card on a slow phone) can never swallow the first beats; the sequence just stretches. Haptics ride the same clock.
                            clock.floatValue = 0f; unwrapping = true
                            var tms = 0f; var last = 0L; var lid = false; var crown = false
                            while (tms < UNWRAP_MS) {
                                val now = withFrameNanos { it }
                                if (last != 0L) tms += minOf((now - last) / 1_000_000f, 50f)
                                last = now
                                clock.floatValue = tms
                                if (!lid && tms >= 150f) { lid = true; haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove) }
                                if (!crown && tms >= 460f) { crown = true; haptic.performHapticFeedback(HapticFeedbackType.LongPress) }
                            }
                            unwrapping = false; held = null
                            reveal.snapTo(0f); reveal.animateTo(1f, tween(480, easing = CubicBezierEasing(0.3f, 1.3f, 0.5f, 1f)))
                        }
                    }
                    r.http == 404 -> onViewChanged(404, null)
                    else -> {
                        error = r.message ?: "Couldn’t accept the gift. Please try again."
                        // The gift may have changed under us (refunded, accepted elsewhere): re-read.
                        onRetry()
                    }
                }
            } finally {
                // Leaving mid-animation still lands on the accepted card (state already set) and still unlocks Pro.
                held = null; unwrapping = false; redeeming = false
                withContext(NonCancellable) { if (body != null) runCatching { Billing.refresh() } }
            }
        }
    }

    Column(
        Modifier.widthIn(max = 340.dp).fillMaxWidth().background(Cl.Colors.surface, giftShape).border(1.dp, border, giftShape).clip(giftShape)
            .semantics(mergeDescendants = true) { contentDescription = (if (isMine) "Cipherline Pro gift you sent. " else "Cipherline Pro gift. ") + c.optString("title") + ". " + c.optString("detail").takeIf { it != "null" }.orEmpty() },
    ) {
        if (kind == "loading") { ClText("Opening the gift card…", Cl.Roles.caption, ClTone.Tertiary, Modifier.padding(14.dp)); return@Column }
        val stageTop = if (kind == "unopened") Color(0xFF1B2350) else if (muted) Color(0xFF161D36) else Color(0xFF18224A)
        val glow = if (kind == "unopened") Color(0x24FFC94D) else if (muted) Color.Transparent else Color(0x2425E0C8)
        Box(
            Modifier.fillMaxWidth().height(128.dp).background(Brush.verticalGradient(listOf(stageTop, Color(0xFF131A30))))
                .background(Brush.radialGradient(listOf(glow, Color.Transparent), center = androidx.compose.ui.geometry.Offset.Unspecified, radius = 420f)),
            contentAlignment = Alignment.BottomCenter,
        ) { GiftArt({ if (unwrapping) GiftArtMode.Unwrap(clock.floatValue) else art }, 112.dp, Modifier.padding(bottom = 6.dp)) }
        Column(Modifier.padding(start = 15.dp, end = 15.dp, top = 11.dp, bottom = 14.dp).graphicsLayer { alpha = reveal.value; translationY = (1f - reveal.value) * 6.dp.toPx() }) {
            ClText(c.optString("eyebrow"), Cl.Roles.sectionLabel, if (kind == "unopened") ClTone.Warm else if (kind == "opened" || kind == "sent_accepted") ClTone.Accent else ClTone.Tertiary, uppercase = true)
            ClText(c.optString("title"), if (muted) Cl.Roles.rowTitle else Cl.Roles.rowTitleDisplay, if (muted) ClTone.Secondary else ClTone.Body, Modifier.padding(top = 3.dp))
            c.optString("detail").takeIf { it.isNotBlank() && it != "null" }?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary, Modifier.padding(top = 2.dp)) }
            if (c.optBoolean("can_accept") && !unwrapping) {
                ClButton(if (error != null) "Try again" else if (redeeming) "Opening…" else "Accept gift", { accept() }, Modifier.fillMaxWidth().padding(top = 12.dp), size = ClButtonSize.Sm, loading = redeeming, icon = GiftIcon)
            }
            if (c.optBoolean("show_retry")) ClButton("Try again", onRetry, Modifier.padding(top = 10.dp), size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost, icon = ClIcons.Refresh)
            error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful, Modifier.padding(top = 8.dp)) }
        }
    }
}

/** Settings > Subscription: gifts received and sent (desktop `GiftsSection`, minus buying). READ-ONLY status: accepting happens on the card in the chat, so tapping an unopened gift goes to that message. */
@Composable
internal fun GiftsCard() {
    var view by remember { mutableStateOf<JSONObject?>(null) }
    var reload by remember { mutableIntStateOf(0) }
    LaunchedEffect(reload) {
        val r = giftCall("list", null)
        if (r.http == 200 && r.body != null) view = runCatching { JSONObject(uniffi.cl_ffi.giftListView(r.body, StorePolicy.json)) }.getOrNull()
    }
    LaunchedEffect(Unit) { Core.events.collect { if (it is EngineEventFfi.Live && it.name == "gift:updated") reload++ } }
    val fixtures by androidx.compose.runtime.produceState(false) { if (chat.cipherline.nativeapp.BuildConfig.IS_DEV) value = withContext(Dispatchers.IO) { runCatching { Core.engine.setting("dev.gift_fixture") }.getOrNull() == "1" } }
    if (fixtures) GiftFixtures()
    val v = view ?: return
    val received = v.optJSONArray("received"); val sent = v.optJSONArray("sent")
    val until = v.optString("pro_until_line").takeIf { it.isNotBlank() && it != "null" }
    if ((received?.length() ?: 0) + (sent?.length() ?: 0) == 0 && until == null) return
    SdCard("Gifts", footer = until) {
        for ((list, first) in listOf(received to true, sent to false)) {
            for (i in 0 until (list?.length() ?: 0)) {
                val g = list!!.getJSONObject(i)
                val name = g.optString("other_user_id").takeIf { it.isNotBlank() && it != "null" }?.let { runCatching { Core.engine.userName(it) }.getOrNull() }
                val unopenedForMe = g.optString("role") == "recipient" && g.optString("chip") == "Not opened yet"
                Box(if (unopenedForMe) Modifier.clickable {
                    val loc = runCatching { Core.engine.giftMessageLocator(g.optString("gift_id")) }.getOrNull()?.let { JSONObject(it) }
                    if (loc != null) {
                        chat.cipherline.nativeapp.core.Push.jumpRequest.value = loc.getString("conversation_id") to loc.getString("message_id")
                        chat.cipherline.nativeapp.core.Push.openRequests.value = loc.getString("conversation_id")
                    }
                } else Modifier) {
                    SdRow(uniffi.cl_ffi.giftRowTitle(g.optString("role"), name), note = if (unopenedForMe) "Open it in the chat" else g.optString("detail").ifBlank { null }, noteTone = SdTone.Dim, icon = GiftIcon, first = first && i == 0,
                        badge = { SdChip(g.optString("chip"), when (g.optString("tone")) { "lume" -> SdTone.Lume; "warm" -> SdTone.Warm; else -> SdTone.Dim }) })
                }
            }
        }
    }
}

/** DEV builds only (`dev.gift_fixture=1`): canned server answers. Ids `00000000-0000-4000-8000-00000000000N`: 1 accept works, 2 first accept fails, 3 already accepted elsewhere, 4 sender waiting, 5 accepted. */
internal object GiftFx {
    private val states = java.util.concurrent.ConcurrentHashMap<String, String>()
    private val tries = java.util.concurrent.ConcurrentHashMap<String, Int>()
    fun handles(id: String) = id.startsWith("00000000-0000-4000-8000-00000000000")
    private fun gift(id: String, status: String, role: String) = """{"gift_id":"$id","months":12,"status":"$status","role":"$role","other_user_id":null,"grant_end":"2027-12-17T00:00:00Z","redemption_kind":"time"}"""
    private fun view(id: String): String = when (id.last()) {
        '4' -> gift(id, "paid", "sender"); '5' -> gift(id, "redeemed", "recipient")
        else -> gift(id, states[id] ?: "paid", "recipient")
    }
    suspend fun call(op: String, id: String): GiftHttp = when (op) {
        "get" -> GiftHttp(200, view(id), null)
        "redeem" -> { delay(700); val n = tries.merge(id, 1, Int::plus) ?: 1
            if (id.last() == '2' && n == 1) GiftHttp(503, null, "Couldn’t reach the server. Please try again.")
            else { states[id] = "redeemed"; GiftHttp(200, """{"gift":${gift(id, "redeemed", "recipient")},"outcome":"time","already":${id.last() == '3'}}""", null) } }
        else -> GiftHttp(404, null, null)
    }
}

/** DEV: every card state at once (loading, error, 404, ...). Accept here plays the real in-card sequence against canned answers. */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun GiftFixtures() {
    val id = "0f8fad5b-d9cb-469f-a165-70867728950e"
    fun g(status: String, role: String, extra: String = "") = """{"gift_id":"$id","months":12,"status":"$status","role":"$role","other_user_id":null,"grant_end":"2027-12-17T00:00:00Z","redemption_kind":"time"$extra}"""
    val cases = listOf(
        Triple("loading", -1, null as String?), Triple("error", 0, null), Triple("404", 404, null),
        Triple("unopened", 200, g("paid", "recipient")), Triple("opened", 200, g("redeemed", "recipient")),
        Triple("sent waiting", 200, g("paid", "sender")), Triple("sent accepted", 200, g("redeemed", "sender")),
        Triple("refunded", 200, g("void", "recipient", ""","ended_reason":"refunded"""")), Triple("expired (sender)", 200, g("void", "sender", ""","ended_reason":"expired"""")),
        Triple("processing", 200, g("pending", "recipient")), Triple("hostile state", 200, """{"status":"zzz","role":"admin"}"""),
    )
    SdCard("DEV · unwrap frames (the real drawing at fixed times)") {
        androidx.compose.foundation.layout.FlowRow(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            for (ms in listOf(0f, 120f, 250f, 380f, 500f, 650f, 800f, 950f, 1100f, 1300f)) Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Box(Modifier.background(Color(0xFF181F3D), RoundedCornerShape(8.dp))) { GiftArt(GiftArtMode.Unwrap(ms), 84.dp) }
                ClText("${ms.toInt()} ms", Cl.Roles.caption, ClTone.Tertiary)
            }
        }
    }
    SdCard("DEV · gift card states") {
        Column(Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            for ((label, http, body) in cases) {
                ClText(label, Cl.Roles.caption, ClTone.Tertiary)
                var h by remember(label) { mutableIntStateOf(http) }; var b by remember(label) { mutableStateOf(body) }
                GiftCardBody(id, h, b, label.startsWith("sent"), "Sam", { nh, nb -> h = nh; b = nb }, {}, redeem = { delay(600); GiftHttp(200, """{"gift":${g("redeemed", "recipient")},"outcome":"time","already":false}""", null) })
            }
        }
    }
}
