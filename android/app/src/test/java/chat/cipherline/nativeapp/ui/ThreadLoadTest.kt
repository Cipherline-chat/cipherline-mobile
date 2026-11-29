package chat.cipherline.nativeapp.ui

import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class ThreadLoadTest {
    @Test fun a_channel_with_no_rows_shows_a_spinner_while_its_first_fetch_runs_never_a_blank_feed() {
        // channel-blank: before, a loading channel with no rows drew nothing at all.
        assertEquals(FeedFill.Spinner, feedFill(empty = true, isChannel = true, loading = true, held = false))
        assertEquals(FeedFill.Empty, feedFill(empty = true, isChannel = true, loading = false, held = false), "settled and empty: the empty-channel copy")
        assertEquals(FeedFill.None, feedFill(empty = true, isChannel = true, loading = true, held = true), "the key-wait layer owns the screen")
        assertEquals(FeedFill.None, feedFill(empty = false, isChannel = true, loading = true, held = false), "rows in hand always win")
        assertEquals(FeedFill.Empty, feedFill(empty = true, isChannel = false, loading = false, held = false), "a new DM / group: its empty copy")
    }

    @Test fun the_history_fetch_stops_waiting_for_a_slow_key_pull_but_the_pull_runs_on() = runBlocking {
        var pulled = false
        val pull = launch { delay(600); pulled = true }
        val t0 = System.nanoTime()
        awaitAtMost(100, pull)
        val waited = (System.nanoTime() - t0) / 1_000_000
        assertTrue(waited < 500, "waited $waited ms: the wait is bounded")
        assertTrue(!pulled && pull.isActive, "the pull was not cancelled")
        pull.join()
        assertTrue(pulled, "and it finished on its own")
        // A fast pull is waited for in full (keys first, as before).
        var fast = false
        val quick = launch { delay(20); fast = true }
        awaitAtMost(2_000, quick)
        assertTrue(fast)
    }
}
