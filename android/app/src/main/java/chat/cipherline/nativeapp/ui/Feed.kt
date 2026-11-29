package chat.cipherline.nativeapp.ui

import android.content.Context
import android.icu.lang.UCharacter
import android.icu.lang.UProperty
import android.icu.text.BreakIterator
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.time.temporal.ChronoUnit
import uniffi.cl_ffi.MessageFfi

/** Desktop's grouping window (`CP:7526-7544`): same author within 30 minutes. */
const val GROUP_WINDOW_MS = 30 * 60 * 1000L

sealed interface FeedItem {
    val key: String
    data class Divider(val label: String, override val key: String) : FeedItem
    /** A hole in a channel's loaded history (desktop `HistoryGapRow`, variant `missing`). */
    data class Gap(val gap: uniffi.cl_ffi.HistoryGapFfi, override val key: String) : FeedItem
    data class Row(val m: MessageFfi, val header: Boolean, val newestOwn: Boolean, override val key: String, val run: Int = 1) : FeedItem
}

/**
 * Can this message text change meaning when the emoji / channel lists change (perf-1)? Only a custom-emoji / mention / channel token
 * (`<:name:id>`, `<@u:..>`, `<#..>`: any `<`) or a `:shortcode:` is resolved against those lists. Every other message renders the same
 * whatever the lists say, so it must not recompose (and re-parse through the core) every time one more message arrives: that is what
 * reading `PersonalEmojis.version` in every row did, ~25 FFI parses per incoming message with a screenful of rows.
 */
fun dependsOnEmojiLists(text: String): Boolean {
    if (text.indexOf('<') >= 0) return true
    var i = text.indexOf(':')
    while (i >= 0) {
        val j = text.indexOf(':', i + 1)
        if (j < 0) return false
        if (j - i in 2..65 && (i + 1 until j).all { k -> text[k].let { c -> c.isLetterOrDigit() || c == '_' || c == '-' || c == '+' } }) return true
        i = j
    }
    return false
}

/**
 * ISO-8601 instant -> epoch millis. scroll-perf: `Instant.parse` (a DateTimeFormatter parse) ran 2-3 times for EVERY message on every feed rebuild
 * (and again per row for its header time): with a few thousand rows loaded that was 50-120 ms of main thread each time a message arrived or an older page
 * landed. The stored `order_at` is always `yyyy-MM-ddTHH:mm:ss[.fraction]Z`, which [fastIsoMs] reads directly; anything else (or an invalid date) takes
 * the old path, so the result is the same value for every input.
 */
fun epochMs(iso: String): Long = fastIsoMs(iso) ?: runCatching { Instant.parse(iso).toEpochMilli() }.getOrDefault(0L)

/** The canonical shape only (UTC `Z`, year >= 1970, a real calendar date and time); null for everything else. */
internal fun fastIsoMs(s: String): Long? {
    val n = s.length
    if (n < 20 || s[n - 1] != 'Z' || s[4] != '-' || s[7] != '-' || s[10] != 'T' || s[13] != ':' || s[16] != ':') return null
    fun d(i: Int, len: Int): Int { var v = 0; for (k in i until i + len) { val c = s[k]; if (c < '0' || c > '9') return -1; v = v * 10 + (c - '0') }; return v }
    val y = d(0, 4); val mo = d(5, 2); val da = d(8, 2); val h = d(11, 2); val mi = d(14, 2); val se = d(17, 2)
    if (y < 1970 || mo !in 1..12 || da < 1 || h !in 0..23 || mi !in 0..59 || se !in 0..59) return null
    val leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
    val dim = when (mo) { 2 -> if (leap) 29 else 28; 4, 6, 9, 11 -> 30; else -> 31 }
    if (da > dim) return null
    var ms = 0
    if (n != 20) {
        if (s[19] != '.' || n - 21 !in 1..9) return null
        var scale = 100
        for (k in 20 until n - 1) {
            val c = s[k]; if (c < '0' || c > '9') return null
            if (scale > 0) { ms += (c - '0') * scale; scale /= 10 }
        }
    }
    // days from civil (Howard Hinnant), for y >= 1970
    val yy = if (mo <= 2) y - 1 else y
    val era = yy / 400
    val yoe = yy - era * 400
    val doy = (153 * (if (mo > 2) mo - 3 else mo + 9) + 2) / 5 + da - 1
    val doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
    val days = era * 146097L + doe - 719468L
    return (((days * 24 + h) * 60 + mi) * 60 + se) * 1000 + ms
}

private fun isSystemish(m: MessageFfi) = m.placeholder || m.kind == "system" || m.kind == "call_event" || m.kind == "call_key"

