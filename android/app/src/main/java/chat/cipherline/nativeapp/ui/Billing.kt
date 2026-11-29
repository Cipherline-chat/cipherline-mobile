package chat.cipherline.nativeapp.ui

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.calls.CallManager
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdChip
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTone
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

// Subscription DISPLAY (owner decision: every billing action opens the web — no purchase flows here).
// The words, states and rules come from the core (`billing_display.rs`, ported from desktop's
// BillingTab / TrialBanner / TrialEndingPrompt / UpgradePromptModal / shared founder helpers).

object Billing {
    /** Last `GET /billing/status` body (null until loaded or when signed out). */
    var statusJson by mutableStateOf<String?>(null)
        private set
    /** Which paid-only action was just attempted (`video | screenshare | video_call | upload`), or null. */
    var upgradeReason by mutableStateOf<String?>(null)
        private set
    var loadFailed by mutableStateOf(false)
        private set
    fun clear() { statusJson = null; upgradeReason = null; loadFailed = false }

    suspend fun refresh() {
        // DEV builds only (`cl_dev_setting dev.billing_status=<json>`): render the real screens from a canned plan (the dev API cannot expire a trial).
        if (chat.cipherline.nativeapp.BuildConfig.IS_DEV) {
            val fake = runCatching { Core.engine.setting("dev.billing_status") }.getOrNull()?.takeIf { it.startsWith("{") }
            if (fake != null) { statusJson = fake; loadFailed = false; return }
        }
        runCatching { Core.engine.apiJson("GET", "/billing/status", null) }
            .onSuccess { statusJson = it; loadFailed = false }
            .onFailure { loadFailed = statusJson == null }
    }

    /** Desktop `promptUpgrade(reason)`: any paid-only action shows the explainer sheet (CTA → web). */
    fun promptUpgrade(reason: String) { upgradeReason = reason }
    fun dismissUpgrade() { upgradeReason = null }

    fun openWeb(context: android.content.Context) {
        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://cipherline.chat/account")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
    }
}

private fun JSONObject.str(k: String): String? = optString(k).takeIf { it.isNotBlank() && it != "null" }
private fun JSONArray.strings(): List<String> = (0 until length()).map { getString(it) }

// ── overlays hosted at the app root: trial prompt, upgrade sheet, level-up ───────────────────────

@Composable
internal fun GateOverlays() {
    val context = LocalContext.current
    val status = Billing.statusJson
    val uid = remember { runCatching { Core.me }.getOrNull() }
    val inCall by CallManager.state.collectAsState()
    var promptCopy by remember { mutableStateOf<JSONObject?>(null) }
    // Trial-ending prompt: at most twice per trial, never twice a day, never during a call.
    LaunchedEffect(status, inCall, uid) {
        if (status == null || uid == null || promptCopy != null) return@LaunchedEffect
        val today = java.time.LocalDate.now().toString()
        val record = withContext(Dispatchers.IO) { Core.engine.setting("trial_prompt_shown_$uid") }
        val blocked = inCall !is CallManager.State.Idle
        val stage = uniffi.cl_ffi.billingTrialPromptStage(status, record, today, blocked, StorePolicy.json) ?: return@LaunchedEffect
        promptCopy = JSONObject(uniffi.cl_ffi.billingTrialPromptCopy(status, today, java.time.LocalDate.now().plusDays(1).toString()))
        runCatching { Core.engine.setSetting("trial_prompt_shown_$uid", uniffi.cl_ffi.billingTrialPromptRecord(record, stage, today)) }
    }
    promptCopy?.let { TrialPromptSheet(it, onDismiss = { promptCopy = null }, onOpen = { Billing.openWeb(context); promptCopy = null }) }
    Billing.upgradeReason?.let { r ->
        uniffi.cl_ffi.billingUpgradePrompt(r, status, StorePolicy.json)?.let { raw -> UpgradeSheet(JSONObject(raw)) { Billing.dismissUpgrade() } }
    }
    ProCelebrationHost(status, uid)
    LevelUpHost()
    WhatsNewHost()
    AchievementsHost()
    MomentHost()
}

