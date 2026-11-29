package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClInput
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone

// Desktop `components/settings/settingsSearchIndex.ts`: what makes the search find SETTINGS, not
// just pane names. Each pane lists the visible label of every setting this phone really has, plus
// the words people genuinely type. Curated by hand because a pane's rows only exist once it is
// open — there is nothing to search until you have already navigated there. Keep it in sync when a
// row is added. (desktop-only settings — tray, autostart, keybinds — are not listed here.)

internal class SearchEntry(val label: String, vararg val keywords: String)

internal val SETTINGS_INDEX: Map<Pane, List<SearchEntry>> = mapOf(
    Pane.Profile to listOf(
        SearchEntry("Username", "display name", "rename", "tag"), SearchEntry("About me", "bio", "status"), SearchEntry("Avatar", "profile picture", "photo", "pfp"),
        SearchEntry("Banner", "header image"), SearchEntry("Show my local time", "time zone", "timezone"),
        SearchEntry("Profile privacy", "who can see", "visibility"),
    ),
    Pane.ActivityStyle to listOf(
        SearchEntry("My Emojis", "custom emoji", "personal emoji", "stickers"), SearchEntry("Level", "achievements", "points"),
    ),
    Pane.Appearance to listOf(
        SearchEntry("Theme", "light mode", "dark mode", "light theme", "dark theme", "sync with system", "system theme", "follow system", "colour scheme", "color scheme", "appearance", "white", "bright", "night mode", "midnight", "black", "pure black", "oled", "amoled", "high contrast", "contrast", "accessibility"),
        SearchEntry("Custom themes", "create theme", "custom theme", "own colours", "own colors", "theme editor", "import theme", "share theme", "theme code", "accent colour", "accent color", "colours", "colors", "personalize", "personalise"),
        SearchEntry("Message styles", "card style", "my styles", "styled messages", "show plain"),
        SearchEntry("Compact embeds", "link previews", "embeds", "video embeds", "youtube", "medal", "clips", "small card", "player size", "compact", "expanded"),
    ),
    // Desktop settingsSearchIndex.ts → accessibility (labels + keywords; phone wording where the control differs).
    Pane.Accessibility to listOf(
        SearchEntry("Reduce motion", "animation", "animations", "motion", "reduced motion", "vestibular", "dizzy", "motion sickness", "stop moving", "remove animations", "accessibility", "a11y"),
        SearchEntry("Animated images", "gif", "gifs", "autoplay", "auto play", "animation", "animated emoji", "animated avatar", "banner", "flashing", "photosensitive", "seizure", "tap to play", "gif playback", "accessibility", "a11y"),
        SearchEntry("Celebrations and effects", "confetti", "effects", "celebration", "animation", "gift", "high five", "mascot", "pro welcome", "level up", "accessibility", "a11y"),
        SearchEntry("Home ambience", "motes", "ambient motion", "background motion", "animations", "bioluminescence", "bubbles", "particles"),
        SearchEntry("Marine snow", "seasonal", "snow", "effects", "decorations"),
        SearchEntry("Interface size", "zoom", "ui scale", "scale", "scaling", "bigger", "smaller", "larger", "magnify", "display size", "app size", "accessibility", "a11y", "low vision"),
        SearchEntry("Message text size", "font size", "text size", "chat size", "bigger text", "larger text", "small text", "readability", "message size", "accessibility", "a11y", "low vision"),
        SearchEntry("Message spacing", "density", "cozy", "compact", "tight", "chat density", "avatars", "smaller avatars", "more messages", "accessibility", "a11y"),
        SearchEntry("Space between message groups", "gap", "group spacing", "padding", "message gap", "density", "accessibility", "a11y"),
        SearchEntry("Font", "typeface", "dyslexia", "dyslexic", "opendyslexic", "lexend", "atkinson", "hyperlegible", "readable font", "nunito", "reading", "accessibility", "a11y"),
        SearchEntry("Line spacing", "line height", "leading", "relaxed", "spacing", "reading", "dyslexia", "accessibility", "a11y"),
        SearchEntry("Letter spacing", "tracking", "wide", "character spacing", "word spacing", "reading", "dyslexia", "accessibility", "a11y"),
        SearchEntry("Time format", "12-hour", "24-hour", "12 hour", "24 hour", "clock", "am pm", "military time", "timestamps", "time", "accessibility", "a11y"),
        SearchEntry("Always show focus outline", "focus ring", "focus", "outline", "keyboard", "switch access", "highlight", "accessibility", "a11y", "low vision"),
        SearchEntry("Underline links", "links", "underline", "hyperlinks", "colour blind", "color blind", "accessibility", "a11y"),
        SearchEntry("Pop-up duration", "toast", "notifications", "notification duration", "pop-ups", "popups", "banner", "stay", "until i close", "timeout", "accessibility", "a11y"),
    ),
    Pane.Devices to listOf(
        SearchEntry("Two-factor authentication", "2fa", "totp", "authenticator", "security"), SearchEntry("Change password", "security", "credentials"),
        SearchEntry("Your devices", "sessions", "linked devices", "this device"), SearchEntry("Revoke device", "sign out other devices", "remove device"),
    ),
    Pane.Voice to listOf(
        SearchEntry("Microphone", "input device", "mic"), SearchEntry("Speaker", "output device", "headphones"), SearchEntry("Noise suppression", "noise", "rnnoise", "krisp"),
        SearchEntry("Echo cancellation", "echo"), SearchEntry("Automatic gain", "agc", "volume", "level"), SearchEntry("Push to talk", "ptt"),
        SearchEntry("Camera quality", "video", "resolution"), SearchEntry("Incoming video", "video mode"),
    ),
    Pane.Notifications to listOf(
        SearchEntry("Notifications", "alerts", "master switch", "turn off", "mute everything"), SearchEntry("Notification sounds", "sound", "audio", "volume", "ringtone"),
        SearchEntry("Message preview", "hide previews", "sender only", "privacy", "lock screen"), SearchEntry("On the lock screen", "lock screen", "locked", "previews"),
        SearchEntry("Idle timeout", "away", "idle", "auto away"), SearchEntry("Show profile pictures", "notification avatar", "icon"),
        SearchEntry("Quick reply from notification", "inline reply", "reply"), SearchEntry("Silent when the chat is open"), SearchEntry("Silent while the app is open", "foreground"),
        SearchEntry("Show unread badge", "badge", "dot", "count", "icon badge"), SearchEntry("Count mentions only", "badge"), SearchEntry("Count muted chats", "badge", "muted"),
        SearchEntry("Pause all notifications", "do not disturb", "dnd", "quiet", "silence"), SearchEntry("Quiet hours schedule", "dnd schedule", "night", "sleep"),
        SearchEntry("In a voice or video call", "dnd", "call", "auto-pause"), SearchEntry("Status is Idle / Away", "dnd", "away"), SearchEntry("Let @mentions through", "dnd", "mention", "exception"),
        SearchEntry("Mention keywords", "keyword", "words", "highlight", "ping"), SearchEntry("Notification channels", "android", "sound per type", "vibration", "importance"),
        SearchEntry("Send a test notification", "test"), SearchEntry("Ringtone volume", "ring", "call volume"), SearchEntry("Reset to defaults", "reset notifications"),
        SearchEntry("Getting-started tips", "tips", "nudges"),
    ),
    Pane.Privacy to listOf(
        SearchEntry("Send read receipts", "seen", "read"), SearchEntry("Show typing indicators", "typing"), SearchEntry("Allow friend requests", "friends"),
        SearchEntry("Show when you’re on mobile", "mobile presence"), SearchEntry("Load linked images", "image auto load", "hosts", "embeds"), SearchEntry("Show embeds", "embeds", "link previews", "images from links", "ip address", "links only"), SearchEntry("GIF search", "klipy", "gifs"), SearchEntry("Warn before opening links", "leaving cipherline", "link warning", "external links", "phishing"), SearchEntry("Trusted websites", "trusted domains", "always trust", "links"),
        SearchEntry("Hide from screenshots & recordings", "screenshot", "screen capture", "secure"), SearchEntry("Screen Lock", "pin", "app lock", "biometric", "fingerprint", "face"),
        SearchEntry("Blocked users", "block", "unblock"),
    ),
    Pane.Storage to listOf(
        SearchEntry("Default retention", "keep messages", "delete old messages", "auto delete", "attachments"), SearchEntry("Space used on this device", "storage", "disk", "clear history", "how much space"),
        SearchEntry("Conversation storage", "per chat", "clear history", "purge", "delete messages"), SearchEntry("Clear All Local Messages", "wipe", "delete everything"),
        SearchEntry("Orphaned chats", "deleted chats", "unknown chat"), SearchEntry("Backups", "backup", "restore", "export"),
    ),
    Pane.Billing to listOf(
        SearchEntry("Your plan", "subscription", "trial", "pro", "founder"), SearchEntry("Payment method", "card", "invoices", "cancel", "billing"),
    ),
    Pane.Advanced to listOf(
        SearchEntry("Report a problem", "bug", "help", "feedback", "support", "crash", "diagnostics"), SearchEntry("Automatically send crash reports", "crash reports", "auto send"),
        SearchEntry("Troubleshooting logs", "logs", "delivery diagnostics", "performance log", "freeze"), SearchEntry("App version", "build", "about"),
        SearchEntry("Source commit", "git", "sha"), SearchEntry("What’s new", "changelog", "release notes"), SearchEntry("Open-source licences", "licenses", "third party", "legal"),
        SearchEntry("Privacy Policy", "legal"), SearchEntry("Terms of Service", "legal", "terms"),
    ),
    Pane.Danger to listOf(
        SearchEntry("Sign out", "log out", "logout"), SearchEntry("Delete account", "close account", "erase", "gdpr"),
    ),
)

