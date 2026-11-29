package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import uniffi.cl_ffi.MessageFfi
import uniffi.cl_ffi.MessagePageFfi
import uniffi.cl_ffi.MessageStampFfi

/**
 * scroll-fix-2: the reload window. A fake core holds a thread as an ordered list; `delta` returns the newest `limit` rows (the real contract), `depthOf` is the
 * real `message_depth` (rows from the newest down to and including the id; null when it is not in the thread).
 */
class WindowReloadTest {
    private fun row(id: String, body: String = "b-$id") = MessageFfi(
        id = id, conversationId = "c", authorUserId = "u", authorName = "U", kind = "text", contentJson = "{}", bodyText = body, bodyRaw = body,
        sentAt = "2026-01-01T00:00:00Z", orderAt = id, status = "received", edited = false, placeholder = false, saved = false,
        saveGlyph = false, pinned = false, seen = false, klipy = null, safety = null, inviteCode = null, embeds = emptyList(), hideText = false, expiresAtMs = null,
        replyToId = null, replyToAuthor = null, replyToSnippet = null, replyToTargetId = null, replyToState = "", reactions = emptyList(), isMine = false,
        attachment = null, call = null, systemText = null, systemTint = "none", cardStyle = null, card = null,
        imported = null, authorKey = "u", shownAt = id,
    )

    private class Thread(n: Int) {
        val ids = ArrayList<String>().apply { for (i in 1..n) add(id(i)) }
        val bodies = HashMap<String, String>()
        var versions = HashMap<String, ULong>()
        var lastLimit = 0u
        fun arrive(count: Int = 1) { val start = ids.size + 1; for (i in 0 until count) ids.add(id(start + i)) }
        fun id(i: Int) = "m%05d".format(i)
        fun depth(id: String): Int? { val i = ids.indexOf(id); return if (i < 0) null else ids.size - i }
    }

    private fun page(t: Thread, rowOf: (String) -> MessageFfi): MessagePage {
        val delta = { _: String, _: String?, limit: UInt, known: List<MessageStampFfi> ->
            t.lastLimit = limit
            val window = t.ids.takeLast(limit.toInt())
            val k = known.associate { it.id to it.stamp }
            val stamp = { id: String -> t.versions[id] ?: 1uL }
            MessagePageFfi(window.map { MessageStampFfi(it, stamp(it)) }, window.filter { k[it] != stamp(it) }.map(rowOf), emptyList())
        }
        return MessagePage(delta, { _, _, l -> t.ids.takeLast(l.toInt()).map(rowOf) }, true, false)
    }

    private fun load(t: Thread, pg: MessagePage, n: Int) = pg.read("c", null, n.toUInt(), emptyList())

    @Test fun arrivalsNeverEvictTheOldestHeldRow_atTheTopOfAFullyLoadedThread() {
        for (arrivals in listOf(1, 5, 20)) {
            val t = Thread(130); val pg = page(t, ::row)
            val held = load(t, pg, 130)                       // the reader scrolled to the very first message
            t.arrive(arrivals)
            val next = pg.readWindow("c", held, t::depth)
            assertEquals("first row after $arrivals arrivals", t.id(1), next.first().id)
            assertEquals(130 + arrivals, next.size)
            assertEquals(t.ids, next.map { it.id })
        }
    }

    @Test fun oldBehaviourWouldHaveEvicted_soTheTestIsNotVacuous() {
        val t = Thread(130); val pg = page(t, ::row)
        val held = load(t, pg, 130); t.arrive(1)
        val old = pg.read("c", null, maxOf(120, held.size).toUInt(), held)   // what reload() used to do
        assertEquals(t.id(2), old.first().id)
    }

    @Test fun aMidThreadWindowKeepsItsFloorAndGrowsOnlyByArrivals() {
        val t = Thread(300); val pg = page(t, ::row)
        val held = pg.read("c", null, 120u, emptyList())      // newest 120 = m181..m300
        t.arrive(20)
        val next = pg.readWindow("c", held, t::depth)
        assertEquals(t.id(181), next.first().id)
        assertEquals(140, next.size)
        // and a reload with nothing new does not grow (slack is trimmed again)
        val again = pg.readWindow("c", next, t::depth)
        assertEquals(next.map { it.id }, again.map { it.id })
        repeat(5) { assertEquals(140, pg.readWindow("c", again, t::depth).size) }
    }

    @Test fun unchangedRowsKeepTheirInstances() {
        val t = Thread(150); val pg = page(t, ::row)
        val held = load(t, pg, 150); t.arrive(2)
        val next = pg.readWindow("c", held, t::depth)
        held.indices.forEach { assertSame(held[it], next[it]) }
    }

    @Test fun anEditOrReactionChangesOnlyThatRow_sizeAndFloorStay() {
        val t = Thread(150); val pg = page(t, ::row)
        val held = load(t, pg, 150)
        t.versions[t.id(77)] = 2uL
        val next = pg.readWindow("c", held, t::depth)
        assertEquals(150, next.size); assertEquals(t.id(1), next.first().id)
    }

    @Test fun arrivalsRacingTheReadDoNotShiftTheWindow() {
        val t = Thread(200); val pg = page(t, ::row)
        val held = load(t, pg, 200)
        // 10 messages arrive between the depth query and the read
        val next = pg.readWindow("c", held) { id -> t.depth(id).also { t.arrive(10) } }
        assertEquals(t.id(1), next.first().id)
        assertEquals(210, next.size)
    }

    @Test fun aDeletedOldestRowFallsBackToTheNextOldest() {
        val t = Thread(200); val pg = page(t, ::row)
        val held = load(t, pg, 200)
        t.ids.remove(t.id(1)); t.ids.remove(t.id(2)); t.arrive(3)
        val next = pg.readWindow("c", held, t::depth)
        assertEquals(t.id(3), next.first().id)
        assertEquals(t.ids, next.map { it.id })
    }

    @Test fun noHeldRowExistsAnyMore_plainOldWindow_nothingTrimmed() {
        val held = (1..8).map { row("gone$it") }
        val plan = MessagePage.planWindow(held, { null })
        assertEquals(120, plan.limit); assertNull(plan.anchorId)
        val big = (1..200).map { row("gone$it") }
        assertEquals(200, MessagePage.planWindow(big, { null }).limit)
        // only the first ANCHOR_TRIES candidates are asked
        var asked = 0
        MessagePage.planWindow(big, { asked++; null })
        assertEquals(MessagePage.ANCHOR_TRIES, asked)
    }

    @Test fun aShortThreadStaysShort() {
        val t = Thread(10); val pg = page(t, ::row)
        val held = load(t, pg, 120)
        t.arrive(2)
        val next = pg.readWindow("c", held, t::depth)
        assertEquals(12, next.size); assertEquals(t.id(1), next.first().id)
    }

    @Test fun emptyHeldReadsTheFirstPage() {
        val t = Thread(300); val pg = page(t, ::row)
        assertEquals(120, pg.readWindow("c", emptyList(), t::depth).size)
    }

    @Test fun trimIgnoresAMissingAnchor() {
        val rows = (1..5).map { row("m$it") }
        assertEquals(rows, MessagePage.trimToAnchor(rows, "zzz"))
        assertEquals(rows.drop(2), MessagePage.trimToAnchor(rows, "m3"))
        assertEquals(rows, MessagePage.trimToAnchor(rows, null))
    }
}
