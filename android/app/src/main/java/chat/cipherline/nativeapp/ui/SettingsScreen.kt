package chat.cipherline.nativeapp.ui

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.media.RingtoneManager
import android.net.Uri
import android.os.Build
import android.view.WindowManager
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.BuildConfig
import chat.cipherline.nativeapp.core.ApiEnv
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconData
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClSelect
import chat.cipherline.nativeapp.design.ClSlider
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdChip
import chat.cipherline.nativeapp.design.SdDisclosure
import chat.cipherline.nativeapp.design.SdOption
import chat.cipherline.nativeapp.design.SdRow
import chat.cipherline.nativeapp.design.SdTile
import chat.cipherline.nativeapp.design.SdTone
import chat.cipherline.nativeapp.design.SeaMotion
import chat.cipherline.nativeapp.design.SeaZone
import chat.cipherline.nativeapp.design.sdEnter
import chat.cipherline.nativeapp.design.settingsSea
import chat.cipherline.nativeapp.design.SettingsTopBar
import chat.cipherline.nativeapp.design.ZoneLabel
import chat.cipherline.nativeapp.design.SettingsGroup
import chat.cipherline.nativeapp.design.SettingsNavRow
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.withContext
import org.json.JSONObject
import uniffi.cl_ffi.ProfileFfi
import java.io.File
import java.time.ZoneId

// Desktop `components/settings/SettingsScreen.tsx`: the same panes in the same order, with the
// same titles, one-line descriptions, cards, rows, copy, choices and defaults. Only what cannot
// exist on a phone is left out — Keybinds (system-wide shortcuts), Game Activity (executable
// lookup), Appearance's Startup & window card, and Advanced's capture-method rows.
// Subscription is read here and managed on cipherline.chat (owner: billing → web).
// Rows persist through the core's settings store under desktop's own pref names.

// settings-clean (owner 2026-11-16): panes carry no description line — the title says it. Each pane sits
// in one of desktop's four depth zones (DepthGauge: Surface 0 m, Twilight −200 m, Midnight −1,000 m,
// The Abyss −4,000 m), which sets the water column behind it.
internal enum class Pane(val title: String, val icon: ClIconData, val zone: SeaZone) {
    Profile("Profile", ClIcons.You, SeaZone.Surface),
    ActivityStyle("Activity & Style", ClIcons.Star, SeaZone.Surface),
    Appearance("Appearance", ClIcons.Eye, SeaZone.Surface),
    Accessibility("Accessibility", chat.cipherline.nativeapp.design.A11yIcon, SeaZone.Surface),   // desktop staging: Surface, after Appearance
    Devices("Security & devices", ClIcons.Shield, SeaZone.Twilight),
    Voice("Voice & Video", ClIcons.Mic, SeaZone.Twilight),
    Notifications("Notifications", ClIcons.Bell, SeaZone.Twilight),
    Privacy("Privacy & Safety", ClIcons.Lock, SeaZone.Midnight),
    Storage("Storage", ClIcons.Storage, SeaZone.Midnight),
    Billing("Subscription", ClIcons.Billing, SeaZone.Midnight),
    Advanced("Advanced", ClIcons.Wrench, SeaZone.Abyss),
    Danger("Danger Zone", ClIcons.Warning, SeaZone.Abyss),
}

// ── The settings store (core `setting:<key>`), one state per row ──────────────────────────────

internal class Pref<T>(val key: String, initial: T, private val enc: (T) -> String) {
    var value by mutableStateOf(initial)
        private set
    private var touched = false
    /** A14: the shown value follows what the store accepted; a refused write puts the old value back (a toggle never reads "on" when it was not saved). */
    fun set(v: T) { touched = true; val old = value; value = v; if (runCatching { Core.engine.setSetting(key, enc(v)) }.isFailure) value = old }
    /** The stored value arrived (read on IO): shown unless the person already changed it. */
    fun adopt(v: T) { if (!touched) value = v }
}

private fun raw(key: String): String? = runCatching { Core.engine.setting(key) }.getOrNull()

/**
 * Desktop useAudioDeviceProfiles: processing settings are remembered PER microphone / speaker. Switching device saves the
 * current values under the old one and restores whatever was saved for the new one (a never-seen device keeps the current values).
 */
internal class ProfileKey(val key: String, val read: () -> String, val write: (String) -> Unit)
internal fun <T> pk(p: Pref<T>, parse: (String) -> T?) = ProfileKey(p.key, { p.value.toString() }) { s -> parse(s)?.let { p.set(it) } }
private fun profileKey(kind: String, device: String) = "voice.profile.$kind.${device.ifEmpty { "default" }}"
internal fun saveAudioProfile(kind: String, device: String, keys: List<ProfileKey>) {
    val o = org.json.JSONObject(); keys.forEach { o.put(it.key, it.read()) }
    runCatching { Core.engine.setSetting(profileKey(kind, device), o.toString()) }
}
internal fun loadAudioProfile(kind: String, device: String, keys: List<ProfileKey>): Boolean {
    val js = raw(profileKey(kind, device)) ?: return false
    val o = runCatching { org.json.JSONObject(js) }.getOrNull() ?: return false
    keys.forEach { k -> if (o.has(k.key)) k.write(o.getString(k.key)) }
    return true
}

