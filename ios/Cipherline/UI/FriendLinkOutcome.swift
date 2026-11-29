import Foundation

// Pure decision for a friend-link lookup reply (no app dependencies: compiled into CipherlineLogicTests too).

enum FriendLinkOutcome: Equatable {
    case open(userId: String, isSelf: Bool)
    /// 404, malformed, endpoint missing on an older API, offline: one gentle line for all of them.
    case noMatch

    static let noMatchLine = "That link doesn’t match an account."

    /// Pure (unit-tested): the API reply body (nil = the call failed) → what to do.
    static func from(reply: String?) -> FriendLinkOutcome {
        guard let reply, let data = reply.data(using: .utf8),
              let o = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let id = o["user_id"] as? String, !id.isEmpty else { return .noMatch }
        return .open(userId: id, isSelf: (o["is_self"] as? Bool) ?? false)
    }
}
