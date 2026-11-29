import SwiftUI
import Combine
import Foundation
import UIKit

/// What a chat needs for its FIRST frame, read off the main thread before the open lands (perf-b).
/// `rows`: the newest `ThreadWindow.firstRows`, oldest first. The rest is what used to be read synchronously on the main thread in the
/// thread's `.task`s, i.e. after its first frame, while the push was already running, and decided the page's shape (composer vs the
/// read-only / no-longer-friends note, the header's presence, the typed draft).
struct ThreadSeed: @unchecked Sendable {
    let rows: [MessageFfi]
    let gates: ComposerGatesFfi
    let canStyle: Bool
    let frozen: Bool
    /// The DM's other person from the friends list (nil: not a DM, or not a friend), as `ThreadView.readPeer` reads it.
    let peer: PersonFfi?
    /// The saved draft; nil = unknown (the thread's `DraftSync` reads it, as before).
    let draft: String?
    let failedReactions: [FailedReactionFfi]
}

/// perf-b (owner 2026-11-26: "try to make stuff load instantly. don't make any animations rely on a background task"): a chat opens
/// with its rows already in `ThreadView`'s first body, so the push slides in a finished page and no read sits between the tap and the
/// first frame. Desktop's pattern (PERF-DESKTOP-PATTERNS #8, #13, #16): newest 20 rows, session caches seeded before the pane mounts,
/// prefetch on intent (desktop hover; here touch-down / rows on screen).
///
/// - `warm(conversationId:)` (Home calls it on touch-down of a row, for the rows on screen at idle, and in the open closure as a last
///   resort) reads the seed on a worker. Calling it again refreshes it; calls while a read runs are folded into it.
/// - `ThreadView.init` takes `seed(_:)` synchronously (a dictionary lookup, no core call); a miss falls back to `firstRows(_:)` in the
///   thread's `.task`, which joins a running warm or reads on a worker — never the main thread.
/// - Seeds stay current: an incoming message re-reads a cached chat that is not open (20 rows, on a worker); a closed chat leaves its
///   newest rows behind (`remember`), so opening it again is instant. Memory only, at most `capacity` chats; cleared on sign-out /
///   session end and on a memory warning. Nothing is written to disk.
enum ThreadPrefetch {
    static let capacity = 12
    private final class State: @unchecked Sendable {
        let lock = NSLock()
        var lru = PrefetchLRU<ThreadSeed>(capacity: ThreadPrefetch.capacity)
        var inFlight: [String: Task<ThreadSeed, Never>] = [:]
        var again = Set<String>()
        var open: [String: Int] = [:]
        var sub: AnyCancellable?
        var memorySub: AnyCancellable?
        var uiWarmed = false
    }
    private static let state = State()
    private static func locked<T>(_ f: (State) -> T) -> T { state.lock.lock(); defer { state.lock.unlock() }; return f(state) }

    /// Starts (or refreshes) the seed for a chat on a worker. Cheap to call often; never blocks.
    static func warm(conversationId id: String) {
        subscribeOnce()
        warmUIOnce()
        start(id)
    }

    /// perf-f: returns once a running warm of `id` has finished (at once when none runs). Never reads anything itself.
    static func ready(_ id: String) async {
        if let t = locked({ $0.inFlight[id] }) { _ = await t.value }
    }

    /// The seed for the first body, if one is ready. Main thread, no core call.
    static func seed(_ id: String) -> ThreadSeed? { locked { $0.lru.peek(id) } }

    /// The first window when `seed` missed: joins a running warm, else reads on a worker.
    static func firstRows(_ id: String) async -> [MessageFfi] {
        if let t = locked({ $0.inFlight[id] }) { return await t.value.rows }
        if let s = seed(id) { return s.rows }
        let engine = Core.shared.engine
        let rows = await engineIO { engine.messages(conversationId: id, beforeOrderAt: nil, limit: UInt32(ThreadWindow.firstRows)) }
        await warmMedia(rows)
        return rows
    }

    /// perf wiring (lane C seam): the first window's inline pictures get their encrypted thumbnails decoded into `MediaMemory` off the main
    /// thread (`MediaThumbs.warm` only hops to main to read the screen scale and then works on a detached task), so a row has its picture in
    /// its first body when the read beat the page; otherwise the row loads it itself, as before.
    private static func warmMedia(_ rows: [MessageFfi]) async {
        let ids: [String] = rows.compactMap { m in
            if let a = m.attachment, case .image = a.kind { return m.id }
            return nil
        }
        guard !ids.isEmpty else { return }
        await MainActor.run { MediaThumbs.warm(ids, scale: UIScreen.main.scale) }
    }

    /// The open thread: no background refresh while it is on screen (it reads its own rows).
    static func opened(_ id: String) { subscribeOnce(); locked { $0.open[id, default: 0] += 1 } }

