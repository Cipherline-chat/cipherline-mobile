import Combine
import Intents
import SwiftUI
import UIKit
import UserNotifications

/// Notifications — the iOS twin of Android `core/Push.kt`. The server only ever sends content-free
/// wake-ups through APNs (`{t: wake|call|call_end|approval}`): the app wakes, pulls and decrypts
/// like it does in the foreground, then posts its own notification from the decrypted messages.
/// Apple never sees a name, a picture or a word of a message.
///
/// Rules are desktop's (`useNotificationDispatch`, `resolveNotification`, `computeDnd`): master
/// switch, message preview (full / sender only / hidden), sounds, do-not-disturb (manual and
/// scheduled; keywords break through when allowed), and no banner for the open conversation or,
/// by default, while the app is open. With a full preview each notification is a communication
/// notification: the sender's profile picture leads it, like Messages.
@MainActor
final class Push: NSObject, ObservableObject {
    static let shared = Push()

    /// The app is on screen (scene phase).
    var foreground = false
    /// The conversation on screen, if any (ThreadView).
    var activeConversation: String?
    /// A notification was tapped: the app opens this conversation.
    @Published var openRequest: String?
    /// A tapped banner's target message (conversation or channel id, local message id): the open thread scrolls to it.
    @Published var jumpRequest: (String, String)?

    /// `openRequest` value of a friend-request / friend-accepted banner: land on the Friends page.
    static let openFriends = "open:friends"
    static let messageCategory = "message"
    static let replyAction = "reply"
    static let readAction = "read"
    static let muteAction = "mute"

    private nonisolated static func setting(_ key: String) -> String? { Core.shared.engine.setting(key: key) }
    private nonisolated static func on(_ key: String, _ def: Bool) -> Bool { setting(key).map { $0 == "true" } ?? def }

    // MARK: registration

    func configure() {
        UNUserNotificationCenter.current().delegate = self
        refreshCategories()
        // ios-nse: the extension's lock probe (it has no UIApplication to ask), and its "I wrote to the database" ping.
        SharedStore.writeLockProbe()
        NseBridge.start()
        // Messages held back while the phone was locked (Hide content / Don't show, M-3) are posted in full once it unlocks.
        NotificationCenter.default.addObserver(forName: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil, queue: .main) { [weak self] _ in
            Task { await self?.postHeldAfterUnlock() }
        }
    }

