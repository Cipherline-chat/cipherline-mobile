import Foundation

/// The words of a friend-request / friend-accepted banner (Android `Push.postFriendBanners` is the reference: same copy,
/// same keys). Pure, so the logic tests can pin it. `named` = the Message preview setting is not "hidden" and the phone
/// is not locked with Hide content on.
enum FriendNoticeCopy {
    enum Kind { case request, accepted }

    /// The alert key handed to `notifAlert`: one per person per kind.
    static func key(_ kind: Kind, userId: String) -> String {
        switch kind { case .request: return "friend:\(userId)"; case .accepted: return "friend-accepted:\(userId)" }
    }
    static func title(_ kind: Kind) -> String {
        switch kind { case .request: return "Friend request"; case .accepted: return "Friend request accepted" }
    }
    static func body(_ kind: Kind, username: String, named: Bool) -> String {
        switch kind {
        case .request: return named ? "\(username) sent you a friend request" : "You have a new friend request"
        case .accepted: return named ? "\(username) accepted your friend request" : "Someone accepted your friend request"
        }
    }
    /// Lock-screen stand-in when the content must stay private.
    static func publicBody(_ kind: Kind) -> String { title(kind) }
    /// A request that was answered (here or on another device) no longer needs its delivered banner.
    static func staleRequestKeys(delivered: [String], incoming: Set<String>) -> [String] {
        delivered.filter { $0.hasPrefix("friend:") && !incoming.contains(String($0.dropFirst("friend:".count))) }
    }
}
