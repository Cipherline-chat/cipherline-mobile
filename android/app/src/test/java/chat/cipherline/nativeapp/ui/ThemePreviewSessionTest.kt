package chat.cipherline.nativeapp.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The safe theme preview (keep / timeout / revert / restart / leave / back). Twin of iOS ThemePreviewSessionTests. */
class ThemePreviewSessionTest {
    private fun session() = ThemePreviewSession<String>(durationMs = 15_000)

    @Test fun keepEndsThePreviewAndKeepsTheTarget() {
        val s = session()
        s.start("ocean", nowMs = 1_000)
        val e = s.keep()!!
        assertEquals("ocean", e.target)
        assertEquals(ThemePreviewSession.End.Kept, e.how)
        assertTrue(e.keeps)
        assertFalse(s.isRunning)
        assertNull("a second Keep does nothing", s.keep())
    }

    @Test fun timeoutRevertsExactlyAtTheDeadlineAndNotBefore() {
        val s = session()
        s.start("ocean", nowMs = 0)
        assertNull(s.tick(14_999))
        assertTrue(s.isRunning)
        val e = s.tick(15_000)!!
        assertEquals(ThemePreviewSession.End.Timeout, e.how)
        assertFalse(e.keeps)
        assertFalse(s.isRunning)
        assertNull("nothing left to time out", s.tick(99_000))
    }

    @Test fun aLateTickStillReverts() {
        // The app was in the background past the deadline: the first tick back reverts.
        val s = session()
        s.start("ocean", nowMs = 0)
        assertEquals(ThemePreviewSession.End.Timeout, s.tick(600_000)!!.how)
    }

    @Test fun revertGoesBack() {
        val s = session()
        s.start("light", nowMs = 0)
        val e = s.revert()!!
        assertEquals(ThemePreviewSession.End.Reverted, e.how)
        assertFalse(e.keeps)
        assertFalse(s.isRunning)
    }

    @Test fun pickingAnotherThemeRestartsTheCountdown() {
        val s = session()
        val a = s.start("light", nowMs = 0)
        val b = s.start("midnight", nowMs = 10_000)
        assertTrue(b.seq > a.seq)
        assertEquals("midnight", s.running!!.target)
        assertEquals(25_000, b.deadlineMs)
        assertEquals(15, s.secondsLeft(10_000))
        assertNull("the first deadline no longer applies", s.tick(15_000))
        assertEquals(ThemePreviewSession.End.Timeout, s.tick(25_000)!!.how)
    }

    @Test fun leavingTheThemeScreenReverts() {
        val s = session()
        s.start("rose", nowMs = 0)
        val e = s.leave()!!
        assertEquals(ThemePreviewSession.End.Left, e.how)
        assertFalse(e.keeps)
        assertNull("leaving with nothing previewed does nothing", s.leave())
    }

    @Test fun backReverts() {
        val s = session()
        s.start("rose", nowMs = 0)
        assertEquals(ThemePreviewSession.End.Back, s.back()!!.how)
        assertFalse(s.isRunning)
    }

    @Test fun endsWithoutAPreviewAreNoOps() {
        val s = session()
        assertNull(s.keep()); assertNull(s.revert()); assertNull(s.leave()); assertNull(s.back()); assertNull(s.tick(1))
        assertEquals(0, s.secondsLeft(0))
    }

    @Test fun clearForgetsWithoutAnOutcome() {
        val s = session()
        s.start("dark", nowMs = 0)
        s.clear()
        assertFalse(s.isRunning)
        assertNull(s.tick(20_000))
    }

    @Test fun secondsLeftRoundsUp() {
        val s = session()
        s.start("x", nowMs = 0)
        assertEquals(15, s.secondsLeft(0))
        assertEquals(15, s.secondsLeft(1))
        assertEquals(14, s.secondsLeft(1_000))
        assertEquals(1, s.secondsLeft(14_999))
        assertEquals(0, s.secondsLeft(15_000))
    }

    @Test fun screenReaderHearsStartThenTenThenFive() {
        val n = "Ocean"
        assertEquals("Previewing theme Ocean. It goes back to your previous theme in 15 seconds unless you press Keep.", ThemePreviewSession.announcement(n, 15))
        assertEquals(ThemePreviewSession.announcement(n, 15), ThemePreviewSession.announcement(n, 11))
        assertEquals("10 seconds left to keep the theme Ocean.", ThemePreviewSession.announcement(n, 10))
        assertEquals(ThemePreviewSession.announcement(n, 10), ThemePreviewSession.announcement(n, 6))
        assertEquals("5 seconds left to keep the theme Ocean.", ThemePreviewSession.announcement(n, 5))
        assertEquals(ThemePreviewSession.announcement(n, 5), ThemePreviewSession.announcement(n, 1))
        assertEquals("", ThemePreviewSession.announcement(n, 0))
        assertEquals("Going back in 7 s", ThemePreviewSession.countdownText(7))
    }
}
