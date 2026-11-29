import Foundation

/// iPhone speed lane D: what a server's column draws its FIRST frame from. The core answers it in ONE call (`engine.serverOpen`, off the
/// main thread); the result is kept here so opening a server (or coming back to it) builds the channel list in its first body, and the
/// refresh that follows replaces it. Memory only: the core's own caches are the persisted copy. Not actor-isolated (a View `init` reads it).
final class ServerOpenMemo: @unchecked Sendable {
    static let shared = ServerOpenMemo()
    struct Entry: @unchecked Sendable {
        let open: ServerOpenFfi
        /// The collapsed (sub-)category ids this read was made for (persisted per server in core settings).
        let collapsed: Set<String>
        let at: TimeInterval
        /// The engine that answered: an entry from another engine (an account switch / a reopened store) is never shown.
        let engine: ObjectIdentifier
    }
    private let lock = NSLock()
    private var entries: [String: Entry] = [:]
    func get(_ sid: String, engine: ClEngine) -> Entry? {
        lock.lock(); defer { lock.unlock() }
        guard let e = entries[sid], e.engine == ObjectIdentifier(engine) else { return nil }
        return e
    }
    func put(_ sid: String, _ e: Entry) { lock.lock(); defer { lock.unlock() }; entries[sid] = e }
    /// The user collapsed / expanded a category: the stored rollups and unread anchors no longer match, so the next open re-reads.
    func noteCollapsed(_ sid: String, _ collapsed: Set<String>) {
        lock.lock(); defer { lock.unlock() }
        guard let e = entries[sid] else { return }
        entries[sid] = Entry(open: e.open, collapsed: collapsed, at: 0, engine: e.engine)
    }
    func isFresh(_ sid: String, engine: ClEngine, now: TimeInterval = Date.timeIntervalSinceReferenceDate) -> Bool {
        guard let e = get(sid, engine: engine) else { return false }
        return ServerOpenPlan.isFresh(at: e.at, now: now)
    }
    func forget(_ sid: String) { lock.lock(); defer { lock.unlock() }; entries[sid] = nil }
    func clear() { lock.lock(); defer { lock.unlock() }; entries = [:] }

    /// One server's whole first read. BLOCKING (SQLite): call from `engineIO` / a background thread only.
    static func read(_ engine: ClEngine, _ sid: String, collapsed: Set<String>? = nil) -> Entry {
        let coll = collapsed ?? ServerOpenPlan.parseCollapsed(engine.setting(key: ServerOpenPlan.collapseKey(sid)))
        let open = engine.serverOpen(serverId: sid, collapsed: Array(coll))
        return Entry(open: open, collapsed: coll, at: Date.timeIntervalSinceReferenceDate, engine: ObjectIdentifier(engine))
    }

    /// Warms the memo for these servers off the main thread, selected first; one batch call each, sequential at utility priority.
    static func prefetch(_ ids: [String], selected: String?) async {
        let engine = Core.shared.engine
        for sid in ServerOpenPlan.order(ids, selected: selected) where !shared.isFresh(sid, engine: engine) {
            if Task.isCancelled { return }
            let e = await Task.detached(priority: .utility) { read(engine, sid) }.value
            shared.put(sid, e)
        }
    }

    /// Writes (`setSetting`) never run on the main thread: they share the sync engine's lock and a tap could wait behind a draining
    /// transaction. One serial queue keeps them in order.
    private static let writes = DispatchQueue(label: "cl.server-settings-writes", qos: .utility)
    static func writeSetting(_ key: String, _ value: String?) {
        let engine = Core.shared.engine
        writes.async { try? engine.setSetting(key: key, value: value) }
    }
}
