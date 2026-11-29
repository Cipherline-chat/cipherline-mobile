package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals

/** Owner 2026-11-26: the channel list's "Happening now" shows only the OPEN server's calls. */
class HappeningNowScopeTest {
    private data class Row(val server: String, val title: String)
    private val pick = { r: Row -> r.server }

    @Test fun aCallInAnotherServerDoesNotLeakIntoTheOpenServer() {
        val all = listOf(Row("B", "Lounge"), Row("A", "Standup"))
        assertEquals(listOf(Row("A", "Standup")), scopeHappeningNow(all, "A", false, pick))
    }

    @Test fun onlyOtherServersMeansNothingToShow() {
        assertEquals(emptyList(), scopeHappeningNow(listOf(Row("B", "Lounge")), "A", false, pick))
    }

    @Test fun myOwnCallInAnotherServerIsNotListedHereToo() {
        // The return-to-call pill/bar is the affordance for it, not this section.
        assertEquals(emptyList(), scopeHappeningNow(listOf(Row("B", "My call")), "A", false, pick))
    }

    @Test fun threeOrMoreCallsInTheOpenServerAreSummarisedNotListed() {
        val all = listOf(Row("A", "1"), Row("A", "2"), Row("A", "3"), Row("B", "x"))
        assertEquals(emptyList(), scopeHappeningNow(all, "A", true, pick))
    }

    @Test fun orderIsKept() {
        val all = listOf(Row("A", "new"), Row("B", "mid"), Row("A", "old"))
        assertEquals(listOf("new", "old"), scopeHappeningNow(all, "A", false, pick).map { it.title })
    }
}
