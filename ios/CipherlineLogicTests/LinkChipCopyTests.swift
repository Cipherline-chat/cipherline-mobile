import XCTest

/// Link-preview chip copy and Retry rule (desktop wording; 2026-11-28 embed-reliability).
final class LinkChipCopyTests: XCTestCase {
    private let host = "tiktok.com"

    func testAFailedPreviewSaysSoAndOffersRetry() {
        XCTAssertEqual(LinkChipCopy.title(loading: false, failed: true, title: nil, host: host), "Preview didn’t load")
        XCTAssertEqual(LinkChipCopy.subtitle(loading: false, snapshotting: false, transient: false, site: nil, host: host), host)
        XCTAssertTrue(LinkChipCopy.canRetry(loading: false, snapshotting: false, failed: true, transient: false))
    }

    func testASpoiledCardSaysItDidNotFullyLoadAndOffersRetry() {
        XCTAssertEqual(LinkChipCopy.title(loading: false, failed: false, title: "TikTok video", host: host), "TikTok video")
        XCTAssertEqual(LinkChipCopy.subtitle(loading: false, snapshotting: false, transient: true, site: "TikTok", host: host), "TikTok · didn’t fully load")
        XCTAssertEqual(LinkChipCopy.subtitle(loading: false, snapshotting: false, transient: true, site: nil, host: host), "tiktok.com · didn’t fully load")
        XCTAssertTrue(LinkChipCopy.canRetry(loading: false, snapshotting: false, failed: false, transient: true))
    }

    func testAGoodPreviewHasNoRetryAndNoWarning() {
        XCTAssertEqual(LinkChipCopy.title(loading: false, failed: false, title: "A story", host: host), "A story")
        XCTAssertEqual(LinkChipCopy.subtitle(loading: false, snapshotting: false, transient: false, site: "Example", host: host), "Example")
        XCTAssertFalse(LinkChipCopy.canRetry(loading: false, snapshotting: false, failed: false, transient: false))
    }

    func testNoRetryWhileSomethingIsBeingBuiltOrCaptured() {
        XCTAssertEqual(LinkChipCopy.title(loading: true, failed: false, title: nil, host: host), "Building preview…")
        XCTAssertEqual(LinkChipCopy.subtitle(loading: true, snapshotting: false, transient: true, site: "TikTok", host: host), host)
        XCTAssertFalse(LinkChipCopy.canRetry(loading: true, snapshotting: false, failed: true, transient: true))
        XCTAssertEqual(LinkChipCopy.subtitle(loading: false, snapshotting: true, transient: true, site: "TikTok", host: host), "Capturing a picture of the page…")
        XCTAssertFalse(LinkChipCopy.canRetry(loading: false, snapshotting: true, failed: false, transient: true))
    }

    func testTheRetryButtonNamesTheSite() {
        XCTAssertEqual(LinkChipCopy.retryDescription(host: host), "Try the preview of tiktok.com again")
    }
}
