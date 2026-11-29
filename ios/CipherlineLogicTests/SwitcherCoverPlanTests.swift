import XCTest

/// B5: the app-switcher cover follows Screen Lock, not only "Hide from screenshots & recordings".
final class SwitcherCoverPlanTests: XCTestCase {
    func testWindowIsUpWhenEitherProtectionIsOn() {
        XCTAssertTrue(SwitcherCoverPlan.windowNeeded(shield: false, screenLockOn: true), "Screen Lock alone (the audit's gap: the shield defaults off)")
        XCTAssertTrue(SwitcherCoverPlan.windowNeeded(shield: true, screenLockOn: false))
        XCTAssertTrue(SwitcherCoverPlan.windowNeeded(shield: true, screenLockOn: true))
        XCTAssertFalse(SwitcherCoverPlan.windowNeeded(shield: false, screenLockOn: false), "neither: no cover (today's behaviour)")
    }

    func testOverlayOnlyCoversRecordingForTheShield() {
        // Not active (the app switcher, control centre, an incoming call banner) with Screen Lock on: covered.
        XCTAssertTrue(SwitcherCoverPlan.overlayNeeded(shield: false, screenLockOn: true, captured: false, active: false))
        // Active and not being recorded: never covered by either protection.
        XCTAssertFalse(SwitcherCoverPlan.overlayNeeded(shield: false, screenLockOn: true, captured: false, active: true))
        XCTAssertFalse(SwitcherCoverPlan.overlayNeeded(shield: true, screenLockOn: true, captured: false, active: true))
        // Screen recording hides the app only with the shield; Screen Lock alone does not blank a recording.
        XCTAssertTrue(SwitcherCoverPlan.overlayNeeded(shield: true, screenLockOn: false, captured: true, active: true))
        XCTAssertFalse(SwitcherCoverPlan.overlayNeeded(shield: false, screenLockOn: true, captured: true, active: true))
        XCTAssertFalse(SwitcherCoverPlan.overlayNeeded(shield: false, screenLockOn: false, captured: true, active: false))
    }
}
