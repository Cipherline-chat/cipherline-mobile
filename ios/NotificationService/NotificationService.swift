import Darwin
import Foundation
import Intents
import UIKit
import UserNotifications
import os

/// ios-nse: the Notification Service Extension. The server sends a message wake for this device as a VISIBLE alert ("Cipherline" /
/// "New message", `mutable-content`, no content of any kind). iOS always runs this extension for it (unlike a silent background push,
/// which it throttles or drops), with ~30 s and a tight memory limit. It opens the account database the app shares with it (App Group
/// container, SharedStore.swift) in the core's LEAN mode (no socket, no call stack, no outbox), runs the same push-wake pass the app
/// runs, and replaces the alert with what the app itself would have posted: one notification per conversation, the same rules
/// (preview full / name only / hidden, "On the lock screen", per-chat and per-channel levels, mutes, mentions and keywords, Do Not
/// Disturb, the other-device-in-use hold), the sender's picture as a communication notification.
///
/// Each message is announced ONCE across the app and the extension: the core claims a chat by compare-and-setting its notified cursor
/// in the shared database, so whichever process looks first announces it and the other finds nothing (cl-sync xproc.rs).
/// If anything fails (phone not unlocked since restart, no shared database yet, signed out, time), the generic text stands.
final class NotificationService: UNNotificationServiceExtension {
    private let lock = NSLock()
    private var handler: ((UNNotificationContent) -> Void)?
    private var fallback: UNNotificationContent?
    private var delivered = false

    override func didReceive(_ request: UNNotificationRequest, withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void) {
        let started = Date()
        let fb = (request.content.mutableCopy() as? UNMutableNotificationContent) ?? UNMutableNotificationContent()
        if fb.title.isEmpty { fb.title = NsePlan.fallbackTitle }
        if fb.body.isEmpty { fb.body = NsePlan.fallbackBody }
        fb.userInfo[NsePlan.markKey] = "fallback"
        lock.lock(); handler = contentHandler; fallback = fb; lock.unlock()
        guard NsePlan.handles(pushType: request.content.userInfo["t"] as? String) else { finish(request.content); return }
        Task.detached(priority: .userInitiated) { [weak self] in
            let out = await NsePass.run(started: started)
            self?.finish(out ?? fb)
        }
    }

    override func serviceExtensionTimeWillExpire() {
        NseLog.log.error("time expired: generic text delivered")
        NseJournal.note(outcome: "expired")
        NseCurrent.refuseNow()
        lock.lock(); let fb = fallback; lock.unlock()
        finish(fb ?? UNMutableNotificationContent())
    }

    private func finish(_ c: UNNotificationContent) {
        lock.lock()
        guard !delivered, let h = handler else { lock.unlock(); return }
        delivered = true
        lock.unlock()
        h(c)
    }
}

enum NseLog {
    static let log = Logger(subsystem: "chat.cipherline.app.notifications", category: "nse")
}

/// Memory: iOS kills an NSE past ~24 MB (phys_footprint). Measured and journaled on every run.
enum NseMemory {
    static func footprint() -> (now: UInt64, peak: UInt64) {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let kr = withUnsafeMutablePointer(to: &info) { $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) } }
        guard kr == KERN_SUCCESS else { return (0, 0) }
        return (info.phys_footprint, info.ledger_phys_footprint_peak > 0 ? UInt64(info.ledger_phys_footprint_peak) : info.phys_footprint)
    }
    static func mb(_ b: UInt64) -> Double { (Double(b) / 1_048_576 * 10).rounded() / 10 }
}

/// A content-free record of the last runs (when, outcome, timings, memory) in the App Group container, for verification and problem
/// reports. Never a name, an id or a word of a message.
enum NseJournal {
    private static var url: URL? { SharedStore.groupRoot?.appendingPathComponent("Library/nse-journal.json") }
    private static var marks: [String: Any] = [:]
    private static let q = DispatchQueue(label: "chat.cipherline.nse.journal")

    static func mark(_ k: String, _ v: Any) { q.sync { marks[k] = v } }

