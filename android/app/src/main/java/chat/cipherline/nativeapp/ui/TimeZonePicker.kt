package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSearchField
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.TextStyle
import java.util.Locale

/**
 * One IANA zone as the picker shows it. Stored value = [id] exactly as desktop writes `time_zone`
 * (an IANA name like "America/Chicago", ≤ 64 chars, validated by the platform's zone database).
 */
internal class ZoneRow(val id: String, val city: String, val region: String, val offsetLabel: String, val offsetSeconds: Int, val abbrev: String, val search: String)

/** Desktop `listTimeZones` = `Intl.supportedValuesOf('timeZone')`: canonical Area/City zones (no legacy links like "US/Central"), plus UTC. */
private val AREAS = setOf("Africa", "America", "Antarctica", "Arctic", "Asia", "Atlantic", "Australia", "Europe", "Indian", "Pacific")

internal fun offsetLabel(seconds: Int): String {
    if (seconds == 0) return "UTC"
    val sign = if (seconds < 0) "−" else "+"
    val a = kotlin.math.abs(seconds); val h = a / 3600; val m = (a % 3600) / 60
    return "UTC$sign$h" + if (m != 0) ":%02d".format(m) else ""
}

internal fun zoneRows(now: Instant = Instant.now()): List<ZoneRow> =
    (ZoneId.getAvailableZoneIds().filter { id -> id.substringBefore('/') in AREAS && id.contains('/') &&
        // Canonical zones only (desktop's Intl list): "America/Atka" is a link to "America/Adak".
        runCatching { android.icu.util.TimeZone.getCanonicalID(id) == id }.getOrDefault(true) } + "UTC").distinct().mapNotNull { id ->
        runCatching {
            val z = ZoneId.of(id)
            val off = z.rules.getOffset(now).totalSeconds
            val parts = id.split('/')
            val city = parts.last().replace('_', ' ')
            val region = if (parts.size > 1) parts.dropLast(1).joinToString(" / ").replace('_', ' ') else "Coordinated Universal Time"
            val abbrev = java.util.TimeZone.getTimeZone(z).getDisplayName(java.util.TimeZone.getTimeZone(z).inDaylightTime(java.util.Date.from(now)), java.util.TimeZone.SHORT, Locale.US)
                .takeUnless { it.startsWith("GMT") } ?: ""
            val long = z.getDisplayName(TextStyle.FULL, Locale.US)
            val ol = offsetLabel(off)
            val h = off / 3600; val m = kotlin.math.abs(off % 3600) / 60
            val offsetForms = listOf(ol, ol.replace("UTC", "GMT"), ol.replace("−", "-"), ol.replace("UTC", "GMT").replace("−", "-"),
                "%+03d:%02d".format(h, m), "%+d".format(h))
            ZoneRow(id, city, region, ol, off, abbrev, (listOf(id, city, region, abbrev, long) + offsetForms).joinToString(" ").lowercase())
        }.getOrNull()
    }.sortedWith(compareBy({ it.offsetSeconds }, { it.city }))

/** Search: every word must match (city, region, the IANA id, abbreviation, long name, or an offset like "+5:30", "utc-6", "gmt+1"). */
internal fun filterZones(rows: List<ZoneRow>, q: String): List<ZoneRow> {
    val words = q.trim().lowercase().replace('−', '-').split(Regex("\\s+")).filter { it.isNotEmpty() }
    if (words.isEmpty()) return rows
    return rows.filter { r -> val s = r.search.replace('−', '-'); words.all { w -> s.contains(w) } }
}

/**
 * profile-polish #9: the time-zone picker — a full-height page (not a field the keyboard can cover):
 * the search sits at the top under the bar, the results list ends above the keyboard (imePadding),
 * "Use device time zone" first, the current zone marked, each row with its city, region, local time
 * and UTC offset.
 */
