import Combine
import Foundation
import Network
import Security
import UIKit

// KeyVault (the SQLCipher key in the Keychain) moved to SharedStore.swift: the Notification Service Extension reads it too.

// ApiEnv moved to ApiEnv.swift (compiled into the Notification Service Extension too).

/// DEV-only launch hooks (`SIMCTL_CHILD_CL_DEV_*` environment, `-demo` / `-keep-draft` arguments). A Release build (TestFlight / App Store)
/// sees an EMPTY environment and no arguments here, so none of them can fire (security review L-3); the sign-in hook itself is compiled out.
enum DevHooks {
    #if DEBUG
    static let env = ProcessInfo.processInfo.environment
    static let args = ProcessInfo.processInfo.arguments
    /// DEV: SIMCTL_CHILD_CL_DEV_SHARE_OLD=1 = the pre-fix share behaviour (before/after counts). Compiled out of Release (no hook name in the binary).
    static let shareOld = env["CL_DEV_SHARE_OLD"] != nil
    #else
    static let env: [String: String] = [:]
    static let args: [String] = []
    static let shareOld = false
    #endif
}

/// One engine per process; views observe its events.
final class Core: ObservableObject {
    static let shared = Core()
    private(set) var engine: ClEngine
    let events = PassthroughSubject<EngineEventFfi, Never>()
    @Published var connection = "Stopped"
    fileprivate var started = false
    /// An `Open` that arrived while the app was off screen: replayed once when it comes back (`releaseHeldConnection`).
    fileprivate var heldOpen: EngineEventFfi?

    /// The app is on screen again: tell the screens about an `Open` that happened while it was not.
    func releaseHeldConnection() {
        guard let e = heldOpen else { return }
        heldOpen = nil
        events.send(e)
    }

    // MARK: 0xdead10cc: database access follows the app's state (DbAccess / DbSuspension)

    private let gateApplyLock = NSLock()
    /// Make the core's database gate match `DbAccess` (see NseBridge.swift). One instant atomic flip, ordered by a lock so two deciders can
    /// never leave the engine in the older state. Also run when a new engine replaces the placeholder.
    func applyDbGate() {
        gateApplyLock.lock(); defer { gateApplyLock.unlock() }
        engine.dbRefuse(on: !DbAccess.isOpen)
    }

    /// Refresh events that arrived while the app was not on screen (main thread only). Every screen reloads from the database in
    /// reaction to them, and nothing may reload in the background; they are replayed once on return (`releaseHeldEvents`).
    private var held = HeldEvents<EngineEventFfi>(refreshKey: Core.refreshKey, ephemeral: Core.isEphemeral, everything: {
        [.messagesChanged(conversationIds: []), .conversationsChanged, .friendsChanged, .serversChanged]
    })

    /// `nil` = not a refresh: calls, the session ending, the connection state and diagnostics always pass.
    private static func refreshKey(_ e: EngineEventFfi) -> String? {
        switch e {
        case .messagesChanged: return "messages"
        case .conversationsChanged: return "conversations"
        case .friendsChanged: return "friends"
        case .serversChanged: return "servers"
        case .channelKeysChanged: return "channelKeys"
        case .ownDataChanged(let slot): return "own:\(slot)"
        case .live(let name, _): return "live:\(name)"
        case .media(let id, _, _, _): return "media:\(id)"
        case .voiceStateChanged: return "voice"
        case .serverRemoved(let id, _, _): return "removed:\(id)"
        case .referralRedeemed: return "referral"
        default: return nil
        }
    }
    private static func isEphemeral(_ e: EngineEventFfi) -> Bool {
        if case .typing = e { return true }
        return false
    }

    /// The app is on screen again: replay what was held (the screens re-read once).
    func releaseHeldEvents() {
        for e in held.drain() { events.send(e) }
    }

    private final class Listener: EngineListener {
        weak var core: Core?
        func onEvent(event: EngineEventFfi) {
            DispatchQueue.main.async {
                guard let core = self.core else { return }
                // 0xdead10cc: not on screen = no screen reloads from the database (the replay on return catches up). Calls, the session
                // ending and the connection state pass.
                if !DbAccess.isForeground, core.held.offer(event) { return }
                // offline-banner (Android `connectionGate`): a socket state that happens while nobody is looking never reaches the screens, so a
                // `Paused` (the battery rule closed the socket) is not the first thing the person sees on return; an `Open` is replayed once.
                if case let .connection(state) = event {
                    switch connectionGate(onScreen: Core.appIsOnScreen(), state: state) {
                    case .pass: core.heldOpen = nil; core.connection = state
                    case .holdOpen: core.heldOpen = event; core.connection = state; return
                    case .drop: core.heldOpen = nil; return
                    }
                }
                // Sign-out stops the core's sync loop; forget we started it so signing back in
                // reconnects (UT-N: Android sat "Offline" after sign out → sign in).
                if case .sessionEnded = event { core.started = false; core.meCache = nil; core.signedInCache = false }
                core.events.send(event)
            }
        }
    }
    private let listener = Listener()

