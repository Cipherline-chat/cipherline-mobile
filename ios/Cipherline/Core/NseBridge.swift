import Foundation
import UIKit

/// ios-nse, app side: the Notification Service Extension writes to the same database (App Group container). The app learns nothing from
/// a pull the extension made, so it re-reads what the extension changed (`adoptExternalChanges`: the usual `MessagesChanged` /
/// `ConversationsChanged` events, plus call content the extension handed over) when the extension pings it and whenever it comes back to
/// the foreground.
enum NseBridge {
    /// This build carries the extension (`PlugIns/CipherlineNotifications.appex`).
    static let extensionBundled: Bool = {
        guard let p = Bundle.main.builtInPlugInsURL else { return false }
        return FileManager.default.fileExists(atPath: p.appendingPathComponent("CipherlineNotifications.appex").path)
    }()

    private static var started = false

    static func start() {
        guard !started else { return }
        started = true
        CFNotificationCenterAddObserver(CFNotificationCenterGetDarwinNotifyCenter(), nil, { _, _, _, _, _ in
            DispatchQueue.main.async { NseBridge.adopt() }
        }, SharedStore.didWriteNote as CFString, nil, .deliverImmediately)
    }

    /// Re-read what the extension changed (cheap when nothing did: one meta read). Off the main thread.
    static func adopt() {
        Task.detached(priority: .utility) {
            if Core.shared.engine.adoptExternalChanges() {
                await MainActor.run { Push.shared.scheduleBadge(force: true) }
            }
        }
    }
}

/// The process-wide access state of the shared database (see `DbAccessGate`, the pure state machine). Callable from any thread.
///
/// Level-triggered: `sync()` makes the core's gate (`ClEngine.dbRefuse`) match the state. The flip is one atomic store (no I/O, no
/// waiting), so it is done the instant the state changes, from whichever thread decided; the slow part (closing connections) is
/// `DbSuspension`'s job.
enum DbAccess {
    private static let lock = NSLock()
    private static var gate = DbAccessGate(foreground: true)

    /// The process may use the database right now (foreground, or a window / call lease is held).
    static var isOpen: Bool { lock.lock(); defer { lock.unlock() }; return gate.isOpen }
    /// The app is on screen. Engine events that make screens reload from the database are held while this is false.
    static var isForeground: Bool { lock.lock(); defer { lock.unlock() }; return gate.foreground }

    /// Change the state; when that opens or closes the process, the core's gate follows at once. Returns the transition.
    @discardableResult
    static func mutate(_ f: (inout DbAccessGate) -> Void) -> DbAccessGate.Transition {
        lock.lock()
        let was = gate.isOpen
        f(&gate)
        let now = gate.isOpen
        lock.unlock()
        let t: DbAccessGate.Transition = was == now ? .none : (now ? .open : .close)
        if t != .none { sync() }
        return t
    }

    /// A lease of this name is held right now (the window watchdog asks before it force-ends one).
    static func holds(_ name: String) -> Bool { lock.lock(); defer { lock.unlock() }; return gate.leases.contains(name) }
    /// For the log line written when a close gives up: who still keeps the process open.
    static var summary: String { lock.lock(); defer { lock.unlock() }; return "fg=\(gate.foreground) leases=\(gate.leases.sorted().joined(separator: ","))" }

    /// Launch: a process started in the background (VoIP push, notification action, BG task) starts CLOSED.
    static func configure(foreground: Bool) {
        lock.lock(); gate = DbAccessGate(foreground: foreground); lock.unlock()
        sync()
    }

    /// Make the engine's gate match the state (also used when a new engine replaces the placeholder).
    static func sync() {
        Core.shared.applyDbGate()
    }
}