    static func note(outcome: String) {
        q.sync {
            guard let url else { return }
            let fp = NseMemory.footprint()
            var rec = marks
            rec["outcome"] = outcome
            rec["at"] = Int(Date().timeIntervalSince1970)
            rec["footprint_mb"] = NseMemory.mb(fp.now)
            rec["footprint_peak_mb"] = NseMemory.mb(fp.peak)
            var all = ((try? Data(contentsOf: url)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [[String: Any]] }) ?? []
            all.append(rec)
            if all.count > 30 { all.removeFirst(all.count - 30) }
            try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            if let d = try? JSONSerialization.data(withJSONObject: all, options: [.sortedKeys]) { try? d.write(to: url, options: .atomic) }
            NseLog.log.notice("nse run outcome=\(outcome, privacy: .public) peak_mb=\(NseMemory.mb(fp.peak), privacy: .public) now_mb=\(NseMemory.mb(fp.now), privacy: .public) marks=\(String(describing: rec), privacy: .public)")
            marks = [:]
        }
    }
}

/// Holds the engine so it can be released on a thread of our choosing (its Rust drop shuts the runtime down and closes the database).
private final class EngineBox: @unchecked Sendable { var engine: ClEngine?; init(_ e: ClEngine) { engine = e } }

/// The engine of the pass in flight, so the time-expiry handler can stop its database use at once (0xdead10cc: the process is torn down
/// right after the handler; whatever the pass still had open dies with it, never with the app, but nothing new may start meanwhile).
private enum NseCurrent {
    private static let lock = NSLock()
    private static var box: EngineBox?
    static func set(_ b: EngineBox?) { lock.lock(); box = b; lock.unlock() }
    /// Instant: raises the core's database gate (no new connection, work fails fast) and closes what is idle. Never waits.
    static func refuseNow() {
        lock.lock(); let b = box; lock.unlock()
        _ = b?.engine?.suspendDb(waitMs: 0)
    }
}