// perf (small-ui): a pref shows its default for the first frame and adopts the stored value from IO (was one engine call per row on the UI thread).
@Composable internal fun boolPref(key: String, def: Boolean) = remember(key) { Pref(key, def) { it.toString() } }.also { p -> LaunchedEffect(key) { withContext(Dispatchers.IO) { raw(key) }?.toBooleanStrictOrNull()?.let { p.adopt(it) } } }
@Composable internal fun strPref(key: String, def: String) = remember(key) { Pref(key, def) { it } }.also { p -> LaunchedEffect(key) { withContext(Dispatchers.IO) { raw(key) }?.let { p.adopt(it) } } }
@Composable internal fun numPref(key: String, def: Float) = remember(key) { Pref(key, def) { it.toString() } }.also { p -> LaunchedEffect(key) { withContext(Dispatchers.IO) { raw(key) }?.toFloatOrNull()?.let { p.adopt(it) } } }

/** The screenshot shield ("Hide from screenshots & recordings"), applied at launch and on toggle. */
const val SCREEN_CAPTURE_KEY = "privacy.screen_capture_protection"
fun applyScreenCaptureProtection(activity: Activity?, on: Boolean) {
    val w = activity?.window ?: return
    if (on) w.addFlags(WindowManager.LayoutParams.FLAG_SECURE) else w.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    // Item 163: FLAG_SECURE alone leaves the app's card in the app switcher screenshot-able on some builds (the system's own "Screenshot"
    // action there). API 33+ has an explicit switch for the recents snapshot: off while the shield is on.
    if (Build.VERSION.SDK_INT >= 33) activity.setRecentsScreenshotEnabled(!on)
}

/** An authenticated JSON call; a non-object reply reads as `{}`. */
internal suspend fun apiObj(method: String, path: String, body: JSONObject? = null): JSONObject {
    val s = Core.engine.apiJson(method, path, body?.toString())
    return if (s.trimStart().startsWith("{")) JSONObject(s) else JSONObject()
}
internal fun Throwable.say(fallback: String): String = message?.removePrefix("Failed: ")?.takeIf { it.isNotBlank() } ?: fallback

@Composable
fun SettingsScreen(onClose: () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("SettingsScreen")
    // Opened at a pane (the "Finish setting up" checklist → Security / Subscription).
    var pane by rememberSaveable { mutableStateOf<Pane?>(chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.value?.let { n -> Pane.entries.firstOrNull { it.name == n } }) }
    var searchQuery by rememberSaveable { mutableStateOf("") }
    BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current) { if (pane != null) pane = null else onClose() }
    var confirmSignOut by remember { mutableStateOf(false) }
    var scanning by remember { mutableStateOf(false) }
    val signOutScope = rememberCoroutineScope()
    chat.cipherline.nativeapp.design.LoadSeaMotion()
    // nav-android: Voice & Video's camera / encoder table, read off the UI thread while Settings is open (it was read on the UI thread when that pane opened).
    val warmCtx = LocalContext.current.applicationContext
    LaunchedEffect(Unit) { withContext(Dispatchers.IO) { runCatching { chat.cipherline.nativeapp.calls.CameraQuality.warm(warmCtx) } } }
    Column(Modifier.fillMaxSize().settingsSea(SeaZone.Surface)) {
        SettingsTopBar("Settings", null, onBack = onClose)
        Column(Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 12.dp, vertical = 6.dp)) {
            // profile-polish A1: you + your status, and the one QR scanner, at the very top.
            SettingsYouBlock(onScan = { scanning = true })
            SettingsSearchBox(searchQuery) { searchQuery = it }   // ui/SettingsSearch.kt (notif-settings lane)
            if (searchQuery.isNotBlank()) SettingsSearchResults(searchQuery) { pane = it }
            else {
                // Desktop DepthGauge: the panes in their four depth zones, one card per zone, rising in on open.
                SeaZone.entries.forEachIndexed { zi, z ->
                    ZoneLabel(z, Modifier.padding(start = 10.dp, end = 10.dp, top = if (zi == 0) 8.dp else 18.dp, bottom = 6.dp).sdEnter(zi, stepMs = 45))
                    SettingsGroup(Modifier.sdEnter(zi, stepMs = 45), abyss = z == SeaZone.Abyss) {
                        Pane.entries.filter { it.zone == z }.forEachIndexed { i, e ->
                            SettingsNavRow(e.title, e.icon, if (e == Pane.Danger) SdTone.Flash else SdTone.Lume, first = i == 0, careful = e == Pane.Danger) { pane = e }
                        }
                    }
                }
                // UT-N: "how do I sign out?" — it only lived inside Danger Zone ("everything below is
                // permanent"), which nobody opens to sign out. A plain row at the end of the list.
                SettingsGroup(Modifier.padding(top = 18.dp).sdEnter(4, stepMs = 45)) {
                    SettingsNavRow("Sign out", ClIcons.SignOut, SdTone.Dim, first = true, chevron = false) { confirmSignOut = true }
                }
            }
            Box(Modifier.padding(bottom = 24.dp))
        }
    }
    // How many devices the account has, asked when the dialog opens (null = unknown / offline).
    var deviceCount by remember { mutableStateOf<Int?>(null) }
    LaunchedEffect(confirmSignOut) { if (confirmSignOut) deviceCount = withContext(Dispatchers.IO) { runCatching { Core.engine.deviceCount() }.getOrNull()?.toInt() } else deviceCount = null }
    if (confirmSignOut) ConfirmDialog(
        "Sign out and remove this phone?",
        "This phone will be removed from your account’s devices. Your messages live on your devices, not on our servers." +
            if (deviceCount == 1) " This is your only device: make a backup first (Settings → Storage), or the old chats can’t come back." else " Signing back in adds it again as a new device.",
        "Sign out",
        onConfirm = { confirmSignOut = false; signOutScope.launch { runCatching { Core.engine.signOut() } } },
        onDismiss = { confirmSignOut = false },
    )
    ScanAnythingPage(scanning) { scanning = false }
    // Each pane is its own page: slides in over the list, swipes back to it.
    // SOC-008: leaving Profile with unsaved Basics edits asks first (swipe-back is off while dirty; the arrow and system Back ask).
    var confirmDiscard by remember { mutableStateOf(false) }
    val leavePane = { if (pane == Pane.Profile && ProfileDirty.dirty) confirmDiscard = true else pane = null }
    if (confirmDiscard) ConfirmDialog("Discard your changes?", "You have edits in Basics that are not saved.", "Discard", onConfirm = { confirmDiscard = false; ProfileDirty.dirty = false; pane = null }, onDismiss = { confirmDiscard = false })
    chat.cipherline.nativeapp.design.PushPage(pane, onBack = { leavePane() }, swipeBack = !(pane == Pane.Profile && ProfileDirty.dirty)) { p ->
        Column(Modifier.fillMaxSize().settingsSea(p.zone)) {
            SettingsTopBar(p.title, p.zone, onBack = { leavePane() })
            // A fresh stagger per opening: the pane's cards rise in one after another (desktop .sd-cardin).
            androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalSdStagger provides remember(p) { chat.cipherline.nativeapp.design.SdStagger() }) {
            Column(Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 14.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                when (p) {
                    Pane.Profile -> ProfilePane()
                    Pane.ActivityStyle -> { OwnLevelProgress(); AchievementsEntry(); ActivityStylePane() }
                    Pane.Appearance -> AppearancePane()
                    Pane.Accessibility -> AccessibilityPane()   // ui/AccessibilitySettings.kt
                    Pane.Devices -> SecurityDevicesPane()
                    Pane.Voice -> VoiceVideoPane()
                    Pane.Notifications -> NotificationsPaneBlock()
                    Pane.Privacy -> PrivacyPane()
                    Pane.Storage -> StoragePane()
                    Pane.Billing -> BillingPane()
                    Pane.Advanced -> AdvancedPane()
                    Pane.Danger -> DangerPane()
                }
                Box(Modifier.padding(bottom = 24.dp))
            }
            }
        }
    }
}