    /// This account's user id, cached: views read it from `body` on the main actor, and `engine.userId()` is an FFI call plus a
    /// database read each time. Only a non-nil id is cached; it is dropped when the session ends (sign-out, revoked device,
    /// account switch). Written blind (Mac unreachable).
    fileprivate var meCache: String?
    var me: String? {
        if let m = meCache { return m }
        let m = engine.userId()
        meCache = m
        return m
    }

    /// `-demo` (dev): a separate, seeded demo database for UI review; never the account database.
    static let demo = DevHooks.args.contains("-demo")

    /// perf-a F2: the two first-frame facts AppRoot seeds its `@State` from, read ONCE here (the engine was just opened on this thread), so
    /// no `@State` initializer calls into the core. `signedInCache` also answers `isSignedIn` for every later body without a core call.
    private(set) var bootSignedIn = false
    private(set) var bootAwaitsApproval = false
    fileprivate var signedInCache = false

    /// `engine.isSignedIn()` (an FFI call plus a database read), cached while TRUE; dropped when the session ends. A `false` is never
    /// cached (a sign-in can land any time), so it still asks. Views read this from `body` instead of calling the engine.
    var isSignedIn: Bool {
        if signedInCache { return true }
        let v = engine.isSignedIn()
        signedInCache = v
        return v
    }

    private init() {
        // ACC-042: a Keychain / database problem is a screen (StorageGuard + StorageProblemScreen), never a crash. Until the real
        // engine opens, `engine` is an empty throwaway so nothing that touches Core early can crash either.
        if StorageGuard.openIfNeeded() == nil, let e = StorageGuard.engine { engine = e } else { engine = StorageGuard.placeholderEngine() }
        listener.core = self
        engine.setListener(listener: listener)
        engine.dbRefuse(on: !DbAccess.isOpen)   // 0xdead10cc: a process launched in the background opens the database closed
        if Core.demo && StorageGuard.problem == nil { Core.seedDemo(engine) }
        bootSignedIn = engine.isSignedIn()
        bootAwaitsApproval = bootSignedIn && engine.deviceAwaitsApproval()
        signedInCache = bootSignedIn
        if bootSignedIn { meCache = engine.userId() }   // `Core.me` is then a plain read from the first body on
        // perf-a F1: Home's first list + friends are read on a worker NOW, while SwiftUI is still building the root.
        if StorageGuard.problem == nil { HomePrefetch.shared.start(engine: engine) }
        watchNetwork()
    }

    private let pathMonitor = NWPathMonitor()

    /// battery-3: the core asks this right before a BACKGROUND redial (it skips the dial on a definite "no"). The last `NWPath` status the
    /// monitor above delivered: `.unsatisfied` = no, `.satisfied` = yes, anything else / nothing yet = unknown (dial as usual). Compiled in ios-round-6.
    private final class PathProbe: NetworkProbe, @unchecked Sendable {  // `answer` is guarded by `lock`
        private let lock = NSLock()
        private var answer: Bool?
        func set(_ status: NWPath.Status) {
            lock.lock(); defer { lock.unlock() }
            switch status { case .satisfied: answer = true; case .unsatisfied: answer = false; default: answer = nil }
        }
        func usable() -> Bool? { lock.lock(); defer { lock.unlock() }; return answer }
    }
    private let pathProbe = PathProbe()
    private var pathWasSatisfied = false

    /// A network that comes back (or switches wifi <-> cellular) replaces a dead socket AT ONCE and starts the core's delivery pass:
    /// the gateway's own back-off (up to 30 s, longer after failed lookups) otherwise leaves messages sent during the gap unseen.
    /// Foreground only (a backgrounded phone is woken by push). Compiled + exercised on the simulator in ios-round-4.
    private func watchNetwork() {
        engine.setNetworkProbe(probe: pathProbe)
        pathMonitor.pathUpdateHandler = { [weak self] path in
            self?.pathProbe.set(path.status)
            let ok = path.status == .satisfied
            DispatchQueue.main.async {
                guard let self else { return }
                // The OS's verdict goes to the core's connection judge (cl-sync conn_judge): "offline" is shown only after 4.5 s down AND this says no network (or redials keep failing).
                self.engine.osNetwork(validated: ok)
                if ok && !self.pathWasSatisfied && UIApplication.shared.applicationState == .active {
                    NSLog("Core: network path satisfied again — nudging the gateway + delivery pass")
                    self.engine.nudge()
                }
                self.pathWasSatisfied = ok
            }
        }
        pathMonitor.start(queue: DispatchQueue(label: "chat.cipherline.path"))
    }

