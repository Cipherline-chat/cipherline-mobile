import Foundation

/// scroll-perf (iOS twin of the Android `ui/RowFacts.kt`): the pure, text-only answers a message row asks the core for - the long-message preview, the emoji-only
/// scale, the message style, link and emoji ranges - cached by their input. A row's `body` is re-evaluated whenever anything in the thread changes (a typing
/// line, a read receipt, an arrival), and each evaluation made 5-8 UniFFI calls on the main thread: each one lowers the string into a Rust buffer, parses it and lifts the
/// answer. Every function here is a pure function of its argument, so a cache hit returns exactly what the call would have.
enum RowFacts {
    private final class Lru<V> {
        private struct Box { let v: V }
        private var map: [String: Box] = [:]
        private var order: [String] = []   // oldest first; a hit moves the key to the end
        private let max: Int
        private let lock = NSLock()
        init(_ max: Int) { self.max = max }
        func get(_ key: String, _ compute: () -> V) -> V {
            lock.lock()
            if let b = map[key] {
                if order.last != key, let i = order.lastIndex(of: key) { order.remove(at: i); order.append(key) }
                lock.unlock(); return b.v
            }
            lock.unlock()
            let v = compute()
            lock.lock(); defer { lock.unlock() }
            if map[key] == nil { order.append(key) }
            map[key] = Box(v: v)
            while order.count > max { map[order.removeFirst()] = nil }
            return v
        }
        func peek(_ key: String) -> V? { lock.lock(); defer { lock.unlock() }; return map[key]?.v }
        func put(_ key: String, _ v: V) {
            lock.lock(); defer { lock.unlock() }
            if map[key] == nil { order.append(key) }
            map[key] = Box(v: v)
            while order.count > max { map[order.removeFirst()] = nil }
        }
    }

    private static let long = Lru<LongMessageFfi?>(1500)
    private static let jumbo = Lru<Float>(2500)
    private static let style = Lru<MessageStyleFfi>(1500)
    private static let links = Lru<[LinkRangeFfi]>(2500)
    private static let spans = Lru<[LinkRangeFfi]>(2500)

    static func longOf(_ raw: String) -> LongMessageFfi? { long.get(raw) { longMessage(text: raw) } }
    /// The emoji-only scale (1 = ordinary text).
    static func jumboScale(_ raw: String) -> Float { jumbo.get(raw) { emojiJumboScale(raw: raw) } }
    static func styleOf(_ contentJson: String) -> MessageStyleFfi { style.get(contentJson) { messageStyle(contentJson: contentJson) } }
    static func linksIn(_ text: String) -> [LinkRangeFfi] { links.get(text) { findLinks(text: text) } }
    static func spansIn(_ text: String) -> [LinkRangeFfi] { spans.get(text) { emojiSpans(text: text) } }

    // "Does this message ping me": a channel's answer reads live state (roles, keywords), so it is only trusted for a few seconds.
    private struct Ping { let at: TimeInterval; let v: Bool }
    private static let pings = Lru<Ping>(1500)
    private static let pingTTL: TimeInterval = 15

    /// A DM's rule is plain substring tests (`cl_sync::text::mentions_me`), done here without a core call; a channel's answer comes from `compute` and is reused for 15 s.
    static func pinged(id: String, raw: String, serverId: String?, me: String, compute: () -> Bool) -> Bool {
        guard serverId != nil else {
            // ios-jank: three Foundation substring searches over the whole text, per row, on every thread body (each keystroke). The answer is a pure function of (text, me): kept without a TTL.
            let k = "dm:\(me):\(id):\(raw.hashValue)"
            if let p = pings.peek(k) { return p.v }
            let v = raw.contains("@everyone") || raw.contains("@here") || raw.contains("<@u:\(me):")
            pings.put(k, Ping(at: 0, v: v))
            return v
        }
        let key = "\(id):\(raw.hashValue)"
        let now = ProcessInfo.processInfo.systemUptime
        if let p = pings.peek(key), now - p.at <= pingTTL { return p.v }
        let v = compute()
        pings.put(key, Ping(at: now, v: v))
        return v
    }
}
