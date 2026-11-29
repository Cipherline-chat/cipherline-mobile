package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone

/** Where a tapped `#channel` link goes: the same open request a channel notification uses. */
object ChannelNav {
    /** The channel id of the last tapped link (so a link to a channel that is gone gets a notice). */
    @Volatile var lastTapped: String? = null
    fun open(channelId: String) { chat.cipherline.nativeapp.core.ClLog.i("ClChanNav", "tap -> open $channelId"); lastTapped = channelId; chat.cipherline.nativeapp.core.Push.openRequests.value = channelId }
}

/**
 * `#na…` at the end of the draft in a server channel: matching channels to pick (desktop's `#`
 * list, `detectChannelTrigger` + `rankChannelCandidates`, at most 10). `onPick(name, channelId, start)`.
 */
@Composable
fun ChannelRefPicker(draft: String, serverId: String, onPick: (String, String, Int) -> Unit) {
    val trig = rememberIoKeyed(draft) { Core.engine.channelTrigger(draft) } ?: return
    if (SuggestionGate.closed(draft, trig.start.toInt())) return
    val hits = rememberIoKeyed(trig.query, serverId) { Core.engine.channelCandidates(serverId, trig.query, 10u) } ?: return
    if (hits.isEmpty()) return
    val shape = RoundedCornerShape(14.dp)
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp).heightIn(max = 220.dp)
            .background(Cl.Colors.raise, shape).border(1.dp, Cl.Colors.border, shape).verticalScroll(rememberScrollState()).padding(vertical = 6.dp),
    ) {
        ClText("CHANNELS", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 14.dp, vertical = 4.dp))
        for (c in hits) {
            Row(
                Modifier.fillMaxWidth().clickable {
                    val s = trig.start.toInt()
                    SuggestionGate.picked(draft.substring(0, s.coerceIn(0, draft.length)) + "#" + c.name + " ", s, s + c.name.length + 2)
                    onPick(c.name, c.channelId, s)
                }.padding(horizontal = 14.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (c.iconEmoji != null) ClText(c.iconEmoji!!, Cl.Roles.body)
                else ClIcon(if (c.kind == "text") ClIcons.Hash else ClIcons.Speaker, 18.dp, Cl.Colors.muted)
                ClText(c.name, Cl.Roles.body, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                c.category?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary, maxLines = 1) }
            }
        }
    }
}