    /// After "Try again" / "Start fresh" succeeded: switch from the throwaway engine to the real one.
    func adoptOpenedEngine() {
        guard StorageGuard.problem == nil, let e = StorageGuard.engine else { return }
        engine = e
        meCache = nil
        signedInCache = false
        started = false
        e.setListener(listener: listener)
        e.setNetworkProbe(probe: pathProbe)
        applyDbGate()   // 0xdead10cc: the new engine starts in the state the process is in
        if Core.demo { Core.seedDemo(e) }
        // P-02: the lock was read from the throwaway engine at launch; read it again from the real one (and fail closed meanwhile).
        DispatchQueue.main.async { ScreenLock.shared.reloadFromEngine() }
    }

    private static func seedDemo(_ e: ClEngine) {
        try? e.devSeedDemo(conversationId: "demo-dm")
        // ios-jank: `-bulk` adds 150 DMs, 40 groups and a 1500-message thread to the demo DB (perf measurement; DEV only, same guard as the demo).
        if DevHooks.args.contains("-bulk") { try? e.devSeedBulk(conversationId: "demo-dm", dms: 150, groups: 40, threadMsgs: 1500) }
        #if DEBUG
        DevMediaSeed.seedChat(e)   // perf-f: `-media` = real encrypted pictures, avatars (DEV only)
        #endif
        // The demo starts without a draft unless a test sets one (drafts persist across launches).
        if !DevHooks.args.contains("-keep-draft") { e.draftSet(conversationId: "demo-dm", text: "") }
    }

