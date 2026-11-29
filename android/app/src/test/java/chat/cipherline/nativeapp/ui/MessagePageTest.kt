package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.cl_ffi.MessageFfi
import uniffi.cl_ffi.MessagePageFfi
import uniffi.cl_ffi.MessageStampFfi

/**
 * perf-2: the merge of a core delta with the rows already held. The core's own tests prove the delta equals a full read; this proves the caller
 * side: held rows are reused (same objects), changed / new rows are taken from the delta, order follows the core, and a protocol violation falls
 * back to a full read.
 */
class MessagePageTest {
    private fun row(id: String, body: String = "b-$id") = MessageFfi(
        id = id, conversationId = "c", authorUserId = "u", authorName = "U", kind = "text", contentJson = "{}", bodyText = body, bodyRaw = body,
        sentAt = "2026-01-01T00:00:00Z", orderAt = "2026-01-01T00:00:0${id.last()}Z", status = "received", edited = false, placeholder = false, saved = false,
        saveGlyph = false, pinned = false, seen = false, klipy = null, safety = null, inviteCode = null, embeds = emptyList(), hideText = false, expiresAtMs = null,
        replyToId = null, replyToAuthor = null, replyToSnippet = null, replyToTargetId = null, replyToState = "", reactions = emptyList(), isMine = false,
        attachment = null, call = null, systemText = null, systemTint = "none", cardStyle = null, card = null,
        imported = null, authorKey = "u", shownAt = "2026-01-01T00:00:0${id.last()}Z",
    )

    /** A fake core: rows by id with a version; a row's stamp is its version. */
    private class FakeCore { val rows = linkedMapOf<String, Pair<MessageFfi, ULong>>(); var deltaCalls = 0; var fullCalls = 0; var lastKnown: List<MessageStampFfi> = emptyList(); var lie = false
        fun put(m: MessageFfi, v: ULong) { rows[m.id] = m to v }
        fun delta(c: String, b: String?, l: UInt, known: List<MessageStampFfi>): MessagePageFfi {
            deltaCalls++; lastKnown = known
            val k = known.associate { it.id to it.stamp }
            val stamps = rows.values.map { MessageStampFfi(it.first.id, it.second) }
            val send = rows.values.filter { lie || k[it.first.id] != it.second }.map { it.first }
            return MessagePageFfi(stamps, send, emptyList())
        }
        fun full(c: String, b: String?, l: UInt): List<MessageFfi> { fullCalls++; return rows.values.map { it.first } }
    }

    @Test fun firstReadReturnsEverythingThenOnlyChangesAreTaken() {
        val core = FakeCore(); for (i in 1..5) core.put(row("m$i"), 1uL)
        val page = MessagePage(core::delta, core::full, true, false)
        val first = page.read("c", null, 120u, emptyList())
        assertEquals(5, first.size)
        // Nothing changed: the same objects come back, and the stamps of all five were offered.
        val again = page.read("c", null, 120u, first)
        assertEquals(5, core.lastKnown.size)
        first.indices.forEach { assertSame(first[it], again[it]) }
        // One row changes, one arrives: only those are new objects, order follows the core.
        val changed = row("m3", "edited"); core.put(changed, 2uL); core.put(row("m6"), 1uL)
        val next = page.read("c", null, 120u, again)
        assertEquals(listOf("m1", "m2", "m3", "m4", "m5", "m6"), next.map { it.id })
        assertSame(first[0], next[0]); assertSame(first[1], next[1]); assertSame(changed, next[2]); assertSame(first[3], next[3]); assertSame(first[4], next[4])
        assertEquals("edited", next[2].bodyText)
        // A row the core no longer lists is gone.
        core.rows.remove("m2")
        assertEquals(listOf("m1", "m3", "m4", "m5", "m6"), page.read("c", null, 120u, next).map { it.id })
        assertEquals(0, core.fullCalls)
    }

    @Test fun rowsWithoutAStampAreAskedForInFull() {
        val core = FakeCore(); core.put(row("m1"), 1uL); core.put(row("m2"), 1uL)
        val page = MessagePage(core::delta, core::full, true, false)
        // The caller holds rows that were read some other way (no stamp recorded): none is offered, the core sends them all.
        page.read("c", null, 120u, listOf(row("m1"), row("m2")))
        assertTrue(core.lastKnown.isEmpty())
    }

    @Test fun aSkippedRowTheCallerDoesNotHoldFallsBackToAFullRead() {
        val core = FakeCore(); core.put(row("m1"), 1uL)
        val page = MessagePage(core::delta, core::full, true, false)
        val held = page.read("c", null, 120u, emptyList())
        // A (buggy) core that skips a row we never held: the protocol is broken, a full read is always right.
        core.put(row("m2"), 1uL)
        val bad = MessagePage({ c, b, l, k -> core.deltaCalls++; MessagePageFfi(core.rows.values.map { MessageStampFfi(it.first.id, it.second) }, emptyList(), emptyList()) }, core::full, true, false)
        bad.read("c", null, 120u, held)
        val out = bad.read("c", null, 120u, held)
        assertEquals(listOf("m1", "m2"), out.map { it.id })
        assertTrue(core.fullCalls >= 1)
    }

    @Test fun offUsesTheFullReadOnly() {
        val core = FakeCore(); core.put(row("m1"), 1uL)
        val page = MessagePage(core::delta, core::full, false, false)
        assertEquals(1, page.read("c", null, 120u, emptyList()).size)
        assertEquals(0, core.deltaCalls); assertEquals(1, core.fullCalls)
    }

    @Test fun stampsOfRowsNoLongerShownAreForgotten() {
        val core = FakeCore(); for (i in 1..9) core.put(row("m$i"), 1uL)
        val page = MessagePage(core::delta, core::full, true, false)
        val rows = page.read("c", null, 120u, emptyList())
        assertEquals(9, page.remembered())
        page.retain(rows.take(2)); assertEquals(9, page.remembered()) // small: not worth pruning
        val many = (1..300).map { row("x${it % 10}") }
        core.rows.clear(); many.indices.forEach { core.put(row("r$it"), 1uL) }
        val big = page.read("c", null, 120u, emptyList()); assertEquals(309, page.remembered())
        page.retain(big.take(5)); assertEquals(5, page.remembered())
    }
}
