package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.cl_ffi.RoleIconFfi
import uniffi.cl_ffi.SrvRoleFfi

/** Desktop `memberRoleChips` (Server settings > Members): highest position first, at most `max`, the rest counted. */
class RoleChipsTest {
    private fun r(id: String, pos: Long, icon: RoleIconFfi? = null) = SrvRoleFfi(roleId = id, name = id, color = null, position = pos, hoisted = false, icon = icon)
    private val roles = listOf(r("low", 1000), r("top", 5000), r("mid", 3000), r("a", 2000), r("b", 1500))

    @Test fun highestFirstAndCapped() {
        val s = memberRoleChips(roles, listOf("low", "top", "mid", "a", "b"), 3)
        assertEquals(listOf("top", "mid", "a"), s.shown.map { it.roleId })
        assertEquals(2, s.more)
    }

    @Test fun onlyTheRolesTheMemberHolds() {
        val s = memberRoleChips(roles, listOf("low", "mid", "unknown"), 3)
        assertEquals(listOf("mid", "low"), s.shown.map { it.roleId })
        assertEquals(0, s.more)
    }

    @Test fun nothingHeldMeansNothing() {
        assertEquals(RoleChipSet(emptyList(), 0), memberRoleChips(roles, emptyList(), 3))
        assertEquals(RoleChipSet(emptyList(), 0), memberRoleChips(emptyList(), listOf("top"), 3))
    }

    @Test fun maxZeroOrNegativeShowsNoneAndCountsAll() {
        assertEquals(2, memberRoleChips(roles, listOf("top", "mid"), 0).more)
        assertEquals(RoleChipSet(emptyList(), 2), memberRoleChips(roles, listOf("top", "mid"), -4))
    }

    @Test fun equalPositionsKeepListOrder() {
        val tie = listOf(r("first", 1000), r("second", 1000))
        assertEquals(listOf("first", "second"), memberRoleChips(tie, listOf("second", "first"), 3).shown.map { it.roleId })
    }

    @Test fun theChipCarriesTheRolesOwnIcon() {
        val ic = RoleIconFfi(roleId = "top", roleName = "top", emoji = "🛡️", imageId = null, label = "top role icon")
        val s = memberRoleChips(listOf(r("top", 5000, ic)), listOf("top"), 3)
        assertEquals("top role icon", s.shown.single().icon?.label)
    }
}
