import XCTest

/// profile-locks: how a picker tile reads the core's state. The rules are tested in the core (`cosmetic_unlock`).
final class CosmeticAccessTests: XCTestCase {
    private func st(selectable: Bool = false, loading: Bool = false, short: String = "Lv 4", reason: String = "Reach profile level 4 (you are level 1)") -> CosmeticTileState {
        CosmeticTileState(selectable: selectable, loading: loading, shortHint: short, reason: reason)
    }

    func testLockedTileIsNotSelectableAndKeepsTheCoresReason() {
        let a = cosmeticAccessRule(st(), equipped: false)
        XCTAssertFalse(a.selectable)
        XCTAssertEqual(a.lock, "Lv 4")
        XCTAssertEqual(a.reason, "Reach profile level 4 (you are level 1)")
    }

    func testLoadingTileIsLockedNotOpen() {
        let a = cosmeticAccessRule(st(loading: true, reason: "Checking…"), equipped: false)
        XCTAssertFalse(a.selectable)
        XCTAssertTrue(a.loading)
        XCTAssertEqual(a.reason, "Checking…")
    }

    func testSelectableIsSelectable() {
        XCTAssertTrue(cosmeticAccessRule(st(selectable: true, short: ""), equipped: false).selectable)
    }

    func testAnItemTheCoreDoesNotKnowIsLockedUnlessItIsAlreadyOn() {
        let u = cosmeticAccessRule(nil, equipped: false)
        XCTAssertFalse(u.selectable)
        XCTAssertEqual(u.lock, "Locked")
        XCTAssertTrue(cosmeticAccessRule(nil, equipped: true).selectable)
    }

    func testWhatIsOnStaysAnOpenNoOpTileEvenIfItLockedSince() {
        let a = cosmeticAccessRule(st(), equipped: true)
        XCTAssertTrue(a.selectable)
        XCTAssertEqual(a.lock, "")
    }

    func testTodayIsAnIsoDateInTheDevicesCalendar() {
        var c = DateComponents(); c.year = 2026; c.month = 12; c.day = 14; c.hour = 0; c.minute = 5
        let d = Calendar.current.date(from: c)!
        XCTAssertEqual(cosmeticToday(now: d), "2026-12-14")
    }
}