    /// The categories (their actions). With the in-app Screen Lock on, Reply / Mark as read / Mute need the phone unlocked first
    /// (`.authenticationRequired`, M-3). Called again whenever the lock settings change (`ScreenLock.save`).
    func refreshCategories() {
        let auth: UNNotificationActionOptions = ScreenLock.shared.settings.enabled ? [.authenticationRequired] : []
        let reply = UNTextInputNotificationAction(identifier: Self.replyAction, title: "Reply", options: auth, textInputButtonTitle: "Send", textInputPlaceholder: "Reply…")
        let read = UNNotificationAction(identifier: Self.readAction, title: "Mark as read", options: auth)
        // Reply, Mark as read, Mute (a chat or channel's own level, as in the app; no durations, like desktop).
        let mute = UNNotificationAction(identifier: Self.muteAction, title: "Mute", options: auth)
        // `hiddenPreviewsBodyPlaceholder`: when the phone's own "Show Previews" setting hides content, the body reads "New message".
        let withReply = UNNotificationCategory(identifier: Self.messageCategory, actions: [reply, read, mute], intentIdentifiers: ["INSendMessageIntent"], hiddenPreviewsBodyPlaceholder: "New message", options: [])
        let noReply = UNNotificationCategory(identifier: Self.messageCategory + ".noreply", actions: [read, mute], intentIdentifiers: ["INSendMessageIntent"], hiddenPreviewsBodyPlaceholder: "New message", options: [])
        UNUserNotificationCenter.current().setNotificationCategories([withReply, noReply])
        #if DEBUG
        // DEV: read the REGISTERED categories back (ios-round-3 verification of M-3): `log show … | grep notifcat`.
        if !ApiEnv.isProd, ProcessInfo.processInfo.environment["CL_DEV_DUMP_CATEGORIES"] != nil {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                UNUserNotificationCenter.current().getNotificationCategories { cats in
                    for c in cats { for a in c.actions { NSLog("notifcat %@ action=%@ authRequired=%d", c.identifier, a.identifier, a.options.contains(.authenticationRequired) ? 1 : 0) } }
                }
            }
        }
        #endif
    }

    // MARK: lock-screen privacy (M-3)

    /// "On the lock screen": `show` | `hide` | `none` (Android `Push.lockScreenMode`): no stored value follows Screen Lock (B4, owner decision 2026-11-27):
    /// hide while it is on, show while it is off. An explicit choice is kept.
    nonisolated static func lockScreenMode() async -> String {
        // B4: with no stored choice the lock screen follows Screen Lock (hide while it is on; today's "show" while it is off). `ScreenLock.settings` is fail-closed.
        if let v = setting("notif.lock_screen") { return v }
        return NsePlan.lockMode(stored: nil, screenLockOn: await MainActor.run { ScreenLock.shared.settings.enabled })
    }
    /// iOS cannot ask the system to hide ONE notification's content on the lock screen, so the app does it: while the phone is locked
    /// (protected data unavailable) Hide content posts a content-free "New message" and Don't show posts nothing yet; both are posted in
    /// full when the phone unlocks (`postHeldAfterUnlock`, if the app is still running; otherwise the badge and Notification Center carry it).
    private var heldWhileLocked: [String: (NotificationFfi, Bool, Bool)] = [:]   // (item, sound, placeholderPosted)
    private func hold(_ n: NotificationFfi, sound: Bool, placeholderPosted: Bool) {
        // A second hold for the same chat before unlock keeps "a placeholder already alerted" if either one posted it.
        heldWhileLocked[n.conversationId] = (n, sound, placeholderPosted || (heldWhileLocked[n.conversationId]?.2 ?? false))
    }
    private func postHeldAfterUnlock() async {
        let held = heldWhileLocked; heldWhileLocked.removeAll()
        guard !held.isEmpty else { return }
        // late-notif: the phone may have been locked for an hour. What was held is a snapshot; read it again before it rings: a chat read on
        // another device (or here) meanwhile is dropped, and its placeholder banner (Hide content) goes too.
        _ = await withTimeout(seconds: 3) { await Core.shared.engine.refreshReadState() }
        let plan = BadgePlan.heldAfterUnlock(held: Array(held.keys)) { Core.shared.engine.stillUnread(id: $0) }
        if !plan.drop.isEmpty { UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: plan.drop) }
        for (_, v) in held {
            guard plan.post.contains(v.0.conversationId) else { continue }
            let content = await build(v.0, sound: false, bypassLockPrivacy: true)
            // The placeholder already alerted: replace it quietly (a re-added request is otherwise presented as a second banner).
            if #available(iOS 15.0, *), let m = content.mutableCopy() as? UNMutableNotificationContent, BadgePlan.heldReplacementIsQuiet(placeholderPosted: v.2) {
                m.interruptionLevel = .passive; m.sound = nil
                try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: v.0.conversationId, content: m, trigger: nil))
                continue
            }
            try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: v.0.conversationId, content: content, trigger: nil))
        }
    }

    /// Ask once after sign-in (desktop asks on first launch), then give the server this phone's
    /// APNs token, or take it away when notifications are off.
    func syncToken() {
        guard Core.shared.engine.isSignedIn() else { return }
        VoipPush.shared.syncToken()
        Task {
            let center = UNUserNotificationCenter.current()
            var status = await center.notificationSettings().authorizationStatus
            if status == .notDetermined, Self.on("notif.enabled", true) {
                // ios-verify-fixes #6: the system prompt is one first-run step (after the storage card and the history / backup
                // offers) and never shows over an app sheet; held, it is asked again when the step comes (AppRoot) or the sheet goes.
                let gate = FirstRunGate.shared
                gate.notifications(unasked: true)
                guard gate.mayAskNotifications() else {
                    if gate.step == .notifications { gate.retryLater { [weak self] in self?.syncToken() } }
                    return
                }
                _ = try? await center.requestAuthorization(options: [.alert, .sound, .badge])
                status = await center.notificationSettings().authorizationStatus
            }
            FirstRunGate.shared.notifications(unasked: status == .notDetermined && Self.on("notif.enabled", true))
            if Self.on("notif.enabled", true), status == .authorized || status == .provisional || status == .ephemeral {
                UIApplication.shared.registerForRemoteNotifications()
            } else {
                try? await Core.shared.engine.clearPushToken()
            }
        }
    }

    nonisolated func allowedBySystem() async -> Bool {
        let s = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
        return s == .authorized || s == .provisional || s == .ephemeral
    }

    func didRegister(token: Data) {
        let hex = token.map { String(format: "%02x", $0) }.joined()
        // ios-nse: ask for visible, extension-decrypted message alerts only when this build carries the extension AND the database is in
        // the shared container it can open. A server that does not know `apns_mode` yet gets the plain registration (silent wakes).
        let nse = NsePlan.registerAsNse(extensionBundled: NseBridge.extensionBundled, sharedStore: StorageGuard.sharedStoreInUse)
        // 0xdead10cc: the token callback can arrive with the app in the background: a database window.
        Task { await DbSuspension.window("apns-token") { _ = try? await Core.shared.engine.registerPushTokenMode(provider: "apns", token: hex, apnsMode: nse ? "nse" : nil) } }
    }

    /// Every delivered banner of a chat: the app's own (identifier = conversation id) and the extension's (the push's identifier, carrying
    /// the conversation id in `userInfo`).
    nonisolated static func removeBanners(_ conversationId: String) async {
        let center = UNUserNotificationCenter.current()
        center.removeDeliveredNotifications(withIdentifiers: [conversationId])
        let ids = await center.deliveredNotifications().filter { ($0.request.content.userInfo["conversation_id"] as? String) == conversationId }.map { $0.request.identifier }
        if !ids.isEmpty { center.removeDeliveredNotifications(withIdentifiers: ids) }
    }

    func signedOut() {
        let c = UNUserNotificationCenter.current()
        c.removeAllDeliveredNotifications()
        // The donated interactions carry the previous account's people and pictures: drop them with the banners.
        INInteraction.deleteAll { _ in }
        c.removePendingNotificationRequests(withIdentifiers: [])
        // The icon must not keep the old account's number (no session = 0).
        Task { await BadgeWriter.shared.zero() }
    }

    /// The user read a conversation (here or elsewhere): its banner goes away.
    func dismiss(_ conversationId: String) {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [conversationId])
        Task { await Self.removeBanners(conversationId) }
        // A "Missed call" for this chat is seen once the chat is open.
        Task {
            let center = UNUserNotificationCenter.current()
            let ids = MissedCallCopy.idsToRemove(delivered: await center.deliveredNotifications().map { (id: $0.request.identifier, openConversation: $0.request.content.userInfo[MissedCallCopy.openKey] as? String) }, opened: conversationId)
            if !ids.isEmpty { center.removeDeliveredNotifications(withIdentifiers: ids) }
        }
        // Debounced: the core clears the count in `markRead`, which runs a moment AFTER this (opening the thread); refreshing right
        // here read the count before it dropped. `ConversationsChanged` / `ServersChanged` also schedule it.
        scheduleBadge()
    }

    private var badgeTask: Task<Void, Never>?
    /// Recompute the icon badge soon (bursts of events cost one pass). Called on every unread change and on foreground.
    func scheduleBadge(force: Bool = false) {
        guard DbAccess.isOpen else { return }   // 0xdead10cc: foreground (and every wake window) recomputes it
        badgeTask?.cancel()
        badgeTask = Task {
            try? await Task.sleep(nanoseconds: 300_000_000)
            if Task.isCancelled { return }
            await BadgeWriter.shared.sync(force: force)
        }
    }

    // MARK: delivery

    /// `{t: wake}` or messages arriving over the socket: notify what is new.
    nonisolated func handleWake() async {
        guard Core.shared.engine.isSignedIn() else { return }
        // The core refreshes what the account's other devices read BEFORE it builds `items` (see `on_wake`).
        let items = await Core.shared.engine.handleWake()
        await post(items)
        // The wake refreshed the friends list (core `on_wake`): a new request / an accepted one found by it gets its banner.
        await postFriendNotices()
        // Calls nobody answered (the server held the ring back while a computer was in use, or this phone was not rung): "Missed call".
        await postMissedCalls()
        // Proximity sign-in (flag on): a recovery wake carries no content; the alert is read from GET /devices/pending, one notification per device.
        if Near.enabled { await RecoveryAlertNotices.post() }
        await recheckReadState()
        // Every wake pass ends by recomputing the badge, also when nothing was new: a message read on another device, a muted chat or
        // a deleted message lowers it. (`post` only did this with new items, so a quiet wake left the old number on the icon.)
        await refreshBadge()
    }

    /// late-notif: a `read_sync` push (something was read on another of this account's devices). Best effort on iPhone: iOS throttles
    /// background pushes and never delivers one to a force-quit app; the next wake, connect or foreground does the same sweep.
    /// Reports reads this phone could not, refreshes every read cursor, takes down the banners of chats no longer unread and fixes the
    /// badge. Posts NOTHING.
    nonisolated func handleReadSync() async {
        guard Core.shared.engine.isSignedIn() else { return }
        _ = await withTimeout(seconds: 20) { await Core.shared.engine.handleReadSync() }
        await recheckReadState()
        await refreshBadge()
    }

    /// If that refresh failed or timed out, the banners used the freshest state we had: look again and take down any
    /// that turn out to be read on another device (written blind, no Mac).
    nonisolated func recheckReadState() async {
        if !Core.shared.engine.readStateFresh() { _ = await withTimeout(seconds: 3) { await Core.shared.engine.refreshReadState() } }
        let center = UNUserNotificationCenter.current()
        let delivered = await center.deliveredNotifications()
        // ios-nse: judged by the conversation the banner carries (an extension-posted banner's identifier is the push's, not the chat's).
        let stale = delivered.compactMap { n -> String? in
            guard let c = n.request.content.userInfo["conversation_id"] as? String else { return nil }
            return Core.shared.engine.stillUnread(id: c) ? nil : n.request.identifier
        }
        if !stale.isEmpty { center.removeDeliveredNotifications(withIdentifiers: stale) }
        // The extension's quiet placeholders ("Nothing new to show") are gone once the app has run.
        let quiet = NsePlan.staleQuiet(delivered: delivered.map { ($0.request.identifier, ($0.request.content.userInfo[NsePlan.quietKey] as? Bool) == true) })
        if !quiet.isEmpty { center.removeDeliveredNotifications(withIdentifiers: quiet) }
    }

    func onForegroundMessages() {
        let items = Core.shared.engine.takeNotifications()
        Task { await post(items); await postFriendNotices() }
    }

    /// New incoming friend requests and acceptances of OUR requests (Android `postFriendRequests`). Same gates as a message
    /// (master switch, app open, Do Not Disturb via `notifAlert`); the preview setting decides whether the person is named.
    /// One banner per person per kind (the core announces each once); a tap opens Friends.
    nonisolated func postFriendNotices() async {
        let engine = Core.shared.engine
        guard engine.isSignedIn() else { return }
        // A request answered (here or on another device) no longer needs its banner.
        if let incoming = engine.friends()?.incoming.map({ $0.userId }) {
            let delivered = await UNUserNotificationCenter.current().deliveredNotifications().map { $0.request.identifier }
            let stale = FriendNoticeCopy.staleRequestKeys(delivered: delivered, incoming: Set(incoming))
            if !stale.isEmpty { UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: stale) }
        }
        let requests = engine.takeFriendNotices()
        let accepted = engine.takeFriendAcceptedNotices()
        if requests.isEmpty && accepted.isEmpty { return }
        let (fg, active, inCall) = await MainActor.run { () -> (Bool, String?, Bool) in
            let busy: Bool
            switch CallManager.shared.state { case .inCall, .securing: busy = true; default: busy = false }
            return (foreground, activeConversation, busy)
        }
        let ctx = alertContext(foreground: fg, active: active, inCall: inCall)
        let locked = await MainActor.run { !UIApplication.shared.isProtectedDataAvailable }
        let lockMode = await Self.lockScreenMode()
        let named = (Self.setting("notif.show_preview") ?? "full") != "hidden" && !(locked && lockMode != "show")
        let allowed = await allowedBySystem()
        let batches: [(FriendNoticeCopy.Kind, [FriendNoticeFfi])] = [(.request, requests), (.accepted, accepted)]
        for (kind, people) in batches {
            for n in people {
                let key = FriendNoticeCopy.key(kind, userId: n.userId)
                let d = Core.shared.engine.notifAlert(conversationId: key, isMention: false, ctx: ctx)
                let title = FriendNoticeCopy.title(kind), body = FriendNoticeCopy.body(kind, username: n.username, named: named)
                // App open: the in-app banner and sound, no system notification.
                if !d.show && d.inApp {
                    await MainActor.run { InAppBanner.shared.show(key: key, title: title, body: body, openId: Self.openFriends); if d.sound { InAppBanner.shared.playSound() } }
                    continue
                }
                if !d.show || !allowed { continue }
                // Don't show on the lock screen: nothing posted while locked (Android's public version covers "hide").
                if locked, lockMode == "none" { continue }
                let c = UNMutableNotificationContent()
                c.title = title; c.body = body
                c.threadIdentifier = "friends"
                c.userInfo = ["open": Self.openFriends]
                c.sound = d.sound ? .default : nil
                if #available(iOS 15.0, *) { c.interruptionLevel = lockMode == "none" ? .passive : .active }
                try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: key, content: c, trigger: nil))
            }
        }
    }

    /// "Missed call": the server records a call nobody answered for each member it rang and wakes the phone through the ordinary message wake
    /// (so while a computer of theirs is in use the wake waits, exactly like a message). The core lists them once, names the caller from the
    /// roster and drops muted chats; the same gates as a message apply here (master switch, app open, Do Not Disturb), and the preview setting
    /// decides whether the caller is named. Identifier `missed-<call id>` (one per call); tap opens the chat. The key is `open_conversation`,
    /// not `conversation_id`, so the unread-banner sweeps (which remove banners with nothing unread behind them) leave it alone.
    nonisolated func postMissedCalls() async {
        let engine = Core.shared.engine
        guard engine.isSignedIn() else { return }
        let missed = await engine.takeMissedCalls()
        if missed.isEmpty { return }
        let (fg, active, inCall) = await MainActor.run { () -> (Bool, String?, Bool) in
            let busy: Bool
            switch CallManager.shared.state { case .inCall, .securing: busy = true; default: busy = false }
            return (foreground, activeConversation, busy)
        }
        let ctx = alertContext(foreground: fg, active: active, inCall: inCall)
        let locked = await MainActor.run { !UIApplication.shared.isProtectedDataAvailable }
        let lockMode = await Self.lockScreenMode()
        let named = (Self.setting("notif.show_preview") ?? "full") != "hidden" && !(locked && lockMode != "show")
        let allowed = await allowedBySystem()
        for m in missed {
            let d = engine.notifAlert(conversationId: m.conversationId, isMention: false, ctx: ctx)
            let body = MissedCallCopy.body(callerName: m.callerName, named: named)
            if !d.show && d.inApp {
                await MainActor.run { InAppBanner.shared.show(key: MissedCallCopy.identifier(callId: m.callId), title: MissedCallCopy.title, body: body, openId: m.conversationId); if d.sound { InAppBanner.shared.playSound() } }
                continue
            }
            if !d.show || !allowed { continue }
            if locked, lockMode == "none" { continue }
            let c = UNMutableNotificationContent()
            c.title = MissedCallCopy.title; c.body = body
            c.threadIdentifier = "calls"
            c.userInfo = [MissedCallCopy.openKey: m.conversationId]
            c.sound = d.sound ? .default : nil
            if #available(iOS 15.0, *) { c.interruptionLevel = lockMode == "none" ? .passive : .active }
            try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: MissedCallCopy.identifier(callId: m.callId), content: c, trigger: nil))
        }
    }

    /// What the core needs to know about the moment (desktop's window focus / call / local time).
    private nonisolated func alertContext(foreground: Bool, active: String?, inCall: Bool) -> AlertContextFfi {
        let cal = Calendar.current
        let now = Date()
        let minute = cal.component(.hour, from: now) * 60 + cal.component(.minute, from: now)
        return AlertContextFfi(
            foreground: foreground, activeConversation: active, inCall: inCall,
            // A phone only watches screen shares, so "while sharing" can't fire here.
            screensharing: false, minuteOfDay: UInt32(minute), dayOfWeek: UInt32(cal.component(.weekday, from: now) - 1)
        )
    }

    /// The rules live in the core (`notify_rules.rs`: desktop's `resolveNotification` + `computeDnd`):
    /// master switch, app open, the open conversation, Do Not Disturb with the @mention exception.
    /// The chat's own level and whole-word keywords were applied when the core built `items`.
    nonisolated func post(_ items: [NotificationFfi]) async {
        guard !items.isEmpty, await allowedBySystem() else { return }
        let (fg, active, inCall) = await MainActor.run { () -> (Bool, String?, Bool) in
            let busy: Bool
            switch CallManager.shared.state { case .inCall, .securing: busy = true; default: busy = false }
            return (foreground, activeConversation, busy)
        }
        let ctx = alertContext(foreground: fg, active: active, inCall: inCall)
        let pictures = PictureClock()
        for n in items {
            let d = Core.shared.engine.notifAlert(conversationId: n.conversationId, isMention: n.isMention, ctx: ctx)
            // App open, another chat: no system notification, but the in-app banner and sound (conv-state).
            if !d.show && d.inApp {
                let preview = Self.setting("notif.show_preview") ?? "full"
                let place = n.serverId != nil ? "#\(n.channelName ?? "") · \(n.serverName ?? "")" : nil
                let last = n.lines.last
                let (title, body): (String, String) = preview == "hidden" ? ("Cipherline", ReactionBanner.hiddenBody(reactionOnly: n.reactionOnly))
                    : preview == "sender_only" ? ("Cipherline", n.title)
                    : ((place ?? n.title), last.map { (n.isGroup || place != nil) ? "\($0.authorName): \($0.text)" : $0.text } ?? n.body)
                await MainActor.run { InAppBanner.shared.show(key: n.conversationId, title: title, body: body, openId: n.conversationId); if d.sound { InAppBanner.shared.playSound() } }
                continue
            }
            if !d.show {
                // A reaction in the DM you are looking at: not shown, and not left unread either.
                if ReactionBanner.markSeenWhenOpen(reactionOnly: n.reactionOnly, shown: d.show, inApp: d.inApp, reason: d.reason) {
                    Core.shared.engine.markRead(conversationId: n.conversationId)
                }
                continue
            }
            // M-3: Don't show = nothing on the lock screen; hold it until the phone unlocks.
            let locked = await MainActor.run { !UIApplication.shared.isProtectedDataAvailable }
            if locked, await Self.lockScreenMode() == "none" { await MainActor.run { self.hold(n, sound: d.sound, placeholderPosted: false) }; continue }
            let content = await build(n, sound: d.sound, pictures: pictures)
            if locked, await Self.lockScreenMode() == "hide" { await MainActor.run { self.hold(n, sound: d.sound, placeholderPosted: true) } }
            // late-notif: read (here or on another device) since this pass built `items`: nothing to announce.
            guard Core.shared.engine.stillUnread(id: n.conversationId) else { continue }
            let req = UNNotificationRequest(identifier: n.conversationId, content: content, trigger: nil)
            try? await UNUserNotificationCenter.current().add(req)
        }
        await refreshBadge()
    }

    /// The app icon badge by the user's badge rules (loud unread, mentions only, muted...), from the core; always written.
    nonisolated func refreshBadge() async { await BadgeWriter.shared.sync(force: true) }

    /// One notification per conversation, replaced as messages arrive (desktop's `notif_<conv>`).
    private nonisolated func build(_ n: NotificationFfi, sound: Bool, bypassLockPrivacy: Bool = false, pictures: PictureClock = PictureClock()) async -> UNNotificationContent {
        var preview = Self.setting("notif.show_preview") ?? "full"
        // M-3: Hide content while the phone is locked = the content-free banner (the full one is posted when it unlocks).
        if !bypassLockPrivacy, await Self.lockScreenMode() != "show", await MainActor.run(body: { !UIApplication.shared.isProtectedDataAvailable }) { preview = "hidden" }
        let c = UNMutableNotificationContent()
        c.threadIdentifier = n.conversationId
        c.userInfo = ["conversation_id": n.conversationId, "is_channel": n.serverId != nil]
        // The first unread message the banner announces: a tap lands there.
        if let first = n.lines.first?.messageId, !first.isEmpty { c.userInfo["message_id"] = first }
        c.sound = sound ? .default : nil
        c.badge = NSNumber(value: Core.shared.engine.appBadgeCount())
        // "On the lock screen" is enforced above (`post` / `build`: while the phone is locked, Hide content posts a content-free body and Don't
        // show holds the notification until unlock). `.passive` here only makes the Don't show choice quiet (no sound, no screen wake);
        // it does NOT hide content by itself (an earlier comment claimed it did).
        if #available(iOS 15.0, *) { c.interruptionLevel = Self.setting("notif.lock_screen") == "none" ? .passive : .active }
        let canReply = Self.on("notif.quick_reply_enabled", true) && preview != "hidden"
        c.categoryIdentifier = canReply ? Self.messageCategory : Self.messageCategory + ".noreply"
        switch preview {
        case "full": break
        case "sender_only": c.title = "Cipherline"; c.body = n.title; return c
        default: c.title = "Cipherline"; c.body = ReactionBanner.hiddenBody(reactionOnly: n.reactionOnly); return c
        }
        let last = n.lines.last
        // A server channel (written blind, no Mac): the sender leads, their picture carries the server's icon
        // as a badge, and the place ("#general · Server") is the group name. The stack is per server.
        let place: String? = n.serverId.map { _ in "#\(n.channelName ?? "") · \(n.serverName ?? "")" }
        c.title = n.title
        if let sid = n.serverId { c.threadIdentifier = "server:\(sid)"; c.summaryArgument = n.channelName ?? "" }
        // iOS shows one message per banner; the newest, with "+N more" when several arrived.
        let extra = n.count > 1 ? " (+\(n.count - 1) more)" : ""
        c.body = (last?.text ?? n.body) + extra
        if n.isGroup, let who = last?.authorName { c.subtitle = who }
        guard #available(iOS 15.0, *) else { return c }
        // Communication notification: the sender's picture leads the banner. Everything below is decoration: it is bounded in time and
        // size, and any failure leaves the plain banner (delivery beats decoration).
        let showPictures = Self.on("notif.show_sender_avatar", true)
        let senderId = n.senderUserId ?? last?.authorUserId
        let isServer = n.serverId != nil
        let senderName = n.isGroup ? (last?.authorName ?? n.title) : n.title
        // Desktop shows only a friend's picture; a server banner is the owner-approved exception (a member of a shared server).
        let wantPhoto = showPictures && senderId != nil && (isServer || Core.shared.engine.isFriendOrSelf(userId: senderId!))
        let network = NotifAvatarPlan.mayUseNetwork(spent: pictures.spent)
        // Cache first (instant), then one short network try; the sender's picture and the server icon are fetched side by side.
        async let photoBytes: Data? = wantPhoto ? Self.avatarBytes(senderId!, network: network) : nil
        async let iconBytes: Data? = (isServer && network) ? Self.serverIconBytes(n.serverId!) : nil
        let photo = await photoBytes.flatMap { NotifAvatarArt.decode($0) }
        let icon = await iconBytes.flatMap { NotifAvatarArt.decode($0) }
        let choice = NotifAvatarPlan.choose(showPictures: showPictures, havePhoto: photo != nil, isServer: isServer, haveServerIcon: icon != nil)
        let senderKey = senderId ?? n.conversationId
        let personImage = NotifAvatarArt.render(choice, photo: photo, personId: senderKey, personName: senderName, serverIcon: icon, serverId: n.serverId ?? "", serverName: n.serverName ?? "")
            .map { INImage(imageData: $0) }
        // A plain group (no server): the group's own tile (initials on the conversation's colour, as the app draws it).
        let groupImage: INImage? = isServer ? personImage : (n.isGroup
            ? NotifAvatarArt.render(.init(face: .initials, badge: .none), photo: nil, personId: n.conversationId, personName: n.title, serverIcon: nil, serverId: "", serverName: "").map { INImage(imageData: $0) }
            : nil)
        let sender = INPerson(
            personHandle: INPersonHandle(value: senderId ?? n.conversationId, type: .unknown),
            nameComponents: nil,
            displayName: senderName,
            image: personImage,
            contactIdentifier: nil,
            customIdentifier: senderId
        )
        let me = INPerson(personHandle: INPersonHandle(value: "me", type: .unknown), nameComponents: nil, displayName: "You", image: nil, contactIdentifier: nil, customIdentifier: "me", isMe: true)
        // The donated intent carries NO message text: iOS keeps donations in its own interaction store, and the banner's body comes from
        // the notification content, not from the intent.
        let intent = INSendMessageIntent(
            recipients: n.isGroup ? [me, sender] : [me],
            outgoingMessageType: .outgoingMessageText,
            content: nil,
            speakableGroupName: n.isGroup ? INSpeakableString(spokenPhrase: place ?? n.title) : nil,
            conversationIdentifier: n.conversationId,
            serviceName: nil,
            sender: sender,
            attachments: nil
        )
        if n.isGroup, let groupImage { intent.setImage(groupImage, forParameterNamed: \.speakableGroupName) }
        let interaction = INInteraction(intent: intent, response: nil)
        interaction.direction = .incoming
        interaction.groupIdentifier = n.conversationId
        // B6: off = no donation stored (the banner is still built from the intent below).
        if ShareSuggestionPref.isOn(Self.setting(ShareSuggestionPref.key)) { try? await interaction.donate() }
        // Without the Communication Notifications capability this throws: keep the plain banner.
        return (try? c.updating(from: intent)) ?? c
    }

    /// A sender's picture bytes: this device's cache first, then (if the pass still has budget) one short network try.
    private nonisolated static func avatarBytes(_ userId: String, network: Bool) async -> Data? {
        if let d = await Core.shared.engine.avatar(userId: userId, network: false) { return d }
        guard network else { return nil }
        return await withTimeout(seconds: NotifAvatarPlan.perFetchTimeout) { await Core.shared.engine.avatar(userId: userId, network: true) }.flatMap { $0 }
    }

    private nonisolated static func serverIconBytes(_ serverId: String) async -> Data? {
        await withTimeout(seconds: NotifAvatarPlan.perFetchTimeout) { await Core.shared.engine.serverImage(serverId: serverId, banner: false) }.flatMap { $0 }
    }

    /// `{t: call}`: ring (calls pierce do-not-disturb like a mention, desktop).
    /// `{t: call}`: the core pulls the `call_key`, checks the call is live and rings; the banner
    /// names the caller (decrypted on this device). Opening the app shows the ring page.
    /// (A lock-screen ring needs CallKit + VoIP pushes — a server change, see HANDOFF.)
    nonisolated func showCall(_ callId: String) async {
        guard Self.on("notif.enabled", true), await allowedBySystem() else { return }
        // CallKit already rings this call (the VoIP push won): no second banner.
        if await MainActor.run(body: { CallKitBridge.enabled && CallKitBridge.shared.isShown(callId) }) { return }
        guard let call = await Core.shared.engine.handleCallPush(callId: callId) else { return }
        let c = UNMutableNotificationContent()
        c.title = call.callerName ?? "Incoming call"
        c.body = call.isGroup ? "Incoming group call" : "Incoming call"
        c.sound = .default
        if #available(iOS 15.0, *) { c.interruptionLevel = .timeSensitive }
        // ios-calls-3 #6: the caller's picture on the ring banner (a still frame, initials on their colour when they have none). Decoration only:
        // bounded in time by the avatar plan, any failure leaves the plain banner.
        if Self.on("notif.show_sender_avatar", true), !call.callerUserId.isEmpty {
            let bytes = await Self.avatarBytes(call.callerUserId, network: true)
            let photo = bytes.flatMap { NotifAvatarArt.decode($0) }
            let choice = NotifAvatarPlan.choose(showPictures: true, havePhoto: photo != nil, isServer: false, haveServerIcon: false)
            if let png = NotifAvatarArt.render(choice, photo: photo, personId: call.callerUserId, personName: call.callerName ?? "?", serverIcon: nil, serverId: "", serverName: ""),
               let url = try? Self.writeTempPNG(png, name: "call-\(callId).png"),
               let att = try? UNNotificationAttachment(identifier: "caller", url: url, options: nil) {
                c.attachments = [att]
            }
        }
        try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "call-\(callId)", content: c, trigger: nil))
    }

    private nonisolated static func writeTempPNG(_ data: Data, name: String) throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(name)
        try data.write(to: url, options: .atomic)
        return url
    }

    /// Only the banner (answering / declining / a ring that stopped).
    nonisolated func clearCallBanner(_ callId: String) {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["call-\(callId)"])
    }

    /// `{t: call_end}`: the call is over — stop the ring and the banner.
    nonisolated func endCall(_ callId: String) {
        Core.shared.engine.handleCallEndPush(callId: callId)
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["call-\(callId)"])
    }

    /// Inline Reply: the core waits for the server to take the message, then the banner goes
    /// (replied = read). Not sent: a follow-up banner says it goes with the next flush.
    nonisolated func reply(_ conversationId: String, _ text: String) async {
        let sent = await withTimeout(seconds: 25) { (try? await Core.shared.engine.sendTextNow(conversationId: conversationId, text: text)) ?? false } ?? false
        Core.shared.engine.markRead(conversationId: conversationId)
        let center = UNUserNotificationCenter.current()
        await Self.removeBanners(conversationId)
        if !sent {
            let c = UNMutableNotificationContent()
            c.title = "Reply not sent yet"
            // A15: never the typed text on a locked phone (or with previews off): see NsePlan.replyFailureBody.
            let locked = await MainActor.run { !UIApplication.shared.isProtectedDataAvailable }
            let mode = await Self.lockScreenMode()
            c.body = NsePlan.replyFailureBody(text: text, preview: Self.setting("notif.show_preview"), lockMode: mode, locked: locked)
            c.threadIdentifier = conversationId
            c.userInfo = ["conversation_id": conversationId]
            try? await center.add(UNNotificationRequest(identifier: conversationId, content: c, trigger: nil))
        }
    }
}

