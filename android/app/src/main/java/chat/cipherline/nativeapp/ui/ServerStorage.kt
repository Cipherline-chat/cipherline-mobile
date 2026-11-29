package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ServerFfi
import uniffi.cl_ffi.StorageDetailFfi
import uniffi.cl_ffi.StorageGraceFfi

// Server Settings → Storage (desktop ServerStoragePanel + ServerStorageGracePanel). Core:
// `cl-sync/src/server_storage.rs`. The API enforces every limit; this page only explains it.

private fun fillColor(f: String): Color = when (f) { "red" -> Cl.Colors.flash; "amber" -> Cl.Colors.glow; else -> Cl.Colors.lume }
private fun toneColor(t: String): Color = when (t) { "red" -> Cl.Colors.flash; "amber" -> Cl.Colors.glow; "ok" -> Cl.Colors.ok; "neutral" -> Cl.Colors.muted; else -> Cl.Colors.lume }

@Composable
private fun Bar(pct: Int, color: Color, height: Int = 8, track: Color = Cl.Colors.surface) {
    Box(Modifier.fillMaxWidth().height(height.dp).clip(RoundedCornerShape(50)).background(track)) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(pct.coerceIn(0, 100) / 100f).background(color))
    }
}

@Composable
fun ServerStorageTab(server: ServerFfi, onOpenEmojis: () -> Unit) {
    var detail by remember(server.serverId) { mutableStateOf<StorageDetailFfi?>(null) }
    var error by remember(server.serverId) { mutableStateOf<String?>(null) }
    var tick by remember { mutableStateOf(0) }
    LaunchedEffect(server.serverId, tick) {
        error = null
        runCatching { withContext(Dispatchers.IO) { Core.engine.serverStorageDetail(server.serverId) } }
            .onSuccess { detail = it }.onFailure { error = it.adminMessage("Failed to load storage") }
    }
    // A `server:storage_status_changed` push (or any server change) refreshes the numbers.
    LaunchedEffect(server.serverId) {
        Core.events.collect { if (it is uniffi.cl_ffi.EngineEventFfi.ServersChanged && detail != null) { runCatching { withContext(Dispatchers.IO) { Core.engine.serverStorageDetail(server.serverId) } }.onSuccess { d -> detail = d } } }
    }
    val d = detail
    AdminPage {
        when {
            d == null && error == null -> {
                Box(Modifier.fillMaxWidth().height(8.dp).clip(RoundedCornerShape(50)).background(Cl.Colors.surface))
                ClText("Loading storage…", Cl.Roles.caption, ClTone.Tertiary)
            }
            d == null -> {
                ClText(error ?: "Storage unavailable", Cl.Roles.bodySm, ClTone.Tertiary)
                ClButton("Try again", { tick++ }, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
            }
            else -> StorageBody(server, d, onOpenEmojis)
        }
    }
}

@Composable
private fun StorageBody(server: ServerFfi, d: StorageDetailFfi, onOpenEmojis: () -> Unit) {
    d.grace?.let { GraceCard(server, it, onOpenEmojis) }
    AdminCard("Server Storage") {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            ClText("${d.used} of ${d.limit}", Cl.Roles.bodyStrong)
            ClText("${d.pct}% used", Cl.Roles.caption, ClTone.Tertiary)
        }
        Bar(d.pct.toInt(), fillColor(d.fill))
        ClText("Tier: ${d.tierLabel}", Cl.Roles.caption, ClTone.Secondary)
        if (d.hasSplit) {
            ClText("Saved messages ${d.saves} · Custom emojis ${d.emojis}", Cl.Roles.caption, ClTone.Tertiary)
        }
        if (d.warning.isNotEmpty()) Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
            ClIcon(ClIcons.Warning, 16.dp, Cl.Colors.glow)
            Box(Modifier.weight(1f)) { ClText(d.warning, Cl.Roles.caption, ClTone.Secondary) }
        }
    }
    var showTiers by remember { mutableStateOf(false) }
    AdminCard("Storage tiers") {
        // srv-settings: the explanation reads full width; the tier table opens from its own row under it (an (i) floated
        // beside the paragraph's middle line and was the only way in).
        ClText(d.tierNote, Cl.Roles.caption, ClTone.Tertiary)
        val chev by androidx.compose.animation.core.animateFloatAsState(if (showTiers) 180f else 0f, label = "tiers")
        Row(Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).clickable { showTiers = !showTiers }.semantics { stateDescription = if (showTiers) "Expanded" else "Collapsed" },
            verticalAlignment = Alignment.CenterVertically) {
            ClText(if (showTiers) "Hide the tiers" else "See every tier", Cl.Roles.label, ClTone.Accent, modifier = Modifier.weight(1f))
            ClIcon(ClIcons.ChevronDown, 14.dp, Cl.Colors.lume, modifier = Modifier.rotate(chev))
        }
        if (showTiers) {
            d.tiers.forEach { t ->
                Row(Modifier.fillMaxWidth().background(if (t.current) Cl.Colors.lumeTint else Color.Transparent, RoundedCornerShape(8.dp)).padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(Modifier.size(16.dp), contentAlignment = Alignment.Center) {
                        if (t.current) ClIcon(ClIcons.Check, 14.dp, Cl.Colors.lume)
                        else Box(Modifier.size(6.dp).clip(RoundedCornerShape(50)).background(if (t.unlocked) Cl.Colors.muted else Cl.Colors.faint))
                    }
                    ClText(t.label, if (t.current) Cl.Roles.bodyStrong else Cl.Roles.bodySm, if (t.current) ClTone.Body else ClTone.Tertiary, modifier = Modifier.weight(1f))
                    ClText(t.quota, if (t.current) Cl.Roles.bodyStrong else Cl.Roles.bodySm, if (t.current) ClTone.Body else ClTone.Tertiary)
                }
            }
            ClText("Your server has ${d.memberCount} member${if (d.memberCount == 1uL) "" else "s"}.", Cl.Roles.caption, ClTone.Tertiary)
        }
    }
    if (d.channels.isNotEmpty()) AdminCard("By channel") {
        d.channels.forEach { c ->
            var open by remember(c.channelId) { mutableStateOf(false) }
            Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).border(1.dp, Cl.Colors.surface, RoundedCornerShape(10.dp))) {
                Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable { open = !open }.padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.Hash, 14.dp, Cl.Colors.faint)
                    ClText(c.name, Cl.Roles.bodyStrong, modifier = Modifier.weight(1f))
                    ClText(c.savesLabel, Cl.Roles.caption, ClTone.Tertiary)
                    ClText(c.total, Cl.Roles.caption, ClTone.Secondary)
                }
                if (open) Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Bar(c.pct.toInt(), Cl.Colors.glow, 4)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Column(Modifier.weight(1f).background(Cl.Colors.surface, RoundedCornerShape(8.dp)).padding(8.dp)) {
                            ClText("Messages", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
                            ClText(c.messages, Cl.Roles.bodyStrong)
                            ClText(c.textSaves, Cl.Roles.caption, ClTone.Tertiary)
                        }
                        Column(Modifier.weight(1f).background(Cl.Colors.surface, RoundedCornerShape(8.dp)).padding(8.dp)) {
                            ClText("Attachments", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
                            ClText(c.attachments, Cl.Roles.bodyStrong)
                            ClText(c.files, Cl.Roles.caption, ClTone.Tertiary)
                        }
                    }
                    ClText("To free space, open the channel and long-press messages to remove server saves individually.", Cl.Roles.caption, ClTone.Tertiary)
                }
            }
        }
    }
    if (d.empty) ClText("No server saves yet. Long-press a channel message and choose “Save to server” to keep it permanently.", Cl.Roles.bodySm, ClTone.Tertiary, modifier = Modifier.padding(vertical = 6.dp))
}

