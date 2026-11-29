import SwiftUI

/// Owner rule (2026-11-19): a server icon animates ONLY for the server the person is in. Everywhere else (the other
/// servers' rail tiles, invite cards, profile "mutual servers", pickers, dialogs) it is the still first frame.
/// Reduce Motion and "Automatically play GIFs" still win inside the current server. Backgrounding / page covered /
/// off-screen are handled by `ClAnimatedPicture` itself. Twin: Android `shouldAnimateServerIcon`.
func shouldAnimateServerIcon(isCurrentServer: Bool, reducedMotion: Bool, autoplayGifs: Bool = true) -> Bool {
    isCurrentServer && !reducedMotion && autoplayGifs
}

private struct CurrentServerIdKey: EnvironmentKey { static let defaultValue: String? = nil }

extension EnvironmentValues {
    /// The server whose page is on screen (set by `ServersView` and the server's pushed settings / members pages); nil = none, so every icon is still.
    var currentServerId: String? {
        get { self[CurrentServerIdKey.self] }
        set { self[CurrentServerIdKey.self] = newValue }
    }
}

/// avatar-still (owner policy 2026-11-07, re-reported 2026-11-25 on cde3d7e7): a profile picture is a STILL first frame everywhere BY DEFAULT.
/// Only profile views opt in (`DecoratedAvatar(animate: true)` = profile page / DM profile card; `.environment(\.avatarAnimates, true)`).
/// New call sites are safe without knowing the rule. Twin: Android `avatarAnimatesByDefault()`.
func avatarAnimatesByDefault() -> Bool { false }
