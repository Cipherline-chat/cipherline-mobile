import XCTest

/// Owner 2026-11-20 / desktop rolePickerModel: a role search appears above 10 roles, never at 10.
final class RoleSearchTests: XCTestCase {
    func testThresholdBoundary() {
        XCTAssertEqual(RoleSearchRule.threshold, 10)
        XCTAssertFalse(RoleSearchRule.show(0))
        XCTAssertFalse(RoleSearchRule.show(10))
        XCTAssertTrue(RoleSearchRule.show(11))
    }
    func testFilterCaseInsensitiveAndKeepsPicked() {
        let roles = ["Moderators", "Mods-EU", "Artists", "Bots"]
        XCTAssertEqual(RoleSearchRule.filter(roles, "  ", name: { $0 }), roles)
        XCTAssertEqual(RoleSearchRule.filter(roles, "MOD", name: { $0 }), ["Moderators", "Mods-EU"])
        XCTAssertEqual(RoleSearchRule.filter(roles, "zzz", name: { $0 }), [])
        XCTAssertEqual(RoleSearchRule.filter(roles, "moder", name: { $0 }, keep: { $0 == "Bots" }), ["Moderators", "Bots"])
    }
}
