import SwiftUI
import UIKit

/// A custom-status emoji that is one of the user's "My Emojis" (desktop `utils/personalEmoji/statusEmoji.ts` +
/// `personalStatusEmoji.ts`) — the twin of Android `ui/StatusEmoji.kt`. The server stores only the reference
/// `cl:p_<32 hex>`; the picture lives on devices (the owner's library, each friend's received cache, filled by the
/// owner's client end-to-end encrypted — the core's `shareKeepsakeEmoji`). A viewer without the bytes sees the text and no
/// emoji; the raw reference is never shown. iOS: written blind — it has not been built or run.
enum StatusEmoji {
    static func personalId(_ v: String?) -> String? {
        guard let v, v.hasPrefix("cl:p_") else { return nil }
        let id = String(v.dropFirst(3))
        return id.count == 34 && id.dropFirst(2).allSatisfy({ $0.isNumber || ("a"..."f").contains($0) }) ? id : nil
    }
    static func unicodeOnly(_ v: String?) -> String? { guard let v, !v.trimmingCharacters(in: .whitespaces).isEmpty, !v.hasPrefix("cl:") else { return nil }; return v }
    /// `cl:<id>` for a "My Emojis" picker token `<:name:p_…>`, else nil.
    static func ref(ofToken t: String) -> String? { PersonalEmojis.parseToken(t).flatMap { $0.1.hasPrefix("p_") ? "cl:\($0.1)" : nil } }
    /// Unicode emoji + text, never a `cl:` reference.
    static func plain(_ emoji: String?, _ text: String?) -> String? {
        let s = [unicodeOnly(emoji), (text?.isEmpty == false ? text : nil)].compactMap { $0 }.joined(separator: " ")
        return s.isEmpty ? nil : s
    }
    /// Only PNG / WebP / GIF may be a status.
    static let mimes: Set<String> = ["image/webp", "image/png", "image/gif"]
}

/// The one place a status is drawn: custom emoji (a personal one as its image when this device holds it) + text, else `fallback`.
struct StatusLine<Label: View>: View {
    let emoji: String?
    let text: String?
    let fallback: String?
    let size: CGFloat
    @ViewBuilder let draw: (String) -> Label
    @State private var has = false
    @State private var version = 0
    var body: some View {
        let pid = StatusEmoji.personalId(emoji)
        let body = StatusEmoji.plain(pid != nil ? nil : emoji, text)
        Group {
            if let pid, has {
                HStack(spacing: 4) {
                    PersonalEmojiImage(id: pid, name: "status", size: size).accessibilityHidden(true)
                    if let body { draw(body) }
                }
            } else if let shown = body ?? fallback { draw(shown) }
        }
        .task(id: "\(pid ?? "")#\(version)") {
            guard let pid else { has = false; return }
            has = await Task.detached { PersonalEmojis.bytes(pid) != nil }.value
        }
        .onReceive(Core.shared.events) { e in
            if !has, pid != nil { if case .ownDataChanged = e { version += 1 }; if case .messagesChanged = e { version += 1 } }
        }
    }
}

/// Hands the picture behind a "My Emojis" status to the friends who lack it (desktop `useStatusEmojiShare`); idempotent.
enum StatusEmojiShare {
    static func refresh() async {
        let e = OwnStatus.shared.value.emoji
        guard let id = StatusEmoji.personalId(e) else { return }
        _ = await Task.detached { Core.shared.engine.shareKeepsakeEmoji(emojiId: id) }.value
    }
}
