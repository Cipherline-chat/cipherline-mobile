package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.calls.CallPersonalization
import chat.cipherline.nativeapp.calls.EntranceAudio
import chat.cipherline.nativeapp.calls.EntranceSounds
import chat.cipherline.nativeapp.calls.OwnEntranceSound
import chat.cipherline.nativeapp.calls.SpeakingAvatar
import chat.cipherline.nativeapp.core.Core
import uniffi.cl_ffi.entranceListenerGain
import chat.cipherline.nativeapp.design.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private val SOUNDS = listOf(
    "bubble-pop" to "Bubble pop", "sonar-ping" to "Sonar ping", "tide-chime" to "Tide chime", "glass-drop" to "Glass drop", "kelp-pluck" to "Kelp pluck",
    "wave-swell" to "Wave swell", "deep-bell" to "Deep bell", "coral-arp" to "Coral arpeggio", "lantern-twinkle" to "Lantern twinkle", "soft-knock" to "Soft knock",
)

/**
 * THE call-personalization picker (desktop `CallPersonalizeCard`, Settings > Activity & Style > Calls): your speaking-ring
 * colour (the stock green, seven presets, or any `#rrggbb` that reads on the dark background), your entrance sound (one of
 * ten built-ins, or your OWN clip: upload, trim, level, preview, remove), and the listener switch for other people's
 * entrance sounds. Colour and sound are public cosmetics saved with `PATCH /me/personalization` through the one store
 * (`CallPersonalization`); a custom sound's audio never reaches the server (see `EntranceTransport`).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun CallPersonalizeCard() {
    val scope = rememberCoroutineScope()
    // The engine may still be opening right after launch: wait for the id instead of reading nobody.
    var me by remember { mutableStateOf(Core.me ?: "") }
    LaunchedEffect(Unit) { while (me.isEmpty()) { kotlinx.coroutines.delay(300); me = Core.me ?: "" } }
    val listener = boolPref("call.play_entrance_sounds", true)
    var loaded by remember { mutableStateOf(false) }
    var note by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var custom by remember { mutableStateOf("") }
    var customErr by remember { mutableStateOf<String?>(null) }
    var editing by remember { mutableStateOf(false) }
    var confirmRemove by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    val version by OwnEntranceSound.version.collectAsState()
    val own = remember(version, loaded) { OwnEntranceSound.current() }
    // Subscribes to the store: a landed read / a save re-draws this card.
    val mine = CallPersonalization.entry(me)
    val ring = mine.ring
    val sound = mine.sound
    LaunchedEffect(me) {
        if (me.isEmpty()) return@LaunchedEffect
        // Right after launch the engine may not answer yet: a few tries, 1 s apart, before showing the defaults.
        for (i in 0 until 6) { val r = runCatching { CallPersonalization.readStrict(me, 0) }; if (r.isSuccess) break; chat.cipherline.nativeapp.core.ClLog.w("CallPersonalization", "read failed", r.exceptionOrNull()); kotlinx.coroutines.delay(1_000) }
        loaded = true
        custom = CallPersonalization.entry(me).ring ?: ""
    }
    fun save(ringV: Any? = CallPersonalization.KEEP, soundV: Any? = CallPersonalization.KEEP, said: String, after: () -> Unit = {}) {
        scope.launch {
            note = null; error = null
            runCatching { CallPersonalization.saveOwn(me, ringV, soundV) }.onSuccess { note = said; after() }.onFailure { error = "Could not save that. Check your connection and try again." }
        }
    }
    val serverCustom = EntranceSounds.customId(sound)
    val ringLabel = if (ring == null) "Default" else CallPersonalization.PRESETS.firstOrNull { it.second == ring }?.first ?: "Custom $ring"
    val soundLabel = when { sound == null -> "None"; serverCustom != null -> "Custom"; else -> SOUNDS.firstOrNull { it.first == sound }?.second ?: sound }
    SdCard("Calls", info = "Others in a call see your ring colour and hear your entrance sound.") {
        SdRow("Speaking ring", value = ringLabel, icon = ClIcons.Mic, first = true, stacked = true, control = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp), modifier = Modifier.fillMaxWidth()) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    // Your own avatar, ringed the way the others will see you speaking.
                    SpeakingAvatar(me, "You", 44.dp, speaking = true, glow = 8.dp)
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    val opts = listOf<Triple<String, String?, Color>>(Triple("Default", null, CallPersonalization.resolve(null))) + CallPersonalization.PRESETS.map { Triple(it.first, it.second, CallPersonalization.resolve(it.second)) }
                    opts.forEach { (label, hex, c) ->
                        val sel = ring == hex
                        Box(
                            Modifier.size(48.dp).clip(CircleShape).background(c).then(if (sel) Modifier.border(3.dp, Cl.Colors.text, CircleShape) else Modifier.border(1.dp, Color.White.copy(alpha = .2f), CircleShape))
                                .semantics { role = Role.RadioButton; selected = sel; contentDescription = "Speaking ring: $label" }
                                .clickable(enabled = loaded) { customErr = null; save(ringV = hex, said = "Speaking ring: $label") { custom = hex ?: "" } },
                            contentAlignment = Alignment.Center,
                        ) { if (sel) ClIcon(ClIcons.Check, 20.dp, Color.Black.copy(alpha = 0.7f)) }
                    }
                }
                ClInput(custom, { custom = it.trim().lowercase(); customErr = null }, label = "Custom ring colour", placeholder = "#25e0c8", error = customErr)
                ClButton("Use this colour", {
                    when {
                        !CallPersonalization.isRingHex(custom) -> customErr = "Use a colour like #25e0c8."
                        !CallPersonalization.isReadable(custom) -> customErr = "That one is too dark to see against the dark background. Try a brighter shade."
                        else -> save(ringV = custom, said = "Speaking ring: $custom")
                    }
                }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = loaded && custom.isNotEmpty() && custom != ring)
            }
        })
        SdRow("Entrance sound", value = soundLabel, icon = ClIcons.Volume, stacked = true, control = {
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                (listOf<Pair<String?, String>>(null to "None") + SOUNDS).forEach { (id, label) ->
                    val sel = serverCustom == null && sound == id
                    SoundRow(label, null, sel, loaded) { if (id != null) EntranceSounds.play(id); save(soundV = id, said = "Entrance sound: $label") }
                }
                val customOn = serverCustom != null
                SoundRow(if (own != null || customOn) "Custom" else "Custom…", if (own != null) "Your own sound, ${"%.1f".format(own.durationMs / 1000.0)} s" else "Upload your own, up to 2.5 s", customOn, loaded) {
                    if (own != null) { if (serverCustom != own.id) save(soundV = "custom:${own.id}", said = "Entrance sound: your custom sound") } else editing = true
                }
                if (customOn) {
                    val here = own != null && own.id == serverCustom
                    Column(Modifier.fillMaxWidth().padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClText(
                            if (here) "Your sound: ${"%.1f".format(own!!.durationMs / 1000.0)} s, ${if (own.size < 1024) "${own.size} B" else "${Math.round(own.size / 1024.0)} KB"}. Kept on your devices only and sent, encrypted, to the people in a call when you join."
                            else "Your custom sound is not on this device yet. It arrives with your other devices’ sync or a backup restore; until then, nobody hears it from here. You can also choose a new one.",
                            Cl.Roles.caption, ClTone.Secondary,
                        )
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (here) ClButton("Preview", {
                                scope.launch {
                                    val b = withContext(Dispatchers.IO) { Core.engine.ownEntranceSoundBytes() }
                                    val dec = b?.let { EntranceAudio.decodeBytes(it) }
                                    if (dec == null) error = "Your sound could not be read on this device."
                                    else EntranceSounds.previewCustom(dec.samples, dec.rate, entranceListenerGain(EntranceAudio.toBytes(dec.samples), 1u, dec.rate.toUInt()))
                                }
                            }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Play)
                            ClButton(if (here) "Replace" else "Choose a file", { editing = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Refresh)
                            ClButton("Remove", { confirmRemove = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, loading = removing, icon = ClIcons.Trash)
                        }
                    }
                }
            }
        })
        SdRow("Hear others’ entrance sounds", icon = ClIcons.Volume, control = { Toggle(listener) })
    }
    error?.let { ClText(it, Cl.Roles.caption, ClTone.Careful) }
    note?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
    if (editing) CustomEntranceSheet(me, onDone = { note = it; error = null }, onCancel = { editing = false }, onError = { error = it })
    if (confirmRemove) ConfirmDialog(
        "Remove your custom sound?", "Remove your custom sound from all your devices?", "Remove",
        onConfirm = {
            confirmRemove = false; removing = true
            scope.launch {
                runCatching { withContext(Dispatchers.IO) { Core.engine.ownEntranceSoundRemove() } }
                OwnEntranceSound.changed()
                if (serverCustom != null) save(soundV = null, said = "Custom entrance sound removed") else note = "Custom entrance sound removed"
                removing = false; editing = false
            }
        },
        onDismiss = { confirmRemove = false },
    )
}

@Composable
private fun SoundRow(label: String, blurb: String?, sel: Boolean, enabled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(10.dp))
            .background(if (sel) Cl.Colors.lume.copy(alpha = .10f) else Color.Transparent)
            .semantics { role = Role.RadioButton; selected = sel }
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Column(Modifier.weight(1f)) {
            ClText(label, Cl.Roles.body, color = if (sel) Cl.Colors.lume else Cl.Colors.text)
            blurb?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary) }
        }
        if (sel) ClIcon(ClIcons.Check, 16.dp, Cl.Colors.lume)
    }
}