enum NsePass {
    /// The whole pass. nil = deliver the generic text.
    static func run(started: Date) async -> UNNotificationContent? {
        let center = UNUserNotificationCenter.current()
        let elapsed = { Date().timeIntervalSince(started) }
        NseJournal.mark("mem_start_mb", NseMemory.mb(NseMemory.footprint().now))
        // Earlier quiet placeholders are history now.
        let delivered = await deliveredSummary(center)
        let stale = NsePlan.staleQuiet(delivered: delivered.map { ($0.id, $0.quiet) })
        if !stale.isEmpty { center.removeDeliveredNotifications(withIdentifiers: stale) }

        guard SharedStore.sharedDatabaseExists(), let dir = SharedStore.sharedDir else { NseJournal.note(outcome: "fallback:no-shared-db"); return nil }
        var key: Data
        switch KeyVault.read() {
        case .found(let k): key = k
        case .failed(let s): NseJournal.note(outcome: "fallback:keychain-\(s)"); return nil
        default: NseJournal.note(outcome: "fallback:keychain-missing"); return nil
        }
        let box: EngineBox
        do {
            let t0 = Date()
            let media = SharedStore.nseMediaDir ?? dir.appendingPathComponent("nse-media")
            try? FileManager.default.createDirectory(at: media, withIntermediateDirectories: true)
            let e = try ClEngine.openLean(settings: EngineSettings(
                dbPath: dir.appendingPathComponent(SharedStore.dbName).path, dbKey: key,
                apiBaseUrl: ApiEnv.base, wsUrl: ApiEnv.ws, appVersion: ApiEnv.appVersion, platform: "ios",
                deviceName: "iPhone" /* only used to register a device, which a lean engine never does; UIDevice is main-thread */, attestSecret: ApiEnv.attestSecret, extraRootsPem: ApiEnv.devRoots,
                mediaDir: media.path, resolveOverrides: ApiEnv.devRoots == nil ? [] : ApiEnv.mediaOverrides))
            key.resetBytes(in: 0..<key.count)
            box = EngineBox(e)
            NseCurrent.set(box)
            NseJournal.mark("open_ms", Int(Date().timeIntervalSince(t0) * 1000))
            NseJournal.mark("mem_open_mb", NseMemory.mb(NseMemory.footprint().now))
        } catch {
            key.resetBytes(in: 0..<key.count)
            NseJournal.note(outcome: "fallback:open")
            return nil
        }
        guard let engine = box.engine, engine.isSignedIn() else { await close(box); NseJournal.note(outcome: "fallback:signed-out"); return nil }

        let t1 = Date()
        let wake = await engine.nseWake(budgetMs: NsePlan.passBudgetMs)
        NseJournal.mark("pass_ms", Int(Date().timeIntervalSince(t1) * 1000))
        NseJournal.mark("pass_complete", wake.completed)
        NseJournal.mark("mem_pass_mb", NseMemory.mb(NseMemory.footprint().now))
        let friends = engine.takeFriendNotices(), accepted = engine.takeFriendAcceptedNotices()
        let missed = elapsed() < 18 ? (await nseTimeout(seconds: 3) { await engine.takeMissedCalls() } ?? []) : []

        let builder = NseBuilder(engine: engine, started: started)
        let order = NsePlan.leadOrder(messageNewestAtMs: wake.items.map { $0.lines.last?.atMs ?? 0 }, friends: friends.count + accepted.count, missed: missed.count)
        var built: [(id: String, conv: String?, content: UNNotificationContent)] = []
        let friendList: [(FriendNoticeCopy.Kind, FriendNoticeFfi)] = friends.map { (.request, $0) } + accepted.map { (.accepted, $0) }
        for lead in order {
            guard elapsed() < NsePlan.buildDeadline else { break }
            switch lead {
            case .message(let i): let n = wake.items[i]; built.append((n.conversationId, n.conversationId, await builder.message(n)))
            case .friend(let i): let (kind, p) = friendList[i]; built.append((FriendNoticeCopy.key(kind, userId: p.userId), nil, builder.friend(kind, p)))
            case .missed(let i): let m = missed[i]; built.append((MissedCallCopy.identifier(callId: m.callId), nil, builder.missed(m)))
            }
        }
        let badge = Int(engine.appBadgeCount())
        await engine.nseFinish(maxMs: 2_500)
        NseJournal.mark("items", wake.items.count)
        NseJournal.mark("notices", built.count)
        NseJournal.mark("mem_built_mb", NseMemory.mb(NseMemory.footprint().now))
        await close(box)
        // Tell a running app to re-read what changed (cl-sync `adopt_external_changes`).
        CFNotificationCenterPostNotification(CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(SharedStore.didWriteNote as CFString), nil, nil, true)

        guard let first = built.first else {
            if let mirror = await mirrorContent(center, badge: badge) { NseJournal.note(outcome: "quiet:mirror"); return mirror }
            NseJournal.note(outcome: "quiet")
            return quietContent(badge: badge)
        }
        // The extras are posted like the app posts them (identifier = conversation / notice key: a later one replaces it).
        // Each bounded: a notification-centre call that never answers must not cost the lead banner.
        for extra in built.dropFirst() {
            // A 1 s time trigger, not an immediate add: usernotificationsd owns a scheduled request, so it is delivered even if this process is
            // suspended or gone a moment later (an immediate add from a short-lived process was seen never to complete on the simulator).
            let r = UNNotificationRequest(identifier: extra.id, content: extra.content, trigger: UNTimeIntervalNotificationTrigger(timeInterval: 1, repeats: false))
            _ = await nseTimeout(seconds: 2) { (try? await center.add(r)) != nil }
        }
        // The lead replaces the push itself; an older banner for the same chat goes, so the chat reads as one notification.
        let now = await deliveredSummary(center)
        let replaced = first.conv.map { c in NsePlan.replaced(delivered: now.map { ($0.id, $0.conv) }, conversationId: c) } ?? (now.contains { $0.id == first.id } ? [first.id] : [])
        if !replaced.isEmpty { center.removeDeliveredNotifications(withIdentifiers: replaced) }
        let lead = (first.content.mutableCopy() as? UNMutableNotificationContent) ?? UNMutableNotificationContent()
        lead.badge = NSNumber(value: badge)
        NseJournal.note(outcome: "announce")
        return lead
    }

    /// What is in Notification Center (identifier, chat, quiet placeholder), bounded: a centre that never answers costs nothing.
    private static func deliveredSummary(_ center: UNUserNotificationCenter) async -> [(id: String, conv: String?, quiet: Bool)] {
        await nseTimeout(seconds: 2) {
            await center.deliveredNotifications().map { n in (id: n.request.identifier, conv: n.request.content.userInfo["conversation_id"] as? String, quiet: (n.request.content.userInfo[NsePlan.quietKey] as? Bool) == true) }
        } ?? []
    }

