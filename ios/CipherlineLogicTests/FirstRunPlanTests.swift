import XCTest

/// ios-verify-fixes #6: first-run surfaces one at a time, in order; the notification prompt never over an app sheet.
final class FirstRunPlanTests: XCTestCase {
    private func fresh() -> FirstRunPlan.State {
        FirstRunPlan.State(onboardingDone: true, storagePending: true, historyOffer: true, backupOffer: true, notificationsUnasked: true, deviceReview: true)
    }

    func testFreshSignInWalksTheStepsInOrder() {
        var s = fresh()
        XCTAssertEqual(FirstRunPlan.step(s), .storage)
        s.storagePending = false
        XCTAssertEqual(FirstRunPlan.step(s), .history)
        s.historyOffer = false
        XCTAssertEqual(FirstRunPlan.step(s), .backup)
        s.backupOffer = false
        XCTAssertEqual(FirstRunPlan.step(s), .notifications)
        s.notificationsUnasked = false
        XCTAssertEqual(FirstRunPlan.step(s), .deviceReview)
        s.deviceReview = false
        XCTAssertEqual(FirstRunPlan.step(s), .done)
    }

    func testOnboardingComesFirst() {
        var s = fresh(); s.onboardingDone = false
        XCTAssertEqual(FirstRunPlan.step(s), .onboarding)
    }

    func testNotificationPromptWaitsForTheStorageCardAndOffers() {
        var s = fresh()
        XCTAssertFalse(FirstRunPlan.mayAskNotifications(s, sheetUp: false))   // storage card first
        s.storagePending = false
        XCTAssertFalse(FirstRunPlan.mayAskNotifications(s, sheetUp: false))   // history offer
        s.historyOffer = false; s.backupOffer = false
        XCTAssertTrue(FirstRunPlan.mayAskNotifications(s, sheetUp: false))
    }

    func testNotificationPromptNeverOverAnAppSheet() {
        var s = fresh(); s.storagePending = false; s.historyOffer = false; s.backupOffer = false
        XCTAssertFalse(FirstRunPlan.mayAskNotifications(s, sheetUp: true))
    }

    func testDeviceReviewCardWaitsUntilTheNotificationQuestionIsAnswered() {
        var s = fresh()
        XCTAssertFalse(FirstRunPlan.mayShowDeviceReview(s))
        s.storagePending = false; s.historyOffer = false; s.backupOffer = false
        XCTAssertFalse(FirstRunPlan.mayShowDeviceReview(s))
        s.notificationsUnasked = nil
        XCTAssertFalse(FirstRunPlan.mayShowDeviceReview(s), "not known yet = still to ask")
        s.notificationsUnasked = false
        XCTAssertTrue(FirstRunPlan.mayShowDeviceReview(s))
    }

    func testAReturningDeviceHasNothingToSequence() {
        let s = FirstRunPlan.State(onboardingDone: true, storagePending: false, historyOffer: false, backupOffer: false, notificationsUnasked: false, deviceReview: false)
        XCTAssertEqual(FirstRunPlan.step(s), .done)
        XCTAssertTrue(FirstRunPlan.mayShowDeviceReview(s))
        XCTAssertFalse(FirstRunPlan.mayAskNotifications(s, sheetUp: false))
    }

    // ── signin-transfer (owner, 2026-11-29): "After signing into an existing account I was not prompted to transfer data." ──

    private var iosRoot: URL { URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent() }

    /// Existing account, fresh install: onboarding resolves as not needed, the storage question comes up, and once it is answered the
    /// transfer offer is next (the core offers it when this device has no history and the account lists another device).
    func testExistingAccountOnANewDeviceGetsTheTransferOfferRightAfterTheStorageQuestion() {
        var s = FirstRunPlan.State(onboardingDone: true, storagePending: true, historyOffer: true, backupOffer: true, notificationsUnasked: true, deviceReview: true)
        XCTAssertEqual(FirstRunPlan.step(s), .storage)
        s.storagePending = false   // Save / Use recommended: DeviceStorageSetup's done path lowers DeviceSetupGate.pending
        XCTAssertEqual(FirstRunPlan.step(s), .history, "the transfer offer comes before the backup offer and the notification prompt")
        XCTAssertFalse(FirstRunPlan.mayAskNotifications(s, sheetUp: false))
    }

    /// Existing account whose other devices hold nothing / no other device: no transfer offer; the backup offer may follow.
    func testExistingAccountWithoutAnotherDeviceSkipsTheTransferOffer() {
        let s = FirstRunPlan.State(onboardingDone: true, storagePending: false, historyOffer: false, backupOffer: true, notificationsUnasked: true, deviceReview: false)
        XCTAssertEqual(FirstRunPlan.step(s), .backup)
    }

    /// New account: onboarding first (its own Storage step answers the device question), and no transfer offer after it.
    func testNewAccountIsNeverOfferedTheTransfer() {
        var s = FirstRunPlan.State(onboardingDone: false, storagePending: true, historyOffer: false, backupOffer: false, notificationsUnasked: true, deviceReview: false)
        XCTAssertEqual(FirstRunPlan.step(s), .onboarding)
        s.onboardingDone = true; s.storagePending = false
        XCTAssertEqual(FirstRunPlan.step(s), .notifications)
    }

    /// The storage card's done path must lower the gate the offers wait on (Android lost exactly this and the offer never came).
    func testTheStorageCardLowersTheGateWhenAnswered() throws {
        let src = try String(contentsOf: iosRoot.appendingPathComponent("Cipherline/UI/DeviceStorageSetup.swift"), encoding: .utf8)
        XCTAssertTrue(src.contains("DeviceStorageSetupView { needed = false; DeviceSetupGate.shared.pending = false }"))
        let app = try String(contentsOf: iosRoot.appendingPathComponent("Cipherline/CipherlineApp.swift"), encoding: .utf8)
        XCTAssertTrue(app.contains("!deviceSetup.pending && historyOffer"), "the history sheet waits for the storage card, and only for it")
    }
}
