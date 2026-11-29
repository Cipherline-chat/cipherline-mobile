import XCTest

final class ChannelOpenPlanTests: XCTestCase {
    private func p(from: String? = nil, to: String = "c2", conv: Bool = false, settings: Bool = false, link: Bool = false, sel: String? = "A", target: String = "B") -> ChannelOpenPlan.Plan {
        ChannelOpenPlan.plan(fromChannelId: from, targetChannelId: to, conversationOpen: conv, settingsOpen: settings, viaLink: link, selectedServerId: sel, targetServerId: target)
    }
    func testNotificationForAnotherServerSelectsItAndBringsServersUp() { XCTAssertEqual(p(), .init(stack: false, selectServer: true, jumpToServers: true)) }
    func testNotificationForTheSelectedServerChangesNothingUnderneath() { XCTAssertEqual(p(sel: "B"), .init(stack: false, selectServer: false, jumpToServers: false)) }
    func testNoSelectionYetCountsAsDifferent() { XCTAssertEqual(p(sel: nil), .init(stack: false, selectServer: true, jumpToServers: true)) }
    func testABannerOverAnOpenChannelStillStacks() { XCTAssertEqual(p(from: "c1"), .init(stack: true, selectServer: false, jumpToServers: false)) }
    func testALinkOverAnOpenChannelReplacesItAndSelectsTheLinkedServer() { XCTAssertEqual(p(from: "c1", link: true, sel: "B"), .init(stack: false, selectServer: true, jumpToServers: true)) }
    func testALinkToAnotherServerFromADMSelectsIt() { XCTAssertEqual(p(conv: true, link: true), .init(stack: false, selectServer: true, jumpToServers: true)) }
    func testTheSameChannelDoesNotStack() { XCTAssertEqual(p(from: "c2", sel: "B"), .init(stack: false, selectServer: false, jumpToServers: false)) }
    func testSettingsOpenDoesNotStack() { XCTAssertEqual(p(from: "c1", settings: true), .init(stack: false, selectServer: true, jumpToServers: true)) }
}