    /// Nothing to announce, without the filtering entitlement: a passive copy of the newest message notification still in Notification
    /// Center, the original removed, so nothing new appears (no banner, no sound, no screen wake). `nil` when there is none.
    private static func mirrorContent(_ center: UNUserNotificationCenter, badge: Int) async -> UNNotificationContent? {
        if NsePlan.filteringOn(Bundle.main.object(forInfoDictionaryKey: "CLNseFiltering") as? String) { return nil }
        let delivered = await nseTimeout(seconds: 2) { await center.deliveredNotifications() } ?? []
        let rows = delivered.map { n in (id: n.request.identifier, conversationId: n.request.content.userInfo["conversation_id"] as? String,
                                         quiet: (n.request.content.userInfo[NsePlan.quietKey] as? Bool) == true, at: n.date) }
        guard let id = NsePlan.mirrorSource(delivered: rows),
              let src = delivered.first(where: { $0.request.identifier == id }),
              let c = src.request.content.mutableCopy() as? UNMutableNotificationContent else { return nil }
        c.sound = nil
        c.badge = NSNumber(value: badge)
        if #available(iOS 15.0, *) { c.interruptionLevel = .passive; c.relevanceScore = 0 }
        center.removeDeliveredNotifications(withIdentifiers: [id])
        return c
    }

    /// Nothing to announce. With the filtering entitlement: dropped (an empty content). Without: a passive, silent, content-free line
    /// (the next pass and the app remove it); it still carries the right badge.
    static func quietContent(badge: Int) -> UNNotificationContent {
        if NsePlan.filteringOn(Bundle.main.object(forInfoDictionaryKey: "CLNseFiltering") as? String) { return UNNotificationContent() }
        let c = UNMutableNotificationContent()
        c.title = NsePlan.quietTitle; c.body = NsePlan.quietBody
        c.threadIdentifier = NsePlan.quietThread
        c.userInfo = [NsePlan.markKey: "quiet", NsePlan.quietKey: true]
        c.sound = nil
        c.badge = NSNumber(value: badge)
        if #available(iOS 15.0, *) { c.interruptionLevel = .passive; c.relevanceScore = 0 }
        return c
    }

    /// Close the database (every connection, explicitly: `suspendDb` raises the gate, waits for the writer and checkpoints) and then release the
    /// engine (stops the runtime) on its own thread. The caller returns the content (`contentHandler`) only after this, so the extension never
    /// hands its result over while it still holds the shared database; bounded, so a slow shutdown never costs the person their banner.
    private static func close(_ box: EngineBox) async {
        await withCheckedContinuation { (k: CheckedContinuation<Void, Never>) in
            let done = DispatchSemaphore(value: 0)
            Thread.detachNewThread {
                _ = box.engine?.suspendDb(waitMs: 1_500)
                box.engine = nil
                NseCurrent.set(nil)
                done.signal()
            }
            DispatchQueue.global().async { _ = done.wait(timeout: .now() + 2.5); k.resume() }
        }
    }
}

/// `nil` when `op` takes longer than `seconds`. NOT a task group: a group waits for every child, so a call that ignores cancellation (a
/// notification-centre request that never answers) would hold it forever. Whichever finishes first resumes; the other is ignored.
func nseTimeout<T: Sendable>(seconds: Double, _ op: @escaping @Sendable () async -> T) async -> T? {
    let gate = ResumeOnce<T?>()
    return await withCheckedContinuation { (k: CheckedContinuation<T?, Never>) in
        gate.set(k)
        Task { let v = await op(); gate.resume(v) }
        Task { try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000)); gate.resume(nil) }
    }
}

final class ResumeOnce<V>: @unchecked Sendable {
    private let lock = NSLock()
    private var k: CheckedContinuation<V, Never>?
    private var pending: V?
    private var done = false
    func set(_ c: CheckedContinuation<V, Never>) {
        lock.lock()
        if done, let p = pending { pending = nil; lock.unlock(); c.resume(returning: p); return }
        k = c; lock.unlock()
    }
    func resume(_ v: V) {
        lock.lock()
        guard !done else { lock.unlock(); return }
        done = true
        if let c = k { k = nil; lock.unlock(); c.resume(returning: v) } else { pending = v; lock.unlock() }
    }
}

