package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSearchField
import chat.cipherline.nativeapp.design.ClSheetIf
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdPickerField
import uniffi.cl_ffi.ChannelFfi
import uniffi.cl_ffi.ServerLayoutFfi

// srv-settings #161: a server setting that names ONE channel (the system-messages channel) used to list every
// channel of the server inline — hundreds of rows in a big server. It is now a compact field showing the current
// channel; a tap opens a searchable picker grouped by category in the channel list's order (top-level channels,
// then each category, then its sub-categories as "Parent › Sub"), a LazyColumn so 500+ channels stay instant.

/** One picker section: a category label (null = the channels above every category) and its channels in order. */
internal data class ChannelPickGroup(val key: String, val label: String?, val channels: List<ChannelFfi>)

/** The channels of [layout] that pass [filter], grouped and ordered as the channel list shows them. Pure (unit-tested). */
internal fun channelPickGroups(layout: ServerLayoutFfi?, filter: (ChannelFfi) -> Boolean): List<ChannelPickGroup> {
    val l = layout ?: return emptyList()
    val cats = l.categories
    val known = cats.mapTo(HashSet()) { it.categoryId }
    val byCat = l.channels.filter(filter).groupBy { c -> c.categoryId?.takeIf { it in known } }
    val out = ArrayList<ChannelPickGroup>()
    byCat[null]?.let { out += ChannelPickGroup("top", null, it) }
    val seen = HashSet<String>()
    for (top in topLevelCategories(cats)) {
        seen += top.categoryId
        byCat[top.categoryId]?.let { out += ChannelPickGroup(top.categoryId, categoryPickLabel(cats, top), it) }
        for (sub in subcategoriesOf(cats, top.categoryId)) {
            if (!seen.add(sub.categoryId)) continue
            byCat[sub.categoryId]?.let { out += ChannelPickGroup(sub.categoryId, categoryPickLabel(cats, sub), it) }
        }
    }
    // Anything the two passes did not reach (a deeper nesting the API never sends today) still shows.
    for (c in cats) if (c.categoryId !in seen) byCat[c.categoryId]?.let { out += ChannelPickGroup(c.categoryId, categoryPickLabel(cats, c), it) }
    return out
}

/** [groups] narrowed to channels whose name (or category label) contains [query]; a category match keeps its whole group. */
internal fun filterChannelPickGroups(groups: List<ChannelPickGroup>, query: String): List<ChannelPickGroup> {
    val q = query.trim().removePrefix("#").trim()
    if (q.isEmpty()) return groups
    return groups.mapNotNull { g ->
        if (g.label?.contains(q, ignoreCase = true) == true) g
        else g.channels.filter { it.name.contains(q, ignoreCase = true) }.takeIf { it.isNotEmpty() }?.let { g.copy(channels = it) }
    }
}

private sealed interface PickRow {
    data class Header(val key: String, val label: String) : PickRow
    data class Item(val channel: ChannelFfi) : PickRow
    data object None : PickRow
}

/**
 * The compact field: the chosen channel (or [noneLabel]) with a chevron; a tap opens [ChannelPickerSheet].
 * [channels] null = still loading (the field shows the saved id's name once the layout arrives).
 */
@Composable
internal fun ChannelPickerField(
    title: String,
    layout: ServerLayoutFfi?,
    selectedId: String?,
    noneLabel: String?,
    filter: (ChannelFfi) -> Boolean,
    onPick: (String?) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    var open by remember { mutableStateOf(false) }
    val current = layout?.channels?.firstOrNull { it.channelId == selectedId }
    val label = when {
        selectedId == null -> noneLabel ?: "Choose a channel"
        current != null -> current.name   // the field's own # glyph marks it as a channel
        layout == null -> "Loading…"
        else -> "Unknown channel"
    }
    SdPickerField(label, title, modifier, enabled = enabled, open = open, leading = if (selectedId != null) ClIcons.Hash else null, dim = selectedId == null) { open = true }
    if (open) ChannelPickerSheet(title, layout, selectedId, noneLabel, filter, onPick = { onPick(it) }, onDismiss = { open = false })
}

