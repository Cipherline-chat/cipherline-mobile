import SwiftUI
import UIKit

// smooth-ios (owner 2026-11-26: "make sure that the animations for opening channels is smooth … swiping back from anywhere is smooth. mainly
// swiping out of channels"): the root pages' open state, each observed ONLY by its own small push host.
//
// AppRoot used to hold the open channel and Settings in `@State`, and observed the profile / safety / server-page / root-page / theme-link
// navigators directly. Every open AND every close of one of those pages (a swipe-back commits `item = nil` in its release frame) re-evaluated
// the whole root body: `HomeView(...)` is rebuilt with fresh closures, so the four Home pages and their list filters ran again inside the tap's
// frame and inside the first frame of the swipe-back settle (ios-swipe-hitch's release burst). perf-f moved the chat (`ThreadNav`) out for
// the same reason; this does the same for every other root page. The chain order of the presenters (their z-order) is unchanged.

/// The open server channel (was AppRoot `@State openChannel` + `channelTrail`).
@MainActor
final class ChannelOpen: ObservableObject {
    static let shared = ChannelOpen()

    @Published var open: (ServerFfi, ChannelFfi)? {
        didSet {
            // Was AppRoot `.onChange(of: openChannel == nil)`: a closed channel ends the trail.
            if open == nil { trail.removeAll() }
            // Was AppRoot `.onChange(of: openChannel?.1.channelId)`: own-device sync, desktop's surface trigger (core keeps the 30 s gap).
            if let id = open?.1.channelId, id != oldValue?.1.channelId { Task.detached { Core.shared.engine.ownSyncSurface(surface: "saves") } }
        }
    }
    /// ux-polish: a `#channel` link tapped inside a channel pushes the channel you were reading; Back returns to it.
    var trail: [(ServerFfi, ChannelFfi)] = []
    func back() { open = trail.popLast() }

    /// The channel's thread, built from the channel row itself. Exactly what `engine.channelThread` returns for a channel in the layout
    /// (cl-ffi `channel_thread`: id = channel id, kind "channel", title = name, unread, the rest empty), without the synchronous layout read
    /// on the main thread inside the push frame. The row comes from the layout the list (or the banner lookup) just read.
    nonisolated static func thread(_ c: ChannelFfi) -> ConversationFfi {
        ConversationFfi(id: c.channelId, kind: "channel", title: c.name, otherUserId: nil, lastOrderAt: nil, unread: c.unread, preview: nil,
                        activityAt: "", isSelf: false, mentionCount: 0, unverified: false, lastStatus: nil, displayName: "", notifMode: "all")
    }
}

/// Settings (was AppRoot `@State settings`).
@MainActor
final class SettingsOpen: ObservableObject {
    static let shared = SettingsOpen()
    @Published var shown = DevHooks.env["CL_DEV_SETTINGS"] != nil
}

struct SettingsPushHost: ViewModifier {
    @ObservedObject private var nav = SettingsOpen.shared
    func body(content: Content) -> some View {
        content.clPush(isPresented: $nav.shown) { SettingsView { SettingsOpen.shared.shown = false } }
    }
}

private struct ChannelBox { let server: ServerFfi; let channel: ChannelFfi }

struct ChannelPushHost: ViewModifier {
    @ObservedObject private var nav = ChannelOpen.shared
    func body(content: Content) -> some View {
        content.clPush(item: Binding(get: { nav.open.map { ChannelBox(server: $0.0, channel: $0.1) } },
                                     set: { v in if let v { ChannelOpen.shared.open = (v.server, v.channel) } else { ChannelOpen.shared.back() } })) { box in
            // desktop-gaps: an age-restricted channel this account has not confirmed shows the 18+ gate instead (nothing fetched).
            ChannelPage(channel: box.channel, onBack: { ChannelOpen.shared.back() }) {
                ThreadView(conversation: ChannelOpen.thread(box.channel), serverId: box.server.serverId, serverName: box.server.name) { ChannelOpen.shared.back() }
                    .environment(\.emojiServerId, box.server.serverId)
            }
            .id(box.channel.channelId)
        }
    }
}

struct ServerPagesPushHost: ViewModifier {
    @ObservedObject private var serverPages = ServerPageNav.shared
    func body(content: Content) -> some View {
        content
            .clPush(item: $serverPages.settings) { s in ServerSettingsScreen(server: s) { ServerPageNav.shared.settings = nil }.id(s.serverId).environment(\.currentServerId, s.serverId) }
            .clPush(item: $serverPages.members) { p in ServerMembersScreen(serverId: p.id, serverName: p.name) { ServerPageNav.shared.members = nil }.environment(\.currentServerId, p.id) }
    }
}

/// The safety-number page (SafetyNav.open from the thread shield / banner, chat info, a profile).
struct SafetyPushHost: ViewModifier {
    @ObservedObject private var safetyNav = SafetyNav.shared
    func body(content: Content) -> some View {
        content.clPush(item: $safetyNav.target) { t in SafetyNumberView(userId: t.id, name: t.name) { SafetyNav.shared.target = nil }.id(t.id) }
    }
}

/// Anyone's profile, over whatever is on screen (ProfileNav.open from a row, mention, sheet…).
struct ProfilePushHost: ViewModifier {
    private struct ProfileBox: Identifiable { let id: String }
    @ObservedObject private var profileNav = ProfileNav.shared
    func body(content: Content) -> some View {
        content.clPush(item: Binding(get: { profileNav.userId.map(ProfileBox.init) }, set: { ProfileNav.shared.userId = $0?.id })) { box in
            ProfileView(userId: box.id, onClose: { ProfileNav.shared.userId = nil }, onEditOwn: {
                ProfileNav.shared.userId = nil; ThreadNav.shared.open = nil; ChannelOpen.shared.open = nil; SettingsOpen.shared.shown = true
            })
            .id(box.id)
            .environment(\.avatars, Avatars.shared)
        }
    }
}

/// Pages opened from cards / small anchors (time zone, transfer scan, achievements): topmost, swipe-back.
struct RootPagesPushHost: ViewModifier {
    @ObservedObject private var rootPages = RootPageNav.shared
    func body(content: Content) -> some View {
        content.clPush(item: $rootPages.page) { p in p.view.id(p.id) }
    }
}

/// App themes: a theme link (universal link, cipherline://theme, tapped in a message) — preview before saving.
struct ThemeLinkPushHost: ViewModifier {
    @ObservedObject private var themeLinks = ThemeLinks.shared
    func body(content: Content) -> some View {
        content.clPush(item: $themeLinks.pending) { l in ThemeImportPage(initial: l.code, fromLink: true) { ThemeLinks.shared.pending = nil }.id(l.id) }
    }
}
