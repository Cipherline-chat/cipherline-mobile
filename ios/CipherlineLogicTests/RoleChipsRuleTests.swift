import XCTest

/// Desktop `memberRoleChips`: highest position first, at most `max`, the rest counted; a tie keeps list order.
final class RoleChipsRuleTests: XCTestCase {
    private struct R { let id: String; let pos: Int64 }
    private let roles = [R(id: "low", pos: 1000), R(id: "top", pos: 5000), R(id: "mid", pos: 3000), R(id: "a", pos: 2000), R(id: "b", pos: 1500)]
    private func chips(_ ids: [String], _ max: Int, _ list: [R]? = nil) -> (shown: [String], more: Int) {
        let r = RoleChipsRule.chips(list ?? roles, roleIds: ids, max: max, id: { $0.id }, position: { $0.pos })
        return (r.shown.map(\.id), r.more)
    }

    func testHighestFirstAndCapped() {
        let r = chips(["low", "top", "mid", "a", "b"], 3)
        XCTAssertEqual(r.shown, ["top", "mid", "a"]); XCTAssertEqual(r.more, 2)
    }
    func testOnlyTheRolesTheMemberHolds() {
        let r = chips(["low", "mid", "unknown"], 3)
        XCTAssertEqual(r.shown, ["mid", "low"]); XCTAssertEqual(r.more, 0)
    }
    func testNothingHeldMeansNothing() {
        XCTAssertEqual(chips([], 3).shown, []); XCTAssertEqual(chips([], 3).more, 0)
        XCTAssertEqual(chips(["top"], 3, []).shown, [])
    }
    func testMaxZeroOrNegativeShowsNoneAndCountsAll() {
        XCTAssertEqual(chips(["top", "mid"], 0).more, 2)
        XCTAssertEqual(chips(["top", "mid"], -4).shown, [])
    }
    func testEqualPositionsKeepListOrder() {
        let tie = [R(id: "first", pos: 1000), R(id: "second", pos: 1000)]
        XCTAssertEqual(chips(["second", "first"], 3, tie).shown, ["first", "second"])
    }
}
