import XCTest

/// The icon badge rule: signed out is 0, the core's number otherwise; forced writes always happen; stale banners are swept.
final class BadgePlanTests: XCTestCase {
    func testSignedOutIsZeroWhateverTheCoreRemembers() {
        XCTAssertEqual(BadgePlan.number(signedIn: false, coreCount: 7), 0)
        XCTAssertEqual(BadgePlan.number(signedIn: false, coreCount: 0), 0)
    }
    func testSignedInFollowsTheCore() {
        XCTAssertEqual(BadgePlan.number(signedIn: true, coreCount: 0), 0)
        XCTAssertEqual(BadgePlan.number(signedIn: true, coreCount: 12), 12)
    }
    func testHugeCountIsClampedNotTrapped() {
        XCTAssertEqual(BadgePlan.number(signedIn: true, coreCount: UInt32.max), 999_999)
    }
    func testRepeatIsSkippedUnlessForced() {
        XCTAssertFalse(BadgePlan.shouldWrite(last: 3, next: 3, force: false))
        XCTAssertTrue(BadgePlan.shouldWrite(last: 3, next: 3, force: true), "foreground / wake / sign-out always write")
        XCTAssertTrue(BadgePlan.shouldWrite(last: 3, next: 2, force: false))
        XCTAssertTrue(BadgePlan.shouldWrite(last: nil, next: 0, force: false), "the first write after launch always happens, even for 0")
    }
    func testStaleBannersAreOnlyTheReadConversations() {
        let delivered: [(id: String, conversationId: String?)] = [("a", "a"), ("b", "b"), ("friend-req:u", nil), ("call-1", nil)]
        let stale = BadgePlan.staleBannerIds(delivered: delivered) { $0 == "a" }
        XCTAssertEqual(stale, ["b"], "a is still unread; non-conversation banners are never swept")
    }
    func testNothingDeliveredNothingSwept() {
        XCTAssertEqual(BadgePlan.staleBannerIds(delivered: [], stillUnread: { _ in false }), [])
    }
}

/// ios-verify-fixes #8: messages that arrive while the app is in the background count as unread even in the chat left open.
final class BadgeReadGateTests: XCTestCase {
    func testForegroundOpenChatFollowingTheFeedReadsOnArrival() {
        XCTAssertTrue(BadgePlan.readsOnArrival(appActive: true, sceneActive: true, followingLatest: true))
    }
    func testBackgroundedWithTheChatOpenDoesNotRead() {
        XCTAssertFalse(BadgePlan.readsOnArrival(appActive: false, sceneActive: false, followingLatest: true))
        // The scene can lag UIKit on the way to the background: either one not active is enough to hold the read.
        XCTAssertFalse(BadgePlan.readsOnArrival(appActive: false, sceneActive: true, followingLatest: true))
        XCTAssertFalse(BadgePlan.readsOnArrival(appActive: true, sceneActive: false, followingLatest: true))
    }
    func testScrolledUpDoesNotRead() {
        XCTAssertFalse(BadgePlan.readsOnArrival(appActive: true, sceneActive: true, followingLatest: false))
    }
    func testOpeningReadsOnlyInTheForeground() {
        XCTAssertTrue(BadgePlan.readsOnOpen(appActive: true))
        XCTAssertFalse(BadgePlan.readsOnOpen(appActive: false))
    }
    func testTwoBackgroundArrivalsInTheOpenChatBothCount() {
        // The verifier's sequence: DM open, app sent home, two messages arrive. Neither may be read; the icon shows 2.
        var unread = 0
        for _ in 0 ..< 2 { unread += 1; if BadgePlan.readsOnArrival(appActive: false, sceneActive: false, followingLatest: true) { unread = 0 } }
        XCTAssertEqual(BadgePlan.number(signedIn: true, coreCount: UInt32(unread)), 2)
    }

    func testHeldAfterUnlockDropsWhatWasReadMeanwhile() {
        let r = BadgePlan.heldAfterUnlock(held: ["a", "b", "c"]) { $0 != "b" }
        XCTAssertEqual(r.post, ["a", "c"])
        XCTAssertEqual(r.drop, ["b"], "read on another device while the phone was locked: no banner on unlock")
        XCTAssertEqual(BadgePlan.heldAfterUnlock(held: [], stillUnread: { _ in true }).post, [])
    }
    func testReplacingAnAlertedPlaceholderIsQuietButAFirstAlertIsNot() {
        XCTAssertTrue(BadgePlan.heldReplacementIsQuiet(placeholderPosted: true), "Hide content: the placeholder already alerted, the unlock replacement must not alert again")
        XCTAssertFalse(BadgePlan.heldReplacementIsQuiet(placeholderPosted: false), "Don't show: nothing was posted, the unlock post is the first alert")
    }
    func testReadSyncAndUnknownPushesNeverPostANotification() {
        XCTAssertEqual(BadgePlan.BackgroundPush.parse("read_sync", securityType: "security_alert"), .readSync)
        XCTAssertFalse(BadgePlan.BackgroundPush.readSync.mayPostNotification)
        XCTAssertEqual(BadgePlan.BackgroundPush.parse("something_new", securityType: "security_alert"), .ignored)
        XCTAssertFalse(BadgePlan.BackgroundPush.ignored.mayPostNotification)
        XCTAssertEqual(BadgePlan.BackgroundPush.parse(nil, securityType: "security_alert"), .ignored)
        XCTAssertTrue(BadgePlan.BackgroundPush.wake.mayPostNotification)
    }
}