/// Builds each notification exactly as the app's `Push.build` / `postFriendNotices` / `postMissedCalls` do, with what an extension
/// knows: the app is not on screen (a device with a live foreground socket is never woken by the server), no conversation is open,
/// no call is running (a phone in a call keeps its socket). The lock state comes from the App Group lock probe.
struct NseBuilder {
    let engine: ClEngine
    let started: Date
    let locked = SharedStore.phoneLocked()

    private func setting(_ k: String) -> String? { engine.setting(key: k) }
    private func on(_ k: String, _ def: Bool) -> Bool { setting(k).map { $0 == "true" } ?? def }
    /// B4: no stored choice follows Screen Lock (hide while it is on). An unreadable lock record counts as ON (fail closed).
    private var lockMode: String {
        if let v = setting("notif.lock_screen") { return v }
        do { return NsePlan.lockMode(stored: nil, screenLockOn: NsePlan.screenLockOn(raw: try engine.settingChecked(key: "screenlock.settings"))) } catch { return "hide" }
    }

    private func ctx() -> AlertContextFfi {
        let cal = Calendar.current, now = Date()
        return AlertContextFfi(foreground: false, activeConversation: nil, inCall: false, screensharing: false,
                               minuteOfDay: UInt32(cal.component(.hour, from: now) * 60 + cal.component(.minute, from: now)),
                               dayOfWeek: UInt32(cal.component(.weekday, from: now) - 1))
    }

    private func apply(_ c: UNMutableNotificationContent, show: Bool, sound: Bool) {
        let mode = lockMode
        c.sound = NsePlan.sound(show: show, ruleSound: sound, lockMode: mode, locked: locked) ? .default : nil
        if #available(iOS 15.0, *) { c.interruptionLevel = NsePlan.passive(show: show, lockMode: mode, locked: locked) ? .passive : .active }
    }

    func message(_ n: NotificationFfi) async -> UNNotificationContent {
        let d = engine.notifAlert(conversationId: n.conversationId, isMention: n.isMention, ctx: ctx())
        let preview = NsePlan.effectivePreview(preview: setting("notif.show_preview"), lockMode: lockMode, locked: locked)
        let c = UNMutableNotificationContent()
        c.threadIdentifier = n.conversationId
        c.userInfo = ["conversation_id": n.conversationId, "is_channel": n.serverId != nil, NsePlan.markKey: "1"]
        if let first = n.lines.first?.messageId, !first.isEmpty { c.userInfo["message_id"] = first }
        apply(c, show: d.show, sound: d.sound)
        let canReply = on("notif.quick_reply_enabled", true) && preview != "hidden"
        c.categoryIdentifier = canReply ? "message" : "message.noreply"
        switch preview {
        case "full": break
        case "sender_only": c.title = "Cipherline"; c.body = n.title; return c
        default: c.title = "Cipherline"; c.body = ReactionBanner.hiddenBody(reactionOnly: n.reactionOnly); return c
        }
        let last = n.lines.last
        let place: String? = n.serverId.map { _ in "#\(n.channelName ?? "") · \(n.serverName ?? "")" }
        c.title = n.title
        if let sid = n.serverId { c.threadIdentifier = "server:\(sid)"; c.summaryArgument = n.channelName ?? "" }
        let extra = n.count > 1 ? " (+\(n.count - 1) more)" : ""
        c.body = (last?.text ?? n.body) + extra
        if n.isGroup, let who = last?.authorName { c.subtitle = who }
        guard #available(iOS 15.0, *) else { return c }
        // Communication notification (decoration: bounded, any failure keeps the plain banner).
        let showPictures = on("notif.show_sender_avatar", true)
        let senderId = n.senderUserId ?? last?.authorUserId
        let isServer = n.serverId != nil
        let senderName = n.isGroup ? (last?.authorName ?? n.title) : n.title
        let wantPhoto = showPictures && senderId != nil && (isServer || engine.isFriendOrSelf(userId: senderId!))
        // One short network try for a picture only while well inside the budget (cache first either way).
        let network = Date().timeIntervalSince(started) < 20
        let eng = engine
        async let photoBytes: Data? = wantPhoto ? Self.avatarBytes(eng, senderId!, network: network) : nil
        async let iconBytes: Data? = (isServer && network) ? Self.serverIconBytes(eng, n.serverId!) : nil
        let photo = await photoBytes.flatMap { NseArt.decode($0) }
        let icon = await iconBytes.flatMap { NseArt.decode($0) }
        let choice = NotifAvatarPlan.choose(showPictures: showPictures, havePhoto: photo != nil, isServer: isServer, haveServerIcon: icon != nil)
        let personImage = NseArt.render(choice, photo: photo, personId: senderId ?? n.conversationId, personName: senderName, serverIcon: icon, serverId: n.serverId ?? "", serverName: n.serverName ?? "").map { INImage(imageData: $0) }
        let groupImage: INImage? = isServer ? personImage : (n.isGroup
            ? NseArt.render(.init(face: .initials, badge: .none), photo: nil, personId: n.conversationId, personName: n.title, serverIcon: nil, serverId: "", serverName: "").map { INImage(imageData: $0) }
            : nil)
        let sender = INPerson(personHandle: INPersonHandle(value: senderId ?? n.conversationId, type: .unknown), nameComponents: nil, displayName: senderName, image: personImage, contactIdentifier: nil, customIdentifier: senderId)
        let me = INPerson(personHandle: INPersonHandle(value: "me", type: .unknown), nameComponents: nil, displayName: "You", image: nil, contactIdentifier: nil, customIdentifier: "me", isMe: true)
        // No message text in the intent (iOS keeps donations in its own store); the body comes from the content.
        let intent = INSendMessageIntent(recipients: n.isGroup ? [me, sender] : [me], outgoingMessageType: .outgoingMessageText, content: nil,
                                         speakableGroupName: n.isGroup ? INSpeakableString(spokenPhrase: place ?? n.title) : nil,
                                         conversationIdentifier: n.conversationId, serviceName: nil, sender: sender, attachments: nil)
        if n.isGroup, let groupImage { intent.setImage(groupImage, forParameterNamed: \.speakableGroupName) }
        let interaction = INInteraction(intent: intent, response: nil)
        interaction.direction = .incoming
        interaction.groupIdentifier = n.conversationId
        // B6: off = no donation stored (the banner is still built from the intent below).
        if ShareSuggestionPref.isOn(setting(ShareSuggestionPref.key)) { try? await interaction.donate() }
        return (try? c.updating(from: intent)) ?? c
    }

