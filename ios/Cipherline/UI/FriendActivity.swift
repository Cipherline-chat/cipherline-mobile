import SwiftUI

// Twin of Android ui/FriendActivity.kt + AvatarDecorStore: friend activity ("Listening to" / "Watching",
// DISPLAY ONLY) and the per-person decoration look cache that ClAvatar draws from.
// iOS: written blind — not compiled.

struct Activity {
    let ffi: ListeningFfi
    var kind: String { ffi.kind }
    var source: String { ffi.source }
    var track: String { ffi.track }
    var artist: String { ffi.artist }
    var endsAt: Double { Double(ffi.endsAtMs) }
    var label: String { ffi.label }
    var line: String { ffi.line }
    var detail: String { ffi.detail }
}

/// The record store lives in the core now (cl_sync::friend_activity: the seed on every socket open,
/// the friend:listening / friend:watching events, expiry, untrusted-wire cleaning); this mirrors it
/// and re-reads on `friend_activity:changed`.
@MainActor final class FriendActivityStore: ObservableObject {
    static let shared = FriendActivityStore()
    @Published private(set) var all: [String: Activity] = [:]

    func get(_ userId: String?) -> Activity? {
        guard let userId, let a = all[userId], a.endsAt > Date().timeIntervalSince1970 * 1000 else { return nil }
        return a
    }
    func refresh() {
        var m: [String: Activity] = [:]
        for l in Core.shared.engine.listeningAll() { m[l.userId] = Activity(ffi: l) }
        all = m
    }
    /// Kept for older callers; the core handles these events now.
    func onEvent(_ name: String, _ d: [String: Any]) {}
    func seed() async { refresh() }
}

/// Decoration looks per person (friends rows, own profile, any profile opened); ClAvatar draws from it.
@MainActor final class AvatarDecorStore: ObservableObject {
    static let shared = AvatarDecorStore()
    @Published private(set) var looks: [String: CosmeticLook] = [:]
    func look(_ id: String) -> CosmeticLook? { looks[id].flatMap { $0.decoration == nil ? nil : $0 } }
    /// ios-jank: every `ClAvatar` on screen observes this store, so each write re-rendered EVERY avatar in the app. `refreshFriends()` wrote one
    /// entry per friend on every Home appear even when nothing had changed (and `removeValue` on an absent key still publishes); now a write
    /// that leaves the entry as it was publishes nothing.
    private static func signature(_ l: CosmeticLook) -> String {
        func js(_ d: [String: Any]) -> String { (try? JSONSerialization.data(withJSONObject: d, options: [.sortedKeys])).flatMap { String(data: $0, encoding: .utf8) } ?? "" }
        return [l.decoration ?? "", js(l.decoOpts), l.effect ?? "", js(l.effectOpts), l.tintHex ?? ""].joined(separator: "\u{1}")
    }
    private var signatures: [String: String] = [:]
    func put(_ id: String, _ j: [String: Any]) {
        guard !id.isEmpty else { return }
        let l = CosmeticLook(j)
        if l.decoration == nil {
            if looks[id] != nil { looks.removeValue(forKey: id); signatures.removeValue(forKey: id) }
        } else {
            let sig = Self.signature(l)
            if signatures[id] == sig, looks[id] != nil { return }
            signatures[id] = sig; looks[id] = l
        }
    }
    func refreshFriends() async {
        guard let raw = try? await Core.shared.engine.apiJson(method: "GET", path: "/friends", bodyJson: nil),
              let j = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any] else { return }
        for o in (j["accepted"] as? [[String: Any]]) ?? [] { put(o["user_id"] as? String ?? "", o) }
    }
    func refreshOwn() async {
        guard let raw = try? await Core.shared.engine.apiJson(method: "GET", path: "/auth/me", bodyJson: nil),
              let j = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any], let id = Core.shared.me else { return }
        put(id, j)
    }
    func onLive(_ name: String, _ json: String) {
        guard let d = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] else { return }
        switch name {
        case "user:cosmetics_updated": if let id = d["user_id"] as? String { put(id, d) }
        case "friend_activity:changed": FriendActivityStore.shared.refresh()
        default: break
        }
    }
}
