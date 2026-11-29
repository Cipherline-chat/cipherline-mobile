import Foundation

/// The app icon badge: ONE rule, no UIKit, so it is unit-tested (`BadgePlanTests`).
///
/// What counts is decided by the core (`app_badge_count` = desktop's `trayBadgeCount`: loud unread + mentions-only chats' mentions,
/// muted chats only with "Count muted chats", "Show unread badge" off = 0, DMs/groups + every text channel of the servers you are in).
/// This file decides what the ICON shows given that number and the session state, and WHEN it may skip a write.
enum BadgePlan {
    /// The number for the icon. Signed out (or no session at all) is always 0, whatever the core still remembers; the system takes
    /// an Int, so the core's u32 is clamped rather than trapped.
    static func number(signedIn: Bool, coreCount: UInt32) -> Int {
        signedIn ? Int(min(coreCount, 999_999)) : 0
    }

    /// Whether the number must be handed to the system. A repeat of the last value we wrote is skipped (cheap, events come in bursts)
    /// EXCEPT when `force` is set: the app coming to the foreground, a wake pass and sign-out always write, because a remote or
    /// delivered notification may have moved the system's badge behind our back since we last wrote.
    static func shouldWrite(last: Int?, next: Int, force: Bool) -> Bool {
        force || last != next
    }

    /// Delivered banners whose conversation is no longer unread (read here, or on another device) go away. Banners that are
    /// not about a conversation (friend requests, sign-in alerts, calls) carry no `conversationId` and are never swept.
    static func staleBannerIds(delivered: [(id: String, conversationId: String?)], stillUnread: (String) -> Bool) -> [String] {
        delivered.compactMap { d in
            guard let c = d.conversationId else { return nil }
            return stillUnread(c) ? nil : d.id
        }
    }

    /// ios-verify-fixes #8 (verifier: the icon showed 1 for 2 DMs that arrived while the app was in the background with that DM open):
    /// the open chat may mark what arrives as read ONLY while the user can see it: the app is active (UIKit's `applicationState`,
    /// which is already `.inactive` during the trip to the background and while a system alert / Notification Centre covers it)
    /// AND the scene says so AND the feed is following the latest message. A backgrounded open chat counts like any other.
    static func readsOnArrival(appActive: Bool, sceneActive: Bool, followingLatest: Bool) -> Bool {
        appActive && sceneActive && followingLatest
    }

    /// Opening a chat (or its view being rebuilt) reads it only in the foreground; in the background the read waits for the
    /// app to become active again (the thread's scene-phase handler).
    static func readsOnOpen(appActive: Bool) -> Bool { appActive }

    /// late-notif: banners held back while the phone was locked are posted when it unlocks, possibly an hour later. Only a chat that is
    /// STILL unread (not read here or on another device meanwhile) is posted; the rest are dropped (and any placeholder banner they left goes).
    static func heldAfterUnlock(held: [String], stillUnread: (String) -> Bool) -> (post: [String], drop: [String]) {
        var post: [String] = [], drop: [String] = []
        for id in held { if stillUnread(id) { post.append(id) } else { drop.append(id) } }
        return (post, drop)
    }

    /// ios-double-notif: the full notification posted on unlock REPLACES the content-free placeholder (same identifier). iOS presents a
    /// re-added request as a fresh banner, so a replacement of a placeholder that already alerted must be `.passive` (list only, no banner,
    /// no sound): the user is told once. A held entry that never posted anything ("Don't show") is the first alert and stays loud.
    static func heldReplacementIsQuiet(placeholderPosted: Bool) -> Bool { placeholderPosted }

    /// late-notif: what a background (`content-available`) push asks for. `read_sync` and unknown types never produce UI by themselves.
    enum BackgroundPush: Equatable {
        case wake, readSync, call, callEnd, security, ignored
        static func parse(_ t: String?, securityType: String) -> BackgroundPush {
            switch t {
            case "wake": return .wake
            case "read_sync": return .readSync
            case "call": return .call
            case "call_end": return .callEnd
            case securityType: return .security
            default: return .ignored
            }
        }
        /// Only these may result in a notification being posted by the app.
        var mayPostNotification: Bool { self == .wake || self == .call }
    }
}
