package chat.cipherline.nativeapp.ui

/**
 * notif-back: what opening a text channel "from outside" (a tapped notification / in-app banner, or a `#channel` link) does to the
 * navigation underneath it. Pure, so the decision is unit-tested.
 *
 * - [stack]: a banner tapped while another channel is on screen stacks over it (Back returns to that channel first).
 * - [selectServer]: otherwise Back must land on the OPENED channel's server, so that server becomes the selected one
 *   (as if its rail tile was tapped) before the channel pushes. It is a state write, never an extra animation.
 * - [jumpToServers]: bring the Servers tab up under the channel when the selection changed (or a link replaced a channel).
 */
object ChannelOpenPlan {
    data class Plan(val stack: Boolean, val selectServer: Boolean, val jumpToServers: Boolean)

    fun plan(fromChannelId: String?, targetChannelId: String, conversationOpen: Boolean, settingsOpen: Boolean, viaLink: Boolean, selectedServerId: String?, targetServerId: String): Plan {
        val replacing = fromChannelId != null && fromChannelId != targetChannelId && !conversationOpen && !settingsOpen
        val stack = replacing && !viaLink
        if (stack) return Plan(stack = true, selectServer = false, jumpToServers = false)
        val differs = selectedServerId != targetServerId
        val jump = differs || (replacing && viaLink)
        return Plan(stack = false, selectServer = jump, jumpToServers = jump)
    }
}
