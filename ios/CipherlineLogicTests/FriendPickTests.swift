import XCTest

final class FriendPickTests: XCTestCase {
    private struct P { let id, name, tag: String }
    private let people = [P(id: "1", name: "alice", tag: "alice#0001"), P(id: "2", name: "Bob", tag: "Bob#0042"),
                          P(id: "3", name: "ALBERT", tag: "ALBERT#7777"), P(id: "4", name: "carol", tag: "carol#0042")]
    private func vis(_ q: String, keep: Set<String> = []) -> [String] {
        FriendPick.visible(people, query: q, keep: keep, id: { $0.id }, names: { [$0.name, $0.tag] }).map(\.id)
    }
    func testEmptyAndBlankShowEveryone() { XCTAssertEqual(vis(""), ["1", "2", "3", "4"]); XCTAssertEqual(vis("   "), ["1", "2", "3", "4"]) }
    func testCaseInsensitiveContains() { XCTAssertEqual(vis("AL"), ["1", "3"]); XCTAssertEqual(vis("bo"), ["2"]) }
    func testTrims() { XCTAssertEqual(vis("  bob "), ["2"]) }
    func testTagDiscriminator() { XCTAssertEqual(vis("#0042"), ["2", "4"]) }
    func testSelectedStayVisible() { XCTAssertEqual(vis("albert", keep: ["2"]), ["3", "2"]) }
    func testNoMatchCount() {
        XCTAssertEqual(FriendPick.matchCount(people, query: "zzq", names: { [$0.name, $0.tag] }), 0)
        XCTAssertEqual(vis("zzq", keep: ["2"]), ["2"])
    }
    func testNilNames() { XCTAssertFalse(FriendPick.matches("x", [nil])); XCTAssertTrue(FriendPick.matches("", [nil])) }
    func testWording() { XCTAssertEqual(FriendPick.noMatch(" zzq "), "No friends match \u{201C}zzq\u{201D}") }
}
