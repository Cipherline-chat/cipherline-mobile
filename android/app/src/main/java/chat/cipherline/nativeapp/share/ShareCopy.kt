package chat.cipherline.nativeapp.share

/**
 * share-redo: the share sheet's words and small decisions, kept pure (no Android) so they are unit-tested (ShareCopyTest) and the iOS
 * twin (`ShareCopy.swift`) can be checked against the same cases.
 */
object ShareCopy {
    /** What one shared item is, for the summary line. */
    enum class Kind { Photo, Video, File }

    fun kindOf(mime: String): Kind = when {
        mime.startsWith("image/") -> Kind.Photo
        mime.startsWith("video/") -> Kind.Video
        else -> Kind.File
    }

    /** Same units and rounding as the chat's attachment cards (`formatBytes`). */
    fun bytes(n: Long): String = when {
        n < 1024 -> "$n B"
        n < 1024 * 1024 -> "%.1f KB".format(java.util.Locale.US, n / 1024.0)
        n < 1024L * 1024 * 1024 -> "%.1f MB".format(java.util.Locale.US, n / 1_048_576.0)
        else -> "%.2f GB".format(java.util.Locale.US, n / 1_073_741_824.0)
    }

    private fun count(n: Int, one: String, many: String) = if (n == 1) "1 $one" else "$n $many"

    /** "3 photos · 4.2 MB", "1 photo, 2 videos · 31.0 MB", "report.pdf · 120.0 KB" (one file: its name). */
    fun summary(items: List<Pair<Kind, Long>>, singleName: String? = null): String {
        if (items.isEmpty()) return ""
        val total = items.sumOf { it.second }
        if (items.size == 1 && items[0].first == Kind.File && singleName != null) return "$singleName · ${bytes(total)}"
        val photos = items.count { it.first == Kind.Photo }
        val videos = items.count { it.first == Kind.Video }
        val files = items.count { it.first == Kind.File }
        val parts = listOfNotNull(
            count(photos, "photo", "photos").takeIf { photos > 0 },
            count(videos, "video", "videos").takeIf { videos > 0 },
            count(files, "file", "files").takeIf { files > 0 },
        )
        return parts.joinToString(", ") + " · " + bytes(total)
    }

    /** The Send button: "Send" with nobody picked, else "Send to 1" … "Send to 5". */
    fun sendLabel(picked: Int): String = if (picked <= 0) "Send" else "Send to $picked"

    /** A destination's name as people read it in a sentence: channels carry their `#`. */
    fun place(title: String, channel: Boolean): String = if (channel) "#$title" else title

    /** "Sent to Ada", "Sent to Ada and #general", "Sent to Ada, Bo and 2 more". */
    fun sentTitle(names: List<String>): String = when (names.size) {
        0 -> "Sent"
        1 -> "Sent to ${names[0]}"
        2 -> "Sent to ${names[0]} and ${names[1]}"
        else -> "Sent to ${names[0]}, ${names[1]} and ${count(names.size - 2, "more", "more")}"
    }

    /** The first http(s) link in the text, for the link preview; null when there is none. */
    fun firstLink(text: String?): String? {
        if (text.isNullOrBlank()) return null
        return Regex("""https?://[^\s<>"]+""", RegexOption.IGNORE_CASE).find(text)?.value?.trimEnd('.', ',', ')', ']', '!', '?', ';', ':')
    }

    /** The link's host without `www.`, for the preview's headline. */
    fun host(link: String): String = link.substringAfter("://").substringBefore('/').substringBefore('?').substringBefore('#').removePrefix("www.").lowercase()

    /** The text is just one link (Chrome's share): the preview shows a link card, not a quote. */
    fun isJustLink(text: String?): Boolean = text != null && firstLink(text)?.let { it == text.trim() } == true

    /**
     * The message to send for a text share: the shared text, with the subject in front when the text does not already carry it
     * (apps that share "title" + "url" separately). A plain link stays a plain link.
     */
    fun sharedText(text: String?, subject: String?): String? {
        val t = text?.trim().orEmpty()
        val s = subject?.trim().orEmpty()
        return when {
            t.isEmpty() && s.isEmpty() -> null
            t.isEmpty() -> s
            s.isEmpty() || t.contains(s) || isJustLink(t) -> t
            else -> "$s\n$t"
        }
    }

    /** Where the whole share stands, from each message's status (`pending` | `retrying` | `sent` | `failed`). */
    enum class Overall { Sending, Waiting, Sent, SomeFailed }

    fun overall(statuses: Collection<String>, queueErrors: Int): Overall = when {
        statuses.any { it == "pending" } -> Overall.Sending
        statuses.any { it == "retrying" } -> Overall.Waiting
        statuses.any { it == "failed" } || queueErrors > 0 -> Overall.SomeFailed
        else -> Overall.Sent
    }

    /** One destination's line on the sending screen. */
    fun rowStatus(statuses: List<String>, progress: Float?, error: String?): String = when {
        error != null && statuses.isEmpty() -> error
        statuses.any { it == "failed" } -> "Couldn’t send"
        statuses.any { it == "pending" } && progress != null && progress < 1f -> "Uploading ${(progress * 100).toInt().coerceIn(0, 99)}%"
        statuses.any { it == "pending" } -> "Sending…"
        statuses.any { it == "retrying" } -> "Waiting for a connection…"
        error != null -> error
        else -> "Sent"
    }

    const val TITLE = "Share to Cipherline"
    const val MESSAGE_HINT = "Add a message"
    const val SEARCH_HINT = "Search chats and channels"
    const val NO_PLACES = "No chats yet. Add a friend or join a server in Cipherline, then share again."
    fun noMatch(q: String) = "Nothing matches “${q.trim()}”"
    fun tooMany(max: Int) = "You can share to up to $max chats at once."
    const val SIGNED_OUT_TITLE = "Sign in to share"
    const val SIGNED_OUT_BODY = "You’re not signed in to Cipherline on this phone. Sign in, then share again."
    const val STORAGE_TITLE = "Cipherline is locked"
    const val STORAGE_BODY = "Cipherline couldn’t open its storage. Open the app to fix it, then share again."
    const val SETUP_TITLE = "Finish setting up"
    const val SETUP_BODY = "Finish setting up Cipherline on this phone, then share again."
    const val NOTHING = "There’s nothing here Cipherline can send."
    const val OFFLINE = "You’re offline. Your messages are queued and send when you’re back online."
    const val BACKGROUND = "Finish in the background"
}
