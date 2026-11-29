import Foundation

// channel-blank (owner 2026-11-25: "server channels are just blank, they don't say waiting for channel keys"): the pieces of a
// thread's first load that decide what the reader sees before any row exists. Pure, so they are unit-tested (ThreadLoadTests);
// Android twin: ui/ThreadLoad.kt.

/// What fills a thread's feed area while it has no rows.
enum FeedFill: Equatable { case none, spinner, empty }

/// `empty`: no rows; `isChannel`: a server channel; `loading`: its first key pull + history fetch is running; `held`: the key-wait
/// pane holds the list (its layer owns the screen). Desktop ChatPane: no rows + fetching = a spinner, no rows + settled = the empty
/// copy. The phones showed NOTHING while a channel was loading (the empty copy was held back and nothing replaced it).
func feedFill(empty: Bool, isChannel: Bool, loading: Bool, held: Bool, firstReadDone: Bool = true) -> FeedFill {
    // ios-swipe-hitch: until the local read has landed `empty` only means "not read yet" (a DM that has messages flashed "No messages yet" for the
    // first frames of its push). Nothing is drawn until then.
    if !firstReadDone { return .none }
    if !empty { return .none }
    if !isChannel { return .empty }
    if held { return .none }
    return loading ? .spinner : .empty
}

/// ios-swipe-hitch (owner 2026-11-25: an empty channel's "is empty" copy popped in after the push instead of sliding in with the page): channels whose
/// first fetch has completed in this session. Re-opening one that is empty shows the empty copy at once (it moves with the page) instead of a spinner
/// that turns into the copy once the network round trip ends, after the slide. Main thread only.
///
/// perf-b (owner rule: the channel's first body shows its final empty / locked state from state that already exists, never after the
/// key pull + history fetch): the memo now outlives the launch. It is kept in the core's (encrypted, account-scoped) settings under
/// `settingKey` as at most `cap` ids, newest last; `load` merges what was stored, `remember` returns the value to store when it changed.
enum ChannelSyncMemo {
    private(set) static var ids = Set<String>()
    private static var order: [String] = []
    static let settingKey = "thread.channels_fetched"
    static let cap = 400
    static func has(_ id: String) -> Bool { ids.contains(id) }
    /// Remembers `id`; returns the new stored value when the set changed (nil = nothing to write).
    @discardableResult static func remember(_ id: String) -> String? {
        guard ids.insert(id).inserted else { return nil }
        order.append(id)
        while order.count > cap { ids.remove(order.removeFirst()) }
        return order.joined(separator: ",")
    }
    /// Merges a stored value (ids already remembered this launch stay newest).
    static func load(_ stored: String?) {
        let old = (stored ?? "").split(separator: ",").map(String.init).filter { !$0.isEmpty && !ids.contains($0) }
        order = Array((old + order).suffix(cap))
        ids = Set(order)
    }
    /// Sign-out: forget (the next account's database has its own value).
    static func reset() { ids.removeAll(); order.removeAll() }
}

/// perf-b: a server channel's "first fetch is running" flag (`keyWaitLoading`, which also feeds the core's key-wait pane), decided in the
/// first body from what is already on the phone. Rows on the phone are the final state at once: the feed, or the key-wait layer that the
/// core decides from those very rows, with no spinner / "pending" pane while the key pull and the fetch run behind it. With no local rows
/// it stays "loading" so a channel whose keys are genuinely missing keeps the core's keyless layer exactly as before; the feed area then
/// shows the empty copy at once for a channel fetched before (`ChannelSyncMemo`, `feedFill`) and the spinner only for one never fetched.
func channelOpensLoading(isChannel: Bool, hasLocalRows: Bool) -> Bool { isChannel && !hasLocalRows }

/// How long a channel open waits for the key pull before it fetches history anyway (Android KEY_FIRST_MS).
let keyFirstSeconds: Double = 2

/// Waits for `task` at most `seconds`; the task itself keeps running (only the wait ends). A task group cannot do this: it waits for
/// every child, and `Task.value` ignores cancellation.
func awaitAtMost(_ seconds: Double, _ task: Task<Void, Never>) async {
    final class Once: @unchecked Sendable {
        private let lock = NSLock(); private var done = false
        func take() -> Bool { lock.lock(); defer { lock.unlock() }; if done { return false }; done = true; return true }
    }
    let once = Once()
    await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
        Task { await task.value; if once.take() { c.resume() } }
        Task { try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000)); if once.take() { c.resume() } }
    }
}