@Composable
fun TimeZonePickerScreen(current: String?, onPick: (String) -> Unit, onBack: () -> Unit) {
    androidx.activity.compose.BackHandler(enabled = !chat.cipherline.nativeapp.design.LocalInPushPage.current, onBack = onBack)
    val rows = remember { zoneRows() }
    var q by remember { mutableStateOf("") }
    val shown = remember(q, rows) { filterZones(rows, q) }
    val device = remember { ZoneId.systemDefault().id }
    val fmt = remember(chat.cipherline.nativeapp.design.A11y.prefs.timeFormat) { object { fun format(t: java.time.temporal.TemporalAccessor) = chat.cipherline.nativeapp.design.A11y.clockText(t) } }
    val now = remember { java.time.ZonedDateTime.now() }
    val list = rememberLazyListState()
    // Open on the current zone.
    LaunchedEffect(Unit) { rows.indexOfFirst { it.id == current }.takeIf { it >= 0 }?.let { list.scrollToItem((it + 1).coerceAtLeast(0)) } }
    Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
        ClTopBar("Time zone", onBack = onBack)
        Box(Modifier.padding(horizontal = 14.dp, vertical = 8.dp)) { ClSearchField(q, { q = it }, "Search a city, region, “CST” or “UTC+5:30”") }
        LazyColumn(Modifier.fillMaxSize().imePadding(), state = list, contentPadding = PaddingValues(start = 8.dp, end = 8.dp, bottom = 16.dp)) {
            if (q.isBlank()) item(key = "device") {
                val d = rows.firstOrNull { it.id == device }
                ZoneItem("Use device time zone", listOfNotNull(d?.city, d?.offsetLabel).joinToString(" · ").ifEmpty { device },
                    d?.let { fmt.format(now.withZoneSameInstant(ZoneId.of(it.id))) }, current == device, ClIcons.Clock) { onPick(device) }
            }
            if (shown.isEmpty()) item(key = "empty") { ClText("No time zone matches “$q”. Try a nearby big city or an offset like UTC+2.", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.padding(16.dp)) }
            items(shown, key = { it.id }) { r ->
                ZoneItem(r.city, listOf(r.region, r.offsetLabel + (if (r.abbrev.isNotEmpty()) " · ${r.abbrev}" else "")).joinToString(" · "),
                    fmt.format(now.withZoneSameInstant(ZoneId.of(r.id))), r.id == current, null) { onPick(r.id) }
            }
        }
    }
}

@Composable
private fun ZoneItem(title: String, sub: String, time: String?, on: Boolean, icon: chat.cipherline.nativeapp.design.ClIconData?, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(12.dp))
            .background(if (on) Cl.Colors.lume.copy(alpha = 0.10f) else androidx.compose.ui.graphics.Color.Transparent)
            .semantics(mergeDescendants = true) { role = Role.RadioButton; selected = on; contentDescription = "$title, $sub" + (time?.let { ", now $it" } ?: "") }
            .clickable(onClick = onClick).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (icon != null) ClIcon(icon, 18.dp, Cl.Colors.lume)
        Column(Modifier.weight(1f)) {
            ClText(title, Cl.Roles.rowTitle, if (on) ClTone.Accent else ClTone.Body, maxLines = 1)
            ClText(sub, Cl.Roles.rowSub, ClTone.Tertiary, maxLines = 1)
        }
        time?.let { ClText(it, Cl.Roles.monoSm, ClTone.Secondary) }
        if (on) ClIcon(ClIcons.Check, 18.dp, Cl.Colors.lume)
    }
}

/** The editor row that opens the picker: the chosen zone's city, offset and local time. */
@Composable
internal fun TimeZoneRow(zone: String, onOpen: () -> Unit) {
    val z = remember(zone) { runCatching { ZoneId.of(zone) }.getOrNull() }
    val off = z?.rules?.getOffset(Instant.now())?.totalSeconds
    val city = zone.substringAfterLast('/').replace('_', ' ')
    val time = z?.let { chat.cipherline.nativeapp.design.A11y.clockText(java.time.ZonedDateTime.now(it)) }
    val shape = RoundedCornerShape(Cl.Controls.Input.radius.dp)
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        ClText("Time zone", Cl.Roles.fieldLabel, ClTone.Secondary)
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Cl.Colors.surface, shape)
                .semantics(mergeDescendants = true) { role = Role.Button; contentDescription = "Time zone: $city. Change" }
                .clickable(onClick = onOpen).padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                ClText(city, Cl.Roles.fieldInput, maxLines = 1)
                ClText(listOfNotNull(off?.let(::offsetLabel), time).joinToString(" · "), Cl.Roles.rowSub, ClTone.Tertiary, maxLines = 1)
            }
            ClIcon(ClIcons.ChevronDown, 16.dp, Cl.Colors.faint)
        }
    }
}
