import XCTest

/// DM reaction alert decisions on the phone (Android `ReactionBannerTest` twin).
final class ReactionBannerTests: XCTestCase {
    func testHiddenPreviewSaysReactedToAMessageOnlyForAReactionOnlyUpdate() {
        XCTAssertEqual(ReactionBanner.hiddenBody(reactionOnly: true), "Reacted to a message")
        XCTAssertEqual(ReactionBanner.hiddenBody(reactionOnly: false), "New message")
    }
    func testAReactionInTheOpenChatIsReadNotLeftUnread() {
        XCTAssertTrue(ReactionBanner.markSeenWhenOpen(reactionOnly: true, shown: false, inApp: false, reason: "active_conversation"))
    }
    func testNothingIsReadWhenTheChatIsNotTheOneOnScreen() {
        XCTAssertFalse(ReactionBanner.markSeenWhenOpen(reactionOnly: true, shown: false, inApp: false, reason: "dnd:manual"))
        XCTAssertFalse(ReactionBanner.markSeenWhenOpen(reactionOnly: true, shown: false, inApp: false, reason: "master_off"))
        XCTAssertFalse(ReactionBanner.markSeenWhenOpen(reactionOnly: true, shown: false, inApp: true, reason: "app_open"))
        XCTAssertFalse(ReactionBanner.markSeenWhenOpen(reactionOnly: true, shown: true, inApp: false, reason: ""))
    }
    func testAnUpdateWithNewMessagesIsLeftToTheThread() {
        XCTAssertFalse(ReactionBanner.markSeenWhenOpen(reactionOnly: false, shown: false, inApp: false, reason: "active_conversation"))
    }
}
