import XCTest

/// "Missed call" banner copy and identity (Android `IncomingCallNotifier.missed` twin).
final class MissedCallCopyTests: XCTestCase {
    func testNamesTheCallerOnlyWhenPreviewsAllowIt() {
        XCTAssertEqual(MissedCallCopy.body(callerName: "Ann", named: true), "Ann")
        XCTAssertEqual(MissedCallCopy.body(callerName: "Ann", named: false), "Someone")
        XCTAssertEqual(MissedCallCopy.body(callerName: nil, named: true), "Someone")
        XCTAssertEqual(MissedCallCopy.body(callerName: "  ", named: true), "Someone")
    }
    func testOneBannerPerCallAndItsOwnOpenKey() {
        XCTAssertEqual(MissedCallCopy.identifier(callId: "c1"), "missed-c1")
        XCTAssertEqual(MissedCallCopy.openKey, "open_conversation")
        XCTAssertNotEqual(MissedCallCopy.openKey, "conversation_id")
    }
    func testOpeningAChatTakesDownOnlyItsMissedCalls() {
        let delivered: [(id: String, openConversation: String?)] = [("missed-a", "conv1"), ("missed-b", "conv2"), ("conv1", nil)]
        XCTAssertEqual(MissedCallCopy.idsToRemove(delivered: delivered, opened: "conv1"), ["missed-a"])
    }
}
