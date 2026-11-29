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
import androidx.compose.foundation.layout.padding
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
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import uniffi.cl_ffi.ProfileFfi
import java.io.File
import java.time.ZoneId

// ── 6 Notifications ───────────────────────────────────────────────────────────────────────────

private val NOTIF_KEYS = listOf(
    "notif.enabled", "notif.sounds_enabled", "notif.master_volume", "notif.show_preview", "notif.show_sender_avatar",
    "notif.quick_reply_enabled", "notif.suppress_when_active_conv", "notif.suppress_when_app_open", "notif.tips",
    "notif.show_badge_count", "notif.badge_only_mentions", "notif.badge_includes_muted", "notif.dnd_manual",
    "notif.dnd_schedule_enabled", "notif.dnd_start", "notif.dnd_end", "notif.dnd_days", "notif.dnd_when_in_call",
    "notif.dnd_when_screensharing", "notif.dnd_when_status_away", "notif.dnd_let_mentions_through", "notif.keywords",
    "notif.ring_volume", "notif.lock_screen", "notif.app_sounds_enabled", "notif.app_sounds_volume", "notif.ringback_enabled",
)

/**
 * ACC-059: what Android currently plays for one of our notification channels. On Android 8+ the CHANNEL owns the sound (and vibration,
 * pop-up and lock-screen behaviour): the app cannot set it per notification and must not fight that, so the in-app list shows the
 * choice and opens the system picker for it.
 */
