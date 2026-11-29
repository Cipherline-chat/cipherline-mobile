import Foundation

/// share-redo: the share sheet's words and small decisions, pure (no UIKit) so CipherlineLogicTests pin them. Twin of Android
/// `share/ShareCopy.kt`: same strings, same cases (ShareCopyTests mirrors ShareCopyTest).
enum ShareCopy {
    /// What one shared item is, for the summary line.
    enum Kind: Equatable { case photo, video, file }

    static func kind(ofMime mime: String) -> Kind {
        if mime.hasPrefix("image/") { return .photo }
        if mime.hasPrefix("video/") { return .video }
        return .file
    }

    /// Same units and rounding as the chat's attachment cards.
    static func bytes(_ n: Int64) -> String {
        if n < 1024 { return "\(n) B" }
        if n < 1024 * 1024 { return String(format: "%.1f KB", Double(n) / 1024) }
        if n < 1024 * 1024 * 1024 { return String(format: "%.1f MB", Double(n) / 1_048_576) }
        return String(format: "%.2f GB", Double(n) / 1_073_741_824)
    }

    private static func count(_ n: Int, _ one: String, _ many: String) -> String { n == 1 ? "1 \(one)" : "\(n) \(many)" }

    /// "3 photos · 4.2 MB", "1 photo, 2 videos · 31.0 MB", "report.pdf · 120.0 KB" (one file: its name).
    static func summary(_ items: [(Kind, Int64)], singleName: String? = nil) -> String {
        guard !items.isEmpty else { return "" }
        let total = items.reduce(Int64(0)) { $0 + $1.1 }
        if items.count == 1, items[0].0 == .file, let singleName { return "\(singleName) · \(bytes(total))" }
        let photos = items.filter { $0.0 == .photo }.count
        let videos = items.filter { $0.0 == .video }.count
        let files = items.filter { $0.0 == .file }.count
        var parts: [String] = []
        if photos > 0 { parts.append(count(photos, "photo", "photos")) }
        if videos > 0 { parts.append(count(videos, "video", "videos")) }
        if files > 0 { parts.append(count(files, "file", "files")) }
        return parts.joined(separator: ", ") + " · " + bytes(total)
    }

    /// The Send button: "Send" with nobody picked, else "Send to 1" … "Send to 5".
    static func sendLabel(_ picked: Int) -> String { picked <= 0 ? "Send" : "Send to \(picked)" }

    /// A destination's name as people read it in a sentence: channels carry their `#`.
    static func place(_ title: String, channel: Bool) -> String { channel ? "#\(title)" : title }

    /// "Sent to Ada", "Sent to Ada and #general", "Sent to Ada, Bo and 2 more".
    static func sentTitle(_ names: [String]) -> String {
        switch names.count {
        case 0: return "Sent"
        case 1: return "Sent to \(names[0])"
        case 2: return "Sent to \(names[0]) and \(names[1])"
        default: return "Sent to \(names[0]), \(names[1]) and \(count(names.count - 2, "more", "more"))"
        }
    }

    /// The first http(s) link in the text, for the link preview; nil when there is none.
    static func firstLink(_ text: String?) -> String? {
        guard let text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        guard let r = text.range(of: #"https?://[^\s<>"]+"#, options: [.regularExpression, .caseInsensitive]) else { return nil }
        var s = String(text[r])
        while let last = s.last, ".,)]!?;:".contains(last) { s.removeLast() }
        return s
    }

    /// The link's host without `www.`, for the preview's headline.
    static func host(_ link: String) -> String {
        var s = link
        if let r = s.range(of: "://") { s = String(s[r.upperBound...]) }
        for sep in ["/", "?", "#"] { if let r = s.range(of: sep) { s = String(s[..<r.lowerBound]) } }
        if s.lowercased().hasPrefix("www.") { s = String(s.dropFirst(4)) }
        return s.lowercased()
    }

    /// The text is just one link (Safari's share): the preview shows a link card, not a quote.
    static func isJustLink(_ text: String?) -> Bool {
        guard let text, let l = firstLink(text) else { return false }
        return l == text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// The message to send for a text share: the shared text, with the subject in front when the text does not already carry it.
    static func sharedText(_ text: String?, subject: String?) -> String? {
        let t = (text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let s = (subject ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if t.isEmpty && s.isEmpty { return nil }
        if t.isEmpty { return s }
        if s.isEmpty || t.contains(s) || isJustLink(t) { return t }
        return "\(s)\n\(t)"
    }

    /// Where the whole share stands, from each message's status (`pending` | `retrying` | `sent` | `failed`).
    enum Overall: Equatable { case sending, waiting, sent, someFailed }

    static func overall(_ statuses: [String], queueErrors: Int) -> Overall {
        if statuses.contains("pending") { return .sending }
        if statuses.contains("retrying") { return .waiting }
        if statuses.contains("failed") || queueErrors > 0 { return .someFailed }
        return .sent
    }

    /// One destination's line on the sending screen.
    static func rowStatus(_ statuses: [String], progress: Float?, error: String?) -> String {
        if let error, statuses.isEmpty { return error }
        if statuses.contains("failed") { return "Couldn’t send" }
        if statuses.contains("pending"), let p = progress, p < 1 { return "Uploading \(min(max(Int(p * 100), 0), 99))%" }
        if statuses.contains("pending") { return "Sending…" }
        if statuses.contains("retrying") { return "Waiting for a connection…" }
        if let error { return error }
        return "Sent"
    }

    static let title = "Share to Cipherline"
    static let messageHint = "Add a message"
    static let searchHint = "Search chats and channels"
    static let noPlaces = "No chats yet. Add a friend or join a server in Cipherline, then share again."
    static func noMatch(_ q: String) -> String { "Nothing matches “\(q.trimmingCharacters(in: .whitespaces))”" }
    static func tooMany(_ max: Int) -> String { "You can share to up to \(max) chats at once." }
    static let signedOutTitle = "Sign in to share"
    static let signedOutBody = "You’re not signed in to Cipherline on this phone. Sign in, then share again."
    static let storageTitle = "Cipherline is locked"
    static let storageBody = "Cipherline couldn’t open its storage. Open the app to fix it, then share again."
    static let setupTitle = "Finish setting up"
    static let setupBody = "Finish setting up Cipherline on this phone, then share again."
    static let nothing = "There’s nothing here Cipherline can send."
    static let offline = "You’re offline. Your messages are queued and send when you’re back online."
    static let background = "Finish in the background"

    // iOS only: the Share Extension's own states.
    static let lockedTitle = "Cipherline is locked"
    static let lockedBody = "Your Cipherline Screen Lock is on. Unlock to share."
    static let lockedOpenBody = "Your Cipherline Screen Lock is on. Open Cipherline to unlock it, then share again."
    /// Files this big are handed to the app (an extension has ~120 MB of memory; an upload holds a few copies of the file).
    static let inlineFileLimit: Int64 = 20 * 1024 * 1024
    static let backgroundTitle = "Sending in the background"
    static let backgroundBody = "Big files finish sending from Cipherline itself. They go out the next time Cipherline is open."

    /// The extension hands the whole share to the app when any file is too big to upload inside it (keeps each chat's order).
    static func needsApp(_ sizes: [Int64]) -> Bool { sizes.contains { $0 > inlineFileLimit } }
}