/**
 * Oldest-first messages → feed items, oldest first: a date divider at each new day, a header
 * row when the author changes, the gap exceeds 30 min, or the previous row is a system row.
 */
fun buildFeed(messages: List<MessageFfi>, zone: ZoneId, today: LocalDate, context: Context, gaps: List<uniffi.cl_ffi.HistoryGapFfi> = emptyList(), reuse: RowReuse? = null): List<FeedItem> =
    buildFeedWith(messages, zone, { day -> dayLabel(day, today, context) }, gaps, reuse)

/** [buildFeed] with the divider label as a function (so the grouping logic is testable without an Android context). */
internal fun buildFeedWith(messages: List<MessageFfi>, zone: ZoneId, label: (LocalDate) -> String, gaps: List<uniffi.cl_ffi.HistoryGapFfi> = emptyList(), reuse: RowReuse? = null): List<FeedItem> {
    // Only holes between two loaded stretches are drawn; the "load older" marker at the top is the pager's job.
    val gapAbove = if (gaps.isEmpty()) emptyMap() else gaps.filter { it.missing }.associateBy { it.beforeRowId }
    val out = ArrayList<FeedItem>(messages.size + 8)
    val newestOwnId = messages.lastOrNull { it.isMine && !it.placeholder }?.id
    var prev: MessageFfi? = null
    var prevT = 0L
    var prevDay: LocalDate? = null
    // The calendar day of the last message, as the [start, end) instants it covers: the next message is almost always inside it, so the zone
    // arithmetic runs once per day instead of once per message (scroll-perf; the day each message falls on is unchanged).
    var dayStart = 0L; var dayEnd = 0L; var curDay: LocalDate? = null
    // Imported history is ordered as it arrived but dated by when it was sent on the source app, so the same day can come
    // round twice. A LazyColumn key used twice is a fatal IllegalArgumentException (crash report 776ee70d, "d:2026-02-10"):
    // the first divider of a day keeps "d:<day>", a repeat is keyed by the message under it (unique and stable).
    val daysSeen = HashSet<LocalDate>()
    // Consecutive "waiting on this channel's key" rows collapse into one (desktop keyMissingRuns). Only placeholders can be part of a run, so a
    // thread without any needs no pass through the core at all (scroll-perf: it marshalled one string per message, every rebuild).
    val runs = if (messages.any { it.placeholder }) uniffi.cl_ffi.keyMissingRuns(messages.map { m ->
        if (m.placeholder) runCatching { org.json.JSONObject(m.contentJson).optString("reason") }.getOrDefault("") else ""
    }) else emptyList()
    for ((idx, m) in messages.withIndex()) {
        val run = runs.getOrElse(idx) { 1u }.toInt()
        gapAbove[m.id]?.let { out += FeedItem.Gap(it, "gap:${it.key}"); prev = null }
        if (run == 0) continue
        // Imported history shows (and groups, and divides days by) the time it was sent on the source app (desktop displayTimeMs).
        val t = epochMs(m.shownAt)
        val day = curDay?.takeIf { t >= dayStart && t < dayEnd } ?: Instant.ofEpochMilli(t).atZone(zone).toLocalDate().also {
            curDay = it; dayStart = it.atStartOfDay(zone).toInstant().toEpochMilli(); dayEnd = it.plusDays(1).atStartOfDay(zone).toInstant().toEpochMilli()
        }
        if (day != prevDay) {
            out += FeedItem.Divider(label(day), if (daysSeen.add(day)) "d:$day" else "d:$day:${m.id}")
            prev = null
        }
        val p = prev
        val grouped = p != null && !isSystemish(p) && !isSystemish(m) && p.authorKey == m.authorKey && t - prevT < GROUP_WINDOW_MS
        val row = FeedItem.Row(m, header = !grouped, newestOwn = m.id == newestOwnId, key = m.id, run = run)
        out += reuse?.keep(row) ?: row
        prev = m
        prevT = t
        prevDay = day
    }
    reuse?.commit(out)
    return out
}

/**
 * scroll-perf: [buildFeed] makes a new [FeedItem.Row] for every message on every rebuild, and Compose treats a row's `MessageFfi` (a type from another
 * module) as unstable, so "same row" can only be told by instance: every visible message recomposed on every rebuild (an arrival, a reaction, a read
 * receipt, an older page). With this, a rebuilt row that is equal to the one it replaces IS the one it replaces, so Compose skips it. Equality is
 * checked on the message itself (same instance, or equal), plus the three things the feed adds (header / newest-own / run).
 */
