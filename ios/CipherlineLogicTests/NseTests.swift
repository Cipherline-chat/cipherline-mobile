import XCTest

/// ios-nse: the Notification Service Extension's pure decisions (Core/NsePlan.swift) and the one-time database move into the App
/// Group container (Core/SharedStore.swift, driven here against temporary directories).
final class NsePlanTests: XCTestCase {
    func testOutcome() {
        XCTAssertEqual(NsePlan.outcome(opened: false, signedIn: true, notices: 3), .fallback, "core not open: the generic text stands")
        XCTAssertEqual(NsePlan.outcome(opened: true, signedIn: false, notices: 3), .fallback)
        XCTAssertEqual(NsePlan.outcome(opened: true, signedIn: true, notices: 0), .quiet, "nothing to announce: quiet, never a wrong banner")
        XCTAssertEqual(NsePlan.outcome(opened: true, signedIn: true, notices: 2), .announce)
    }

    func testOnlyWakesAreRewritten() {
        XCTAssertTrue(NsePlan.handles(pushType: "wake"))
        for t in [nil, "call", "call_end", "read_sync", "security_alert"] { XCTAssertFalse(NsePlan.handles(pushType: t)) }
    }

    func testPreviewFollowsTheSettingAndTheLockScreenRule() {
        XCTAssertEqual(NsePlan.effectivePreview(preview: nil, lockMode: "show", locked: false), "full")
        XCTAssertEqual(NsePlan.effectivePreview(preview: "sender_only", lockMode: "show", locked: true), "sender_only")
        XCTAssertEqual(NsePlan.effectivePreview(preview: "full", lockMode: "hide", locked: true), "hidden")
        XCTAssertEqual(NsePlan.effectivePreview(preview: "full", lockMode: "none", locked: true), "hidden")
        XCTAssertEqual(NsePlan.effectivePreview(preview: "full", lockMode: "hide", locked: false), "full", "unlocked: the setting")
        XCTAssertEqual(NsePlan.effectivePreview(preview: "hidden", lockMode: "show", locked: false), "hidden")
    }

    /// B4: no stored lock-screen choice follows Screen Lock; an explicit choice always wins.
    func testLockScreenModeFollowsScreenLockUnlessTheUserChose() {
        XCTAssertEqual(NsePlan.lockMode(stored: nil, screenLockOn: true), "hide")
        XCTAssertEqual(NsePlan.lockMode(stored: nil, screenLockOn: false), "show", "Screen Lock off: today's behaviour")
        for m in ["show", "hide", "none"] { for on in [true, false] { XCTAssertEqual(NsePlan.lockMode(stored: m, screenLockOn: on), m) } }
        // End to end with the preview rule: locked + Screen Lock on + no choice => generic banner; the same with an explicit "show" => the user's preview.
        let hidden = NsePlan.lockMode(stored: nil, screenLockOn: true)
        XCTAssertEqual(NsePlan.effectivePreview(preview: "full", lockMode: hidden, locked: true), "hidden")
        XCTAssertEqual(NsePlan.effectivePreview(preview: "full", lockMode: NsePlan.lockMode(stored: "show", screenLockOn: true), locked: true), "full")
        XCTAssertEqual(NsePlan.effectivePreview(preview: "full", lockMode: NsePlan.lockMode(stored: nil, screenLockOn: false), locked: true), "full")
    }