@Composable
internal fun Toggle(p: Pref<Boolean>, enabled: Boolean = true, onChange: ((Boolean) -> Unit)? = null) =
    ClToggle(p.value, { p.set(it); onChange?.invoke(it) }, enabled = enabled)

/** Desktop's `SubLabel`: 10 pt bold caps, faint. */
@Composable
internal fun SubLabel(text: String) = ClText(text, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(top = 14.dp, bottom = 2.dp))

// ── 1 Profile ─────────────────────────────────────────────────────────────────────────────────

@Composable
private fun ProfilePane() = ProfileEditor()

// ── 2 Activity & Style ────────────────────────────────────────────────────────────────────────

@Composable
private fun ActivityStylePane() {
    ActivityGroup() // SOC-029/030: Spotify showcase, most played (ActivitySettings.kt).
    MyEmojisCard()
    MyStickersCard()
    CallPersonalizeCard()
}

// ── 3 Appearance ──────────────────────────────────────────────────────────────────────────────

@Composable
private fun AppearancePane() {
    ThemeCard()   // app themes (ThemeSettings.kt)
    // Desktop Appearance → Link previews → "Compact embeds" (embedPrefs.ts; this device only, never backed up).
    SdCard("Link previews", info = "How videos linked in messages appear. Nothing loads from a video’s site until you press play.") {
        SdRow("Compact embeds", info = if (EmbedPrefs.compact) "Videos show as a small card and open into a player when you press play." else "Videos always show at full player size. Turn on to show them as a small card instead.",
            icon = ClIcons.Video, tone = if (EmbedPrefs.compact) SdTone.Lume else SdTone.Dim, first = true, control = { ClToggle(EmbedPrefs.compact, { EmbedPrefs.choose(it) }) })
    }
    // Desktop staging: Motion moved to Settings → Accessibility → Motion & effects (reduce motion, animated images,
    // celebrations, home ambience, marine snow) — one findable home for everything that moves. A pointer stays here.
    SdCard("Motion", footer = "Reduce motion, animated GIFs, celebrations, home ambience and marine snow now live in Settings → Accessibility → Motion & effects.") {}
    MessageStylesCard()
}

/**
 * Desktop Settings → Appearance → Message styles: how YOU see other people's styled messages (Show all / Without
 * animation / Plain; the OS reduced-motion setting removes animation too), and "My styles" — read-only here: styles are
 * created on desktop and follow you (backups, device transfers and your own devices).
 */
