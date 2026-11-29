package chat.cipherline.nativeapp.ui

import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.util.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertNotSame
import org.junit.Test
import uniffi.cl_ffi.MessageFfi

/**
 * scroll-perf: the faster feed build must give the SAME feed as the old one for the same messages (grouping, dividers, header flags), the fast
 * timestamp reader must give the same millis as `Instant.parse`, and an unchanged row must come back as the same instance.
 */
class FeedPerfTest {
    private fun msg(id: String, at: String, author: String = "u", mine: Boolean = false, kind: String = "text", placeholder: Boolean = false) = MessageFfi(
        id = id, conversationId = "c", authorUserId = author, authorName = author, kind = kind, contentJson = "{}", bodyText = "b", bodyRaw = "b",
        sentAt = at, orderAt = at, status = "received", edited = false, placeholder = placeholder, saved = false,
        saveGlyph = false, pinned = false, seen = false, klipy = null, safety = null, inviteCode = null, embeds = emptyList(), hideText = false, expiresAtMs = null,
        replyToId = null, replyToAuthor = null, replyToSnippet = null, replyToTargetId = null, replyToState = "", reactions = emptyList(), isMine = mine,
        attachment = null, call = null, systemText = null, systemTint = "none", cardStyle = null, card = null,
        imported = null, authorKey = author, shownAt = at,
    )

    // ---- timestamps -------------------------------------------------------------------------------------------------------------------------
    @Test fun fastParserMatchesInstantParse() {
        val rnd = Random(7)
        repeat(20000) {
            val t = 1_000_000_000_000L + (rnd.nextDouble() * 1_000_000_000_000L).toLong()   // 2001 .. 2033
            val ms = Instant.ofEpochMilli(t).toString()                                         // 2026-11-18T15:39:55.406Z (or without the fraction when it is .000)
            assertEquals(ms, Instant.parse(ms).toEpochMilli(), fastIsoMs(ms))
            val noFrac = ms.substringBefore('.').removeSuffix("Z") + "Z"
            assertEquals(noFrac, Instant.parse(noFrac).toEpochMilli(), epochMs(noFrac))
        }
    }

    @Test fun fractionsOfAnyLengthAreTruncatedToMillis() {
        for (f in listOf("5", "50", "509", "5099", "509999", "509999999")) {
            val s = "2026-11-18T15:39:55.${f}Z"
            assertEquals(s, Instant.parse(s).toEpochMilli(), fastIsoMs(s))
        }
    }

    @Test fun otherShapesAndInvalidDatesTakeTheOldPath() {
        for (s in listOf("2026-11-18T15:39:55+02:00", "2026-11-18 15:39:55Z", "2026-02-30T10:00:00Z", "2026-13-01T10:00:00Z", "2026-11-18T25:00:00Z", "", "garbage", "1969-12-31T23:59:59Z", "2026-11-18T15:39:55.Z", "2026-11-18T15:39:55.12x4Z")) {
            assertNull(s, fastIsoMs(s))
            assertEquals(s, runCatching { Instant.parse(s).toEpochMilli() }.getOrDefault(0L), epochMs(s))
        }
        // leap day, end of year
        for (s in listOf("2024-02-29T00:00:00Z", "2100-02-28T23:59:59.999Z", "2026-12-31T23:59:59Z", "2000-02-29T12:00:00Z")) assertEquals(s, Instant.parse(s).toEpochMilli(), fastIsoMs(s))
        assertNull(fastIsoMs("2100-02-29T00:00:00Z"))   // 2100 is not a leap year
    }

