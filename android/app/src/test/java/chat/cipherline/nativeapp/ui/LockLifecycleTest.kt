package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The biometric unlock loop (owner 2026-11-29) and the lock lifecycle rules (LockLifecycle.kt). Twin of iOS LockLifecycleTests. */
class LockLifecycleTest {
    private val five = 5
    private fun LockLifecycle.auto(resumed: Boolean = true, inFlight: Boolean = false) = shouldAutoPrompt(true, resumed, inFlight)

    @Test fun successAfterTimeoutUnlocksOnceAndAResumeDoesNotRelock() {
        val l = LockLifecycle(false)
        l.enteredBackground(0, true, five)
        l.becameActive(600_000, true, five)
        assertTrue(l.locked); assertTrue(l.auto())
        l.autoPromptStarted()
        l.unlock()
        l.becameActive(601_000, true, five)
        assertFalse("a bounce after a successful scan must not re-lock", l.locked)
        assertFalse(l.auto())
        for (t in listOf(700_000L, 5_000_000L, 90_000_000L)) { l.becameActive(t, true, five); assertFalse(l.locked) }
    }

    @Test fun backgroundTimeIsConsumedByTheFirstReturn() {
        val l = LockLifecycle()
        l.enteredBackground(0, true, five)
        l.becameActive(10_000, true, five)
        assertNull(l.backgroundedAt); assertFalse(l.locked)
        l.becameActive(10_000_000, true, five)
        assertFalse(l.locked)
    }

    @Test fun timeoutBoundaries() {
        for ((away, expect) in listOf(299_999L to false, 300_000L to true, 300_001L to true)) {
            val l = LockLifecycle()
            l.enteredBackground(1_000, true, five)
            l.becameActive(1_000 + away, true, five)
            assertEquals("away $away ms", expect, l.locked)
        }
    }

    @Test fun manualOnlyAndDisabledNeverLockOnReturn() {
        for ((enabled, timeout) in listOf(true to 0, false to 5, false to -1)) {
            val l = LockLifecycle()
            l.enteredBackground(0, enabled, timeout)
            l.becameActive(100_000_000, enabled, timeout)
            assertFalse("enabled $enabled timeout $timeout", l.locked)
        }
    }

    @Test fun asSoonAsILeaveLocksOnStopNotOnPause() {
        val l = LockLifecycle()
        l.becameActive(5, true, -1)
        assertFalse(l.locked)
        l.enteredBackground(10, true, -1)
        assertTrue(l.locked)
        l.becameActive(11, true, -1)
        assertTrue(l.auto())
        l.autoPromptStarted(); l.unlock()
        l.becameActive(12, true, -1)
        assertFalse(l.locked)
    }

    /** "Use PIN" / a failed scan: still locked, and the onResume that follows must not start another prompt. */
    @Test fun cancelledScanIsNotReAskedAutomatically() {
        val l = LockLifecycle(true)
        assertTrue(l.auto())
        l.autoPromptStarted()
        repeat(5) { assertFalse("resume #$it", l.auto()) }
        l.lock()
        assertFalse("locking an already locked app is not a new event", l.auto())
        assertTrue(l.locked)
    }

    @Test fun returningToAStillLockedAppGetsOneNewPrompt() {
        val l = LockLifecycle(true)
        l.autoPromptStarted()
        l.enteredBackground(0, true, five)
        l.becameActive(30_000, true, five)
        assertTrue(l.auto())
        l.autoPromptStarted()
        assertFalse(l.auto())
    }

    @Test fun autoPromptOnlyWhileResumedUsableAndNotInFlight() {
        val l = LockLifecycle(true)
        assertFalse(l.auto(resumed = false))
        assertFalse(l.auto(inFlight = true))
        assertFalse(l.shouldAutoPrompt(false, true, false))
        assertFalse(LockLifecycle(false).shouldAutoPrompt(true, true, false))
    }

    @Test fun newLockAfterUnlockArmsAgain() {
        val l = LockLifecycle(false)
        l.lock(); assertTrue(l.auto())
        l.unlock(); assertFalse(l.locked); assertFalse(l.autoPromptArmed)
        l.lock(); assertTrue(l.auto())
    }
}