@Composable
private fun MessageStylesCard() {
    var mode by remember { mutableStateOf(runCatching { Core.engine.messageStylesMode() }.getOrDefault("all")) }
    var version by remember { mutableStateOf(0) }
    LaunchedEffect(Unit) { Core.events.collect { if (it is uniffi.cl_ffi.EngineEventFfi.OwnDataChanged && it.slot == "card_styles") version++ } }
    val items = remember(version) { runCatching { Core.engine.cardLibraryItems() }.getOrDefault(emptyList()) }
    val hint = when (mode) { "static" -> "Cards keep their look but never move."; "plain" -> "Every message shows as plain text, without its card."; else -> "Cards show with their colours and animation." }
    SdCard("Message styles", info = "Cards that people put around messages: rules, announcements, events. Everything about them travels encrypted.") {
        Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("Show message styles", Cl.Roles.rowTitle)
            ClText("$hint Servers can turn styles off for their channels, and you can show any single message plain from its long-press menu.", Cl.Roles.caption, ClTone.Secondary)
            // Desktop's three-way segment as a radio list (the segment overflowed a phone-width card).
            for ((id, label) in listOf("all" to "Show all", "static" to "Without animation", "plain" to "Plain")) {
                val on = mode == id
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(10.dp)).background(if (on) Cl.Colors.lumeTint else Color.Transparent)
                        .semantics(mergeDescendants = true) { role = androidx.compose.ui.semantics.Role.RadioButton; selected = on }
                        .clickable { mode = id; runCatching { Core.engine.setMessageStylesMode(id) } }.padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ClText(label, Cl.Roles.body, color = if (on) Cl.Colors.lume else Cl.Colors.text, modifier = Modifier.weight(1f))
                    if (on) ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume)
                }
            }
            ClText("My styles", Cl.Roles.rowTitle, modifier = Modifier.padding(top = 8.dp))
            ClText("Styles you saved on desktop. Pick one for a message from Styles in the composer’s ^ panel. Styles are created and edited on desktop.", Cl.Roles.caption, ClTone.Secondary)
            if (items.isEmpty()) ClText("No saved styles yet.", Cl.Roles.caption, ClTone.Tertiary)
            for (c in items) MessageCard(c.card?.copy(animation = null)) {
                ClText(c.label, Cl.Roles.body, color = LocalCardInk.current?.color ?: Cl.Colors.text)
            }
        }
    }
}

// ── 5 Voice & Video ───────────────────────────────────────────────────────────────────────────

private fun audioDevices(context: Context, inputs: Boolean): List<SdOption<String>> {
    val am = context.getSystemService(AudioManager::class.java) ?: return emptyList()
    val flag = if (inputs) AudioManager.GET_DEVICES_INPUTS else AudioManager.GET_DEVICES_OUTPUTS
    return am.getDevices(flag).filter { it.type != AudioDeviceInfo.TYPE_TELEPHONY && it.type != AudioDeviceInfo.TYPE_REMOTE_SUBMIX }
        .map { d ->
            val kind = when (d.type) {
                AudioDeviceInfo.TYPE_BUILTIN_MIC -> "Phone microphone"
                AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> "Phone speaker"
                AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> "Earpiece"
                AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES -> "Wired headset"
                AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLUETOOTH_A2DP -> "Bluetooth · ${d.productName}"
                AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_HEADSET -> "USB · ${d.productName}"
                else -> d.productName.toString()
            }
            SdOption(kind, kind)
        }.distinctBy { it.value }
}

