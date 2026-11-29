import XCTest

/// Profile pictures + typing on the simulator against the dev stack. The driver gives the peer a
/// picture, then (after `<CL_SHOTS>/ready`) has the peer "type" with `cl-cli typing` and listens
/// for this device's typing. Inputs as NotificationFlowTests plus CL_PEER_NAME.
final class TypingAvatarTests: XCTestCase {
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

    func testAvatarAndTyping() throws {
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
        sleep(8)
        shot("t1-chats")
        let row = app.staticTexts[env["CL_PEER_NAME"] ?? ""].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 30))
        row.tap()
        sleep(3)
        FileManager.default.createFile(atPath: "\(env["CL_SHOTS"] ?? "/tmp")/ready", contents: Data())
        let typing = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'is typing'")).firstMatch
        XCTAssertTrue(typing.waitForExistence(timeout: 30), "no typing line")
        shot("t2-peer-typing")
        // Gone once they stop (a stop, or the 5 s expiry).
        let gone = NSPredicate(format: "exists == false")
        expectation(for: gone, evaluatedWith: typing)
        waitForExpectations(timeout: 20)
        shot("t3-stopped")
        // Now this device types; the driver's listener records what the peer sees.
        let field = app.textViews.firstMatch.exists ? app.textViews.firstMatch : app.textFields.firstMatch
        type(field, "typing from the iphone")
        sleep(6)
        shot("t4-me-typing")
    }
}
