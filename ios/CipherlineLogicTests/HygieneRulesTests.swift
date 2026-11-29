import XCTest

/// security-3 L-19 (backup file name) and L-11 (start-up temp sweep): the pure halves of the two fixes.
final class HygieneRulesTests: XCTestCase {
    func testANewDestinationNeverCarriesTheDeviceName() {
        let n = BackupNaming.base(stored: nil, destinationAlreadySetUp: false, hostSlug: "dawsons-iphone", random: "A1B2C3D4-0000")
        XCTAssertEqual(n, "cipherline-backup-iphone-a1b2c3")
        XCTAssertFalse(n.contains("dawson"))
    }
    func testAnExistingDestinationKeepsItsOldDefaultSoItStillFindsItsFile() {
        XCTAssertEqual(BackupNaming.base(stored: nil, destinationAlreadySetUp: true, hostSlug: "dawsons-iphone", random: "ZZZZZZ"), "cipherline-backup-dawsons-iphone")
    }
    func testAStoredNameAlwaysWins() {
        XCTAssertEqual(BackupNaming.base(stored: "my-backup", destinationAlreadySetUp: false, hostSlug: "x", random: "y"), "my-backup")
        XCTAssertEqual(BackupNaming.base(stored: "", destinationAlreadySetUp: false, hostSlug: "x", random: "abcdef"), "cipherline-backup-iphone-abcdef", "an empty stored name is no name")
    }
    func testTheSweepRemovesDecryptedCopiesAtOnceAndOldLeftoversOnly() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        XCTAssertTrue(TmpSweepRule.shouldRemove(name: "export-1.png", modified: now, now: now))
        XCTAssertTrue(TmpSweepRule.shouldRemove(name: "play-9.m4a", modified: now, now: now))
        XCTAssertFalse(TmpSweepRule.shouldRemove(name: "view-abc", modified: now.addingTimeInterval(-60), now: now), "a minute old: maybe still in use")
        XCTAssertFalse(TmpSweepRule.shouldRemove(name: "view-abc", modified: now.addingTimeInterval(-3600), now: now), "exactly an hour is not yet stale")
        XCTAssertTrue(TmpSweepRule.shouldRemove(name: "view-abc", modified: now.addingTimeInterval(-3601), now: now))
        XCTAssertFalse(TmpSweepRule.shouldRemove(name: "mystery", modified: nil, now: now), "unknown age is left alone")
    }
}
