import XCTest

/// Friend-request / friend-accepted banner copy (Android `Push.postFriendBanners` twin).
final class FriendNoticeCopyTests: XCTestCase {
    func testAcceptedCopyMatchesAndroid() {
        XCTAssertEqual(FriendNoticeCopy.title(.accepted), "Friend request accepted")
        XCTAssertEqual(FriendNoticeCopy.body(.accepted, username: "ann", named: true), "ann accepted your friend request")
        XCTAssertEqual(FriendNoticeCopy.body(.accepted, username: "ann", named: false), "Someone accepted your friend request")
    }
    func testRequestCopyMatchesAndroid() {
        XCTAssertEqual(FriendNoticeCopy.title(.request), "Friend request")
        XCTAssertEqual(FriendNoticeCopy.body(.request, username: "ann", named: true), "ann sent you a friend request")
        XCTAssertEqual(FriendNoticeCopy.body(.request, username: "ann", named: false), "You have a new friend request")
    }
    func testKeysAreOnePerPersonPerKind() {
        XCTAssertEqual(FriendNoticeCopy.key(.request, userId: "u1"), "friend:u1")
        XCTAssertEqual(FriendNoticeCopy.key(.accepted, userId: "u1"), "friend-accepted:u1")
    }
    func testStaleRequestBannersOnlyForAnsweredRequests() {
        let stale = FriendNoticeCopy.staleRequestKeys(delivered: ["friend:a", "friend:b", "friend-accepted:a", "conv1"], incoming: ["b"])
        XCTAssertEqual(stale, ["friend:a"])
    }
}