/** J8 (desktop `proCelebration`): once, the first time THIS device sees the account turn into a real paid Pro (not trial / comp). */
@Composable
private fun ProCelebrationHost(status: String?, uid: String?) {
    var show by remember { mutableStateOf(false) }
    LaunchedEffect(status, uid) {
        if (status == null || uid == null) return@LaunchedEffect
        val st = JSONObject(status)
        val paid = st.optString("subscription_status") == "active" && st.optString("effective_status") == "active" && !st.optBoolean("is_comp")
        val key = "pro_celebrated_$uid"
        // Settings live behind the store lock, which a first sync holds: read / write them off the UI thread.
        val seen = withContext(Dispatchers.IO) { Core.engine.setting(key) }
        if (!paid) { if (seen == "never-paid" || seen == null) withContext(Dispatchers.IO) { runCatching { Core.engine.setSetting(key, "was-free") } }; return@LaunchedEffect }
        // First run while already paid adopts silently; only a free -> paid change celebrates.
        if (seen == "was-free") { withContext(Dispatchers.IO) { runCatching { Core.engine.setSetting(key, "celebrated") } }; show = true } else if (seen == null) withContext(Dispatchers.IO) { runCatching { Core.engine.setSetting(key, "celebrated") } }
    }
    run {
        // usability2 #4: "Let's go" slides the sheet away (ClSheetIf), never drops it in one frame.
        chat.cipherline.nativeapp.design.ClSheetIf(show, onDismiss = { show = false }) {
            Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                ClIcon(ClIcons.Crown, 40.dp, Cl.Colors.glow)
                ClText("Welcome to Pro", Cl.Roles.modalTitle)
                ClText("Video calls, screen sharing and 2 GB uploads are unlocked. Thank you for supporting Cipherline.", Cl.Roles.body, ClTone.Secondary, align = androidx.compose.ui.text.style.TextAlign.Center)
                ClButton("Let’s go", { show = false }, Modifier.fillMaxWidth(), size = ClButtonSize.Lg)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TrialPromptSheet(c: JSONObject, onDismiss: () -> Unit, onOpen: () -> Unit) {
    val founder = c.optString("variant") == "founder"
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(c.optString("eyebrow"), Cl.Roles.sectionHeader, ClTone.Accent, uppercase = true)
            ClText(c.optString("title"), Cl.Roles.modalTitle)
            c.str("headline")?.let { ClText(it, Cl.Roles.title, ClTone.Warm) }
            c.str("qualifier")?.let { ClText(it, Cl.Roles.bodySm, ClTone.Secondary) }
            Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClText(c.optString("price_amount"), Cl.Roles.display)
                ClText(c.optString("price_suffix"), Cl.Roles.bodySm, ClTone.Secondary, Modifier.padding(bottom = 3.dp))
                c.str("was_price")?.let { ClText(it, Cl.Roles.bodySm.copy(textDecoration = TextDecoration.LineThrough), ClTone.Tertiary, Modifier.padding(bottom = 3.dp)) }
            }
            ClText(c.optString("price_note"), Cl.Roles.caption, ClTone.Tertiary)
            c.str("rise_note")?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary) }
            c.str("yearly_note")?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary) }
            Column(Modifier.padding(vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                c.optJSONArray("perks")?.strings()?.forEach { p ->
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClIcon(if (founder && p.startsWith("The ")) ClIcons.Crown else ClIcons.Check, 15.dp, Cl.Colors.lume)
                        ClText(p, Cl.Roles.bodySm)
                    }
                }
            }
            ClButton(c.optString("primary_label"), onOpen, Modifier.fillMaxWidth(), size = ClButtonSize.Lg, icon = ClIcons.External)
            ClButton(c.optString("secondary_label"), onDismiss, Modifier.fillMaxWidth(), variant = ClButtonVariant.Ghost)
            ClText(c.optString("footnote"), Cl.Roles.timestamp, ClTone.Tertiary)
        }
    }
}

