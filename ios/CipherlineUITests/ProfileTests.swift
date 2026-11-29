import XCTest

/// Profiles against the dev stack: tap the peer's avatar in the chat, see their real profile
/// (presence, badges, mutuals, actions), open Report, and come back. Inputs as TypingAvatarTests.
final class ProfileTests: XCTestCase {
    let env = ProcessInfo.processInfo.environment
    let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")

    func shot(_ name: String) {
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(env["CL_SHOTS"] ?? "/tmp")/\(name).png"))
    }

    func type(_ field: XCUIElement, _ text: String) {
        for _ in 0..<5 {
            field.tap(); sleep(1)
            if (field.value(forKey: "hasKeyboardFocus") as? Bool) == true { break }
        }
        field.typeText(text)
    }

    func testProfileFromAvatar() throws {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        if app.buttons["Sign in"].waitForExistence(timeout: 8) {
            type(app.textFields.element(boundBy: 0), env["CL_EMAIL"] ?? "")
            type(app.secureTextFields.element(boundBy: 0), env["CL_PASSWORD"] ?? "")
            app.buttons["Sign in"].tap()
            XCTAssertTrue(app.buttons["Verify"].waitForExistence(timeout: 30))
            var code = ""
            for _ in 0..<90 {
                code = (try? String(contentsOfFile: env["CL_CODE_FILE"] ?? "/tmp/cl-code", encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if code.count == 6 { break }
                sleep(1)
            }
            type(app.textFields.element(boundBy: 0), code)
            app.buttons["Verify"].tap()
        }
        for target in [app, springboard] where target.buttons["Not Now"].waitForExistence(timeout: 4) { target.buttons["Not Now"].tap() }
        if springboard.alerts.buttons["Allow"].waitForExistence(timeout: 8) { springboard.alerts.buttons["Allow"].tap() }
        sleep(6)
        let peer = env["CL_PEER_NAME"] ?? ""
        let row = app.staticTexts[peer].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 30))
        row.tap()
        sleep(4)
        // The row is one accessibility element ("<name>, <time>. <text>"); its avatar sits at the
        // leading edge of a header row. (VoiceOver reaches the profile through the row's
        // "View profile" action.)
        // A new device has no history: the driver has the peer send one now.
        FileManager.default.createFile(atPath: "\(env["CL_SHOTS"] ?? "/tmp")/ready", contents: Data())
        sleep(8)
        shot("pf0-chat")
        let rowEl = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", "\(peer), ")).firstMatch
        XCTAssertTrue(rowEl.waitForExistence(timeout: 40), "no message row from the peer")
        rowEl.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0)).withOffset(CGVector(dx: 32, dy: 22)).tap()
        XCTAssertTrue(app.buttons["Report"].waitForExistence(timeout: 15), "profile did not load")
        XCTAssertTrue(app.buttons["Message"].exists)
        sleep(1)
        shot("pf1-profile")
        app.buttons["Report"].tap()
        XCTAssertTrue(app.staticTexts["Report \(peer)"].waitForExistence(timeout: 5), "no report sheet")
        shot("pf2-report")
        app.buttons["Cancel"].firstMatch.tap()
        sleep(1)
        app.buttons["Close profile"].tap()
        XCTAssertTrue(app.buttons["Chat info"].waitForExistence(timeout: 5), "did not return to the chat")
    }
}