// MARK: perf-b — the chat-open window, the prefetch cache and the reaction-failure index (pure; ThreadLoadTests)

/// perf-b (owner 2026-11-26: "make stuff load instantly ... don't make any animations rely on a background task"): desktop's anchored
/// window (`useMessagePagination`, PERF-DESKTOP-PATTERNS #8). A chat opens on its newest `firstRows` only, so the page that slides in
/// measures and builds 20 rows instead of 120; once the push has settled the window grows to the normal page (`pageRows`) off the main
/// thread, above the reader (the feed is bottom-anchored, so nothing on screen moves). Older pages wait for that growth.
enum ThreadWindow {
    static let firstRows = 20
    static let pageRows = 120
    /// The read that asked for `asked` rows got fewer: there is nothing older on this phone.
    static func reachedStart(rows: Int, asked: Int) -> Bool { rows < asked }
    /// An older page may load only after the first window has grown (a page inserted mid-slide is exactly the hitch this removes).
    static func mayLoadOlder(windowed: Bool, reachedStart: Bool, loading: Bool) -> Bool { !windowed && !reachedStart && !loading }
    /// When the grown window is applied: only if no newer read (an incoming message's `readWindow`) replaced the rows meanwhile;
    /// that read already holds at least a page, so the window counts as grown either way.
    static func applyGrowth(startedAt gen: Int, now: Int) -> Bool { gen == now }
}

/// A small most-recently-used map with a per-key read generation, for `ThreadPrefetch`: a read started before a newer one (or before a
/// `remove`) must not overwrite what the newer one stored.
struct PrefetchLRU<V> {
    let capacity: Int
    private(set) var order: [String] = []   // least recent first
    private var map: [String: V] = [:]
    private var gens: [String: Int] = [:]
    init(capacity: Int) { self.capacity = max(1, capacity) }
    func peek(_ k: String) -> V? { map[k] }
    var count: Int { map.count }
    var keys: [String] { order }
    /// A read of `k` starts: its generation.
    mutating func begin(_ k: String) -> Int { let g = (gens[k] ?? 0) + 1; gens[k] = g; return g }
    /// Stores `v` if `gen` is still the newest read of `k` (nil gen = unconditional). Returns whether it was stored.
    @discardableResult mutating func put(_ k: String, _ v: V, gen: Int? = nil) -> Bool {
        if let gen, gens[k] != gen { return false }
        map[k] = v
        order.removeAll { $0 == k }; order.append(k)
        while order.count > capacity { let old = order.removeFirst(); map.removeValue(forKey: old); gens.removeValue(forKey: old) }
        return true
    }
    mutating func remove(_ k: String) { map.removeValue(forKey: k); order.removeAll { $0 == k }; gens[k] = (gens[k] ?? 0) + 1 }
    mutating func clear() { map.removeAll(); order.removeAll(); for k in gens.keys { gens[k]! += 1 } }
}

/// Failed reactions by conversation, indexed by message. `set` reports whether anything changed: the store publishes ONLY then (every
/// visible message row observes it; an unconditional publish re-rendered the whole feed on each open, 8 % of a big chat's open).
struct FailureIndex<T> {
    private(set) var byConversation: [String: [T]] = [:]
    private(set) var byMessage: [String: [T]] = [:]
    let messageId: (T) -> String
    let key: (T) -> String
    init(messageId: @escaping (T) -> String, key: @escaping (T) -> String) { self.messageId = messageId; self.key = key }
    func forMessage(_ id: String) -> [T] { byMessage[id] ?? [] }
    mutating func set(_ conversationId: String, _ list: [T]) -> Bool {
        let old = byConversation[conversationId] ?? []
        if old.map(key) == list.map(key) { return false }
        if list.isEmpty { byConversation.removeValue(forKey: conversationId) } else { byConversation[conversationId] = list }
        var idx: [String: [T]] = [:]
        for l in byConversation.values { for f in l { idx[messageId(f), default: []].append(f) } }
        byMessage = idx
        return true
    }
}
