package chat.cipherline.nativeapp.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class BgLedgerTest {
    private val h = BgLedger.HOUR_MS

    @Test fun `counts and time add up per key`() {
        val l = BgLedger()
        l.add(1000, "wake_pass", 1, 2_000); l.add(2000, "wake_pass", 1, 3_000); l.add(2000, "fcm:wake")
        assertEquals(2L to 5_000L, l.total(5000, "wake_pass"))
        assertEquals(1L to 0L, l.total(5000, "fcm:wake"))
        assertEquals(0L to 0L, l.total(5000, "nothing"))
    }

    @Test fun `a span that crosses an hour is split and totals the same`() {
        val l = BgLedger()
        l.addSpan("fgs:call", h - 60_000, h + 120_000)
        assertEquals(0L to 180_000L, l.total(h + 200_000, "fgs:call"))
    }

    @Test fun `only the last 24 hours are kept`() {
        val l = BgLedger()
        l.add(0, "old"); l.add(30 * h, "new")
        assertEquals(0L to 0L, l.total(30 * h, "old"))
        assertEquals(listOf("new"), l.keys(30 * h))
    }

    @Test fun `encode then decode is lossless and survives junk lines`() {
        val l = BgLedger()
        l.add(5 * h, "wake_pass", 3, 9_000); l.addSpan("fgs:transfer", 5 * h, 5 * h + 90_000)
        val back = BgLedger.decode(l.encode() + "\nnot a row\n1|x|y|z")
        assertEquals(l.total(6 * h, "wake_pass"), back.total(6 * h, "wake_pass"))
        assertEquals(l.total(6 * h, "fgs:transfer"), back.total(6 * h, "fgs:transfer"))
        assertEquals(BgLedger().encode(), BgLedger.decode(null).encode())
    }

    @Test fun `the retry budget counts the clock hour only`() {
        val l = BgLedger()
        repeat(4) { l.add(10 * h + it, "retry_worker") }
        assertEquals(4L, l.countThisHour(10 * h + 500, "retry_worker"))
        assertEquals(0L, l.countThisHour(11 * h, "retry_worker"))
    }

    @Test fun `report lines name the cause with count and time`() {
        val l = BgLedger()
        l.add(0, "wake_pass", 41, 130_000); l.add(0, "retry_gave_up")
        val lines = l.lines(1000)
        assertTrue("wake_pass: 41 x, 2 min 10 s" in lines, lines.toString())
        assertTrue("retry_gave_up: 1 x" in lines, lines.toString())
    }
}