extension Push: UNUserNotificationCenterDelegate {
    // Completion-handler forms, finished on the main thread: UIKit asserts on the main thread when
    // the system's handler runs (the async forms resume off it and crash on the reply path).

    /// Banners the app posted already passed the rules above; show them as they are.
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        // The visible recovery push (`t: security_alert`, server near-api-v13) in the foreground: shown as a banner like any other, and the
        // in-app recovery alert is re-read at once (flag on; with it off this is a plain banner).
        if securityAlertRoute(t: notification.request.content.userInfo["t"] as? String, nearEnabled: Near.enabled) == .review {
            Task { @MainActor in await RecoveryAlerts.shared.reload() }
        }
        // ios-nse: an extension-built message alert reaching an app that is OPEN (rare: the server does not wake a device with a live
        // foreground socket). The app's own rule while open is the in-app banner, and nothing for the chat on screen.
        let info = notification.request.content.userInfo
        if let mark = info[NsePlan.markKey] as? String {
            let id = notification.request.identifier
            let content = notification.request.content
            Task { @MainActor in
                if mark == "quiet" { completionHandler([]); center.removeDeliveredNotifications(withIdentifiers: [id]); return }
                if mark == "fallback" { Core.shared.engine.nudge(); completionHandler([]); return }
                if let conv = info["conversation_id"] as? String {
                    if conv == self.activeConversation { completionHandler([]); return }
                    if self.foreground { InAppBanner.shared.show(key: conv, title: content.title, body: content.body, openId: conv); completionHandler([.list]); return }
                }
                completionHandler([.banner, .list, .sound])
            }
            return
        }
        DispatchQueue.main.async { completionHandler([.banner, .list, .sound]) }
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler completionHandler: @escaping () -> Void) {
        let done = { DispatchQueue.main.async { completionHandler() } }
        // The visible recovery push: open the review (details fetched from GET /devices/pending, never from the push). Flag off: just open the app.
        switch securityAlertRoute(t: response.notification.request.content.userInfo["t"] as? String, nearEnabled: Near.enabled) {
        case .review:
            Task { @MainActor in await RecoveryAlerts.shared.openReview(); completionHandler() }
            return
        case .openApp: return done()
        case .none: break
        }
        // A friend-request / friend-accepted banner: land on the Friends page.
        if (response.notification.request.content.userInfo["open"] as? String) == Self.openFriends, response.actionIdentifier == UNNotificationDefaultActionIdentifier {
            Task { @MainActor in self.openRequest = Self.openFriends; completionHandler() }
            return
        }
        // A "Missed call" banner: open that chat.
        if let open = response.notification.request.content.userInfo[MissedCallCopy.openKey] as? String, response.actionIdentifier == UNNotificationDefaultActionIdentifier {
            Task { @MainActor in self.openRequest = open; completionHandler() }
            return
        }
        guard let conv = response.notification.request.content.userInfo["conversation_id"] as? String else { return done() }
        switch response.actionIdentifier {
        case Self.replyAction:
            let text = ((response as? UNTextInputNotificationResponse)?.userText ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { return done() }
            Task { await DbSuspension.window("notif-reply") { await self.reply(conv, text) }; done() }
        case Self.muteAction:
            // The same level the in-app menus set; the banner goes, messages stay unread.
            // A channel banner's Mute = "until I turn it back on" in the timed-mute record (the one the menus show); a DM / group keeps its level.
            let isChannel = (response.notification.request.content.userInfo["is_channel"] as? Bool) == true
            Task {
                // 0xdead10cc: an action can run with the app in the background: its database use is a window.
                await DbSuspension.window("notif-mute") {
                    if isChannel { _ = try? Core.shared.engine.muteSet(id: conv, duration: "forever") }
                    else { try? Core.shared.engine.setChatNotifMode(conversationId: conv, mode: "none") }
                    await Self.removeBanners(conv)
                }
                done()
            }
        case Self.readAction:
            Task {
                await DbSuspension.window("notif-read") {
                    Core.shared.engine.markRead(conversationId: conv)
                    await Self.removeBanners(conv)
                }
                done()
            }
        case UNNotificationDefaultActionIdentifier:
            let msg = response.notification.request.content.userInfo["message_id"] as? String
            Task { @MainActor in
                if let msg { self.jumpRequest = (conv, msg) }
                self.openRequest = conv; completionHandler()
            }
        default:
            done()
        }
    }
}