private fun channelSoundLabel(ctx: Context, id: String): String {
    if (Build.VERSION.SDK_INT < 26) return "Android default"
    val ch = ctx.getSystemService(android.app.NotificationManager::class.java)?.getNotificationChannel(id) ?: return "Android default"
    if (ch.importance == android.app.NotificationManager.IMPORTANCE_NONE) return "Off in Android"
    val uri = ch.sound
    if (uri == null || ch.importance <= android.app.NotificationManager.IMPORTANCE_LOW) return "Silent"
    if (uri == android.provider.Settings.System.DEFAULT_NOTIFICATION_URI) return "Default notification sound"
    return runCatching { RingtoneManager.getRingtone(ctx, uri)?.getTitle(ctx) }.getOrNull()?.takeIf { it.isNotBlank() } ?: "Custom sound"
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun NotificationsPaneBlock() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var gen by remember { mutableStateOf(0) }
    androidx.compose.runtime.key(gen) {
        val enabled = boolPref("notif.enabled", true)
        val sounds = boolPref("notif.sounds_enabled", true)
        val master = numPref("notif.master_volume", 80f)
        val preview = strPref("notif.show_preview", "full")
        val avatar = boolPref("notif.show_sender_avatar", true)
        val quick = boolPref("notif.quick_reply_enabled", true)
        val suppressConv = boolPref("notif.suppress_when_active_conv", true)
        val suppressApp = boolPref("notif.suppress_when_app_open", true)
        val tips = boolPref("notif.tips", true)
        val badge = boolPref("notif.show_badge_count", true)
        val badgeMentions = boolPref("notif.badge_only_mentions", false)
        val badgeMuted = boolPref("notif.badge_includes_muted", false)
        val dnd = boolPref("notif.dnd_manual", false)
        val sched = boolPref("notif.dnd_schedule_enabled", false)
        val start = numPref("notif.dnd_start", 22f * 60)
        val end = numPref("notif.dnd_end", 8f * 60)
        val days = strPref("notif.dnd_days", "0123456")
        val inCall = boolPref("notif.dnd_when_in_call", false)
        val away = boolPref("notif.dnd_when_status_away", false)
        val mentionsThrough = boolPref("notif.dnd_let_mentions_through", false)
        val keywords = strPref("notif.keywords", "")
        val ring = numPref("notif.ring_volume", 70f)
        var newKeyword by remember { mutableStateOf("") }
        var confirmReset by remember { mutableStateOf(false) }

        // The master switch also decides whether the server may wake this phone at all.
        LaunchedEffect(enabled.value) { chat.cipherline.nativeapp.core.Push.syncToken(context) }
        var allowed by remember { mutableStateOf(chat.cipherline.nativeapp.core.Push.permitted(context)) }
        // Coming back from Android's sound picker: re-read each channel's sound.
        var soundTick by remember { mutableStateOf(0) }
        androidx.lifecycle.compose.LifecycleResumeEffect(Unit) {
            soundTick++
            allowed = chat.cipherline.nativeapp.core.Push.permitted(context)
            chat.cipherline.nativeapp.core.Push.syncToken(context)
            onPauseOrDispose { }
        }

        SdCard("General") {
            SdRow("Notifications", first = true, control = { Toggle(enabled) })
            if (enabled.value && !allowed) {
                SdRow("Turned off in Android", note = "Blocked by Android. Allow them in system settings.", icon = ClIcons.Bell, tone = SdTone.Warm, control = {
                    ClButton("Open settings", {
                        context.startActivity(android.content.Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                            .putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, context.packageName))
                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                })
            }
            SdRow("Notification sounds", control = { Toggle(sounds) })
            if (sounds.value) {
                val box = RoundedCornerShape(12.dp)
                Row(Modifier.fillMaxWidth().padding(bottom = 8.dp).background(Cl.Colors.abyss.copy(alpha = 0.6f), box).border(1.dp, Cl.Colors.border, box).padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.VolumeOff, 13.dp, Cl.Colors.faint)
                    Box(Modifier.weight(1f)) { ClSlider(master.value, master::set, 0f, 100f, 5f, resetValue = 80f, label = "Notification volume") }
                    ClIcon(ClIcons.Volume, 13.dp, Cl.Colors.faint)
                    ClText("${master.value.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(40.dp))
                }
            }
            SdRow("Message preview", stacked = true, control = {
                ClSelect(preview.value, preview::set, listOf(SdOption("full", "Full message"), SdOption("sender_only", "Sender name only"), SdOption("hidden", "Hidden")), "Message preview", Modifier.fillMaxWidth())
            })
            SdRow("Idle timeout", info = "After this long away you show as Away, and new messages start going to your other devices.", stacked = true, control = {
                val idleMin = strPref("notif.idle_timeout_minutes", "5")
                ClSelect(idleMin.value, idleMin::set, listOf(1, 2, 5, 10, 15, 30).map { SdOption(it.toString(), if (it == 1) "1 minute" else "$it minutes") }, "Idle timeout", Modifier.fillMaxWidth())
            })
            SdDisclosure("More options") {
                SdRow("Show profile pictures", note = if (preview.value == "full") null else "Needs Message preview: Full message.", first = true, enabled = preview.value == "full", control = { Toggle(avatar, enabled = preview.value == "full") })
                SdRow("Quick reply from notification", control = { Toggle(quick) })
                SdRow("Silent when the chat is open", control = { Toggle(suppressConv) })
                SdRow("Silent while the app is open", control = { Toggle(suppressApp) })
                SdRow("Getting-started tips", control = { Toggle(tips) })
                val lock = strPref("notif.lock_screen", chat.cipherline.nativeapp.core.Push.lockScreenMode())
                val lockOn = remember { chat.cipherline.nativeapp.ui.ScreenLock.current().enabled }
                SdRow("On the lock screen", stacked = true, control = {
                    ClSelect(lock.value, lock::set, listOf(SdOption("show", "Show content"), SdOption("hide", "Hide content"), SdOption("none", "Don’t show at all")), "Lock screen notifications", Modifier.fillMaxWidth())
                })
                if (lockOn && lock.value == "show") {
                    SdRow("Screen Lock is on", note = "Anyone holding your phone can read these. Choose “Hide content” to keep them private.", icon = ClIcons.Lock, tone = SdTone.Warm, control = {
                        ClButton("Hide", { lock.set("hide") }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                    })
                }
                SdRow("Show unread badge", control = { Toggle(badge) })
                if (badge.value) {
                    Column(Modifier.padding(start = 16.dp)) {
                        SdRow("Count mentions only", control = { Toggle(badgeMentions) })
                        SdRow("Count muted chats", control = { Toggle(badgeMuted) })
                    }
                }
            }
        }

        SdCard("Do Not Disturb") {
            SdRow("Pause all notifications", first = true, badge = if (dnd.value) ({ SdChip("Active", SdTone.Flash) }) else null, control = { Toggle(dnd) })
            SdDisclosure("Schedule & auto-pause") {
                SubLabel("Quiet hours schedule")
                SdRow("Enable schedule", first = true, control = { Toggle(sched) })
                if (sched.value) {
                    Row(Modifier.padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClText("From", Cl.Roles.caption, ClTone.Tertiary); TimePicker(start)
                    }
                    Row(Modifier.padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ClText("To", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.width(30.dp)); TimePicker(end)
                    }
                    Row(Modifier.padding(vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        listOf("S", "M", "T", "W", "T", "F", "S").forEachIndexed { i, l ->
                            val on = days.value.contains(i.toString())
                            Box(
                                Modifier.width(34.dp).clip(CircleShape).background(if (on) Cl.Colors.lume.copy(alpha = 0.18f) else Cl.Colors.surface)
                                    .border(1.dp, if (on) Cl.Colors.lume.copy(alpha = 0.4f) else Cl.Colors.border, CircleShape)
                                    .clickable { days.set(if (on) days.value.replace(i.toString(), "") else (days.value + i).toCharArray().sorted().joinToString("")) }
                                    .padding(vertical = 8.dp),
                                contentAlignment = Alignment.Center,
                            ) { ClText(l, Cl.Roles.label, if (on) ClTone.Accent else ClTone.Tertiary) }
                        }
                    }
                }
                SubLabel("Auto-pause when…")
                SdRow("In a voice or video call", first = true, icon = ClIcons.Phone, control = { Toggle(inCall) })
                SdRow("Status is Do Not Disturb", value = "Always", icon = ClIcons.BellOff, control = { ClToggle(true, {}, enabled = false) })
                SdRow("Status is Idle / Away", icon = ClIcons.Clock, control = { Toggle(away) })
            }
            SdRow("Let @mentions through", control = { Toggle(mentionsThrough) })
        }

        SdCard("Mention keywords") {
            val list = keywords.value.split('\n').filter { it.isNotBlank() }
            if (list.isEmpty()) ClText("No keywords added yet", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(vertical = 6.dp))
            else FlowRow(Modifier.padding(vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                list.forEach { kw ->
                    Row(
                        Modifier.clip(CircleShape).background(Cl.Colors.lume.copy(alpha = 0.15f)).border(1.dp, Cl.Colors.lume.copy(alpha = 0.2f), CircleShape)
                            .clickable { keywords.set(list.filter { it != kw }.joinToString("\n")) }.padding(start = 10.dp, end = 8.dp, top = 5.dp, bottom = 5.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        ClText(kw, Cl.Roles.label, ClTone.Accent)
                        ClIcon(ClIcons.Close, 11.dp, Cl.Colors.lume)
                    }
                }
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.weight(1f)) { ClInput(newKeyword, { newKeyword = it.take(60) }, placeholder = "Add a keyword…") }
                ClButton("Add", {
                    val k = newKeyword.trim().lowercase()
                    if (k.isNotEmpty() && k !in list) keywords.set((list + k).joinToString("\n"))
                    newKeyword = ""
                }, enabled = newKeyword.isNotBlank())   // srv-settings #162: Md = the field's 44 dp height (Sm was 36, beside a 44 dp field)
            }
            // Try a phrase against the list: whole words only ("deploy" is not in "redeployment").
            var probe by remember { mutableStateOf("") }
            if (list.isNotEmpty()) {
                SubLabel("Try a message")
                ClInput(probe, { probe = it }, placeholder = "Type a message to test…")
                val hit = if (probe.isBlank()) null else uniffi.cl_ffi.keywordMatches(probe, list)
                if (probe.isNotBlank()) ClText(if (hit != null) "Matches “$hit” — this would notify you." else "No keyword matches this.", Cl.Roles.caption, if (hit != null) ClTone.Accent else ClTone.Tertiary, modifier = Modifier.padding(top = 6.dp))
            }
        }

        SdCard("Sounds by category", info = "Android owns these: each kind keeps its own sound, vibration, pop-up and lock-screen behaviour.") {
            remember { chat.cipherline.nativeapp.core.Push.ensureChannels(context) }
            val channels = listOf(
                Triple(chat.cipherline.nativeapp.core.Push.CH_MESSAGES, "Messages", "Direct messages, group chats and server channels"),
                Triple(chat.cipherline.nativeapp.core.Push.CH_MENTIONS, "Mentions", "@mentions and your keywords"),
                Triple(chat.cipherline.nativeapp.core.Push.CH_FRIENDS, "Friend requests", "Someone wants to be friends"),
                Triple(chat.cipherline.nativeapp.core.Push.CH_CALLS, "Calls", "Incoming calls"),
                Triple(chat.cipherline.nativeapp.core.Push.CH_SYSTEM, "System", "Account and device notices"),
            )
            channels.forEachIndexed { i, (id, title, desc) ->
                val now = remember(soundTick) { channelSoundLabel(context, id) }
                SdRow(title, value = now, first = i == 0, icon = ClIcons.Bell, control = {
                    ClButton("Change", {
                        context.startActivity(android.content.Intent(android.provider.Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                            .putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, context.packageName)
                            .putExtra(android.provider.Settings.EXTRA_CHANNEL_ID, id))
                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                })
            }
            SdRow("Send a test notification", icon = ClIcons.Play, control = {
                ClButton("Test", { chat.cipherline.nativeapp.core.Push.postTest(context) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = enabled.value && allowed)
            })
        }

        SdCard("In-app sounds") {
            val appOn = boolPref("notif.app_sounds_enabled", true)
            val appVol = numPref("notif.app_sounds_volume", 100f)
            val ringback = boolPref("notif.ringback_enabled", true)
            SdRow("Outgoing ring", first = true, enabled = sounds.value, control = { Toggle(ringback, enabled = sounds.value) })
            SdRow("App sounds", info = "Joining and leaving a call, mute and deafen, camera and screen sharing, friend requests, invites and pins.", enabled = sounds.value, control = { Toggle(appOn, enabled = sounds.value) })
            if (appOn.value && sounds.value) {
                Row(Modifier.fillMaxWidth().padding(bottom = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(Modifier.weight(1f)) { ClSlider(appVol.value, appVol::set, 0f, 100f, 5f, resetValue = 100f, label = "App sounds volume") }
                    ClText("${appVol.value.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(40.dp))
                    ClButton("Test", {
                        chat.cipherline.nativeapp.calls.CallSounds.init(context)
                        chat.cipherline.nativeapp.calls.MainSafeSettings.set("notif.app_sounds_enabled", appOn.value.toString())
                        chat.cipherline.nativeapp.calls.MainSafeSettings.set("notif.app_sounds_volume", appVol.value.toString())
                        chat.cipherline.nativeapp.calls.CallSounds.play(chat.cipherline.nativeapp.calls.CallSounds.Cue.Join)
                    }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Play)
                }
            }
        }

        SdCard("Incoming calls") {
            ClText("Ringtone volume", Cl.Roles.bodyStrong)
            if (!sounds.value) ClText("Turn on Notification sounds to hear incoming calls.", Cl.Roles.caption, ClTone.Warm, modifier = Modifier.padding(top = 2.dp))
            Box(Modifier.padding(top = 6.dp))
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(Modifier.weight(1f)) { ClSlider(ring.value, ring::set, 0f, 100f, 5f, resetValue = 70f, enabled = sounds.value, label = "Incoming call ringtone volume") }
                ClText("${ring.value.toInt()}%", Cl.Roles.monoSm, ClTone.Secondary, modifier = Modifier.width(40.dp))
                ClButton("Test", {
                    // The real incoming-call ring (call_sound.wav) at this slider's volume x master.
                    chat.cipherline.nativeapp.calls.CallSounds.testRing(context, ring.value, master.value)
                }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Play, enabled = sounds.value)
            }
        }

        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (confirmReset) {
                ClText("Reset all notification settings?", Cl.Roles.bodySm, ClTone.Secondary, modifier = Modifier.weight(1f))
                ClButton("Cancel", { confirmReset = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                ClButton("Reset", { NOTIF_KEYS.forEach { runCatching { Core.engine.setSetting(it, null) } }; confirmReset = false; gen++ }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
            } else {
                Box(Modifier.weight(1f))
                ClButton("Reset to defaults", { confirmReset = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Refresh)
            }
        }
    }
}

@Composable
private fun TimePicker(p: Pref<Float>) {
    val m = p.value.toInt()
    val h = m / 60
    val mm = m % 60
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        ClSelect(h, { p.set((it * 60 + mm).toFloat()) }, (0..23).map { SdOption(it, it.toString().padStart(2, '0')) }, "Hour", Modifier.width(84.dp))
        ClText(":", Cl.Roles.bodyStrong, ClTone.Tertiary)
        ClSelect(mm - mm % 5, { p.set((h * 60 + it).toFloat()) }, (0..11).map { SdOption(it * 5, (it * 5).toString().padStart(2, '0')) }, "Minute", Modifier.width(84.dp))
    }
}

