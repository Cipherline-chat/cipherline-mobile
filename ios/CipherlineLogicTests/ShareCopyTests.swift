import XCTest

/// Twin of Android ShareCopyTest (share-redo): the same cases, the same strings.
final class ShareCopyTests: XCTestCase {
    func testSummaryCountsKindsAndSize() {
        XCTAssertEqual(ShareCopy.summary((0..<3).map { (.photo, 1_398_101 + ($0 == 0 ? 1 : 0)) }), "3 photos · 4.0 MB")
        XCTAssertEqual(ShareCopy.summary([(.photo, 1024), (.video, 1024), (.video, 1024)]), "1 photo, 2 videos · 3.0 KB")
        XCTAssertEqual(ShareCopy.summary([(.file, 122_880)], singleName: "report.pdf"), "report.pdf · 120.0 KB")
        XCTAssertEqual(ShareCopy.summary([(.file, 1), (.file, 1)], singleName: "x"), "2 files · 2 B")
        XCTAssertEqual(ShareCopy.summary([]), "")
    }

    func testKindsFromMime() {
        XCTAssertEqual(ShareCopy.kind(ofMime: "image/heic"), .photo)
        XCTAssertEqual(ShareCopy.kind(ofMime: "video/mp4"), .video)
        XCTAssertEqual(ShareCopy.kind(ofMime: "application/pdf"), .file)
    }

    func testSendLabelAndSentTitle() {
        XCTAssertEqual(ShareCopy.sendLabel(0), "Send")
        XCTAssertEqual(ShareCopy.sendLabel(3), "Send to 3")
        XCTAssertEqual(ShareCopy.sentTitle(["Ada"]), "Sent to Ada")
        XCTAssertEqual(ShareCopy.sentTitle(["Ada", ShareCopy.place("general", channel: true)]), "Sent to Ada and #general")
        XCTAssertEqual(ShareCopy.sentTitle(["Ada", "Bo", "Cy"]), "Sent to Ada, Bo and 1 more")
        XCTAssertEqual(ShareCopy.sentTitle(["Ada", "Bo", "Cy", "Di", "Ed"]), "Sent to Ada, Bo and 3 more")
    }

    func testLinks() {
        XCTAssertEqual(ShareCopy.firstLink("look https://example.com/a?b=1."), "https://example.com/a?b=1")
        XCTAssertNil(ShareCopy.firstLink("no link here"))
        XCTAssertEqual(ShareCopy.host("https://www.Example.com/path"), "example.com")
        XCTAssertTrue(ShareCopy.isJustLink(" https://news.site/x "))
        XCTAssertFalse(ShareCopy.isJustLink("Read https://news.site/x"))
    }

    func testSharedTextJoinsSubjectOnlyWhenItAddsSomething() {
        XCTAssertEqual(ShareCopy.sharedText("https://a.com", subject: "A page title"), "https://a.com")
        XCTAssertEqual(ShareCopy.sharedText("Some text", subject: "Title"), "Title\nSome text")
        XCTAssertEqual(ShareCopy.sharedText("Title in text", subject: "Title"), "Title in text")
        XCTAssertEqual(ShareCopy.sharedText(nil, subject: "Only subject"), "Only subject")
        XCTAssertNil(ShareCopy.sharedText("  ", subject: nil))
    }

    func testOverallState() {
        XCTAssertEqual(ShareCopy.overall(["sent", "pending"], queueErrors: 0), .sending)
        XCTAssertEqual(ShareCopy.overall(["sent", "retrying"], queueErrors: 0), .waiting)
        XCTAssertEqual(ShareCopy.overall(["sent", "failed"], queueErrors: 0), .someFailed)
        XCTAssertEqual(ShareCopy.overall(["sent"], queueErrors: 1), .someFailed)
        XCTAssertEqual(ShareCopy.overall(["sent", "sent"], queueErrors: 0), .sent)
    }

    func testRowStatusWording() {
        XCTAssertEqual(ShareCopy.rowStatus(["pending"], progress: 0.45, error: nil), "Uploading 45%")
        XCTAssertEqual(ShareCopy.rowStatus(["pending"], progress: nil, error: nil), "Sending…")
        XCTAssertEqual(ShareCopy.rowStatus(["retrying"], progress: nil, error: nil), "Waiting for a connection…")
        XCTAssertEqual(ShareCopy.rowStatus(["sent", "failed"], progress: nil, error: nil), "Couldn’t send")
        XCTAssertEqual(ShareCopy.rowStatus([], progress: nil, error: "No permission"), "No permission")
        XCTAssertEqual(ShareCopy.rowStatus(["sent"], progress: 1, error: nil), "Sent")
    }

    func testBigFilesGoToTheApp() {
        XCTAssertFalse(ShareCopy.needsApp([1024, ShareCopy.inlineFileLimit]))
        XCTAssertTrue(ShareCopy.needsApp([1024, ShareCopy.inlineFileLimit + 1]))
        XCTAssertFalse(ShareCopy.needsApp([]))
    }
}