/// APNs callbacks (SwiftUI has no other way in).
final class AppDelegate: NSObject, UIApplicationDelegate {
    func application(_ application: UIApplication, didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        // dm-status: the notification-centre delegate must be set BEFORE this returns. iOS hands the tap that cold-launched the app
        // to whatever delegate is set when launching finishes; set from a Task (one main-queue hop later) it was nil then, so a tapped
        // banner on a closed app opened Messages instead of the chat (seen on the simulator, twice).
        // 0xdead10cc: the process state decides the first access state (a VoIP / BG / notification-action launch starts with the database
        // CLOSED; its work opens a window). Before anything can touch the engine.
        MainActor.assumeIsolated { DbSuspension.launch() }
        MainActor.assumeIsolated { Push.shared.configure() }
        // PushKit + CallKit must exist BEFORE iOS delivers a VoIP push to a cold-started app: synchronous, main thread, now.
        MainActor.assumeIsolated { VoipPush.shared.start() }
        // A12: LiveKit's SDK logs connect URLs and ids to the system log; off in Release, before any call code can run.
        CallLogging.configure()
        return true
    }

    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        Task { @MainActor in Push.shared.didRegister(token: deviceToken) }
    }

    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {}

    /// Background pushes (`content-available`): iOS gives ~30 s to pull, decrypt and notify.
    /// The handler is called on the main thread (see the delegate note above).
    func application(_ application: UIApplication, didReceiveRemoteNotification userInfo: [AnyHashable: Any], fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void) {
        let t = userInfo["t"] as? String, callId = userInfo["call_id"] as? String
        // 0xdead10cc: a wake runs inside a database WINDOW (a lease): open for the work below, closed again (every connection) before
        // `completionHandler` lets iOS suspend the process. Opened synchronously, here, before anything can touch the engine.
        let window = DbSuspension.openWindow("push:\(UUID().uuidString)")
        Task {
            var result = UIBackgroundFetchResult.noData
            switch t {
            case "wake": await Push.shared.handleWake(); result = .newData
            case "read_sync": await Push.shared.handleReadSync(); result = .newData
            // A visible alert-type push (no content-available) normally never lands here; if iOS hands it over anyway, only re-read.
            case securityAlertType: if Near.enabled { await RecoveryAlerts.shared.reload() }
            case "call": if let id = callId { await Push.shared.showCall(id); result = .newData }
            case "call_end": if let id = callId { Push.shared.endCall(id) }
            default: break
            }
            // iOS suspends the app right after this handler: no database connection may be open on the shared database then (0xdead10cc).
            await DbSuspension.closeWindow(window)
            DispatchQueue.main.async { completionHandler(result) }
        }
    }
}

