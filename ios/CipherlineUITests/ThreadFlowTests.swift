import XCTest

/// Drives the real app on the simulator against the dev stack (reverse-tunnelled API).
/// Inputs (TEST_RUNNER_ env, forwarded by xcodebuild):
///   CL_EMAIL, CL_PASSWORD — a dev peer account
///   CL_CODE_FILE          — host path the 2FA code is written to by the driver script
///   CL_SHOTS              — host directory for screenshots
///   CL_PEER_NAME          — the DM to open
final class ThreadFlowTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launch()
    }

    func shot(_ name: String) {
        let dir = env["CL_SHOTS"] ?? "/tmp"
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(name).png"))
    }

    func waitFor(_ e: XCUIElement, _ t: TimeInterval = 30) {
        XCTAssertTrue(e.waitForExistence(timeout: t), "missing \(e)")
    }

    func testSignInAndThread() throws {
        if app.buttons["Sign in"].waitForExistence(timeout: 8) {
            let email = app.textFields.element(boundBy: 0)
            email.tap(); email.typeText(env["CL_EMAIL"] ?? "")
            let pw = app.secureTextFields.element(boundBy: 0)
            pw.tap(); pw.typeText(env["CL_PASSWORD"] ?? "")
            shot("1-signin")
            app.buttons["Sign in"].tap()
            waitFor(app.buttons["Verify"])
            shot("2-twofactor")
            var code = ""
            for _ in 0..<60 {
                code = (try? String(contentsOfFile: env["CL_CODE_FILE"] ?? "/tmp/cl-code", encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if code.count == 6 { break }
                sleep(1)
            }
            XCTAssertEqual(code.count, 6, "no 2FA code arrived")
            let field = app.textFields.element(boundBy: 0)
            field.tap(); field.typeText(code)
            app.buttons["Verify"].tap()
        }
        let peer = env["CL_PEER_NAME"] ?? ""
        waitFor(app.staticTexts["Chats"])
        sleep(4)
        shot("3-chats")
        let row = app.staticTexts[peer].firstMatch
        waitFor(row)
        row.tap()
        // The driver has the peer send AFTER this device registered (earlier sends never reach it).
        waitFor(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'from alice'")).firstMatch, 120)
        sleep(2)
        shot("4-thread")

        // Send from the composer.
        let composer = app.textFields.element(boundBy: 0)
        composer.tap()
        composer.typeText("hello from the iOS native thread")
        app.buttons["Send"].tap()
        sleep(3)
        shot("5-sent")

        // Long-press the newest message from the peer → the sheet; react 🎉.
        let peerMsg = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'from alice'")).allElementsBoundByIndex.last
        XCTAssertNotNil(peerMsg)
        peerMsg!.press(forDuration: 0.6)
        waitFor(app.staticTexts["Copy Message ID"], 5)
        shot("6-sheet")
        app.buttons["React 🎉"].tap()
        sleep(2)

        // Tap a peer message → Save for me.
        peerMsg!.tap()
        sleep(1)
        shot("7-react-save")

        // Double-tap my message → edit, append, save.
        let mine = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'iOS native thread'")).allElementsBoundByIndex.last!
        mine.doubleTap()
        waitFor(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Editing Message'")).firstMatch, 5)
        shot("8-editing")
        let field = app.textFields.element(boundBy: 0)
        field.tap()
        field.typeText(" - edited on iOS")
        app.buttons["Save edit"].tap()
        sleep(3)
        shot("9-edited")
    }
}
