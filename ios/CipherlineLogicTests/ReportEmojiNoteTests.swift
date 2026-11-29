import XCTest

final class ReportEmojiNoteTests: XCTestCase {
    func testAPersonalPictureOnThisDeviceSaysItIsSent() {
        XCTAssertEqual(reportEmojiNote(source: "personal", state: "included", isCsam: false), "Personal — this picture is sent with your report")
    }
    func testEveryShortfallSaysOnlyTheNameIsSent() {
        for s in ["not_on_device", "too_large", "over_limit", "anything-new"] {
            XCTAssertTrue(reportEmojiNote(source: "personal", state: s, isCsam: false).contains("only its name is sent"), s)
        }
    }
    func testAChildSafetyReportSendsNoPictureWhateverTheState() {
        XCTAssertEqual(reportEmojiNote(source: "personal", state: "included", isCsam: true), "Personal — only its name is sent with this kind of report")
    }
    func testAServerOneIsCopiedByTheServer() {
        XCTAssertTrue(reportEmojiNote(source: "server", state: "server", isCsam: false).contains("Cipherline’s copy"))
    }
}
