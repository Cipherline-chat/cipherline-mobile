package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FriendPickTest {
    private data class P(val id: String, val name: String, val tag: String)
    private val people = listOf(P("1", "alice", "alice#0001"), P("2", "Bob", "Bob#0042"), P("3", "ALBERT", "ALBERT#7777"), P("4", "carol", "carol#0042"))
    private fun vis(q: String, keep: Set<String> = emptySet()) = FriendPick.visible(people, q, keep, { it.id }, { listOf(it.name, it.tag) }).map { it.id }

    @Test fun emptyAndBlankQueryShowEveryone() { assertEquals(listOf("1", "2", "3", "4"), vis("")); assertEquals(listOf("1", "2", "3", "4"), vis("   ")) }
    @Test fun caseInsensitiveContains() { assertEquals(listOf("1", "3"), vis("AL")); assertEquals(listOf("2"), vis("bo")) }
    @Test fun trimsTheQuery() = assertEquals(listOf("2"), vis("  bob "))
    @Test fun matchesTheTagDiscriminator() = assertEquals(listOf("2", "4"), vis("#0042"))
    @Test fun selectedStayVisibleWhileFiltering() = assertEquals(listOf("3", "2"), vis("albert", keep = setOf("2")))
    @Test fun noMatchCountsOnlyRealMatches() {
        assertEquals(0, FriendPick.matchCount(people, "zzq") { listOf(it.name, it.tag) })
        assertEquals(listOf("2"), vis("zzq", keep = setOf("2")))
    }
    @Test fun nullNamesNeverMatch() { assertFalse(FriendPick.matches("x", listOf(null))); assertTrue(FriendPick.matches("", listOf(null))) }
    @Test fun wording() = assertEquals("No friends match “zzq”", FriendPick.noMatch(" zzq "))
}
