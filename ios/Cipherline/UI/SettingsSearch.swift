import SwiftUI

// Desktop `components/settings/settingsSearchIndex.ts` (twin of Android ui/SettingsSearch.kt): what
// makes the search find SETTINGS, not just pane names. Each pane lists the visible label of every
// setting this phone really has, plus the words people genuinely type. Curated by hand because a
// pane's rows only exist once it is open. Keep it in sync when a row is added. (Android's
// "Notification channels" is left out: iOS has none.)

struct SettingsSearchEntry { let label: String; let keywords: [String] }
private func e(_ l: String, _ k: String...) -> SettingsSearchEntry { SettingsSearchEntry(label: l, keywords: k) }

let settingsIndex: [SettingsPane: [SettingsSearchEntry]] = [
    .profile: [
        e("Username", "display name", "rename", "tag"), e("About me", "bio", "status"), e("Avatar", "profile picture", "photo", "pfp"),
        e("Banner", "header image"), e("Show my local time", "time zone", "timezone"), e("Status", "away", "online", "do not disturb", "custom status"),
        e("Profile privacy", "who can see", "visibility"),
    ],
    .activityStyle: [e("My Emojis", "custom emoji", "personal emoji", "stickers"), e("Level", "achievements", "points")],
    .appearance: [e("Message styles", "card", "style"), e("Compact embeds", "link previews", "embeds", "video embeds", "youtube", "medal", "clips", "small card", "player size", "compact", "expanded"),
        e("Theme", "light mode", "dark mode", "light theme", "dark theme", "sync with system", "system theme", "follow system", "colour scheme", "color scheme", "appearance", "white", "bright", "night mode", "midnight", "black", "pure black", "oled", "amoled", "high contrast", "contrast", "accessibility"),
        e("Custom themes", "create theme", "custom theme", "own colours", "own colors", "theme editor", "import theme", "share theme", "theme code", "accent colour", "accent color", "colours", "colors", "personalize", "personalise")],
    // Desktop settingsSearchIndex.ts (Accessibility pane).
    .accessibility: [
        e("Interface size", "zoom", "scale", "bigger", "smaller", "ui size"), e("Message text size", "font size", "text size", "larger text", "readability"),
        e("Message spacing", "compact", "cozy", "density"), e("Space between message groups", "gap", "spacing"),
        e("Line spacing", "line height", "leading", "relaxed"), e("Letter spacing", "tracking", "wide"),
        e("Font", "dyslexia", "opendyslexic", "atkinson", "hyperlegible", "lexend", "typeface"), e("Time format", "24-hour", "12-hour", "clock"),
        e("Always show focus outline", "keyboard", "focus ring", "switch control"), e("Underline links", "links", "colour blind", "color blind"),
        e("Pop-up duration", "toast", "notifications that stay", "timing"),
        e("Reduce motion", "animations", "motion", "vestibular"), e("Animated images", "gif", "autoplay", "animated emoji", "animated avatars"),
        e("Celebrations and effects", "confetti", "effects", "level up"), e("Home ambience", "background motion", "ambience", "motes"),
        e("Marine snow", "seasonal", "snow"),
    ],
    .devices: [
        e("Two-factor authentication", "2fa", "totp", "authenticator", "security"), e("Change password", "security", "credentials"),
        e("Your devices", "sessions", "linked devices", "this device"), e("Revoke device", "sign out other devices", "remove device"),
    ],
    .voice: [
        e("Microphone", "input device", "mic"), e("Speaker", "output device", "headphones"), e("Noise suppression", "noise", "rnnoise", "krisp"),
        e("Echo cancellation", "echo"), e("Automatic gain", "agc", "volume", "level"), e("Push to talk", "ptt"),
        e("Camera quality", "video", "resolution"), e("Incoming video", "video mode"),
    ],
    .notifications: [
        e("Notifications", "alerts", "master switch", "turn off", "mute everything"), e("Notification sounds", "sound", "audio", "volume", "ringtone"),
        e("Message preview", "hide previews", "sender only", "privacy", "lock screen"), e("On the lock screen", "lock screen", "locked", "previews"),
        e("Idle timeout", "away", "idle", "auto away"), e("Show profile pictures", "notification avatar", "icon"),
        e("Quick reply from notification", "inline reply", "reply"), e("Silent when the chat is open"), e("Silent while the app is open", "foreground"),
        e("Show unread badge", "badge", "dot", "count", "icon badge"), e("Count mentions only", "badge"), e("Count muted chats", "badge", "muted"),
        e("Pause all notifications", "do not disturb", "dnd", "quiet", "silence"), e("Quiet hours schedule", "dnd schedule", "night", "sleep"),
        e("In a voice or video call", "dnd", "call", "auto-pause"), e("Status is Idle / Away", "dnd", "away"), e("Let @mentions through", "dnd", "mention", "exception"),
        e("Mention keywords", "keyword", "words", "highlight", "ping"),
        e("Send a test notification", "test"), e("Ringtone volume", "ring", "call volume"), e("Reset to defaults", "reset notifications"),
        e("Getting-started tips", "tips", "nudges"),
    ],
    .privacy: [
        e("Send read receipts", "seen", "read"), e("Show typing indicators", "typing"), e("Allow friend requests", "friends"),
        e("Show when you’re on mobile", "mobile presence"), e("Load linked images", "image auto load", "hosts", "embeds"), e("Show embeds", "embeds", "link previews", "images from links", "ip address", "links only"), e("GIF search", "klipy", "gifs"), e("Warn before opening links", "leaving cipherline", "link warning", "external links", "phishing"), e("Trusted websites", "trusted domains", "always trust", "links"),
        e("Hide from screenshots & recordings", "screenshot", "screen capture", "secure"), e("Screen Lock", "pin", "app lock", "biometric", "face id", "touch id", "face"),
        e("Blocked users", "block", "unblock"),
    ],
    .storage: [
        e("Default retention", "keep messages", "delete old messages", "auto delete", "attachments"), e("Space used on this device", "storage", "disk", "clear history", "how much space"),
        e("Conversation storage", "per chat", "clear history", "purge", "delete messages"), e("Clear All Local Messages", "wipe", "delete everything"),
        e("Orphaned chats", "deleted chats", "unknown chat"), e("Backups", "backup", "restore", "export"),
    ],
    .billing: [e("Your plan", "subscription", "trial", "pro", "founder"), e("Payment method", "card", "invoices", "cancel", "billing")],
    .advanced: [
        e("Report a problem", "bug", "help", "feedback", "support", "crash", "diagnostics"), e("Automatically send crash reports", "crash reports", "auto send"),
        e("Troubleshooting logs", "logs", "delivery diagnostics", "performance log", "freeze"), e("App version", "build", "about"),
        e("Source commit", "git", "sha"), e("What’s new", "changelog", "release notes"), e("Open-source licences", "licenses", "third party", "legal"),
        e("Privacy Policy", "legal"), e("Terms of Service", "legal", "terms"),
    ],
    .danger: [e("Sign out", "log out", "logout"), e("Delete account", "close account", "erase", "gdpr")],
]

