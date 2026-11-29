package chat.cipherline.nativeapp.ui

/**
 * The friend pickers' search (new message, new group chat, add people to a group): desktop `AddGroupMembersPicker` /
 * `StartDMModal` — a case-insensitive "contains" on the name. Here the name is the username and the tag (`Name#0007`, so a
 * typed discriminator finds the one person); friends have no nickname or separate display name on this app.
 * Owner 2026-11-20: people already SELECTED stay in the list while you filter (desktop hides them), so a pick never seems
 * to vanish. Within each part the caller's order (alphabetical). Pure, unit-tested (FriendPickTest); twin of iOS `FriendPick`.
 */
object FriendPick {
    fun matches(query: String, names: List<String?>): Boolean {
        val q = query.trim()
        return q.isEmpty() || names.any { it != null && it.contains(q, ignoreCase = true) }
    }

    /** Matches first (so what you typed is on screen above the keyboard), then picked people who do not match. */
    fun <T> visible(items: List<T>, query: String, keep: Set<String>, id: (T) -> String, names: (T) -> List<String?>): List<T> {
        val (hit, miss) = items.partition { matches(query, names(it)) }
        return hit + miss.filter { id(it) in keep }
    }

    /** Rows that match the query (the kept selections excluded): zero = desktop's "No friends match" state. */
    fun <T> matchCount(items: List<T>, query: String, names: (T) -> List<String?>): Int = items.count { matches(query, names(it)) }

    /** Desktop wording: `No friends match "<query>"` (StartDMModal uses curly quotes and the trimmed query). */
    fun noMatch(query: String) = "No friends match “${query.trim()}”"
}