@Composable
private fun GraceCard(server: ServerFfi, g: StorageGraceFfi, onOpenEmojis: () -> Unit) {
    val tone = toneColor(g.tone)
    var info by remember { mutableStateOf(false) }
    var transfer by remember { mutableStateOf(false) }
    val ctx = androidx.compose.ui.platform.LocalContext.current
    Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(14.dp)).border(1.dp, tone.copy(alpha = 0.55f), RoundedCornerShape(14.dp)).padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
            ClIcon(ClIcons.Storage, 18.dp, tone)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                if (g.headline.isNotEmpty()) {
                    ClText(g.headline, Cl.Roles.bodyStrong)
                    if (g.until.isNotEmpty()) ClText(g.until, Cl.Roles.caption, ClTone.Tertiary)
                }
                if (g.lead.isNotEmpty()) ClText(g.lead, Cl.Roles.bodyStrong)
                ClText(g.text, Cl.Roles.bodySm, ClTone.Secondary)
            }
        }
        if (g.usageLine.isNotEmpty()) Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Bar(g.fitPct.toInt(), Cl.Colors.lume, 6, Cl.Colors.flash.copy(alpha = 0.35f))
            ClText(g.usageLine, Cl.Roles.caption, ClTone.Tertiary)
        }
        if (g.actions.isNotEmpty() || g.canFreeSpace) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            g.actions.filter { StorePolicy.allowsAction(it) }.forEachIndexed { i, a ->
                if (a == "transfer" && g.noProMembers) ClText("No members have Pro yet", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 8.dp))
                else ClButton(when (a) { "keep_pro" -> "Keep Pro"; "resubscribe" -> "Subscribe again"; "transfer" -> "Transfer ownership"; else -> "Learn more" }, {
                    when (a) { "transfer" -> transfer = true; "learn_more" -> info = !info; else -> openExternalLink(ctx, "https://cipherline.chat/account") }
                }, size = ClButtonSize.Sm, variant = if (i == 0 && a != "learn_more") (if (g.tone == "red") ClButtonVariant.Danger else ClButtonVariant.Primary) else ClButtonVariant.Ghost)
            }
            if (g.canFreeSpace) ClButton("Manage emojis", onOpenEmojis, size = ClButtonSize.Sm, variant = ClButtonVariant.Ghost)
        }
        if (g.canFreeSpace) ClText("To free space, remove custom emojis, or unsave messages from their channel (long-press a message). The breakdown below shows where the space goes.", Cl.Roles.caption, ClTone.Tertiary)
        if (info) ClText("A server's saved storage is capped by its owner's plan: 25 MB for a free owner. Over that, the server has 60 days to move to a Pro owner, have its owner resubscribe, or free space — nothing is removed or added during that time. At the deadline the oldest custom emojis go first, then the oldest saved messages, until it is back to 25 MB. Ordinary messages aren't affected.", Cl.Roles.caption, ClTone.Tertiary)
    }
    if (transfer) TransferServerDialog(server, { transfer = false }) { transfer = false }
}