    /// A thread closes: keep what it showed so the next open is instant.
    static func closed(_ id: String, seed: ThreadSeed) {
        locked { s in
            if let n = s.open[id] { if n <= 1 { s.open.removeValue(forKey: id) } else { s.open[id] = n - 1 } }
            s.lru.put(id, seed)
        }
    }

    static func clear() {
        locked { s in s.lru.clear(); s.again.removeAll() }
    }

    // MARK: worker reads

    private static func start(_ id: String) {
        let engine = Core.shared.engine
        let gen: Int? = locked { s in
            if s.inFlight[id] != nil { s.again.insert(id); return nil }
            return s.lru.begin(id)
        }
        guard let gen else { return }
        let task = Task.detached(priority: .userInitiated) { () -> ThreadSeed in
            let seed = read(engine, id)
            let rerun: Bool = locked { s in
                s.lru.put(id, seed, gen: gen)
                s.inFlight.removeValue(forKey: id)
                return s.again.remove(id) != nil
            }
            await MainActor.run { ReactionFailures.shared.set(id, seed.failedReactions) }
            await warmMedia(seed.rows)
            if rerun { start(id) }
            return seed
        }
        locked { $0.inFlight[id] = task }
    }

    /// Everything the first body needs, in one worker pass (each is a local database read; no network).
    private static func read(_ e: ClEngine, _ id: String) -> ThreadSeed {
        let rows = e.messages(conversationId: id, beforeOrderAt: nil, limit: UInt32(ThreadWindow.firstRows))
        let c = e.conversation(conversationId: id)
        var peer: PersonFfi? = nil
        if let c, c.kind == "dm", !c.isSelf, let other = c.otherUserId { peer = e.friends()?.accepted.first { $0.userId == other } }
        return ThreadSeed(rows: rows, gates: e.composerGates(conversationId: id), canStyle: e.canStyleMessages(conversationId: id),
                          frozen: e.dmFrozen(conversationId: id), peer: peer, draft: e.draftGet(conversationId: id),
                          failedReactions: e.failedReactions(conversationId: id))
    }

    /// Cached chats follow incoming messages (unless open: the thread reads its own); sign-out forgets everything.
    private static func subscribeOnce() {
        let first: Bool = locked { s in if s.sub != nil { return false }; s.sub = AnyCancellable {}; return true }
        guard first else { return }
        let sub = Core.shared.events.sink { e in
            switch e {
            case let .messagesChanged(ids):
                let stale: [String] = locked { s in ids.filter { s.lru.peek($0) != nil && s.open[$0] == nil } }
                for id in stale { start(id) }
            case .sessionEnded: clear(); ChannelSyncMemo.reset()
            default: break
            }
        }
        let mem = NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification).sink { _ in clear() }
        locked { s in s.sub = sub; s.memorySub = mem }
    }

    /// The persisted "fetched before" channel set (ChannelSyncMemo), read once on a worker.
    private static func loadChannelMemo() {
        let engine = Core.shared.engine
        Task.detached(priority: .userInitiated) {
            let v = engine.setting(key: ChannelSyncMemo.settingKey)
            await MainActor.run { ChannelSyncMemo.load(v) }
        }
    }

    // MARK: first-use costs of a chat page, paid at idle

    /// The first chat open of a launch also paid one-time costs on the main thread while the page slid in (perf audit F3): the 12
    /// bundled message fonts registered from the composer's first update (3.6 % of the open) and UIKit's first `UITextView` / TextKit
    /// stack (4.5 %). Fonts register on a background queue; a throwaway composer text view is built once on the main thread when it is idle.
    /// Called by `warm` and once after the first pushed-page host appears (PageStack); runs once per launch.
    static func warmUIOnce() {
        let first: Bool = locked { s in if s.uiWarmed { return false }; s.uiWarmed = true; return true }
        guard first else { return }
        subscribeOnce()
        loadChannelMemo()
        DispatchQueue.global(qos: .utility).async { MessageFonts.prewarm() }
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) {
            // At idle (after the launch burst and any running animation), never inside a tap's frame.
            RunLoop.main.perform(inModes: [.default]) { ComposerTextView.prewarm() }
        }
    }
}

/// `.plain` look (the label untouched) that reports touch-down: `onPress` fires when the press begins, ~100+ ms before the tap lands, which is
/// the head start `ThreadPrefetch.warm` needs for the page's rows to be in its FIRST body. A scroll cancels a press before it begins, so
/// scrolling does not warm rows.
struct PressWarmStyle: ButtonStyle {
    let onPress: () -> Void
    /// perf-f: the press ended (a tap, a cancel, or a scroll that took it over).
    var onRelease: () -> Void = {}
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.onChange(of: configuration.isPressed) { pressed in if pressed { onPress() } else { onRelease() } }
    }
}
