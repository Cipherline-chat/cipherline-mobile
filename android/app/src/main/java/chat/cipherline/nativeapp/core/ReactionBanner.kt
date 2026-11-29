package chat.cipherline.nativeapp.core

/**
 * DM reaction alerts (owner 2026-11-21: in a 1:1 DM, the other person adding a reaction makes the chat unread and rings once).
 * The core builds the banner text (`Reacted 👍 to: “…”`) and the unread; these are the two small decisions the phone makes on top.
 */
object ReactionBanner {
    /** What a banner says when the Message preview setting hides content: a reaction-only update is "Reacted to a message". */
    fun hiddenBody(reactionOnly: Boolean): String = if (reactionOnly) "Reacted to a message" else "New message"

    /**
     * The conversation is open in the foreground and this update is only reactions: no banner (the rules held it with reason
     * `active_conversation`) and, because the person is looking at the chat, no unread either: read it. Messages are read by the thread
     * itself (only while it follows the bottom), so a mixed update is left alone.
     */
    fun markSeenWhenOpen(reactionOnly: Boolean, shown: Boolean, inApp: Boolean, reason: String): Boolean =
        reactionOnly && !shown && !inApp && reason == "active_conversation"
}