/// Starts when a notification pass starts; tells `NotifAvatarPlan.mayUseNetwork` how long the pass has already spent.
final class PictureClock: @unchecked Sendable {
    private let start = Date()
    var spent: TimeInterval { Date().timeIntervalSince(start) }
}

/// `nil` when `op` takes longer than `seconds`.
func withTimeout<T: Sendable>(seconds: Double, _ op: @escaping @Sendable () async -> T) async -> T? {
    await withTaskGroup(of: T?.self) { g in
        g.addTask { await op() }
        g.addTask { try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000)); return nil }
        let first = await g.next() ?? nil
        g.cancelAll()
        return first
    }
}

/// The ONLY writer of the app icon badge (besides the number a banner carries, which `sync` corrects right after). One actor, so a
/// background wake and the foreground can never interleave a stale read with a later write: the count is read INSIDE the actor, at
/// write time. Also sweeps delivered banners of conversations that are no longer unread, so Notification Centre never disagrees.
actor BadgeWriter {
    static let shared = BadgeWriter()
    private var last: Int?

    func sync(force: Bool) async {
        // 0xdead10cc: this is the read that crashed TestFlight 2611251644 (`BadgeWriter.sync` -> `appBadgeCount` -> a NEW read connection as
        // the app was suspending). Not on screen and no wake window open: no read, and above all no write of a number computed from a
        // refused read (it would zero the badge). The next foreground (`scheduleBadge(force:)`) and every wake pass recompute it.
        guard DbAccess.isOpen else { return }
        let engine = Core.shared.engine
        let signedIn = engine.isSignedIn()
        let n = BadgePlan.number(signedIn: signedIn, coreCount: signedIn ? engine.appBadgeCount() : 0)
        guard DbAccess.isOpen else { return }   // closed while reading: the answer is not to be trusted
        await write(n, force: force)
        if signedIn { await sweepBanners() }
    }

    func zero() async { await write(0, force: true) }

    private func write(_ n: Int, force: Bool) async {
        guard BadgePlan.shouldWrite(last: last, next: n, force: force) else { return }
        last = n
        if #available(iOS 16.0, *) { try? await UNUserNotificationCenter.current().setBadgeCount(n) }
        else { await MainActor.run { UIApplication.shared.applicationIconBadgeNumber = n } }
        #if DEBUG
        NSLog("badge set %d", n)
        #endif
    }

    private func sweepBanners() async {
        let center = UNUserNotificationCenter.current()
        let delivered = await center.deliveredNotifications().map { (id: $0.request.identifier, conversationId: $0.request.content.userInfo["conversation_id"] as? String) }
        guard DbAccess.isOpen else { return }
        let stale = BadgePlan.staleBannerIds(delivered: delivered) { Core.shared.engine.stillUnread(id: $0) }
        guard DbAccess.isOpen else { return }   // a refused read says "not unread": never take banners down on that
        if !stale.isEmpty { center.removeDeliveredNotifications(withIdentifiers: stale) }
    }
}