/** `UpgradePromptModal`: which action is Pro, what Pro adds, the price; CTA opens the web. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun UpgradeSheet(c: JSONObject, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClIcon(when (c.optString("reason")) { "upload" -> ClIcons.Upload; "screenshare" -> ClIcons.ScreenShare; "tag" -> ClIcons.Pro; else -> ClIcons.Video }, 30.dp, Cl.Colors.lume)
            ClText(c.optString("title"), Cl.Roles.modalTitle)
            ClText(c.optString("subtitle"), Cl.Roles.body, ClTone.Secondary)
            Column(Modifier.padding(vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                c.optJSONArray("perks")?.strings()?.forEach { p ->
                    Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClIcon(ClIcons.Check, 15.dp, Cl.Colors.lume, modifier = Modifier.padding(top = 3.dp))
                        ClText(p, Cl.Roles.bodySm)
                    }
                }
            }
            // Status-only (StorePolicy): no price, no purchase button — a plain acknowledgement.
            c.str("price")?.let { ClText(it, Cl.Roles.rowTitle, ClTone.Accent) }
            c.str("plan_note")?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
            val cta = c.str("cta")
            if (cta != null) ClButton(cta, { Billing.openWeb(context); onDismiss() }, Modifier.fillMaxWidth(), size = ClButtonSize.Lg, icon = ClIcons.External)
            ClButton(if (cta != null) "Not now" else "OK", onDismiss, Modifier.fillMaxWidth(), variant = if (cta != null) ClButtonVariant.Ghost else ClButtonVariant.Primary)
            ClText(c.optString("always_free"), Cl.Roles.timestamp, ClTone.Tertiary)
        }
    }
}

// ── Settings → Subscription (the billing pane block) ────────────────────────────────────────────

private fun tone(t: String) = when (t) { "flash" -> SdTone.Flash; "warm" -> SdTone.Warm; "dim" -> SdTone.Dim; else -> SdTone.Lume }

@Composable
internal fun BillingPaneBlock() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { Billing.refresh() }
    val raw = Billing.statusJson
    if (raw == null) {
        SdCard("Your plan") { ClText(if (Billing.loadFailed) "Couldn't load your plan." else "Loading…", Cl.Roles.caption, if (Billing.loadFailed) ClTone.Careful else ClTone.Tertiary) }
        if (Billing.loadFailed) ClButton("Try again", { scope.launch { Billing.refresh() } }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
        return
    }
    val p = remember(raw) { JSONObject(uniffi.cl_ffi.billingPlanView(raw, StorePolicy.json)) }
    p.optJSONObject("past_due_card")?.let { c ->
        SdCard(danger = true) {
            SdRow(c.optString("title"), note = c.optString("subtitle").ifBlank { null }, noteTone = SdTone.Flash, icon = ClIcons.Warning, tone = SdTone.Flash, first = true)
            ClText(c.optString("body"), Cl.Roles.caption, ClTone.Secondary, Modifier.padding(bottom = 12.dp))
            if (p.optBoolean("actions", true)) ClButton("Update payment on cipherline.chat", { Billing.openWeb(context) }, size = ClButtonSize.Sm, icon = ClIcons.External)
            ClButton(if (busy) "Checking…" else "I’ve fixed it — recheck", { busy = true; scope.launch { Billing.refresh(); busy = false } }, Modifier.padding(top = 8.dp), variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !busy)
        }
    }
    SdCard("Your plan") {
        SdRow(p.optString("name"), note = p.optString("detail").ifBlank { null }, noteTone = SdTone.Dim, icon = when { p.optBoolean("past_due") || p.optBoolean("expired") -> ClIcons.Warning; p.optBoolean("gift") -> GiftIcon; p.optBoolean("trial_live") -> ClIcons.Clock; p.optBoolean("is_pro") -> ClIcons.Success; else -> ClIcons.Pro },
            tone = tone(p.optString("tone")), first = true, stacked = true,
            badge = p.str("chip")?.let { ch -> { SdChip(ch, SdTone.Flash) } } ?: if (p.optBoolean("is_pro") && !p.optBoolean("comp") && !p.optBoolean("gift") && !p.optBoolean("trial_live")) ({ SdChip("Pro", SdTone.Lume) }) else null)
        p.optJSONObject("founder")?.let { FounderPanel(it) }
        Column(Modifier.padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            val perks = p.optJSONArray("perks")
            for (i in 0 until (perks?.length() ?: 0)) {
                val pk = perks!!.getJSONObject(i)
                Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.Check, 14.dp, Cl.Colors.lume, modifier = Modifier.padding(top = 3.dp))
                    ClText(pk.optString("perk") + " (" + pk.optString("free") + ")", Cl.Roles.caption, ClTone.Secondary)
                }
            }
            Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClIcon(ClIcons.Check, 14.dp, Cl.Colors.lume, modifier = Modifier.padding(top = 3.dp))
                ClText(p.optString("always"), Cl.Roles.caption, ClTone.Secondary)
            }
        }
        Row(Modifier.padding(top = 14.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            p.str("cta")?.let { ClButton(it, { Billing.openWeb(context) }, size = ClButtonSize.Sm, icon = ClIcons.External) }
            ClButton(null, { busy = true; scope.launch { Billing.refresh(); busy = false } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !busy, icon = ClIcons.Refresh, iconOnly = true, contentDescription = "Refresh plan")
        }
    }
    GiftsCard()
    ReferralCard()
    // Status-only (StorePolicy): no "managed on <website>" line next to payments.
    if (StorePolicy.PURCHASE_LINKS) SdCard("Payment method", footer = "Managed on cipherline.chat.") {}
}

@Composable
private fun FounderPanel(f: JSONObject) {
    val kind = f.optString("kind")
    val accent = kind == "member" || kind == "offer"
    val shape = RoundedCornerShape(14.dp)
    Column(Modifier.padding(top = 12.dp).fillMaxWidth().background(Cl.Colors.surface, shape).border(1.dp, if (accent) Cl.Colors.lume.copy(alpha = 0.30f) else Cl.Colors.border, shape).padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
            ClIcon(if (kind == "member") ClIcons.Lock else if (kind == "offer") ClIcons.Star else ClIcons.Hash, 18.dp, if (accent) Cl.Colors.lume else Cl.Colors.faint)
            Column(Modifier.weight(1f)) {
                ClText(f.optString("title"), Cl.Roles.rowTitleDisplay)
                f.str("subtitle")?.let { ClText(it, Cl.Roles.fieldLabel, if (accent) ClTone.Accent else ClTone.Tertiary) }
            }
        }
        f.optJSONArray("details")?.strings()?.forEach { ClText("• $it", Cl.Roles.caption, ClTone.Secondary) }
        f.str("badge")?.let { ClText(it, Cl.Roles.fieldLabel, ClTone.Body, Modifier.padding(top = 4.dp)) }
    }
}

/** Refer a friend (desktop BillingTab): code, link, copy / share, progress. */
@Composable
private fun ReferralCard() {
    val context = LocalContext.current
    val clip = LocalClipboardManager.current
    var ref by remember { mutableStateOf<JSONObject?>(null) }
    var failed by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) { runCatching { Core.engine.apiJson("GET", "/billing/referral", null) }.onSuccess { ref = JSONObject(uniffi.cl_ffi.billingReferralView(it)) }.onFailure { failed = true } }
    val r = ref
    SdCard("Refer a friend", info = r?.str("subtitle") ?: "You both get +7 trial days when they sign up with your code. Up to 5 friends.") {
        when {
            r == null -> ClText(if (failed) "Could not load your referral status." else "Loading…", Cl.Roles.caption, if (failed) ClTone.Careful else ClTone.Tertiary)
            else -> {
                val code = r.str("code")
                SdRow(code ?: "—", value = r.str("link"), icon = ClIcons.Link, first = true, stacked = true, control = {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClButton(if (copied == "code") "Copied!" else "Copy code", { code?.let { clip.setText(AnnotatedString(it)); copied = "code" } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = code != null)
                        ClButton(if (copied == "link") "Copied!" else "Copy link", { r.str("link")?.let { clip.setText(AnnotatedString(it)); copied = "link" } }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = code != null)
                        ClButton(null, {
                            r.str("share_text")?.let { t -> context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, t), null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
                        }, size = ClButtonSize.Sm, icon = ClIcons.Share, iconOnly = true, contentDescription = "Share referral link", enabled = code != null)
                    }
                })
                ClText(r.optString("privacy"), Cl.Roles.timestamp, ClTone.Tertiary, Modifier.padding(top = 4.dp))
                Row(Modifier.fillMaxWidth().padding(top = 10.dp), horizontalArrangement = Arrangement.SpaceBetween) {
                    ClText(r.optString("progress"), Cl.Roles.caption, ClTone.Secondary)
                    if (r.optInt("days_earned") > 0) ClText("+${r.optInt("days_earned")} free trial days earned", Cl.Roles.caption, ClTone.Ok)
                }
                val frac = r.optDouble("fraction", 0.0).toFloat().coerceIn(0f, 1f)
                androidx.compose.foundation.layout.Box(Modifier.padding(top = 6.dp).fillMaxWidth().height(5.dp).background(Cl.Colors.sink, RoundedCornerShape(3.dp))) {
                    androidx.compose.foundation.layout.Box(Modifier.fillMaxWidth(frac).height(5.dp).background(Cl.Colors.lume, RoundedCornerShape(3.dp)))
                }
            }
        }
    }
}