    private static func serverIconBytes(_ e: ClEngine, _ serverId: String) async -> Data? {
        await nseTimeout(seconds: NotifAvatarPlan.perFetchTimeout) { await e.serverImage(serverId: serverId, banner: false) }.flatMap { $0 }
    }

    private static func avatarBytes(_ e: ClEngine, _ userId: String, network: Bool) async -> Data? {
        // A still (first frame of an animated picture) is what a banner shows: small, written into this shared cache by the app's warm
        // (`setStillDir`), so there is no big GIF to download or decode here. A plain picture comes back as it always did.
        if let d = await e.avatarStill(userId: userId, network: false) { return d }
        guard network else { return nil }
        return await nseTimeout(seconds: NotifAvatarPlan.perFetchTimeout) { await e.avatarStill(userId: userId, network: true) }.flatMap { $0 }
    }

    private var named: Bool { (setting("notif.show_preview") ?? "full") != "hidden" && !(locked && lockMode != "show") }

    func friend(_ kind: FriendNoticeCopy.Kind, _ p: FriendNoticeFfi) -> UNNotificationContent {
        let key = FriendNoticeCopy.key(kind, userId: p.userId)
        let d = engine.notifAlert(conversationId: key, isMention: false, ctx: ctx())
        let c = UNMutableNotificationContent()
        c.title = FriendNoticeCopy.title(kind); c.body = FriendNoticeCopy.body(kind, username: p.username, named: named)
        c.threadIdentifier = "friends"
        c.userInfo = ["open": "open:friends", NsePlan.markKey: "1"]
        apply(c, show: d.show, sound: d.sound)
        return c
    }

    func missed(_ m: MissedCallFfi) -> UNNotificationContent {
        let d = engine.notifAlert(conversationId: m.conversationId, isMention: false, ctx: ctx())
        let c = UNMutableNotificationContent()
        c.title = MissedCallCopy.title; c.body = MissedCallCopy.body(callerName: m.callerName, named: named)
        c.threadIdentifier = "calls"
        c.userInfo = [MissedCallCopy.openKey: m.conversationId, NsePlan.markKey: "1"]
        apply(c, show: d.show, sound: d.sound)
        return c
    }
}