class RowReuse {
    private var prev = HashMap<String, FeedItem.Row>()
    private var next = HashMap<String, FeedItem.Row>()
    internal fun keep(row: FeedItem.Row): FeedItem.Row {
        val old = prev[row.key]
        val use = if (old != null && old.header == row.header && old.newestOwn == row.newestOwn && old.run == row.run && (old.m === row.m || old.m == row.m)) old else row
        next[row.key] = use
        return use
    }
    internal fun commit(@Suppress("UNUSED_PARAMETER") out: List<FeedItem>) { val t = prev; prev = next; next = t; next.clear() }
}

/** Desktop's divider labels (`CP:7238-7263`). */
fun dayLabel(day: LocalDate, today: LocalDate, context: Context): String {
    val days = ChronoUnit.DAYS.between(day, today)
    val locale = context.resources.configuration.locales[0]
    return when {
        days == 0L -> "Today"
        days == 1L -> "Yesterday"
        days in 2..6 -> day.format(DateTimeFormatter.ofPattern("EEEE, MMM d", locale))
        days < 365 -> day.format(DateTimeFormatter.ofPattern("MMMM d", locale))
        else -> day.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.LONG).withLocale(locale))
    }
}

/** Desktop's header time: "Today at 3:45 PM" / "Yesterday at …" / short date + time. */
fun headerTime(iso: String, zone: ZoneId, today: LocalDate, context: Context): String {
    val dt = Instant.ofEpochMilli(epochMs(iso)).atZone(zone)
    val d = java.util.Date.from(dt.toInstant())
    val time = TimeFormats.time(context, d)
    return when (ChronoUnit.DAYS.between(dt.toLocalDate(), today)) {
        0L -> "Today at $time"
        1L -> "Yesterday at $time"
        else -> "${TimeFormats.date(context, d)} $time"
    }
}

/**
 * scroll-perf: `DateFormat.getTimeFormat(context)` / `getDateFormat(context)` build a new formatter (locale pattern lookup, a settings read for 12/24 h) on
 * every call, and a row made 1-2 of them on its first composition: 5-20 ms of main thread per new row on the emulator. Same formatter, kept until the
 * locale, the 12/24 h setting or the time zone changes (re-checked at most every 5 s). Guarded: formatters are not thread-safe.
 */
private object TimeFormats {
    private var key: List<Any>? = null
    private var checkedAt = 0L
    private var timeF: java.text.DateFormat? = null
    private var dateF: java.text.DateFormat? = null
    private fun ensure(context: Context) {
        val now = android.os.SystemClock.elapsedRealtime()
        if (timeF != null && now - checkedAt < 5_000L && key?.lastOrNull() == chat.cipherline.nativeapp.design.A11y.prefs.timeFormat) return
        checkedAt = now
        val locale = context.resources.configuration.locales[0]
        // Accessibility → Time format (Automatic / 12-hour / 24-hour); Automatic = the phone's own setting.
        val pref = chat.cipherline.nativeapp.design.A11y.prefs.timeFormat
        val k = listOf(locale, android.text.format.DateFormat.is24HourFormat(context), java.util.TimeZone.getDefault().id, pref)
        if (k != key || timeF == null) {
            key = k
            timeF = if (pref == "auto") android.text.format.DateFormat.getTimeFormat(context) else java.text.SimpleDateFormat(chat.cipherline.nativeapp.design.A11y.clockPattern(context, locale), locale)
            dateF = android.text.format.DateFormat.getDateFormat(context)
        }
    }
    @Synchronized fun time(context: Context, d: java.util.Date): String { ensure(context); return timeF!!.format(d) }
    @Synchronized fun date(context: Context, d: java.util.Date): String { ensure(context); return dateF!!.format(d) }
}

/**
 * Emoji-only messages get bigger type (desktop `CP:7961-7966`): 3× up to 3 glyphs, 2× up to 5,
 * 1.5× up to 8. Counts grapheme clusters, so a ZWJ family or a flag is one glyph.
 */
fun jumboScale(text: String): Float {
    val t = text.trim()
    if (t.isEmpty()) return 1f
    val it = BreakIterator.getCharacterInstance().apply { setText(t) }
    var n = 0
    var start = it.first()
    var end = it.next()
    while (end != BreakIterator.DONE) {
        val g = t.substring(start, end)
        if (g.isNotBlank()) {
            val cp = g.codePointAt(0)
            val emoji = UCharacter.hasBinaryProperty(cp, UProperty.EMOJI) && !(cp < 0x80 && (Character.isDigit(cp) || cp == '#'.code || cp == '*'.code)) ||
                UCharacter.hasBinaryProperty(cp, UProperty.REGIONAL_INDICATOR)
            if (!emoji) return 1f
            n++
        }
        start = end
        end = it.next()
    }
    return when {
        n <= 3 -> 3f
        n <= 5 -> 2f
        n <= 8 -> 1.5f
        else -> 1f
    }
}
