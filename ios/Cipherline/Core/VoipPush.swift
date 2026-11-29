import Foundation
import PushKit
import Security
import UIKit

/// PushKit side of iPhone call ringing (contract: docs/handoff/ios-voip.md). The registry is created in
/// `application(_:didFinishLaunchingWithOptions:)` — NOT lazily from a view: iOS delivers a VoIP push to a cold-started app
/// right after launch, and the delegate must already exist.
@MainActor
final class VoipPush: NSObject, PKPushRegistryDelegate {
    static let shared = VoipPush()

    /// `sandbox` for Xcode debug builds, `production` for everything else (TestFlight and the App Store are production).
    /// The server treats it as a hint and corrects it on `BadDeviceToken`.
    static var environment: String {
        #if DEBUG
        return "sandbox"
        #else
        return "production"
        #endif
    }

    private var registry: PKPushRegistry?
    private var token: String?
    private var registeredFor: String?
    private var retry: Task<Void, Never>?

    /// Earliest possible moment: app delegate launch, main thread.
    func start() {
        guard CallKitBridge.enabled, registry == nil else { return }
        CallKitBridge.shared.start()
        let r = PKPushRegistry(queue: .main)
        r.delegate = self
        r.desiredPushTypes = [.voIP]
        registry = r
        NotificationCenter.default.addObserver(forName: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { VoipPush.shared.deviceUnlocked() }
        }
        #if DEBUG
        DevVoipHook.startIfRequested()
        #endif
    }

    // MARK: token lifecycle

    nonisolated func pushRegistry(_ registry: PKPushRegistry, didUpdate pushCredentials: PKPushCredentials, for type: PKPushType) {
        guard type == .voIP else { return }
        let hex = pushCredentials.token.map { String(format: "%02x", $0) }.joined()
        Task { @MainActor in
            self.token = hex
            self.registeredFor = nil
            // 0xdead10cc: a token update can arrive in the background; `syncToken` reads the database and registers over the network.
            let w = DbSuspension.openWindow("voip-token:\(UUID().uuidString)")
            self.syncToken()
            await DbSuspension.closeWindow(w)
        }
    }

    nonisolated func pushRegistry(_ registry: PKPushRegistry, didInvalidatePushTokenFor type: PKPushType) {
        Task { @MainActor in
            self.token = nil; self.registeredFor = nil
            await DbSuspension.window("voip-invalidate") {
                if StorageGuard.problem == nil, Core.shared.engine.isSignedIn() { try? await Core.shared.engine.clearVoipToken() }
            }
        }
    }

    /// Idempotent: cold start, token change, sign-in, account switch, app foreground. At most 10 requests a minute are allowed
    /// by the server, so a failure retries slowly and gives up after a few tries (the next start tries again).
    func syncToken() {
        if StorageGuard.problem == nil { SignedInFlag.set(Core.shared.engine.isSignedIn()) }
        guard CallKitBridge.enabled, let token, StorageGuard.problem == nil, Core.shared.engine.isSignedIn() else { return }
        let key = "\(token)|\(Core.shared.me ?? "")|\(Self.environment)"
        guard registeredFor != key else { return }
        retry?.cancel()
        let engine = Core.shared.engine
        retry = Task { [weak self] in
            for attempt in 0..<5 {
                do {
                    try await engine.registerVoipToken(token: token, environment: Self.environment)
                    self?.registeredFor = key
                    return
                } catch {
                    if Task.isCancelled { return }
                    try? await Task.sleep(nanoseconds: UInt64(min(300, 20 << attempt)) * 1_000_000_000)
                }
            }
        }
    }

    /// Sign-out: take the token off the server BEFORE the session is revoked (the request needs a live session), then sign out.
    func signOut() async {
        retry?.cancel(); registeredFor = nil
        SignedInFlag.set(false)
        if StorageGuard.problem == nil, Core.shared.engine.isSignedIn() { try? await Core.shared.engine.clearVoipToken() }
        try? await Core.shared.engine.signOut()
        await BadgeWriter.shared.zero()
    }

    // MARK: pushes

    nonisolated func pushRegistry(_ registry: PKPushRegistry, didReceiveIncomingPushWith payload: PKPushPayload, for type: PKPushType, completion: @escaping () -> Void) {
        // Delivered on the main queue (the registry's): report to CallKit in THIS run loop, then call completion.
        let dict = payload.dictionaryPayload
        MainActor.assumeIsolated {
            CallKitBridge.shared.pushReceived(dict, completion: completion)
        }
    }