@Composable
private fun VoiceVideoPane() {
    val context = LocalContext.current
    val mic = strPref("voice.mic_device", "")
    val micVol = numPref("voice.mic_volume", 100f)
    val spk = strPref("voice.speaker_device", "")
    val spkVol = numPref("voice.speaker_volume", 100f)
    val normalize = boolPref("voice.normalize_incoming_volume", true)
    val ns = strPref("voice.noise_suppression_mode", "light")
    // The engine's MANUAL noise gate (desktop `voiceGateManual` / `voiceGateManualDb`): off by default, -80..-20 dBFS of the raw mic, default -55.
    // The legacy `voice.voice_gate*` rows are ignored by the engine (desktop does the same) and no longer shown.
    val gate = boolPref("voice.voice_gate_manual", false)
    val gateDb = numPref("voice.voice_gate_manual_db", chat.cipherline.nativeapp.calls.AudioEngineV2.GATE_DEFAULT_DB)
    val ptt = boolPref("voice.push_to_talk", false)
    val echo = boolPref("voice.echo_cancellation", false)
    val agc = boolPref("voice.volume_normalization", true)
    val eq = boolPref("voice.eq_enabled", false)
    val bands = listOf("80", "250", "1k", "4k", "12k").map { numPref("voice.eq_band_$it", 0f) to it }
    val cam = strPref("voice.camera", "front")
    val camQ = strPref("voice.camera_quality", "auto")
    val incoming = strPref("voice.incoming_video_mode", "auto")
    val bright = numPref("voice.camera_brightness", 100f)
    val contrast = numPref("voice.camera_contrast", 100f)
    val sat = numPref("voice.camera_saturation", 100f)
    val inputs = remember { listOf(SdOption("", "Default Microphone")) + audioDevices(context, true) }
    val outputs = remember { listOf(SdOption("", "Default Speakers")) + audioDevices(context, false) }

    val micProfile = remember {
        listOf(pk(micVol) { it.toFloatOrNull() }, pk(ns) { it }, 
            pk(echo) { it.toBooleanStrictOrNull() }, pk(agc) { it.toBooleanStrictOrNull() }, pk(eq) { it.toBooleanStrictOrNull() }) + bands.map { (p, _) -> pk(p) { it.toFloatOrNull() } }
    }
    val spkProfile = remember { listOf(pk(spkVol) { it.toFloatOrNull() }, pk(normalize) { it.toBooleanStrictOrNull() }) }
    fun pickMic(v: String) { saveAudioProfile("mic", mic.value, micProfile); mic.set(v); loadAudioProfile("mic", v, micProfile) }
    fun pickSpeaker(v: String) { saveAudioProfile("speaker", spk.value, spkProfile); spk.set(v); loadAudioProfile("speaker", v, spkProfile) }
    SdCard("Input") {
        SdRow("Microphone", first = true, stacked = true, icon = ClIcons.Mic, control = { ClSelect(mic.value, ::pickMic, inputs, "Microphone", Modifier.fillMaxWidth()) })
        SdRow("Input volume", stacked = true, info = "With Auto gain control on, raise this only if your mic is still too quiet.", control = { Slider(micVol, 0f, 200f, 100f, "Input volume") })
        SdRow("Mic test", stacked = true, control = {
            chat.cipherline.nativeapp.calls.MicTest(micVol.value, gate.value, gateDb.value)
        })
    }
    SdCard("Output") {
        SdRow("Speakers", first = true, stacked = true, icon = ClIcons.Volume, control = { ClSelect(spk.value, ::pickSpeaker, outputs, "Speakers", Modifier.fillMaxWidth()) })
        SdRow("Output volume", stacked = true, control = { Slider(spkVol, 0f, 200f, 100f, "Output volume") })
        SdRow("Speaker test", stacked = true, control = {
            var played by remember { mutableStateOf<String?>(null) }
            val ctx2 = LocalContext.current
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                ClButton("Test speakers", { chat.cipherline.nativeapp.calls.CallSounds.init(ctx2); chat.cipherline.nativeapp.calls.CallSounds.play(chat.cipherline.nativeapp.calls.CallSounds.Cue.Join); played = "Played through ${outputs.firstOrNull { it.value == spk.value }?.label ?: "the default speakers"} at ${spkVol.value.toInt()}%. Didn’t hear it? Check the volume or pick another output." }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Volume)
                played?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
            }
        })
        SdRow("Normalize voice volume", info = "Evens out how loud each person sounds to you. Per-person sliders still work; screen-share audio is left alone.", control = { Toggle(normalize) })
    }
    SdCard("Voice processing") {
        SdRow("Noise suppression", first = true, stacked = true, info = "Off: no cleanup, your mic as it is. Light (adds ${chat.cipherline.nativeapp.calls.AudioEngineV2.lightLatencyMs()} ms) cleans background noise out of your mic on your phone, before anyone hears it: it turns the background under your voice down as far as it will go without touching your voice, and sends silence while you are not talking. It does not remove other people talking near you.", control = {
            // A stored "strong" (old setting / desktop backup) shows as Light and is not rewritten.
            ClSelect(chat.cipherline.nativeapp.calls.AudioEngineV2.normalizeNoiseMode(ns.value), ns::set, listOf(SdOption("off", "Off"), SdOption("light", "Light")), "Noise suppression engine", Modifier.fillMaxWidth())
        })
        SdRow("Noise gate", info = "Off by default. When on, whenever your microphone is quieter than the line you set, nothing is sent, so room noise and breathing disappear. Anything under the line is cut, including soft speech. Drag the marker so your room sits to its left and your voice to its right; Mic test shows your microphone level as the gate sees it.", control = { Toggle(gate) })
        if (gate.value) {
            SdRow("Gate threshold", stacked = true, control = {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(Modifier.weight(1f)) { ClSlider(gateDb.value, gateDb::set, chat.cipherline.nativeapp.calls.AudioEngineV2.GATE_MIN_DB, chat.cipherline.nativeapp.calls.AudioEngineV2.GATE_MAX_DB, 1f, resetValue = chat.cipherline.nativeapp.calls.AudioEngineV2.GATE_DEFAULT_DB, label = "Noise gate threshold") }
                    ClText("${gateDb.value.toInt()} dB", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(52.dp))
                }
            })
        }
        SdRow("Push to talk", control = { Toggle(ptt) })
        SdRow("Echo cancellation", info = "Stops people hearing themselves when your mic picks up your speakers. Leave it off with headphones.", control = { Toggle(echo) })
        SdRow("Auto gain control", info = "Evens out whisper-to-shout swings in your own voice before it is sent. Remembered per microphone.", control = { Toggle(agc) })
        SdDisclosure("Mic EQ & audio health") {
            SdRow("Mic EQ", first = true, control = { Toggle(eq) })
            // The 12 kHz band (desktop has five) needs a capture rate above 24 kHz. The rate is what the audio pipeline REPORTED on the last call
            // (`dev.capture_rate`); never seen yet = show the band, make no claim.
            val capRate = numPref("dev.capture_rate", 0f).value.toInt()
            val lowRate = capRate in 1..24_000
            bands.filter { it.second != "12k" || !lowRate }.forEach { (p, label) ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClText(label, Cl.Roles.monoSm, ClTone.Tertiary, modifier = Modifier.width(34.dp))
                    Box(Modifier.weight(1f)) { ClSlider(p.value, p::set, -12f, 12f, 1f, resetValue = 0f, enabled = eq.value, label = "$label Hz") }
                    ClText("${p.value.toInt()} dB", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(44.dp))
                }
            }
            if (lowRate) ClText("No 12 kHz band here: on this phone your voice was captured at ${capRate / 1000} kHz on your last call, so nothing up there could be heard.", Cl.Roles.caption, ClTone.Tertiary)
            SdRow("Audio health", value = chat.cipherline.nativeapp.calls.AudioHealth.summaryText())
        }
    }
    SdCard("Video") {
        SdRow("Camera", info = "The preview never starts on its own: your camera is only on while it’s showing.", first = true, stacked = true, icon = ClIcons.Camera, control = {
            ClSelect(cam.value, cam::set, listOf(SdOption("front", "Front camera"), SdOption("back", "Back camera")), "Camera", Modifier.fillMaxWidth())
        })
        // CALL-owner 2026-11-16: only the sizes THIS camera does at 30 fps (24+ at worst) are offered, each with its reason when hidden.
        val camCaps = remember(cam.value) { chat.cipherline.nativeapp.calls.CameraQuality.caps(context, cam.value != "back") }
        val qOptions = listOf(SdOption("auto", "Auto (best your camera does)")) + chat.cipherline.nativeapp.calls.CameraQuality.tiers.map { it.first }.filter { camCaps.supported[it] != false }.map {
            SdOption(it, when (it) { "1440p" -> "1440p (2560×1440)" + if (camCaps.hwEncoder1440) "" else " · software encoder"; "1080p" -> "1080p (1920×1080)"; "720p" -> "720p (1280×720)"; else -> "480p (854×480)" })
        }
        val hidden = chat.cipherline.nativeapp.calls.CameraQuality.tiers.map { it.first }.filter { camCaps.supported[it] == false }.joinToString(" ") { "$it isn’t offered: ${camCaps.reasons[it]}." }
        SdRow("Camera quality", info = "Higher sizes use more battery and warm the phone; the picture steps down by itself when it gets hot or the connection is poor.${if (camCaps.hwEncoder1440) "" else " 1440p would be encoded in software here."}${if (hidden.isNotEmpty()) " $hidden" else ""} Applies the next time your camera starts.", stacked = true, control = {
            ClSelect(if (camQ.value in qOptions.map { it.value }) camQ.value else "auto", camQ::set, qOptions, "Camera quality", Modifier.fillMaxWidth())
        })
        val help = mapOf(
            "auto" to "Other people’s cameras sharpen with the size you show them at, and drop in quality when lots of cameras are on.",
            "reduced" to "Easier on your phone: other cameras in low quality (the one speaking a little sharper), at most 9 decoded at once — the rest show their avatar until they talk. A camera you focus stays sharp.",
            "datasaver" to "For metered connections: every camera in low quality, a focused one in medium, at most 9 at once, and screen shares capped at 30 fps where the sharer allows it.",
        )
        SdRow("Incoming video quality", info = help[incoming.value], stacked = true, control = {
            ClSelect(incoming.value, incoming::set, listOf(SdOption("auto", "Auto"), SdOption("reduced", "Reduced"), SdOption("datasaver", "Data saver")), "Incoming video quality", Modifier.fillMaxWidth())
        })
        SdDisclosure("Picture adjustments") {
            listOf(bright to "Brightness", contrast to "Contrast", sat to "Saturation").forEach { (p, label) ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    ClText(label, Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.width(84.dp))
                    Box(Modifier.weight(1f)) { ClSlider(p.value, p::set, 0f, 200f, 1f, resetValue = 100f, label = label) }
                    ClText("${p.value.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(44.dp))
                }
            }
            Box(Modifier.padding(vertical = 8.dp)) { ClButton("Reset picture", { bright.set(100f); contrast.set(100f); sat.set(100f) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) }
            chat.cipherline.nativeapp.calls.CameraPreview(bright.value, contrast.value, sat.value)
        }
    }
}

