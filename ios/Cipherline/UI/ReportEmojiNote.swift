import Foundation

/// What our team will see of one emoji / sticker of a reported message, in words (desktop `ReportEmojiPreview.tsx` `emojiNote`).
/// `state` is the core's `ReportEmojiItem.state`; a child-safety report carries no images at all.
func reportEmojiNote(source: String, state: String, isCsam: Bool) -> String {
    if source == "server" { return "Server sticker or emoji — our team sees Cipherline’s copy" }
    if isCsam { return "Personal — only its name is sent with this kind of report" }
    switch state {
    case "included": return "Personal — this picture is sent with your report"
    case "over_limit": return "Personal — over the limit for one report, only its name is sent"
    case "too_large": return "Personal — too large to send, only its name is sent"
    default: return "Personal — not on this device, only its name is sent"
    }
}
