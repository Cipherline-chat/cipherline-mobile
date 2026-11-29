package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.cl_ffi.CosmeticItemStateFfi

/** profile-locks: how a picker tile reads the core's per-item state. The rules themselves are tested in the core (`cosmetic_unlock`). */
class CosmeticAccessTest {
    private fun st(id: String, unlocked: Boolean = false, claimable: Boolean = false, loading: Boolean = false, short: String = "Lv 4", reason: String = "Reach profile level 4 (you are level 1)") =
        CosmeticItemStateFfi(id = id, unlocked = unlocked, claimable = claimable, loading = loading, selectable = unlocked || claimable, shortHint = short, reason = reason)

    @Test fun lockedTileIsNotSelectableAndKeepsTheCoresReason() {
        val a = cosmeticAccess(st("kelp"), equipped = false)
        assertFalse(a.selectable)
        assertEquals("Lv 4", a.lock)
        assertEquals("Reach profile level 4 (you are level 1)", a.reason)
    }

    @Test fun loadingTileIsLockedNotOpen() {
        val a = cosmeticAccess(st("kelp", loading = true, reason = "Checking…"), equipped = false)
        assertFalse(a.selectable)
        assertTrue(a.loading)
        assertEquals("Checking…", a.reason)
    }

    @Test fun unlockedAndClaimableAreSelectable() {
        assertTrue(cosmeticAccess(st("kelp", unlocked = true, short = ""), equipped = false).selectable)
        assertTrue(cosmeticAccess(st("first-snow", claimable = true, short = "Claim free"), equipped = false).selectable)
    }

    @Test fun anItemTheCoreDoesNotKnowIsLockedUnlessItIsAlreadyOn() {
        val unknown = cosmeticAccess(null, equipped = false)
        assertFalse(unknown.selectable)
        assertEquals("Locked", unknown.lock)
        assertTrue(cosmeticAccess(null, equipped = true).selectable)
    }

    @Test fun whatIsOnStaysAnOpenNoOpTileEvenIfItLockedSince() {
        val a = cosmeticAccess(st("kelp"), equipped = true)
        assertTrue(a.selectable)
        assertEquals("", a.lock)
    }

    @Test fun everyPickerItemHasAnArtBlurbAndNoRuleOfItsOwn() {
        // The Kotlin catalog carries ids and copy only; the rule is the core's. Ids are unique and cover the server catalog's sizes.
        assertEquals(20, DECORATIONS.size)
        assertEquals(17, EFFECTS.size)
        assertEquals(DECORATIONS.size, DECORATIONS.map { it.id }.toSet().size)
        assertEquals(EFFECTS.size, EFFECTS.map { it.id }.toSet().size)
    }
}