/// iOS terminates (0xdead10cc) a SUSPENDED process that still holds a lock on a file in a shared (App Group) container, and the database
/// lives in one. In WAL mode every OPEN SQLite connection holds such a lock, idle or not, and so does one opened in the moment before
/// suspension. Closing at backgrounding was not enough (TestFlight 2611251644 still crashed): a lazily reopening store let a badge
/// sync, a server-column reload and the like open it again as the process was being frozen. So, GRDB-style:
///
/// * **Suspended means no new locks.** When the process leaves the foreground and holds no lease the core's DATABASE GATE goes up
///   (`dbRefuse(on: true)`): nothing opens a connection, whoever asks; every access fails fast and is counted. Only a transition to
///   "open" lowers it (`DbAccess`, `DbAccessGate`).
/// * **Who opens it.** The app coming to the foreground (`appActive`); a LEASE: a background wake window (`window`: remote-notification
///   push, VoIP ring pull, BGProcessingTask backup, a notification action, the device-unlock follow-up) or a call that goes on in the
///   background (`callBegan` / `callEnded`). A lease ends with the same close sequence as the backgrounding.
/// * **UI and event work stops** while not on screen: `Core.Listener` holds the engine's refresh events (what every screen reloads
///   from) and replays them once on return; `BadgeWriter` does not read the count; the screens' own reloads are fed by those events.
/// * **Race-free close.** Backgrounding: the state flips first (events held from that instant), a background task keeps the process
///   alive through a short SNAPSHOT lease (iOS redraws the app switcher picture from the screens right after `didEnterBackground`; those
///   reads still work), then the gate goes up and `closeDb` waits (bounded) for in-flight reads and the writer's transaction,
///   checkpoints and closes. The task ends only once nothing is open. All off the main thread.
@MainActor
enum DbSuspension {
    private static var task: UIBackgroundTaskIdentifier = .invalid
    private static var work: Task<Void, Never>?
    /// Bumped whenever the app comes back: a close loop that started before it must not close a running app's database again.
    private static var epoch = 0
    private static var terminateObserver: NSObjectProtocol?
    private static let snapshotLease = "snapshot"
    private static let callName = "call"

    /// How long one close attempt waits for the writer / a running read.
    nonisolated static let waitMs: UInt64 = 1_500
    /// Upper bound of one close loop (a background task gets ~30 s; a push handler less).
    nonisolated static let backgroundCap = 6.0
    nonisolated static let wakeCap = 2.5
    /// The app-switcher snapshot is taken right after `didEnterBackground`; the screens redraw from the database for it.
    nonisolated static let snapshotGrace = 0.8

