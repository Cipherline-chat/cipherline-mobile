import Foundation

/// The friend pickers' search (new message, new group chat, add people to a group): desktop `AddGroupMembersPicker` / `StartDMModal`,
/// a case-insensitive "contains" on the name. Here: the username and the tag (`Name#0007`); friends have no nickname / display name here.
/// Owner 2026-11-20: people already SELECTED stay listed while you filter (desktop hides them). Pure (CipherlineLogicTests
/// `FriendPickTests`); twin of Android `FriendPick`.
enum FriendPick {
    static func matches(_ query: String, _ names: [String?]) -> Bool {
        let q = query.trimmingCharacters(in: .whitespaces)
        return q.isEmpty || names.contains { $0?.range(of: q, options: .caseInsensitive) != nil }
    }
    static func visible<T>(_ items: [T], query: String, keep: Set<String>, id: (T) -> String, names: (T) -> [String?]) -> [T] {
        // Matches first (what you typed is on screen above the keyboard), then picked people who do not match.
        items.filter { matches(query, names($0)) } + items.filter { !matches(query, names($0)) && keep.contains(id($0)) }
    }
    static func matchCount<T>(_ items: [T], query: String, names: (T) -> [String?]) -> Int { items.filter { matches(query, names($0)) }.count }
    /// Desktop wording: `No friends match "<query>"` (curly quotes, trimmed query).
    static func noMatch(_ query: String) -> String { "No friends match \u{201C}\(query.trimmingCharacters(in: .whitespaces))\u{201D}" }
}
