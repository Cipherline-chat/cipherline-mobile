import XCTest

/// @mentions on the simulator against the dev stack: the peer mentions this account (after
/// `<CL_SHOTS>/ready`), then this device answers with an @ pick. The driver checks the wire token.
final class MentionTests: XCTestCase {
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

    func testMentionPillAndPicker() throws {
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
        let row = app.staticTexts[env["CL_PEER_NAME"] ?? ""].firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 30))
        row.tap()
        sleep(3)
        FileManager.default.createFile(atPath: "\(env["CL_SHOTS"] ?? "/tmp")/ready", contents: Data())
        let mention = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'did you see this'")).firstMatch
        XCTAssertTrue(mention.waitForExistence(timeout: 60), "the mention never arrived")
        sleep(2)
        shot("m1-received")
        let field = app.textViews.firstMatch.exists ? app.textViews.firstMatch : app.textFields.firstMatch
        type(field, "thanks @pee")
        let pick = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", env["CL_PEER_NAME"] ?? "")).firstMatch
        XCTAssertTrue(pick.waitForExistence(timeout: 10), "no @ list")
        shot("m2-picker")
        pick.tap()
        field.typeText("you get it")
        shot("m3-picked")
        app.buttons["Send"].tap()
        sleep(4)
        shot("m4-sent")
    }
}