    /// First thing at launch (`AppDelegate`): the process state decides the first access state.
    static func launch() {
        // `applicationState` at `didFinishLaunching` is NOT reliable for a scene-based app (it reads `.background` for an ordinary
        // foreground launch too), and a wrongly closed database at the first render would show empty screens. So: start OPEN, follow the
        // UIKit lifecycle (not the SwiftUI scene phase: that callback hangs off a view that may not exist), and treat a launch that is
        // still `.background` a moment later as a background launch (VoIP push, notification action, BG task: their work holds windows).
        DbAccess.configure(foreground: true)
        installTerminateObserver()
        let nc = NotificationCenter.default
        nc.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in MainActor.assumeIsolated { appActive() } }
        nc.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { _ in MainActor.assumeIsolated { appBackgrounded() } }
        #if DEBUG
        DbProbe.startIfRequested()
        #endif
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
            if UIApplication.shared.applicationState == .background, DbAccess.isForeground { appBackgrounded() }
        }
    }

    /// Scene went to the background: the screens are not looked at any more, so nothing they trigger may touch the database.
    static func appBackgrounded() {
        installTerminateObserver()
        explicitReleaseModel()   // explicit images: drop the sender-side model weights (~10 MB) if a send loaded them; an in-flight check keeps its own copy
        // The snapshot lease is begun BEFORE the foreground flag drops, so the state never reads "closed" in between.
        DbAccess.mutate { g in _ = g.begin(snapshotLease); _ = g.appBackground() }
        startClose(cap: backgroundCap + snapshotGrace, name: "db-release", snapshot: true)
    }

    /// Back on screen: reopen first, then stop any closing, drop the task, replay held events, re-read what the extension wrote.
    static func appActive() {
        epoch += 1
        DbAccess.mutate { g in _ = g.end(snapshotLease); _ = g.appForeground() }
        work?.cancel(); work = nil
        end()
        Core.shared.releaseHeldEvents()
        NseBridge.adopt()
    }

    // MARK: leases (windows)

    /// A window's longest life. iOS gives a push wake ~30 s and never calls anything when that runs out: it suspends the process, so a lease
    /// that outlived its work (a hung request, a task that never returned) would be a database held open AT suspension (0xdead10cc). Past
    /// this the lease is ended by force and the database closed; the work it was doing is cut off at its next database access (refused).
    nonisolated static let windowMaxSeconds = 20.0
    nonisolated private static let tasksLock = NSLock()
    nonisolated(unsafe) private static var windowTasks: [String: UIBackgroundTaskIdentifier] = [:]

    /// A background wake / task / action begins: the database is available until `closeWindow`. Synchronous (the work starts right after).
    /// Also holds a background task for the window (so iOS has a hook to call BEFORE it suspends: the expiration handler ends the lease
    /// and closes the connections) and starts the watchdog.
    @discardableResult
    nonisolated static func openWindow(_ name: String) -> String {
        DbAccess.mutate { _ = $0.begin(name) }
        let begin: () -> Void = {
            MainActor.assumeIsolated {
                let id = UIApplication.shared.beginBackgroundTask(withName: "db-window") { Self.windowExpired(name) }
                tasksLock.lock(); windowTasks[name] = id; tasksLock.unlock()
            }
        }
        if Thread.isMainThread { begin() } else { DispatchQueue.main.sync(execute: begin) }
        Task.detached(priority: .userInitiated) {
            try? await Task.sleep(nanoseconds: UInt64(windowMaxSeconds * 1_000_000_000))
            guard DbAccess.holds(name) else { return }
            DbSuspensionLog.note("window \(name.prefix(24)) outlived \(Int(windowMaxSeconds)) s: closing it by force (\(DbAccess.summary))")
            await closeWindow(name)
        }
        return name
    }

    /// iOS is about to suspend this process and a window's task is still running: end the lease, close what that leaves unneeded, never block.
    nonisolated private static func windowExpired(_ name: String) {
        DbSuspensionLog.note("window \(name.prefix(24)) expired before it closed (\(DbAccess.summary))")
        if DbAccess.mutate({ _ = $0.end(name) }) == .close { _ = Core.shared.engine.closeDb(waitMs: 150) }
        endWindowTask(name)
    }

    nonisolated private static func endWindowTask(_ name: String) {
        tasksLock.lock(); let id = windowTasks.removeValue(forKey: name); tasksLock.unlock()
        guard let id, id != .invalid else { return }
        let end: () -> Void = { MainActor.assumeIsolated { UIApplication.shared.endBackgroundTask(id) } }
        if Thread.isMainThread { end() } else { DispatchQueue.main.async(execute: end) }
    }

    /// The wake is done: release the lease; when that leaves the process closed, close every connection BEFORE returning (the caller
    /// then lets iOS suspend: `completionHandler`, `setTaskCompleted`, the end of the action). Bounded by `wakeCap`.
    static func closeWindow(_ name: String) async {
        let t = DbAccess.mutate { _ = $0.end(name) }
        if t == .close {
            let myEpoch = epoch
            await closeLoop(cap: wakeCap, epoch: myEpoch)
            // The loop gave up (a long transaction, a reader that would not finish): say so, and hold the process alive a moment longer
            // through the background task; the gate is up, so the busy writer closes the file the moment its transaction ends.
            if Core.shared.engine.dbConnectionsOpen(), !DbAccess.isOpen {
                DbSuspensionLog.note("window \(name.prefix(24)) closed with the database still open (\(DbAccess.summary)); waiting for the busy connection")
                await closeLoop(cap: windowGraceSeconds, epoch: myEpoch)
                if Core.shared.engine.dbConnectionsOpen() { DbSuspensionLog.note("STILL OPEN at the end of window \(name.prefix(24))") }
            }
        }
        endWindowTask(name)
    }

    /// One more bounded wait after a window's own close loop failed (the background task keeps the process running meanwhile).
    nonisolated static let windowGraceSeconds = 4.0

    /// `open` + `body` + `close`, with a name made unique per run.
    static func window<T>(_ name: String, _ body: () async -> T) async -> T {
        let id = "\(name):\(UUID().uuidString)"
        openWindow(id)
        let r = await body()
        await closeWindow(id)
        return r
    }

    /// A call that goes on in the background needs the database; the lease ends with the call.
    static func callBegan() { DbAccess.mutate { _ = $0.begin(callName) } }
    static func callEnded() {
        guard DbAccess.mutate({ _ = $0.end(callName) }) == .close else { return }
        startClose(cap: wakeCap, name: "db-release-call")
    }

    // MARK: closing

    /// Hold a background task, wait out the snapshot lease (when asked), then close in a loop until nothing is open.
    private static func startClose(cap: Double, name: String, snapshot: Bool = false) {
        let myEpoch = epoch
        if task == .invalid {
            task = UIApplication.shared.beginBackgroundTask(withName: name) {
                // iOS is about to suspend us: do what cannot wait, never block (the handler must return quickly).
                MainActor.assumeIsolated {
                    work?.cancel()
                    DbAccess.mutate { _ = $0.end(snapshotLease) }   // the grace is over; a call's lease keeps it open (the process runs on)
                    if !DbAccess.isOpen { _ = Core.shared.engine.closeDb(waitMs: 150) }
                    end()
                }
            }
        }
        work = Task.detached(priority: .userInitiated) {
            if snapshot {
                try? await Task.sleep(nanoseconds: UInt64(snapshotGrace * 1_000_000_000))
                if Task.isCancelled { return }
                let t = await MainActor.run { epoch == myEpoch ? DbAccess.mutate { _ = $0.end(snapshotLease) } : .none }
                if t != .close { await MainActor.run { if epoch != myEpoch || DbAccess.isOpen { end() } }; return }   // back on screen, or a lease holds it open
            }
            await closeLoop(cap: cap, epoch: myEpoch)
            await MainActor.run { end() }
        }
    }

    /// Close until nothing is open (the gate is already up: nothing can reopen it). Gives up when the app comes back or something took a
    /// lease. Never re-raises the gate (`closeDb` does not).
    nonisolated private static func closeLoop(cap: Double, epoch myEpoch: Int) async {
        let engine = Core.shared.engine
        let deadline = Date().addingTimeInterval(cap)
        while Date() < deadline, !Task.isCancelled {
            let sameEpoch = await MainActor.run { epoch == myEpoch }
            guard sameEpoch, !DbAccess.isOpen else { return }   // came back / a lease took over: never close under a running process
            let closed = await Task.detached(priority: .userInitiated) { engine.closeDb(waitMs: waitMs) }.value
            if closed && !engine.dbConnectionsOpen() { return }
            try? await Task.sleep(nanoseconds: 100_000_000)
        }
    }

    private static func installTerminateObserver() {
        guard terminateObserver == nil else { return }
        terminateObserver = NotificationCenter.default.addObserver(forName: UIApplication.willTerminateNotification, object: nil, queue: .main) { _ in
            _ = Core.shared.engine.suspendDb(waitMs: 300)
        }
    }

    private static func end() {
        guard task != .invalid else { return }
        UIApplication.shared.endBackgroundTask(task)
        task = .invalid
    }
}


/// What the close sequence could not finish, in the app's own log (the next TestFlight crash report then comes with the reason).
enum DbSuspensionLog {
    static func note(_ line: String) {
        NSLog("DbSuspension: %@", line)
    }
}
