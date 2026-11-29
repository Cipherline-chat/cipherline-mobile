import XCTest

/// qr-friend-lookup: the by-link reply decides between "open this profile" and one gentle no-match line.
final class FriendLinkTests: XCTestCase {
    func testOkReplyOpensProfile() {
        XCTAssertEqual(FriendLinkOutcome.from(reply: #"{"user_id":"u-1","username":"mia","discriminator":42,"is_self":false}"#), .open(userId: "u-1", isSelf: false))
    }
    func testSelfCode() {
        XCTAssertEqual(FriendLinkOutcome.from(reply: #"{"user_id":"me","username":"x","discriminator":null,"is_self":true}"#), .open(userId: "me", isSelf: true))
    }
    func testMissingIsSelfReadsAsSomeoneElse() {
        XCTAssertEqual(FriendLinkOutcome.from(reply: #"{"user_id":"u-2","username":"x"}"#), .open(userId: "u-2", isSelf: false))
    }
    func testFailuresAreNoMatch() {
        for r in [nil, "", "not json", "[]", "{}", #"{"user_id":""}"#, #"{"user_id":null}"#, #"{"statusCode":404,"message":"Not Found"}"#] as [String?] {
            XCTAssertEqual(FriendLinkOutcome.from(reply: r), .noMatch, String(describing: r))
        }
    }
}
