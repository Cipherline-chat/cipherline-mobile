package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.ui.FirstRunOffers.Sheet
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * Owner bug (Android build 3309, 2026-11-29): "After signing into an existing account [on a fresh install] I was not prompted to transfer
 * data." The storage question goes first and every first-run sheet waits for `DeviceSetupGate.pending`; after the question was saved the gate
 * stayed up for the rest of the session, so "Bring your history over?" never came.
 */
class FirstRunOffersTest {
    @After fun clean() { DeviceSetupGate.reset() }

    /** MainActivity's decision with this session's gate. */
    private fun sheet(history: Boolean, backup: Boolean = false, lockUp: Boolean = false, nearWaiting: Boolean = false) =
        FirstRunOffers.sheet(signedIn = true, lockUp = lockUp, storagePending = DeviceSetupGate.pending.value, nearWaiting = nearWaiting, historyOffer = history, backupOffer = backup)

    @Test fun `existing account on a new device - storage question, then the transfer offer`() {
        DeviceSetupGate.reset()                       // sign-in: nothing may jump the queue before the check
        assertEquals(Sheet.None, sheet(history = true))
        DeviceSetupGate.checked(needed = true)        // onboarding resolved as not needed; this device never chose: the question is up
        assertEquals(Sheet.None, sheet(history = true, backup = true))
        DeviceSetupGate.answered()                    // Save / Use recommended
        assertFalse("the gate must come down once the question is answered", DeviceSetupGate.pending.value)
        assertEquals(Sheet.History, sheet(history = true, backup = true))
    }

    @Test fun `existing account whose other devices hold nothing - no transfer offer, the backup offer may follow`() {
        DeviceSetupGate.checked(needed = true); DeviceSetupGate.answered()
        assertEquals(Sheet.Backup, sheet(history = false, backup = true))
        assertEquals(Sheet.None, sheet(history = false, backup = false))
    }

    @Test fun `new account - storage chosen in onboarding, no transfer offer`() {
        DeviceSetupGate.reset()
        // Onboarding is up (its own Storage step): the standalone check does not run, the gate holds everything.
        assertEquals(Sheet.None, sheet(history = false))
        DeviceSetupGate.checked(needed = false)       // onboarding finished: its choice satisfies the device question
        assertFalse(DeviceSetupGate.pending.value)
        assertEquals(Sheet.None, sheet(history = false)) // the core offers nothing: the account has no other device
    }

    @Test fun `never over a lock screen or a recovery wait, and only one sheet at a time`() {
        DeviceSetupGate.checked(needed = false)
        assertEquals(Sheet.None, sheet(history = true, lockUp = true))
        assertEquals(Sheet.None, sheet(history = true, nearWaiting = true))
        assertEquals(Sheet.History, sheet(history = true, backup = true))
        assertEquals(Sheet.None, FirstRunOffers.sheet(false, false, false, false, historyOffer = true, backupOffer = true))
    }

    @Test fun `a new session puts the gate back up`() {
        DeviceSetupGate.checked(needed = true); DeviceSetupGate.answered()
        DeviceSetupGate.reset()
        assertTrue(DeviceSetupGate.pending.value)
        assertEquals(Sheet.None, sheet(history = true))
    }

    /** The wiring: the save path lowers the gate, the sign-out reset raises it, MainActivity decides through [FirstRunOffers]. */
    @Test fun `the storage prompt, account reset and MainActivity are wired to the gate`() {
        val root = listOf(File("src/main/java"), File("app/src/main/java")).first { it.isDirectory }
        val setup = File(root, "chat/cipherline/nativeapp/ui/DeviceStorageSetup.kt").readText()
        assertTrue("save success must call DeviceSetupGate.answered()", Regex("""isSuccess\) \{[^}]*DeviceSetupGate\.answered\(\)""").containsMatchIn(setup))
        assertTrue(setup.contains("DeviceSetupGate.checked(needed)"))
        assertTrue(File(root, "chat/cipherline/nativeapp/core/AccountScope.kt").readText().contains("DeviceSetupGate.reset()"))
        val main = File(root, "chat/cipherline/nativeapp/MainActivity.kt").readText()
        assertTrue(main.contains("FirstRunOffers.sheet("))
        assertFalse("no second, hand-written copy of the offer condition", main.contains("historyOffer && !storageQuestionOpen"))
    }
}
