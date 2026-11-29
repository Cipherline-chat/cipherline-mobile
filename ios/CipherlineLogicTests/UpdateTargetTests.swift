import XCTest

final class UpdateTargetTests: XCTestCase {
    func testNoServerUrlMeansTheAppStorePage() {
        XCTAssertEqual(UpdateTarget.url(serverURL: nil), "https://apps.apple.com/app/id6817891453")
    }

    func testTheWebsiteAndOtherHostsNeverWin() {
        for u in ["https://cipherline.chat/download", "https://play.google.com/store/apps/details?id=chat.cipherline.app", "http://apps.apple.com/app/id1", "https://evil.example/apps.apple.com", "not a url", ""] {
            XCTAssertEqual(UpdateTarget.url(serverURL: u), UpdateTarget.appStoreURL, u)
        }
    }

    func testAnAppStoreLinkFromTheServerIsKept() {
        XCTAssertEqual(UpdateTarget.url(serverURL: "https://apps.apple.com/app/id999"), "https://apps.apple.com/app/id999")
    }
}