/** Matches, in pane order: a pane whose own title hits, or any of its setting labels / keywords. */
internal fun searchSettings(query: String): List<Pair<Pane, String?>> {
    val q = query.trim().lowercase()
    if (q.isEmpty()) return emptyList()
    val words = q.split(Regex("\\s+"))
    fun hit(text: String) = words.all { text.lowercase().contains(it) }
    val out = ArrayList<Pair<Pane, String?>>()
    for (p in Pane.entries) {
        if (hit(p.title)) out += p to null
        for (e in SETTINGS_INDEX[p].orEmpty()) if (hit(e.label) || hit(e.label + " " + e.keywords.joinToString(" "))) out += p to e.label
    }
    return out
}

@Composable
internal fun SettingsSearchBox(query: String, onChange: (String) -> Unit) {
    ClInput(query, onChange, placeholder = "Search settings", modifier = Modifier.padding(vertical = 6.dp))   // member-card #3: same insets as the status row and the zone cards
}

@Composable
internal fun SettingsSearchResults(query: String, onOpen: (Pane) -> Unit) {
    val hits = searchSettings(query)
    // Egg (desktop settingsSearchNote): a few queries earn a note in the field-message slot; the playful ones also count as finds.
    val note = androidx.compose.runtime.remember(query.trim().lowercase()) { uniffi.cl_ffi.eggSettingsSearch(query) }
    val noteLine = androidx.compose.runtime.remember(note) { note?.pool?.randomOrNull() }
    androidx.compose.runtime.LaunchedEffect(note) { note?.egg?.let { Eggs.found(it) } }
    noteLine?.let { ClText(it, Cl.Roles.bodySm, ClTone.Accent, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) }
    if (hits.isEmpty()) {
        ClText("Nothing matches “${query.trim()}”.", Cl.Roles.bodySm, ClTone.Tertiary, modifier = Modifier.padding(16.dp))
        return
    }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        hits.forEach { (pane, label) ->
            Row(Modifier.fillMaxWidth().clickable { onOpen(pane) }.padding(horizontal = 12.dp, vertical = 11.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                ClIcon(pane.icon, 18.dp, Cl.Colors.lume)
                Column(Modifier.weight(1f)) {
                    ClText(label ?: pane.title, Cl.Roles.rowTitle)
                    ClText(if (label == null) pane.zone.label else "in ${pane.title}", Cl.Roles.rowSub, ClTone.Tertiary, maxLines = 1)
                }
                ClIcon(ClIcons.ChevronRight, 16.dp, Cl.Colors.faint)
            }
        }
    }
}