    func testScreenLockRecordParsing() {
        XCTAssertFalse(NsePlan.screenLockOn(raw: nil))
        XCTAssertTrue(NsePlan.screenLockOn(raw: #"{"enabled":true,"timeoutMinutes":5}"#))
        XCTAssertFalse(NsePlan.screenLockOn(raw: #"{"enabled":false}"#))
        XCTAssertTrue(NsePlan.screenLockOn(raw: "garbage"), "an unreadable record fails closed")
        XCTAssertTrue(NsePlan.screenLockOn(raw: "{}"), "a record without the flag fails closed")
    }

    /// A15 (IOS-05): the typed text never lands on a locked phone.
    func testFailedQuickReplyBannerNeverShowsTheTextWhileLocked() {
        let t = "my code is 482913"
        XCTAssertFalse(NsePlan.replyFailureBody(text: t, preview: nil, lockMode: "show", locked: true).contains("482913"), "locked phone")
        XCTAssertFalse(NsePlan.replyFailureBody(text: t, preview: "hidden", lockMode: "show", locked: false).contains("482913"), "previews hidden")
        XCTAssertFalse(NsePlan.replyFailureBody(text: t, preview: "sender_only", lockMode: "show", locked: false).contains("482913"))
        XCTAssertTrue(NsePlan.replyFailureBody(text: t, preview: nil, lockMode: "show", locked: false).contains("482913"), "unlocked + previews on: today's text")
    }

    /// Decision table for the interruption level and the sound (the brief's "cannot drop without the filtering entitlement" cases).
    func testPassiveAndSilentWhenTheRulesHoldItOrDontShowWhileLocked() {
        // rules allow, unlocked: active with the rule's sound
        XCTAssertFalse(NsePlan.passive(show: true, lockMode: "show", locked: false))
        XCTAssertTrue(NsePlan.sound(show: true, ruleSound: true, lockMode: "show", locked: false))
        XCTAssertFalse(NsePlan.sound(show: true, ruleSound: false, lockMode: "show", locked: false), "sounds off stays off")
        // Do Not Disturb / master switch (rules say no): passive, silent
        XCTAssertTrue(NsePlan.passive(show: false, lockMode: "show", locked: false))
        XCTAssertFalse(NsePlan.sound(show: false, ruleSound: true, lockMode: "show", locked: false))
        // "Don't show" on the lock screen while locked: passive, silent (the app holds it; the extension cannot)
        XCTAssertTrue(NsePlan.passive(show: true, lockMode: "none", locked: true))
        XCTAssertFalse(NsePlan.sound(show: true, ruleSound: true, lockMode: "none", locked: true))
        // "Hide content" while locked: still alerts (content-free text, see the preview test)
        XCTAssertFalse(NsePlan.passive(show: true, lockMode: "hide", locked: true))
        XCTAssertTrue(NsePlan.sound(show: true, ruleSound: true, lockMode: "hide", locked: true))
    }

    func testTheNewestMessageLeadsThenFriendsThenMissedCalls() {
        let order = NsePlan.leadOrder(messageNewestAtMs: [100, 300, 200], friends: 1, missed: 2)
        XCTAssertEqual(order, [.message(1), .message(2), .message(0), .friend(0), .missed(0), .missed(1)])
        XCTAssertEqual(NsePlan.leadOrder(messageNewestAtMs: [], friends: 0, missed: 1), [.missed(0)])
        XCTAssertTrue(NsePlan.leadOrder(messageNewestAtMs: [], friends: 0, missed: 0).isEmpty)
    }

    func testFilteringSwitch() {
        XCTAssertTrue(NsePlan.filteringOn("1"))
        for v in [nil, "", "0", "$(CL_NSE_FILTERING)", "yes"] { XCTAssertFalse(NsePlan.filteringOn(v)) }
    }

    func testQuietMirrorsNewestMessageNotification() {
        let t = Date(timeIntervalSince1970: 1_000)
        let rows: [(id: String, conversationId: String?, quiet: Bool, at: Date)] = [
            ("dm1", "dm1", false, t), ("ch9", "ch9", false, t.addingTimeInterval(60)), ("q", nil, true, t.addingTimeInterval(120)),
            ("friend:u", nil, false, t.addingTimeInterval(180)), ("q2", "dm2", true, t.addingTimeInterval(240)),
        ]
        XCTAssertEqual(NsePlan.mirrorSource(delivered: rows), "ch9") // newest message one; placeholders and friend notices never
        XCTAssertNil(NsePlan.mirrorSource(delivered: []))
        XCTAssertNil(NsePlan.mirrorSource(delivered: [("q", nil, true, t), ("friend:u", nil, false, t)]))
        XCTAssertNotEqual(NsePlan.quietBody, "Nothing new to show")
    }

    func testStaleQuietAndReplacedBanners() {
        XCTAssertEqual(NsePlan.staleQuiet(delivered: [("a", true), ("b", false), ("c", true)]), ["a", "c"])
        let delivered: [(id: String, conversationId: String?)] = [("dm1", "dm1"), ("push-uuid", "dm1"), ("dm2", "dm2"), ("friend:u", nil)]
        XCTAssertEqual(NsePlan.replaced(delivered: delivered, conversationId: "dm1"), ["dm1", "push-uuid"])
        XCTAssertEqual(NsePlan.replaced(delivered: delivered, conversationId: "dm3"), [])
    }

    func testRegisterForNseAlertsOnlyWithTheExtensionAndTheSharedStore() {
        XCTAssertTrue(NsePlan.registerAsNse(extensionBundled: true, sharedStore: true))
        XCTAssertFalse(NsePlan.registerAsNse(extensionBundled: false, sharedStore: true))
        XCTAssertFalse(NsePlan.registerAsNse(extensionBundled: true, sharedStore: false), "database not where the extension can open it: silent wakes")
    }
}

final class SharedStoreMoveTests: XCTestCase {
    private var root: URL!
    private var legacy: URL { root.appendingPathComponent("AppSupport", isDirectory: true) }
    private var shared: URL { root.appendingPathComponent("Group/Library/Application Support/cl", isDirectory: true) }
    private let fm = FileManager.default

    override func setUpWithError() throws {
        root = fm.temporaryDirectory.appendingPathComponent("nse-move-\(UUID().uuidString)", isDirectory: true)
        try fm.createDirectory(at: legacy, withIntermediateDirectories: true)
    }
    override func tearDownWithError() throws { try? fm.removeItem(at: root) }

    private func write(_ dir: URL, _ name: String, _ text: String) throws {
        let u = dir.appendingPathComponent(name)
        try fm.createDirectory(at: u.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(text.utf8).write(to: u)
    }
    private func read(_ dir: URL, _ name: String) -> String? { (try? Data(contentsOf: dir.appendingPathComponent(name))).map { String(decoding: $0, as: UTF8.self) } }

    func testMovesTheWholeSetAndKeepsEveryByte() throws {
        try write(legacy, "core.db", "DB"); try write(legacy, "core.db-wal", "WAL"); try write(legacy, "core.db-shm", "SHM")
        try write(legacy, "media/a.enc", "M")
        XCTAssertEqual(SharedStore.resolve(legacy: legacy, shared: shared, fm: fm), .shared(shared))
        XCTAssertEqual(read(shared, "core.db"), "DB"); XCTAssertEqual(read(shared, "core.db-wal"), "WAL"); XCTAssertEqual(read(shared, "core.db-shm"), "SHM")
        for f in SharedStore.dbFiles { XCTAssertFalse(fm.fileExists(atPath: legacy.appendingPathComponent(f).path), "\(f) left behind") }
        XCTAssertFalse(fm.fileExists(atPath: legacy.appendingPathComponent(SharedStore.stagingName).path))
        XCTAssertEqual(read(legacy, "media/a.enc"), "M", "the attachment cache stays where it is")
        // Every later launch: nothing to do.
        XCTAssertEqual(SharedStore.resolve(legacy: legacy, shared: shared, fm: fm), .shared(shared))
        XCTAssertEqual(read(shared, "core.db"), "DB")
    }

    func testAFreshInstallStartsInTheSharedPlace() {
        XCTAssertEqual(SharedStore.resolve(legacy: legacy, shared: shared, fm: fm), .shared(shared))
        XCTAssertTrue(fm.fileExists(atPath: shared.path))
    }

    func testNoAppGroupKeepsTheOldPlace() throws {
        try write(legacy, "core.db", "DB")
        guard case .legacy(let d, _) = SharedStore.resolve(legacy: legacy, shared: nil, fm: fm) else { return XCTFail() }
        XCTAssertEqual(d, legacy)
        XCTAssertEqual(read(legacy, "core.db"), "DB")
    }

    /// A process killed after staging some files (step 1) is finished on the next launch, with every byte.
    func testAnInterruptedMoveIsFinished() throws {
        let staging = legacy.appendingPathComponent(SharedStore.stagingName, isDirectory: true)
        try write(staging, "core.db", "DB")          // moved before the kill
        try write(legacy, "core.db-wal", "WAL")      // not yet
        XCTAssertEqual(SharedStore.resolve(legacy: legacy, shared: shared, fm: fm), .shared(shared))
        XCTAssertEqual(read(shared, "core.db"), "DB"); XCTAssertEqual(read(shared, "core.db-wal"), "WAL")
        XCTAssertFalse(fm.fileExists(atPath: staging.path))
    }

    /// Never guess between two copies of one file: open nothing and say so (the storage screen's Try again).
    func testTwoCopiesOfOneFileOpenNothing() throws {
        let staging = legacy.appendingPathComponent(SharedStore.stagingName, isDirectory: true)
        try write(staging, "core.db", "DB1"); try write(legacy, "core.db", "DB2")
        guard case .retryLater = SharedStore.resolve(legacy: legacy, shared: shared, fm: fm) else { return XCTFail("must not pick one") }
        XCTAssertEqual(read(staging, "core.db"), "DB1"); XCTAssertEqual(read(legacy, "core.db"), "DB2")
        XCTAssertFalse(fm.fileExists(atPath: shared.appendingPathComponent("core.db").path))
    }

    /// A shared database already there (moved earlier) wins; a database an older build later created in the old place is left alone.
    func testAnAlreadyMovedDatabaseWinsAndTheOldOneIsKept() throws {
        try write(shared, "core.db", "SHARED"); try write(legacy, "core.db", "DOWNGRADE")
        XCTAssertEqual(SharedStore.resolve(legacy: legacy, shared: shared, fm: fm), .shared(shared))
        XCTAssertEqual(read(shared, "core.db"), "SHARED"); XCTAssertEqual(read(legacy, "core.db"), "DOWNGRADE")
    }

    /// A stray empty shared directory (no core.db) is set aside, not deleted, and the move proceeds.
    func testAStrayEmptySharedDirectoryIsSetAside() throws {
        try write(shared, "note.txt", "x")
        try write(legacy, "core.db", "DB")
        XCTAssertEqual(SharedStore.resolve(legacy: legacy, shared: shared, fm: fm), .shared(shared))
        XCTAssertEqual(read(shared, "core.db"), "DB")
        let parent = shared.deletingLastPathComponent()
        let aside = try fm.contentsOfDirectory(atPath: parent.path).filter { $0.hasPrefix("cl-aside-") }
        XCTAssertEqual(aside.count, 1)
        XCTAssertEqual(read(parent.appendingPathComponent(aside[0]), "note.txt"), "x")
    }

    /// The publish rename fails (the shared parent is a FILE): everything goes back, the old place is used.
    func testAFailedPublishRollsBack() throws {
        try write(legacy, "core.db", "DB"); try write(legacy, "core.db-wal", "WAL")
        let groupLib = root.appendingPathComponent("Group/Library", isDirectory: true)
        try fm.createDirectory(at: groupLib, withIntermediateDirectories: true)
        try Data("not a dir".utf8).write(to: groupLib.appendingPathComponent("Application Support"))
        guard case .legacy(let d, _) = SharedStore.resolve(legacy: legacy, shared: shared, fm: fm) else { return XCTFail("expected a roll-back") }
        XCTAssertEqual(d, legacy)
        XCTAssertEqual(read(legacy, "core.db"), "DB"); XCTAssertEqual(read(legacy, "core.db-wal"), "WAL")
        XCTAssertFalse(fm.fileExists(atPath: legacy.appendingPathComponent(SharedStore.stagingName).path))
    }
}