/// Matches, in pane order: a pane whose own title hits, or any of its setting labels / keywords.
func searchSettings(_ query: String) -> [(SettingsPane, String?)] {
    let q = query.trimmingCharacters(in: .whitespaces).lowercased()
    if q.isEmpty { return [] }
    let words = q.split(whereSeparator: \.isWhitespace).map(String.init)
    func hit(_ t: String) -> Bool { let l = t.lowercased(); return words.allSatisfy { l.contains($0) } }
    var out: [(SettingsPane, String?)] = []
    for p in SettingsPane.allCases {
        if hit(p.meta.0) { out.append((p, nil)) }
        for x in settingsIndex[p] ?? [] where hit(x.label) || hit(x.label + " " + x.keywords.joined(separator: " ")) { out.append((p, x.label)) }
    }
    return out
}

struct SettingsSearchResults: View {
    let query: String
    let onOpen: (SettingsPane) -> Void
    @State private var noteLine: String?
    var body: some View {
        let hits = searchSettings(query)
        // Egg (desktop settingsSearchNote): a few queries earn a note in the field-message slot; the playful ones also count as finds.
        VStack(spacing: 0) {
            if let l = noteLine { ClText(l, Cl.Roles.bodySm, tone: .accent).padding(.horizontal, 16).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading) }
            results(hits)
        }
        .onChange(of: query.trimmingCharacters(in: .whitespaces).lowercased()) { _ in
            let n = eggSettingsSearch(query: query)
            noteLine = n?.pool.randomElement()
            if let e = n?.egg { Eggs.found(e) }
        }
    }
    @ViewBuilder private func results(_ hits: [(SettingsPane, String?)]) -> some View {
        if hits.isEmpty {
            ClText("Nothing matches “\(query.trimmingCharacters(in: .whitespaces))”.", Cl.Roles.bodySm, tone: .tertiary).padding(16)
        } else {
            VStack(spacing: 2) {
                ForEach(Array(hits.enumerated()), id: \.offset) { _, h in
                    Button { onOpen(h.0) } label: {
                        HStack(spacing: 12) {
                            ClIconView(icon: h.0.meta.1, size: 18, color: Cl.Colors.lume)
                            VStack(alignment: .leading, spacing: 0) {
                                ClText(h.1 ?? h.0.meta.0, Cl.Roles.rowTitle)
                                ClText(h.1 == nil ? h.0.zone.label : "in \(h.0.meta.0)", Cl.Roles.rowSub, tone: .tertiary, lines: 1)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            ClIconView(icon: .chevronRight, size: 16, color: Cl.Colors.faint)
                        }
                        .padding(.horizontal, 12).padding(.vertical, 11).frame(minHeight: 48).contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(h.1.map { "\($0), in \(h.0.meta.0)" } ?? h.0.meta.0)
                }
            }
        }
    }
}