    // MARK: after the report: get the app ready (never in front of it)

    /// A ring was reported. Start the engine if the encrypted store can open, pull the call (its `call_key` arrives as an
    /// ordinary message), and fix the caller's name. Before first unlock the store cannot open: the ring shows as "Cipherline"
    /// and is refined once the phone is unlocked (`deviceUnlocked`).
    func pullRing(_ ring: VoipRing) async {
        guard ensureStore() else { pendingRings[ring.uuid] = (ring, ProcessInfo.processInfo.systemUptime); return }
        guard Core.shared.engine.isSignedIn() else { return }
        Core.shared.start()
        CallManager.shared.start()
        let id = ring.uuid.uuidString.lowercased()
        let engine = Core.shared.engine
        if let call = await engine.handleCallPush(callId: id) {
            VoipNameCache.remember(call)
            if let n = call.callerName { CallKitBridge.shared.updateCaller(ring.uuid, name: n) }
        } else if let n = VoipNameCache.name(for: ring) {
            CallKitBridge.shared.updateCaller(ring.uuid, name: n)
        }
        // A name we do not know yet: read the conversation's title from the now-open store.
        if VoipNameCache.name(for: ring) == nil,
           let c = engine.conversations().first(where: { $0.id == ring.conversationId || ($0.otherUserId != nil && $0.otherUserId == ring.callerUserId) }), let t = c.title {
            VoipNameCache.remember([ring.isGroup ? "c:\(c.id)" : (ring.callerUserId ?? ""): t])
            CallKitBridge.shared.updateCaller(ring.uuid, name: t)
        }
    }

    private var pendingRings: [UUID: (VoipRing, TimeInterval)] = [:]

    /// The encrypted store is open (the Keychain key becomes readable after the first unlock after boot).
    private func ensureStore() -> Bool {
        if StorageGuard.problem == nil { return true }
        if case .readFailed? = StorageGuard.problem {
            if StorageGuard.retry() == nil { Core.shared.adoptOpenedEngine(); NotificationCenter.default.post(name: .clStorageReopened, object: nil); return true }
        }
        return false
    }

    private func deviceUnlocked() {
        // 0xdead10cc: the phone unlocked, possibly with the app in the background: whatever is done here is a database window.
        Task { @MainActor in
            await DbSuspension.window("unlock") {
                guard !pendingRings.isEmpty || StorageGuard.problem != nil else { syncToken(); return }
                guard ensureStore() else { return }
                let rings = pendingRings; pendingRings = [:]
                for (_, (r, at)) in rings where ProcessInfo.processInfo.systemUptime - at < r.remaining { await pullRing(r) } // monotonic, not the wall clock
                syncToken()
            }
        }
    }
}

extension Notification.Name { static let clStorageReopened = Notification.Name("cl.storage.reopened") }

extension Core {
    /// Every sign-out goes through here so the VoIP token is cleared first.
    func signOutClearingVoip() async { await VoipPush.shared.signOut() }
}

/// "Is an account signed in on this phone", readable without the database. `UserDefaults` (protection class until first unlock);
/// nil = unknown. Written whenever the app knows.
enum SignedInFlag {
    private static let key = "cl.voip.signedIn"
    static var value: Bool? { UserDefaults.standard.object(forKey: key) as? Bool }
    static func set(_ v: Bool) { UserDefaults.standard.set(v, forKey: key) }
}

// MARK: - caller names, readable before the database is

/// Who is calling, synchronously, WITHOUT the database (a VoIP push must be reported in the same run loop, and on a locked
/// or just-booted phone the encrypted store may not be open). A small `userId → name` map in ONE Keychain item, readable
/// after the first unlock — the same protection class as the database key, so no plaintext name ever touches the disk.
/// Filled whenever the app learns a DM name (conversation list, incoming calls).
enum VoipNameCache {
    private static let service = "chat.cipherline.voipnames"
    private static let account = "v1"
    private static var memory: [String: String]?
    private static let limit = 600
    /// ios-polish: `memory` was read and replaced from concurrent tasks (every `.conversationsChanged` starts a
    /// `refresh()`), which crashed the app (EXC_BAD_ACCESS freeing the dictionary in `load()`). One lock guards it.
    private static let lock = NSRecursiveLock()

