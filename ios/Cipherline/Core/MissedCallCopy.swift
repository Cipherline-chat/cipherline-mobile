import Foundation

/// The "Missed call" banner's words and identifiers (Android `IncomingCallNotifier.missed` twin). Pure, so the logic tests cover it.
enum MissedCallCopy {
    static let title = "Missed call"
    /// The caller (DM) or the group's title, or "Someone" when previews are hidden or the roster does not know the name.
    static func body(callerName: String?, named: Bool) -> String {
        guard named, let n = callerName?.trimmingCharacters(in: .whitespacesAndNewlines), !n.isEmpty else { return "Someone" }
        return n
    }
    /// One banner per call.
    static func identifier(callId: String) -> String { "missed-\(callId)" }
    /// `userInfo` key holding the chat to open on tap. Deliberately NOT `conversation_id`: the unread-banner sweeps remove banners
    /// carrying that key once nothing is unread behind it, which is always true for a missed call.
    static let openKey = "open_conversation"
    /// Delivered banners that belong to a chat that was just opened (identifier list to remove).
    static func idsToRemove(delivered: [(id: String, openConversation: String?)], opened: String) -> [String] {
        delivered.filter { $0.openConversation == opened }.map { $0.id }
    }
}
