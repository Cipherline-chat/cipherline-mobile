import Foundation

/// notif-back: what opening a text channel "from outside" (a tapped notification / in-app banner, or a `#channel` link) does to the
/// navigation underneath it. Pure, so the decision is unit-tested (mirrors Android `ui/ChannelOpenPlan.kt`).
/// - `stack`: a banner tapped while another channel is on screen stacks over it (Back returns to that channel first).
/// - `selectServer`: otherwise Back must land on the OPENED channel's server, so that server becomes the selected one
///   (as if its rail tile was tapped) before the channel pushes: a state write, never an extra animation.
/// - `jumpToServers`: bring the Servers tab up under the channel when the selection changed (or a link replaced a channel).
enum ChannelOpenPlan {
    struct Plan: Equatable { let stack: Bool; let selectServer: Bool; let jumpToServers: Bool }

    static func plan(fromChannelId: String?, targetChannelId: String, conversationOpen: Bool, settingsOpen: Bool, viaLink: Bool, selectedServerId: String?, targetServerId: String) -> Plan {
        let replacing = fromChannelId != nil && fromChannelId != targetChannelId && !conversationOpen && !settingsOpen
        if replacing && !viaLink { return Plan(stack: true, selectServer: false, jumpToServers: false) }
        let jump = selectedServerId != targetServerId || (replacing && viaLink)
        return Plan(stack: false, selectServer: jump, jumpToServers: jump)
    }
}