@Composable
internal fun Slider(p: Pref<Float>, min: Float, max: Float, reset: Float, label: String, step: Float = 1f, enabled: Boolean = true) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(Modifier.weight(1f)) { ClSlider(p.value, p::set, min, max, step, resetValue = reset, enabled = enabled, label = label) }
        ClText("${p.value.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(44.dp))
    }
}

// ── 6 Notifications ── (moved to NotificationSettings.kt)

// ── 7 Privacy & Safety ────────────────────────────────────────────────────────────────────────

@Composable
private fun PrivacyPane() {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var receipts by remember { mutableStateOf(Core.engine.pref("read_receipts")) }
    var requests by remember { mutableStateOf(Core.engine.pref("allow_friend_requests")) }
    var mobile by remember { mutableStateOf(Core.engine.pref("show_mobile_presence")) }
    val typing = boolPref("privacy.typing_indicators", true)
    val shareSuggest = boolPref(chat.cipherline.nativeapp.share.ShareShortcuts.KEY, true)
    val images = strPref("privacy.image_auto_load", "known")
    val klipy = boolPref("privacy.klipy_enabled", false)
    val shield = boolPref(SCREEN_CAPTURE_KEY, false)
    fun set(key: String, v: Boolean) { scope.launch { runCatching { Core.engine.setPref(key, v) } } }
    ScreenLockCard()
    SdCard("What others see", info = "Typing and read receipts go through our server as signals. It sees which chat and when, never what was said. Turn them off and other people stop seeing yours.") {
        SdRow("Send read receipts", info = "When off, you won’t see other people’s read receipts either. Where you’ve read up to is still saved on our server, so your other devices stay in sync.", icon = ClIcons.Check, tone = if (receipts) SdTone.Lume else SdTone.Dim, first = true, control = { ClToggle(receipts, { receipts = it; set("read_receipts", it) }) })
        SdRow("Show typing indicators", icon = ClIcons.Edit, tone = if (typing.value) SdTone.Lume else SdTone.Dim, control = { Toggle(typing) })
        // B6: off stops publishing share targets and deletes the published ones (a failed save changes nothing).
        SdRow("Show chats in share suggestions", info = "Your recent chats can appear as shortcuts in the share sheet of other apps. Turn this off and Cipherline stops offering them and removes the ones already there.", icon = ClIcons.Share, tone = if (shareSuggest.value) SdTone.Lume else SdTone.Dim, control = {
            val ctx = LocalContext.current
            ClToggle(shareSuggest.value, { on -> if (chat.cipherline.nativeapp.share.ShareShortcuts.setEnabled(ctx, on)) shareSuggest.set(on) })
        })
        SdRow("Allow friend requests", icon = ClIcons.AddFriend, tone = if (requests) SdTone.Lume else SdTone.Dim, control = { ClToggle(requests, { requests = it; set("allow_friend_requests", it) }) })
        SdRow("Show when you’re on mobile", info = "When you’re only online on your phone, people who can see your status see a small phone instead of the dot. It never says which phone.", icon = Smartphone, tone = if (mobile) SdTone.Lume else SdTone.Dim, control = { ClToggle(mobile, { mobile = it; set("show_mobile_presence", it) }) })
    }
    SdCard("Images & GIFs", info = "Images from unknown hosts aren’t loaded until you tap, so the sender can’t learn your IP or that you read it. Well-known media hosts are safe to load.") {
        SdRow("Load linked images", icon = ClIcons.Image, first = true, stacked = true, control = {
            ClSelect(images.value, images::set, listOf(SdOption("known", "Known hosts only (recommended)"), SdOption("always", "Always"), SdOption("never", "Never")), "Load linked images", Modifier.fillMaxWidth())
        })
        // Desktop Privacy → "Show embeds" (2026-11-23; `privacy.show_embeds`, default on, backed up). Off: links only.
        val showEmbeds = boolPref("privacy.show_embeds", true)
        SdRow("Show embeds", info = "Previews others send don’t contact the site. Directly linked images and GIFs load from the site, and videos and players connect when you press play, which shares your IP address with that site. Turn this off to show links only.", icon = ClIcons.Link, tone = if (showEmbeds.value) SdTone.Lume else SdTone.Dim, control = { Toggle(showEmbeds) })
        SdRow("GIF search (KLIPY)", info = "KLIPY sees your IP address and what you search for, and KLIPY GIFs in your chats load from its servers. Off: nothing is sent to KLIPY.", icon = ClIcons.Search, tone = if (klipy.value) SdTone.Lume else SdTone.Dim, control = { Toggle(klipy) })
    }
    // Desktop Privacy & safety → "Explicit images" (owner decision D3a): acts on the SENDER's label; this phone never scans anything.
    ExplicitImagesCard()
    // Desktop Privacy → "Opening links" + "Trusted websites" (external-link-warning).
    LinkWarningCards()
    // Link previews built on THIS phone (docs/handoff/embeds-send.md). Hidden in a build whose privacy policy does not yet disclose them
    // (BuildConfig.LINK_PREVIEWS: on in every build since the owner approved it on 2026-11-27; off only in a build made with CL_LINK_PREVIEWS=0).
    if (chat.cipherline.nativeapp.BuildConfig.LINK_PREVIEWS) {
        val previews = boolPref("privacy.generate_link_previews", true)
        SdCard("Link previews") {
            SdRow("Generate link previews", info = "When you type or paste a link, your device visits it to build a preview that travels inside the encrypted message, so the people you send it to see it without contacting the site. For a page with no preview picture, your device loads the page in a locked-down hidden window to take a snapshot of it. The site’s scripts run there for a few seconds.",
                icon = ClIcons.Link, tone = if (previews.value) SdTone.Lume else SdTone.Dim, first = true, control = { Toggle(previews) })
        }
    }
    SdCard("This device") {
        SdRow("Hide from screenshots & recordings", icon = ClIcons.Hide, tone = if (shield.value) SdTone.Lume else SdTone.Dim, first = true, control = {
            Toggle(shield) { applyScreenCaptureProtection(context as? Activity, it) }
        })
    }
    Column(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        // srv-settings #162: equal halves while both labels fit on one line, else one above the other ("Terms of Service" wrapped
        // onto two lines beside a shorter "Privacy Policy").
        chat.cipherline.nativeapp.design.AdaptivePair(Modifier.fillMaxWidth(), minHalf = 172.dp,
            first = { m -> ClButton("Privacy Policy", { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://cipherline.chat/privacy"))) }, m, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.External, fullWidth = true) },
            second = { m -> ClButton("Terms of Service", { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://cipherline.chat/terms"))) }, m, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.External, fullWidth = true) })
    }
}

// ── 8 Storage ─────────────────────────────────────────────────────────────────────────────────

private fun dirSize(f: File): Long = if (f.isFile) f.length() else f.listFiles()?.sumOf { dirSize(it) } ?: 0L

@Composable
private fun StoragePane() {
    val context = LocalContext.current
    val msgOpts = uniffi.cl_ffi.retentionChoices(false).map { SdOption(it, uniffi.cl_ffi.retentionLabel(it)) }
    val attOpts = uniffi.cl_ffi.retentionChoices(true).map { SdOption(it, uniffi.cl_ffi.retentionLabel(it)) }
    // Desktop StorageSettings "Default retention": the engine owns these (cl-sync retention.rs),
    // and a shorter window asks first, with how many existing items it removes.
    val typeLabels = mapOf("dm" to "Direct Messages", "group" to "Group Chats", "server" to "Server Channels")
    var version by remember { mutableStateOf(0) }
    var pending by remember { mutableStateOf<RetentionChange?>(null) }
    // "Move your history" is the pane's first card (spec F): the own-device LAN transfer, the only way history moves between devices.
    run { var showRestore by remember { mutableStateOf(false) }; chat.cipherline.nativeapp.near.MoveHistoryCard { showRestore = true }; if (showRestore) BackupRestoreSheet(onDone = { showRestore = false }) }
    SdCard("Default retention", info = "Applies to this device only: it doesn’t sync and isn’t in backups. A chat can override it from its info page.") {
        // perf (small-ui): the stored defaults are read once, on IO (was six engine calls on the UI thread per pane entry).
        val defaults = rememberIo(Unit, version) { typeLabels.keys.associateWith { t -> Core.engine.retentionDefault(t, false) to Core.engine.retentionDefault(t, true) } }
        if (defaults != null) typeLabels.entries.forEachIndexed { i, (type, label) ->
            val m = defaults.getValue(type).first
            val a = defaults.getValue(type).second
            fun change(attachment: Boolean, old: String, new: String) {
                if (new == old) return
                val choices = uniffi.cl_ffi.retentionChoices(attachment)
                val apply: () -> Unit = { runCatching { Core.engine.setRetentionDefault(type, attachment, new) }; version++ }
                if (choices.indexOf(new) > choices.indexOf(old)) {
                    pending = RetentionChange(
                        "Shortening $label ${if (attachment) "attachments" else "messages"} to ${uniffi.cl_ffi.retentionLabel(new)}",
                        Core.engine.retentionDefaultPreview(type, attachment, new),
                        if (attachment) "attachments" else "messages",
                        apply,
                    ) { Core.engine.sweepRetention(null); Unit }
                } else apply()
            }
            SdRow(label, first = i == 0, stacked = true, control = {
                chat.cipherline.nativeapp.design.AdaptivePair(
                    first = { mod -> Column(mod) { SubLabel("Messages"); ClSelect(m, { change(false, m, it) }, msgOpts, "$label messages", Modifier.fillMaxWidth()) } },
                    second = { mod -> Column(mod) { SubLabel("Attachments"); ClSelect(a, { change(true, a, it) }, attOpts, "$label attachments", Modifier.fillMaxWidth()) } },
                )
            })
        }
        pending?.let { p -> RetentionConfirm(p, onDone = { pending = null }) }
    }
    ConversationStorageCards()   // ui/StoragePane.kt (notif-settings lane): per-chat storage, clear history, orphans
    BackupsCard()
}

// ── 9 Subscription ────────────────────────────────────────────────────────────────────────────

@Composable
private fun BillingPane() = BillingPaneBlock()   // ui/Billing.kt (client-gate lane)

// ── 10 Advanced ───────────────────────────────────────────────────────────────────────────────

@Composable
private fun AdvancedPane() {
    // ui/Diagnostics.kt (notif-settings lane): Help & feedback, Troubleshooting logs, About.
    HelpFeedbackCard()
    TroubleshootingCard()
    KeyDiagnosticsCard()
    AboutCard()
}

// ── 11 Danger Zone ────────────────────────────────────────────────────────────────────────────

@Composable
private fun DangerPane() {
    val scope = rememberCoroutineScope()
    var deleting by remember { mutableStateOf(false) }
    var confirmOut by remember { mutableStateOf(false) }
    SdCard(danger = true) {
        SdRow("Sign out", info = "Removes this phone from your account. Messages live on your devices, so back up first if it’s your only one.", icon = ClIcons.SignOut, tone = SdTone.Dim, first = true, stacked = true, control = {
            ClButton("Sign out", { confirmOut = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.SignOut)
        })
        SdRow("Delete account", note = "Permanent. It can’t be undone.", icon = ClIcons.Trash, tone = SdTone.Flash, stacked = true, control = {
            ClButton("Delete account", { deleting = true }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
        })
    }
    if (deleting) DeleteAccountDialog { deleting = false }
    // ACC-016: desktop confirms before signing out; this row used to sign out on one tap.
    if (confirmOut) ConfirmDialog(
        "Sign out and remove this phone?",
        "This phone will be removed from your account’s devices. Your messages live on your devices, not on our servers. If this is your only device, make a backup first (Settings → Storage).",
        "Sign out",
        onConfirm = { confirmOut = false; scope.launch { runCatching { Core.engine.signOut() } } },
        onDismiss = { confirmOut = false },
    )
}

/** The user's avatar, top right of the home pages: opens Settings (desktop's user panel). */
@Composable
fun SettingsAvatarButton(onOpen: () -> Unit) {
    // UT-N: composed before the profile loaded it stayed "YO" (from "You") for the whole session;
    // re-read the tag as engine events arrive (a rename, the first profile fetch).
    var name by remember { mutableStateOf("You") }
    LaunchedEffect(Unit) {
        name = withContext(Dispatchers.IO) { Core.engine.myTag()?.substringBefore('#') } ?: name
        // perf-1: every engine event (each incoming message is several) used to cost a database read here, on EVERY page that shows this button;
        // a rename / first profile fetch is not urgent to the millisecond, so at most one read per 1.5 s.
        // perf-2 (BATTERY): `sample` is a fixed-period ticker for as long as it is collected (a wake-up every 1.5 s on every page showing this button, forever);
        // conflate() + a trailing delay is the same "at most one read per 1.5 s, ending on the latest event" with no ticker while idle.
        Core.events.conflate().collect { withContext(Dispatchers.IO) { Core.engine.myTag()?.substringBefore('#') }?.let { n -> if (n != name) name = n }; kotlinx.coroutines.delay(1500) }
    }
    // usertest3: a 48 dp target (was 38) that TalkBack reads as "Settings" (it read nothing but "UT").
    Box(Modifier.size(48.dp).clip(CircleShape).clickable(onClickLabel = "Open settings", onClick = onOpen)
        .semantics(mergeDescendants = true) { contentDescription = "Settings"; role = androidx.compose.ui.semantics.Role.Button }, contentAlignment = Alignment.Center) {
        // Until the name arrives the avatar draws as a plain disc (no wrong letters).
        ClAvatar(Core.me ?: "", name, 30.dp)
    }
}