/** The picker: search (name or category), grouped rows, the current pick ticked; one tap picks and closes. */
@Composable
internal fun ChannelPickerSheet(
    title: String,
    layout: ServerLayoutFfi?,
    selectedId: String?,
    noneLabel: String?,
    filter: (ChannelFfi) -> Boolean,
    onPick: (String?) -> Unit,
    onDismiss: () -> Unit,
) {
    var q by remember { mutableStateOf("") }
    val all = remember(layout) { channelPickGroups(layout, filter) }
    val total = remember(all) { all.sumOf { it.channels.size } }
    val rows = remember(all, q) {
        val shown = filterChannelPickGroups(all, q)
        buildList<PickRow> {
            if (noneLabel != null && q.isBlank()) add(PickRow.None)
            shown.forEach { g -> g.label?.let { add(PickRow.Header(g.key, it)) }; g.channels.forEach { add(PickRow.Item(it)) } }
        }
    }
    ClSheetIf(true, onDismiss = onDismiss) { closer ->
        // A fixed height (not "as tall as the rows"): the sheet must not jump while the search narrows the list.
        val h = (LocalConfiguration.current.screenHeightDp * 0.78f).dp
        Column(Modifier.fillMaxWidth().height(h).navigationBarsPadding().padding(horizontal = 14.dp)) {
            Row(Modifier.fillMaxWidth().padding(start = 6.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                ClText(title, Cl.Roles.modalTitle, modifier = Modifier.weight(1f).semantics { heading() })
                if (total > 0) ClText("$total channels", Cl.Roles.caption, ClTone.Tertiary)
            }
            ClSearchField(q, { q = it }, "Search channels")
            // Opens ON the current channel (a few rows of context above it); a new search starts from the top.
            val start = remember { rows.indexOfFirst { it is PickRow.Item && it.channel.channelId == selectedId }.coerceAtLeast(0) }
            val list = rememberLazyListState(initialFirstVisibleItemIndex = (start - 3).coerceAtLeast(0))
            var searched by remember { mutableStateOf(false) }
            LaunchedEffect(q) { if (q.isNotEmpty()) searched = true; if (searched) list.scrollToItem(0) }
            LazyColumn(Modifier.fillMaxWidth().weight(1f).padding(top = 8.dp), state = list) {
                items(rows, key = { r -> when (r) { is PickRow.Header -> "h:${r.key}"; is PickRow.Item -> "c:${r.channel.channelId}"; PickRow.None -> "none" } },
                    contentType = { r -> when (r) { is PickRow.Header -> 0; is PickRow.Item -> 1; PickRow.None -> 2 } }) { r ->
                    when (r) {
                        is PickRow.Header -> ClText(r.label, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, maxLines = 1,
                            modifier = Modifier.fillMaxWidth().padding(start = 12.dp, top = 14.dp, bottom = 4.dp).semantics { heading() })
                        is PickRow.Item -> PickChoice(r.channel.name, r.channel.channelId == selectedId, ClIcons.Hash) { onPick(r.channel.channelId); closer.close() }
                        PickRow.None -> PickChoice(noneLabel ?: "", selectedId == null, ClIcons.BellOff) { onPick(null); closer.close() }
                    }
                }
                if (rows.none { it is PickRow.Item }) item(key = "empty") {
                    ClText(if (total == 0) "No channels to choose from." else "No channels match “${q.trim()}”.", Cl.Roles.bodySm, ClTone.Tertiary,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 20.dp))
                }
                item(key = "pad") { Box(Modifier.height(12.dp)) }
            }
        }
    }
}

/** One picker row: 48 dp, glyph · label · tick; the picked row is lume-tinted (the ClSelect menu's item style). */
@Composable
private fun PickChoice(label: String, on: Boolean, icon: chat.cipherline.nativeapp.design.ClIconData, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(10.dp))
            .background(if (on) Cl.Colors.lume.copy(alpha = 0.1f) else Color.Transparent)
            .then(if (on) Modifier.border(1.dp, Cl.Colors.lume.copy(alpha = 0.45f), RoundedCornerShape(10.dp)) else Modifier)
            .clickable(onClick = onClick).semantics { role = Role.Button; selected = on }
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        ClIcon(icon, 16.dp, if (on) Cl.Colors.lume else Cl.Colors.faint)
        ClText(label, Cl.Roles.bodyStrong, if (on) ClTone.Accent else ClTone.Body, maxLines = 1, modifier = Modifier.weight(1f))
        if (on) ClIcon(ClIcons.Check, 15.dp, Cl.Colors.lume, strokeWidth = 2.6f)
        else Box(Modifier.size(15.dp))
    }
}