    static func makeEngine(dir: URL, dbName: String, key: Data, mediaDir: URL? = nil) throws -> ClEngine {
        // Decrypted copies made for save / playback never outlive the process that made them.
        // security-3 L-11: and any other leftover in tmp from an earlier run (the shared browser's Save / video copies, `view-<id>`): an hour is
        // far longer than anything still in flight at process start.
        // perf-a F2: the sweep and the backup flags are housekeeping, not part of opening the database: off the launch path.
        DispatchQueue.global(qos: .utility).async {
            let now = Date()
            for f in (try? FileManager.default.contentsOfDirectory(at: FileManager.default.temporaryDirectory, includingPropertiesForKeys: [.contentModificationDateKey])) ?? [] {
                let mtime = (try? f.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate
                if TmpSweepRule.shouldRemove(name: f.lastPathComponent, modified: mtime, now: now) { try? FileManager.default.removeItem(at: f) }
            }
        }
        let media = mediaDir ?? dir.appendingPathComponent("media")
        try? FileManager.default.createDirectory(at: media, withIntermediateDirectories: true)
        defer { DispatchQueue.global(qos: .utility).async { excludeFromBackup(in: dir) } }   // after the open: core.db exists by then (perf-a: off the launch path)
        let opened = try ClEngine.open(settings: EngineSettings(
            dbPath: dir.appendingPathComponent(dbName).path,
            dbKey: key,
            apiBaseUrl: ApiEnv.base,
            wsUrl: ApiEnv.ws,
            appVersion: ApiEnv.appVersion,
            platform: "ios",
            deviceName: UIDevice.current.name,
            attestSecret: ApiEnv.attestSecret,
            extraRootsPem: ApiEnv.devRoots,
            mediaDir: media.path,
            resolveOverrides: ApiEnv.devRoots == nil ? [] : ApiEnv.mediaOverrides
        ))
        // Link previews built on this phone: the build gate (Info.plist CLLinkPreviews: on in every build since the owner approved it on 2026-11-27; off only in a build made with CL_LINK_PREVIEWS=0).
        opened.linkPreviewsSetBuildEnabled(on: LinkPreviewsGate.available)
        // Banner pictures: the first-frame stills of animated profile pictures go to the App Group cache the Notification Service Extension
        // reads (this app's own media dir is in its private sandbox, invisible to the extension). Encrypted files; keys stay in the database.
        if !Core.demo, let stills = SharedStore.nseMediaDir {
            try? FileManager.default.createDirectory(at: stills, withIntermediateDirectories: true)
            opened.setStillDir(dir: stills.path)
        }
        return opened
    }

    /// The database runs in WAL mode with a second (read-only) connection, so `core.db-wal` and `core.db-shm` sit next to
    /// `core.db`. Files created by SQLite inherit the protection class of the DIRECTORY, so set it there (new -wal/-shm
    /// files are created and deleted over the database's life) and on the files that already exist. The class is
    /// "until first user authentication", not "complete": a push wake must be able to drain while the phone is locked.
    /// (Written blind, Mac unreachable.)
    static func protectDatabaseFiles(in dir: URL) {
        let fm = FileManager.default
        let attrs: [FileAttributeKey: Any] = [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication]
        try? fm.setAttributes(attrs, ofItemAtPath: dir.path)
        for name in ["core.db", "core.db-wal", "core.db-shm", "demo.db", "demo.db-wal", "demo.db-shm"] {
            let p = dir.appendingPathComponent(name).path
            if fm.fileExists(atPath: p) { try? fm.setAttributes(attrs, ofItemAtPath: p) }
        }
    }

    /// security-3 L-16: keep the encrypted database, its media cache and the crash note out of iCloud / iTunes backups. The database key is
    /// `ThisDeviceOnly`, so a restored copy could never be opened anyway (it would land on the storage-problem screen); not uploading it
    /// also keeps the ciphertext off Apple's servers and the phone's backup small. The flag on `media` covers everything inside it.
    static func excludeFromBackup(in dir: URL) {
        let fm = FileManager.default
        for name in ["core.db", "core.db-wal", "core.db-shm", "demo.db", "demo.db-wal", "demo.db-shm", "media", "crash"] {
            var u = dir.appendingPathComponent(name)
            guard fm.fileExists(atPath: u.path) else { continue }
            var rv = URLResourceValues(); rv.isExcludedFromBackup = true
            try? u.setResourceValues(rv)
        }
    }

    func start() {
        guard !started else { return }
        started = true
        // presence-wake: say whether the person can see the app BEFORE the gateway exists. `start()` is also reached from a VoIP / call wake and from a
        // scene SwiftUI creates for a background launch; there `scenePhase` never changes (so `setAttention` is never called) and the server read the
        // socket's unknown state as "foreground": the phone showed as online on mobile to every friend though nobody had opened it. `.inactive` counts
        // as on screen (a launch in progress; the scene-phase handler corrects it either way); only `.background` is not.
        engine.setAttention(active: Core.appIsOnScreen())
        engine.start()
    }

    /// `UIApplication.applicationState != .background`. Every caller of `start()` is on the main thread (scene `.onAppear` / `.onChange`, and
    /// `VoipPush.pullRing`, which is `@MainActor`), where `UIApplication` may be read directly. Off the main thread we NEVER hop with
    /// `DispatchQueue.main.sync` (it can deadlock against a caller the main thread is waiting on); we answer "not on screen", which is the safe
    /// side (the scene-phase handler corrects a foreground launch right away, and a phone must not announce itself on a guess).
    static func appIsOnScreen() -> Bool {
        guard Thread.isMainThread else { return false }
        return UIApplication.shared.applicationState != .background
    }
}

func errorText(_ e: Error) -> String {
    if let c = e as? ClError {
        switch c {
        case let .Failed(message), let .Network(message), let .AccountSwitchRequired(message): return message
        }
    }
    return "Something went wrong. Try again."
}


/// Engine reads for views, WITHOUT a main-thread FFI call (docs/handoff/perf-clean.md, rule for new
/// code: nothing in `body` or an event handler calls `Core.shared.engine.*` directly). Runs the
/// blocking call on a background thread and returns to the caller's actor. `ClEngine` is a uniffi
/// object (Sendable), so capturing it is fine.
func engineIO<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
    await Task.detached(priority: .userInitiated) { work() }.value
}

/// `chatSegments` parses text (links, mentions, emoji) in the core; a bubble that re-renders used to
/// call it again on the main thread every time (Android's tracer counted 307 calls in one short
/// tour). The result depends only on the arguments and the emoji/channel `version`, so a small LRU
/// keeps it; a new version simply misses. Mirrors Android's `ChatSegmentCache`.
final class ChatSegmentCache: @unchecked Sendable {
    static let shared = ChatSegmentCache()
    private let lock = NSLock()
    private var map: [String: [ChatSegmentFfi]] = [:]
    private var order: [String] = []
    private let limit = 600

    func get(text: String, me: String?, serverId: String?, contentJson: String?, version: Int) -> [ChatSegmentFfi] {
        let key = "\(version)\u{1}\(me ?? "")\u{1}\(serverId ?? "")\u{1}\(contentJson ?? "")\u{1}\(text)"
        lock.lock()
        if let hit = map[key] {
            if let i = order.lastIndex(of: key) { order.remove(at: i); order.append(key) }
            lock.unlock()
            return hit
        }
        lock.unlock()
        let out = Core.shared.engine.chatSegments(text: text, me: me, serverId: serverId, contentJson: contentJson)
        lock.lock()
        map[key] = out
        order.append(key)
        while order.count > limit { map.removeValue(forKey: order.removeFirst()) }
        lock.unlock()
        return out
    }
}
