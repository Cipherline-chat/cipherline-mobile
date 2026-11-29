package chat.cipherline.nativeapp.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** Owner 2026-11-20 / desktop rolePickerModel: a search appears above 10 roles, never at 10. */
class RoleSearchTest {
    @Test fun thresholdBoundary() {
        assertEquals(10, ROLE_SEARCH_THRESHOLD)
        assertFalse(showRoleSearch(0))
        assertFalse(showRoleSearch(10))
        assertTrue(showRoleSearch(11))
    }

    @Test fun filterIsCaseInsensitiveSubstringAndKeepsPicked() {
        val roles = listOf("Moderators", "Mods-EU", "Artists", "Bots")
        assertEquals(roles, filterRoles(roles, "  ", { it }))
        assertEquals(listOf("Moderators", "Mods-EU"), filterRoles(roles, "MOD", { it }))
        assertEquals(listOf("Artists"), filterRoles(roles, "tist", { it }))
        assertEquals(emptyList(), filterRoles(roles, "zzz", { it }))
        // A picked role stays visible (and checked) while the list is filtered.
        assertEquals(listOf("Moderators", "Bots"), filterRoles(roles, "moder", { it }, keep = { it == "Bots" }))
    }
}