    private static var base: [String: Any] { [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account] }

    private static func load() -> [String: String] {
        lock.lock(); defer { lock.unlock() }
        if let m = memory { return m }
        var q = base; q[kSecReturnData as String] = true
        var out: CFTypeRef?
        var m: [String: String] = [:]
        if SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data, let j = try? JSONDecoder().decode([String: String].self, from: d) { m = j }
        memory = m
        return m
    }

    /// A DM ring is named by its caller, a group ring by the group's title (as the in-app ring does).
    static func name(for ring: VoipRing) -> String? {
        let m = load()
        if ring.isGroup { return ring.conversationId.flatMap { m["c:\($0)"] } }
        return ring.callerUserId.flatMap { m[$0] }
    }

    static func remember(_ call: IncomingCallFfi) {
        guard let n = call.callerName, !n.isEmpty else { return }
        remember(call.isGroup ? ["c:\(call.conversationId)": n] : [call.callerUserId: n])
    }

    static func remember(_ names: [String: String]) {
        lock.lock(); defer { lock.unlock() }
        var m = load()
        var changed = false
        for (k, v) in names where m[k] != v { m[k] = v; changed = true }
        guard changed else { return }
        if m.count > limit { for k in m.keys.sorted().prefix(m.count - limit) { m.removeValue(forKey: k) } }
        memory = m
        guard let data = try? JSONEncoder().encode(m) else { return }
        SecItemDelete(base as CFDictionary)
        var add = base
        add[kSecValueData as String] = data
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemAdd(add as CFDictionary, nil)
    }

    /// Sign-out / account switch: the next account must not see (or ring as) the previous account's contacts.
    static func clear() { lock.lock(); defer { lock.unlock() }; memory = [:]; SecItemDelete(base as CFDictionary) }

    /// Re-learn every DM name from the open store (off the main thread).
    private static var refreshing = false
    static func refresh() async {
        // Coalesce: a burst of `.conversationsChanged` events runs one refresh, not one per event.
        lock.lock(); if refreshing { lock.unlock(); return }; refreshing = true; lock.unlock()
        defer { lock.lock(); refreshing = false; lock.unlock() }
        let list = await engineIO { Core.shared.engine.conversations() }
        var names: [String: String] = [:]
        for c in list {
            guard !c.isSelf, let t = c.title, !t.isEmpty else { continue }
            if let u = c.otherUserId { names[u] = t } else if c.kind == "group" { names["c:\(c.id)"] = t }
        }
        remember(names)
    }
}

#if DEBUG
/// DEV ONLY: `xcrun simctl push` cannot deliver a VoIP (PushKit) payload and the simulator never gets a PushKit token, so this
/// feeds the REAL `pushRegistry(_:didReceiveIncomingPushWith:)` code path from files: launch with
/// `SIMCTL_CHILD_CL_DEV_VOIP_DIR=/tmp/cl-voip`, drop `*.json` payloads there; each is consumed once.
enum DevVoipHook {
    static func startIfRequested() {
        guard !ApiEnv.isProd, let dir = DevHooks.env["CL_DEV_VOIP_DIR"] else { return }
        Task { @MainActor in
            while true {
                try? await Task.sleep(nanoseconds: 700_000_000)
                let fm = FileManager.default
                let files = ((try? fm.contentsOfDirectory(atPath: dir)) ?? []).filter { $0.hasSuffix(".json") }.sorted()
                for f in files {
                    let path = (dir as NSString).appendingPathComponent(f)
                    defer { try? fm.removeItem(atPath: path) }
                    guard let d = fm.contents(atPath: path), var obj = (try? JSONSerialization.jsonObject(with: d)) as? [String: Any] else {
                        CallKitBridge.shared.pushReceived(["junk": true]) { NSLog("devvoip: completion (unparseable \(f))") }; continue
                    }
                    // `ring_expires_at: "+N"` = N seconds from now (so a hand-written file does not go stale).
                    if let s = obj["ring_expires_at"] as? String, s.hasPrefix("+"), let n = Double(s.dropFirst()) { obj["ring_expires_at"] = Int(Date().timeIntervalSince1970 + n) }
                    NSLog("devvoip: feeding \(f)")
                    CallKitBridge.shared.pushReceived(obj) { NSLog("devvoip: completion called for \(f)") }
                }
            }
        }
    }
}
#endif
