import XCTest

/// The Face ID loop (owner 2026-11-29) and the lock lifecycle rules (LockLifecycle.swift).
final class LockLifecycleTests: XCTestCase {
    private let five = 5   // "Lock after 5 minutes", the default
    private func usable(_ l: LockLifecycle, active: Bool = true, inFlight: Bool = false) -> Bool {
        l.shouldAutoPrompt(biometricUsable: true, appActive: active, promptInFlight: inFlight)
    }

    /// The exact reported loop: away > 5 min, back, Face ID succeeds, the sheet's inactive → active bounce must NOT lock again or ask again.
    func testFaceIdSuccessAfterTimeoutUnlocksOnceAndStaysUnlocked() {
        var l = LockLifecycle(locked: false)
        l.enteredBackground(at: 0, enabled: true, timeoutMinutes: five)
        l.becameActive(at: 600, enabled: true, timeoutMinutes: five)
        XCTAssertTrue(l.locked)
        XCTAssertTrue(usable(l))
        l.autoPromptStarted()
        // (the Face ID sheet: scene inactive — no event reaches the machine) ... success:
        l.unlock()
        l.becameActive(at: 601, enabled: true, timeoutMinutes: five)   // the bounce back to .active
        XCTAssertFalse(l.locked, "the bounce after a successful scan must not re-lock (this was the loop)")
        XCTAssertFalse(usable(l))
        // ...and any number of later bounces (Control Centre, notifications) stay unlocked too.
        for t in [700.0, 5000, 90_000] { l.becameActive(at: t, enabled: true, timeoutMinutes: five); XCTAssertFalse(l.locked) }
    }

    /// The pre-fix behaviour, written down: the timer must be consumed by the first return, never re-used.
    func testBackgroundTimeIsConsumedByTheFirstReturn() {
        var l = LockLifecycle()
        l.enteredBackground(at: 0, enabled: true, timeoutMinutes: five)
        l.becameActive(at: 10, enabled: true, timeoutMinutes: five)
        XCTAssertNil(l.backgroundedAt)
        XCTAssertFalse(l.locked)
        l.becameActive(at: 10_000, enabled: true, timeoutMinutes: five)
        XCTAssertFalse(l.locked, "an inactive → active bounce long after a short trip away is not a timeout")
    }

    func testTimeoutBoundaries() {
        for (away, expect) in [(299.0, false), (300.0, true), (301.0, true)] {
            var l = LockLifecycle()
            l.enteredBackground(at: 1000, enabled: true, timeoutMinutes: five)
            l.becameActive(at: 1000 + away, enabled: true, timeoutMinutes: five)
            XCTAssertEqual(l.locked, expect, "away \(away) s")
        }
    }

    func testManualOnlyAndDisabledNeverLockOnReturn() {
        for (enabled, timeout) in [(true, 0), (false, 5), (false, -1)] {
            var l = LockLifecycle()
            l.enteredBackground(at: 0, enabled: enabled, timeoutMinutes: timeout)
            l.becameActive(at: 100_000, enabled: enabled, timeoutMinutes: timeout)
            XCTAssertFalse(l.locked, "enabled \(enabled) timeout \(timeout)")
        }
    }

    func testAsSoonAsILeaveLocksOnBackgroundNotOnInactive() {
        var l = LockLifecycle()
        l.becameActive(at: 5, enabled: true, timeoutMinutes: -1)   // inactive → active without leaving: nothing
        XCTAssertFalse(l.locked)
        l.enteredBackground(at: 10, enabled: true, timeoutMinutes: -1)
        XCTAssertTrue(l.locked)
        l.becameActive(at: 11, enabled: true, timeoutMinutes: -1)
        XCTAssertTrue(l.locked)
        XCTAssertTrue(usable(l))
        l.autoPromptStarted(); l.unlock()
        l.becameActive(at: 12, enabled: true, timeoutMinutes: -1)
        XCTAssertFalse(l.locked, "the Face ID sheet's bounce does not re-lock with \"As soon as I leave\" either")
    }

    /// A cancelled / failed scan falls back to the PIN pad: no automatic second prompt on the bounce (or ever, until the next lock event).
    func testCancelledScanIsNotReAskedAutomatically() {
        var l = LockLifecycle(locked: true)
        XCTAssertTrue(usable(l), "launch with a lock: one automatic prompt")
        l.autoPromptStarted()
        // user taps "Use PIN": still locked
        l.becameActive(at: 1, enabled: true, timeoutMinutes: five)
        XCTAssertTrue(l.locked)
        XCTAssertFalse(usable(l), "one automatic prompt per lock event")
        l.lock()   // "Lock now" / the phone locking while already locked: not a new event
        XCTAssertFalse(usable(l))
    }

    func testReturningToAStillLockedAppGetsOneNewPrompt() {
        var l = LockLifecycle(locked: true)
        l.autoPromptStarted()
        l.enteredBackground(at: 0, enabled: true, timeoutMinutes: five)
        l.becameActive(at: 30, enabled: true, timeoutMinutes: five)
        XCTAssertTrue(usable(l))
        l.autoPromptStarted()
        XCTAssertFalse(usable(l))
    }

    func testAutoPromptOnlyWhileActiveUsableAndNotInFlight() {
        let l = LockLifecycle(locked: true)
        XCTAssertFalse(usable(l, active: false), "a lock window built in the background waits for the app to be active")
        XCTAssertFalse(usable(l, inFlight: true))
        XCTAssertFalse(l.shouldAutoPrompt(biometricUsable: false, appActive: true, promptInFlight: false))
        XCTAssertFalse(LockLifecycle(locked: false).shouldAutoPrompt(biometricUsable: true, appActive: true, promptInFlight: false), "nothing to unlock")
    }

    func testNewLockAfterUnlockArmsAgainAndUnlockDisarms() {
        var l = LockLifecycle(locked: false)
        l.lock(); XCTAssertTrue(usable(l))
        l.unlock(); XCTAssertFalse(l.locked); XCTAssertFalse(l.autoPromptArmed)
        l.lock(); XCTAssertTrue(usable(l), "Lock now after unlocking is a new lock event")
    }
}
