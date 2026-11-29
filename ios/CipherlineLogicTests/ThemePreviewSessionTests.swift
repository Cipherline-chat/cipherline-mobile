import XCTest

/// The safe theme preview (keep / timeout / revert / restart / leave / back). Twin of Android ThemePreviewSessionTest.
final class ThemePreviewSessionTests: XCTestCase {
    private func session() -> ThemePreviewSession<String> { ThemePreviewSession<String>(durationMs: 15_000) }

    func testKeepEndsThePreviewAndKeepsTheTarget() {
        var s = session()
        s.start("ocean", nowMs: 1_000)
        let e = s.keep()
        XCTAssertEqual(e?.target, "ocean")
        XCTAssertEqual(e?.how, .kept)
        XCTAssertEqual(e?.keeps, true)
        XCTAssertFalse(s.isRunning)
        XCTAssertNil(s.keep(), "a second Keep does nothing")
    }

    func testTimeoutRevertsExactlyAtTheDeadlineAndNotBefore() {
        var s = session()
        s.start("ocean", nowMs: 0)
        XCTAssertNil(s.tick(nowMs: 14_999))
        XCTAssertTrue(s.isRunning)
        let e = s.tick(nowMs: 15_000)
        XCTAssertEqual(e?.how, .timeout)
        XCTAssertEqual(e?.keeps, false)
        XCTAssertFalse(s.isRunning)
        XCTAssertNil(s.tick(nowMs: 99_000), "nothing left to time out")
    }

    func testALateTickStillReverts() {
        // The app was in the background past the deadline: the first tick back reverts.
        var s = session()
        s.start("ocean", nowMs: 0)
        XCTAssertEqual(s.tick(nowMs: 600_000)?.how, .timeout)
    }

    func testRevertGoesBack() {
        var s = session()
        s.start("light", nowMs: 0)
        let e = s.revert()
        XCTAssertEqual(e?.how, .reverted)
        XCTAssertEqual(e?.keeps, false)
        XCTAssertFalse(s.isRunning)
    }

    func testPickingAnotherThemeRestartsTheCountdown() {
        var s = session()
        let a = s.start("light", nowMs: 0)
        let b = s.start("midnight", nowMs: 10_000)
        XCTAssertGreaterThan(b.seq, a.seq)
        XCTAssertEqual(s.running?.target, "midnight")
        XCTAssertEqual(b.deadlineMs, 25_000)
        XCTAssertEqual(s.secondsLeft(nowMs: 10_000), 15)
        XCTAssertNil(s.tick(nowMs: 15_000), "the first deadline no longer applies")
        XCTAssertEqual(s.tick(nowMs: 25_000)?.how, .timeout)
    }

    func testLeavingTheThemeScreenReverts() {
        var s = session()
        s.start("rose", nowMs: 0)
        let e = s.leave()
        XCTAssertEqual(e?.how, .left)
        XCTAssertEqual(e?.keeps, false)
        XCTAssertNil(s.leave(), "leaving with nothing previewed does nothing")
    }

    func testBackReverts() {
        var s = session()
        s.start("rose", nowMs: 0)
        XCTAssertEqual(s.back()?.how, .back)
        XCTAssertFalse(s.isRunning)
    }

    func testEndsWithoutAPreviewAreNoOps() {
        var s = session()
        XCTAssertNil(s.keep()); XCTAssertNil(s.revert()); XCTAssertNil(s.leave()); XCTAssertNil(s.back()); XCTAssertNil(s.tick(nowMs: 1))
        XCTAssertEqual(s.secondsLeft(nowMs: 0), 0)
    }

    func testClearForgetsWithoutAnOutcome() {
        var s = session()
        s.start("dark", nowMs: 0)
        s.clear()
        XCTAssertFalse(s.isRunning)
        XCTAssertNil(s.tick(nowMs: 20_000))
    }

    func testSecondsLeftRoundsUp() {
        var s = session()
        s.start("x", nowMs: 0)
        XCTAssertEqual(s.secondsLeft(nowMs: 0), 15)
        XCTAssertEqual(s.secondsLeft(nowMs: 1), 15)
        XCTAssertEqual(s.secondsLeft(nowMs: 1_000), 14)
        XCTAssertEqual(s.secondsLeft(nowMs: 14_999), 1)
        XCTAssertEqual(s.secondsLeft(nowMs: 15_000), 0)
    }

    func testScreenReaderHearsStartThenTenThenFive() {
        let n = "Ocean"
        XCTAssertEqual(ThemePreviewCopy.announcement(name: n, secondsLeft: 15), "Previewing theme Ocean. It goes back to your previous theme in 15 seconds unless you press Keep.")
        XCTAssertEqual(ThemePreviewCopy.announcement(name: n, secondsLeft: 11), ThemePreviewCopy.announcement(name: n, secondsLeft: 15))
        XCTAssertEqual(ThemePreviewCopy.announcement(name: n, secondsLeft: 10), "10 seconds left to keep the theme Ocean.")
        XCTAssertEqual(ThemePreviewCopy.announcement(name: n, secondsLeft: 6), ThemePreviewCopy.announcement(name: n, secondsLeft: 10))
        XCTAssertEqual(ThemePreviewCopy.announcement(name: n, secondsLeft: 5), "5 seconds left to keep the theme Ocean.")
        XCTAssertEqual(ThemePreviewCopy.announcement(name: n, secondsLeft: 1), ThemePreviewCopy.announcement(name: n, secondsLeft: 5))
        XCTAssertEqual(ThemePreviewCopy.announcement(name: n, secondsLeft: 0), "")
        XCTAssertEqual(ThemePreviewCopy.countdown(7), "Going back in 7 s")
        XCTAssertEqual(ThemePreviewCopy.title(n), "Previewing Ocean")
    }
}