    // ---- the feed -----------------------------------------------------------------------------------------------------------------------------
    /** The pre-scroll-perf algorithm, verbatim apart from the label function and no key-run FFI (the test messages have no placeholders). */
    private fun oldFeed(messages: List<MessageFfi>, zone: ZoneId, label: (LocalDate) -> String): List<FeedItem> {
        val out = ArrayList<FeedItem>()
        val newestOwnId = messages.lastOrNull { it.isMine && !it.placeholder }?.id
        var prev: MessageFfi? = null
        var prevDay: LocalDate? = null
        // Same key rule as buildFeed since crash 776ee70d: a day that comes round again is keyed by the message under it.
        val daysSeen = HashSet<LocalDate>()
        val ep = { iso: String -> runCatching { Instant.parse(iso).toEpochMilli() }.getOrDefault(0L) }
        for (m in messages) {
            val t = ep(m.orderAt)
            val day = Instant.ofEpochMilli(t).atZone(zone).toLocalDate()
            if (day != prevDay) { out += FeedItem.Divider(label(day), if (daysSeen.add(day)) "d:$day" else "d:$day:${m.id}"); prev = null }
            val p = prev
            val sys = { x: MessageFfi -> x.placeholder || x.kind == "system" || x.kind == "call_event" || x.kind == "call_key" }
            val grouped = p != null && !sys(p) && !sys(m) && p.authorUserId == m.authorUserId && t - ep(p.orderAt) < GROUP_WINDOW_MS
            out += FeedItem.Row(m, header = !grouped, newestOwn = m.id == newestOwnId, key = m.id, run = 1)
            prev = m; prevDay = day
        }
        return out
    }

    @Test fun newFeedEqualsOldFeedAcrossZonesDaysAndAuthors() {
        val rnd = Random(11)
        for (zone in listOf(ZoneId.of("UTC"), ZoneId.of("America/Chicago"), ZoneId.of("Asia/Kolkata"), ZoneId.of("Pacific/Auckland"), ZoneId.of("Australia/Lord_Howe"))) {
            for (round in 0 until 12) {
                var t = Instant.parse("2026-03-01T00:00:00Z").toEpochMilli()   // spans the US and EU DST switches
                val msgs = ArrayList<MessageFfi>()
                repeat(400) { i ->
                    t += (rnd.nextDouble() * (if (rnd.nextInt(6) == 0) 20 * 3_600_000.0 else 40 * 60_000.0)).toLong()
                    val kind = if (rnd.nextInt(15) == 0) "system" else "text"
                    msgs += msg("m$i", Instant.ofEpochMilli(t).toString(), author = "u${rnd.nextInt(3)}", mine = rnd.nextInt(4) == 0, kind = kind)
                }
                val want = oldFeed(msgs, zone) { it.toString() }
                val got = buildFeedWith(msgs, zone, { it.toString() })
                assertEquals("$zone round $round", want, got)
            }
        }
    }

    @Test fun anUnsortedThreadStillGetsTheRightDays() {
        val zone = ZoneId.of("America/Chicago")
        val msgs = listOf("2026-11-18T01:00:00Z", "2026-11-18T15:00:00Z", "2026-11-17T15:00:00Z", "2026-11-18T03:00:00Z", "2026-11-18T07:00:00Z", "2026-11-19T07:00:00Z")
            .mapIndexed { i, at -> msg("m$i", at) }
        assertEquals(oldFeed(msgs, zone) { it.toString() }, buildFeedWith(msgs, zone, { it.toString() }))
    }

    @Test fun anUnchangedRowIsTheSameInstanceAfterARebuild() {
        val zone = ZoneId.of("UTC")
        val a = msg("a", "2026-11-18T10:00:00Z"); val b = msg("b", "2026-11-18T10:01:00Z"); val c = msg("c", "2026-11-18T10:02:00Z")
        val reuse = RowReuse()
        val first = buildFeedWith(listOf(a, b), zone, { it.toString() }, reuse = reuse).filterIsInstance<FeedItem.Row>()
        // a new message arrives; a and b are the same rows
        val second = buildFeedWith(listOf(a, b, c), zone, { it.toString() }, reuse = reuse).filterIsInstance<FeedItem.Row>()
        assertSame(first[0], second[0]); assertSame(first[1], second[1]); assertEquals("c", second[2].m.id)
        // b changes (an edit): a new row for b only
        val b2 = b.copy(bodyText = "edited", bodyRaw = "edited")
        val third = buildFeedWith(listOf(a, b2, c), zone, { it.toString() }, reuse = reuse).filterIsInstance<FeedItem.Row>()
        assertSame(second[0], third[0]); assertNotSame(second[1], third[1]); assertEquals("edited", third[1].m.bodyText); assertSame(second[2], third[2])
        // an equal-but-different message instance (a re-read) also reuses the row
        val a2 = a.copy()
        val fourth = buildFeedWith(listOf(a2, b2, c), zone, { it.toString() }, reuse = reuse).filterIsInstance<FeedItem.Row>()
        assertSame(third[0], fourth[0])
        // a row whose header flag changes is a new row (c now follows a different author)
        val c2 = c.copy(authorUserId = "other")
        val fifth = buildFeedWith(listOf(a, b2, c2), zone, { it.toString() }, reuse = reuse).filterIsInstance<FeedItem.Row>()
        assertNotSame(fourth[2], fifth[2]); assertNotNull(fifth[2])
    }

