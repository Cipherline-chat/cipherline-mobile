package chat.cipherline.nativeapp.ui

/**
 * What our team will see of one emoji / sticker of a reported message, in words (desktop `ReportEmojiPreview.tsx` `emojiNote`).
 * `state` is the core's `ReportEmojiItem.state`; a child-safety report carries no images at all.
 */
internal fun reportEmojiNote(source: String, state: String, isCsam: Boolean): String {
    if (source == "server") return "Server sticker or emoji — our team sees Cipherline’s copy"
    if (isCsam) return "Personal — only its name is sent with this kind of report"
    return when (state) {
        "included" -> "Personal — this picture is sent with your report"
        "over_limit" -> "Personal — over the limit for one report, only its name is sent"
        "too_large" -> "Personal — too large to send, only its name is sent"
        else -> "Personal — not on this device, only its name is sent"
    }
}
