import SwiftUI
import UIKit

/// Desktop `utils/profileCache.ts` (SOC-058) — twin of Android `ui/ProfileCache.kt`: a session cache + bounded prefetch for the
/// profile page. A re-open paints from the last answer at once (stale-while-revalidate; re-fetched only when older than `freshMs`);
/// a press or menu opening prefetches the person, at most one per 2.5 s so a list can never spend the shared request budget.
/// Memory first; per viewer (cleared on an account switch). ui-4: a miss falls back to the card the CORE stored on the last
/// fetch (`profileCached`, encrypted store, bio and presence stripped) so name / Pro / level / badges paint with the card;
/// `fetch` revalidates with ONE request (profile + raw card). iOS: written blind — not built or run.
@MainActor final class ProfileCache {
    static let shared = ProfileCache()
    struct Entry { let profile: UserProfileFfi; let extra: [String: Any]?; let at: Date }
    static let freshMs = 20_000.0
    private var map: [String: Entry] = [:]
    private var order: [String] = []
    private var inflight = Set<String>()
    private var lastPrefetch = Date.distantPast

    func peek(_ id: String) -> Entry? {
        if let e = map[id] { return e }
        // The stored card: `at` = distant past, so it is never "fresh" and always revalidated.
        guard let c = Core.shared.engine.profileCached(userId: id) else { return nil }
        let x = (try? JSONSerialization.jsonObject(with: Data(c.rawJson.utf8))) as? [String: Any]
        let e = Entry(profile: c.profile, extra: x, at: .distantPast)
        map[id] = e
        return e
    }

    /// Profile + raw card in one request (the core stores it for next time).
    func fetch(_ id: String) async -> Entry? {
        guard let c = try? await Core.shared.engine.profileWithCard(userId: id) else { return nil }
        let x = (try? JSONSerialization.jsonObject(with: Data(c.rawJson.utf8))) as? [String: Any]
        put(id, c.profile, x)
        return map[id]
    }
    func fresh(_ e: Entry?) -> Bool { e.map { Date().timeIntervalSince($0.at) * 1000 < Self.freshMs } ?? false }
    func put(_ id: String, _ p: UserProfileFfi, _ x: [String: Any]?) {
        map[id] = Entry(profile: p, extra: x ?? map[id]?.extra, at: Date())
        order.removeAll { $0 == id }; order.append(id)
        while order.count > 40 { map.removeValue(forKey: order.removeFirst()) }
    }
    func clear() { map = [:]; order = []; inflight = [] }

    func prefetch(_ id: String, immediate: Bool = false) async {
        if fresh(map[id]) || inflight.contains(id) { return }
        if !immediate && Date().timeIntervalSince(lastPrefetch) < 2.5 { return }
        lastPrefetch = Date(); inflight.insert(id)
        defer { inflight.remove(id) }
        guard let p = await fetch(id)?.profile else { return }
        if let b = p.bannerId { _ = await Core.shared.engine.profileImage(attachmentId: b) }
    }
}