    // ---- which messages depend on the emoji / channel list version ---------------------------------------------------------------------------------
    @Test fun onlyAServerMessageWithChannelRefsListensToTheListVersion() {
        assertEquals(false, RowFacts.needsListVersion(null, """{"type":"text","channel_refs":[{"id":"c"}]}"""))   // a DM has no channel pills
        assertEquals(false, RowFacts.needsListVersion("s", """{"type":"text","text":"<:party:id> <@u:x:Bo>"}"""))  // emoji and mentions do not depend on it
        assertEquals(false, RowFacts.needsListVersion("s", null))
        assertEquals(true, RowFacts.needsListVersion("s", """{"type":"text","channel_refs":[{"id":"c","name":"general"}]}"""))
    }

    // ---- Discord import: the author line --------------------------------------------------------------------------------------------------
    private fun imported(ref: String, at: String, id: String) = msg(id, "2026-11-21T10:00:00.000Z", author = "importer").copy(
        authorUserId = null, authorName = "Nelly", authorKey = "import:$ref", shownAt = at,
        imported = uniffi.cl_ffi.ImportedAuthorFfi(authorRef = ref, kind = "user", claimedUserId = null, name = "Nelly", suffix = null, username = null, avatar = null,
            originalTs = at, edited = false, initial = "N", hue = 10u, importerUserId = "importer"))

    @Test fun importedAuthorsGroupByTheirOwnRefAndNeverWithTheImportersLiveMessage() {
        val a = "11111111-2222-4333-8444-555555555555"; val b = "66666666-2222-4333-8444-555555555555"
        val feed = buildFeedWith(listOf(
            imported(a, "2024-03-01T10:00:00.000Z", "i1"), imported(a, "2024-03-01T10:00:20.000Z", "i2"),     // same author, seconds apart: grouped
            imported(b, "2024-03-01T10:00:30.000Z", "i3"),                                                      // another imported person: a new header
            msg("live", "2024-03-01T10:00:40.000Z", author = "importer"),                                       // the importer's own message: never grouped with an import
        ), ZoneId.of("UTC"), { it.toString() }).filterIsInstance<FeedItem.Row>()
        assertEquals(listOf(true, false, true, true), feed.map { it.header })
    }

    @Test fun importedRowsAreDividedAndGroupedByTheirOriginalTimeNotTheImportTime() {
        val a = "11111111-2222-4333-8444-555555555555"
        // posted by the import 1 ms apart, but sent on Discord on different days and hours apart
        val feed = buildFeedWith(listOf(imported(a, "2024-03-01T10:00:00.000Z", "i1"), imported(a, "2024-03-01T18:00:00.000Z", "i2"), imported(a, "2024-03-03T09:00:00.000Z", "i3")), ZoneId.of("UTC"), { it.toString() })
        assertEquals("one divider per ORIGINAL day", 2, feed.count { it is FeedItem.Divider })
        assertEquals("hours or days apart on Discord: not one group", listOf(true, true, true), feed.filterIsInstance<FeedItem.Row>().map { it.header })
    }

    // ---- crash report 776ee70d: imported history revisits a day ------------------------------------------------------------------------------
    @Test fun aDayThatComesRoundTwiceNeverRepeatsAKey() {
        // Arrival order, dated by the source app: Feb 10, Feb 11, then Feb 10 again.
        val msgs = listOf(
            msg("a", "2026-02-10T12:00:00Z"), msg("b", "2026-02-11T12:00:00Z"),
            msg("c", "2026-02-10T13:00:00Z"), msg("d", "2026-02-10T14:00:00Z"),
        )
        val feed = buildFeedWith(msgs, ZoneId.of("UTC"), { it.toString() })
        val keys = feed.map { it.key }
        assertEquals("every LazyColumn key is unique: $keys", keys.size, keys.toSet().size)
        val dividers = feed.filterIsInstance<FeedItem.Divider>().map { it.key }
        assertEquals(listOf("d:2026-02-10", "d:2026-02-11", "d:2026-02-10:c"), dividers)
    }
}
