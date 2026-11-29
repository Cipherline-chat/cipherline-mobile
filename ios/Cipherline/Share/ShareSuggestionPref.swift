import Foundation

/// B6 (owner decision, IOS-03): Privacy -> "Show chats in share suggestions". Default ON. Off stops every `INInteraction` donation (the share-sheet top row after a
/// send, and the incoming-message donation the notification code makes) and deletes the ones already stored (`ShareSuggestions.clear`). Pure: the app, the
/// Notification Service Extension and the Share Extension all read the same core setting through this.
enum ShareSuggestionPref {
    static let key = "privacy.share_suggestions"
    /// Anything but an explicit "false" is on (no stored value = the default, on).
    static func isOn(_ raw: String?) -> Bool { raw != "false" }
}
